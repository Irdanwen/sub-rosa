//! The places of the Code mode runtimes (lot C7.6, pass 2): a chat's own
//! and a team's turns count together under [`MAX_CODE_RUNTIMES`], and one
//! place is always left to a chat. Moved out of `code_runtime.rs` as is.

use std::sync::Mutex;

use super::{admits, lock, purge_dead, start_lock, MAX_CODE_RUNTIMES, RUNTIMES};
use crate::domain::types::AppError;

/// Whether a chat's runtime may start with `chats` running and `team` held
/// by a team's turns: the two count together (lot C7.6, pass 2).
pub(crate) fn chat_admits(chats: usize, team: usize) -> bool {
    admits(chats + team)
}

/// The most runtimes a team's turns hold at once (lot C7.6, pass 2): one
/// place is always left to a chat in Code mode, so a team never starves the
/// chat the person has open, and the two together never pass
/// [`MAX_CODE_RUNTIMES`].
pub(crate) const MAX_TEAM_RUNTIMES: usize = MAX_CODE_RUNTIMES - 1;

/// A test that holds or counts the runtime places holds this first: the
/// places are the process's, and two such tests would see one another's.
#[cfg(test)]
pub(crate) static TEST_PLACES: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The runtimes of the team's turns running now: counted with the chats'.
static TEAM_PLACES: Mutex<usize> = Mutex::new(0);

/// How many runtimes a team's turns hold now.
#[must_use]
pub(crate) fn team_runtimes() -> usize {
    *lock(&TEAM_PLACES)
}

/// Whether a team's turn may have a runtime now: the team holds fewer than
/// [`MAX_TEAM_RUNTIMES`], and with the chats' own the total is under
/// [`MAX_CODE_RUNTIMES`].
#[must_use]
pub(crate) fn team_admits(chats: usize, team: usize) -> bool {
    team < MAX_TEAM_RUNTIMES && admits(chats + team)
}

/// The chats' runtimes that still run (a dead one frees its place, D12).
fn chats_running() -> usize {
    let mut map = lock(&RUNTIMES);
    map.values_mut()
        .filter_map(|runtime| matches!(runtime.child.try_wait(), Ok(None)).then_some(()))
        .count()
}

/// The runtimes that hold the places now: `(chats, team)`. What the surface
/// says when a team's turn waits for a place (lot C7.6, pass 3).
#[must_use]
pub(crate) fn places() -> (usize, usize) {
    (chats_running(), team_runtimes())
}

/// Whether a chat's runtime may start now: the chats' own and the team's
/// turns are counted together. The refusal is what the person is told.
///
/// # Errors
///
/// No place is free: the chats hold them, or a team's turn holds one.
pub(crate) fn chat_start_admitted() -> Result<(), AppError> {
    let team = team_runtimes();
    if chat_admits(lock(&RUNTIMES).len(), team) {
        return Ok(());
    }
    Err(if team > 0 {
        AppError::new(
            "code_runtime_limit",
            "A team's turn holds a place that this chat needs. Wait for the turn to end, or turn Code mode off in the other chat, then send this message again.",
        )
    } else {
        AppError::new(
            "code_runtime_limit",
            "Two chats in Code mode already run. Turn Code mode off in one of them, then send this message again.",
        )
    })
}

/// Whether a team's turn would have a place right now (read, not taken).
#[must_use]
pub(crate) fn team_has_place() -> bool {
    team_admits(chats_running(), team_runtimes())
}

/// A place a team's turn holds, given back when it drops.
pub(crate) struct TeamPlace;

impl Drop for TeamPlace {
    fn drop(&mut self) {
        let mut places = lock(&TEAM_PLACES);
        *places = places.saturating_sub(1);
    }
}

/// Takes a place for a team's turn, under the same lock a chat's start
/// holds, so the two never both take the last one. `None`: no place now.
pub(crate) async fn take_team_place() -> Option<TeamPlace> {
    let _starts = start_lock().await;
    purge_dead();
    let chats = chats_running();
    let mut places = lock(&TEAM_PLACES);
    if !team_admits(chats, *places) {
        return None;
    }
    *places += 1;
    Some(TeamPlace)
}
