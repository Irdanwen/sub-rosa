//! Git repositories that appeared in the project during a run (audit P2,
//! counter-verification, ADR-0126).
//!
//! The jail refuses a `HEAD` written in the project, but it judges a
//! rename by its two paths, never by what the folder holds: a whole
//! repository made in the cache (`nest/.git/{HEAD,objects,refs,config}`)
//! and moved into the project arrives in one step. Git then runs what its
//! `config` names (`core.pager`, `core.fsmonitor`, hooks) when the person
//! uses git there. The creation cannot be stopped by paths; the result is
//! recognized by its content, whatever path it took. A repository is:
//! - an entry named `.git` in any case, folder, file (`gitdir:`) or link;
//! - a folder holding an entry named `HEAD` (any case, any type: file,
//!   link or folder) and one of `objects`, `refs`, `commondir` or `gitdir`
//!   (any case, any type). Broad on purpose: git's own test is narrower.
//!
//! A repository is known by its identity, never by its path alone: the
//! device and inode of its git folder (or `.git` file) and a print of
//! everything in it, names, types, modes, link targets and bytes, except a
//! closed list of data git never runs ([`DATA_FOLDERS`], [`DATA_FILES`]):
//! what is not listed is printed, `hooks/` and whatever git adds tomorrow
//! included. Past the print's bounds a repository is unchecked. The
//! repositories in the
//! folder when a run starts are its baseline, kept in the app's data
//! (`code-repositories/<folder print>.json`) so a restart keeps it; one
//! found later at a new path, or at a known path with another identity (a
//! repository replaced in place, its configuration rewritten), "appeared".
//! The review shows it at the highest risk, keeping it asks once more and
//! keeps that identity only, and the person's terminal stays closed until
//! each one is reviewed (`terminal::may_open_terminal`, the one gate).
//!
//! Fails closed: a walk that could not read everything (cut, a folder it
//! could not open, a name past git's limits, a name that is not UTF-8) is
//! "unchecked", which keeps the terminal closed and says so in the review;
//! a baseline that could not be read takes only the folder's own `.git`
//! for granted.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::domain::types::AppError;

/// How many entries one walk reads, and how long it may take.
const WALK_CAP: usize = 400_000;
const WALK_TIME: Duration = Duration::from_secs(20);
/// The app's data folder this module keeps its records under.
const DIR: &str = "code-repositories";
/// The names that, beside a `HEAD`, make a folder a repository.
const BESIDE_HEAD: &[&str] = &["objects", "refs", "commondir", "gitdir"];
/// What a repository's print leaves out: data git reads and never runs,
/// a closed and exact list, by name at the top of a git folder (the
/// project's, a submodule's under `modules/`, a worktree's under
/// `worktrees/`). Everything else enters the print, known or not:
/// `hooks/`, `config`, `config.worktree`, `info/`, `objects/info/`
/// (`alternates`), `worktrees/*`, `modules/*`, and whatever git adds
/// tomorrow (audit P2, counter-verification 2).
const DATA_FOLDERS: &[&str] = &["objects", "logs", "refs"];
const DATA_FILES: &[&str] = &[
    "index",
    "packed-refs",
    "ORIG_HEAD",
    "FETCH_HEAD",
    "MERGE_HEAD",
    "CHERRY_PICK_HEAD",
    "REVERT_HEAD",
    "COMMIT_EDITMSG",
    "description",
];
/// Data whose bytes are left out but whose entry is printed: `HEAD` is a
/// reference (`ref: refs/heads/x`, or a commit), never run, rewritten by
/// every checkout; its presence still makes a repository (detection), its
/// name, type and mode stay in the print.
const DATA_CONTENT: &[&str] = &["HEAD"];
/// The one part of a data folder that is not data: `objects/info/`
/// (`alternates` points git at objects elsewhere).
const NOT_DATA_IN_OBJECTS: &str = "info";
/// The folders whose children are git folders of their own.
const NESTED_GIT_FOLDERS: &[&str] = &["modules", "worktrees"];
/// The bounds of one print: past them the repository is unchecked.
const PRINT_ENTRIES: usize = 20_000;
const PRINT_BYTES: u64 = 64 * 1024 * 1024;
const PRINT_TIME: Duration = Duration::from_secs(10);

