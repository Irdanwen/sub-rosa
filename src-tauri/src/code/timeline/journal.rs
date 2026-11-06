//! A rewind's journal, and its replay (ADR-0124, addendum "a rewind that
//! stops is finished or undone at the next opening").
//!
//! Before its first exchange a rewind writes, in the store, what it is
//! about to do: each name, the temporary it will set what stands there
//! aside under, the version the store expects there and the one it puts
//! back, the run and the step it returns to. The file is synced before any
//! exchange, and the tree the rewind means to leave is pinned
//! (`rewinding/<id>`). A rewind that ends removes both. One that stopped
//! (an error, the process killed) leaves them, and the next opening of the
//! run, before any snapshot, settles every temporary: one at the expected
//! version (or the rewind's own) goes; one holding anything else goes back
//! to its name if the name is free, else is kept in the store, pinned, and
//! named. What the stopped rewind wrote is then recorded as a `Rewind`
//! step, never as the person's.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::shadow::{failed, Store};
use crate::domain::types::AppError;

/// Where journals are kept in a store.
const DIR: &str = "rewinds";

/// One name a rewind is about to write or remove.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Entry {
    /// The name in the step (what the step records).
    pub name: String,
    /// Where it is written (another spelling of the name, a change of case).
    pub on_disk: String,
    /// The temporary name what stands there is set aside under.
    pub side: String,
    /// The blob the store expects at the name now (`None`: nothing).
    pub before: Option<String>,
    /// The blob the rewind puts there (`None`: it removes the name).
    pub after: Option<String>,
}

/// What a rewind is about to do.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Journal {
    pub id: String,
    pub run: String,
    pub to: u32,
    /// The tree the rewind starts from, and the one it means to leave.
    pub before: String,
    pub after: String,
    pub entries: Vec<Entry>,
    /// The repositories of the person's moved back to their name whole
    /// (where they were, their name), before the first exchange.
    #[serde(default)]
    pub renamed: Vec<(String, String)>,
}

/// A stopped rewind, settled, whose writes the next snapshot records as a
/// `Rewind` step.
#[derive(Clone, Debug)]
pub(crate) struct Pending {
    pub to: u32,
    pub id: String,
    pub path: PathBuf,
}

/// A run's id as a file name.
fn file_name(run: &str) -> String {
    run.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

impl Journal {
    /// Writes the journal into the store and syncs it (the file and its
    /// folder) before the rewind's first exchange.
    pub fn write(&self, store: &Store) -> Result<PathBuf, AppError> {
        use std::io::Write as _;
        let dir = store.dir().join(DIR);
        std::fs::create_dir_all(&dir).map_err(failed)?;
        let path = dir.join(format!("{}-{}.json", file_name(&self.run), self.id));
        let temporary = path.with_extension("tmp");
        let bytes = serde_json::to_vec(self).map_err(failed)?;
        {
            let mut file = std::fs::File::create(&temporary).map_err(failed)?;
            file.write_all(&bytes).map_err(failed)?;
            file.sync_all().map_err(failed)?;
        }
        std::fs::rename(&temporary, &path).map_err(failed)?;
        if let Ok(folder) = std::fs::File::open(&dir) {
            let _ = folder.sync_all();
        }
        Ok(path)
    }
}

/// The journals a rewind of this folder left, whatever run wrote them
/// (oldest first), and those that cannot be read.
pub(crate) fn unfinished(store: &Store) -> (Vec<(PathBuf, Journal)>, Vec<PathBuf>) {
    let dir = store.dir().join(DIR);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return (Vec::new(), Vec::new());
    };
    let mut found = Vec::new();
    let mut unreadable = Vec::new();
    for path in entries.flatten().map(|entry| entry.path()) {
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        match load(&path) {
            Some(journal) => found.push((path, journal)),
            None => unreadable.push(path),
        }
    }
    found.sort_by_key(|(path, _)| {
        std::fs::metadata(path)
            .and_then(|meta| meta.modified())
            .ok()
    });
    (found, unreadable)
}

/// A journal, read.
pub(crate) fn load(path: &Path) -> Option<Journal> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// The temporaries a stopped rewind of this folder set aside, by their
/// path in the folder, as its journal records them; and whether a journal
/// cannot be read (then every name of a temporary's shape is taken for one:
/// the one place the shape decides, `is_aside`).
pub(crate) struct Sides {
    pub listed: std::collections::BTreeSet<String>,
    pub unreadable: Vec<PathBuf>,
}

impl Sides {
    /// Whether the walk leaves `name` (whose last part is `leaf`) out, as a
    /// stopped rewind's temporary.
    pub(crate) fn is_aside(&self, name: &str, leaf: &str) -> bool {
        self.listed.contains(name)
            || (!self.unreadable.is_empty() && crate::code::confined::is_temporary(leaf))
    }
}

/// The path in the folder of an entry's temporary.
fn side_of(entry: &Entry) -> String {
    match entry.on_disk.rsplit_once('/') {
        Some((folder, _)) => format!("{folder}/{}", entry.side),
        None => entry.side.clone(),
    }
}

pub(crate) fn sides(store: &Store) -> Sides {
    let (journals, unreadable) = unfinished(store);
    Sides {
        listed: journals
            .iter()
            .flat_map(|(_, journal)| journal.entries.iter().map(side_of))
            // And each `discard-git` quarantine still journaled (Q1): out of
            // the walk by its record, never by the shape of its name.
            .chain(store.pending_quarantines())
            .collect(),
        unreadable,
    }
}

