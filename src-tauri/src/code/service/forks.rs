//! Forks of a chat in Code mode (ADR-0153 addendum): a fork is followed by
//! the run of its source, and is never a session of the run's own
//! (`sessions_of` lists the chats the run was made for).

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

/// Forks, by the chat each forks.
static FORKS: LazyLock<Mutex<HashMap<String, String>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(super) fn forks() -> std::sync::MutexGuard<'static, HashMap<String, String>> {
    FORKS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The fork `branch` follows the run of `source`, while that chat is followed.
pub fn alias_branch(branch: &str, source: &str) {
    if branch != source {
        forks().insert(branch.to_string(), source.to_string());
    }
}
