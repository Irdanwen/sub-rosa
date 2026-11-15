//! Keep or revert one hunk of a change (lot C2.2 of the Code plan), on top
//! of the change review (ADR-0090) and its timeline record (ADR-0124).
//!
//! The review lists each changed file with a unified diff written by
//! `review::describe` (diffy). The person keeps or reverts one hunk of it,
//! named by its position and its text as they read it. Nothing here trusts
//! that text: the diff is computed again from the start and the folder now,
//! and the hunk is taken only when the one at that position is still the
//! one they read, word for word. Otherwise the person is asked to refresh.
//!
//! - **Keep** writes into the start the file with that hunk applied, so the
//!   hunk leaves the review and the rest of the file stays a change.
//! - **Revert** puts back on disk the file with that hunk undone, through
//!   the same restore as a whole-file revert (`Store::restore`, confined to
//!   the folder), so nothing else of the file moves.

use serde::Deserialize;

use super::review;
use super::timeline_review::{self, Review};
use crate::code::timeline::shadow::TreeEntry;
use crate::code::timeline::Store;
use crate::domain::types::AppError;

/// What the person keeps or reverts.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HunkAction {
    Keep,
    Revert,
}

/// The hunk as the person read it: its position in the file's diff, and its
/// text from its `@@` line to its last line.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HunkRef {
    pub index: usize,
    pub text: String,
}

fn moved() -> AppError {
    AppError::new(
        "code_review_hunk_moved",
        "This part of the change is no longer the one you read. Refresh the review.",
    )
}

fn not_text() -> AppError {
    AppError::new(
        "code_review_hunk_not_text",
        "Only a text file can be kept or reverted part by part.",
    )
}

/// The diff of `old` to `new`, the way the review wrote it.
fn patch_text(old: &str, new: &str) -> String {
    diffy::DiffOptions::new().create_patch(old, new).to_string()
}

/// The text of each hunk of `patch`, from its `@@` line on.
fn hunk_texts(patch: &str) -> Vec<String> {
    let mut hunks: Vec<String> = Vec::new();
    for line in patch.split_inclusive('\n') {
        if line.starts_with("@@ ") {
            hunks.push(String::new());
        }
        if let Some(current) = hunks.last_mut() {
            current.push_str(line);
        }
    }
    hunks
}

fn same_text(left: &str, right: &str) -> bool {
    left.trim_end_matches('\n') == right.trim_end_matches('\n')
}

/// A patch of one hunk of `old` to `new`, after checking it is the one the
/// person read.
fn one_hunk(old: &str, new: &str, hunk: &HunkRef) -> Result<String, AppError> {
    let texts = hunk_texts(&patch_text(old, new));
    let found = texts.get(hunk.index).ok_or_else(moved)?;
    if !same_text(found, &hunk.text) {
        return Err(moved());
    }
    Ok(format!("--- a\n+++ b\n{found}"))
}

/// `old` with the hunk applied: what the start becomes when it is kept.
pub(super) fn kept(old: &str, new: &str, hunk: &HunkRef) -> Result<String, AppError> {
    let text = one_hunk(old, new, hunk)?;
    let patch = diffy::Patch::from_str(&text).map_err(|_| moved())?;
    diffy::apply(old, &patch).map_err(|_| moved())
}

/// `new` with the hunk undone: what the file becomes when it is reverted.
pub(super) fn reverted(old: &str, new: &str, hunk: &HunkRef) -> Result<String, AppError> {
    let text = one_hunk(old, new, hunk)?;
    let patch = diffy::Patch::from_str(&text).map_err(|_| moved())?;
    diffy::apply(new, &patch.reverse()).map_err(|_| moved())
}

fn as_text(bytes: Option<Vec<u8>>) -> Result<String, AppError> {
    let bytes = bytes.unwrap_or_default();
    if !review::is_text(&bytes) {
        return Err(not_text());
    }
    String::from_utf8(bytes).map_err(|_| not_text())
}

/// The file's mode at the start or now, whichever has it (a new file keeps
/// the mode it has now; a removed one, its mode at the start).
fn mode_of(start: Option<&TreeEntry>, now: Option<&TreeEntry>) -> String {
    now.or(start)
        .map_or_else(|| "100644".to_string(), |entry| entry.mode.clone())
}

/// Keeps or reverts one hunk of `name`, a file the review lists as changed
/// (the command calls [`act_with`], which may also stage it).
#[cfg(test)]
pub(super) fn act(
    store_dir: &std::path::Path,
    timeline: &Store,
    review: &mut Review,
    name: &str,
    hunk: &HunkRef,
    action: HunkAction,
) -> Result<(), AppError> {
    act_with(store_dir, timeline, review, name, hunk, action, false)
}

