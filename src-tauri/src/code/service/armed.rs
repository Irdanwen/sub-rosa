//! A code runtime is followed only when its plugin presented itself (L248,
//! ADR-0142): the spawn's coordinates, the plugin's presentation
//! (`/plugin/armed`) and the wait a session makes for it.

use super::{lock, spawn_named, SPAWNS};

/// Why a code run's runtime is not started: it was handed no coordinates,
/// so its plugin could run no rule and keep no step. One sentence for the
/// person, said by every place that starts a code runtime.
#[must_use]
pub fn unarmed_reason() -> String {
    crate::tr!("This Code session was not started: the code rules could not be set up for it, so nothing it did would have been checked or recorded. Quit and reopen Sub Rosa, then try again.")
}

/// The refusal a code run's start makes when `command`, prepared by
/// `apply_env`, carries no coordinates (L248): `Some(reason)` is a start
/// that must not happen. Fails closed: the check is on the command itself,
/// so a new way for the hand-over to fail is refused too.
#[must_use]
pub fn refusal_unarmed(command: &std::process::Command) -> Option<String> {
    spawn_named(command).is_none().then(unarmed_reason)
}

/// The plugin of `spawn` presented itself.
pub(super) fn note_armed(spawn: &str) {
    lock(&SPAWNS).entry(spawn.to_string()).or_default().armed = true;
}

/// Whether the plugin of `spawn` has presented itself.
#[must_use]
pub fn is_armed(spawn: &str) -> bool {
    lock(&SPAWNS).get(spawn).is_some_and(|known| known.armed)
}

/// Waits until the plugin of `spawn` presents itself, at most `limit`: a
/// runtime whose plugin never does (not loaded, no rules or no timeline
/// registered, the service not reached) is not armed, and the session that
/// asked ends instead of running unruled (L248).
pub async fn await_armed(spawn: &str, limit: std::time::Duration) -> bool {
    let until = std::time::Instant::now() + limit;
    loop {
        if is_armed(spawn) {
            return true;
        }
        if std::time::Instant::now() >= until {
            return false;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

/// What the plugin says of itself when it presents itself.
#[derive(serde::Deserialize)]
pub(super) struct Armed {
    /// `pre_tool_call` (the rules' gate) is registered.
    #[serde(default)]
    pub(super) rules: bool,
    /// The step timeline's middleware is registered.
    #[serde(default)]
    pub(super) timeline: bool,
}
