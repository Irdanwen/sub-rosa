//! The model a run is written on: the author a verdict must differ from.
//! Noted where a run begins, read where the router is asked.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

static AUTHORS: LazyLock<Mutex<HashMap<String, String>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Notes that `run_id` is written by `model`.
pub fn note(run_id: &str, model: &str) {
    if run_id.is_empty() || model.trim().is_empty() {
        return;
    }
    AUTHORS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(run_id.to_string(), model.trim().to_string());
}

/// The author of `run_id`, if noted.
#[must_use]
pub fn of(run_id: &str) -> Option<String> {
    AUTHORS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(run_id)
        .cloned()
}

/// Forgets what this process noted of `run_id`, as a restart does (tests).
#[cfg(test)]
pub(crate) fn forget(run_id: &str) {
    AUTHORS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(run_id);
}
