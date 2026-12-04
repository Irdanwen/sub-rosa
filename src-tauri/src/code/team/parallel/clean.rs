//! Clearing a finished tree away (lot C7.7), the way lot C8.3 discards a
//! folder: never a `rm -rf` on a path, and never a path built from a model's
//! text.
//!
//! The folder is reached from the granted folder held open (`Root`), by the
//! relative name the row holds (made from the card's id by
//! [`super::layout`]), checked to BE the folder recorded (device and inode),
//! and everything in it is removed through descriptors: a link in it is
//! unlinked, never followed, so what it points at (the person's `.ssh`, the
//! main tree) is untouched. A folder renamed or swapped meanwhile is not
//! the one recorded and nothing is removed. Only a tree that is `merged` or
//! `discarded` is cleared: a tree in progress is never touched. Where
//! descriptors are not available (Windows) nothing is removed and the
//! person is told, as `discard-git` does.

use std::path::Path;

use sqlx_sqlite::SqlitePool;

use super::rows::{self, TreeRow};
use super::trees::open;
use super::Phase;
use crate::code::confined::Root;
use crate::code::team::cards::{self, Author, LogKind};
use crate::domain::types::AppError;

/// What clearing a tree did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cleared {
    /// The folder is gone and nothing of it stands anywhere.
    pub whole: bool,
    pub kept: Vec<String>,
    pub elsewhere: Vec<String>,
}

/// Clears the tree of `row`, if it is `merged` or `discarded`, then prunes
/// what git remembers of it and drops its branch. The row goes `cleaned`
/// only when the folder is whole gone.
pub async fn clear(pool: &SqlitePool, data: &Path, row: &TreeRow) -> Result<Cleared, AppError> {
    if !matches!(row.phase, Phase::Merged | Phase::Discarded) {
        return Err(AppError::new(
            "code_team_clean_refused",
            "Only a tree that was merged or given up is cleared.",
        ));
    }
    let Some(identity) = row.identity().filter(|found| *found != (0, 0)) else {
        return Err(AppError::new(
            "code_team_clean_unsupported",
            "This system cannot clear the tree safely: remove its folder yourself.",
        ));
    };
    // What the repository ignores that the task made is not merged, and the
    // cleanup erases it: the person is told first (audit of C7.7, pass 2, B4).
    if row.phase == Phase::Merged {
        tell_ignored(pool, data, row).await;
    }
    let root = Root::open(Path::new(&row.root))
        .map_err(|error| AppError::new("code_team_clean_failed", error.to_string()))?;
    let emptied = match root.empty_held(&row.rel, identity, &mut |_, _| true) {
        Ok(emptied) => emptied,
        // The folder is already gone, or is not the one recorded: nothing
        // of it is removed. Gone is cleared, another is left alone.
        Err(_) => {
            let gone = !row.path().exists();
            if gone {
                forget(data, row);
                rows::advance(pool, &row.id, row.phase, Phase::Cleaned, "gone").await?;
            }
            return Ok(Cleared {
                whole: gone,
                kept: Vec::new(),
                elsewhere: if gone {
                    Vec::new()
                } else {
                    vec![row.rel.clone()]
                },
            });
        }
    };
    let cleared = Cleared {
        whole: emptied.whole(),
        kept: emptied.kept.clone(),
        elsewhere: emptied.elsewhere.clone(),
    };
    if cleared.whole {
        super::merge::kill_here("clean_after_empty", &row.root);
        forget(data, row);
        super::merge::kill_here("clean_after_forget", &row.root);
        rows::advance(pool, &row.id, row.phase, Phase::Cleaned, "cleared").await?;
    }
    Ok(cleared)
}

/// The files the repository ignores that a tree holds (a local settings file,
/// a secret): ignored folders (build output) are not listed, only files that
/// stand outside them. Sorted; empty when git cannot say.
#[must_use]
pub fn ignored_files(data: &Path, row: &TreeRow) -> Vec<String> {
    let Ok(repo) = open(&row.path(), data) else {
        return Vec::new();
    };
    let Ok(out) = repo.run_raw(
        &[
            "ls-files",
            "-z",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
        ],
        None,
        false,
        &[],
    ) else {
        return Vec::new();
    };
    let mut names: Vec<String> = out
        .stdout
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty() && !name.ends_with(b"/"))
        .map(|name| String::from_utf8_lossy(name).into_owned())
        .collect();
    names.sort();
    names
}

/// How many ignored files the sentence names.
const IGNORED_NAMED: usize = 10;

/// The sentence the card's log keeps about ignored files the cleanup erases.
#[must_use]
pub fn ignored_sentence(names: &[String]) -> String {
    let files = names
        .iter()
        .take(IGNORED_NAMED)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    // Past the ones named, the sentence says how many others went (audit of
    // C7.7, pass 3, B2): the person is never told fewer than were erased.
    let more = names.len().saturating_sub(IGNORED_NAMED);
    if more == 0 {
        crate::tr!(
            "This task made files your repository ignores ({files}). They are not merged, and clearing its tree erased them: make them again in your folder if you need them.",
            files = files
        )
    } else {
        crate::tr!(
            "This task made files your repository ignores ({files}, and {more} more). They are not merged, and clearing its tree erased them: make them again in your folder if you need them.",
            files = files,
            more = more
        )
    }
}

/// Says it in the card's log (best effort: a failure here never stops
/// the cleanup).
async fn tell_ignored(pool: &SqlitePool, data: &Path, row: &TreeRow) {
    let (data_owned, row_owned) = (data.to_path_buf(), row.clone());
    let Ok(names) =
        tokio::task::spawn_blocking(move || ignored_files(&data_owned, &row_owned)).await
    else {
        return;
    };
    if names.is_empty() {
        return;
    }
    let text = ignored_sentence(&names);
    let _ = cards::append(
        pool,
        &row.task_id,
        LogKind::Question,
        Author::App,
        &text,
        None,
    )
    .await;
}

/// Git forgets the tree and its branch (best effort: the folder is gone).
fn forget(data: &Path, row: &TreeRow) {
    let Ok(repo) = open(Path::new(&row.root), data) else {
        return;
    };
    let _ = repo.run_raw(&["worktree", "prune"], None, true, &[]);
    super::watch::note_ref(Path::new(&row.root), &row.branch);
    let _ = repo.run_raw(
        &["update-ref", "-d", &format!("refs/heads/{}", row.branch)],
        None,
        false,
        &[],
    );
}

/// Clears every tree of a mandate that is due, the sweep a launch makes
/// after a restart: a cut between the row and the removal is finished.
pub async fn sweep(pool: &SqlitePool, data: &Path, mandate: &str) -> Result<usize, AppError> {
    let mut cleared = 0;
    for row in rows::of_mandate(pool, mandate).await? {
        if matches!(row.phase, Phase::Merged | Phase::Discarded)
            && clear(pool, data, &row).await.is_ok_and(|done| done.whole)
        {
            cleared += 1;
        }
    }
    Ok(cleared)
}
