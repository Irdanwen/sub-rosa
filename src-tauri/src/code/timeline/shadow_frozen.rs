//! What a capture leaves out, decided once and frozen (ADR-0124, addendum
//! "git under its own profile", 2026-11-01).
//!
//! A snapshot leaves out what the repository ignores. Those rules are files
//! the agent writes: a `.gitignore` in any folder (one saying `*` hides its
//! own folder), the repository's `info/exclude`. Read again at each
//! snapshot, they let the agent hide a change from a later capture by
//! ignoring the file it changed. So what is left out is decided once, when
//! the base is taken (a run's step 0, a council's capture), as a list of
//! FILES (a folder ignored whole is listed file by file), kept in the
//! store; a later snapshot records any file ignored since that list was
//! made (`Store::add_walked`),
//! whatever rule now ignores it, except what the app itself leaves out (the
//! rebuilt folders, untracked files over the size threshold, nested
//! repositories, which are said elsewhere).
//!
//! Every list of files comes from git (`ls-files`), never from a walk of
//! the folder: under `core.precomposeunicode` git names a file in NFC, as
//! the index holds it, where a walk on macOS returns the bytes the file was
//! made with (NFD, often), which no pathspec would then match (ADR-0124,
//! addendum "what a snapshot cannot record is said", 2026-11-01). And nothing is ever dropped in silence: what a
//! snapshot cannot record is returned as [`LeftOut`], and said.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::checked::{nul_entries, os_name, shown};
use super::{failed, relative_name, split_nul, Store, REBUILT_DIRS};
use crate::domain::types::AppError;

/// Where frozen lists are kept in a store.
const FROZEN_DIR: &str = "frozen";
/// Where what a run's snapshots missed is kept.
const MISSED_DIR: &str = "missed";

/// A key as a file name: only plain characters.
fn file_name(key: &str) -> String {
    key.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

/// How many files a frozen list holds before a folder stays whole.
const FROZEN_FILES_CAP: usize = 100_000;

#[cfg(test)]
thread_local! {
    /// A lower cap on the files looked into, for a test's flood.
    pub(crate) static TEST_FILES_CAP: std::cell::Cell<Option<usize>> =
        const { std::cell::Cell::new(None) };
    /// Run just before the walk's list is given to git (a test removes a
    /// file there, or lets the time run out).
    pub(crate) static TEST_BEFORE_ADD: std::cell::RefCell<Option<Box<dyn Fn()>>> =
        const { std::cell::RefCell::new(None) };
}

fn files_cap(cap: usize) -> usize {
    #[cfg(test)]
    if let Some(cap) = TEST_FILES_CAP.with(std::cell::Cell::get) {
        return cap;
    }
    cap
}

/// Why something the folder holds is not in a snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeftOutWhy {
    /// A folder the repository ignored at the start that held more files
    /// than can be listed: left out whole since, a file written into it
    /// included.
    Whole,
    /// A folder ignored since the start, past what one snapshot looks into
    /// (its files, or its time): not recorded in this snapshot.
    OverCap,
    /// A file git could not add.
    NotAdded,
    /// A file ignored since the start, over the size threshold.
    Large,
    /// Git said something was skipped that the app could not tie to a
    /// path on the disk: the snapshot may miss something.
    Complained,
    /// A folder that was a nested repository (never recorded) and is no
    /// longer one: its files are recorded late. Only ever a reason, never
    /// left out.
    Nested,
    /// A `.git` entry (any case) that is no repository of the person's (a
    /// foreign one: not known when the run opened, nor confirmed): git
    /// records nothing under it, so it is named, never read, and a rewind
    /// never removes it (the person does, `discard-git`).
    InsideGit,
    /// No longer made (33rd pass: a foreign `.git` moved is `InsideGit`
    /// where it stands); kept so an older record still reads.
    GitMovedNew,
    /// The person's git folder, moved or replaced: where it stands now
    /// (under any name), or `.git` when it is not at its place. Never
    /// recorded, and a rewind refuses until it is back.
    GitMoved,
    /// A store an earlier version made, whose git folder no one recorded:
    /// `.git` is named, every step partial, and a rewind refused until the
    /// person confirms the repository there (`Store::confirm_git`).
    GitUnverified,
    /// A nested repository of the person's whose folder is gone: named
    /// (uncertain), its identity kept. Its files are recorded like any
    /// other, so a rewind gives them back (never its `.git`).
    GitGone,

    /// What git runs or reads as rules could not all be read within the
    /// print's budget or the snapshot's time: one reason, uncertain, named
    /// by the git folder being read when it stopped. Only ever a reason.
    GitPrintCut,
    /// What git runs or reads as rules (a hook, `config`, `info/`) changed
    /// in this step: never recorded, the step is uncertain and names it.
    /// Only ever a reason, never left out.
    GitChanged,
    /// A `discard-git` a stop interrupted, settled at this snapshot: its
    /// `.git` emptied from its quarantine (it was archived), or put back at
    /// its name (it was not), or the quarantine a witness left alone or a
    /// set-aside record covered, now an ordinary folder. On `.`: a record
    /// of `discard-git` that cannot be read, until the person sets it aside
    /// (`set-aside-discard`), every step partial for it. Only ever a
    /// reason: it never hides a file, nor stops a rewind (X1).
    DiscardStopped,
    /// A nested repository of the person's whose `HEAD`, index or refs moved
    /// while the call was open (the person's checkout, or the agent's
    /// commit: nothing tells them apart). A rewind undoes the call's changes
    /// there and names it, unless asked to keep them. Only ever a reason.
    RepoMoved,
    /// The snapshot could not be taken at all: nothing of the folder was
    /// seen (never confused with `Complained`, a snapshot taken with
    /// something skipped). A rewind refuses while it is so.
    Failed,
    /// Only on the last reason of a step that names at most fifty: how
    /// many more there are (`Uncertainty::more`).
    More,
    /// A temporary a rewind set aside and did not settle (stopped midway):
    /// never a file of the folder; the run's next opening settles it, and
    /// what it holds is in the store.
    SetAside,
}

