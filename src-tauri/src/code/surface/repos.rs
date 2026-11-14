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
//! device and inode of its git folder (or `.git` file) and a print of its
//! `config`, `HEAD`, `commondir` and `gitdir`. The repositories in the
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
/// The files whose bytes enter a repository's identity.
const PRINTED: &[&str] = &["config", "HEAD", "commondir", "gitdir"];
/// How much of each of them is read.
const PRINT_BYTES: u64 = 256 * 1024;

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
    Ok(found_in(&survey)
        .into_iter()
        .map(|(path, git)| {
            let identity = identity_of(&folder.join(&git));
            (path, identity)
        })
        .collect())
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
/// `.git` file or link), and a print of what git reads first there.
fn identity_of(git: &Path) -> String {
    let mut printed = String::new();
    match std::fs::symlink_metadata(git) {
        Ok(meta) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt as _;
                printed.push_str(&format!("{}:{}:", meta.dev(), meta.ino()));
            }
            if meta.is_dir() {
                for name in PRINTED {
                    printed.push_str(name);
                    printed.push('=');
                    printed.push_str(&print_of_entry(&git.join(name)));
                    printed.push(';');
                }
            } else {
                printed.push_str(&print_of_entry(git));
            }
        }
        Err(_) => printed.push_str("gone"),
    }
    sha_hex(printed.as_bytes())
}

/// The print of one entry, never following a link nor waiting on a pipe:
/// a file's bytes (up to [`PRINT_BYTES`]), a link's target, or its type.
fn print_of_entry(path: &Path) -> String {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return "absent".to_string();
    };
    if meta.file_type().is_symlink() {
        return match std::fs::read_link(path) {
            Ok(target) => format!("link:{}", sha_hex(target.to_string_lossy().as_bytes())),
            Err(_) => "link:unread".to_string(),
        };
    }
    if !meta.is_file() {
        return if meta.is_dir() { "folder" } else { "other" }.to_string();
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let Ok(file) = options.open(path) else {
        return "file:unread".to_string();
    };
    if !file.metadata().map(|meta| meta.is_file()).unwrap_or(false) {
        return "other".to_string();
    }
    let mut bytes = Vec::new();
    if std::io::Read::read_to_end(&mut std::io::Read::take(file, PRINT_BYTES), &mut bytes).is_err()
    {
        return "file:unread".to_string();
    }
    format!("file:{}", sha_hex(&bytes))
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
