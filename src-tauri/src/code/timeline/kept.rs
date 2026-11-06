//! What a run keeps of what its snapshots could not record (ADR-0124): the
//! folders each one hid, and the files over the size threshold.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::{LeftOut, LeftOutWhy};

/// The folders a snapshot could not read or left out (`step_hidden`).
pub(super) fn hidden_folders(left_out: &[LeftOut]) -> Vec<String> {
    left_out
        .iter()
        .filter(|left| left.why.unrecorded() || left.why == LeftOutWhy::Whole)
        .map(|left| left.path.clone())
        .collect()
}

/// What `lstat` says of each of `paths` that stands (a file over the size
/// threshold: never read).
pub(super) fn large_states(
    folder: &Path,
    paths: impl IntoIterator<Item = String>,
) -> BTreeMap<String, String> {
    let Ok(reader) = crate::code::confined::ReadRoot::open(folder) else {
        return BTreeMap::new();
    };
    paths
        .into_iter()
        .filter_map(|path| {
            let found = reader.stat(&path)?;
            let changed = found
                .status_changed
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |since| since.as_nanos());
            Some((path, format!("{}:{}:{changed}", found.size, found.inode)))
        })
        .collect()
}

/// The most entries the record of empty folders holds for a run (E): past
/// it, the record stops, and the steps from there have none (a rewind then
/// takes no folder away, and says why).
pub(super) const EMPTY_CAP: usize = 10_000;

/// The empty folders behind each step, kept by differences (Q2, E): for
/// each step where they changed, the folders that appeared and those that
/// went. Bounded by [`EMPTY_CAP`].
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct EmptyRecord {
    diffs: BTreeMap<u32, (Vec<String>, Vec<String>)>,
    entries: usize,
    /// The step from which nothing is recorded (the cap was reached).
    overflow_from: Option<u32>,
    /// The folders as the last difference left them.
    #[serde(skip)]
    current: BTreeSet<String>,
}

impl EmptyRecord {
    /// Notes the empty folders behind step `n`; whether the record changed.
    pub(super) fn note(&mut self, n: u32, now: &[String]) -> bool {
        if self.overflow_from.is_some() {
            return false;
        }
        let now: BTreeSet<String> = now.iter().cloned().collect();
        let added: Vec<String> = now.difference(&self.current).cloned().collect();
        let removed: Vec<String> = self.current.difference(&now).cloned().collect();
        if added.is_empty() && removed.is_empty() {
            return false;
        }
        if self.entries + added.len() + removed.len() > EMPTY_CAP {
            self.overflow_from = Some(n);
            return true;
        }
        self.entries += added.len() + removed.len();
        self.current = now;
        self.diffs.insert(n, (added, removed));
        true
    }

    /// The empty folders behind step `n`; `None` past the cap.
    pub(super) fn at(&self, n: u32) -> Option<BTreeSet<String>> {
        if self.overflow_from.is_some_and(|from| n >= from) {
            return None;
        }
        let mut folders = BTreeSet::new();
        for (added, removed) in self.diffs.range(..=n).map(|(_, diff)| diff) {
            folders.extend(added.iter().cloned());
            for folder in removed {
                folders.remove(folder);
            }
        }
        Some(folders)
    }

    /// The last set rebuilt from the differences (a record read back).
    pub(super) fn rebuilt(mut self) -> Self {
        self.current = self.at(u32::MAX).unwrap_or_default();
        self
    }

    pub(super) fn is_empty(&self) -> bool {
        self.diffs.is_empty() && self.overflow_from.is_none()
    }
}
