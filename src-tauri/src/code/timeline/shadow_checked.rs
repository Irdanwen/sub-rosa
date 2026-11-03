//! The app's own walk of the folder before a snapshot, and what is read on
//! the disk rather than taken from git's words (ADR-0124, addenda "no name
//! is ever taken from git's error text", 2026-11-01, and "the index is fed
//! by the walk", 2026-11-02).
//!
//! A file name can be made to read like any complaint git prints, so
//! nothing here is ever read from git's error stream: a nested repository
//! is one whose `.git` entry is there (not followed), a folder that cannot
//! be listed is one a confined walk could not open, a path git refused is
//! one that no longer opens.

use std::collections::BTreeSet;
use std::path::PathBuf;

use super::frozen::{Frozen, LeftOut, LeftOutWhy};
use super::{relative_name, Store, REBUILT_DIRS};
use crate::domain::types::AppError;

/// How many entries the walk before a snapshot looks at (it reads names
/// and the kinds `readdir` gives, not a stat per entry). Past it, the
/// snapshot fails: a review is then blocked and a rewind refused, which is
/// safe, and which an agent can cause cheaply (the step says `Failed`).
/// Measured: 40,000 locked folders cost a whole snapshot about 2.5 s on a
/// loaded machine, so 400,000 entries stay within a snapshot's 30 s; the
/// cap, not the clock, decides.
pub(crate) const SURVEY_CAP: usize = 400_000;

#[cfg(test)]
thread_local! {
    /// A lower cap on the survey, for a test.
    pub(crate) static TEST_SURVEY_CAP: std::cell::Cell<Option<usize>> =
        const { std::cell::Cell::new(None) };
}

/// A fault a test injects into a whole snapshot of a folder.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SnapshotFault {
    /// The snapshot fails.
    Fails,
    /// The snapshot sees nothing new: the tree of the index as it stands.
    Blind,
    /// The snapshot takes a second and a half longer, then goes on.
    Slow,
}

#[cfg(test)]
pub(crate) static TEST_SNAPSHOT_FAULT: std::sync::Mutex<
    std::collections::BTreeMap<std::path::PathBuf, SnapshotFault>,
> = std::sync::Mutex::new(std::collections::BTreeMap::new());

#[cfg(test)]
pub(super) fn test_snapshot_fault(folder: &std::path::Path) -> Option<SnapshotFault> {
    TEST_SNAPSHOT_FAULT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(folder)
        .copied()
}

fn survey_cap() -> usize {
    #[cfg(test)]
    if let Some(cap) = TEST_SURVEY_CAP.with(std::cell::Cell::get) {
        return cap;
    }
    SURVEY_CAP
}

/// Whether a path can be added now.
pub(super) enum Readable {
    /// No longer there: nothing to record, nothing missed.
    Gone,
    /// A regular file that opens, or a link that reads.
    Yes,
    /// Anything else: a folder, a file that does not open.
    No,
}

/// The entries of NUL-separated output, as bytes (a name that is not UTF-8
/// is kept as it is, never dropped).
pub(super) fn nul_entries(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
}

/// A name as git gave it, for the disk and for git's command line.
pub(super) fn os_name(name: &[u8]) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt as _;
        PathBuf::from(std::ffi::OsStr::from_bytes(name))
    }
    #[cfg(not(unix))]
    {
        PathBuf::from(String::from_utf8_lossy(name).into_owned())
    }
}

/// A name as it is shown (what a person or a model reads).
pub(super) fn shown(name: &[u8]) -> String {
    String::from_utf8_lossy(name).into_owned()
}

impl Store {
    /// The path of `name` (git's bytes) in the folder.
    pub(super) fn on_disk(&self, name: &[u8]) -> PathBuf {
        self.folder.join(os_name(name))
    }