impl LeftOutWhy {
    /// Left out by this snapshot only (a later one may record it), rather
    /// than by a rule of the app.
    #[must_use]
    pub fn unrecorded(self) -> bool {
        matches!(
            self,
            Self::OverCap | Self::NotAdded | Self::Complained | Self::Failed | Self::SetAside
        )
    }
}

/// A path the snapshot did not record, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftOut {
    pub path: String,
    pub why: LeftOutWhy,
}

/// Files, then nested repositories, under a folder (`untracked_inside`).
type Listing = (Vec<Vec<u8>>, Vec<String>);

/// A snapshot with frozen exclusions: its tree, and what it could not
/// record.
#[derive(Clone, Debug)]
pub struct Taken {
    pub tree: String,
    pub left_out: Vec<LeftOut>,
    /// Folders that were nested repositories at the last snapshot and are
    /// no longer (their `.git` went): their files are recorded late.
    pub unnested: Vec<String>,
    /// What git runs or reads as rules, printed (`Store::git_print`);
    /// `None` when the snapshot was not taken.
    pub git_print: Option<super::print::GitPrint>,
    /// The nested repositories of the person's met renamed whole.
    pub renamed: Vec<super::git::Renamed>,
    /// The folders the walk read in full and found empty (the store records
    /// files only): a rewind never takes one of them away (Q2).
    pub empty_folders: Vec<String>,
}

/// What a capture leaves out, frozen: files, and the folders left out whole
/// (the rebuilt folders, and one with more files than can be listed).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frozen {
    pub files: BTreeSet<String>,
    pub whole: BTreeSet<String>,
    /// The person's git folder, by device and inode, as the run found it
    /// when it opened (`Store::for_run`).
    pub git: Option<super::git::GitIdentity>,
    /// The `.git` entries of the nested repositories known when the run
    /// opened: those hold its rewind when they move (`Store::git_checked`).
    /// `None` in a record an earlier version wrote: every one holds it.
    pub prior_nested: Option<BTreeSet<(u64, u64)>>,
}

impl Frozen {
    /// Whether `path` was left out when this was frozen.
    #[must_use]
    pub fn covers(&self, path: &str) -> bool {
        let path = path.trim_end_matches('/');
        self.files.contains(path)
            || self
                .whole
                .iter()
                .any(|folder| path == folder || path.starts_with(&format!("{folder}/")))
    }
}

impl Store {
    /// The same store over an index file of its own (a council's capture
    /// starts from its base tree, apart from the timeline's index).
    #[must_use]
    pub fn with_index(&self, index: PathBuf) -> Self {
        let mut store = self.clone();
        store.index = Some(index);
        store
    }

    /// Reads a tree into this store's index (the one [`Store::with_index`]
    /// named).
    pub fn read_into_index(&self, tree: &str) -> Result<(), AppError> {
        self.git(&["read-tree", tree]).map(|_| ())
    }

