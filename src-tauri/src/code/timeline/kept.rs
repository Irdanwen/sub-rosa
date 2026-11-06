//! What a run keeps of what its snapshots could not record (ADR-0124): the
//! folders each one hid, and the files over the size threshold.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::{is_under, LeftOut, LeftOutWhy, State, Store};

/// A folder given back to the walk: one that left `InsideGit`, or one
/// named `DiscardStopped` (T3).
fn given_back(why: LeftOutWhy) -> bool {
    matches!(why, LeftOutWhy::InsideGit | LeftOutWhy::DiscardStopped)
}

/// Whether the catch-up of `prefix` (for `why`) takes `name`: a folder
/// given back to the walk catches only what no tree held before it (R1);
/// a file the last tree held keeps its own attribution.
pub(super) fn catches(state: &State, name: &str, prefix: &str, why: LeftOutWhy) -> bool {
    is_under(name, prefix) && !(given_back(why) && state.caught_known.contains(name))
}

/// The files the last tree held under each folder given back to the walk
/// at this snapshot (`caught_known`), kept as long as its catch-up lasts.
pub(super) fn know_given_back(store: &Store, state: &mut State) {
    let caught = &state.caught_up;
    state.caught_known.retain(|name| {
        caught
            .iter()
            .any(|(prefix, (why, _))| given_back(*why) && is_under(name, prefix))
    });
    let fresh: Vec<String> = state
        .caught_up
        .iter()
        .filter(|(_, (why, age))| *age == 0 && given_back(*why))
        .map(|(prefix, _)| prefix.clone())
        .collect();
    for prefix in fresh {
        let known = store.files_under(&state.last_tree, &prefix);
        state.caught_known.extend(known);
    }
}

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

/// What a run's snapshots missed and caught up, kept in its store
/// (`Store::keep_missed`).
#[derive(Default, Serialize, Deserialize)]
pub(super) struct KeptMissed {
    pub(super) missed: BTreeMap<String, LeftOutWhy>,
    pub(super) caught_up: BTreeMap<String, (LeftOutWhy, u8)>,
    /// Fresh misses no step carried yet: after a restart, the next step
    /// still carries them (uncertain), never only partial.
    #[serde(default)]
    pub(super) fresh_pending: BTreeMap<String, LeftOutWhy>,
    /// How many calls each empty, partial step stands for (`View::repeats`).
    #[serde(default)]
    pub(super) repeats: BTreeMap<u32, u32>,
    /// The last print of what git runs (`State::git_print`): a run taken up
    /// again still sees a change made while it was away.
    #[serde(default)]
    pub(super) git_print: Option<super::shadow::print::GitPrint>,
    /// The files recorded late, each with its hidden folder (`State::late`),
    /// kept across a restart.
    #[serde(default)]
    pub(super) late_under: BTreeMap<String, String>,
    /// The files over the size threshold, as last seen (`State::large`).
    #[serde(default)]
    pub(super) large: BTreeMap<String, String>,
    /// Where each foreign `.git` comes from (`State::git_origins`).
    #[serde(default)]
    pub(super) git_origins: BTreeMap<String, String>,
    /// The repositories that moved during each step (`State::repo_moved`).
    #[serde(default)]
    pub(super) repo_moved: BTreeMap<u32, Vec<String>>,
    /// The folders each step's snapshot hid (`State::step_hidden`).
    #[serde(default)]
    pub(super) step_hidden: BTreeMap<u32, Vec<String>>,
    #[serde(default)]
    pub(super) hidden_from: Option<u32>,
    /// The empty folders behind each step (`State::empty`).
    #[serde(default)]
    pub(super) empty_record: EmptyRecord,
}
