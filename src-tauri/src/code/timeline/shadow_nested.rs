//! The `.git` entries a rewind must take away, and only those (ADR-0124,
//! addenda "what a rewind can give back of a repository" and "one folder of
//! files, and a `.git` proved by its birth").
//!
//! A `.git` entry is the run's only when it is new AS AN ENTRY: its
//! identity (device and inode) was never met by the run's snapshots,
//! anywhere (the folders the walk skips included), and it was born after
//! the last snapshot started (a move keeps a birth time; a system without
//! one proves nothing). Anything else is a repository of the person's: its
//! `.git` opaque, fenced, followed by identity. A proved `.git` is archived
//! in the store (`archive_git`, its own tree, pinned), and a rewind to a
//! step before it appeared takes it away file by file, each compared with
//! its archive (`take_back_git`), when it appeared in a call's window.
//!
//! A nested repository's working tree is no business of this module: it is
//! a folder of files like any other (`Store::snapshot_inner`).

use std::collections::{BTreeMap, BTreeSet};

use super::{failed, Store, TreeEntry};
use crate::code::confined::{Kind, New, Old, Read, ReadRoot, Verdict};
use crate::domain::types::AppError;

/// The most entries, and bytes, a `.git` the run made is archived with.
/// Past it, it is not archived: named, and a rewind cannot take it away.
const GIT_ARCHIVE_ENTRIES: usize = 4_000;
const GIT_ARCHIVE_BYTES: u64 = 64 * 1024 * 1024;

/// What a run knows of the `.git` entries it made (kept with the run).
#[derive(Clone, Debug, Default)]
pub struct RunGits {
    /// Every `.git` entry this run's snapshots met, by its identity,
    /// anywhere (in the folders the walk skips too, looked up by name).
    seen: BTreeSet<(u64, u64)>,
    /// When the last snapshot of the run started.
    last: Option<std::time::SystemTime>,
    /// Each `.git` entry proved the run's, by its path: its identity.
    pub made: BTreeMap<String, (u64, u64)>,
}

impl RunGits {
    /// Whether a `.git` entry is new, as an ENTRY: its identity was never
    /// met by the run, and it was born after the last snapshot started (a
    /// move keeps a birth time; a system that gives none proves nothing).
    fn proves_new(&self, identity: (u64, u64), born: Option<std::time::SystemTime>) -> bool {
        !self.seen.contains(&identity)
            && matches!((self.last, born), (Some(last), Some(born)) if born > last)
    }
}

/// When the entry at `path` was born (`st_birthtime`), when the system
/// says.
fn born(path: &std::path::Path) -> Option<std::time::SystemTime> {
    std::fs::symlink_metadata(path).ok()?.created().ok()
}

