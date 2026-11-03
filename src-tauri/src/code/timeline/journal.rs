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

/// The journals of `run` a rewind left (oldest first).
pub(crate) fn unfinished(store: &Store, run: &str) -> Vec<(PathBuf, Journal)> {
    let dir = store.dir().join(DIR);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let prefix = format!("{}-", file_name(run));
    let mut found: Vec<(PathBuf, Journal)> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension().is_some_and(|ext| ext == "json")
                && path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with(&prefix))
        })
        .filter_map(|path| {
            let journal: Journal = serde_json::from_slice(&std::fs::read(&path).ok()?).ok()?;
            (journal.run == run).then_some((path, journal))
        })
        .collect();
    found.sort_by_key(|(path, _)| {
        std::fs::metadata(path)
            .and_then(|meta| meta.modified())
            .ok()
    });
    found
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

/// Settles what the stopped rewinds of `run` left (see the module):
/// returns the last one, to record as a `Rewind` step, and the names kept
/// in the store because their name was taken.
pub(crate) fn replay(store: &Store, run: &str) -> (Option<Pending>, Vec<String>) {
    use crate::code::confined::{Kind, Read, Root};
    let journals = unfinished(store, run);
    if journals.is_empty() {
        return (None, Vec::new());
    }
    let Ok(root) = Root::open(store.folder()) else {
        return (None, Vec::new());
    };
    let mut named = Vec::new();
    let mut pending = None;
    for (path, journal) in journals {
        for entry in &journal.entries {
            let side = match entry.on_disk.rsplit_once('/') {
                Some((folder, _)) => format!("{folder}/{}", entry.side),
                None => entry.side.clone(),
            };
            let (content, mode) = match root.kind(&side) {
                Ok(Kind::File) => match root.read_file(&side, 256 * 1024 * 1024) {
                    Ok(Read::Bytes(bytes)) => (bytes, "100644"),
                    _ => continue,
                },
                Ok(Kind::Link) => match root.read_link(&side) {
                    Ok(Some(target)) => (target, "120000"),
                    _ => continue,
                },
                // Gone (settled before the stop), or not read whole: the
                // walk names what stays.
                _ => continue,
            };
            let sha = blob_sha(&content);
            if Some(&sha) == entry.before.as_ref() || Some(&sha) == entry.after.as_ref() {
                // The version the store has (expected), or the rewind's
                // own: nothing of the person's.
                let _ = root.remove(&side);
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
        // An older stopped rewind, settled: only the last one's writes are
        // still to record.
        if let Some(older) = pending.replace(Pending {
            to: journal.to,
            id: journal.id.clone(),
            path,
        }) {
            finish(store, &older.path, &older.id);
        }
    }
    (pending, named)
}
