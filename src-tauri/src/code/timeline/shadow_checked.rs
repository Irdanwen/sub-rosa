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

/// How many entries the survey before an add looks at (it reads names and
/// the kinds `readdir` gives, not a stat per entry).
const SURVEY_CAP: usize = 2_000_000;

#[cfg(test)]
thread_local! {
    /// A lower cap on the survey, for a test.
    pub(crate) static TEST_SURVEY_CAP: std::cell::Cell<Option<usize>> =
        const { std::cell::Cell::new(None) };
    /// A path the listings read after a complaint do not name, for a test
    /// (a cause none of them sees).
    pub(crate) static TEST_UNNAMED: std::cell::RefCell<Option<String>> =
        const { std::cell::RefCell::new(None) };
}

fn survey_cap() -> usize {
    #[cfg(test)]
    if let Some(cap) = TEST_SURVEY_CAP.with(std::cell::Cell::get) {
        return cap;
    }
    SURVEY_CAP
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

    /// What a missed path looks like from outside, to tell whether it
    /// changed while it stayed missed, or `None` when that cannot be told
    /// (the miss is then new at every snapshot). Only a folder that cannot
    /// be gone through (no search permission for the app: `0o000`,
    /// `0o600`) has a print: its own stat (size, times, inode, mode). No
    /// name in it can be looked up, so nothing in it can be listed; writing
    /// in it takes a descriptor opened before, a hard link made before, a
    /// mapping, or a `chmod`, which moves the folder's change time. Those
    /// held from before are a background process's: while one the run
    /// follows is alive, every miss is new (`RunTimeline::snapshot`). A
    /// folder that can be gone through but not listed (`0o300`), a file,
    /// a folder past the cap, an unexplained complaint: no print.
    pub(crate) fn miss_print(&self, left: &LeftOut) -> Option<String> {
        if left.why != LeftOutWhy::NotAdded || left.path.chars().any(char::is_control) {
            return None;
        }
        let path = self.folder.join(&left.path);
        let meta = std::fs::symlink_metadata(&path).ok()?;
        if !meta.is_dir() {
            return None;
        }
        match std::fs::symlink_metadata(path.join(".")) {
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {}
            _ => return None,
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            Some(format!(
                "{} {} {} {} {} {} {}",
                meta.size(),
                meta.mtime(),
                meta.mtime_nsec(),
                meta.ctime(),
                meta.ctime_nsec(),
                meta.ino(),
                meta.mode()
            ))
        }
        #[cfg(not(unix))]
        {
            let _ = meta;
            None
        }
    }

    /// One walk of the folder before an add ([`Root::survey`]): the folders
    /// that cannot be read and the `.git` entries, the rebuilt folders, the
    /// nested repositories and what was left out at the start not gone
    /// into, within [`SURVEY_CAP`] entries and `deadline`.
    pub(super) fn survey(
        &self,
        nested: &BTreeSet<String>,
        frozen: Option<&Frozen>,
        deadline: std::time::Instant,
    ) -> crate::code::confined::Survey {
        use crate::code::confined::{Root, Survey};
        let Ok(root) = Root::open(&self.folder) else {
            return Survey {
                cut: true,
                ..Survey::default()
            };
        };
        root.survey(
            |name| {
                let leaf = name.rsplit('/').next().unwrap_or(name);
                REBUILT_DIRS.contains(&leaf)
                    || nested.contains(name)
                    || frozen.is_some_and(|frozen| frozen.covers(name))
            },
            survey_cap(),
            deadline,
        )
    }

    /// `add -A`, the folders that cannot be read left out by an ignore
    /// file (`core.excludesFile`, the store's own rules untouched). A name
    /// no ignore line can hold is not written there: git may then die on
    /// it, which the snapshot says.
    pub(super) fn add_all(
        &self,
        survey: &crate::code::confined::Survey,
        limit: std::time::Duration,
    ) -> Result<std::process::Output, AppError> {
        let ignore = self.index_path().with_extension("unreadable");
        let mut patterns = String::new();
        for folder in &survey.unopenable {
            if let Some(pattern) = super::exclude_pattern(folder, true) {
                patterns.push_str(&pattern);
                patterns.push('\n');
            }
        }
        if patterns.is_empty() {
            return self.git_output_within(&["add", "-A", "--ignore-errors", "--", "."], limit);
        }
        std::fs::write(&ignore, patterns).map_err(super::failed)?;
        let setting = format!("core.excludesFile={}", ignore.display());
        let output = self.git_output_within(
            &["-c", &setting, "add", "-A", "--ignore-errors", "--", "."],
            limit,
        );
        let _ = std::fs::remove_file(&ignore);
        output
    }

    /// The `.git` entries the survey found that git never records: all but
    /// the person's own (when the folder is the top of their repository)
    /// and those of known nested repositories; each named, never read.
    pub(super) fn git_entries_left_out(
        &self,
        survey: &crate::code::confined::Survey,
        nested: &BTreeSet<String>,
    ) -> Vec<LeftOut> {
        let own_top = self
            .repo
            .as_ref()
            .is_some_and(|repo| repo.toplevel == self.folder);
        survey
            .git_entries
            .iter()
            .filter(|name| match name.rsplit_once('/') {
                None => !own_top,
                Some((parent, _)) => !nested.contains(parent),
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
        unopenable: &[String],
    ) -> Result<Checked, AppError> {
        let _ = frozen;
        let unopenable: Vec<String> = unopenable.to_vec();
        let mut checked = Checked::default();
        // Something git or the app could not account for: said, whatever
        // else is named.
        let mut unexplained = false;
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
        // The folders already named are left out of every listing that
        // follows (an ignore file for the walks, an excluding pathspec for
        // the tracked entries): what git says about them is then nothing
        // new, and a word from git still means something unexplained.
        let named_folders = self.index_path().with_extension("named");
        let mut patterns = String::new();
        for folder in &unopenable {
            // A name no gitignore line can hold (a control character) is
            // not written there, and the complaint stays unexplained (the
            // check that runs the add again, `complains_beyond`, refuses
            // the same name and says so too).
            match super::exclude_pattern(folder, true) {
                Some(pattern) => {
                    patterns.push_str(&pattern);
                    patterns.push('\n');
                }
                None => unexplained = true,
            }
        }
        std::fs::write(&named_folders, patterns).map_err(super::failed)?;
        let checked_result = self.after_complaint_listed(
            nested,
            &unopenable,
            &named_folders,
            &mut unexplained,
            &mut checked,
        );
        let _ = std::fs::remove_file(&named_folders);
        checked_result?;
        Ok(checked)
    }

    /// The listings of [`Store::after_complaint`], the named folders left
    /// out (`named_folders`, an ignore file).
    fn after_complaint_listed(
        &self,
        nested: &BTreeSet<String>,
        unopenable: &[String],
        named_folders: &Path,
        unexplained: &mut bool,
        checked: &mut Checked,
    ) -> Result<(), AppError> {
        let under_unopenable = |name: &str| {
            unopenable
                .iter()
                .any(|folder| name == folder || name.starts_with(&format!("{folder}/")))
        };
        let mut tracked: Vec<String> = vec!["diff-files".into(), "-z".into(), "--name-only".into()];
        tracked.push("--".into());
        tracked.push(".".into());
        for folder in unopenable {
            tracked.push(format!(":(exclude,literal,top){folder}"));
        }
        let mut others: Vec<String> = vec![
            "ls-files".into(),
            "-z".into(),
            "--others".into(),
            "--exclude-standard".into(),
        ];
        others.push(format!("--exclude-from={}", named_folders.display()));
        for folder in unopenable {
            checked.left_out.push(LeftOut {
                path: folder.clone(),
                why: LeftOutWhy::NotAdded,
            });
        }
        let tracked: Vec<&str> = tracked.iter().map(String::as_str).collect();
        let stale = self.listing_in(&tracked, unexplained, true)?;
        for name in nul_entries(&stale) {
            let name = shown(name);
            if !under_unopenable(&name) {
                checked.left_out.push(LeftOut {
                    path: name,
                    why: LeftOutWhy::NotAdded,
                });
            }
        }
        let others: Vec<&str> = others.iter().map(String::as_str).collect();
        let left = self.listing(&others, unexplained)?;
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
        if !*unexplained {
            *unexplained = self.complains_beyond(checked, unopenable)?;
        }
        if *unexplained {
            checked.left_out.push(LeftOut {
                path: ".".to_string(),
                why: LeftOutWhy::Complained,
            });
        }
        Ok(())
    }

    /// Runs `args` (a listing) and returns its output; any word on git's
    /// error stream sets `unexplained` (its content is never read).
    pub(crate) fn listing(
        &self,
        args: &[&str],
        unexplained: &mut bool,
    ) -> Result<Vec<u8>, AppError> {
        self.listing_in(args, unexplained, false)
    }

    /// [`Store::listing`], with pathspec magic read (`magic`) for an
    /// excluding pathspec.
    fn listing_in(
        &self,
        args: &[&str],
        unexplained: &mut bool,
        magic: bool,
    ) -> Result<Vec<u8>, AppError> {
        let mut command = self.shadow();
        if magic {
            command.env_remove("GIT_LITERAL_PATHSPECS");
        }
        command.args(args);
        let output = super::run_within(&mut command, None, self.limit)?;
        if !output.status.success() {
            return Err(super::failed("git could not list what the snapshot missed"));
        }
        if !output.stderr.is_empty() {
            *unexplained = true;
        }
        Ok(output.stdout)
    }

    /// Whether `add -A`, run again on a copy of the index with everything
    /// `checked` names left out (the repositories already known are left
    /// out by the store's own rules), still says anything.
    pub(crate) fn complains_beyond(
        &self,
        checked: &Checked,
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
        // Files named: left out by an excluding pathspec. Folders (named,
        // or nested repositories found now): left out by an ignore file,
        // and their entries out of the copy, so git neither walks nor
        // refreshes them. The repositories already known are ignored by
        // the store's own rules (naming them again would make git say so).
        let folders: Vec<&str> = unopenable
            .iter()
            .map(String::as_str)
            .chain(checked.nested.iter().map(String::as_str))
            .collect();
        for left in &checked.left_out {
            if left.why == LeftOutWhy::Complained || folders.contains(&left.path.as_str()) {
                continue;
            }
            specs.extend_from_slice(format!(":(exclude,literal,top){}", left.path).as_bytes());
            specs.push(0);
        }
        let ignore = self.index_path().with_extension("check-ignore");
        let mut patterns = String::new();
        for folder in &folders {
            match super::exclude_pattern(folder, true) {
                Some(pattern) => {
                    patterns.push_str(&pattern);
                    patterns.push('\n');
                }
                // Not expressible: the complaint is not accounted for.
                None => {
                    let _ = std::fs::remove_file(&scratch);
                    return Ok(true);
                }
            }
        }
        let result = (|| -> Result<bool, AppError> {
            std::fs::write(&ignore, &patterns).map_err(super::failed)?;
            if !folders.is_empty() {
                let mut listed = self.shadow();
                listed
                    .env("GIT_INDEX_FILE", &scratch)
                    .args(["ls-files", "-z", "--"]);
                for folder in &folders {
                    listed.arg(folder);
                }
                let entries = super::run(&mut listed)?;
                if !entries.stdout.is_empty() {
                    let mut out = self.shadow();
                    out.env("GIT_INDEX_FILE", &scratch).args([
                        "update-index",
                        "-z",
                        "--force-remove",
                        "--stdin",
                    ]);
                    super::run_within(&mut out, Some(&entries.stdout), self.limit)?;
                }
            }
            let mut command = self.shadow();
            command
                .env("GIT_INDEX_FILE", &scratch)
                .env_remove("GIT_LITERAL_PATHSPECS")
                .arg("-c")
                .arg(format!("core.excludesFile={}", ignore.display()))
                .args([
                    "add",
                    "-A",
                    "--ignore-errors",
                    "--pathspec-from-file=-",
                    "--pathspec-file-nul",
                ]);
            let output = super::run_within(&mut command, Some(&specs), self.limit)?;
            Ok(!output.status.success() || !output.stderr.is_empty())
        })();
        let _ = std::fs::remove_file(&scratch);
        let _ = std::fs::remove_file(&ignore);
        result
    }
}