impl Store {
    fn lock_run(&self) -> Option<std::sync::MutexGuard<'_, RunGits>> {
        self.run.as_ref().map(|run| {
            run.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        })
    }

    /// The identities of the `.git` entries proved the run's.
    pub(super) fn run_made_entries(&self) -> Vec<(u64, u64)> {
        self.lock_run()
            .map(|run| run.made.values().copied().collect())
            .unwrap_or_default()
    }

    /// The `.git` entries proved the run's, with their identities.
    #[must_use]
    pub fn run_made_gits(&self) -> BTreeMap<String, (u64, u64)> {
        self.lock_run()
            .map(|run| run.made.clone())
            .unwrap_or_default()
    }

    /// Takes back what a run knew of the `.git` entries it made (a run taken
    /// up again).
    pub fn keep_run_made_gits(&self, made: BTreeMap<String, (u64, u64)>) {
        if let Some(mut run) = self.lock_run() {
            run.made.extend(made);
        }
    }

    /// Whether the `.git` at `path` is one the run made (by its identity).
    pub(super) fn is_run_made_git(&self, path: &str, identity: Option<(u64, u64)>) -> bool {
        let Some(identity) = identity else {
            return false;
        };
        self.lock_run()
            .is_some_and(|run| run.made.get(path) == Some(&identity))
    }

    /// Before the walk: the repositories found from the index (a folder
    /// that holds a `.git` entry), proved the run's the same way, so a
    /// repository the run made is never taken for the person's because it
    /// was found before the walk.
    pub(super) fn prove_found(&self, folders: &BTreeSet<String>, known: &[(u64, u64)]) {
        let Some(mut run) = self.lock_run() else {
            return;
        };
        let root = ReadRoot::open(&self.folder).ok();
        for folder in folders {
            let entry = format!("{folder}/.git");
            if run.made.contains_key(&entry) {
                continue;
            }
            let Some(identity) = root.as_ref().and_then(|root| root.identity(&entry)) else {
                continue;
            };
            if !known.contains(&identity)
                && run.proves_new(identity, born(&self.folder.join(&entry)))
            {
                run.made.insert(entry, identity);
            }
        }
    }

    /// After the walk: each `.git` entry new as an entry (`RunGits::
    /// proves_new`) is the run's; then every `.git` entry met, in the
    /// folders the walk skipped too, is seen, and this snapshot's start is
    /// the time the next one compares births with.
    pub(super) fn prove_run_made(
        &self,
        survey: &crate::code::confined::Survey,
        known: &[(u64, u64)],
        started: std::time::SystemTime,
    ) {
        let Some(mut run) = self.lock_run() else {
            return;
        };
        let root = ReadRoot::open(&self.folder).ok();
        let identity_at = |name: &str| root.as_ref().and_then(|root| root.identity(name));
        for entry in &survey.git_entries {
            if run.made.contains_key(entry) {
                continue;
            }
            let Some(identity) = identity_at(entry) else {
                continue;
            };
            if !known.contains(&identity)
                && run.proves_new(identity, born(&self.folder.join(entry)))
            {
                run.made.insert(entry.clone(), identity);
            }
        }
        let mut met: Vec<(u64, u64)> = survey
            .git_entries
            .iter()
            .filter_map(|entry| identity_at(entry))
            .collect();
        met.extend(survey.own_git.iter().map(|(_, identity)| *identity));
        // The folders the walk does not go into: their `.git`, by name.
        met.extend(
            survey
                .skipped
                .iter()
                .chain(&survey.too_long)
                .filter_map(|folder| identity_at(&format!("{folder}/.git"))),
        );
        run.seen.extend(met);
        if !survey.cut {
            run.last = Some(started);
        }
    }

    /// The `.git` the run made at `path`, archived: every file and link,
    /// read through descriptors, in a tree of its own (paths inside it).
    /// `None` past its bounds, or when it cannot be read.
    pub(crate) fn archive_git(&self, path: &str) -> Option<String> {
        let root = ReadRoot::open(&self.folder).ok()?;
        let git = root.folder(path).ok()??;
        let mut found: Vec<(String, Kind)> = Vec::new();
        let mut over = false;
        git.visit(|entry| {
            if found.len() >= GIT_ARCHIVE_ENTRIES {
                over = true;
                return crate::code::confined::Visit::Stop;
            }
            found.push((entry.name.clone(), entry.kind));
            crate::code::confined::Visit::Descend
        })
        .ok()?;
        if over {
            return None;
        }
        let mut total = 0u64;
        let mut entries: BTreeMap<String, Option<TreeEntry>> = BTreeMap::new();
        for (name, kind) in found {
            let (bytes, mode) = match kind {
                Kind::File => {
                    let mode = match git.mode(&name) {
                        Ok(Some(bits)) if bits & 0o111 != 0 => "100755",
                        _ => "100644",
                    };
                    match git.read_file(&name, GIT_ARCHIVE_BYTES) {
                        Ok(Read::Bytes(bytes)) => (bytes, mode),
                        _ => return None,
                    }
                }
                Kind::Link => (git.read_link(&name).ok()??, "120000"),
                _ => continue,
            };
            total += bytes.len() as u64;
            if total > GIT_ARCHIVE_BYTES {
                return None;
            }
            let sha = self.keep_blob(&bytes).ok()?;
            entries.insert(
                name,
                Some(TreeEntry {
                    mode: mode.to_string(),
                    sha,
                }),
            );
        }
        self.tree_with_many(super::walked::EMPTY_TREE, &entries)
            .ok()
    }

    /// What `lstat` says of everything in the `.git` at `path`, in one
    /// line: a new archive is taken only when it changed.
    pub(crate) fn git_folder_print(&self, path: &str) -> Option<String> {
        let root = ReadRoot::open(&self.folder).ok()?;
        let git = root.folder(path).ok()??;
        let mut text = String::new();
        let mut count = 0usize;
        git.visit(|entry| {
            count += 1;
            if count > GIT_ARCHIVE_ENTRIES {
                return crate::code::confined::Visit::Stop;
            }
            let changed = entry
                .status_changed
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |since| since.as_nanos());
            text.push_str(&format!(
                "{}:{}:{}:{changed}\n",
                entry.name, entry.size, entry.inode
            ));
            crate::code::confined::Visit::Descend
        })
        .ok()?;
        Some(super::sha_hex(text.as_bytes()))
    }

    /// Takes away the `.git` the run made at `path`, archived as `archive`:
    /// each file whose content is still the archived one goes (compared at
    /// the moment of removal, one exchange each); anything else stays, and
    /// the `.git` is then said left (`false`). Never a `.git` whose identity
    /// is not the one proved.
    pub(crate) fn take_back_git(
        &self,
        path: &str,
        identity: (u64, u64),
        archive: &str,
    ) -> Result<bool, AppError> {
        let root = self.fenced_root().map_err(failed)?;
        if root.identity(path) != Some(identity) {
            return Ok(false);
        }
        let listed = self.git(&["ls-tree", "-r", "-z", archive])?;
        let mut files: Vec<(String, TreeEntry)> = Vec::new();
        for line in super::split_nul(&listed) {
            let Some((meta, name)) = line.split_once('\t') else {
                continue;
            };
            let mut meta = meta.split(' ');
            if let (Some(mode), Some(_), Some(sha)) = (meta.next(), meta.next(), meta.next()) {
                files.push((
                    name.to_string(),
                    TreeEntry {
                        mode: mode.to_string(),
                        sha: sha.to_string(),
                    },
                ));
            }
        }
        files.sort_by_key(|(name, _)| std::cmp::Reverse(name.matches('/').count()));
        let mut whole = true;
        for (name, entry) in files {
            let at = format!("{path}/{name}");
            let side =
                crate::code::confined::temporary_for(name.rsplit('/').next().unwrap_or(&name));
            let mut kept = true;
            let removed = root.replace(&at, &side, &New::Missing, 256 * 1024 * 1024, |old| {
                let same = match old {
                    Old::Missing => true,
                    Old::File(bytes) | Old::Executable(bytes) => {
                        super::super::journal::blob_sha(bytes) == entry.sha
                    }
                    Old::Link(target) => super::super::journal::blob_sha(target) == entry.sha,
                    _ => false,
                };
                kept = !same;
                if same {
                    Verdict::Keep
                } else {
                    Verdict::Undo
                }
            });
            match removed {
                Ok(replaced) => {
                    if let Some(aside) = replaced.aside {
                        let late = aside.settle(256 * 1024 * 1024, |old| match old {
                            Old::Missing => Verdict::Keep,
                            _ => Verdict::Undo,
                        });
                        if matches!(late, Ok(true)) {
                            whole = false;
                        }
                    }
                    if kept {
                        whole = false;
                    }
                }
                Err(_) => whole = false,
            }
        }
        // The folders it leaves empty, the deepest first.
        let reader = ReadRoot::open(&self.folder).map_err(failed)?;
        let mut folders: Vec<String> = Vec::new();
        if let Some(git) = reader.folder(path).ok().flatten() {
            let _ = git.visit(|entry| {
                if entry.kind == Kind::Folder {
                    folders.push(entry.name.clone());
                }
                crate::code::confined::Visit::Descend
            });
        }
        folders.sort_by_key(|name| std::cmp::Reverse(name.matches('/').count()));
        for folder in folders {
            let _ = root.remove_empty_folder(&format!("{path}/{folder}"));
        }
        let gone = root.remove_empty_folder(path).unwrap_or(false);
        Ok(whole && gone)
    }
}
