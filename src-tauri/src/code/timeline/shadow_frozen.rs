//! What a capture leaves out, decided once and frozen (ADR-0124, addendum of
//! 2026-11-04).
//!
//! A snapshot leaves out what the repository ignores. Those rules are files
//! the agent writes: a `.gitignore` in any folder (one saying `*` hides its
//! own folder), the repository's `info/exclude`. Read again at each
//! snapshot, they let the agent hide a change from a later capture by
//! ignoring the file it changed. So what is left out is decided once, when
//! the base is taken (a run's step 0, a council's capture), as a list of
//! FILES (a folder ignored whole is listed file by file), kept in the
//! store; a later snapshot records any file ignored since that list was
//! made (`Store::add_newly_ignored`),
//! whatever rule now ignores it, except what the app itself leaves out (the
//! rebuilt folders, untracked files over the size threshold, nested
//! repositories, which are said elsewhere).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{failed, relative_name, run_within, split_nul, Store, REBUILT_DIRS};
use crate::domain::types::AppError;

/// Where frozen lists are kept in a store.
const FROZEN_DIR: &str = "frozen";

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
/// How many files of a folder ignored since are looked into.
const NEW_FILES_CAP: usize = 100_000;

/// What a capture leaves out, frozen: files, and the folders left out whole
/// (the rebuilt folders, and one with more files than can be listed).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frozen {
    pub files: BTreeSet<String>,
    pub whole: BTreeSet<String>,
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
        let listed = self.git(&[
            "ls-files",
            "-z",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
            "--no-empty-directory",
            "--",
            ".",
        ])?;
        Ok(split_nul(&listed)
            .filter(|name| relative_name(Path::new(name.trim_end_matches('/'))).is_some())
            .map(str::to_string)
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
        let mut frozen = Frozen::default();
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
            match self.files_inside(
                &bare,
                FROZEN_FILES_CAP - frozen.files.len().min(FROZEN_FILES_CAP),
            ) {
                Some(files) => frozen.files.extend(files),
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

    /// Forgets the list frozen under `key`.
    pub fn forget_frozen(&self, key: &str) {
        let _ = std::fs::remove_file(self.dir.join(FROZEN_DIR).join(file_name(key)));
    }

    /// Records every file ignored now that was not when `frozen` was made:
    /// whatever rule ignores it and whatever folder it is in, it was not left
    /// out then, so it is not now. A folder ignored now is looked into, file
    /// by file. The app's own exclusions stay: rebuilt folders, files over
    /// the size threshold.
    pub(super) fn add_newly_ignored(
        &self,
        frozen: &Frozen,
        limit: Duration,
    ) -> Result<(), AppError> {
        let mut wanted: Vec<String> = Vec::new();
        for path in self.ignored_now()? {
            let bare = path.trim_end_matches('/');
            if bare.split('/').any(|part| REBUILT_DIRS.contains(&part)) {
                continue;
            }
            let files = if path.ends_with('/') {
                self.files_inside(bare, NEW_FILES_CAP).unwrap_or_default()
            } else {
                vec![bare.to_string()]
            };
            for file in files {
                if frozen.covers(&file) {
                    continue;
                }
                let size = std::fs::symlink_metadata(self.folder.join(&file))
                    .map(|meta| meta.len())
                    .unwrap_or(0);
                if size > super::MAX_UNTRACKED_BYTES {
                    continue;
                }
                wanted.push(file);
            }
        }
        if wanted.is_empty() {
            return Ok(());
        }
        let mut input = Vec::new();
        for file in &wanted {
            input.extend_from_slice(format!(":(literal,top){file}").as_bytes());
            input.push(0);
        }
        let mut command = self.shadow();
        command.env_remove("GIT_LITERAL_PATHSPECS").args([
            "add",
            "--force",
            "--ignore-errors",
            "--pathspec-from-file=-",
            "--pathspec-file-nul",
        ]);
        let output = run_within(&mut command, Some(&input), limit)?;
        if !output.status.success() {
            // A file that cannot be read is skipped, as in `add -A`.
            tracing::debug!(
                message = %String::from_utf8_lossy(&output.stderr).trim(),
                "timeline: some newly ignored files were not added"
            );
        }
        Ok(())
    }

    /// The regular files and links under the folder `inside`, walked
    /// through descriptors (`.git` entries and rebuilt folders skipped);
    /// `None` past `cap`.
    fn files_inside(&self, inside: &str, cap: usize) -> Option<Vec<String>> {
        use crate::code::confined::{Kind, Root, Visit};
        let root = Root::open(&self.folder).ok()?.folder(inside)?;
        let mut files = Vec::new();
        let mut cut = false;
        let _ = root.visit(|found| {
            if files.len() >= cap {
                cut = true;
                return Visit::Stop;
            }
            if REBUILT_DIRS.contains(&found.leaf()) || found.leaf() == ".git" {
                return Visit::Skip;
            }
            if matches!(found.kind, Kind::File | Kind::Link) {
                files.push(format!("{inside}/{}", found.name));
            }
            Visit::Descend
        });
        (!cut).then_some(files)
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