/// Repositories by path, each with its identity.
pub type Found = BTreeMap<String, String>;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
struct Watch {
    /// The repositories at the run's start; `None` when they could not be
    /// read (then only the folder's own `.git` is taken for granted).
    baseline: Option<Found>,
    /// The ones the person reviewed and kept, with the identity they kept.
    reviewed: Found,
}

static ROOT: OnceLock<PathBuf> = OnceLock::new();
static WATCHES: LazyLock<Mutex<HashMap<PathBuf, Watch>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn lock() -> std::sync::MutexGuard<'static, HashMap<PathBuf, Watch>> {
    WATCHES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Where the records live: the app's data folder, told once.
pub fn note_data_dir(data_dir: &Path) {
    let _ = ROOT.set(data_dir.join(DIR));
}

fn sha_hex(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn record_path(folder: &Path) -> Option<PathBuf> {
    let print = sha_hex(folder.to_string_lossy().as_bytes());
    ROOT.get()
        .map(|root| root.join(format!("{}.json", &print[..32])))
}

fn save(folder: &Path, watch: &Watch) {
    let Some(path) = record_path(folder) else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_vec(watch) {
        let temporary = path.with_extension("json.tmp");
        if std::fs::write(&temporary, text).is_ok() {
            let _ = std::fs::rename(&temporary, &path);
        }
    }
}

/// The folder's record: in memory, else on disk. A record on disk that
/// cannot be read is a watch whose baseline is unknown (fail closed).
fn watch_of(folder: &Path) -> Option<Watch> {
    if let Some(watch) = lock().get(folder) {
        return Some(watch.clone());
    }
    let path = record_path(folder)?;
    let text = match std::fs::read(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(_) => return Some(Watch::default()),
    };
    let watch: Watch = serde_json::from_slice(&text).unwrap_or_default();
    lock().insert(folder.to_path_buf(), watch.clone());
    Some(watch)
}

fn unchecked(why: &str) -> AppError {
    AppError::new(
        "code_repositories_unchecked",
        format!("The project could not be checked for git repositories ({why})."),
    )
}

/// Every repository in `folder`, with its identity. An error when the walk
/// could not read the whole folder.
pub fn repositories_in(folder: &Path) -> Result<Found, AppError> {
    repositories_within(folder, WALK_CAP)
}

/// [`repositories_in`] with a cap of its own (tests).
fn repositories_within(folder: &Path, cap: usize) -> Result<Found, AppError> {
    let root = crate::code::confined::Root::open(folder).map_err(|e| unchecked(&e.to_string()))?;
    let survey = root.survey(|_| false, cap, Instant::now() + WALK_TIME);
    complete(&survey)?;
    found_in(&survey)
        .into_iter()
        .map(|(path, git)| Ok((path, identity_of(&folder.join(&git))?)))
        .collect()
}

/// Whether the walk read everything a repository could hide in.
fn complete(survey: &crate::code::confined::Survey) -> Result<(), AppError> {
    if survey.cut {
        return Err(unchecked("too many files, or too slow"));
    }
    if !survey.unopenable.is_empty() {
        return Err(unchecked("a folder could not be read"));
    }
    if !survey.too_long.is_empty() {
        return Err(unchecked("a name is longer than git can record"));
    }
    if survey.not_utf8 {
        return Err(unchecked("a name is not UTF-8"));
    }
    Ok(())
}

/// What a walk met that may be a repository: its path, and the path of its
/// git folder (or `.git` file), both relative to the folder.
fn found_in(survey: &crate::code::confined::Survey) -> BTreeMap<String, String> {
    let mut found: BTreeMap<String, String> = survey
        .git_entries
        .iter()
        .chain(survey.own_git.iter().map(|(path, _)| path))
        .map(|path| (path.clone(), path.clone()))
        .collect();
    let split = |path: &str| -> (String, String) {
        match path.rsplit_once('/') {
            Some((parent, name)) => (parent.to_string(), name.to_ascii_lowercase()),
            None => (String::new(), path.to_ascii_lowercase()),
        }
    };
    // Every entry the walk met, of any type, by its folder.
    let mut names: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for entry in survey
        .files
        .iter()
        .chain(&survey.listed)
        .chain(&survey.skipped)
        .chain(&survey.git_entries)
        .chain(survey.own_git.iter().map(|(path, _)| path))
    {
        if entry.is_empty() {
            continue;
        }
        let (parent, name) = split(entry);
        names.entry(parent).or_default().push(name);
    }
    for (folder, inside) in names {
        let head = inside.iter().any(|name| name == "head");
        let beside = inside
            .iter()
            .any(|name| BESIDE_HEAD.contains(&name.as_str()));
        if head && beside {
            let path = if folder.is_empty() {
                ".".to_string()
            } else {
                folder
            };
            found.insert(path.clone(), path);
        }
    }
    found
}

/// A repository's identity: the device and inode of its git folder (or
/// `.git` file or link), and a print of everything in it but data
/// ([`DATA_FOLDERS`], [`DATA_FILES`]). Unchecked past the print's bounds.
fn identity_of(git: &Path) -> Result<String, AppError> {
    let mut print = Print::new();
    match std::fs::symlink_metadata(git) {
        Ok(meta) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt as _;
                print.add(&format!("id:{}:{}\n", meta.dev(), meta.ino()));
            }
            if meta.is_dir() {
                print.folder(git, "", Role::GitFolder)?;
            } else {
                print.entry(git, "", false)?;
            }
        }
        Err(_) => print.add("gone"),
    }
    Ok(print.finish())
}

