//! What a snapshot did not record when git complained, read from the
//! store's own state and from the disk, never from git's words (ADR-0124,
//! addendum of 2026-11-08).
//!
//! A file name can be made to read like any complaint git prints (a folder
//! named `x'` then a newline then `error: 'src`, a file whose name carries
//! `' does not have a commit checked out`): a name taken from that text is
//! a name the agent chose. So git's saying anything on its error stream
//! only tells THAT something was skipped. WHAT was skipped is read again in
//! NUL-separated output (`diff-files -z`, `ls-files -z --others`), and each
//! claim is checked on the disk: a nested repository is one whose `.git`
//! entry is there (not followed), a folder that cannot be listed is one a
//! confined walk could not open.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::frozen::{Frozen, LeftOut, LeftOutWhy};
use super::{relative_name, Store, REBUILT_DIRS};
use crate::domain::types::AppError;

/// How many entries the walk for unreadable folders looks at.
const WALK_CAP: usize = 200_000;

#[cfg(test)]
thread_local! {
    /// A lower cap on that walk, for a test.
    pub(crate) static TEST_WALK_CAP: std::cell::Cell<Option<usize>> =
        const { std::cell::Cell::new(None) };
    /// A path the listings read after a complaint do not name, for a test
    /// (a cause none of them sees).
    pub(crate) static TEST_UNNAMED: std::cell::RefCell<Option<String>> =
        const { std::cell::RefCell::new(None) };
}

fn walk_cap() -> usize {
    #[cfg(test)]
    if let Some(cap) = TEST_WALK_CAP.with(std::cell::Cell::get) {
        return cap;
    }
    WALK_CAP
}

/// What [`Store::after_complaint`] found.
#[derive(Debug, Default)]
pub(crate) struct Checked {
    pub left_out: Vec<LeftOut>,
    pub nested: BTreeSet<String>,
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

