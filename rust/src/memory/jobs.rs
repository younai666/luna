use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use tokio::sync::{watch, Semaphore};

use crate::api::character_memory::MemoryMaintenanceDto;
use crate::api::chat_completion::complete_memory_json;
use crate::api::provider_config::memory_context_threshold;
use crate::request_tasks;

use super::observer::{Mode, ModelCall};
use super::portrait::Reflection;
use super::store::DbResult;
use super::{now_ms, Store};

#[derive(Clone, Hash, PartialEq, Eq)]
enum Job {
    Observe(String),
    Reflect(String),
}

static FLIGHTS: LazyLock<Mutex<HashMap<Job, watch::Sender<()>>>> = LazyLock::new(Mutex::default);
static PROVIDER_SLOTS: Semaphore = Semaphore::const_new(2);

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
        .map_err(|error| error.to_string())
}

async fn ask(card: &str, call: ModelCall) -> Result<String, String> {
    let _slot = PROVIDER_SLOTS
        .acquire()
        .await
        .expect("memory request semaphore");
    complete_memory_json(card, call.system, call.data.to_string(), call.max_tokens).await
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
    let Some(_flight) = Flight::claim(Job::Reflect(card.clone()), force).await else {
        return Ok(false);
    };
    let model_card = card.clone();
    let (store, plan) = blocking(move || {
        let store = Store::current()?;
        let plan = store.portrait(&card, &today, idle, force)?;
        Ok((store, plan))
    })
    .await?;
    let Some(plan) = plan else {
        return Ok(false);
    };
    let reflection = if plan.notes.is_empty() {
        Reflection {
            impression: Some(String::new()),
            sources: Vec::new(),
        }
    } else if allow_remote {
        plan.validate(&ask(&model_card, plan.call()).await?)?
    } else {
        return Ok(false);
    };
    let committed =
        blocking(move || store.commit_portrait(&plan, reflection, now_ms(), request)).await?;
    if force && !committed {
        return Err("记忆已变更，请重新刷新".into());
    }
    Ok(committed)
}

pub(crate) async fn refresh(
    card: String,
    today: String,
    request: Option<u32>,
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
        reflect_once(card, today, true, true, true, request)
            .await
            .map_err(|error| format!("更新核心印象失败：{error}"))?;
        Ok(())
    })
    .await
    .unwrap_or_else(|| Err("记忆刷新已取消".into()))
}
