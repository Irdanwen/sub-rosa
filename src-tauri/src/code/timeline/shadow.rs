//! The shadow git store behind the timeline (ADR-0124).
//!
//! One git directory per working folder, under the app's data folder, never
//! in the folder itself. Git is run with `GIT_DIR` on that directory and
//! `GIT_WORK_TREE` on the folder, so `add -A` then `write-tree` turns the
//! folder's current state into one tree object, without a commit and without
//! touching the person's repository:
//!
//! - when the folder is in a repository, the store borrows its objects
//!   through `objects/info/alternates` (read only), and the first index is a
//!   copy of the repository's, so a snapshot rehashes only what changed;
//! - what the repository ignores stays out (its ignore files, its
//!   `info/exclude`, and the parent rules, listed once at open), and so do
//!   untracked files over [`MAX_UNTRACKED_BYTES`];
//! - git runs without the person's global or system configuration: no hook,
//!   no clean filter (an LFS upload), no fsmonitor daemon of theirs runs;
//! - `index.version 4` and the untracked cache keep a snapshot of a large
//!   folder cheap; `gc --prune=7.days` and a size ceiling keep the store
//!   bounded.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::Duration;

use sha2::Digest as _;

use crate::domain::types::AppError;

/// An untracked file larger than this is left out of every step: a model
/// download or a build artifact is not something to keep a copy of.
pub const MAX_UNTRACKED_BYTES: u64 = 10 * 1024 * 1024;
/// A store larger than this drops the steps of its oldest runs.
pub const MAX_STORE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// How often the store is packed and its unreferenced objects pruned.
const GC_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// What a store without a repository leaves out: what tools rebuild.
const REBUILT_DIRS: &[&str] = &[
    "node_modules",
    "target",
    "dist",
    "build",
    ".next",
    ".venv",
    "venv",
    "__pycache__",
    ".gradle",
    "Pods",
];
/// Where every ref the timeline pins lives.
pub const REF_ROOT: &str = "refs/subrosa/";

/// One store's operations run one at a time, across every handle on it in
/// this process (git's own `index.lock` covers another process).
static LOCKS: LazyLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn lock_for(path: &Path) -> Arc<Mutex<()>> {
    let mut locks = LOCKS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    locks
        .entry(path.to_path_buf())
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

pub(super) fn failed(error: impl std::fmt::Display) -> AppError {
    AppError::new("code_timeline_failed", error.to_string())
}

pub fn sha_hex(bytes: &[u8]) -> String {
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A path as the timeline names it: relative to the folder, `/`-separated,
/// plain names only, never inside `.git`.
pub fn relative_name(path: &Path) -> Option<String> {
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(name) => {
                let name = name.to_str()?;
                if name == ".git" {
                    return None;
                }
                parts.push(name.to_string());
            }
            _ => return None,
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// How a path differs between two trees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
}

/// One entry of a tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeEntry {
    pub mode: String,
    pub sha: String,
}

/// What a restore did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Restored {
    pub written: Vec<String>,
    pub removed: Vec<String>,
    /// Paths a restore refused (a link leading out, a folder in the way).
    pub refused: Vec<String>,
}

/// The shadow store of one working folder.
#[derive(Clone, Debug)]
pub struct Store {
    dir: PathBuf,
    git_dir: PathBuf,
    folder: PathBuf,
    /// The person's repository, when the folder is in one.
    repo: Option<Repo>,
    lock: Arc<Mutex<()>>,
}

#[derive(Clone, Debug)]
struct Repo {
    toplevel: PathBuf,
    git_dir: PathBuf,
    common_dir: PathBuf,
}

/// Git with nothing of the person's configuration and nothing interactive.
fn git_command() -> Command {
    let mut command = Command::new("git");
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_COMMON_DIR",
        "GIT_NAMESPACE",
        "GIT_CEILING_DIRECTORIES",
        "GIT_CONFIG",
        "GIT_CONFIG_PARAMETERS",
        "GIT_CONFIG_COUNT",
    ] {
        command.env_remove(name);
    }
    command
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", null_device())
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("LC_ALL", "C")
        .stdin(Stdio::null());
    crate::win_console::hide_console(&mut command);
    command
}

