//! The fork of a chat in Code mode (lot X2, second pass, ADR-0153 addendum).
//!
//! The runtime makes the fork in its run's own home, so the fork is a chat of
//! that run: it is served by its source's runtime, in its source's jail, under
//! its source's folder trust and rules, and what it changes is the run's
//! changes. The app keeps one small file per fork in its own data folder,
//! which no jail opens (`code-branches/`): which chat it forks, and on which
//! run. A file is believed only while its source's record still names that
//! run: when Code mode stops or the run changes, the fork is an ordinary chat
//! again and its file means nothing.
//!
//! A fork is always filed under the first chat of the lineage (the root), so a
//! fork of a fork follows the same run and never a chain.
//!
//! Only the app writes these files, from the window's own statement that it
//! made the fork (`code_meeting_branched`). A forged file could only send a
//! chat to the runtime of a run that is already followed; it opens nothing the
//! run's own chat does not have.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{load_record, store_raw, Record};
use crate::domain::types::AppError;

/// The records' folder in the app's data folder.
pub(crate) const DIR: &str = "code-branches";

/// The most forks one run keeps: a run's export (`code_handoff::MAX_SESSIONS`)
/// carries a conversation, its compressions and every fork.
pub(crate) const MAX_BRANCHES: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Mark {
    version: u32,
    /// The fork's stored session id.
    branch: String,
    /// The chat of the run it forks (the root, never another fork).
    source: String,
    run_id: String,
}

const VERSION: u32 = 1;

/// What a fork follows: its source chat and the run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Followed {
    pub(crate) source: String,
    pub(crate) run_id: String,
}

fn dir(data_dir: &Path) -> PathBuf {
    data_dir.join(DIR)
}

fn file(data_dir: &Path, branch: &str) -> Option<PathBuf> {
    crate::hermes_bridge::session_owner::valid_session_id(branch).ok()?;
    let hash = super::tree::sha(branch.as_bytes());
    Some(dir(data_dir).join(format!("{}.json", &hash[..32])))
}

fn read(path: &Path) -> Option<Mark> {
    let mark: Mark = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    (mark.version == VERSION).then_some(mark)
}

/// The run a chat's own record names, read where nothing resolves forks.
fn own_run(data_dir: &Path, session_id: &str) -> Option<String> {
    match load_record(&store_raw(data_dir, session_id)) {
        Ok(Some(Record::Timeline(review))) => Some(review.run_id),
        _ => None,
    }
}

/// The chat `branch` is a fork of, while its source is still in Code mode on
/// the run the fork was made in. A chat with a Code mode record of its own is
/// nobody's fork.
pub(crate) fn followed(data_dir: &Path, branch: &str) -> Option<Followed> {
    let mark = read(&file(data_dir, branch)?)?;
    if mark.branch != branch || mark.source == branch {
        return None;
    }
    if own_run(data_dir, branch).is_some() {
        return None;
    }
    (own_run(data_dir, &mark.source)? == mark.run_id).then_some(Followed {
        source: mark.source,
        run_id: mark.run_id,
    })
}

/// The chat whose Code mode serves `session_id`: its source for a fork, the
/// chat itself otherwise.
pub(crate) fn root_of(data_dir: &Path, session_id: &str) -> String {
    followed(data_dir, session_id)
        .map_or_else(|| session_id.to_string(), |followed| followed.source)
}

/// The forks of `source` made in its run `run_id`, by id, whatever its record
/// says now: a home being given back must carry them with it.
pub(crate) fn of_run(data_dir: &Path, source: &str, run_id: &str) -> Vec<String> {
    let mut found: Vec<String> = std::fs::read_dir(dir(data_dir))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| read(&entry.path()))
        .filter(|mark| mark.source == source && mark.run_id == run_id)
        .map(|mark| mark.branch)
        .collect();
    found.sort();
    found.dedup();
    found.truncate(MAX_BRANCHES);
    found
}

