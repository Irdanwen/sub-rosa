//! One chat's code review: what its working folder held when Code mode
//! started, what changed since, and keeping or reverting one file.
//!
//! The record is `review.json` in the session's store folder, and copies of
//! file contents live beside it as `blobs/<sha256>`. In git mode the record
//! only holds what git cannot say (files already changed or untracked when
//! the mode started, and files the person kept since); every other file's
//! starting content is the recorded commit's. In snapshot mode the record
//! holds every file.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::tree::{self, Git};
use crate::domain::types::AppError;

/// A copy is kept of files up to this size; a larger file is followed by
/// its hash and can be shown as changed but not reverted.
const MAX_COPY_BYTES: u64 = 2 * 1024 * 1024;
/// All copies of one review together.
const MAX_STORE_BYTES: u64 = 256 * 1024 * 1024;
/// Files listed in one review. Past this the list says it was cut.
pub(super) const MAX_CHANGES: usize = 300;
/// A diff longer than this is cut, and says so.
const MAX_DIFF_CHARS: usize = 200_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(super) enum Base {
    Git { head: String },
    Snapshot,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub(super) enum Entry {
    Absent,
    File {
        sha: String,
        size: u64,
        copied: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Review {
    pub version: u32,
    pub folder: PathBuf,
    pub started_at: String,
    pub base: Base,
    pub entries: BTreeMap<String, Entry>,
    pub copied_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ChangeStatus {
    Added,
    Modified,
    Deleted,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileChange {
    pub path: String,
    pub status: ChangeStatus,
    /// A unified diff, or `None` for a binary file.
    pub diff: Option<String>,
    pub additions: usize,
    pub deletions: usize,
    pub binary: bool,
    /// False when no copy of the starting content was kept.
    pub revertible: bool,
    pub truncated: bool,
    /// Why the file cannot be reverted here when that is not a missing
    /// copy: `filtered` (it goes through a filter of the repository, Git
    /// LFS for one) or `too_large`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_revertible: Option<&'static str>,
    /// A secret file (`path_confinement::is_secret_file`): named, its
    /// content never shown (ADR-0140).
    pub sensitive: bool,
    /// Code that runs on the person's side, outside the jail, without
    /// being a program they start (`code::trust::runs_outside`: `.envrc`,
    /// a git hook, git's own folder): shown at the highest risk. Set by
    /// the review's command, which knows the project.
    pub runs: bool,
    /// The lines of each side inside a string literal that spans lines
    /// (`strings.rs`). Absent when the app cannot tell (no lexer for the
    /// language, a file too large or not UTF-8): the review then never
    /// shows a hunk of the file as shape only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub multiline_strings: Option<super::strings::StringLines>,
}

/// What a file held at the start.
enum Start {
    Absent,
    Content(Vec<u8>),
    /// Followed by its hash only.
    Uncopied(String),
    /// The base routes it to a filter; its LFS pointer when it is one.
    Filtered(Option<(String, u64)>),
    /// Too large to read: its blob id.
    TooLarge(String),
    /// Whether a filter applies cannot be told (git older than 2.40).
    Unknown,
}

impl Start {
    fn sha(&self) -> Option<String> {
        match self {
            Start::Absent => None,
            Start::Content(bytes) => Some(tree::sha(bytes)),
            Start::Uncopied(sha) => Some(sha.clone()),
            Start::Filtered(_) | Start::TooLarge(_) | Start::Unknown => None,
        }
    }
}

fn record_path(store: &Path) -> PathBuf {
    store.join("review.json")
}

fn blob_path(store: &Path, sha: &str) -> PathBuf {
    store.join("blobs").join(sha)
}

fn failed(error: impl std::fmt::Display) -> AppError {
    AppError::new("code_review_failed", error.to_string())
}

pub(super) fn load(store: &Path) -> Result<Option<Review>, AppError> {
    match std::fs::read(record_path(store)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(failed),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(failed(error)),
    }
}

fn save(store: &Path, review: &Review) -> Result<(), AppError> {
    std::fs::create_dir_all(store).map_err(failed)?;
    let bytes = serde_json::to_vec(review).map_err(failed)?;
    let temporary = store.join("review.json.tmp");
    std::fs::write(&temporary, bytes).map_err(failed)?;
    std::fs::rename(temporary, record_path(store)).map_err(failed)
}

/// The entry for a file's current state, keeping a copy when it fits.
fn entry_for(store: &Path, review: &mut Review, current: Option<&[u8]>) -> Result<Entry, AppError> {
    let Some(bytes) = current else {
        return Ok(Entry::Absent);
    };
    let sha = tree::sha(bytes);
    let size = bytes.len() as u64;
    let path = blob_path(store, &sha);
    let copied = if path.exists() {
        true
    } else if size <= MAX_COPY_BYTES && review.copied_bytes + size <= MAX_STORE_BYTES {
        std::fs::create_dir_all(store.join("blobs")).map_err(failed)?;
        std::fs::write(&path, bytes).map_err(failed)?;
        review.copied_bytes += size;
        true
    } else {
        false
    };
    Ok(Entry::File { sha, size, copied })
}

/// Starts following `folder` (already validated by the caller). Starting
/// again on the same folder keeps the review as it is. Since the timeline
/// (ADR-0124) a new review starts there instead; this one stays to make the
/// version 1 records the tests read.
#[cfg(test)]
pub(super) fn start(store: &Path, folder: &Path) -> Result<Review, AppError> {
    if let Some(review) = load(store)? {
        if review.folder == folder {
            return Ok(review);
        }
        stop(store)?;
    }
    let git = Git::new(folder, data_of(store));
    let (base, names) = match git.head() {
        Some(head) => {
            let names = git.changed_since(&head)?;
            (Base::Git { head }, names)
        }
        None => (
            Base::Snapshot,
            tree::walk(folder, tree::MAX_SNAPSHOT_FILES)?,
        ),
    };
    let mut review = Review {
        version: 1,
        folder: folder.to_path_buf(),
        started_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        base,
        entries: BTreeMap::new(),
        copied_bytes: 0,
    };
    for name in names {
        let current = tree::read_current(folder, &name);
        let entry = entry_for(store, &mut review, current.as_deref())?;
        review.entries.insert(name, entry);
    }
    save(store, &review)?;
    Ok(review)
}

/// Stops following: the record and its copies go, the folder is untouched.
pub(super) fn stop(store: &Path) -> Result<(), AppError> {
    match std::fs::remove_dir_all(store) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(failed(error)),
    }
}

fn start_state(git: &Git, store: &Path, review: &Review, name: &str) -> Result<Start, AppError> {
    if let Some(entry) = review.entries.get(name) {
        return Ok(match entry {
            Entry::Absent => Start::Absent,
            Entry::File { sha, copied, .. } => {
                match copied
                    .then(|| std::fs::read(blob_path(store, sha)).ok())
                    .flatten()
                {
                    Some(bytes) => Start::Content(bytes),
                    None => Start::Uncopied(sha.clone()),
                }
            }
        });
    }
    match &review.base {
        Base::Snapshot => Ok(Start::Absent),
        // A file the commit holds but that cannot be read here (a filter,
        // or too large) is listed, not reverted: never an error for the
        // whole list.
        Base::Git { head } => Ok(match git.base_entry(head, name)? {
            tree::BaseEntry::Absent => Start::Absent,
            tree::BaseEntry::Content(bytes) => Start::Content(bytes),
            tree::BaseEntry::Filtered { pointer } => Start::Filtered(pointer),
            tree::BaseEntry::TooLarge { oid } => Start::TooLarge(oid),
            tree::BaseEntry::Unknown => Start::Unknown,
        }),
    }
}

/// The files that might have changed: everything recorded, plus what is
/// new (git's answer, or a walk).
fn candidates(git: &Git, review: &Review) -> Result<(BTreeSet<String>, bool), AppError> {
    let mut names: BTreeSet<String> = review.entries.keys().cloned().collect();
    let mut cut = false;
    match &review.base {
        Base::Git { head } => names.extend(git.changed_since(head)?),
        Base::Snapshot => match tree::walk(&review.folder, tree::MAX_SNAPSHOT_FILES) {
            Ok(found) => names.extend(found),
            Err(error) if error.code == "code_review_too_large" => cut = true,
            Err(error) => return Err(error),
        },
    }
    Ok((names, cut))
}

pub(super) fn is_text(bytes: &[u8]) -> bool {
    !bytes.contains(&0) && std::str::from_utf8(bytes).is_ok()
}

fn change_of(store: &Path, review: &Review, name: &str) -> Result<Option<FileChange>, AppError> {
    change_with(
        &Git::new(&review.folder, data_of(store)),
        store,
        review,
        name,
    )
}

fn change_with(
    git: &Git,
    store: &Path,
    review: &Review,
    name: &str,
) -> Result<Option<FileChange>, AppError> {
    let start = start_state(git, store, review, name)?;
    let current = tree::read_current(&review.folder, name);
    // Content the base holds but that cannot be read as the person sees
    // it: compared by content, never by date (a date the agent sets), and
    // never reverted.
    let unreadable = match &start {
        Start::Filtered(Some(pointer)) => Some((
            "filtered",
            crate::code::repo_git::matches_pointer(&review.folder, name, pointer),
        )),
        // Another filter: its result cannot be compared, so always listed.
        Start::Filtered(None) => Some(("filtered", false)),
        Start::TooLarge(oid) => Some(("too_large", git.same_as_blob(name, oid))),
        Start::Unknown => Some(("git_too_old", false)),
        _ => None,
    };
    if let Some((why, unchanged)) = unreadable {
        if unchanged {
            return Ok(None);
        }
        let present = crate::code::confined::Root::open(&review.folder)
            .ok()
            .and_then(|root| root.kind(name).ok())
            .is_some_and(|kind| kind != crate::code::confined::Kind::Missing);
        let status = if present {
            ChangeStatus::Modified
        } else {
            ChangeStatus::Deleted
        };
        let mut change = describe(name, status, &[], &[], false);
        change.not_revertible = Some(why);
        return Ok(Some(change));
    }
    let current_sha = current.as_deref().map(tree::sha);
    if start.sha() == current_sha {
        return Ok(None);
    }
    let status = match (&start, &current) {
        (Start::Absent, _) => ChangeStatus::Added,
        (_, None) => ChangeStatus::Deleted,
        _ => ChangeStatus::Modified,
    };
    let uncopied = matches!(start, Start::Uncopied(_));
    let old: &[u8] = match &start {
        Start::Content(bytes) => bytes,
        _ => &[],
    };
    let new: &[u8] = current.as_deref().unwrap_or_default();
    Ok(Some(describe(name, status, old, new, !uncopied)))
}

/// A change as the review lists it: its unified diff (unless one side is
/// binary or was not kept) and its counts. Shared with the timeline's review
/// (`timeline_review.rs`).
pub(super) fn describe(
    name: &str,
    status: ChangeStatus,
    old: &[u8],
    new: &[u8],
    revertible: bool,
) -> FileChange {
    let binary = !revertible || !is_text(old) || !is_text(new);
    let sensitive = crate::path_confinement::is_secret_file(Path::new(name));
    let mut change = FileChange {
        path: name.to_string(),
        status,
        diff: None,
        additions: 0,
        deletions: 0,
        binary,
        revertible,
        truncated: false,
        not_revertible: None,
        sensitive,
        runs: false,
        multiline_strings: None,
    };
    if !binary && !sensitive {
        change.multiline_strings = super::strings::string_lines(name, old, new);
        let (old, new) = (String::from_utf8_lossy(old), String::from_utf8_lossy(new));
        let mut options = diffy::DiffOptions::new();
        options
            .set_original_filename(if change.status == ChangeStatus::Added {
                "/dev/null".to_string()
            } else {
                format!("a/{name}")
            })
            .set_modified_filename(if change.status == ChangeStatus::Deleted {
                "/dev/null".to_string()
            } else {
                format!("b/{name}")
            });
        let patch = options.create_patch(&old, &new);
        for hunk in patch.hunks() {
            for line in hunk.lines() {
                match line {
                    diffy::Line::Insert(_) => change.additions += 1,
                    diffy::Line::Delete(_) => change.deletions += 1,
                    diffy::Line::Context(_) => {}
                }
            }
        }
        let text = patch.to_string();
        change.truncated = text.chars().count() > MAX_DIFF_CHARS;
        change.diff = Some(if change.truncated {
            text.chars().take(MAX_DIFF_CHARS).collect()
        } else {
            text
        });
    }
    change
}

/// What changed since the start, file by file, and whether the list was cut.
#[cfg(test)]
pub(super) fn changes(store: &Path, review: &Review) -> Result<(Vec<FileChange>, bool), AppError> {
    changes_and_notice(store, review).map(|(changes, cut, _)| (changes, cut))
}

/// [`changes`], and whether the attributes files differ from the review's
/// base commit (the panel says so: which files are filtered is read from
/// that commit, and the agent can write the others). One view of the
/// repository serves the whole listing.
pub(super) fn changes_and_notice(
    store: &Path,
    review: &Review,
) -> Result<(Vec<FileChange>, bool, bool), AppError> {
    let git = Git::new(&review.folder, data_of(store));
    let attributes_changed = match &review.base {
        Base::Git { head } => git.attributes_changed(head),
        Base::Snapshot => false,
    };
    let (names, mut cut) = candidates(&git, review)?;
    let mut out = Vec::new();
    for name in names {
        if let Some(change) = change_with(&git, store, review, &name)? {
            if out.len() == MAX_CHANGES {
                cut = true;
                break;
            }
            out.push(change);
        }
    }
    Ok((out, cut, attributes_changed))
}

/// The app's data folder a review's store is in (`<data>/code-review/<id>`),
/// where git's views of the repository are made (`repo_git::View`).
fn data_of(store: &Path) -> &Path {
    store.parent().and_then(Path::parent).unwrap_or(store)
}

/// The file's place in the folder, proven to stay inside it: a plain
/// relative name, no `.git`, and no link on the way that leads out.
fn place(review: &Review, name: &str) -> Result<PathBuf, AppError> {
    place_in(&review.folder, name)
}

pub(super) fn place_in(folder: &Path, name: &str) -> Result<PathBuf, AppError> {
    let refused = || {
        AppError::new(
            "code_review_path_refused",
            "This file is not one this chat changed in its working folder.",
        )
    };
    let relative = tree::relative_name(Path::new(name)).ok_or_else(refused)?;
    if relative != name || relative.split('/').any(|part| part == ".git") {
        return Err(refused());
    }
    // A link on the way is refused here for a clear message; the writes
    // themselves go through `code::confined`, which never follows one even
    // if it appears afterwards.
    let root = crate::code::confined::Root::open(folder).map_err(|_| refused())?;
    match root.kind(&relative) {
        Ok(_) => Ok(folder.join(&relative)),
        Err(_) => Err(refused()),
    }
}

/// Keeps a change: the file's current state becomes its starting state, so
/// it leaves the list until it changes again.
pub(super) fn keep(store: &Path, review: &mut Review, name: &str) -> Result<(), AppError> {
    place(review, name)?;
    if change_of(store, review, name)?.is_none() {
        return Err(not_changed());
    }
    let current = tree::read_current(&review.folder, name);
    let entry = entry_for(store, review, current.as_deref())?;
    review.entries.insert(name.to_string(), entry);
    save(store, review)
}

pub(super) fn not_changed() -> AppError {
    AppError::new(
        "code_review_not_changed",
        "This file has not changed since Code mode started.",
    )
}

// Tests only: what happens between the checks and the write (the jail
// writing the folder meanwhile).
#[cfg(test)]
thread_local! {
    pub(super) static BEFORE_THE_WRITE: std::cell::Cell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::Cell::new(None) };
}

/// Reverts a change: the file goes back to its starting content, or away if
/// it did not exist. Only a file listed as changed now can be reverted, and
/// only inside the folder.
pub(super) fn revert(store: &Path, review: &Review, name: &str) -> Result<(), AppError> {
    let path = place(review, name)?;
    let Some(change) = change_of(store, review, name)? else {
        return Err(not_changed());
    };
    match change.not_revertible {
        Some("filtered") => return Err(tree::filtered_refusal()),
        Some("git_too_old") => return Err(tree::too_old()),
        _ => {}
    }
    if !change.revertible {
        return Err(AppError::new(
            "code_review_not_revertible",
            "This file was too large to keep a copy of, so it cannot be reverted here.",
        ));
    }
    let _ = path;
    #[cfg(test)]
    BEFORE_THE_WRITE.with(|hook| hook.take().map(|hook| hook()));
    let refused = || {
        AppError::new(
            "code_review_path_refused",
            "This file is not one this chat changed in its working folder.",
        )
    };
    // Every write through descriptors held on the folder (`code::confined`):
    // no temporary of a predictable name, no link followed on the way or at
    // the file itself.
    let root = crate::code::confined::Root::open(&review.folder).map_err(|_| refused())?;
    let git = Git::new(&review.folder, data_of(store));
    // What is written back comes from the app's own copies (taken when the
    // review started), or from the base commit with every object on the
    // way hashed again against its name (`View::verified_entry`): never
    // from the person's object store as it reads now, which the agent can
    // rewrite in place.
    let start = match (review.entries.contains_key(name), &review.base) {
        (false, Base::Git { head }) => match git.verified_entry(head, name)? {
            crate::code::repo_git::VerifiedEntry::Absent => Start::Absent,
            crate::code::repo_git::VerifiedEntry::File { filtered: true, .. } => {
                Start::Filtered(None)
            }
            crate::code::repo_git::VerifiedEntry::File { bytes, .. }
                if crate::code::repo_git::lfs_pointer(&bytes).is_some() =>
            {
                Start::Filtered(None)
            }
            crate::code::repo_git::VerifiedEntry::File { bytes, .. } => Start::Content(bytes),
        },
        _ => start_state(&git, store, review, name)?,
    };
    match start {
        Start::Content(bytes) => {
            // The person's file is put back as a file: something else there
            // (a link, a folder) is refused rather than replaced.
            if !matches!(
                root.kind(name),
                Ok(crate::code::confined::Kind::File | crate::code::confined::Kind::Missing)
            ) {
                return Err(refused());
            }
            root.write_file(name, &bytes, crate::code::confined::Mode::Keep)
                .map_err(|_| refused())
        }
        Start::Absent => match root.kind(name) {
            Ok(crate::code::confined::Kind::File) => {
                root.remove(name).map(|_| ()).map_err(|_| refused())
            }
            Ok(crate::code::confined::Kind::Missing) => Ok(()),
            _ => Err(refused()),
        },
        Start::Filtered(_) => Err(tree::filtered_refusal()),
        Start::Unknown => Err(tree::too_old()),
        Start::Uncopied(_) | Start::TooLarge(_) => Err(AppError::new(
            "code_review_not_revertible",
            "This file was too large to keep a copy of, so it cannot be reverted here.",
        )),
    }
}