/// [`act`]. With `stage`, a kept hunk is also staged in the folder's repository (the
/// review serves as staging, lot C5.1): the same one hunk, applied to what
/// the index holds for the file, before the review keeps it; a hunk that
/// cannot be staged is not kept either.
pub(super) fn act_with(
    store_dir: &std::path::Path,
    timeline: &Store,
    review: &mut Review,
    name: &str,
    hunk: &HunkRef,
    action: HunkAction,
    stage: bool,
) -> Result<(), AppError> {
    if stage && action != HunkAction::Keep {
        return Err(AppError::new(
            "code_review_stage_keep_only",
            "Only a part you keep can be staged.",
        ));
    }
    review::place_in(&review.folder, name)?;
    if crate::path_confinement::is_secret_file(std::path::Path::new(name)) {
        return Err(not_text());
    }
    let now = timeline_review::changed_now(timeline, review, name)?;
    let names = [name.to_string()];
    let start_entry = timeline.entries(&review.base_tree, &names)?.remove(name);
    let now_entry = timeline.entries(&now, &names)?.remove(name);
    let read = |entry: Option<&TreeEntry>| match entry {
        Some(entry) => timeline.blob(&entry.sha).map(Some),
        None => Ok(None),
    };
    let old = as_text(read(start_entry.as_ref())?)?;
    let new = as_text(read(now_entry.as_ref())?)?;
    let mode = mode_of(start_entry.as_ref(), now_entry.as_ref());
    match action {
        HunkAction::Keep => {
            let content = kept(&old, &new, hunk)?;
            if stage {
                let patch = one_hunk(&old, &new, hunk)?;
                crate::code::git_panel::stage_kept_hunk(&review.folder, name, &patch, &mode)?;
            }
            let entry = TreeEntry {
                mode,
                sha: timeline.keep_blob(content.as_bytes())?,
            };
            timeline_review::set_base_entry(store_dir, timeline, review, name, Some(&entry))
        }
        HunkAction::Revert => {
            let content = reverted(&old, &new, hunk)?;
            // A file the chat created, its last hunk undone: the file goes,
            // as the start did not have it (audit P2, B-3).
            let tree = if start_entry.is_none() && content.is_empty() {
                review.base_tree.clone()
            } else {
                let entry = TreeEntry {
                    mode,
                    sha: timeline.keep_blob(content.as_bytes())?,
                };
                timeline.tree_with(&now, name, Some(&entry))?
            };
            let done = timeline.restore(&tree, &names)?;
            if done.refused.is_empty() {
                Ok(())
            } else {
                Err(AppError::new(
                    "code_review_path_refused",
                    "This file is not one this chat changed in its working folder.",
                ))
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    const OLD: &str = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\nm\nn\n";

    fn changed() -> String {
        OLD.replace("b\n", "B\n").replace("m\n", "M\nM2\n")
    }

    fn hunk(old: &str, new: &str, index: usize) -> HunkRef {
        HunkRef {
            index,
            text: hunk_texts(&patch_text(old, new))[index].clone(),
        }
    }

    #[test]
    fn a_diff_far_apart_has_one_hunk_per_place() {
        assert_eq!(hunk_texts(&patch_text(OLD, &changed())).len(), 2);
    }

    #[test]
    fn keeping_one_hunk_moves_only_it_into_the_start() {
        let new = changed();
        let start = kept(OLD, &new, &hunk(OLD, &new, 0)).unwrap();
        assert_eq!(start, OLD.replace("b\n", "B\n"));
        // What is left to review is the other hunk alone.
        let left = hunk_texts(&patch_text(&start, &new));
        assert_eq!(left.len(), 1);
        assert!(left[0].contains("+M2"));
    }

    #[test]
    fn reverting_one_hunk_undoes_only_it_on_disk() {
        let new = changed();
        let file = reverted(OLD, &new, &hunk(OLD, &new, 1)).unwrap();
        assert_eq!(file, OLD.replace("b\n", "B\n"));
    }

    #[test]
    fn every_hunk_kept_one_by_one_makes_the_start_the_file() {
        let new = changed();
        let mut start = OLD.to_string();
        while let Some(text) = hunk_texts(&patch_text(&start, &new)).first().cloned() {
            start = kept(&start, &new, &HunkRef { index: 0, text }).unwrap();
        }
        assert_eq!(start, new);
    }

    #[test]
    fn a_hunk_that_is_no_longer_the_one_read_is_refused() {
        let new = changed();
        let read = hunk(OLD, &new, 0);
        // The agent changed the line again since the person read the hunk.
        let since = new.replace("B\n", "BB\n");
        assert_eq!(
            kept(OLD, &since, &read).unwrap_err().code,
            "code_review_hunk_moved"
        );
        assert_eq!(
            reverted(
                OLD,
                &since,
                &HunkRef {
                    index: 5,
                    text: read.text.clone()
                }
            )
            .unwrap_err()
            .code,
            "code_review_hunk_moved"
        );
    }

    #[test]
    fn a_new_file_and_a_file_without_a_last_newline_are_handled() {
        let made = kept("", "x\ny\n", &hunk("", "x\ny\n", 0)).unwrap();
        assert_eq!(made, "x\ny\n");
        let old = "a\nb";
        let new = "a\nc";
        assert_eq!(reverted(old, new, &hunk(old, new, 0)).unwrap(), old);
        assert_eq!(kept(old, new, &hunk(old, new, 0)).unwrap(), new);
    }

    #[test]
    fn the_hunk_texts_match_the_reviews_diff() {
        let new = changed();
        let listed = review::describe(
            "f.txt",
            review::ChangeStatus::Modified,
            OLD.as_bytes(),
            new.as_bytes(),
            true,
        );
        let diff = listed.diff.unwrap();
        assert_eq!(hunk_texts(&diff), hunk_texts(&patch_text(OLD, &new)));
    }
}
