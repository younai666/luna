use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use tokio::sync::{watch, Semaphore};

use crate::api::character_memory::MemoryMaintenanceDto;
use crate::api::chat_completion::{complete_memory_json, GroupProvider};
use crate::api::provider_config::memory_context_threshold;
use crate::request_tasks;

use super::consolidation::{sanitize_error_code, DreamMode, DreamOutcome};
use super::group_observer::{GroupPlan, Observed as GroupObserved};
use super::observer::{Mode, ModelCall};
use super::store::DbResult;
use super::{now_ms, Store};

#[derive(Clone, Hash, PartialEq, Eq)]
enum Job {
    Observe(String),
    ObserveGroup(String),
    Reflect(String),
}

static FLIGHTS: LazyLock<Mutex<HashMap<Job, watch::Sender<()>>>> = LazyLock::new(Mutex::default);
static PROVIDER_SLOTS: Semaphore = Semaphore::const_new(2);
static GROUP_PROVIDER_SLOT: Semaphore = Semaphore::const_new(1);

struct Flight(Job);

impl Flight {
    async fn claim(job: Job, wait: bool) -> Option<Self> {
        loop {
            let mut done = {
                let mut jobs = FLIGHTS.lock().expect("memory job registry");
                match jobs.get(&job) {
                    Some(flight) if wait => flight.subscribe(),
                    Some(_) => return None,
                    None => {
                        jobs.insert(job.clone(), watch::channel(()).0);
                        return Some(Self(job));
                    }
                }
            };
            // A completed or cancelled job drops the sender and wakes each waiter.
            let _ = done.changed().await;
        }
    }
}

impl Drop for Flight {
    fn drop(&mut self) {
        FLIGHTS.lock().expect("memory job registry").remove(&self.0);
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> DbResult<T> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| format!("本地记忆读写失败：{error}"))
}

async fn ask(card: &str, call: ModelCall) -> Result<String, String> {
    let _slot = PROVIDER_SLOTS
        .acquire()
        .await
        .expect("memory request semaphore");
    complete_memory_json(card, call.system, call.data.to_string(), call.max_tokens)
        .await
        .map_err(|error| format!("记忆模型请求失败：{error}"))
}

#[derive(Clone, Copy)]
enum Schedule {
    Background { flush: bool },
    Refresh { through: u32 },
}

pub(crate) async fn observe(
    conversation: String,
    card: String,
    today: String,
    request: Option<u32>,
    flush: bool,
) -> Result<MemoryMaintenanceDto, String> {
    request_tasks::run(
        request,
        observe_once(
            conversation,
            card,
            today,
            request,
            Schedule::Background { flush },
        ),
    )
    .await
    .unwrap_or_else(|| Ok(MemoryMaintenanceDto::default()))
}

pub(crate) async fn observe_group(
    group: String,
    flush: bool,
    request: Option<u32>,
) -> Result<MemoryMaintenanceDto, String> {
    request_tasks::run(
        request,
        observe_group_batches(group, flush, request, Store::current, ask_group),
    )
    .await
    .unwrap_or_else(|| Ok(MemoryMaintenanceDto::default()))
}

async fn ask_group(plan: &GroupPlan, call: ModelCall) -> Result<Option<String>, String> {
    let Some(card) = plan
        .member_ids()
        .find(|id| GroupProvider::configured(id).is_some())
    else {
        return Ok(None);
    };
    // At most one group call can occupy the shared memory request slots.
    let _group_slot = GROUP_PROVIDER_SLOT
        .acquire()
        .await
        .expect("group memory request semaphore");
    ask(card, call).await.map(Some)
}

async fn observe_group_batches(
    group: String,
    flush: bool,
    request: Option<u32>,
    open_store: impl FnOnce() -> DbResult<Store> + Send + 'static,
    model: impl AsyncFn(&GroupPlan, ModelCall) -> Result<Option<String>, String>,
) -> Result<MemoryMaintenanceDto, String> {
    // A queued trigger rechecks the watermark, including messages that arrived
    // during the previous provider call.
    let _flight = Flight::claim(Job::ObserveGroup(group.clone()), true)
        .await
        .expect("waiting group observer");
    let store = blocking(open_store).await?;
    let mut outcome = MemoryMaintenanceDto::default();
    loop {
        let (batch_store, group) = (store.clone(), group.clone());
        let (batch_store, plan) = blocking(move || {
            let plan = GroupPlan::load(&batch_store, &group, flush, now_ms())?;
            Ok((batch_store, plan))
        })
        .await?;
        let Some(plan) = plan else {
            outcome.has_more = false;
            return Ok(outcome);
        };
        let observed = if let Some(call) = plan.call() {
            let Some(raw) = model(&plan, call).await? else {
                outcome.has_more = false;
                return Ok(outcome);
            };
            plan.validate(&raw)?
        } else {
            GroupObserved::default()
        };
        let batch = blocking(move || plan.commit(&batch_store, observed, now_ms(), request)).await?;
        outcome.committed |= batch.committed;
        outcome.has_more = batch.has_more;
        if !outcome.has_more {
            return Ok(outcome);
        }
    }
}