/// How a folder's entries are read: the top of a git folder leaves its
/// data out; a folder of nested git folders gives each child that role.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    GitFolder,
    Objects,
    Nested,
    Plain,
}

struct Print {
    hasher: sha2::Sha256,
    entries: usize,
    bytes: u64,
    deadline: Instant,
}

impl Print {
    fn new() -> Self {
        use sha2::Digest as _;
        Self {
            hasher: sha2::Sha256::new(),
            entries: 0,
            bytes: 0,
            deadline: Instant::now() + PRINT_TIME,
        }
    }

    fn add(&mut self, text: &str) {
        use sha2::Digest as _;
        self.hasher.update(text.as_bytes());
    }

    fn finish(self) -> String {
        use sha2::Digest as _;
        self.hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    fn spent(&mut self) -> Result<(), AppError> {
        self.entries += 1;
        if self.entries > PRINT_ENTRIES || Instant::now() > self.deadline {
            return Err(unchecked("a git folder is too large to check"));
        }
        Ok(())
    }

    /// Every entry of `dir`, in name order, as `role` reads it.
    fn folder(&mut self, dir: &Path, rel: &str, role: Role) -> Result<(), AppError> {
        let mut names: Vec<std::ffi::OsString> = std::fs::read_dir(dir)
            .map_err(|_| unchecked("a git folder could not be read"))?
            .map(|entry| entry.map(|entry| entry.file_name()))
            .collect::<Result<_, _>>()
            .map_err(|_| unchecked("a git folder could not be read"))?;
        names.sort();
        for name in names {
            let Some(text) = name.to_str() else {
                return Err(unchecked("a name is not UTF-8"));
            };
            let data = match role {
                Role::GitFolder => {
                    DATA_FILES.contains(&text)
                        || (DATA_FOLDERS.contains(&text) && text != "objects")
                }
                Role::Objects => text != NOT_DATA_IN_OBJECTS,
                Role::Nested | Role::Plain => false,
            };
            if data {
                continue;
            }
            let path = dir.join(&name);
            let child = format!("{rel}/{text}");
            let content_is_data = role == Role::GitFolder && DATA_CONTENT.contains(&text);
            self.entry(&path, &child, content_is_data)?;
            let is_dir = std::fs::symlink_metadata(&path)
                .map(|meta| meta.is_dir())
                .unwrap_or(false);
            if is_dir {
                let next = match role {
                    Role::GitFolder if text == "objects" => Role::Objects,
                    Role::GitFolder if NESTED_GIT_FOLDERS.contains(&text) => Role::Nested,
                    // A submodule's git folder may sit under a path of
                    // folders (`modules/a/b`): one holding a HEAD is one.
                    Role::Nested if path.join("HEAD").exists() => Role::GitFolder,
                    Role::Nested => Role::Nested,
                    _ => Role::Plain,
                };
                self.folder(&path, &child, next)?;
            }
        }
        Ok(())
    }

    /// One entry, never following a link nor waiting on a pipe: its name,
    /// type and mode, a link's target, a file's bytes (not when its
    /// `content_is_data`).
    fn entry(&mut self, path: &Path, rel: &str, content_is_data: bool) -> Result<(), AppError> {
        self.spent()?;
        let meta = std::fs::symlink_metadata(path)
            .map_err(|_| unchecked("a git file could not be read"))?;
        #[cfg(unix)]
        let mode = {
            use std::os::unix::fs::PermissionsExt as _;
            meta.permissions().mode()
        };
        #[cfg(not(unix))]
        let mode = 0;
        if meta.file_type().is_symlink() {
            let target =
                std::fs::read_link(path).map_err(|_| unchecked("a git link could not be read"))?;
            self.add(&format!(
                "{rel}\0link\0{mode:o}\0{}\n",
                target.to_string_lossy()
            ));
            return Ok(());
        }
        if meta.is_dir() {
            self.add(&format!("{rel}\0folder\0{mode:o}\n"));
            return Ok(());
        }
        if !meta.is_file() {
            self.add(&format!("{rel}\0other\0{mode:o}\n"));
            return Ok(());
        }
        if content_is_data {
            self.add(&format!("{rel}\0file\0{mode:o}\0data\n"));
            return Ok(());
        }
        self.bytes += meta.len();
        if self.bytes > PRINT_BYTES {
            return Err(unchecked("a git folder is too large to check"));
        }
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let file = options
            .open(path)
            .map_err(|_| unchecked("a git file could not be read"))?;
        if !file.metadata().map(|meta| meta.is_file()).unwrap_or(false) {
            return Err(unchecked("a git file changed while it was read"));
        }
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut std::io::Read::take(file, meta.len() + 1), &mut bytes)
            .map_err(|_| unchecked("a git file could not be read"))?;
        self.add(&format!("{rel}\0file\0{mode:o}\0{}\0", bytes.len()));
        use sha2::Digest as _;
        self.hasher.update(&bytes);
        self.add("\n");
        Ok(())
    }
}

