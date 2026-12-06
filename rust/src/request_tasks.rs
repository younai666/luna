use std::collections::HashMap;
use std::future::Future;
use std::sync::{LazyLock, Mutex};

use tokio::sync::watch;

#[derive(Default)]
struct Tasks {
    next: u32,
    active: HashMap<u32, watch::Sender<bool>>,
}

static TASKS: LazyLock<Mutex<Tasks>> = LazyLock::new(|| Mutex::new(Tasks::default()));
static PROCESS_ID: LazyLock<String> =
    LazyLock::new(|| format!("{:016x}", crate::proactive_engine::secure_random_u64()));

pub(crate) fn process_id() -> &'static str {
    &PROCESS_ID
}

struct ActiveGuard(u32);

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        cancel(self.0);
    }
}

pub(crate) fn start() -> u32 {
    let mut tasks = TASKS.lock().unwrap_or_else(|error| error.into_inner());
    let start = tasks.next.wrapping_add(1);
    let mut id = start;
    while tasks.active.contains_key(&id) {
        id = id.wrapping_add(1);
        assert_ne!(id, start, "no available request task IDs");
    }
    tasks.next = id;
    tasks.active.insert(id, watch::channel(false).0);
    id
}

pub(crate) fn cancel(id: u32) {
    if let Some(sender) = TASKS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .active
        .remove(&id)
    {
        sender.send_replace(true);
    }
}

pub(crate) fn subscribe(id: u32) -> Option<watch::Receiver<bool>> {
    TASKS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .active
        .get(&id)
        .map(watch::Sender::subscribe)
}

pub(crate) fn cancelled(id: Option<u32>) -> bool {
    id.is_some_and(|id| subscribe(id).is_none())
}

pub(crate) fn commit_if_active<T>(id: Option<u32>, commit: impl FnOnce() -> T) -> Option<T> {
    match id {
        Some(id) => {
            // A SQLite transaction has already prepared its writes. Order the
            // durable commit and cancellation under the same request lock.
            let tasks = TASKS.lock().unwrap_or_else(|error| error.into_inner());
            tasks.active.contains_key(&id).then(commit)
        }
        None => Some(commit()),
    }
}

/// Dropping the selected operation drops the pending HTTP send/response future.
pub(crate) async fn run<T>(id: Option<u32>, operation: impl Future<Output = T>) -> Option<T> {
    let Some(id) = id else {
        return Some(operation.await);
    };
    let _guard = ActiveGuard(id);
    let mut state = subscribe(id)?;
    if *state.borrow() {
        return None;
    }
    tokio::select! {
        biased;
        _ = state.changed() => None,
        value = operation => Some(value),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn run_cleans_up_active_task_on_completion_and_early_drop() {
        let completed = start();
        assert!(!cancelled(Some(completed)));
        assert_eq!(run(Some(completed), async { 42 }).await, Some(42));
        assert!(cancelled(Some(completed)));

        let dropped = start();
        assert!(!cancelled(Some(dropped)));
        tokio::select! {
            biased;
            _ = run(Some(dropped), std::future::pending::<()>()) => unreachable!(),
            _ = tokio::task::yield_now() => {}
        }
        assert!(cancelled(Some(dropped)));
    }
}
