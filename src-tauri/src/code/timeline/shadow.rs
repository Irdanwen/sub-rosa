//! The shadow git store behind the timeline (ADR-0124).
//!
//! One git directory per working folder, under the app's data folder, never
//! in the folder itself. Git is run with `GIT_DIR` on that directory and
//! `GIT_WORK_TREE` on the folder, so `add -A` then `write-tree` turns the
//! folder's current state into one tree object, without a commit and without
//! touching the person's repository:
//!
//! - when the folder is in a repository, the store borrows its objects
//!   (read only, through `GIT_ALTERNATE_OBJECT_DIRECTORIES` on each command,
//!   so a command can also look at the store's own objects alone), and the
//!   first index is a copy of the repository's, so a snapshot rehashes only
//!   what changed; the blobs of what a step changed are copied in when they
//!   exist only in the repository ([`Store::secure`]), so a `gc` of the
//!   person's never takes a step's content away;
//! - what the repository ignores stays out (its ignore files, its
//!   `info/exclude`, the parent rules, listed once at open, and the person's
//!   global ignore file), and so do untracked files over
//!   [`MAX_UNTRACKED_BYTES`];
//! - git runs without the person's global or system configuration: no hook,
//!   no clean filter (an LFS upload), no fsmonitor daemon of theirs runs; the
//!   few commands aimed at the person's repository go through
//!   [`crate::code::repo_git`], which runs none of what it configures;
//! - `index.version 4` and the untracked cache keep a snapshot of a large
//!   folder cheap; `gc --prune=7.days` and a size ceiling keep the store
//!   bounded.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::Duration;

use sha2::Digest as _;

use crate::domain::types::AppError;

/// An untracked file larger than this is left out of every step: a model
/// download or a build artifact is not something to keep a copy of.
pub const MAX_UNTRACKED_BYTES: u64 = 10 * 1024 * 1024;
/// Every store together larger than this drops the steps of the oldest
/// runs (`timeline::maintain`).
pub const MAX_STORE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// The `.keep` message of the packs that hold blobs copied in from the
/// person's repository.
const RESCUE_KEEP: &str = "subrosa: blobs copied from the repository";
/// Past this many copied-in packs, maintenance merges them into one.
const MAX_RESCUE_PACKS: usize = 16;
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
/// Whether a folder name is one of the rebuilt folders the stores leave
/// out (`node_modules`, `target`, ...).
#[must_use]
pub fn is_rebuilt(name: &str) -> bool {
    REBUILT_DIRS.contains(&name)
}

/// How long a first snapshot (no index yet: every file hashed and written)
/// may take. Measured on 40,000 and 100,000 files (ADR-0124 addendum of
/// 2026-10-31).
pub const FIRST_SNAPSHOT_LIMIT: Duration = Duration::from_secs(600);
/// The largest total size of the commit's blobs (under the granted folder)
/// a first snapshot copies into the store: past it, the seed would weigh on
/// the stores' 2 GiB ceiling for little, so the first `add` writes the
/// files instead.
pub const SEED_CEILING: u64 = 512 * 1024 * 1024;
/// What one git command of the store may write before it is killed: a
/// blob read for a rewind is at most a file of the folder.
const STORE_OUTPUT_BYTES: u64 = 1024 * 1024 * 1024;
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
    /// Paths a restore refused (a link on the way, a folder in the way).
    pub refused: Vec<String>,
    /// Paths whose content the store no longer has (a repository that
    /// lent it dropped it before it was copied in).
    pub gone: Vec<String>,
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
    /// How long one git command may take (a FIFO where git reads would hold
    /// it for ever).
    limit: Duration,
    /// How long the first snapshot's `add` may take ([`FIRST_SNAPSHOT_LIMIT`]).
    first_limit: Duration,
    /// The largest total of the commit's blobs a first snapshot seeds the
    /// store with ([`SEED_CEILING`]).
    seed_ceiling: u64,
    /// The repositories nested in the folder, seen at the last snapshot:
    /// never descended into, never in a tree, never restored into.
    nested: Arc<Mutex<BTreeSet<String>>>,
    /// An index of its own instead of the store's (a council's capture,
    /// `Store::with_index`).
    index: Option<PathBuf>,
    /// The folder's git folders by device and inode, as the store keeps
    /// them by folder (`git::GitKnown`): shared by the store's clones, so a
    /// confirmation reaches a run followed live.
    git: Arc<Mutex<git::GitKnown>>,
    /// The `.git` entries of the nested repositories the run this store is
    /// opened for froze when it opened (`Store::for_run`): with the
    /// confirmed ones, the only ones opaque and fenced. `None`: every one.
    prior: Option<BTreeSet<(u64, u64)>>,
}

/// What one snapshot gives every git it runs, on the thread that takes it
/// (never shared with another clone of the store, nor another snapshot):
/// one deadline for the whole snapshot.
struct SnapshotScope {
    deadline: std::time::Instant,
    /// The store's first snapshot (its own, longer limit, said so).
    first: bool,
}

thread_local! {
    static SNAPSHOT_SCOPE: std::cell::RefCell<Option<SnapshotScope>> =
        const { std::cell::RefCell::new(None) };
}

/// Ends the snapshot's scope when it goes.
pub(super) struct ScopeGuard;

impl Drop for ScopeGuard {
    fn drop(&mut self) {
        SNAPSHOT_SCOPE.with(|scope| scope.borrow_mut().take());
    }
}

/// Opens the scope of a snapshot, to end by `deadline`.
pub(super) fn begin_scope(deadline: std::time::Instant, first: bool) -> ScopeGuard {
    SNAPSHOT_SCOPE.with(|scope| {
        *scope.borrow_mut() = Some(SnapshotScope { deadline, first });
    });
    ScopeGuard
}

/// What a snapshot past its deadline says (a first one, that it is one).
fn past_deadline(first: bool) -> AppError {
    if first {
        AppError::new(
            "code_timeline_timeout",
            "Taking a first snapshot of this large folder took too long. The step was not recorded.",
        )
    } else {
        AppError::new(
            "code_timeline_timeout",
            "The snapshot took longer than it may. The step was not recorded.",
        )
    }
}

/// The time a git may take now: `limit`, or less, what is left of the
/// snapshot's deadline on this thread (then also whether the snapshot is
/// the store's first, for what its end says); an error once it has passed.
fn time_left(limit: Duration) -> Result<(Duration, Option<bool>), AppError> {
    SNAPSHOT_SCOPE.with(|scope| match scope.borrow().as_ref() {
        Some(scope) => {
            let left = scope
                .deadline
                .saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                Err(past_deadline(scope.first))
            } else if left < limit {
                Ok((left, Some(scope.first)))
            } else {
                Ok((limit, None))
            }
        }
        None => Ok((limit, None)),
    })
}

type Repo = crate::code::repo_git::Location;

#[path = "shadow_frozen.rs"]
pub(crate) mod frozen;

#[path = "shadow_checked.rs"]
pub(crate) mod checked;

#[path = "shadow_walked.rs"]
mod walked;

#[path = "shadow_git.rs"]
pub(crate) mod git;

#[path = "shadow_print.rs"]
pub(crate) mod print;

#[path = "shadow_nested.rs"]
pub(crate) mod nested;
pub use frozen::{Frozen, LeftOut, LeftOutWhy, Taken};
pub use walked::Kept;
#[cfg(test)]
pub(crate) use walked::TEST_NO_POSTCONDITION;