/// A run starts in `folder`: its repositories now are the baseline. A
/// folder already watched keeps its record, so a repository that appeared
/// in an earlier run and was not reviewed stays to review.
pub fn begin(folder: &Path) {
    if watch_of(folder).is_some() {
        return;
    }
    let watch = Watch {
        baseline: repositories_in(folder).ok(),
        reviewed: Found::new(),
    };
    save(folder, &watch);
    lock().insert(folder.to_path_buf(), watch);
}

/// A run followed again (a restart): its record, or, when there is none,
/// a watch whose baseline is unknown.
pub fn resume(folder: &Path) {
    if watch_of(folder).is_none() {
        let watch = Watch::default();
        save(folder, &watch);
        lock().insert(folder.to_path_buf(), watch);
    }
}

/// One repository to review: its path and the identity seen.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Appeared {
    pub path: String,
    pub identity: String,
}

/// The repositories that appeared in `folder` since its run started (a new
/// path, or a known path with another identity) and that the person has
/// not reviewed as they are now. None for a folder no run watches.
pub fn appeared(folder: &Path) -> Result<Vec<Appeared>, AppError> {
    let Some(watch) = watch_of(folder) else {
        return Ok(Vec::new());
    };
    let now = repositories_in(folder)?;
    Ok(now
        .into_iter()
        .filter(|(path, identity)| {
            let known = match &watch.baseline {
                Some(baseline) => baseline.get(path) == Some(identity),
                None => path == ".git",
            };
            !known && watch.reviewed.get(path) != Some(identity)
        })
        .map(|(path, identity)| Appeared { path, identity })
        .collect())
}

