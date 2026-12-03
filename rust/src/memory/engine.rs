use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::Duration;

use tokio::sync::watch;

use crate::api::character_memory::MemoryMaintenanceDto;
use crate::api::chat_completion::complete_memory_json;
use crate::request_tasks;

use super::model::{ModelCall, ObserverMode, Reflected};
use super::{now_ms, Store};

#[derive(Clone, Hash, PartialEq, Eq)]
enum Job {
    Observe(String),
    Reflect(String),
}

static JOBS: LazyLock<Mutex<HashMap<Job, watch::Sender<()>>>> = LazyLock::new(Mutex::default);

fn jobs() -> MutexGuard<'static, HashMap<Job, watch::Sender<()>>> {
    JOBS.lock().unwrap_or_else(|error| error.into_inner())
}

struct Flight(Job);

impl Flight {
    async fn acquire(job: Job, wait: bool) -> Option<Self> {
        loop {
            let mut finished = {
                let mut jobs = jobs();
                if let Some(flight) = jobs.get(&job) {
                    if !wait {
                        return None;
                    }
                    flight.subscribe()
                } else {
                    jobs.insert(job.clone(), watch::channel(()).0);
                    return Some(Self(job));
                }
            };
            // Dropping the flight closes its channel, including on cancellation.
            let _ = finished.changed().await;
        }
    }
}

impl Drop for Flight {
    fn drop(&mut self) {
        jobs().remove(&self.0);
    }
}

async fn ask(card: &str, call: ModelCall) -> Result<String, String> {
    static BACKGROUND: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    let _permit = BACKGROUND.acquire().await.map_err(|_| "后台整理已停止")?;
    complete_memory_json(card, call.system, call.data.to_string(), call.max_tokens).await
}

pub(crate) async fn observe(
    conversation: String,
    card: String,
    today: String,
    request: Option<u32>,
    flush_tail: bool,
) -> Result<MemoryMaintenanceDto, String> {
    request_tasks::run(
        request,
        observe_once(
            conversation,
            card,
            today,
            request,
            Observation::Scheduled { flush_tail },
        ),
    )
    .await
    .unwrap_or_else(|| Ok(MemoryMaintenanceDto::default()))
}

#[derive(Clone, Copy)]
enum Observation {
    Scheduled { flush_tail: bool },
    Refresh { through: u32 },
}

async fn observe_once(
    conversation: String,
    card: String,
    today: String,
    request: Option<u32>,
    observation: Observation,
) -> Result<MemoryMaintenanceDto, String> {
    let _flight = Flight::acquire(Job::Observe(conversation.clone()), true).await;
    let (store, delay) = tokio::task::spawn_blocking({
        let conversation = conversation.clone();
        let card = card.clone();
        move || {
            let store = Store::current()?;
            let delay = match observation {
                Observation::Scheduled { .. } => {
                    store.observer_delay(&conversation, &card, now_ms())?
                }
                Observation::Refresh { .. } => 0,
            };
            Ok::<_, Box<dyn std::error::Error + Send + Sync>>((store, delay))
        }
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| error.to_string())?;
    if delay > 0 {
        tokio::time::sleep(Duration::from_millis(delay)).await;
    }
    let model_card = card.clone();
    let selected = tokio::task::spawn_blocking(move || {
        let at = now_ms();
        let through = match observation {
            Observation::Scheduled { flush_tail } => {
                let threshold = crate::api::provider_config::memory_context_threshold(&card)?;
                if let Some(plan) =
                    store.prepare_observer(&conversation, &card, &today, at, threshold)?
                {
                    return Ok((store, Some(plan)));
                }
                flush_tail.then_some(u32::MAX)
            }
            Observation::Refresh { through } => Some(through),
        };
        let plan = store.prepare_incremental(&conversation, &card, &today, at, through)?;
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>((store, plan))
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| error.to_string())?;
    let (store, Some(plan)) = selected else {
        return Ok(MemoryMaintenanceDto::default());
    };
    let input = plan.input();
    let result = if let Some(call) = input.call() {
        input.validate(&ask(&model_card, call).await?)?
    } else {
        input.preserve()
    };
    tokio::task::spawn_blocking(move || {
        let (committed, has_more, reflection_due) = store
            .commit_observer(&plan, result, now_ms(), request)
            .map_err(|error| error.to_string())?;
        if matches!(observation, Observation::Refresh { .. }) && !committed {
            return Err("对话已变更，请重新刷新".into());
        }
        Ok(MemoryMaintenanceDto {
            committed,
            // The last archive batch can leave an observable raw tail.
            has_more: committed && (has_more || matches!(plan.mode, ObserverMode::Archive { .. })),
            reflection_due,
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

pub(crate) async fn refresh(
    card: String,
    today: String,
    request: Option<u32>,
) -> Result<(), String> {
    request_tasks::run(request, async {
        let pending = tokio::task::spawn_blocking({
            let card = card.clone();
            move || Store::current()?.pending_observations(&card)
        })
        .await
        .map_err(|_| "无法读取待观察的对话".to_owned())?
        .map_err(|_| "无法读取待观察的对话".to_owned())?;
        for (conversation, through) in pending {
            loop {
                let result = observe_once(
                    conversation.clone(),
                    card.clone(),
                    today.clone(),
                    request,
                    Observation::Refresh { through },
                )
                .await
                .map_err(|error| format!("提取新记忆失败：{error}"))?;
                if !result.has_more {
                    break;
                }
            }
        }
        reflect_once(card, today, true, true, true, request)
            .await
            .map_err(|error| format!("更新核心印象失败：{error}"))?;
        Ok(())
    })
    .await
    .unwrap_or_else(|| Err("记忆刷新已取消".into()))
}

pub(crate) async fn reflect(
    card: String,
    today: String,
    idle: bool,
    force: bool,
    allow_remote: bool,
    request: Option<u32>,
) -> Result<bool, String> {
    request_tasks::run(
        request,
        reflect_once(card, today, idle, force, allow_remote, request),
    )
    .await
    .unwrap_or(Ok(false))
}

async fn reflect_once(
    card: String,
    today: String,
    idle: bool,
    force: bool,
    allow_remote: bool,
    request: Option<u32>,
) -> Result<bool, String> {
    let Some(_flight) = Flight::acquire(Job::Reflect(card.clone()), force).await else {
        return Ok(false);
    };
    let model_card = card.clone();
    let (store, plan) = tokio::task::spawn_blocking(move || {
        let store = Store::current()?;
        let plan = store.prepare_reflector(&card, &today, now_ms(), idle, force)?;
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>((store, plan))
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| error.to_string())?;
    let Some(plan) = plan else { return Ok(false) };
    if force && plan.manual && plan.notes.is_empty() {
        return Ok(false);
    }
    let result = if plan.notes.is_empty() {
        Reflected {
            impression: (!plan.manual || plan.force).then(String::new),
            retire: Vec::new(),
        }
    } else if allow_remote {
        plan.validate(&ask(&model_card, plan.call()).await?)?
    } else {
        return Ok(false);
    };
    let unresolved = result.impression.is_none() && (!plan.manual || plan.force);
    tokio::task::spawn_blocking(move || {
        let committed = store
            .commit_reflector(&plan, result, now_ms(), request)
            .map_err(|error| error.to_string())?;
        if !committed && force {
            return Err("记忆已变更，请重新刷新".into());
        }
        if unresolved && force {
            return Err("笔记已整理，但核心印象未通过校验".into());
        }
        Ok(committed)
    })
    .await
    .map_err(|error| error.to_string())?
}
