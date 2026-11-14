//! Git repositories that appeared in the project during a run (audit P2,
//! counter-verification, ADR-0126).
//!
//! The jail refuses a `HEAD` written in the project, but it judges a
//! rename by its two paths, never by what the folder holds: a whole
//! repository made in the cache (`nest/.git/{HEAD,objects,refs,config}`)
//! and moved into the project arrives in one step. Git then runs what its
//! `config` names (`core.pager`, `core.fsmonitor`, hooks) when the person
//! uses git there. The creation cannot be stopped by paths; the result is
//! recognized by its content, whatever path it took:
//! - an entry named `.git` in any case, folder or `gitdir:` file;
//! - a folder laid out as a bare repository, under any name: a file named
//!   `HEAD` beside folders named `objects` and `refs` (any case).
//!
//! The repositories in the folder when a run starts are its baseline,
//! kept in the app's data (`code-repositories/<folder print>.json`) so a
//! restart keeps it. Any other one found later "appeared": the review
//! shows it at the highest risk, keeping it asks once more, and the
//! person's terminal stays closed until each one is reviewed
//! (`terminal::may_open_terminal`, the one gate). A baseline that could
//! not be read counts every repository but the folder's own `.git` as
//! appeared; a walk that cannot finish is a refusal, never "none".

use std::collections::{BTreeMap, BTreeSet, HashMap};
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

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
struct Watch {
    /// The repositories at the run's start; `None` when they could not be
    /// read (then only the folder's own `.git` is taken for granted).
    baseline: Option<BTreeSet<String>>,
    /// The ones the person reviewed and kept.
    reviewed: BTreeSet<String>,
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

fn record_path(folder: &Path) -> Option<PathBuf> {
    use sha2::Digest as _;
    let print: String = sha2::Sha256::digest(folder.to_string_lossy().as_bytes())
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    ROOT.get().map(|root| root.join(format!("{print}.json")))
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

/// Every repository in `folder`, by its content (see the module). An error
/// when the walk could not see the whole folder.
pub fn repositories_in(folder: &Path) -> Result<BTreeSet<String>, AppError> {
    let unchecked = |why: &str| {
        AppError::new(
            "code_repositories_unchecked",
            format!("The project could not be checked for git repositories ({why})."),
        )
    };
    let root = crate::code::confined::Root::open(folder).map_err(|e| unchecked(&e.to_string()))?;
    let survey = root.survey(|_| false, WALK_CAP, Instant::now() + WALK_TIME);
    if survey.cut {
        return Err(unchecked("too many files, or too slow"));
    }
    if !survey.unopenable.is_empty() {
        return Err(unchecked("a folder could not be read"));
    }
    Ok(found_in(&survey))
}

/// What a walk met that git would take for a repository.
fn found_in(survey: &crate::code::confined::Survey) -> BTreeSet<String> {
    let mut found: BTreeSet<String> = survey
        .git_entries
        .iter()
        .chain(survey.own_git.iter().map(|(path, _)| path))
        .cloned()
        .collect();
    // A bare layout: by folder, which of HEAD, objects and refs it holds.
    let mut layout: BTreeMap<String, [bool; 3]> = BTreeMap::new();
    let split = |path: &str| -> (String, String) {
        match path.rsplit_once('/') {
            Some((parent, name)) => (parent.to_string(), name.to_ascii_lowercase()),
            None => (String::new(), path.to_ascii_lowercase()),
        }
    };
    for file in &survey.files {
        let (parent, name) = split(file);
        if name == "head" {
            layout.entry(parent).or_default()[0] = true;
        }
    }
    for folder in survey.listed.iter().chain(&survey.skipped) {
        if folder.is_empty() {
            continue;
        }
        let (parent, name) = split(folder);
        match name.as_str() {
            "objects" => layout.entry(parent).or_default()[1] = true,
            "refs" => layout.entry(parent).or_default()[2] = true,
            _ => {}
        }
    }
    for (folder, [head, objects, refs]) in layout {
        if head && objects && refs {
            found.insert(if folder.is_empty() {
                ".".to_string()
            } else {
                folder
            });
        }
    }
    found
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
        reviewed: BTreeSet::new(),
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

/// The repositories that appeared in `folder` since its run started and
/// that the person has not reviewed. None for a folder no run watches.
pub fn appeared(folder: &Path) -> Result<Vec<String>, AppError> {
    let Some(watch) = watch_of(folder) else {
        return Ok(Vec::new());
    };
    let now = repositories_in(folder)?;
    let own: BTreeSet<String> = [".git".to_string()].into();
    let baseline = watch.baseline.as_ref().unwrap_or(&own);
    Ok(now
        .into_iter()
        .filter(|path| !baseline.contains(path) && !watch.reviewed.contains(path))
        .collect())
}

/// The person reviewed `path` and keeps it.
pub fn keep(folder: &Path, path: &str) -> Result<(), AppError> {
    let mut watch = watch_of(folder).ok_or_else(|| {
        AppError::new("code_repositories_unwatched", "No run watches this folder.")
    })?;
    watch.reviewed.insert(path.to_string());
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
    fn a_repository_is_known_by_its_content_whatever_its_name() {
        let (_dir, root) = project();
        bare(&root.join("docs"));
        std::fs::create_dir_all(root.join("nested/.GIT")).unwrap();
        std::fs::create_dir_all(root.join("wt")).unwrap();
        std::fs::write(root.join("wt/.git"), "gitdir: ../.git/worktrees/wt\n").unwrap();
        // Not one: a HEAD alone, objects and refs without HEAD.
        std::fs::write(root.join("src/HEAD"), "x").unwrap();
        std::fs::create_dir_all(root.join("lib/objects")).unwrap();
        std::fs::create_dir_all(root.join("lib/refs")).unwrap();
        let found = repositories_in(&root).unwrap();
        let expected: BTreeSet<String> = [".git", "docs", "nested/.GIT", "wt/.git"]
            .into_iter()
            .map(String::from)
            .collect();
        assert_eq!(found, expected);
    }

    #[test]
    fn what_appears_after_the_start_is_named_until_it_is_reviewed() {
        let (_dir, root) = project();
        test_records();
        forget(&root);
        std::fs::create_dir_all(root.join("vendor/dep/.git")).unwrap();
        begin(&root);
        assert!(appeared(&root).unwrap().is_empty());
        bare(&root.join("docs"));
        std::fs::create_dir_all(root.join("nested/.git/objects")).unwrap();
        assert_eq!(appeared(&root).unwrap(), ["docs", "nested/.git"]);
        // Kept across a restart (the record on disk).
        forget(&root);
        assert_eq!(appeared(&root).unwrap(), ["docs", "nested/.git"]);
        keep(&root, "docs").unwrap();
        assert_eq!(appeared(&root).unwrap(), ["nested/.git"]);
        // A new run in the same folder does not take it for the baseline.
        begin(&root);
        assert_eq!(appeared(&root).unwrap(), ["nested/.git"]);
    }

    #[test]
    fn an_unknown_baseline_takes_only_the_folders_own_git_for_granted() {
        let (_dir, root) = project();
        test_records();
        forget(&root);
        std::fs::create_dir_all(root.join("vendor/dep/.git")).unwrap();
        resume(&root);
        assert_eq!(appeared(&root).unwrap(), ["vendor/dep/.git"]);
    }
}