    /// The paths the repository's rules (and the app's) leave out of a
    /// snapshot now, as git lists them: ignored files, and ignored folders
    /// as one entry (`dir/`).
    pub fn ignored_now(&self) -> Result<BTreeSet<String>, AppError> {
        Ok(self
            .ignored_now_raw()?
            .iter()
            .map(|name| shown(name))
            .collect())
    }

    /// Freezes what is left out now under `key` (`run-<id>`,
    /// `council-<mandate>`), FILE BY FILE, kept in the store, and returns
    /// it. A folder the rules ignore whole is listed file by file (walked
    /// through descriptors), so a file written into it later, which no rule
    /// ignored at the start, is not covered by it. The rebuilt folders, and
    /// a folder with more files than can be listed, stay whole (`whole`),
    /// and the evidence says so.
    pub fn freeze(&self, key: &str) -> Result<Frozen, AppError> {
        let mut frozen = Frozen {
            git: self.git_identity(),
            prior_nested: Some(self.nested_git_entries()),
            ..Frozen::default()
        };
        for path in self.ignored_now()? {
            let bare = path.trim_end_matches('/').to_string();
            if !path.ends_with('/') {
                frozen.files.insert(bare);
                continue;
            }
            if bare.split('/').any(|part| REBUILT_DIRS.contains(&part)) {
                frozen.whole.insert(bare);
                continue;
            }
            let cap = files_cap(FROZEN_FILES_CAP).saturating_sub(frozen.files.len());
            match self.untracked_inside(bare.as_bytes(), cap, self.limit)? {
                Some((files, _)) => frozen.files.extend(files.iter().map(|file| shown(file))),
                None => {
                    frozen.whole.insert(bare);
                }
            }
        }
        let dir = self.dir.join(FROZEN_DIR);
        std::fs::create_dir_all(&dir).map_err(failed)?;
        let mut text = Vec::new();
        for (tag, paths) in [("f", &frozen.files), ("d", &frozen.whole)] {
            for path in paths {
                text.extend_from_slice(tag.as_bytes());
                text.push(b' ');
                text.extend_from_slice(path.as_bytes());
                text.push(0);
            }
        }
        if let Some(git) = &frozen.git {
            text.extend_from_slice(format!("g {}", git.encode()).as_bytes());
            text.push(0);
        }
        if let Some(prior) = &frozen.prior_nested {
            text.extend_from_slice(b"p -");
            text.push(0);
            for (dev, ino) in prior {
                text.extend_from_slice(format!("n {dev} {ino}").as_bytes());
                text.push(0);
            }
        }
        std::fs::write(dir.join(file_name(key)), text).map_err(failed)?;
        Ok(frozen)
    }

    /// The list frozen under `key`, if any.
    #[must_use]
    pub fn frozen(&self, key: &str) -> Option<Frozen> {
        let bytes = std::fs::read(self.dir.join(FROZEN_DIR).join(file_name(key))).ok()?;
        let mut frozen = Frozen::default();
        for entry in split_nul(&bytes) {
            let Some((tag, path)) = entry.split_once(' ') else {
                continue;
            };
            if tag == "g" {
                frozen.git = super::git::GitIdentity::decode(path);
                continue;
            }
            if tag == "p" {
                frozen.prior_nested.get_or_insert_with(BTreeSet::new);
                continue;
            }
            if tag == "n" {
                let mut parts = path.split(' ');
                if let (Some(Ok(dev)), Some(Ok(ino))) = (
                    parts.next().map(str::parse::<u64>),
                    parts.next().map(str::parse::<u64>),
                ) {
                    frozen
                        .prior_nested
                        .get_or_insert_with(BTreeSet::new)
                        .insert((dev, ino));
                }
                continue;
            }
            if relative_name(Path::new(path)).is_none() {
                continue;
            }
            match tag {
                "f" => {
                    frozen.files.insert(path.to_string());
                }
                "d" => {
                    frozen.whole.insert(path.to_string());
                }
                _ => {}
            }
        }
        Some(frozen)
    }

    /// Forgets the list frozen under `key`, and what its run missed.
    pub fn forget_frozen(&self, key: &str) {
        let _ = std::fs::remove_file(self.dir.join(FROZEN_DIR).join(file_name(key)));
        let _ = std::fs::remove_file(self.dir.join(MISSED_DIR).join(file_name(key)));
    }

