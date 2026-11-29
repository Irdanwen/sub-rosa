//! The spec a person reads, held in the app's memory and never on disk
//! (lot C8.4, second pass, M4): the row keeps prints and places only. Lost
//! with the process, on purpose (ADR-0038's transience): the person asks
//! for a new proposal after a restart.

use std::collections::{HashMap, VecDeque};
use std::sync::{LazyLock, Mutex};

use super::spec::Admitted;

/// The most specs held at once.
pub const MAX_HELD: usize = 32;

#[derive(Default)]
struct Held {
    by_task: HashMap<String, Admitted>,
    order: VecDeque<String>,
}

static HELD: LazyLock<Mutex<Held>> = LazyLock::new(|| Mutex::new(Held::default()));

fn held() -> std::sync::MutexGuard<'static, Held> {
    HELD.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Holds `admitted` (already masked) for the task `task_id`.
pub fn hold(task_id: &str, admitted: Admitted) {
    let mut held = held();
    if held.by_task.insert(task_id.to_string(), admitted).is_none() {
        held.order.push_back(task_id.to_string());
    }
    while held.order.len() > MAX_HELD {
        if let Some(oldest) = held.order.pop_front() {
            held.by_task.remove(&oldest);
        }
    }
}

/// The spec held for `task_id`, if this process still holds it.
#[must_use]
pub fn of(task_id: &str) -> Option<Admitted> {
    held().by_task.get(task_id).cloned()
}