fn null_device() -> &'static str {
    if cfg!(windows) {
        "NUL"
    } else {
        "/dev/null"
    }
}

fn run(command: &mut Command) -> Result<Output, AppError> {
    command.output().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            AppError::new(
                "code_timeline_git_missing",
                "The step timeline needs git, and git was not found on this computer.",
            )
        } else {
            failed(error)
        }
    })
}

fn stdout_of(output: Output) -> Result<Vec<u8>, AppError> {
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(failed(String::from_utf8_lossy(&output.stderr).trim()))
    }
}

/// The person's repository around `folder`, read with their own git
/// (read-only, `GIT_OPTIONAL_LOCKS=0`).
fn find_repo(folder: &Path) -> Option<Repo> {
    let output = run(git_command().arg("-C").arg(folder).args([
        "rev-parse",
        "--path-format=absolute",
        "--show-toplevel",
        "--git-dir",
        "--git-common-dir",
    ]))
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let mut lines = text.lines().map(PathBuf::from);
    let toplevel = std::fs::canonicalize(lines.next()?).ok()?;
    let git_dir = lines.next()?;
    let common_dir = lines.next()?;
    common_dir.join("objects").is_dir().then_some(Repo {
        toplevel,
        git_dir,
        common_dir,
    })
}

/// A path written as a gitignore pattern that matches it and nothing else.
fn exclude_pattern(name: &str, directory: bool) -> String {
    let count = name.chars().count();
    let mut out = String::from("/");
    for (index, ch) in name.chars().enumerate() {
        if matches!(ch, '*' | '?' | '[' | ']' | '\\' | '!' | '#')
            || (ch == ' ' && index + 1 == count)
        {
            out.push('\\');
        }
        out.push(ch);
    }
    if directory && !out.ends_with('/') {
        out.push('/');
    }
    out
}

fn split_nul(bytes: &[u8]) -> impl Iterator<Item = &str> {
    bytes
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .filter_map(|part| std::str::from_utf8(part).ok())
}

impl Store {
    /// Opens (creating it the first time) the store of `folder` under
    /// `root`. `folder` must already be validated and canonical.
    pub fn open(root: &Path, folder: &Path) -> Result<Self, AppError> {
        let id = sha_hex(folder.to_string_lossy().as_bytes());
        let dir = root.join(&id[..32]);
        let git_dir = dir.join("git");
        let store = Self {
            lock: lock_for(&git_dir),
            dir,
            git_dir,
            folder: folder.to_path_buf(),
            repo: find_repo(folder),
        };
        {
            let _guard = store.guard();
            store.prepare()?;
        }
        Ok(store)
    }

    fn guard(&self) -> MutexGuard<'_, ()> {
        self.lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Whether the folder is in a git repository (the review says so).
    pub fn in_repository(&self) -> bool {
        self.repo.is_some()
    }

    fn index_path(&self) -> PathBuf {
        self.dir.join("index")
    }

    fn shadow(&self) -> Command {
        let mut command = git_command();
        command
            .env("GIT_DIR", &self.git_dir)
            .env("GIT_WORK_TREE", &self.folder)
            .env("GIT_INDEX_FILE", self.index_path())
            .env("GIT_LITERAL_PATHSPECS", "1")
            .current_dir(&self.folder);
        command
    }

    /// Runs shadow git, retrying while another process holds the index.
    fn git(&self, args: &[&str]) -> Result<Vec<u8>, AppError> {
        self.git_with(args, |_| {})
    }