    /// Whether `name` can be added now, read on the disk (not followed).
    pub(super) fn readable(&self, name: &[u8]) -> Readable {
        let path = self.on_disk(name);
        match std::fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Readable::Gone,
            Err(_) => Readable::No,
            Ok(meta) if meta.file_type().is_symlink() => {
                if std::fs::read_link(&path).is_ok() {
                    Readable::Yes
                } else {
                    Readable::No
                }
            }
            Ok(meta) if meta.is_file() => {
                let mut options = std::fs::OpenOptions::new();
                options.read(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt as _;
                    options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
                }
                if options.open(&path).is_ok() {
                    Readable::Yes
                } else {
                    Readable::No
                }
            }
            Ok(_) => Readable::No,
        }
    }

    /// Whether the entry `name` (at the top of the folder) is the person's
    /// own git folder: spelled `.git` exactly, at the top of their
    /// repository, and the same file as the repository's git folder (its
    /// device and inode), or a plain `gitdir:` file that leads to it. A link
    /// is never one.
    pub(super) fn is_the_repository_git(&self, name: &str) -> bool {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            let Some(repo) = self.repo.as_ref() else {
                return false;
            };
            if name != ".git" || repo.toplevel != self.folder {
                return false;
            }
            let entry = self.folder.join(name);
            let Ok(meta) = std::fs::symlink_metadata(&entry) else {
                return false;
            };
            let target = if meta.is_dir() {
                Some(meta)
            } else if meta.is_file() {
                std::fs::read_to_string(&entry)
                    .ok()
                    .and_then(|text| {
                        text.strip_prefix("gitdir:")
                            .map(|rest| rest.trim().to_string())
                    })
                    .and_then(|dir| std::fs::metadata(self.folder.join(dir)).ok())
            } else {
                None
            };
            let Ok(git) = std::fs::metadata(&repo.git_dir) else {
                return false;
            };
            target.is_some_and(|target| (target.dev(), target.ino()) == (git.dev(), git.ino()))
        }
        #[cfg(not(unix))]
        {
            self.repo
                .as_ref()
                .is_some_and(|repo| repo.toplevel == self.folder && name == ".git")
        }
    }

    /// Whether the folder `name` holds a `.git` entry, read through
    /// descriptors (no link followed on the way).
    pub(super) fn holds_git(&self, name: &str) -> bool {
        use crate::code::confined::{Kind, Root};
        Root::open(&self.folder)
            .ok()
            .and_then(|root| root.kind(&format!("{name}/.git")).ok())
            .is_some_and(|kind| kind != Kind::Missing)
    }

    /// One walk of the folder before an add ([`Root::survey`]): the folders
    /// that cannot be read and the `.git` entries, the rebuilt folders, the
    /// nested repositories and what was left out at the start not gone
    /// into, within [`SURVEY_CAP`] entries and `deadline`.
    pub(super) fn survey(
        &self,
        nested: &BTreeSet<String>,
        frozen: Option<&Frozen>,
        rebuilt_tracked: &BTreeSet<String>,
        sides: &super::super::journal::Sides,
        deadline: std::time::Instant,
    ) -> crate::code::confined::Survey {
        use crate::code::confined::{Root, Survey};
        let Ok(root) = Root::open(&self.folder) else {
            return Survey {
                cut: true,
                ..Survey::default()
            };
        };
        root.survey_with(
            |name| {
                let leaf = name.rsplit('/').next().unwrap_or(name);
                (REBUILT_DIRS.contains(&leaf) && !rebuilt_tracked.contains(name))
                    || nested.contains(name)
                    || frozen.is_some_and(|frozen| frozen.covers(name))
            },
            // A temporary is one a stopped rewind's journal lists, never a
            // name of its shape (an agent can make one).
            |name, leaf| sides.is_aside(name, leaf),
            survey_cap(),
            deadline,
        )
    }

    /// The `.git` entries the survey found that git never records: all but
    /// the person's own (when the folder is the top of their repository)
    /// and those of known nested repositories; each named, never read.
    pub(super) fn git_entries_left_out(
        &self,
        survey: &crate::code::confined::Survey,
        nested: &BTreeSet<String>,
    ) -> Vec<LeftOut> {
        survey
            .git_entries
            .iter()
            .filter(|name| match name.rsplit_once('/') {
                // At the top, only the person's own git folder, known by
                // what it IS (the same file as the repository's), never by
                // the shape of its name: `GIT~1` or `.git.` beside it is
                // named.
                None => !self.is_the_repository_git(name),
                // In a nested repository, only its own `.git`, spelled so.
                Some((parent, leaf)) => !(leaf == ".git" && nested.contains(parent)),
            })
            .map(|name| LeftOut {
                path: name.clone(),
                why: LeftOutWhy::InsideGit,
            })
            .collect()
    }

    /// The ignored paths now, as bytes (git lists a folder ignored whole as
    /// one entry, `dir/`).
    pub(super) fn ignored_now_raw(&self) -> Result<Vec<Vec<u8>>, AppError> {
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
        Ok(nul_entries(&listed)
            .filter(|name| {
                relative_name(&os_name(name.strip_suffix(b"/").unwrap_or(name))).is_some()
            })
            .map(<[u8]>::to_vec)
            .collect())
    }
}
