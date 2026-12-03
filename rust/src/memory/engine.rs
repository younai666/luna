use std::collections::HashSet;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::Duration;

use crate::api::character_memory::MemoryMaintenanceDto;
use crate::api::chat_completion::complete_memory_json;
use crate::request_tasks;

use super::model::{ModelCall, Reflected};
use super::{now_ms, Store};

#[derive(Clone, Hash, PartialEq, Eq)]
enum Job {
    Observe(String),
    Reflect(String),
}

static JOBS: LazyLock<Mutex<HashSet<Job>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

fn jobs() -> MutexGuard<'static, HashSet<Job>> {
    JOBS.lock().unwrap_or_else(|error| error.into_inner())
}

struct Flight(Job);

impl Flight {
    fn begin(job: Job) -> Option<Self> {
        jobs().insert(job.clone()).then(|| Self(job))
    }
}

impl Drop for Flight {
    fn drop(&mut self) {
        jobs().remove(&self.0);
    }
}

async fn ask(call: ModelCall) -> Result<String, String> {
    static BACKGROUND: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    let _permit = BACKGROUND.acquire().await.map_err(|_| "后台整理已停止")?;
    complete_memory_json(call.system, call.data.to_string(), call.max_tokens).await
}

pub(crate) async fn observe(
    conversation: String,
    card: String,
    today: String,
    request: Option<u32>,
) -> Result<MemoryMaintenanceDto, String> {
    let Some(_flight) = Flight::begin(Job::Observe(conversation.clone())) else {
        return Ok(MemoryMaintenanceDto::default());
    };
    request_tasks::run(request, async {
        let (store, delay) = tokio::task::spawn_blocking({
            let conversation = conversation.clone();
            let card = card.clone();
            move || {
                let store = Store::current()?;
                let delay = store.observer_delay(&conversation, &card, now_ms())?;
                Ok::<_, Box<dyn std::error::Error + Send + Sync>>((store, delay))
            }
        })
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())?;
        if delay > 0 {
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
        let selected = tokio::task::spawn_blocking(move || {
            let threshold = crate::api::provider_config::memory_context_threshold();
            let plan = store.prepare_observer(&conversation, &card, &today, now_ms(), threshold)?;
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
            input.validate(&ask(call).await?)?
        } else {
            input.preserve()
        };
        tokio::task::spawn_blocking(move || {
            let (committed, has_more, reflection_due) = store
                .commit_observer(&plan, result, now_ms(), request)
                .map_err(|error| error.to_string())?;
            Ok(MemoryMaintenanceDto {
                committed,
                has_more,
                reflection_due,
            })
        })
        .await
        .map_err(|error| error.to_string())?
    })
    .await
    .unwrap_or_else(|| Ok(MemoryMaintenanceDto::default()))
}

pub(crate) async fn reflect(
    card: String,
    today: String,
    idle: bool,
    force: bool,
    allow_remote: bool,
    request: Option<u32>,
) -> Result<bool, String> {
    let Some(_flight) = Flight::begin(Job::Reflect(card.clone())) else {
        return if force {
            Err("核心印象正在整理".into())
        } else {
            Ok(false)
        };
    };
    request_tasks::run(request, async {
        let (store, plan) = tokio::task::spawn_blocking(move || {
            let store = Store::current()?;
            let plan = store.prepare_reflector(&card, &today, now_ms(), idle, force)?;
            Ok::<_, Box<dyn std::error::Error + Send + Sync>>((store, plan))
        })
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())?;
        let Some(plan) = plan else { return Ok(false) };
        let result = if plan.notes.is_empty() {
            Reflected {
                impression: (!plan.manual || plan.force).then(String::new),
                retire: Vec::new(),
            }
        } else if allow_remote {
            plan.validate(&ask(plan.call()).await?)?
        } else {
            return Ok(false);
        };
        tokio::task::spawn_blocking(move || {
            let committed = store
                .commit_reflector(&plan, result, now_ms(), request)
                .map_err(|error| error.to_string())?;
            if !committed && force {
                return Err("记忆已变更，请重新刷新".into());
            }
            Ok(committed)
        })
        .await
        .map_err(|error| error.to_string())?
    })
    .await
    .unwrap_or(Ok(false))
}