    /// Keeps what a run's snapshots missed and caught up (`bytes`, its own
    /// record), under `key`, so a run taken up again, or rewound after it
    /// ended, still knows which change was recorded late.
    pub fn keep_missed(&self, key: &str, bytes: &[u8]) -> Result<(), AppError> {
        let dir = self.dir.join(MISSED_DIR);
        std::fs::create_dir_all(&dir).map_err(failed)?;
        let path = dir.join(file_name(key));
        if bytes.is_empty() {
            let _ = std::fs::remove_file(path);
            return Ok(());
        }
        let temporary = dir.join(format!("{}.tmp", file_name(key)));
        std::fs::write(&temporary, bytes).map_err(failed)?;
        std::fs::rename(temporary, path).map_err(failed)
    }

    /// What [`Store::keep_missed`] kept under `key`.
    #[must_use]
    pub fn missed(&self, key: &str) -> Option<Vec<u8>> {
        std::fs::read(self.dir.join(MISSED_DIR).join(file_name(key))).ok()
    }

    /// The untracked files under the folder `inside`, ignored or not, as
    /// git lists them (NFC names, as bytes, the rebuilt folders left out),
    /// and the repositories nested there (git names one as a folder, `dir/`,
    /// and its `.git` entry is checked on the disk: never gone into,
    /// named); `None` past `cap` files or `limit`.
    fn untracked_inside(
        &self,
        inside: &[u8],
        cap: usize,
        limit: Duration,
    ) -> Result<Option<Listing>, AppError> {
        let mut command = self.shadow();
        command.args(["ls-files", "-z", "--others"]);
        for dir in REBUILT_DIRS {
            command.arg(format!("--exclude={dir}/"));
        }
        command.arg("--").arg(os_name(inside));
        // A listing past the cap is not read to its end: 4 KiB a name at
        // most.
        let ceiling = (cap as u64 + 1).saturating_mul(4096);
        let output = match crate::code::repo_git::output_within(&mut command, None, limit, ceiling)
        {
            Ok(output) => output,
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::FileTooLarge | std::io::ErrorKind::TimedOut
                ) =>
            {
                return Ok(None);
            }
            Err(error) => return Err(failed(error)),
        };
        if !output.status.success() {
            return Err(failed(String::from_utf8_lossy(&output.stderr).trim()));
        }
        let mut files = Vec::new();
        let mut repositories = Vec::new();
        for name in nul_entries(&output.stdout) {
            let bare = name.strip_suffix(b"/").unwrap_or(name);
            if relative_name(&os_name(bare)).is_none() {
                continue;
            }
            if name.ends_with(b"/") {
                let folder = shown(bare);
                if self.holds_git(&folder) {
                    repositories.push(folder);
                }
                continue;
            }
            if files.len() == cap {
                return Ok(None);
            }
            files.push(name.to_vec());
        }
        Ok(Some((files, repositories)))
    }

    /// The council sittings this store keeps a capture for: (pin name,
    /// time since the sitting ended, or since its capture was made while it
    /// is still open, and whether it ended, `Store::settle_council`).
    #[must_use]
    pub fn council_sittings(&self) -> Vec<(String, std::time::Duration, bool)> {
        let council = self.dir.join("council");
        let Ok(entries) = std::fs::read_dir(&council) else {
            return Vec::new();
        };
        let age = |path: &Path| {
            std::fs::metadata(path)
                .ok()?
                .modified()
                .ok()?
                .elapsed()
                .ok()
        };
        entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                let hash = name.strip_suffix(".json")?.to_string();
                let ended = council.join(format!("{hash}.ended"));
                let (age, ended) = match age(&ended) {
                    Some(age) => (age, true),
                    None => (age(&entry.path())?, false),
                };
                Some((format!("council/{hash}"), age, ended))
            })
            .collect()
    }

    /// Marks a council sitting as ended (`ended`, its verdict settled) or
    /// open again (a retake): its retention counts from its end.
    pub fn settle_council(&self, pin: &str, ended: bool) {
        let Some(hash) = pin.strip_prefix("council/") else {
            return;
        };
        let marker = self.dir.join("council").join(format!("{hash}.ended"));
        if ended {
            let _ = std::fs::write(marker, b"");
        } else {
            let _ = std::fs::remove_file(marker);
        }
    }

    /// Forgets a council sitting's capture: its pin, its frozen list and its
    /// record.
    pub fn forget_council(&self, pin: &str) {
        let _ = self.unpin_prefix(pin);
        if let Some(hash) = pin.strip_prefix("council/") {
            self.forget_frozen(&format!("council-{hash}"));
            let _ = std::fs::remove_file(self.dir.join("council").join(format!("{hash}.json")));
            let _ = std::fs::remove_file(self.dir.join("council").join(format!("{hash}.ended")));
        }
    }
}