async fn observe_once(
    conversation: String,
    card: String,
    today: String,
    request: Option<u32>,
    schedule: Schedule,
) -> Result<MemoryMaintenanceDto, String> {
    let _flight = Flight::claim(Job::Observe(conversation.clone()), true)
        .await
        .expect("waiting observer");
    if matches!(schedule, Schedule::Background { .. }) {
        let conv = conversation.clone();
        let card = card.clone();
        let delay =
            blocking(move || Store::current()?.observer_delay(&conv, &card, now_ms())).await?;
        if delay > 0 {
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
    }
    let model_card = card.clone();
    let (store, plan) = blocking(move || {
        let store = Store::current()?;
        let at = now_ms();
        let through = match schedule {
            Schedule::Background { flush } => {
                let threshold = memory_context_threshold(&card)?;
                let plan = store.observation(
                    &conversation,
                    &card,
                    &today,
                    at,
                    Mode::Archive { threshold },
                )?;
                if plan.is_some() {
                    return Ok((store, plan));
                }
                flush.then_some(u32::MAX)
            }
            Schedule::Refresh { through } => Some(through),
        };
        let plan = store.observation(
            &conversation,
            &card,
            &today,
            at,
            Mode::Incremental { through },
        )?;
        Ok((store, plan))
    })
    .await?;
    let Some(plan) = plan else {
        return Ok(MemoryMaintenanceDto::default());
    };
    let input = plan.input();
    let observed = match input.call() {
        Some(call) => input.validate(&ask(&model_card, call).await?)?,
        None => input.local(),
    };
    let result =
        blocking(move || store.commit_observation(&plan, observed, now_ms(), request)).await?;
    if matches!(schedule, Schedule::Refresh { .. }) && !result.committed {
        return Err("对话已变更，请重新刷新".into());
    }
    Ok(result)
}

pub(crate) async fn reflect(
    card: String,
    today: String,
    idle: bool,
    force: bool,
    allow_remote: bool,
    request: Option<u32>,
) -> Result<bool, String> {
    let mode = if force {
        DreamMode::Manual
    } else if idle {
        DreamMode::Idle
    } else {
        DreamMode::Sleep
    };
    let outcome = consolidate(card, today, mode, false, allow_remote, request).await?;
    Ok(outcome.changed)
}

pub(crate) async fn consolidate(
    card: String,
    today: String,
    mode: DreamMode,
    overwrite_manual_impression: bool,
    allow_remote: bool,
    request: Option<u32>,
) -> Result<DreamOutcome, String> {
    let wait = matches!(mode, DreamMode::Manual);
    request_tasks::run(
        request,
        consolidate_once(
            card,
            today,
            mode,
            overwrite_manual_impression,
            allow_remote,
            wait,
            request,
        ),
    )
    .await
    .unwrap_or_else(|| Ok(DreamOutcome::default()))
}

async fn consolidate_once(
    card: String,
    today: String,
    mode: DreamMode,
    overwrite_manual_impression: bool,
    allow_remote: bool,
    wait: bool,
    request: Option<u32>,
) -> Result<DreamOutcome, String> {
    let Some(_flight) = Flight::claim(Job::Reflect(card.clone()), wait).await else {
        return Ok(DreamOutcome::default());
    };
    let (local_card, local_today) = (card.clone(), today.clone());
    let (store, local_report) = blocking(move || {
        let store = Store::current()?;
        let report = store.run_local_maintenance(&local_card, &local_today, now_ms())?;
        Ok((store, report))
    })
    .await?;

    let stage_store = store.clone();
    let stage_card = card.clone();
    let stage_today = today.clone();
    let plan = blocking(move || {
        stage_store.stage_consolidation(
            &stage_card,
            &stage_today,
            mode,
            overwrite_manual_impression,
            now_ms(),
        )
    })
    .await?;
    let Some(plan) = plan else {
        return Ok(DreamOutcome {
            run_id: local_report.run_id,
            status: "committed",
            changed: local_report.changed,
            merged: local_report.exact_merged,
            ..Default::default()
        });
    };

    if plan.notes.is_empty() && plan.invalidated_impression {
        let proposal = super::consolidation::ValidatedProposal {
            merges: Vec::new(),
            supersessions: Vec::new(),
            topics: Vec::new(),
            reflection: Some(super::portrait::Reflection {
                impression: Some(String::new()),
                sources: Vec::new(),
            }),
            impression_error: None,
        };
        let commit_store = store.clone();
        let outcome =
            blocking(move || commit_store.commit_consolidation(&plan, proposal, now_ms(), request))
                .await?;
        return Ok(outcome);
    }

    /// RAII guard guaranteeing a cancelled `consolidate_once` future immediately
    /// aborts the `dream_runs` row and deletes its `dream_staging` entry.
    struct StagingGuard {
        store: Store,
        run_id: String,
        armed: bool,
    }

    impl StagingGuard {
        fn disarm(&mut self) {
            self.armed = false;
        }
    }

    impl Drop for StagingGuard {
        fn drop(&mut self) {
            if self.armed {
                let run_id = self.run_id.clone();
                let store = self.store.clone();
                let run = move || {
                    let _ = store.abort_staged_run(&run_id, "cancelled", now_ms());
                };
                if let Ok(handle) = tokio::runtime::Handle::try_current() {
                    if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread {
                        tokio::task::block_in_place(run);
                        return;
                    }
                }
                run();
            }
        }
    }

    let mut staging_guard = StagingGuard {
        store: store.clone(),
        run_id: plan.run_id.clone(),
        armed: true,
    };

    if !allow_remote {
        let run_id = plan.run_id.clone();
        let fail_store = store.clone();
        let _ = blocking(move || fail_store.fail_staged_run(&run_id, "offline_skipped", now_ms()))
            .await;
        staging_guard.disarm();
        return Ok(DreamOutcome {
            run_id: local_report.run_id,
            status: "committed",
            changed: local_report.changed,
            merged: local_report.exact_merged,
            ..Default::default()
        });
    }

    let raw = match ask(&card, plan.call()).await {
        Ok(raw) => raw,
        Err(err) => {
            let code = sanitize_error_code(&err);
            let run_id = plan.run_id.clone();
            let fail_store = store.clone();
            let _ = blocking(move || fail_store.fail_staged_run(&run_id, &code, now_ms())).await;
            staging_guard.disarm();
            return Err(err);
        }
    };

    let proposal = match store.validate_proposal(&plan, &raw) {
        Ok(p) => p,
        Err(err) => {
            let code = sanitize_error_code(&err);
            let run_id = plan.run_id.clone();
            let fail_store = store.clone();
            let _ = blocking(move || fail_store.fail_staged_run(&run_id, &code, now_ms())).await;
            staging_guard.disarm();
            return Err(err);
        }
    };

    let outcome =
        blocking(move || store.commit_consolidation(&plan, proposal, now_ms(), request)).await?;
    staging_guard.disarm();
    if wait && outcome.status == "aborted" {
        return Err("记忆已变更，请重新刷新".into());
    }
    Ok(DreamOutcome {
        changed: outcome.changed || local_report.changed,
        merged: outcome.merged + local_report.exact_merged,
        ..outcome
    })
}

pub(crate) async fn refresh(
    card: String,
    today: String,
    request: Option<u32>,
    overwrite_manual_impression: bool,
) -> Result<(), String> {
    request_tasks::run(request, async {
        let role = card.clone();
        let pending = blocking(move || Store::current()?.pending_observations(&role)).await?;
        for (conversation, through) in pending {
            while observe_once(
                conversation.clone(),
                card.clone(),
                today.clone(),
                request,
                Schedule::Refresh { through },
            )
            .await
            .map_err(|error| format!("提取新记忆失败：{error}"))?
            .has_more
            {}
        }
        consolidate(
            card,
            today,
            DreamMode::Manual,
            overwrite_manual_impression,
            true,
            request,
        )
        .await
        .map_err(|error| format!("更新核心印象失败：{error}"))?;
        Ok(())
    })
    .await
    .unwrap_or_else(|| Err("记忆刷新已取消".into()))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tokio::sync::Notify;

    use super::*;
    use crate::memory::group_observer::tests::{row, seed, Fixture, GROUP, ONE_FACT};

    #[tokio::test]
    async fn one_group_job_calls_once_and_fans_out_without_per_role_calls() {
        let (_temp, store) = Fixture::new();
        seed(&store);
        let calls = AtomicUsize::new(0);
        let running = Notify::new();
        let finish = Notify::new();
        let group = GROUP.to_owned();
        let first_store = store.clone();
        let first = observe_group_batches(
            group.clone(),
            true,
            None,
            move || Ok(first_store),
            async |_, _| {
                calls.fetch_add(1, Ordering::Relaxed);
                running.notify_one();
                finish.notified().await;
                Ok(Some(ONE_FACT.into()))
            },
        );
        let duplicate_store = store.clone();
        let duplicate = async {
            running.notified().await;
            let duplicate = observe_group_batches(
                group,
                false,
                None,
                move || Ok(duplicate_store),
                async |_, _| {
                    panic!("A group batch already in flight cannot call the model again");
                },
            );
            tokio::pin!(duplicate);
            tokio::select! {
                biased;
                _ = &mut duplicate => panic!("The overlapping trigger must wait for the watermark"),
                _ = std::future::ready(()) => finish.notify_one(),
            }
            duplicate.await
        };
        let (first, duplicate) = tokio::join!(first, duplicate);
        assert!(first.unwrap().committed);
        assert!(!duplicate.unwrap().committed);
        let repeat_store = store.clone();
        let repeated = observe_group_batches(
            GROUP.into(),
            true,
            None,
            move || Ok(repeat_store),
            async |_, _| {
                panic!("The watermark must advance through the processed batch");
            },
        )
        .await
        .unwrap();
        assert!(!repeated.committed);
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        let copies = store
            .read_with(|db| {
                Ok(db.query_row(
            "SELECT count(*) FROM memories WHERE source_scope='group:group_observer_fixture'",
            [],
            |row| row.get::<_, u32>(0),
        )?)
            })
            .unwrap();
        assert_eq!(copies, 2);
    }

    #[tokio::test]
    async fn overlapping_group_trigger_observes_messages_added_during_first_call() {
        let (_temp, store) = Fixture::new();
        seed(&store);
        let running = Notify::new();
        let finish = Notify::new();
        let first_store = store.clone();
        let first = observe_group_batches(
            GROUP.into(),
            true,
            None,
            move || Ok(first_store),
            async |_, _| {
                running.notify_one();
                finish.notified().await;
                Ok(Some(ONE_FACT.into()))
            },
        );
        let next = async {
            running.notified().await;
            store.write_with(|db| {
                for position in 8..=17 {
                    let speaker = (position != 8).then_some("a");
                    row(db, position, speaker, "周三我固定游泳。", None, false)?;
                }
                Ok(())
            }).unwrap();
            let next_store = store.clone();
            let next = observe_group_batches(
                GROUP.into(),
                false,
                None,
                move || Ok(next_store),
                async |_, call| {
                    let messages = call.data["new_messages"].as_array().unwrap();
                    assert_eq!(messages.len(), 10);
                    assert_eq!(messages[0]["id"], "m8");
                    assert_eq!(messages[9]["id"], "m17");
                    Ok(Some("{}".into()))
                },
            );
            tokio::pin!(next);
            tokio::select! {
                biased;
                _ = &mut next => panic!("A trigger for newly eligible messages must wait"),
                _ = std::future::ready(()) => finish.notify_one(),
            }
            next.await
        };
        let (first, next) = tokio::join!(first, next);
        assert!(first.unwrap().committed);
        assert!(next.unwrap().committed);
    }

    #[tokio::test]
    async fn group_observer_drains_backlog_until_provider_failure_and_preserves_cursor() {
        let (_temp, store) = Fixture::new();
        seed(&store);
        store
            .write_with(|db| {
                for position in 8..=80 {
                    row(db, position, None, "哈哈。", None, false)?;
                }
                row(db, 81, None, "周三我固定游泳。", None, false)?;
                row(db, 82, Some("a"), "一起游泳。", None, false)
            })
            .unwrap();
        let calls = AtomicUsize::new(0);
        let failing_store = store.clone();
        let failed = observe_group_batches(
            GROUP.into(),
            true,
            None,
            move || Ok(failing_store),
            async |_, call| {
                let index = calls.fetch_add(1, Ordering::Relaxed);
                let first = &call.data["new_messages"][0]["id"];
                match index {
                    0 => {
                        assert_eq!(first, "m1");
                        Ok(Some(ONE_FACT.into()))
                    }
                    1 => {
                        assert_eq!(first, "m81");
                        Err("test provider failure".into())
                    }
                    _ => panic!("A failed segment must not retry within a trigger"),
                }
            },
        )
        .await;
        assert_eq!(failed.unwrap_err(), "test provider failure");
        assert_eq!(calls.load(Ordering::Relaxed), 2);
        let cursor = || {
            store.read_with(|db| {
                Ok(db.query_row("SELECT observed_position FROM chat_groups", [], |row| {
                    row.get::<_, i64>(0)
                })?)
            }).unwrap()
        };
        assert_eq!(cursor(), 80);
        let retry_store = store.clone();
        let retry = observe_group_batches(
            GROUP.into(),
            true,
            None,
            move || Ok(retry_store),
            async |_, call| {
                assert_eq!(call.data["new_messages"][0]["id"], "m81");
                Ok(Some("{}".into()))
            },
        )
        .await
        .unwrap();
        assert!(retry.committed);
        assert!(!retry.has_more);
        assert_eq!(cursor(), 82);
    }
}
