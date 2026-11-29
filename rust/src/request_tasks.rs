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

pub(crate) fn start() -> u32 {
    let mut tasks = TASKS.lock().unwrap_or_else(|error| error.into_inner());
    let mut id = tasks.next.wrapping_add(1);
    while tasks.active.contains_key(&id) {
        id = id.wrapping_add(1);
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

/// Dropping the selected operation drops the pending HTTP send/response future.
pub(crate) async fn run<T>(id: Option<u32>, operation: impl Future<Output = T>) -> Option<T> {
    let Some(id) = id else {
        return Some(operation.await);
    };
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