/// Git on the store's git folder with nothing of the person's
/// configuration and nothing interactive: the one hardened factory
/// (`code::repo_git::bare_in`, every filter driver the store's
/// configuration could define switched off), with the untracked cache this
/// store relies on.
/// Under its Seatbelt profile (`repo_git_jail`), it reads the folder and
/// the store and writes the store only: a link the agent swaps in while
/// `add` hashes a file can point nowhere git may open.
fn git_command_in(git_dir: &Path, folder: &Path) -> Command {
    let store = git_dir.parent().unwrap_or(git_dir);
    crate::code::repo_git::bare_in(
        git_dir,
        &[("core.untrackedCache", "true")],
        crate::code::repo_git::Jail::none()
            .reading(folder)
            .writing(store),
    )
}

fn run(command: &mut Command) -> Result<Output, AppError> {
    run_within(command, None, crate::code::repo_git::GIT_LIMIT)
}

#[cfg(test)]
thread_local! {
    /// How many gits of a store this thread ran (tests only).
    pub(crate) static TEST_GIT_RUNS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Runs git with `input` on its stdin, killed past `limit` (its whole
/// process group): a snapshot held by a FIFO fails instead of waiting for
/// ever with the store's lock held.
fn run_within(
    command: &mut Command,
    input: Option<&[u8]>,
    limit: Duration,
) -> Result<Output, AppError> {
    #[cfg(test)]
    TEST_GIT_RUNS.with(|runs| runs.set(runs.get() + 1));
    let (limit, bound) = time_left(limit)?;
    crate::code::repo_git::output_within(command, input, limit, STORE_OUTPUT_BYTES).map_err(|error| {
        if error.kind() == std::io::ErrorKind::FileTooLarge {
            AppError::new(
                "code_timeline_output_too_large",
                "Git's answer in this folder was too large to read. The step was not recorded.",
            )
        } else if let (std::io::ErrorKind::TimedOut, Some(first)) = (error.kind(), bound) {
            // The snapshot's deadline, not this git's own limit, ran out.
            past_deadline(first)
        } else if error.kind() == std::io::ErrorKind::TimedOut {
            AppError::new(
                "code_timeline_timeout",
                "Git did not answer in time in this folder (a special file, a FIFO for one, may be in the way). The step was not recorded.",
            )
        } else if error.kind() == std::io::ErrorKind::NotFound {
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

/// The person's repository around `folder`, read without running anything
/// it configures (`repo_git`).
fn find_repo(folder: &Path) -> Option<Repo> {
    // Found by the app (`repo_git::locate`, which refuses a layout pointing
    // outside the repository), never from its `core.worktree`.
    crate::code::repo_git::locate(folder)
}

/// The file listing the repositories nested in the folder.
/// The nested repositories, NUL-separated (a name may hold a newline).
const NESTED_FILE: &str = "nested.lst";
/// The large untracked files, NUL-separated.
const LARGE_FILE: &str = "large.lst";

/// A list kept in the store, NUL-separated; a name with a control
/// character is never kept there (no ignore line could hold it).
fn read_list(path: &Path) -> BTreeSet<String> {
    std::fs::read(path)
        .map(|bytes| {
            split_nul(&bytes)
                .filter(|name| !name.chars().any(char::is_control))
                .filter(|name| relative_name(Path::new(name)).is_some())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn write_list(path: &Path, names: &BTreeSet<String>) -> Result<(), AppError> {
    let mut bytes = Vec::new();
    for name in names {
        if name.chars().any(char::is_control) {
            continue;
        }
        bytes.extend_from_slice(name.as_bytes());
        bytes.push(0);
    }
    std::fs::write(path, bytes).map_err(failed)
}

/// A path written as a gitignore pattern that matches it and nothing else,
/// or `None` when it cannot be: a gitignore file is read line by line, with
/// no way to write a control character (a name `x` newline `*` would add a
/// pattern `*` that hides everything).
pub(super) fn exclude_pattern(name: &str, directory: bool) -> Option<String> {
    if name.chars().any(char::is_control) {
        return None;
    }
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
    Some(out)
}

/// [`split_nul`], refusing a name that is not UTF-8 rather than dropping
/// it.
fn split_nul_strict(bytes: &[u8]) -> Result<Vec<&str>, AppError> {
    bytes
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .map(|part| {
            std::str::from_utf8(part).map_err(|_| failed("git named a path that is not UTF-8"))
        })
        .collect()
}

fn split_nul(bytes: &[u8]) -> impl Iterator<Item = &str> {
    bytes
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .filter_map(|part| std::str::from_utf8(part).ok())
}

/// The folders the walk read in full that hold nothing at all: no file, no
/// link, no folder, nothing it skipped, set aside or named.
fn empty_folders(survey: &crate::code::confined::Survey) -> Vec<String> {
    let nfc = crate::code::confined::nfc;
    let mut holding: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for path in survey
        .files
        .iter()
        .chain(&survey.listed)
        .chain(&survey.git_entries)
        .chain(&survey.skipped)
        .chain(&survey.unopenable)
        .chain(&survey.too_long)
        .chain(&survey.aside)
        .chain(survey.own_git.iter().map(|(path, _)| path))
    {
        let mut at = path.len();
        while let Some(slash) = path[..at].rfind('/') {
            if !holding.insert(&path[..slash]) {
                break;
            }
            at = slash;
        }
    }
    // A folder whose only entry is a name that is not UTF-8 reads as empty
    // here: kept as one, the side that never takes it away.
    survey
        .listed
        .iter()
        .filter(|folder| !folder.is_empty() && !holding.contains(folder.as_str()))
        .map(|folder| nfc(folder))
        .collect()
}

impl Store {
    /// Opens (creating it the first time) the store of `folder` under
    /// `root`. `folder` must already be validated and canonical.
    pub fn open(root: &Path, folder: &Path) -> Result<Self, AppError> {
        let id = sha_hex(folder.to_string_lossy().as_bytes());
        let dir = root.join(&id[..32]);
        let git_dir = dir.join("git");
        let repo = find_repo(folder);
        // The folder's git folders, as the store keeps them; read through
        // `.git` only the first time the app sees the folder.
        let existed = git_dir.join("HEAD").exists();
        let known = git::known_at_open(&dir, existed, folder, repo.as_ref());
        let store = Self {
            lock: lock_for(&git_dir),
            dir,
            git_dir,
            folder: folder.to_path_buf(),
            git: Arc::new(Mutex::new(known)),
            repo,
            limit: crate::code::repo_git::GIT_LIMIT,
            first_limit: FIRST_SNAPSHOT_LIMIT,
            seed_ceiling: SEED_CEILING,
            nested: Arc::default(),
            index: None,
            prior: None,
        };
        // The nested repositories recorded before (another process, an
        // earlier launch): known before the first snapshot here.
        *store
            .nested
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = store.nested_on_file();
        {
            let _guard = store.guard();
            store.prepare()?;
        }
        Ok(store)
    }

    /// A store already on disk at `dir`, for maintenance: nothing is
    /// rewritten, and a folder that is gone (or no longer a repository)
    /// lends nothing.
    pub(super) fn open_existing(dir: &Path, folder: &Path) -> Result<Self, AppError> {
        let git_dir = dir.join("git");
        if !git_dir.join("HEAD").exists() {
            return Err(failed("no store there"));
        }
        let repo = folder.is_dir().then(|| find_repo(folder)).flatten();
        let known = git::known_at_open(dir, true, folder, repo.as_ref());
        Ok(Self {
            lock: lock_for(&git_dir),
            dir: dir.to_path_buf(),
            git_dir,
            folder: folder.to_path_buf(),
            git: Arc::new(Mutex::new(known)),
            repo,
            limit: crate::code::repo_git::GIT_LIMIT,
            first_limit: FIRST_SNAPSHOT_LIMIT,
            seed_ceiling: SEED_CEILING,
            nested: Arc::default(),
            index: None,
            prior: None,
        }
        .with_nested_on_file())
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
        self.index.clone().unwrap_or_else(|| self.dir.join("index"))
    }

    fn shadow(&self) -> Command {
        // The store holds every object it names itself: it never borrows
        // the repository's (eighth pass), whose `objects/` the agent can
        // link anywhere between a check and a command.
        let mut command = git_command_in(&self.git_dir, &self.folder);
        command
            .env("GIT_WORK_TREE", &self.folder)
            .env("GIT_INDEX_FILE", self.index_path())
            .env("GIT_LITERAL_PATHSPECS", "1")
            .current_dir(&self.folder);
        command
    }

    /// Shadow git on the store's own objects (all it ever reads).
    fn shadow_local(&self) -> Command {
        self.shadow()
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
        self.git_within(args, configure, self.limit)
    }

    /// [`Store::git_with`] under `limit` (a first snapshot's is longer).
    fn git_within(
        &self,
        args: &[&str],
        configure: impl Fn(&mut Command),
        limit: Duration,
    ) -> Result<Vec<u8>, AppError> {
        stdout_of(self.git_output_inner(args, configure, limit)?)
    }

    fn git_output_inner(
        &self,
        args: &[&str],
        configure: impl Fn(&mut Command),
        limit: Duration,
    ) -> Result<Output, AppError> {
        // Whether the index is held is read from the disk (its lock file),
        // never from git's words: a file named `index.lock` in the folder
        // would otherwise make every failure look like a busy index.
        let lock = {
            let mut path = self.index_path().into_os_string();
            path.push(".lock");
            PathBuf::from(path)
        };
        for _ in 0..60 {
            let mut command = self.shadow();
            command.args(args);
            configure(&mut command);
            let output = run_within(&mut command, None, limit)?;
            if !output.status.success() && std::fs::symlink_metadata(&lock).is_ok() {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
            return Ok(output);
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
            let output =
                run(git_command_in(&self.git_dir, &self.folder).args(["init", "-q", "--bare"]))?;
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
            // `gc.auto=0` alone still lets a porcelain write (`commit`) start
            // `git maintenance run --auto --detach`, measured with git 2.50.1;
            // the store writes by plumbing today, and never maintains on its
            // own (ADR-0140, fourteenth pass).
            ("maintenance.auto", "false"),
        ];
        for (key, value) in config {
            let output =
                run(git_command_in(&self.git_dir, &self.folder).args(["config", key, value]))?;
            stdout_of(output)?;
        }
        // The repository's objects are lent per command (`shadow`), never
        // through a file a command could not leave out.
        let _ = std::fs::remove_file(self.git_dir.join("objects/info/alternates"));
        // The index starts empty: the person's index is the agent's to
        // write (a name in it climbing out of the folder would have its
        // file hashed into this store), so the first snapshot hashes every
        // file itself.
        self.write_excludes()
    }

    /// The app's data folder (`<data>/code-timeline/<id>`), where views of
    /// the repository are made.
    fn data_dir(&self) -> Option<&Path> {
        self.dir.parent()?.parent()
    }

    /// `info/exclude`: the repository's ignore rules as they apply in the
    /// folder (or the rebuilt folders, without a repository), and the large
    /// untracked files found so far.
    fn write_excludes(&self) -> Result<(), AppError> {
        let mut text = String::from("# Written by Sub Rosa for the step timeline.\n");
        match &self.repo {
            Some(repo) => {
                // Read without following a link (a link to a key would copy
                // the key into this store) or waiting on a FIFO.
                // `info/exclude` is the common folder's (shared by a linked
                // worktree, as git reads it).
                if let Some(own) = crate::code::repo_git::common_file(repo, "info/exclude")
                    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                {
                    text.push_str(&own);
                    text.push('\n');
                }
                // What the repository ignores here, whatever rule says so
                // (a parent folder's .gitignore included), listed once.
                // In a view (`repo_git::View`): the repository's own
                // configuration and index are never read.
                let view = self
                    .data_dir()
                    .and_then(|data| crate::code::repo_git::View::open(&self.folder, false, data));
                if let Some(Ok(output)) = view.as_ref().map(|view| {
                    run(view.command().args([
                        "ls-files",
                        "-z",
                        "--others",
                        "--ignored",
                        "--exclude-standard",
                        "--directory",
                        "--no-empty-directory",
                        "--",
                        ".",
                    ]))
                }) {
                    if output.status.success() {
                        for name in split_nul(&output.stdout) {
                            let directory = name.ends_with('/');
                            let name = name.trim_end_matches('/');
                            if relative_name(Path::new(name)).is_some() {
                                // A name no pattern can hold is not left
                                // out: it is recorded (more, never less).
                                if let Some(pattern) = exclude_pattern(name, directory) {
                                    text.push_str(&pattern);
                                    text.push('\n');
                                }
                            }
                        }
                    }
                }
                // The rebuilt folders stay out in a repository too (a
                // `node_modules` nobody ignored would make the first
                // snapshot hash tens of thousands of files), except each
                // one that holds a file the commit tracks: that folder,
                // and only that one, is followed (a negation after the
                // rule, anchored at it).
                for dir in REBUILT_DIRS {
                    text.push_str(dir);
                    text.push_str("/\n");
                }
                let tracked: BTreeSet<String> = view
                    .as_ref()
                    .and_then(|view| run(view.command().args(["ls-files", "-z", "--", "."])).ok())
                    .filter(|output| output.status.success())
                    .map(|output| {
                        let mut folders = BTreeSet::new();
                        for name in split_nul(&output.stdout) {
                            let parts: Vec<&str> = name.split('/').collect();
                            for depth in 1..parts.len() {
                                if REBUILT_DIRS.contains(&parts[depth - 1]) {
                                    folders.insert(parts[..depth].join("/"));
                                }
                            }
                        }
                        folders
                    })
                    .unwrap_or_default();
                for folder in tracked {
                    if relative_name(Path::new(&folder)).is_some() {
                        if let Some(pattern) = exclude_pattern(&folder, true) {
                            text.push('!');
                            text.push_str(&pattern);
                            text.push('\n');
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
        // What the person ignores everywhere (`.env`, `.idea/`, `.venv/`):
        // the store runs without their global configuration, so their
        // global ignore file is read here and applies as it does in git.
        if let Some(global) = crate::code::repo_git::global_excludes() {
            text.push_str("# The person's global ignore file.\n");
            text.push_str(&global);
            text.push('\n');
        }
        for name in self.large_files() {
            if let Some(pattern) = exclude_pattern(&name, false) {
                text.push_str(&pattern);
                text.push('\n');
            }
        }
        let info = self.git_dir.join("info");
        std::fs::create_dir_all(&info).map_err(failed)?;
        std::fs::write(info.join("exclude"), text).map_err(failed)
    }

    fn large_files(&self) -> BTreeSet<String> {
        read_list(&self.dir.join(LARGE_FILE))
    }

    /// The folder's current state, as a tree.
    pub fn snapshot(&self) -> Result<String, AppError> {
        self.snapshot_inner(None).map(|taken| taken.tree)
    }

    /// [`Store::snapshot`], with what it could not record.
    pub fn snapshot_taken(&self) -> Result<frozen::Taken, AppError> {
        self.snapshot_inner(None)
    }

    /// [`Store::snapshot`] with the rules of what is left out frozen
    /// (`frozen`: the paths ignored when they were frozen,
    /// `Store::ignored_now`): a path ignored since, by a rule the agent
    /// wrote (a `.gitignore`, an `info/exclude`), is recorded all the same
    /// (`Store::add_newly_ignored`).
    /// What it could not record is returned with the tree, never dropped.
    pub fn snapshot_frozen(&self, frozen: &frozen::Frozen) -> Result<frozen::Taken, AppError> {
        self.snapshot_inner(Some(frozen))
    }

    fn snapshot_inner(&self, frozen: Option<&frozen::Frozen>) -> Result<frozen::Taken, AppError> {
        // The first snapshot hashes every file of the folder (the store
        // starts from no index): it has its own, longer limit, and saying
        // so when it is reached rather than blaming a FIFO.
        let first = !self.index_path().exists();
        let limit = if first { self.first_limit } else { self.limit };
        // One deadline for the whole snapshot, from before the store's
        // guard is waited for: every git it runs gets what is left of it
        // (`run_within`); past it, the snapshot fails.
        let deadline = std::time::Instant::now() + limit;
        let _guard = self.guard_until(deadline, first)?;
        // Faults a test injects (compiled out of every other build): a
        // snapshot that fails, or one blind to what changed (the tree of
        // the index as it stands, as git's racy stat cache could give).
        #[cfg(test)]
        match checked::test_snapshot_fault(&self.folder) {
            Some(checked::SnapshotFault::Fails) => {
                return Err(failed("a snapshot failure injected by a test"));
            }
            Some(checked::SnapshotFault::Blind) => {
                let tree = self.git(&["write-tree"])?;
                return Ok(frozen::Taken {
                    tree: String::from_utf8_lossy(&tree).trim().to_string(),
                    left_out: Vec::new(),
                    unnested: Vec::new(),
                    git_print: None,
                    renamed: Vec::new(),
                    empty_folders: Vec::new(),
                });
            }
            Some(checked::SnapshotFault::Slow) => {
                std::thread::sleep(Duration::from_millis(1500));
            }
            None => {}
        }
        // An `index.lock` left by a git of this store that was killed (a
        // limit reached mid-add) would fail every later snapshot.
        self.clear_orphan_index_lock();
        let _scope = begin_scope(deadline, first);
        // A first snapshot of a folder in a repository starts from the
        // commit's blobs under the folder, packed in a view (its objects
        // linked in, or borrowed in place under a check on another volume)
        // and copied into the store: the add then writes only what differs.
        if first {
            // Within the snapshot's deadline, like every git of it.
            if let Err(error) =
                self.seed_from_head(deadline.saturating_duration_since(std::time::Instant::now()))
            {
                tracing::debug!(code = %error.code, "timeline: the store was not seeded");
            }
        }
        // A repository nested in the folder is ONE FOLDER OF FILES like any
        // other (32nd pass): its files are recorded, attributed and rewound
        // like the rest; only its `.git` is opaque (never gone into, fenced,
        // known by its identity). `nested` is the list of the person's
        // repositories (their `.git` printed, followed and fenced).
        // The index, listed once for the whole snapshot (its names and
        // modes): the nested repositories found on the way to its names,
        // the gitlinks taken out, and what the walk compares with.
        let staged = self.staged()?;
        let mut nested = self.find_nested(&staged);
        nested.retain(|folder| self.holds_nested(folder));
        nested.extend(
            self.known_nested_folders(frozen.and_then(|frozen| frozen.prior_nested.as_ref())),
        );
        self.drop_nested(&staged, &mut nested)?;
        self.keep_nested(&nested)?;
        // One walk of the folder by the app (`Store::survey`), and git fed
        // the list of what it met (`Store::add_walked`): git never walks
        // the folder, so a folder that cannot be read costs it nothing and
        // hides nothing beside it. A walk past its cap or its deadline, or
        // one something moved under, fails the snapshot: nothing it would
        // record is known whole.
        let indexed: BTreeSet<String> = staged
            .into_iter()
            .filter(|(mode, _)| mode != "160000")
            .map(|(_, name)| name)
            .collect();
        let mut rebuilt_tracked = BTreeSet::new();
        for name in &indexed {
            let parts: Vec<&str> = name.split('/').collect();
            for depth in 1..parts.len() {
                if REBUILT_DIRS.contains(&parts[depth - 1]) {
                    rebuilt_tracked.insert(parts[..depth].join("/"));
                }
            }
        }
        rebuilt_tracked.extend(self.followed_rebuilt());
        // A stopped rewind of this folder, whatever run it was, is settled
        // first: its temporaries back at their name or kept; and the walk
        // leaves out only the temporaries a journal lists.
        let kept_aside = super::journal::settle(self);
        // A `discard-git` a stop left is settled first (Q1), and named.
        let discards = self.settle_discards();
        let sides = super::journal::sides(self);
        let mut survey = self.survey(&BTreeSet::new(), frozen, &rebuilt_tracked, &sides, deadline);
        // A record of `discard-git` that cannot be read (Q1b): every folder
        // of a quarantine's shape is a foreign `.git` (named, never taken
        // for files of the folder, removable by `discard-git`). Only for
        // what no tree recorded (R1): a file the last tree holds stays in
        // the walk, recorded and attributed as ever, never shown as gone
        // because a record of the store broke.
        let mut foreign_quarantines: BTreeSet<String> = BTreeSet::new();
        if !discards.unreadable.is_empty() {
            let prefix = nested::QUARANTINE_PREFIX;
            survey.files.retain(|file| {
                if indexed.contains(file) {
                    return true;
                }
                let parts: Vec<&str> = file.split('/').collect();
                match parts.iter().position(|part| part.starts_with(prefix)) {
                    Some(at) if at + 1 < parts.len() => {
                        foreign_quarantines
                            .insert(crate::code::confined::nfc(&parts[..=at].join("/")));
                        false
                    }
                    _ => true,
                }
            });
        }
        if survey.cut {
            return Err(AppError::new(
                "code_timeline_walk_cut",
                "The folder holds more than a snapshot looks at, or it changed under the walk. The step was not recorded.",
            ));
        }
        let walked = self.add_walked(&survey, &indexed, &nested, frozen, limit)?;
        nested.extend(walked.nested);
        let mut left_out = walked.left_out;
        for name in kept_aside {
            left_out.push(frozen::LeftOut {
                path: name,
                why: frozen::LeftOutWhy::SetAside,
            });
        }
        // Named: each `.git` a stop interrupted, each quarantine given back
        // to the walk (A3), each record that cannot be read (Q1b).
        for path in discards.named.into_iter().chain(discards.left) {
            left_out.push(frozen::LeftOut {
                path,
                why: frozen::LeftOutWhy::DiscardStopped,
            });
        }
        // A record that cannot be read: named on the folder while it lasts
        // (every step says so), never a freeze of its rewind (X1), until
        // the person sets it aside (`set-aside-discard`).
        if !discards.unreadable.is_empty() {
            left_out.push(frozen::LeftOut {
                path: ".".to_string(),
                why: frozen::LeftOutWhy::DiscardStopped,
            });
        }
        for path in foreign_quarantines {
            left_out.push(frozen::LeftOut {
                path,
                why: frozen::LeftOutWhy::InsideGit,
            });
        }
        // A journal that cannot be read is never passed over: the folder is
        // named, and its rewind refused until the person decides.
        if !sides.unreadable.is_empty() {
            left_out.push(frozen::LeftOut {
                path: ".".to_string(),
                why: frozen::LeftOutWhy::SetAside,
            });
        }
        if walked.said {
            left_out.push(frozen::LeftOut {
                path: ".".to_string(),
                why: frozen::LeftOutWhy::Complained,
            });
        }
        if survey.not_utf8 {
            left_out.push(frozen::LeftOut {
                path: ".".to_string(),
                why: frozen::LeftOutWhy::Complained,
            });
        }
        // A repository whose name holds a control character cannot be left
        // out by any ignore line: named, never kept in the list.
        for name in nested
            .iter()
            .filter(|name| name.chars().any(char::is_control))
        {
            left_out.push(frozen::LeftOut {
                path: name.clone(),
                why: frozen::LeftOutWhy::NotAdded,
            });
        }
        if let Some(frozen) = frozen {
            // The folders left out whole at the start (not the rebuilt
            // ones): a file written into them since is not recorded either.
            for folder in &frozen.whole {
                if !folder.split('/').any(|part| REBUILT_DIRS.contains(&part)) {
                    left_out.push(frozen::LeftOut {
                        path: folder.clone(),
                        why: frozen::LeftOutWhy::Whole,
                    });
                }
            }
        }
        // A file given to `update-index` never becomes a gitlink: the list
        // only changes by what the walk found.
        self.keep_nested(&nested)?;
        let tree = self.git(&["write-tree"])?;
        let tree = String::from_utf8_lossy(&tree).trim().to_string();
        if tree.len() < 40 || !tree.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(failed("git wrote no tree"));
        }
        // What git never records: a `.git` entry that is no repository the
        // app knows (`d/.git/hook` in a plain folder), named; and the
        // person's git folder where it is not at its place (`git_moved`).
        left_out.extend(self.git_entries_left_out(&survey, &nested));
        let (moved, renamed) = self.git_checked(
            &survey,
            &nested,
            frozen.and_then(|frozen| frozen.prior_nested.as_ref()),
        );
        left_out.extend(moved);
        Ok(frozen::Taken {
            tree,
            left_out,
            // Nothing in a nested repository was ever left out: nothing is
            // recorded late when one stops being one.
            unnested: Vec::new(),
            git_print: Some(self.git_print(&nested, deadline)),
            renamed,
            empty_folders: empty_folders(&survey),
        })
    }

    /// Copies the blobs the commit holds under the granted folder (only
    /// that subtree, not a whole monorepo; the trees are written again by
    /// `write-tree`) into a pack of the store, so the first `add` writes
    /// only what differs from the commit. Listed and packed in a view of
    /// the repository (`repo_git::View`, whose objects are links of its own,
    /// or borrowed in place under a check when another volume forbids
    /// links), written to a file of the store, indexed by the store's git.
    /// The pack is not kept for life: its blobs count in the store's size
    /// like any other, and those no step names are pruned with the rest.
    /// One deadline (`limit`) covers the whole seed, and a ceiling on the
    /// blobs' total size ([`Store::seed_ceiling`]): past it the seed is
    /// skipped, and the first `add` writes everything, as without a commit.
    /// Skipped outside a repository, without a commit, or for SHA-256
    /// objects (the store is SHA-1).
    fn seed_from_head(&self, limit: Duration) -> Result<(), AppError> {
        let deadline = std::time::Instant::now() + limit;
        let left = || deadline.saturating_duration_since(std::time::Instant::now());
        let (Some(_), Some(data)) = (&self.repo, self.data_dir()) else {
            return Ok(());
        };
        let Some(view) = crate::code::repo_git::View::open(&self.folder, false, data) else {
            return Ok(());
        };
        let Some(head) = view.head().filter(|head| head.len() == 40) else {
            return Ok(());
        };
        // `<mode> blob <oid> <size>\t<name>`, under the folder only.
        let listing = stdout_of(run_within(
            view.command()
                .args(["ls-tree", "-r", "-z", "-l", head, "--", "."]),
            None,
            left(),
        )?)?;
        let mut blobs = Vec::new();
        let mut total: u64 = 0;
        for line in split_nul(&listing) {
            let Some((meta, _)) = line.split_once('\t') else {
                continue;
            };
            let mut fields = meta.split_whitespace();
            let (_, Some("blob"), Some(oid), Some(size)) =
                (fields.next(), fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            total = total.saturating_add(size.parse::<u64>().unwrap_or(0));
            blobs.extend_from_slice(oid.as_bytes());
            blobs.push(b'\n');
        }
        if blobs.is_empty() {
            return Ok(());
        }
        if total > self.seed_ceiling {
            tracing::info!(
                bytes = total,
                ceiling = self.seed_ceiling,
                "timeline: the commit's files are too large to seed the store; the first step hashes and writes them all"
            );
            return Ok(());
        }
        let pack_dir = self.git_dir.join("objects").join("pack");
        std::fs::create_dir_all(&pack_dir).map_err(failed)?;
        let temporary = pack_dir.join(format!("seed-{}.pack", uuid::Uuid::new_v4().simple()));
        let packed = crate::code::repo_git::output_to_file(
            view.command().args(["pack-objects", "--stdout", "-q"]),
            &blobs,
            &temporary,
            left(),
        );
        let indexed = match packed {
            Ok(status) if status.success() => run_within(
                self.shadow().args(["index-pack"]).arg(&temporary),
                None,
                left(),
            )
            .and_then(stdout_of),
            Ok(_) => Err(failed("the commit's objects could not be packed")),
            Err(error) => Err(failed(error)),
        };
        // `index-pack <file>` writes the index beside the pack; both take
        // the pack's name, as git names its own.
        let result = indexed.and_then(|out| {
            let hash = String::from_utf8_lossy(&out)
                .split_whitespace()
                .last()
                .unwrap_or_default()
                .to_string();
            if hash.len() < 40 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return Err(failed("git named no pack"));
            }
            for ext in ["pack", "idx", "rev"] {
                let from = temporary.with_extension(ext);
                if from.exists() {
                    std::fs::rename(&from, pack_dir.join(format!("pack-{hash}.{ext}")))
                        .map_err(failed)?;
                }
            }
            Ok(())
        });
        for ext in ["pack", "idx", "keep", "rev"] {
            let _ = std::fs::remove_file(temporary.with_extension(ext));
        }
        result
    }

    /// Removes the store's own `index.lock` when no git of the store can be
    /// running: this process holds the store's mutex (every git of the
    /// store here runs under it) and no other process holds the store's
    /// lock (`lock::try_now` succeeds, or this process holds it). Never the
    /// person's repository's.
    fn clear_orphan_index_lock(&self) {
        let lock = self.dir.join("index.lock");
        if std::fs::symlink_metadata(&lock).is_err() {
            return;
        }
        if let Ok(_held) = super::lock::try_now(&self.dir) {
            if std::fs::remove_file(&lock).is_ok() {
                tracing::info!("timeline: removed an index.lock a killed git left");
            }
        }
    }

    /// Every name the store's index holds, with its mode.
    fn staged(&self) -> Result<Vec<(String, String)>, AppError> {
        let staged = self.git(&["ls-files", "-s", "-z"])?;
        Ok(split_nul(&staged)
            .filter_map(|line| {
                let (meta, name) = line.split_once('\t')?;
                let mode = meta.split(' ').next()?;
                Some((mode.to_string(), name.to_string()))
            })
            .collect())
    }

    /// The repositories nested in the folder now: those already known whose
    /// `.git` entry is still there, and every folder on the way to a name
    /// the index holds that has a `.git` entry (a folder, a `gitdir:` file,
    /// anything named so), read through descriptors.
    fn find_nested(&self, staged: &[(String, String)]) -> BTreeSet<String> {
        use crate::code::confined::{Kind, ReadRoot};
        let Ok(root) = ReadRoot::open(&self.folder) else {
            return self.nested_on_file();
        };
        // A `.git` entry seen on the disk. A folder that cannot be read is
        // not taken for a repository (its files would leave the step in
        // silence): git cannot go into it either, and complains, which the
        // snapshot then reads (`Store::after_complaint`).
        let holds_git = |dir: &str| matches!(root.kind(&format!("{dir}/.git")), Ok(kind) if kind != Kind::Missing);
        let mut nested: BTreeSet<String> = self
            .nested_on_file()
            .into_iter()
            .filter(|dir| holds_git(dir))
            .collect();
        let mut checked = std::collections::HashSet::new();
        for (_, name) in staged {
            let parts: Vec<&str> = name.split('/').collect();
            let mut prefix = String::new();
            for part in &parts[..parts.len().saturating_sub(1)] {
                if !prefix.is_empty() {
                    prefix.push('/');
                }
                prefix.push_str(part);
                if nested.contains(&prefix) {
                    break;
                }
                if checked.insert(prefix.clone()) && holds_git(&prefix) {
                    nested.insert(prefix.clone());
                    break;
                }
            }
        }
        nested
    }

    /// Takes out of the index every gitlink (adding it to `nested`): the
    /// files of a nested repository are recorded one by one, as files (git
    /// takes a path under a folder holding a `.git` as a plain blob when it
    /// is given the path, never the folder).
    fn drop_nested(
        &self,
        staged: &[(String, String)],
        nested: &mut BTreeSet<String>,
    ) -> Result<(), AppError> {
        let mut input = Vec::new();
        for (mode, name) in staged {
            if mode == "160000" {
                nested.insert(name.clone());
                input.extend_from_slice(name.as_bytes());
                input.push(0);
            }
        }
        if !input.is_empty() {
            let mut command = self.shadow();
            command.args(["update-index", "--force-remove", "-z", "--stdin"]);
            stdout_of(run_within(&mut command, Some(&input), self.limit)?)?;
        }
        Ok(())
    }

    /// Keeps `nested` in memory and in the store (`nested.txt`, read again
    /// when the store is opened), and excludes each repository from the
    /// next `add` when the list changed.
    fn keep_nested(&self, nested: &BTreeSet<String>) -> Result<(), AppError> {
        // A name with a control character is never kept (no ignore line
        // can hold it): the snapshot names it instead.
        let nested: &BTreeSet<String> = &nested
            .iter()
            .filter(|name| !name.chars().any(char::is_control))
            .cloned()
            .collect();
        *self
            .nested
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = nested.clone();
        if self.nested_on_file() == *nested {
            return Ok(());
        }
        write_list(&self.dir.join(NESTED_FILE), nested)?;
        self.write_excludes()
    }

    /// The nested repositories the store last recorded.
    fn nested_on_file(&self) -> BTreeSet<String> {
        read_list(&self.dir.join(NESTED_FILE))
    }

    /// The repositories nested in the folder at the last snapshot: the
    /// timeline never holds or restores what is inside them.
    pub fn nested(&self) -> Vec<String> {
        self.nested
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .cloned()
            .collect()
    }

    fn with_nested_on_file(self) -> Self {
        *self
            .nested
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = self.nested_on_file();
        self
    }

    /// The same store with another seed ceiling (tests).
    #[must_use]
    pub fn with_seed_ceiling(mut self, ceiling: u64) -> Self {
        self.seed_ceiling = ceiling;
        self
    }

    /// The same store with another limit on its first snapshot (tests).
    #[must_use]
    pub fn with_first_limit(mut self, limit: Duration) -> Self {
        self.first_limit = limit;
        self
    }

    /// The same store with another limit on each git command (tests).
    #[must_use]
    pub fn with_limit(mut self, limit: Duration) -> Self {
        self.limit = limit;
        self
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

    /// What differs between two trees of the store as text: its stat
    /// (`stat`) or its patch, raw bytes against raw bytes (no filter, no
    /// attribute, no external diff or textconv: the store reads none).
    /// `None` when git's output passes `max_output`.
    pub fn diff_text(
        &self,
        from: &str,
        to: &str,
        stat: bool,
        max_output: u64,
    ) -> Result<Option<String>, AppError> {
        let mut command = self.shadow();
        command.args([
            "diff-tree",
            "-r",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            if stat { "--stat" } else { "-p" },
            from,
            to,
        ]);
        match crate::code::repo_git::output_within(&mut command, None, self.limit, max_output) {
            Ok(output) if output.status.success() => {
                Ok(Some(String::from_utf8_lossy(&output.stdout).into_owned()))
            }
            Ok(output) => Err(failed(String::from_utf8_lossy(&output.stderr).trim())),
            Err(error) if error.kind() == std::io::ErrorKind::FileTooLarge => Ok(None),
            Err(error) => Err(failed(error)),
        }
    }

    /// Every entry of `tree`, recursively (files, links, gitlinks), by
    /// name: what a team's checks export into a disposable folder (lot
    /// C7.4). An error when the tree cannot be read.
    pub(crate) fn tree_files(&self, tree: &str) -> Result<BTreeMap<String, TreeEntry>, AppError> {
        let out = self.git(&["ls-tree", "-r", "-z", "--full-tree", tree])?;
        let mut found = BTreeMap::new();
        for line in split_nul_strict(&out)? {
            let Some((meta, name)) = line.split_once('\t') else {
                return Err(failed("git listed an entry it did not name"));
            };
            let mut meta = meta.split(' ');
            let (Some(mode), Some(_kind), Some(sha)) = (meta.next(), meta.next(), meta.next())
            else {
                return Err(failed("git listed an entry it did not describe"));
            };
            found.insert(
                name.to_string(),
                TreeEntry {
                    mode: mode.to_string(),
                    sha: sha.to_string(),
                },
            );
        }
        Ok(found)
    }

    /// Every name that differs between two trees, none filtered out (a
    /// team's harness guard, lot C7.4, reads them all: a name it would
    /// drop is a change it would not judge).
    pub(crate) fn changed_names(&self, from: &str, to: &str) -> Result<Vec<String>, AppError> {
        if from == to {
            return Ok(Vec::new());
        }
        let out = self.git(&[
            "diff-tree",
            "-r",
            "-z",
            "--no-renames",
            "--name-only",
            from,
            to,
        ])?;
        Ok(split_nul_strict(&out)?
            .into_iter()
            .map(str::to_string)
            .collect())
    }

    /// The files `tree` holds under `prefix` (none when it cannot be read).
    pub(crate) fn files_under(&self, tree: &str, prefix: &str) -> BTreeSet<String> {
        self.git(&["ls-tree", "-r", "-z", "--name-only", tree, "--", prefix])
            .map(|out| split_nul(&out).map(str::to_string).collect())
            .unwrap_or_default()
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

    /// Writes every file of `tree` under `dest`, a fresh folder of the
    /// app's that is not the working folder (lot C8.1, pass 3: the clean
    /// verdict's tree). Read from the store's own objects (`ls-tree`, then
    /// `cat-file --batch`), written by the app: plain files only, a link
    /// written as its text, a submodule left out, no attribute nor filter
    /// of any kind (`export-ignore` included: git writes nothing here).
    pub(crate) fn export(&self, tree: &str, dest: &Path) -> Result<(), AppError> {
        let listing = self.git(&["ls-tree", "-r", "-z", tree])?;
        let mut files: Vec<(String, String, bool)> = Vec::new();
        for line in split_nul(&listing) {
            let Some((meta, name)) = line.split_once('\t') else {
                continue;
            };
            let mut meta = meta.split(' ');
            let (Some(mode), Some(kind), Some(sha)) = (meta.next(), meta.next(), meta.next())
            else {
                continue;
            };
            if kind != "blob" || relative_name(Path::new(name)).is_none() {
                continue;
            }
            files.push((name.to_string(), sha.to_string(), mode == "100755"));
        }
        let mut input = String::new();
        for (_, sha, _) in &files {
            input.push_str(sha);
            input.push('\n');
        }
        let mut command = self.shadow();
        command.args(["cat-file", "--batch"]);
        let out = stdout_of(run_within(
            &mut command,
            Some(input.as_bytes()),
            self.limit,
        )?)?;
        let mut at = 0usize;
        for (name, _, executable) in &files {
            let header_end = out[at..]
                .iter()
                .position(|byte| *byte == b'\n')
                .map(|end| at + end)
                .ok_or_else(|| failed("a blob's header is missing"))?;
            let header = String::from_utf8_lossy(&out[at..header_end]).into_owned();
            let size: usize = header
                .rsplit(' ')
                .next()
                .and_then(|size| size.parse().ok())
                .ok_or_else(|| failed(format!("a blob's header cannot be read: {header}")))?;
            let start = header_end + 1;
            let end = start + size;
            if end > out.len() {
                return Err(failed("a blob is cut"));
            }
            let path = dest.join(name);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(failed)?;
            }
            std::fs::write(&path, &out[start..end]).map_err(failed)?;
            #[cfg(unix)]
            if *executable {
                use std::os::unix::fs::PermissionsExt as _;
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
            }
            at = end + 1;
        }
        Ok(())
    }

    /// Every entry `tree` holds, at any depth, by its path (a code bundle's
    /// base and expected trees, lot C8.8).
    pub fn list(&self, tree: &str) -> Result<BTreeMap<String, TreeEntry>, AppError> {
        let out = self.git(&["ls-tree", "-r", "-z", "--full-tree", tree])?;
        let mut found = BTreeMap::new();
        for line in split_nul(&out) {
            let Some((meta, name)) = line.split_once('\t') else {
                continue;
            };
            let mut meta = meta.split(' ');
            if let (Some(mode), Some(_kind), Some(sha)) = (meta.next(), meta.next(), meta.next()) {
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

    /// `tree` with each name of `changes` set to its entry, or removed.
    pub fn tree_with_many(
        &self,
        tree: &str,
        changes: &BTreeMap<String, Option<TreeEntry>>,
    ) -> Result<String, AppError> {
        let _guard = self.guard();
        self.tree_with_entries(tree, changes)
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
    /// removed when it does not. Every write goes through descriptors held
    /// on the working folder (`code::confined`): a link on the way is
    /// refused, never followed, even one swapped in while the restore runs,
    /// and a link at the name itself is replaced or removed. Never outside
    /// the folder, never inside `.git`.
    pub fn restore(&self, tree: &str, names: &[String]) -> Result<Restored, AppError> {
        let entries = self.entries(tree, names)?;
        let root = self.fenced_root().map_err(failed)?;
        let mut done = Restored::default();
        for name in names {
            if relative_name(Path::new(name)).as_deref() != Some(name.as_str()) {
                done.refused.push(name.clone());
                continue;
            }
            // Under a `.git` that is neither a repository known nor one the
            // run made (refused by default).
            if self.git_on_the_way(&root, name) {
                done.refused.push(name.clone());
                continue;
            }
            match entries.get(name) {
                Some(entry) => match self.write_entry(&root, name, entry) {
                    Ok(true) => done.written.push(name.clone()),
                    Ok(false) => {}
                    Err(error) if error.code == "code_timeline_blob_gone" => {
                        done.gone.push(name.clone());
                    }
                    Err(_) => done.refused.push(name.clone()),
                },
                None => match root.remove(name) {
                    Ok(true) => done.removed.push(name.clone()),
                    Ok(false) => {}
                    Err(_) => done.refused.push(name.clone()),
                },
            }
        }
        Ok(done)
    }

    /// Whether a folder on the way to `name` holds a `.git` entry that
    /// cannot be read: refused. A repository's working tree, the person's
    /// or a foreign one, is written like any folder; never its `.git`
    /// (`relative_name` refuses the name, and the fence holds the
    /// person's).
    pub(crate) fn git_on_the_way(&self, root: &crate::code::confined::Root, name: &str) -> bool {
        // Read without the fence (a `.git` it holds is looked at, never
        // gone into or written).
        let _ = root;
        let Ok(reader) = crate::code::confined::ReadRoot::open(&self.folder) else {
            return true;
        };
        let parts: Vec<&str> = name.split('/').collect();
        let mut prefix = String::new();
        for part in &parts[..parts.len().saturating_sub(1)] {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(part);
            if reader.kind(&format!("{prefix}/.git")).is_err() {
                return true;
            }
        }
        false
    }

    pub(crate) fn may_write(
        &self,
        root: &crate::code::confined::Root,
        name: &str,
        nested: &BTreeSet<String>,
    ) -> bool {
        let _ = nested;
        relative_name(Path::new(name)).as_deref() == Some(name) && !self.git_on_the_way(root, name)
    }

    fn write_entry(
        &self,
        root: &crate::code::confined::Root,
        name: &str,
        entry: &TreeEntry,
    ) -> Result<bool, AppError> {
        if entry.mode == "160000" {
            // A submodule's commit: nothing to write in this folder.
            return Ok(false);
        }
        let bytes = self.blob(&entry.sha).map_err(|error| {
            if self.has_object(&entry.sha) {
                error
            } else {
                AppError::new(
                    "code_timeline_blob_gone",
                    "This file's content at that step is no longer kept: the repository that lent it dropped it.",
                )
            }
        })?;
        let written = if entry.mode == "120000" {
            root.write_link(name, &os_str_of(&bytes))
        } else {
            // Only the execute bit is git's to say; the rest of the mode
            // (a `.env` at 0600) is the file's in place.
            root.write_file(
                name,
                &bytes,
                crate::code::confined::Mode::Executable(entry.mode == "100755"),
            )
        };
        written.map(|()| true).map_err(failed)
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
        command.args(["update-ref", "--stdin"]);
        let output = run_within(&mut command, Some(input.as_bytes()), self.limit)?;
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

    /// The store's own folder (`<root>/<hash>`), where its lock lives.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// A shadow-git command's stdout, for tests that inspect the store.
    #[cfg(test)]
    pub(crate) fn git_for_test(&self, args: &[&str]) -> Result<String, AppError> {
        self.git(args)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Whether the store can read `sha`, for tests.
    #[cfg(test)]
    pub(crate) fn has_object_for_test(&self, sha: &str) -> bool {
        self.has_object(sha)
    }

    /// Holds the store's guard, as another snapshot or a prune does
    /// (tests only).
    #[cfg(test)]
    pub(crate) fn hold_guard_for_test(&self) -> MutexGuard<'_, ()> {
        self.guard()
    }

    /// Packs the store and prunes the unpinned objects older than `prune`
    /// (git's `--prune=` value), merging the copied-in packs first when
    /// there are many.
    pub(super) fn gc(&self, prune: &str) -> Result<(), AppError> {
        {
            let _guard = self.guard();
            if let Err(error) = self.merge_rescue_packs() {
                tracing::debug!(code = %error.code, "timeline: copied-in packs not merged");
            }
        }
        // Packing a large store takes longer than a snapshot. The daily
        // pack prunes nothing younger than a week: what a snapshot writes
        // meanwhile is safe, so it runs without the guard and no snapshot
        // waits on it. A prune of everything unpinned (`now`, only on a
        // store no process follows) holds it: a snapshot waits, within its
        // deadline, or fails.
        let _guard = (prune == "now").then(|| self.guard());
        let mut command = self.shadow();
        command.args(["gc", "--quiet", &format!("--prune={prune}")]);
        stdout_of(run_within(&mut command, None, Duration::from_secs(600))?).map(|_| ())
    }

    /// The runs with pinned steps, oldest first (run ids are UUIDv7).
    pub(super) fn pinned_runs(&self) -> Result<Vec<String>, AppError> {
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

    /// The names of a step-0 tree whose content the store may not hold
    /// itself. None since the store stopped borrowing the repository's
    /// objects: every blob a snapshot names, `add` wrote into the store.
    /// Kept for stores made before, whose older steps may still name a
    /// borrowed blob ([`Store::secure`] copies what it can).
    pub fn borrowed_names(&self, _tree: &str) -> Result<Vec<String>, AppError> {
        Ok(Vec::new())
    }

    /// Whether `sha` can be read, borrowed or not.
    fn has_object(&self, sha: &str) -> bool {
        self.git(&["cat-file", "-e", sha]).is_ok()
    }

    /// Which of `shas` the store does not hold itself (`local`) or cannot
    /// read at all (not `local`).
    fn missing(&self, shas: &[String], local: bool) -> Result<BTreeSet<String>, AppError> {
        let mut command = if local {
            self.shadow_local()
        } else {
            self.shadow()
        };
        command.args(["cat-file", "--batch-check=%(objectname)"]);
        let mut input = String::new();
        for sha in shas {
            input.push_str(sha);
            input.push('\n');
        }
        let output = run_within(&mut command, Some(input.as_bytes()), self.limit)?;
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| line.strip_suffix(" missing"))
            .map(str::to_string)
            .collect())
    }

    /// Makes sure the store holds, itself, the content `tree` has at
    /// `names`: a blob the snapshot found in the person's repository was not
    /// copied (git reads it from there), and a `gc` of theirs could drop it
    /// later. Such blobs are copied into a pack of the store, marked kept.
    /// Returns the names whose content can no longer be read anywhere.
    pub fn secure(&self, tree: &str, names: &[String]) -> Result<Vec<String>, AppError> {
        if self.repo.is_none() || names.is_empty() {
            return Ok(Vec::new());
        }
        let entries = self.entries(tree, names)?;
        let mut by_sha: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (name, entry) in entries {
            if entry.mode.starts_with("100") || entry.mode == "120000" {
                by_sha.entry(entry.sha).or_default().push(name);
            }
        }
        let shas: Vec<String> = by_sha.keys().cloned().collect();
        let not_local = self.missing(&shas, true)?;
        if not_local.is_empty() {
            return Ok(Vec::new());
        }
        let wanted: Vec<String> = not_local.into_iter().collect();
        let gone = self.missing(&wanted, false)?;
        let copy: Vec<String> = wanted
            .iter()
            .filter(|sha| !gone.contains(*sha))
            .cloned()
            .collect();
        if !copy.is_empty() {
            let _guard = self.guard();
            self.copy_in(&copy)?;
        }
        Ok(gone
            .iter()
            .flat_map(|sha| by_sha.get(sha).cloned().unwrap_or_default())
            .collect())
    }

    /// Packs `shas` from wherever they are readable into a kept pack of the
    /// store's own. Returns the new pack's name (`pack-<hash>`).
    fn copy_in(&self, shas: &[String]) -> Result<String, AppError> {
        let mut pack = self.shadow();
        pack.args(["pack-objects", "--stdout", "-q"]);
        let mut input = String::new();
        for sha in shas {
            input.push_str(sha);
            input.push('\n');
        }
        let packed = stdout_of(run_within(&mut pack, Some(input.as_bytes()), self.limit)?)?;
        let mut index = self.shadow_local();
        index.args(["index-pack", "--stdin", &format!("--keep={RESCUE_KEEP}")]);
        let out = stdout_of(run_within(&mut index, Some(&packed), self.limit)?)?;
        // `keep\t<hash>` (or `pack\t<hash>` when it was there already).
        let hash = String::from_utf8_lossy(&out)
            .split_whitespace()
            .last()
            .unwrap_or_default()
            .to_string();
        Ok(format!("pack-{hash}"))
    }

    /// The copied-in packs (`.keep` files naming [`RESCUE_KEEP`]).
    fn rescue_packs(&self) -> Vec<PathBuf> {
        let dir = self.git_dir.join("objects").join("pack");
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return Vec::new();
        };
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "keep"))
            .filter(|path| {
                std::fs::read_to_string(path).is_ok_and(|text| text.trim() == RESCUE_KEEP)
            })
            .collect()
    }

    /// Past [`MAX_RESCUE_PACKS`], the copied-in packs become one, holding
    /// only what a pinned tree still names.
    fn merge_rescue_packs(&self) -> Result<(), AppError> {
        let keeps = self.rescue_packs();
        if keeps.len() <= MAX_RESCUE_PACKS {
            return Ok(());
        }
        let mut kept = BTreeSet::new();
        for keep in &keeps {
            let mut show = self.shadow_local();
            show.args(["show-index"]);
            let idx = std::fs::read(keep.with_extension("idx")).map_err(failed)?;
            let out = stdout_of(run_within(&mut show, Some(&idx), self.limit)?)?;
            for line in String::from_utf8_lossy(&out).lines() {
                if let Some(sha) = line.split_whitespace().nth(1) {
                    kept.insert(sha.to_string());
                }
            }
        }
        let reachable = self.git(&["rev-list", "--objects", "--all"])?;
        let still: Vec<String> = String::from_utf8_lossy(&reachable)
            .lines()
            .filter_map(|line| line.split_whitespace().next())
            .filter(|sha| kept.contains(*sha))
            .map(str::to_string)
            .collect();
        let merged = if still.is_empty() {
            None
        } else {
            Some(self.copy_in(&still)?)
        };
        for keep in &keeps {
            let stem = keep.file_stem().and_then(|stem| stem.to_str());
            if stem.is_some() && stem == merged.as_deref() {
                continue;
            }
            for ext in ["pack", "idx", "rev", "keep"] {
                let _ = std::fs::remove_file(keep.with_extension(ext));
            }
        }
        Ok(())
    }

    /// Whether `tree` is still in the store (a pruned step is not).
    pub fn has_tree(&self, tree: &str) -> bool {
        self.git(&["cat-file", "-e", &format!("{tree}^{{tree}}")])
            .is_ok()
    }
}

/// A link's target as the tree stores it.
#[cfg(unix)]
fn os_str_of(bytes: &[u8]) -> std::ffi::OsString {
    use std::os::unix::ffi::OsStrExt as _;
    std::ffi::OsStr::from_bytes(bytes).to_os_string()
}

#[cfg(not(unix))]
fn os_str_of(bytes: &[u8]) -> std::ffi::OsString {
    String::from_utf8_lossy(bytes).into_owned().into()
}