/// A rewind is over: its journal and its pin go.
pub(crate) fn finish(store: &Store, path: &Path, id: &str) {
    let _ = std::fs::remove_file(path);
    if let Err(error) = store.unpin_prefix(&format!("rewinding/{id}")) {
        tracing::debug!(code = %error.code, "timeline: a finished rewind's pin was not dropped");
    }
}

/// Git's name for `bytes` as a blob.
pub(crate) fn blob_sha(bytes: &[u8]) -> String {
    let mut hasher = sha1_smol::Sha1::new();
    hasher.update(format!("blob {}\0", bytes.len()).as_bytes());
    hasher.update(bytes);
    hasher.digest().to_string()
}

/// Settles what the stopped rewinds of this folder left, whatever run
/// wrote them (see the module), but never one being rewound now. Returns
/// the names kept in the store because their name was taken, and the
/// temporaries left in place because the way to them goes through a git
/// folder the store knows (the fenced root refuses it: named, never
/// touched). The journals stay, for their run to record its writes
/// (`pending_for`).
pub(crate) fn settle(store: &Store) -> Vec<String> {
    use crate::code::confined::{Kind, Read, Refusal};
    let (journals, _) = unfinished(store);
    if journals.is_empty() {
        return Vec::new();
    }
    // Its writes go through the fence, like a rewind's.
    let Ok(root) = store.fenced_root() else {
        return Vec::new();
    };
    let mut named = Vec::new();
    for (_, journal) in journals {
        if super::lock::rewinding(&journal.run) {
            continue;
        }
        for entry in &journal.entries {
            let side = side_of(entry);
            let (content, mode) = match root.kind(&side) {
                Err(Refusal::RepositoryGit) => {
                    named.push(side);
                    continue;
                }
                Ok(Kind::File) => {
                    let mode = match root.mode(&side) {
                        Ok(Some(bits)) if bits & 0o111 != 0 => "100755",
                        _ => "100644",
                    };
                    match root.read_file(&side, 256 * 1024 * 1024) {
                        Ok(Read::Bytes(bytes)) => (bytes, mode),
                        _ => continue,
                    }
                }
                Ok(Kind::Link) => match root.read_link(&side) {
                    Ok(Some(target)) => (target, "120000"),
                    _ => continue,
                },
                // Gone (settled before), or not read whole: the walk names
                // what stays.
                _ => continue,
            };
            let sha = blob_sha(&content);
            if Some(&sha) == entry.before.as_ref() || Some(&sha) == entry.after.as_ref() {
                // The version the store has (expected), or the rewind's
                // own: nothing of the person's.
                if let Err(Refusal::RepositoryGit) = root.remove(&side) {
                    named.push(side);
                }
                continue;
            }
            // Another version: back at its name if the name is free.
            if matches!(root.kind(&entry.on_disk), Ok(Kind::Missing))
                && root.rename_within(&side, &entry.on_disk).is_ok()
            {
                continue;
            }
            match store.keep_pinned(&entry.name, mode, &content) {
                Ok(_) => {
                    let _ = root.remove(&side);
                    named.push(entry.name.clone());
                }
                Err(error) => {
                    tracing::warn!(code = %error.code, "timeline: a stopped rewind's temporary was not kept");
                }
            }
        }
    }
    named
}

/// The last stopped rewind of `run` (its writes to record as its own
/// step); the older ones of the run, settled, are finished.
pub(crate) fn pending_for(store: &Store, run: &str) -> Option<Pending> {
    let (journals, _) = unfinished(store);
    let mut pending: Option<Pending> = None;
    for (path, journal) in journals
        .into_iter()
        .filter(|(_, journal)| journal.run == run)
    {
        if let Some(older) = pending.replace(Pending {
            to: journal.to,
            id: journal.id.clone(),
            path,
        }) {
            finish(store, &older.path, &older.id);
        }
    }
    pending
}

/// Where the journals the person set aside go (never read again).
const SET_ASIDE: &str = "set-aside";

/// Why a rewind is refused while a journal of this folder cannot be read:
/// which file, and what the person can do (keep or delete what it set
/// aside, then set the record aside, [`set_aside_unreadable`]).
pub(crate) fn unreadable_refusal(unreadable: &[PathBuf]) -> AppError {
    let journal = unreadable
        .first()
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut refused = AppError::new(
        "code_timeline_journal_unreadable",
        crate::tr!(
            "A rewind of this folder stopped and its record cannot be read ({journal}), so nothing was put back. Files it set aside may stand in the folder as .<name>.subrosa-<letters>: keep or delete them, then set the record aside (subrosa-code timeline set-aside-journal) and rewind again.",
            journal = journal
        ),
    );
    refused.details = Some(serde_json::json!({
        "journals": unreadable
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect::<Vec<_>>(),
        "action": "set_aside_journal",
    }));
    refused
}

/// The person's decision on journals that cannot be read: each moves to
/// `rewinds/set-aside/` in the store (kept, never read again). The files
/// they set aside are then ordinary files of the folder: the next snapshot
/// records them, so a rewind can take them away and put them back. Returns
/// the journals moved, where they now are.
pub(crate) fn set_aside_unreadable(store: &Store) -> Result<Vec<PathBuf>, AppError> {
    let (_, unreadable) = unfinished(store);
    if unreadable.is_empty() {
        return Ok(Vec::new());
    }
    let dir = store.dir().join(DIR).join(SET_ASIDE);
    std::fs::create_dir_all(&dir).map_err(failed)?;
    let mut moved = Vec::new();
    for path in unreadable {
        let Some(name) = path.file_name() else {
            continue;
        };
        let to = dir.join(name);
        std::fs::rename(&path, &to).map_err(failed)?;
        moved.push(to);
    }
    Ok(moved)
}
