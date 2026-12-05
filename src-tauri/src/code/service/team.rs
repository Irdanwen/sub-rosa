//! The team's two seams of the code service (lot C7.1): the spawn of a
//! command, and a session's standing.

use super::*;

/// The spawn `apply_env` named on `command`, for the team (lot C7.1),
/// which marks its runtime before it starts.
#[must_use]
pub fn spawn_of_command(command: &std::process::Command) -> Option<String> {
    spawn_named(command)
}

/// A session's standing in a team (lot C7.1): asked with the spawn of the
/// request's token, and the runs that follow the session by its own id or
/// through its lineage (which may only make it stricter).
pub(super) fn team_standing(
    request: &http::Request,
    own: &str,
    session: &str,
    lineage: &[String],
) -> crate::code::team::guard::Standing {
    let caller = spawn_of(request, own).flatten();
    let mut runs: Vec<String> = Vec::new();
    if let Some(run) = run_for(session) {
        runs.push(run.run_id.clone());
    }
    if let Some(run) = lookup(lineage) {
        runs.push(run.run_id.clone());
    }
    if let Some(run_id) = crate::code::guard::run_following(lineage) {
        runs.push(run_id);
    }
    crate::code::team::guard::standing(caller.as_deref(), session, &runs)
}