    /// Whether the folder `name` holds a `.git` entry, read through
    /// descriptors (no link followed on the way).
    pub(super) fn holds_git(&self, name: &str) -> bool {
        use crate::code::confined::{Kind, Root};
        Root::open(&self.folder)
            .ok()
            .and_then(|root| root.kind(&format!("{name}/.git")).ok())
            .is_some_and(|kind| kind != Kind::Missing)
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

    /// What `add -A` did not record, after git complained: read again from
    /// the store's state and the disk. `before` is the index as it was
    /// before the add; `nested` the repositories already known.
    ///
    /// - A folder a confined walk cannot open: its entries keep their
    ///   last recorded version (git, unable to list it, took its files as
    ///   gone), and it is named.
    /// - A tracked file whose index entry is not what the disk holds
    ///   (`diff-files -z`): named.
    /// - An untracked file the add left (`ls-files -z --others
    ///   --exclude-standard`): named; a folder git lists there is a nested
    ///   repository when its `.git` entry is on the disk, named otherwise.
    /// - A gitlink the add made: a nested repository.
    ///
    /// Whenever the complaint is not wholly accounted for by what is named
    /// (the add, run again with all of it left out, still says something;
    /// a listing itself complains; the walk was cut), the snapshot also
    /// says that git complained (`LeftOutWhy::Complained`).
    pub(super) fn after_complaint(
        &self,
        before: &Path,
        frozen: Option<&Frozen>,
        nested: &BTreeSet<String>,
    ) -> Result<Checked, AppError> {
        use crate::code::confined::Root;
        let mut checked = Checked::default();
        let skip = |name: &str| {
            let leaf = name.rsplit('/').next().unwrap_or(name);
            leaf == ".git"
                || REBUILT_DIRS.contains(&leaf)
                || nested.contains(name)
                || frozen.is_some_and(|frozen| frozen.covers(name))
        };
        let (unopenable, cut) = Root::open(&self.folder)
            .map(|root| root.unopenable(skip, walk_cap()))
            .unwrap_or_else(|_| (Vec::new(), true));
        // Something git or the app could not account for: said, whatever
        // else is named.
        let mut unexplained = cut;
        if !unopenable.is_empty() && before.exists() {
            let mut command = self.shadow();
            command
                .env("GIT_INDEX_FILE", before)
                .args(["ls-files", "-s", "-z", "--"]);
            for folder in &unopenable {
                command.arg(folder);
            }
            let entries = super::run(&mut command)?;
            if entries.status.success() && !entries.stdout.is_empty() {
                let mut restore = self.shadow();
                restore.args(["update-index", "-z", "--index-info"]);
                let output = super::run_within(&mut restore, Some(&entries.stdout), self.limit)?;
                if !output.status.success() {
                    return Err(super::failed(
                        "the index of a folder that cannot be read was not kept",
                    ));
                }
            }
        }
        let under_unopenable = |name: &str| {
            unopenable
                .iter()
                .any(|folder| name == folder || name.starts_with(&format!("{folder}/")))
        };
        for folder in &unopenable {
            checked.left_out.push(LeftOut {
                path: folder.clone(),
                why: LeftOutWhy::NotAdded,
            });
        }
        let stale = self.listing(&["diff-files", "-z", "--name-only"], &mut unexplained)?;
        for name in nul_entries(&stale) {
            let name = shown(name);
            if !under_unopenable(&name) {
                checked.left_out.push(LeftOut {
                    path: name,
                    why: LeftOutWhy::NotAdded,
                });
            }
        }
        let left = self.listing(
            &["ls-files", "-z", "--others", "--exclude-standard"],
            &mut unexplained,
        )?;
        for raw in nul_entries(&left) {
            let bare = shown(raw.strip_suffix(b"/").unwrap_or(raw));
            // A test stands for a cause no listing names.
            #[cfg(test)]
            if TEST_UNNAMED.with(|unnamed| unnamed.borrow().as_deref() == Some(bare.as_str())) {
                continue;
            }
            if under_unopenable(&bare) || nested.contains(&bare) {
                continue;
            }
            if raw.ends_with(b"/") && self.holds_git(&bare) {
                checked.nested.insert(bare);
            } else if !matches!(
                self.readable(raw.strip_suffix(b"/").unwrap_or(raw)),
                Readable::Gone
            ) {
                checked.left_out.push(LeftOut {
                    path: bare,
                    why: LeftOutWhy::NotAdded,
                });
            }
        }
        for (mode, name) in self.staged()? {
            if mode == "160000" && !nested.contains(&name) && self.holds_git(&name) {
                checked.nested.insert(name);
            }
        }
        // Whether what is named accounts for the whole complaint: the add
        // runs again, on a copy of the index, with everything named left
        // out; any word from git then is something nothing named explains.
        if !unexplained {
            unexplained = self.complains_beyond(&checked, nested, &unopenable)?;
        }
        if unexplained {
            checked.left_out.push(LeftOut {
                path: ".".to_string(),
                why: LeftOutWhy::Complained,
            });
        }
        Ok(checked)
    }

    /// Runs `args` (a listing) and returns its output; any word on git's
    /// error stream sets `unexplained` (its content is never read).
    pub(crate) fn listing(
        &self,
        args: &[&str],
        unexplained: &mut bool,
    ) -> Result<Vec<u8>, AppError> {
        let output = self.git_output_within(args, self.limit)?;
        if !output.status.success() {
            return Err(super::failed("git could not list what the snapshot missed"));
        }
        if !output.stderr.is_empty() {
            *unexplained = true;
        }
        Ok(output.stdout)
    }

    /// Whether `add -A`, run again on a copy of the index with everything
    /// `checked` names (and the nested repositories) left out, still says
    /// anything.
    pub(crate) fn complains_beyond(
        &self,
        checked: &Checked,
        nested: &BTreeSet<String>,
        unopenable: &[String],
    ) -> Result<bool, AppError> {
        let scratch = self.index_path().with_extension("check");
        let _ = std::fs::remove_file(&scratch);
        if std::fs::copy(self.index_path(), &scratch).is_err() {
            return Ok(true);
        }
        // The whole folder (git runs at its top), less what is named.
        let mut specs: Vec<u8> = b".".to_vec();
        specs.push(0);
        let named = checked
            .left_out
            .iter()
            .map(|left| left.path.as_str())
            .chain(checked.nested.iter().map(String::as_str))
            .chain(nested.iter().map(String::as_str))
            .chain(unopenable.iter().map(String::as_str));
        for name in named {
            specs.extend_from_slice(format!(":(exclude,literal,top){name}").as_bytes());
            specs.push(0);
        }
        let mut command = self.shadow();
        command
            .env("GIT_INDEX_FILE", &scratch)
            .env_remove("GIT_LITERAL_PATHSPECS")
            .args([
                "add",
                "-A",
                "--ignore-errors",
                "--pathspec-from-file=-",
                "--pathspec-file-nul",
            ]);
        let output = super::run_within(&mut command, Some(&specs), self.limit);
        let _ = std::fs::remove_file(&scratch);
        let output = output?;
        Ok(!output.status.success() || !output.stderr.is_empty())
    }
}