    fn git_with(
        &self,
        args: &[&str],
        configure: impl Fn(&mut Command),
    ) -> Result<Vec<u8>, AppError> {
        for _ in 0..60 {
            let mut command = self.shadow();
            command.args(args);
            configure(&mut command);
            let output = run(&mut command)?;
            if !output.status.success()
                && String::from_utf8_lossy(&output.stderr).contains("index.lock")
            {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
            return stdout_of(output);
        }
        Err(AppError::new(
            "code_timeline_busy",
            "Another process kept the step timeline busy. Try again in a moment.",
        ))
    }

    /// Creates the git directory on first use, then rewrites what can drift:
    /// the alternates, the configuration and the exclusions.
    fn prepare(&self) -> Result<(), AppError> {
        std::fs::create_dir_all(&self.dir).map_err(failed)?;
        if !self.git_dir.join("HEAD").exists() {
            let output = run(git_command()
                .args(["init", "-q", "--bare"])
                .arg(&self.git_dir))?;
            stdout_of(output)?;
        }
        std::fs::write(
            self.dir.join("folder"),
            self.folder.to_string_lossy().as_bytes(),
        )
        .map_err(failed)?;
        let config = [
            ("core.bare", "false"),
            ("core.autocrlf", "false"),
            ("core.safecrlf", "false"),
            ("core.fsmonitor", "false"),
            ("core.untrackedCache", "true"),
            ("core.quotepath", "false"),
            ("core.symlinks", "true"),
            ("core.precomposeunicode", "true"),
            ("core.logAllRefUpdates", "false"),
            ("index.version", "4"),
            ("gc.auto", "0"),
        ];
        for (key, value) in config {
            let output = run(git_command()
                .env("GIT_DIR", &self.git_dir)
                .args(["config", key, value]))?;
            stdout_of(output)?;
        }
        let info = self.git_dir.join("objects").join("info");
        std::fs::create_dir_all(&info).map_err(failed)?;
        let alternates = info.join("alternates");
        match &self.repo {
            Some(repo) => std::fs::write(
                &alternates,
                format!("{}\n", repo.common_dir.join("objects").display()),
            )
            .map_err(failed)?,
            None => {
                let _ = std::fs::remove_file(&alternates);
            }
        }
        self.write_excludes()?;
        if !self.index_path().exists() {
            self.seed_index();
        }
        Ok(())
    }

    /// `info/exclude`: the repository's ignore rules as they apply in the
    /// folder (or the rebuilt folders, without a repository), and the large
    /// untracked files found so far.
    fn write_excludes(&self) -> Result<(), AppError> {
        let mut text = String::from("# Written by Sub Rosa for the step timeline.\n");
        match &self.repo {
            Some(repo) => {
                if let Ok(own) = std::fs::read_to_string(repo.git_dir.join("info").join("exclude"))
                {
                    text.push_str(&own);
                    text.push('\n');
                }
                // What the repository ignores here, whatever rule says so
                // (a parent folder's .gitignore included), listed once.
                if let Ok(output) = run(git_command().arg("-C").arg(&self.folder).args([
                    "ls-files",
                    "-z",
                    "--others",
                    "--ignored",
                    "--exclude-standard",
                    "--directory",
                    "--no-empty-directory",
                ])) {
                    if output.status.success() {
                        for name in split_nul(&output.stdout) {
                            let directory = name.ends_with('/');
                            let name = name.trim_end_matches('/');
                            if relative_name(Path::new(name)).is_some() {
                                text.push_str(&exclude_pattern(name, directory));
                                text.push('\n');
                            }
                        }
                    }
                }
            }
            None => {
                for dir in REBUILT_DIRS {
                    text.push_str(dir);
                    text.push_str("/\n");
                }
                text.push_str(".DS_Store\n");
            }
        }
        for name in self.large_files() {
            text.push_str(&exclude_pattern(&name, false));
            text.push('\n');
        }
        let info = self.git_dir.join("info");
        std::fs::create_dir_all(&info).map_err(failed)?;
        std::fs::write(info.join("exclude"), text).map_err(failed)
    }

    fn large_files(&self) -> BTreeSet<String> {
        std::fs::read_to_string(self.dir.join("large.txt"))
            .map(|text| text.lines().map(str::to_string).collect())
            .unwrap_or_default()
    }

    /// The first index is the repository's own when the folder is its root:
    /// the stat data in it spares rehashing every tracked file. A copy git
    /// cannot read (a split or sparse index) is dropped, and the first
    /// snapshot hashes everything instead.
    fn seed_index(&self) {
        let Some(repo) = &self.repo else { return };
        if repo.toplevel != self.folder {
            return;
        }
        let source = repo.git_dir.join("index");
        if std::fs::copy(&source, self.index_path()).is_err() {
            return;
        }
        if self.git(&["update-index", "--index-version", "4"]).is_err() {
            let _ = std::fs::remove_file(self.index_path());
        }
    }

    /// Untracked files over the threshold, found since the last snapshot,
    /// join the exclusions before `add` could hash them.
    fn exclude_new_large(&self) -> Result<(), AppError> {
        let others = self.git(&["ls-files", "-z", "--others", "--exclude-standard"])?;
        let mut large = self.large_files();
        let mut found = false;
        for name in split_nul(&others) {
            let Ok(metadata) = std::fs::symlink_metadata(self.folder.join(name)) else {
                continue;
            };
            if metadata.is_file()
                && metadata.len() > MAX_UNTRACKED_BYTES
                && large.insert(name.to_string())
            {
                found = true;
            }
        }
        if found {
            let mut file = std::fs::File::create(self.dir.join("large.txt")).map_err(failed)?;
            for name in &large {
                writeln!(file, "{name}").map_err(failed)?;
            }
            self.write_excludes()?;
        }
        Ok(())
    }

    /// The folder's current state, as a tree.
    pub fn snapshot(&self) -> Result<String, AppError> {
        let _guard = self.guard();
        self.exclude_new_large()?;
        // A file that cannot be read is skipped (`--ignore-errors` still
        // exits non-zero for it): the tree holds everything else.
        if let Err(error) = self.git(&["add", "-A", "--ignore-errors", "--", "."]) {
            if error.code != "code_timeline_failed" {
                return Err(error);
            }
            tracing::debug!(message = %error.message, "timeline: some files were not added");
        }
        let tree = self.git(&["write-tree"])?;
        let tree = String::from_utf8_lossy(&tree).trim().to_string();
        if tree.len() < 40 || !tree.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(failed("git wrote no tree"));
        }
        Ok(tree)
    }

