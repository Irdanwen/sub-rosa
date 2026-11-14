//! Code mode's review on the step timeline (ADR-0090 addendum of
//! 2026-10-24, ADR-0124).
//!
//! The start is the run's step 0: a tree of the whole folder in its shadow
//! store, uncommitted work and untracked files included, ignored ones left
//! out. The review compares that tree (the "base") with a snapshot of the
//! folder now. Keeping a file writes its current entry into the base (a new
//! tree, pinned); reverting puts the base's entry back on disk. Nothing is
//! copied file by file, so the old 20 000-file limit is gone: an untracked
//! file over the timeline's size threshold is the only thing not followed.
//!
//! The record (`review.json`, version 2) names the run, the base tree and
//! the session, in the session's store folder as before.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::review::{self, ChangeStatus, FileChange};
use crate::code::timeline::{ChangeKind, LeftOut, Store};
use crate::domain::types::AppError;

pub(super) const VERSION: u32 = 2;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Review {
    pub version: u32,
    pub folder: PathBuf,
    pub started_at: String,
    pub session_id: String,
    pub run_id: String,
    pub base_tree: String,
    pub in_repository: bool,
}

fn failed(error: impl std::fmt::Display) -> AppError {
    AppError::new("code_review_failed", error.to_string())
}

fn record_path(store: &Path) -> PathBuf {
    store.join("review.json")
}

pub(super) fn save(store: &Path, review: &Review) -> Result<(), AppError> {
    std::fs::create_dir_all(store).map_err(failed)?;
    let bytes = serde_json::to_vec(review).map_err(failed)?;
    let temporary = store.join("review.json.tmp");
    std::fs::write(&temporary, bytes).map_err(failed)?;
    std::fs::rename(temporary, record_path(store)).map_err(failed)
}

fn base_ref(review: &Review) -> String {
    let hash = crate::code::timeline::shadow::sha_hex(review.session_id.as_bytes());
    format!("review/{}", &hash[..32])
}

/// A new review whose start is `base_tree` (the run's step 0).
pub(super) fn begin(
    store_dir: &Path,
    timeline: &Store,
    session_id: &str,
    run_id: &str,
    base_tree: &str,
) -> Result<Review, AppError> {
    let review = Review {
        version: VERSION,
        folder: timeline.folder().to_path_buf(),
        started_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        session_id: session_id.to_string(),
        run_id: run_id.to_string(),
        base_tree: base_tree.to_string(),
        in_repository: timeline.in_repository(),
    };
    timeline.pin(&base_ref(&review), base_tree)?;
    save(store_dir, &review)?;
    Ok(review)
}

/// What a review lists.
pub(super) struct Listed {
    pub changes: Vec<FileChange>,
    /// The list was cut.
    pub cut: bool,
    /// What the snapshot of now could not record (a folder left out whole
    /// at the start, one past what a snapshot looks into, a file git could
    /// not read, a large file ignored since), which the review names.
    pub left_out: Vec<LeftOut>,
    /// Repositories nested in the folder (with or without a commit, in an
    /// ignored folder or not): nothing inside them is compared.
    pub nested: Vec<String>,
}

/// What changed since the start, file by file, and what the comparison
/// does not hold.
pub(super) fn changes(timeline: &Store, review: &Review) -> Result<Listed, AppError> {
    // With the run's frozen exclusions: a rule the agent wrote since the
    // start never hides a change from the review.
    let frozen = timeline
        .frozen(&crate::code::timeline::frozen_key(&review.run_id))
        .ok_or_else(crate::code::timeline::unfrozen)?;
    let taken = timeline.snapshot_frozen(&frozen)?;
    let now = taken.tree;
    let diff = timeline.diff(&review.base_tree, &now)?;
    let names: Vec<String> = diff.keys().cloned().collect();
    let old = timeline.entries(&review.base_tree, &names)?;
    let new = timeline.entries(&now, &names)?;
    let mut out = Vec::new();
    let mut cut = false;
    for (name, kind) in diff {
        if out.len() == review::MAX_CHANGES {
            cut = true;
            break;
        }
        let status = match kind {
            ChangeKind::Added => ChangeStatus::Added,
            ChangeKind::Deleted => ChangeStatus::Deleted,
            ChangeKind::Modified => ChangeStatus::Modified,
        };
        let read = |entry: Option<&crate::code::timeline::shadow::TreeEntry>| match entry {
            Some(entry) => timeline.blob(&entry.sha).map(Some),
            None => Ok(None),
        };
        let before = read(old.get(&name))?;
        let after = read(new.get(&name))?;
        out.push(review::describe(
            &name,
            status,
            before.as_deref().unwrap_or_default(),
            after.as_deref().unwrap_or_default(),
            true,
        ));
    }
    Ok(Listed {
        changes: out,
        cut,
        left_out: taken.left_out,
        nested: timeline.nested(),
    })
}

/// Whether `name` differs from the start now, with the tree of now.
pub(super) fn changed_now(
    timeline: &Store,
    review: &Review,
    name: &str,
) -> Result<String, AppError> {
    // With the run's frozen exclusions: a rule the agent wrote since the
    // start never hides a change from the review.
    let frozen = timeline
        .frozen(&crate::code::timeline::frozen_key(&review.run_id))
        .ok_or_else(crate::code::timeline::unfrozen)?;
    let now = timeline.snapshot_frozen(&frozen)?.tree;
    if timeline.diff(&review.base_tree, &now)?.contains_key(name) {
        Ok(now)
    } else {
        Err(review::not_changed())
    }
}

/// Keeps a change: the file's current state becomes its start.
pub(super) fn keep(
    store_dir: &Path,
    timeline: &Store,
    review: &mut Review,
    name: &str,
) -> Result<(), AppError> {
    review::place_in(&review.folder, name)?;
    let now = changed_now(timeline, review, name)?;
    let entry = timeline.entries(&now, &[name.to_string()])?.remove(name);
    set_base_entry(store_dir, timeline, review, name, entry.as_ref())
}

/// Writes `entry` at `name` in the start (a whole file kept, or the start
/// with one hunk kept, lot C2.2), pinned and recorded.
pub(super) fn set_base_entry(
    store_dir: &Path,
    timeline: &Store,
    review: &mut Review,
    name: &str,
    entry: Option<&crate::code::timeline::shadow::TreeEntry>,
) -> Result<(), AppError> {
    let base = timeline.tree_with(&review.base_tree, name, entry)?;
    timeline.pin(&base_ref(review), &base)?;
    review.base_tree = base;
    save(store_dir, review)
}

/// Reverts a change: the file goes back to its start, or away if it did
/// not exist then. Only a file listed as changed now, inside the folder.
pub(super) fn revert(timeline: &Store, review: &Review, name: &str) -> Result<(), AppError> {
    review::place_in(&review.folder, name)?;
    changed_now(timeline, review, name)?;
    let done = timeline.restore(&review.base_tree, &[name.to_string()])?;
    if !done.refused.is_empty() {
        return Err(AppError::new(
            "code_review_path_refused",
            "This file is not one this chat changed in its working folder.",
        ));
    }
    Ok(())
}

/// Stops following: the record goes, the base tree is no longer pinned (the
/// run's own steps stay until the store's prune), the folder is untouched.
pub(super) fn stop(
    store_dir: &Path,
    timeline: Option<&Store>,
    review: &Review,
) -> Result<(), AppError> {
    if let Some(timeline) = timeline {
        if let Err(error) = timeline.unpin_prefix(&base_ref(review)) {
            tracing::debug!(code = %error.code, "review base not unpinned");
        }
    }
    review::stop(store_dir)
}
