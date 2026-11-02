//! What a snapshot did not record when git complained, read from the
//! store's own state and from the disk, never from git's words (ADR-0124,
//! addendum "no name is ever taken from git's error text", 2026-11-01).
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

/// How many `add`s of a folder git dies on (exit 128, nothing written), for
/// a test: `u32::MAX` for every one. Keyed by folder, since a snapshot runs
/// on whatever thread the caller uses.
#[cfg(test)]
pub(crate) static TEST_ADD_DIES: std::sync::Mutex<
    std::collections::BTreeMap<std::path::PathBuf, u32>,
> = std::sync::Mutex::new(std::collections::BTreeMap::new());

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
pub(super) fn test_snapshot_fault(folder: &Path) -> Option<SnapshotFault> {
    TEST_SNAPSHOT_FAULT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(folder)
        .copied()
}

#[cfg(test)]
fn test_add_dies(folder: &Path) -> Option<std::process::Output> {
    use std::os::unix::process::ExitStatusExt as _;
    let mut dies = TEST_ADD_DIES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let left = dies.get_mut(folder)?;
    if *left == 0 {
        return None;
    }
    if *left != u32::MAX {
        *left -= 1;
    }
    Some(std::process::Output {
        status: std::process::ExitStatus::from_raw(128 << 8),
        stdout: Vec::new(),
        stderr: b"fatal: injected by a test\n".to_vec(),
    })
}

fn survey_cap() -> usize {
    #[cfg(test)]
    if let Some(cap) = TEST_SURVEY_CAP.with(std::cell::Cell::get) {
        return cap;
    }
    SURVEY_CAP
}