    /// What differs between two trees, path by path (no rename detection: a
    /// rename is a deletion and an addition, each reversible).
    pub fn diff(&self, from: &str, to: &str) -> Result<BTreeMap<String, ChangeKind>, AppError> {
        if from == to {
            return Ok(BTreeMap::new());
        }
        let out = self.git(&[
            "diff-tree",
            "-r",
            "-z",
            "--no-renames",
            "--name-status",
            from,
            to,
        ])?;
        let mut changes = BTreeMap::new();
        let mut parts = split_nul(&out);
        while let (Some(status), Some(name)) = (parts.next(), parts.next()) {
            let kind = match status.chars().next() {
                Some('A') => ChangeKind::Added,
                Some('D') => ChangeKind::Deleted,
                _ => ChangeKind::Modified,
            };
            if relative_name(Path::new(name)).is_some() {
                changes.insert(name.to_string(), kind);
            }
        }
        Ok(changes)
    }

    /// The entries `tree` has at `names` (absent ones are left out).
    pub fn entries(
        &self,
        tree: &str,
        names: &[String],
    ) -> Result<BTreeMap<String, TreeEntry>, AppError> {
        let mut found = BTreeMap::new();
        for chunk in names.chunks(200) {
            let mut args = vec!["ls-tree", "-z", tree, "--"];
            args.extend(chunk.iter().map(String::as_str));
            let out = self.git(&args)?;
            for line in split_nul(&out) {
                let Some((meta, name)) = line.split_once('\t') else {
                    continue;
                };
                let mut meta = meta.split(' ');
                let (Some(mode), Some(_kind), Some(sha)) = (meta.next(), meta.next(), meta.next())
                else {
                    continue;
                };
                found.insert(
                    name.to_string(),
                    TreeEntry {
                        mode: mode.to_string(),
                        sha: sha.to_string(),
                    },
                );
            }
        }
        Ok(found)
    }

    pub fn blob(&self, sha: &str) -> Result<Vec<u8>, AppError> {
        self.git(&["cat-file", "blob", sha])
    }

    /// The content `tree` has at `name`, when it is a file.
    pub fn file_at(&self, tree: &str, name: &str) -> Result<Option<Vec<u8>>, AppError> {
        let entries = self.entries(tree, &[name.to_string()])?;
        match entries.get(name) {
            Some(entry) if entry.mode.starts_with("100") || entry.mode == "120000" => {
                self.blob(&entry.sha).map(Some)
            }
            _ => Ok(None),
        }
    }

