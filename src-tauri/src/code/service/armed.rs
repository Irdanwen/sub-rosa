//! A code runtime is followed only when its plugin presented itself (L248,
//! ADR-0142): the spawn's coordinates, the plugin's presentation
//! (`/plugin/armed`) and the wait a session makes for it.

use super::{http, lock, spawn_named, spawn_of, SPAWNS};
use serde_json::json;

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

/// Says `spawn`'s plugin presented itself, as its route does (tests).
#[cfg(all(test, target_os = "macos"))]
pub(crate) fn note_armed_for_tests(spawn: &str) {
    note_armed(spawn);
}

/// Whether the plugin of `spawn` has presented itself.
#[must_use]
pub fn is_armed(spawn: &str) -> bool {
    lock(&SPAWNS).get(spawn).is_some_and(|known| known.armed)
}

/// How long a start waits for its runtime's plugin to present itself once
/// the runtime answers (L248): the plugin loads with the runtime, so this is
/// slack for a loaded machine, not a wait.
pub const ARMED_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// What every start of a code runtime asks once the runtime answers: its
/// plugin presented itself within `limit`, or the reason the start must end
/// (Hermes logs a plugin that fails to load and goes on without it, so a
/// runtime that answers is not a runtime that is ruled). The sentence is
/// the person's, not the runtime's.
pub async fn require_armed(spawn: &str, limit: std::time::Duration) -> Result<(), String> {
    if await_armed(spawn, limit).await {
        Ok(())
    } else {
        Err(unarmed_reason())
    }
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

/// `POST /plugin/armed`: only a runtime's own token, and only with its rules
/// and its timeline in place.
pub(super) fn route(request: &http::Request, own_token: &str) -> (u16, serde_json::Value) {
    let Some(Some(spawn)) = spawn_of(request, own_token) else {
        return (
            403,
            json!({"error": "only a runtime's plugin presents itself"}),
        );
    };
    let Ok(body) = serde_json::from_slice::<Armed>(&request.body) else {
        return (
            400,
            json!({"error": "a plugin presents itself with what it holds"}),
        );
    };
    if body.rules && body.timeline {
        note_armed(&spawn);
    }
    (200, json!({"armed": body.rules && body.timeline}))
}