/// How many folders that cannot be read are left out one by one; past it,
/// by group ([`Store::group_unopenable`]).
pub(crate) const UNOPENABLE_CAP: usize = 256;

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

    /// Writes the ignore file of the folders the walk found it cannot read
    /// (a file of this snapshot's own) and gives it to every git of this
    /// snapshot (`Store::shadow`, through the snapshot's scope). A name no
    /// ignore line can hold is not written: the add leaves it out by
    /// pathspec (`Store::add_all`).
    pub(super) fn leave_out_unreadable(
        &self,
        survey: &crate::code::confined::Survey,
    ) -> Result<(), AppError> {
        let path = self
            .index_path()
            .with_extension(format!("walked-{}", uuid::Uuid::new_v4().simple()));
        let mut patterns = String::new();
        for folder in &survey.unopenable {
            if let Some(pattern) = super::exclude_pattern(folder, true) {
                patterns.push_str(&pattern);
                patterns.push('\n');
            }
        }
        std::fs::write(&path, patterns).map_err(super::failed)?;
        super::scope_excludes(path);
        Ok(())
    }

    /// Past [`UNOPENABLE_CAP`] folders that cannot be read, each pattern
    /// git is given costs it on every path it walks: the folders are
    /// grouped at the deepest common level that brings them under the cap
    /// (`a/b/x1` .. `a/b/x9000` become `a/b`), and the group is left out
    /// in their place, named like them (`NotAdded`): what is readable in it
    /// is not added while it stays grouped, and its earlier version stays.
    /// Never deeper than the first level, never the folder itself.
    pub(super) fn group_unopenable(survey: &mut crate::code::confined::Survey) {
        if survey.unopenable.len() <= UNOPENABLE_CAP {
            return;
        }
        let deepest = survey
            .unopenable
            .iter()
            .map(|folder| folder.split('/').count())
            .max()
            .unwrap_or(1);
        let mut grouped: Vec<String> = Vec::new();
        for depth in (1..deepest).rev() {
            let mut at: BTreeSet<String> = BTreeSet::new();
            for folder in &survey.unopenable {
                let parts: Vec<&str> = folder.split('/').collect();
                at.insert(parts[..depth.min(parts.len())].join("/"));
            }
            // One under another: the upper one covers it.
            let kept: Vec<String> = at
                .iter()
                .filter(|folder| {
                    let parts: Vec<&str> = folder.split('/').collect();
                    !(1..parts.len()).any(|upper| at.contains(&parts[..upper].join("/")))
                })
                .cloned()
                .collect();
            grouped = kept;
            if grouped.len() <= UNOPENABLE_CAP {
                break;
            }
        }
        if !grouped.is_empty() {
            tracing::warn!(
                folders = survey.unopenable.len(),
                groups = grouped.len(),
                "timeline: folders that cannot be read are left out by group"
            );
            survey.unopenable = grouped;
        }
    }

    /// `add -A`, the folders that cannot be read left out by an ignore
    /// file (`core.excludesFile`, the store's own rules untouched). A name
    /// no ignore line can hold is not written there: git may then die on
    /// it, which the snapshot says.
    pub(super) fn add_all(
        &self,
        survey: &crate::code::confined::Survey,
        odd_files: &[String],
        limit: std::time::Duration,
    ) -> Result<std::process::Output, AppError> {
        // A fault a test injects: git dying (128) without writing anything.
        // Compiled out of every build but the tests.
        #[cfg(test)]
        if let Some(output) = test_add_dies(&self.folder) {
            return Ok(output);
        }
        // A folder whose name an ignore line can hold is left out by the
        // walk's ignore file (`Store::leave_out_unreadable`: git then does
        // not even open it); any other path (a folder or a large file whose
        // name holds a control character) by an excluding pathspec,
        // NUL-separated, literal.
        let mut specs: Vec<u8> = b".".to_vec();
        specs.push(0);
        let mut by_spec = false;
        for folder in &survey.unopenable {
            if super::exclude_pattern(folder, true).is_none() {
                specs.extend_from_slice(format!(":(exclude,literal,top){folder}").as_bytes());
                specs.push(0);
                by_spec = true;
            }
        }
        for file in odd_files {
            specs.extend_from_slice(format!(":(exclude,literal,top){file}").as_bytes());
            specs.push(0);
            by_spec = true;
        }
        let mut command = self.shadow();
        if by_spec {
            command.env_remove("GIT_LITERAL_PATHSPECS").args([
                "add",
                "-A",
                "--ignore-errors",
                "--pathspec-from-file=-",
                "--pathspec-file-nul",
            ]);
            super::run_within(&mut command, Some(&specs), limit)
        } else {
            command.args(["add", "-A", "--ignore-errors", "--", "."]);
            super::run_within(&mut command, None, limit)
        }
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

    /// Whether `name` on the disk is exactly what `entry` says the store
    /// holds of it (`None`: nothing there), read through descriptors
    /// without following a link: a file's bytes hashed as git hashes a
    /// blob, a link's target. Anything that cannot be read, or that is
    /// larger than what is compared, is not a match: a rewind then leaves
    /// it as it is (ADR-0124, the rewind's second invariant).
    pub(crate) fn disk_matches(&self, name: &str, entry: Option<&super::TreeEntry>) -> bool {
        use crate::code::confined::{Kind, Read, Root};
        const COMPARED: u64 = 256 * 1024 * 1024;
        let Ok(root) = Root::open(&self.folder) else {
            return false;
        };
        let blob = |bytes: &[u8]| {
            let mut hasher = sha1_smol::Sha1::new();
            hasher.update(format!("blob {}\0", bytes.len()).as_bytes());
            hasher.update(bytes);
            hasher.digest().to_string()
        };
        match entry {
            None => matches!(root.kind(name), Ok(Kind::Missing)),
            Some(entry) if entry.mode == "120000" => match root.read_link(name) {
                Ok(Some(target)) => blob(&target) == entry.sha,
                _ => false,
            },
            Some(entry) if entry.mode == "100644" || entry.mode == "100755" => {
                match root.read_file(name, COMPARED) {
                    Ok(Read::Bytes(bytes)) => blob(&bytes) == entry.sha,
                    _ => false,
                }
            }
            Some(_) => false,
        }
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
        odd_files: &[String],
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
        // A name no gitignore line can hold (a control character) is left
        // out by an excluding pathspec instead, NUL-free on the command
        // line (one argument per name), literal.
        let mut by_spec: Vec<String> = Vec::new();
        for folder in &unopenable {
            match super::exclude_pattern(folder, true) {
                Some(pattern) => {
                    patterns.push_str(&pattern);
                    patterns.push('\n');
                }
                None => by_spec.push(folder.clone()),
            }
        }
        std::fs::write(&named_folders, patterns).map_err(super::failed)?;
        let checked_result = self.after_complaint_listed(
            nested,
            &unopenable,
            &by_spec,
            odd_files,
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
    #[allow(clippy::too_many_arguments)]
    fn after_complaint_listed(
        &self,
        nested: &BTreeSet<String>,
        unopenable: &[String],
        by_spec: &[String],
        odd_files: &[String],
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
        others.push("--".into());
        others.push(".".into());
        for path in by_spec.iter().chain(odd_files) {
            others.push(format!(":(exclude,literal,top){path}"));
        }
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
        let left = self.listing_in(&others, unexplained, true)?;
        for raw in nul_entries(&left) {
            let bare = shown(raw.strip_suffix(b"/").unwrap_or(raw));
            // A test stands for a cause no listing names.
            #[cfg(test)]
            if TEST_UNNAMED.with(|unnamed| unnamed.borrow().as_deref() == Some(bare.as_str())) {
                continue;
            }
            if under_unopenable(&bare) || nested.contains(&bare) || odd_files.contains(&bare) {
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
            *unexplained = self.complains_beyond(checked, unopenable, odd_files)?;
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
    #[cfg(test)]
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
        odd_files: &[String],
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
        let files = checked
            .left_out
            .iter()
            .filter(|left| {
                left.why != LeftOutWhy::Complained && !folders.contains(&left.path.as_str())
            })
            .map(|left| left.path.as_str())
            .chain(odd_files.iter().map(String::as_str));
        for path in files {
            specs.extend_from_slice(format!(":(exclude,literal,top){path}").as_bytes());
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
                // Not expressible as an ignore line: an excluding pathspec.
                None => {
                    specs.extend_from_slice(format!(":(exclude,literal,top){folder}").as_bytes());
                    specs.push(0);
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