    /// `tree` with `name` set to `entry`, or removed.
    pub fn tree_with(
        &self,
        tree: &str,
        name: &str,
        entry: Option<&TreeEntry>,
    ) -> Result<String, AppError> {
        let _guard = self.guard();
        let index = self
            .dir
            .join(format!("index.edit-{}", uuid::Uuid::new_v4().simple()));
        let with_index = |command: &mut Command| {
            command.env("GIT_INDEX_FILE", &index);
        };
        let result = (|| {
            self.git_with(&["read-tree", tree], with_index)?;
            match entry {
                Some(entry) => {
                    let info = format!("{},{},{}", entry.mode, entry.sha, name);
                    self.git_with(&["update-index", "--add", "--cacheinfo", &info], with_index)?;
                }
                None => {
                    self.git_with(&["update-index", "--force-remove", "--", name], with_index)?;
                }
            }
            let out = self.git_with(&["write-tree"], with_index)?;
            Ok(String::from_utf8_lossy(&out).trim().to_string())
        })();
        let _ = std::fs::remove_file(&index);
        result
    }

    /// Puts `names` back as `tree` has them: written when the tree has them,
    /// removed when it does not. Never writes through a link, never outside
    /// the folder, never inside `.git`.
    pub fn restore(&self, tree: &str, names: &[String]) -> Result<Restored, AppError> {
        let entries = self.entries(tree, names)?;
        let mut done = Restored::default();
        for name in names {
            let Some(relative) = relative_name(Path::new(name)) else {
                done.refused.push(name.clone());
                continue;
            };
            let Ok(path) = crate::path_confinement::confine_new(
                std::slice::from_ref(&self.folder),
                &self.folder.join(&relative),
                "code_timeline_path_refused",
                "This file is outside the working folder.",
            ) else {
                done.refused.push(name.clone());
                continue;
            };
            let outcome = match entries.get(name) {
                Some(entry) => self.write_entry(&path, entry).map(|wrote| {
                    if wrote {
                        done.written.push(name.clone());
                    }
                }),
                None => remove_file(&self.folder, &path).map(|removed| {
                    if removed {
                        done.removed.push(name.clone());
                    }
                }),
            };
            if outcome.is_err() {
                done.refused.push(name.clone());
            }
        }
        Ok(done)
    }

