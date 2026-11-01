//! What a capture leaves out, decided once and frozen (ADR-0124, addendum of
//! 2026-11-04).
//!
//! A snapshot leaves out what the repository ignores. Those rules are files
//! the agent writes: a `.gitignore` in any folder (one saying `*` hides its
//! own folder), the repository's `info/exclude`. Read again at each
//! snapshot, they let the agent hide a change from a later capture by
//! ignoring the file it changed. So what is left out is decided once, when
//! the base is taken (a run's step 0, a council's capture), as a list of
//! paths (`Store::ignored_now`), kept in the store; a later snapshot records
//! anything ignored since that list was made (`Store::add_newly_ignored`),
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

/// Whether `path` is `entry` or inside it (`entry` a folder, `dir/`).
fn covers(entry: &str, path: &str) -> bool {
    let entry = entry.trim_end_matches('/');
    let path = path.trim_end_matches('/');
    path == entry || path.starts_with(&format!("{entry}/"))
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
    /// `council-<mandate>`), kept in the store, and returns it.
    pub fn freeze(&self, key: &str) -> Result<BTreeSet<String>, AppError> {
        let ignored = self.ignored_now()?;
        let dir = self.dir.join(FROZEN_DIR);
        std::fs::create_dir_all(&dir).map_err(failed)?;
        let mut text = Vec::new();
        for path in &ignored {
            text.extend_from_slice(path.as_bytes());
            text.push(0);
        }
        std::fs::write(dir.join(file_name(key)), text).map_err(failed)?;
        Ok(ignored)
    }

    /// The list frozen under `key`, if any.
    #[must_use]
    pub fn frozen(&self, key: &str) -> Option<BTreeSet<String>> {
        let bytes = std::fs::read(self.dir.join(FROZEN_DIR).join(file_name(key))).ok()?;
        Some(
            split_nul(&bytes)
                .filter(|name| relative_name(Path::new(name.trim_end_matches('/'))).is_some())
                .map(str::to_string)
                .collect(),
        )
    }

    /// Forgets the list frozen under `key`.
    pub fn forget_frozen(&self, key: &str) {
        let _ = std::fs::remove_file(self.dir.join(FROZEN_DIR).join(file_name(key)));
    }

    /// Records what is ignored now but was not when `frozen` was made:
    /// whatever rule ignores it, it was not left out then, so it is not now.
    /// Inside such a path, what `frozen` names stays out. The app's own
    /// exclusions stay: rebuilt folders, files over the size threshold.
    pub(super) fn add_newly_ignored(
        &self,
        frozen: &BTreeSet<String>,
        limit: Duration,
    ) -> Result<(), AppError> {
        let now = self.ignored_now()?;
        let mut pathspecs: Vec<String> = Vec::new();
        for path in &now {
            if frozen.iter().any(|entry| covers(entry, path)) {
                continue;
            }
            let bare = path.trim_end_matches('/');
            if bare.split('/').any(|part| REBUILT_DIRS.contains(&part)) {
                continue;
            }
            if !path.ends_with('/') {
                let size = std::fs::symlink_metadata(self.folder.join(bare))
                    .map(|meta| meta.len())
                    .unwrap_or(0);
                if size > super::MAX_UNTRACKED_BYTES {
                    continue;
                }
            }
            pathspecs.push(format!(":(literal,top){bare}"));
            for entry in frozen.iter().filter(|entry| covers(path, entry)) {
                pathspecs.push(format!(
                    ":(exclude,literal,top){}",
                    entry.trim_end_matches('/')
                ));
            }
            if path.ends_with('/') {
                for large in self.large_inside(bare) {
                    pathspecs.push(format!(":(exclude,literal,top){large}"));
                }
            }
        }
        if !pathspecs.iter().any(|spec| spec.starts_with(":(literal")) {
            return Ok(());
        }
        let mut input = Vec::new();
        for spec in &pathspecs {
            input.extend_from_slice(spec.as_bytes());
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

    /// The files over the size threshold under the folder `inside`, walked
    /// through descriptors (the rebuilt folders skipped).
    fn large_inside(&self, inside: &str) -> Vec<String> {
        use crate::code::confined::{Kind, Root, Visit};
        let mut large = Vec::new();
        let Some(root) = Root::open(&self.folder)
            .ok()
            .and_then(|root| root.folder(inside))
        else {
            return large;
        };
        let mut seen = 0usize;
        let _ = root.visit(|found| {
            seen += 1;
            if seen > 100_000 {
                return Visit::Stop;
            }
            if REBUILT_DIRS.contains(&found.leaf()) || found.leaf() == ".git" {
                return Visit::Skip;
            }
            if found.kind == Kind::File {
                let size = std::fs::symlink_metadata(self.folder.join(inside).join(&found.name))
                    .map(|meta| meta.len())
                    .unwrap_or(0);
                if size > super::MAX_UNTRACKED_BYTES {
                    large.push(format!("{inside}/{}", found.name));
                }
            }
            Visit::Descend
        });
        large
    }

    /// The council sittings this store keeps a capture for: (pin name, age
    /// of its record).
    #[must_use]
    pub fn council_sittings(&self) -> Vec<(String, std::time::Duration)> {
        let Ok(entries) = std::fs::read_dir(self.dir.join("council")) else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                let hash = name.strip_suffix(".json")?.to_string();
                let age = entry.metadata().ok()?.modified().ok()?.elapsed().ok()?;
                Some((format!("council/{hash}"), age))
            })
            .collect()
    }

    /// Forgets a council sitting's capture: its pin, its frozen list and its
    /// record.
    pub fn forget_council(&self, pin: &str) {
        let _ = self.unpin_prefix(pin);
        if let Some(hash) = pin.strip_prefix("council/") {
            self.forget_frozen(&format!("council-{hash}"));
            let _ = std::fs::remove_file(self.dir.join("council").join(format!("{hash}.json")));
        }
    }
}