/// Every fork that follows a run now, with the chat it forks: what the list
/// of chats adds to the two homes (ADR-0153 addendum).
pub(crate) fn followed_all(data_dir: &Path) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = std::fs::read_dir(dir(data_dir))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| read(&entry.path()))
        .filter_map(|mark| followed(data_dir, &mark.branch).map(|f| (mark.branch, f.source)))
        .collect();
    found.sort();
    found.dedup();
    found
}

fn limit_refusal() -> AppError {
    AppError::new(
        "code_branch_limit",
        "This run already has 16 branches. Turn Code mode off and on again to branch more.",
    )
}

/// Whether `source` may be branched now, asked BEFORE the runtime makes the
/// fork: a fork the app would refuse afterwards leaves a session in the run's
/// home that nothing owns. A chat in Code mode keeps at most 16 branches per
/// run; a chat born of a meeting is branched only where it has a runtime of
/// its own to follow (`jail`), because the shared runtime reads the notes and
/// would refuse every message of the branch. Any other chat may be branched.
pub(crate) fn may_branch(
    data_dir: &Path,
    source: &str,
    meeting_chat: bool,
    jail: bool,
) -> Result<(), AppError> {
    let root = root_of(data_dir, source);
    let run = own_run(data_dir, &root);
    if meeting_chat && !(run.is_some() && jail) {
        return Err(AppError::new(
            "code_branch_meeting",
            "This chat started from a meeting and has no runtime of its own on this computer, so it cannot be branched. Your conversation is unchanged.",
        ));
    }
    match run {
        Some(run_id) if of_run(data_dir, &root, &run_id).len() >= MAX_BRANCHES => {
            Err(limit_refusal())
        }
        _ => Ok(()),
    }
}

/// The window made `branch` a fork of `source`, before it opens it. When
/// `source` (or the chat it forks) is in Code mode, the fork follows that run
/// from now on. `Ok(false)` for any other chat: nothing is recorded.
pub(crate) fn adopt(data_dir: &Path, source: &str, branch: &str) -> Result<bool, AppError> {
    if source == branch {
        return Ok(false);
    }
    let Some(path) = file(data_dir, branch) else {
        return Ok(false);
    };
    let root = root_of(data_dir, source);
    let Some(run_id) = own_run(data_dir, &root) else {
        return Ok(false);
    };
    // A chat that already has a Code mode of its own keeps it.
    if own_run(data_dir, branch).is_some() {
        return Ok(false);
    }
    let known = of_run(data_dir, &root, &run_id);
    if !known.iter().any(|known| known == branch) && known.len() >= MAX_BRANCHES {
        return Err(limit_refusal());
    }
    let mark = Mark {
        version: VERSION,
        branch: branch.to_string(),
        source: root,
        run_id,
    };
    let failed = |error: std::io::Error| {
        tracing::warn!(%error, "a branch of a chat in Code mode was not recorded");
        AppError::new(
            "code_branch_failed",
            "The branch was not opened: Sub Rosa could not keep it with its Code mode run. Your conversation is unchanged. Try again in a moment.",
        )
    };
    std::fs::create_dir_all(dir(data_dir)).map_err(failed)?;
    let body = serde_json::to_vec(&mark).map_err(|error| failed(error.into()))?;
    let temporary = path.with_extension(format!("json.{}.tmp", uuid::Uuid::new_v4().simple()));
    std::fs::write(&temporary, body).map_err(failed)?;
    std::fs::rename(&temporary, &path).map_err(failed)?;
    Ok(true)
}

/// Forgets the forks of `run_id` (its Code mode ended and the forks' homes
/// were given back): they are ordinary chats.
// Only the macOS runtime has a home to give back (`code_runtime::settle_hand_back`).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn forget_run(data_dir: &Path, run_id: &str) {
    for entry in std::fs::read_dir(dir(data_dir))
        .into_iter()
        .flatten()
        .flatten()
    {
        if read(&entry.path()).is_some_and(|mark| mark.run_id == run_id) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
#[path = "branch_tests.rs"]
mod tests;