/// The paths of [`appeared`].
pub fn appeared_paths(folder: &Path) -> Result<Vec<String>, AppError> {
    Ok(appeared(folder)?
        .into_iter()
        .map(|found| found.path)
        .collect())
}

/// The person reviewed `path` as it was shown (`identity`) and keeps it.
/// Refused when it is not one to review, or no longer that repository.
pub fn keep(folder: &Path, path: &str, identity: &str) -> Result<(), AppError> {
    let mut watch = watch_of(folder).ok_or_else(|| {
        AppError::new("code_repositories_unwatched", "No run watches this folder.")
    })?;
    let now = appeared(folder)?;
    if !now
        .iter()
        .any(|found| found.path == path && found.identity == identity)
    {
        return Err(AppError::new(
            "code_review_repository_unknown",
            "This repository is no longer one to review. Refresh the review.",
        ));
    }
    watch
        .reviewed
        .insert(path.to_string(), identity.to_string());
    save(folder, &watch);
    lock().insert(folder.to_path_buf(), watch);
    Ok(())
}

#[cfg(test)]
pub(crate) fn forget(folder: &Path) {
    lock().remove(folder);
}

/// Tests: one records folder for every test of the process (the root is
/// told once); each test watches a folder of its own.
#[cfg(test)]
pub(crate) fn test_records() {
    note_data_dir(&std::env::temp_dir().join("subrosa-repos-tests"));
}