    fn write_entry(&self, path: &Path, entry: &TreeEntry) -> Result<bool, AppError> {
        if entry.mode == "160000" {
            // A submodule's commit: nothing to write in this folder.
            return Ok(false);
        }
        let bytes = self.blob(&entry.sha)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(failed)?;
        }
        if let Ok(metadata) = std::fs::symlink_metadata(path) {
            if metadata.is_dir() {
                return Err(failed("a folder is in the way"));
            }
        }
        let temporary = path.with_file_name(format!(
            ".{}.subrosa-step",
            path.file_name().and_then(|n| n.to_str()).unwrap_or("file")
        ));
        let _ = std::fs::remove_file(&temporary);
        if entry.mode == "120000" {
            #[cfg(unix)]
            {
                let target = String::from_utf8_lossy(&bytes).into_owned();
                std::os::unix::fs::symlink(target, &temporary).map_err(failed)?;
            }
            #[cfg(not(unix))]
            {
                std::fs::write(&temporary, &bytes).map_err(failed)?;
            }
        } else {
            std::fs::write(&temporary, &bytes).map_err(failed)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                let mode = if entry.mode == "100755" { 0o755 } else { 0o644 };
                std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(mode))
                    .map_err(failed)?;
            }
        }
        // Replace rather than write through: a link put there since would
        // otherwise carry the write somewhere else.
        std::fs::rename(&temporary, path).map_err(failed)?;
        Ok(true)
    }

    /// Pins `tree` under `refs/subrosa/<name>` so it outlives a prune.
    pub fn pin(&self, name: &str, tree: &str) -> Result<(), AppError> {
        let _guard = self.guard();
        self.git(&["update-ref", &format!("{REF_ROOT}{name}"), tree])
            .map(|_| ())
    }

    pub fn unpin_prefix(&self, prefix: &str) -> Result<(), AppError> {
        let _guard = self.guard();
        let refs = self.git(&[
            "for-each-ref",
            "--format=%(refname)",
            &format!("{REF_ROOT}{prefix}"),
        ])?;
        let mut input = String::new();
        for name in String::from_utf8_lossy(&refs).lines() {
            input.push_str(&format!("delete {name}\n"));
        }
        if input.is_empty() {
            return Ok(());
        }
        let mut command = self.shadow();
        command
            .args(["update-ref", "--stdin"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(failed)?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(input.as_bytes()).map_err(failed)?;
        }
        let output = child.wait_with_output().map_err(failed)?;
        stdout_of(output).map(|_| ())
    }

    /// The store's size on disk.
    pub fn size(&self) -> u64 {
        fn walk(path: &Path) -> u64 {
            let Ok(entries) = std::fs::read_dir(path) else {
                return 0;
            };
            entries
                .flatten()
                .map(|entry| match entry.file_type() {
                    Ok(kind) if kind.is_dir() => walk(&entry.path()),
                    Ok(_) => entry.metadata().map(|m| m.len()).unwrap_or(0),
                    Err(_) => 0,
                })
                .sum()
        }
        walk(&self.dir)
    }

    /// Packs the store once a day, prunes what no step pins any more after
    /// seven days, and, over [`MAX_STORE_BYTES`], drops the steps of the
    /// oldest runs (never `keep_run`'s) until it fits.
    pub fn maintain(&self, keep_run: Option<&str>) -> Result<(), AppError> {
        self.maintain_with(keep_run, MAX_STORE_BYTES, GC_EVERY)
    }

    pub(super) fn maintain_with(
        &self,
        keep_run: Option<&str>,
        ceiling: u64,
        every: Duration,
    ) -> Result<(), AppError> {
        let stamp = self.dir.join("gc-at");
        let due = std::fs::metadata(&stamp)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|at| at.elapsed().ok())
            .map_or(true, |age| age >= every);
        if due {
            let _guard = self.guard();
            self.git(&["gc", "--quiet", "--prune=7.days"])?;
            std::fs::write(&stamp, b"").map_err(failed)?;
        }
        while self.size() > ceiling {
            let runs = self.pinned_runs()?;
            let Some(oldest) = runs.into_iter().find(|run| Some(run.as_str()) != keep_run) else {
                break;
            };
            tracing::info!(run = %oldest, "timeline: store over its ceiling, the oldest run's steps go");
            self.unpin_prefix(&format!("runs/{oldest}/"))?;
            let _guard = self.guard();
            self.git(&["gc", "--quiet", "--prune=now"])?;
        }
        Ok(())
    }

    /// The runs with pinned steps, oldest first (run ids are UUIDv7).
    fn pinned_runs(&self) -> Result<Vec<String>, AppError> {
        let refs = self.git(&[
            "for-each-ref",
            "--format=%(refname)",
            &format!("{REF_ROOT}runs/"),
        ])?;
        let runs: BTreeSet<String> = String::from_utf8_lossy(&refs)
            .lines()
            .filter_map(|name| name.strip_prefix(&format!("{REF_ROOT}runs/")))
            .filter_map(|rest| rest.split('/').next())
            .map(str::to_string)
            .collect();
        Ok(runs.into_iter().collect())
    }

    /// Whether `tree` is still in the store (a pruned step is not).
    pub fn has_tree(&self, tree: &str) -> bool {
        self.git(&["cat-file", "-e", &format!("{tree}^{{tree}}")])
            .is_ok()
    }
}

/// Removes a file (or a link) the target state does not have, then the
/// folders that removal left empty, up to the working folder.
fn remove_file(folder: &Path, path: &Path) -> Result<bool, AppError> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => return Err(failed("a folder is in the way")),
        Ok(_) => std::fs::remove_file(path).map_err(failed)?,
        Err(_) => return Ok(false),
    }
    let mut parent = path.parent();
    while let Some(dir) = parent {
        if dir == folder || !dir.starts_with(folder) {
            break;
        }
        if std::fs::remove_dir(dir).is_err() {
            break;
        }
        parent = dir.parent();
    }
    Ok(true)
}