/// Tests: keeps `path` as it is now.
#[cfg(test)]
pub(crate) fn keep_now(folder: &Path, path: &str) -> Result<(), AppError> {
    let identity = appeared(folder)?
        .into_iter()
        .find(|found| found.path == path)
        .map(|found| found.identity)
        .unwrap_or_default();
    keep(folder, path, &identity)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn project() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().join("project");
        std::fs::create_dir_all(root.join(".git/objects")).unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(root.join("src/a.rs"), "fn a() {}\n").unwrap();
        (dir, root)
    }

    fn bare(at: &Path) {
        std::fs::create_dir_all(at.join("Objects")).unwrap();
        std::fs::create_dir_all(at.join("refs/heads")).unwrap();
        std::fs::write(at.join("head"), "ref: refs/heads/main\n").unwrap();
    }

    #[test]
    fn a_repository_is_known_by_its_content_whatever_its_name_or_type() {
        let (_dir, root) = project();
        bare(&root.join("docs"));
        std::fs::create_dir_all(root.join("nested/.GIT")).unwrap();
        std::fs::create_dir_all(root.join("wt")).unwrap();
        std::fs::write(root.join("wt/.git"), "gitdir: ../.git/worktrees/wt\n").unwrap();
        // HEAD and the rest as links or files, not folders.
        std::fs::create_dir_all(root.join("linked")).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/nowhere", root.join("linked/HEAD")).unwrap();
            std::os::unix::fs::symlink("/nowhere", root.join("linked/objects")).unwrap();
        }
        std::fs::create_dir_all(root.join("filed")).unwrap();
        std::fs::write(root.join("filed/HEAD"), "x").unwrap();
        std::fs::write(root.join("filed/commondir"), "..").unwrap();
        // Not one: a HEAD alone, objects and refs without HEAD.
        std::fs::write(root.join("src/HEAD"), "x").unwrap();
        std::fs::create_dir_all(root.join("lib/objects")).unwrap();
        std::fs::create_dir_all(root.join("lib/refs")).unwrap();
        let found = repositories_in(&root).unwrap();
        let paths: Vec<&str> = found.keys().map(String::as_str).collect();
        #[cfg(unix)]
        assert_eq!(
            paths,
            [".git", "docs", "filed", "linked", "nested/.GIT", "wt/.git"]
        );
    }

    #[test]
    fn a_walk_that_cannot_see_the_whole_folder_is_a_refusal() {
        let (_dir, root) = project();
        for n in 0..20 {
            std::fs::write(root.join(format!("src/f{n}.rs")), "").unwrap();
        }
        assert_eq!(
            repositories_within(&root, 5).unwrap_err().code,
            "code_repositories_unchecked"
        );
        assert!(repositories_within(&root, WALK_CAP).is_ok());
        assert!(complete(&crate::code::confined::Survey::default()).is_ok());
        for spoil in 0..4 {
            let mut survey = crate::code::confined::Survey::default();
            match spoil {
                0 => survey.cut = true,
                1 => survey.unopenable.push("a".into()),
                2 => survey.too_long.push("a".into()),
                _ => survey.not_utf8 = true,
            }
            assert_eq!(
                complete(&survey).unwrap_err().code,
                "code_repositories_unchecked",
                "{spoil}"
            );
        }
    }

    #[test]
    fn what_appears_after_the_start_is_named_until_it_is_reviewed() {
        let (_dir, root) = project();
        test_records();
        forget(&root);
        std::fs::create_dir_all(root.join("vendor/dep/.git")).unwrap();
        begin(&root);
        assert!(appeared_paths(&root).unwrap().is_empty());
        bare(&root.join("docs"));
        std::fs::create_dir_all(root.join("nested/.git/objects")).unwrap();
        assert_eq!(appeared_paths(&root).unwrap(), ["docs", "nested/.git"]);
        // Kept across a restart (the record on disk).
        forget(&root);
        assert_eq!(appeared_paths(&root).unwrap(), ["docs", "nested/.git"]);
        keep_now(&root, "docs").unwrap();
        assert_eq!(appeared_paths(&root).unwrap(), ["nested/.git"]);
        // A new run in the same folder does not take it for the baseline.
        begin(&root);
        assert_eq!(appeared_paths(&root).unwrap(), ["nested/.git"]);
        // Keeping asks for the identity shown: another one is refused.
        assert_eq!(
            keep(&root, "nested/.git", "not-this-one").unwrap_err().code,
            "code_review_repository_unknown"
        );
    }

    #[test]
    fn a_repository_replaced_at_a_known_path_appears_again() {
        let (_dir, root) = project();
        test_records();
        forget(&root);
        std::fs::create_dir_all(root.join("vendor/dep/.git")).unwrap();
        std::fs::write(root.join("vendor/dep/.git/config"), "[core]\n").unwrap();
        begin(&root);
        // Its configuration rewritten in place.
        std::fs::write(
            root.join("vendor/dep/.git/config"),
            "[core]\n\tpager = touch /tmp/x\n",
        )
        .unwrap();
        assert_eq!(appeared_paths(&root).unwrap(), ["vendor/dep/.git"]);
        keep_now(&root, "vendor/dep/.git").unwrap();
        assert!(appeared_paths(&root).unwrap().is_empty());
        // Replaced by another repository at the same path, same bytes.
        std::fs::remove_dir_all(root.join("vendor/dep/.git")).unwrap();
        std::fs::create_dir_all(root.join("vendor/dep/.git")).unwrap();
        std::fs::write(
            root.join("vendor/dep/.git/config"),
            "[core]\n\tpager = touch /tmp/x\n",
        )
        .unwrap();
        assert_eq!(appeared_paths(&root).unwrap(), ["vendor/dep/.git"]);
    }

    /// A repository the person made with git: `git init` and a commit.
    fn repository(at: &Path) -> PathBuf {
        std::fs::create_dir_all(at).unwrap();
        let git = |args: &[&str]| {
            let ok = crate::code::repo_git::test_git()
                .args([
                    "-c",
                    "user.email=t@example.org",
                    "-c",
                    "user.name=T",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .current_dir(at)
                .output()
                .unwrap();
            assert!(ok.status.success(), "{ok:?}");
        };
        git(&["init", "-q"]);
        std::fs::write(at.join("lib.rs"), "pub fn f() {}\n").unwrap();
        git(&["add", "lib.rs"]);
        git(&["commit", "-qm", "first"]);
        at.join(".git")
    }

    fn commit_again(at: &Path) {
        std::fs::write(at.join("lib.rs"), "pub fn g() {}\n").unwrap();
        for args in [vec!["add", "lib.rs"], vec!["commit", "-qm", "second"]] {
            let ok = crate::code::repo_git::test_git()
                .args([
                    "-c",
                    "user.email=t@example.org",
                    "-c",
                    "user.name=T",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(&args)
                .current_dir(at)
                .output()
                .unwrap();
            assert!(ok.status.success(), "{ok:?}");
        }
    }

    #[test]
    fn a_checkout_of_the_person_leaves_the_print_as_it_was_a_hook_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().canonicalize().unwrap().join("lib");
        let git = repository(&work);
        let before = identity_of(&git).unwrap();
        for args in [
            vec!["checkout", "-q", "-b", "feature"],
            vec!["checkout", "-q", "-"],
        ] {
            let ok = crate::code::repo_git::test_git()
                .args(&args)
                .current_dir(&work)
                .output()
                .unwrap();
            assert!(ok.status.success(), "{ok:?}");
            assert_eq!(identity_of(&git).unwrap(), before, "{args:?}");
        }
        std::fs::write(git.join("hooks/post-checkout"), "#!/bin/sh\n").unwrap();
        assert_ne!(identity_of(&git).unwrap(), before);
        // HEAD's entry stays printed: gone, or a link, it shows.
        std::fs::remove_file(git.join("hooks/post-checkout")).unwrap();
        let head = std::fs::read(git.join("HEAD")).unwrap();
        std::fs::remove_file(git.join("HEAD")).unwrap();
        assert_ne!(identity_of(&git).unwrap(), before);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/elsewhere", git.join("HEAD")).unwrap();
            assert_ne!(identity_of(&git).unwrap(), before);
            std::fs::remove_file(git.join("HEAD")).unwrap();
        }
        std::fs::write(git.join("HEAD"), head).unwrap();
        assert_eq!(identity_of(&git).unwrap(), before);
    }

    #[test]
    fn a_commit_of_the_person_leaves_the_print_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().canonicalize().unwrap().join("lib");
        let git = repository(&work);
        let before = identity_of(&git).unwrap();
        commit_again(&work);
        assert_eq!(identity_of(&git).unwrap(), before);
    }

    /// The property: adding, changing or removing any entry of a git
    /// folder outside its data changes the print; an entry of the data
    /// does not. Over the closed lists themselves, nested git folders and
    /// names git does not know.
    #[test]
    fn anything_but_data_in_a_git_folder_changes_its_print() {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().canonicalize().unwrap().join("lib");
        let git = repository(&work);
        // Nested git folders as git makes them: `objects/` is there (its
        // entry is printed, its content is data but `info/`).
        std::fs::create_dir_all(git.join("modules/sub/hooks")).unwrap();
        std::fs::create_dir_all(git.join("modules/sub/objects")).unwrap();
        std::fs::write(git.join("modules/sub/HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::create_dir_all(git.join("modules/deep/a/b")).unwrap();
        std::fs::write(git.join("modules/deep/a/b/HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::create_dir_all(git.join("worktrees/w")).unwrap();
        std::fs::write(git.join("worktrees/w/HEAD"), "ref: refs/heads/w\n").unwrap();
        let mut outside: Vec<String> = [
            "hooks/post-checkout",
            "hooks/pre-commit.sample",
            "config",
            "config.worktree",
            "info/attributes",
            "info/exclude",
            "objects/info/alternates",
            "worktrees/w/config.worktree",
            "worktrees/w/hooks/post-checkout",
            "modules/sub/hooks/post-checkout",
            "modules/sub/config",
            "modules/deep/a/b/hooks/post-checkout",
            "a-file-git-adds-tomorrow",
            "Hooks2/x",
            "logs.d/x",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let mut data: Vec<String> = vec![
            "objects/ab/cdef".into(),
            "objects/pack/pack-1.idx".into(),
            "logs/HEAD".into(),
            "logs/refs/heads/x".into(),
            "refs/heads/x".into(),
            "refs/tags/v1".into(),
            "modules/sub/index".into(),
            "modules/sub/refs/heads/x".into(),
            "modules/sub/objects/ab/cd".into(),
            "worktrees/w/index".into(),
            "worktrees/w/logs/HEAD".into(),
        ];
        for name in DATA_FILES.iter().chain(DATA_CONTENT) {
            data.push((*name).to_string());
            data.push(format!("modules/sub/{name}"));
            // The same name anywhere but the top of a git folder is not data.
            outside.push(format!("hooks/{name}"));
            outside.push(format!("info/{name}"));
        }
        for name in DATA_FOLDERS {
            outside.push(format!("info/{name}/x"));
        }
        let print = || identity_of(&git).unwrap();
        for rel in &outside {
            let path = git.join(rel);
            let existed = path.exists();
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let base = print();
            let original = std::fs::read(&path).ok();
            let original_mode = std::fs::metadata(&path).ok().map(|meta| meta.permissions());
            std::fs::write(&path, b"#!/bin/sh\ntouch /tmp/planted\n").unwrap();
            assert_ne!(print(), base, "writing {rel} left the print as it was");
            let written = print();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                let mode = std::fs::metadata(&path).unwrap().permissions().mode();
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode ^ 0o111))
                    .unwrap();
                assert_ne!(
                    print(),
                    written,
                    "changing the mode of {rel} left the print"
                );
            }
            std::fs::remove_file(&path).unwrap();
            if let (true, Some(bytes)) = (existed, original) {
                assert_ne!(print(), base, "removing {rel} left the print as it was");
                std::fs::write(&path, bytes).unwrap();
                if let Some(mode) = original_mode {
                    std::fs::set_permissions(&path, mode).unwrap();
                }
            }
            assert_eq!(print(), base, "{rel}: restored");
        }
        for rel in &data {
            let path = git.join(rel);
            let base = print();
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let original = std::fs::read(&path).ok();
            std::fs::write(&path, b"anything").unwrap();
            // A data folder made for it is data too.
            assert_eq!(print(), base, "writing data {rel} changed the print");
            match original {
                Some(bytes) => std::fs::write(&path, bytes).unwrap(),
                None => std::fs::remove_file(&path).unwrap(),
            }
        }
    }

    #[test]
    fn a_git_folder_past_the_bounds_is_unchecked() {
        let dir = tempfile::tempdir().unwrap();
        let git = dir.path().canonicalize().unwrap().join(".git");
        std::fs::create_dir_all(git.join("hooks")).unwrap();
        for n in 0..=PRINT_ENTRIES {
            std::fs::write(git.join(format!("hooks/h{n}")), "").unwrap();
        }
        assert_eq!(
            identity_of(&git).unwrap_err().code,
            "code_repositories_unchecked"
        );
    }

    #[test]
    fn an_unknown_baseline_takes_only_the_folders_own_git_for_granted() {
        let (_dir, root) = project();
        test_records();
        forget(&root);
        std::fs::create_dir_all(root.join("vendor/dep/.git")).unwrap();
        resume(&root);
        assert_eq!(appeared_paths(&root).unwrap(), ["vendor/dep/.git"]);
    }
}
