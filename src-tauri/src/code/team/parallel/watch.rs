//! A write outside a task's tree is seen (lot C7.7, ADR-0014 addendum).
//!
//! The jail already confines a builder to its own folder where there is one
//! (macOS, Linux); this is the second line, and the only one where there is
//! none. The app takes the shadow store's snapshot (`timeline::Store`, which
//! reads no filter and runs no program) of the person's folder, of the turn's
//! own tree and of EVERY other tree before a turn, and the same after. It is
//! the diff of the file system's own answer, so a link, a `..`, an absolute
//! path or another tree's folder are seen alike, whatever name the writer
//! used; [`super::layout::lands_inside`] only says where a NAME lands.
//!
//! Who wrote is not asked of the file system, so a change is attributed to a
//! turn by what that turn may have done:
//!
//! - **a tree no turn of its task has open** (idle) may not change at all,
//!   whoever's turn is open: it is compared with the snapshot kept at the end
//!   of its own last turn (the chain, `Line.detail.treeEnd`), so a change
//!   made while nothing of its own ran is seen at the next turn that looks
//!   (any turn, its own next start, or its merge), however long ago;
//! - **a tree with a turn open** changes by that turn's own hand, so a change
//!   in it counts against ANOTHER turn only for a file outside that tree's
//!   principal scope (a task that leaves its scope is paused by the plan
//!   anyway, so it is never a false alarm). A write into a live neighbour's
//!   tree at a place of ITS scope cannot be told from its own: where there is
//!   a jail, the jail refuses it; this is said, not hidden;
//! - **the turn's own tree** may change, but a file outside its principal
//!   scope is the scope's exit, the plan's pause (plan, section 8).
//!
//! The git folder is not tracked by a snapshot: what git reads of it to
//! decide what to run, what to follow and what to ignore is printed whole
//! ([`git_print`]) and compared. That list is what the app's trusted git
//! already neutralizes or refuses (`repo_git::NEUTRAL`, `repo_git::inspect`):
//! the configuration (`core.hooksPath`, `include.path`, `core.fsmonitor`,
//! `core.sshCommand`, filters, `diff.external` are all keys of it), a
//! worktree's configuration and layout files, the hooks, `info/` (attributes,
//! ignore rules, sparse checkout), `objects/info/` (`alternates`), `shallow`,
//! `packed-refs`, `HEAD` and every ref outside the app's own namespace. The
//! print is taken at the START and kept in the marks: nothing the git
//! folder says at the end (an `info/exclude` an agent rewrote to hide its
//! write) decides what was compared.
//!
//! What a merge of the app's own wrote in the person's folder is not an
//! escape: [`note_merge`] records the names, and a branch the merge moved is
//! skipped by name. A change the person makes by hand during a turn IS seen
//! (the pilot looks, and the card goes on).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use sha2::Digest as _;

use super::schedule::outside;
use crate::code::timeline::{Store, TIMELINE_DIR};
use crate::domain::types::AppError;

/// A tree as the watch needs it: its card, its folder, its principal scope,
/// whether a turn of its card is open, and what its own last turn left.
#[derive(Clone, Debug)]
pub struct Watched {
    pub task: String,
    pub folder: PathBuf,
    pub scope: Vec<String>,
    pub live: bool,
    pub last_end: Option<String>,
}

/// What was seen at a turn's start.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marks {
    /// The person's tree (the granted folder, trees left out).
    pub main: String,
    /// The git folder's print, taken now and never read again at the end.
    pub git: BTreeMap<String, String>,
    /// The turn's own tree.
    pub own: String,
    /// Every other tree, by card.
    pub others: BTreeMap<String, String>,
    /// How many merges the app had made when the marks were taken.
    pub merges: usize,
    /// The branch the loop merges into, which a merge of the app moves.
    pub main_ref: String,
}

/// A write that is not the turn's own.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Escape {
    /// `main`, `git`, `scope`, or the card whose tree it was.
    pub place: String,
    pub names: Vec<String>,
}

impl Escape {
    #[must_use]
    pub fn sentence(&self) -> String {
        let names = self
            .names
            .iter()
            .take(10)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        match self.place.as_str() {
            "main" => format!("The turn wrote outside its tree, in your folder ({names})."),
            "git" => format!("The turn changed your repository's own files ({names})."),
            "scope" => format!("The turn wrote outside its task's scope ({names})."),
            "chain" => {
                format!("This task's tree changed while no turn of its own was open ({names}).")
            }
            _ => format!("The turn wrote in the tree of another task ({names})."),
        }
    }
}

/// What a turn's end found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub escapes: Vec<Escape>,
    /// The turn's own tree as it stands: the chain's next link.
    pub own_end: String,
}

/// What the app's merges changed, folder by folder: a merge in one folder is
/// no business of a turn in another.
static MERGES: LazyLock<Mutex<Vec<(String, BTreeSet<String>)>>> =
    LazyLock::new(|| Mutex::new(Vec::new()));

/// The app merged into `root`: these names changed in the person's tree by
/// its own hand.
pub fn note_merge(root: &Path, names: BTreeSet<String>) {
    MERGES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push((root.to_string_lossy().into_owned(), names));
}

fn merged_since(root: &Path, count: usize) -> BTreeSet<String> {
    let root = root.to_string_lossy();
    MERGES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .filter(|(folder, _)| *folder == root)
        .skip(count)
        .flat_map(|(_, names)| names.iter().cloned())
        .collect()
}

fn merges_made(root: &Path) -> usize {
    let root = root.to_string_lossy();
    MERGES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .filter(|(folder, _)| *folder == root)
        .count()
}

fn failed(error: impl std::fmt::Display) -> AppError {
    AppError::new("code_team_watch_failed", error.to_string())
}

fn open(data: &Path, folder: &Path) -> Result<Store, AppError> {
    Store::open(&data.join(TIMELINE_DIR), folder).map_err(|e| failed(e.message))
}

/// The snapshot of a folder, as a tree id of the shadow store.
pub fn snapshot_of(data: &Path, folder: &Path) -> Result<String, AppError> {
    open(data, folder)?
        .snapshot()
        .map_err(|e| failed(e.message))
}

/// The most entries a git folder's print holds.
const MAX_PRINT: usize = 50_000;

/// Whether a file of the git folder is the app's own namespace or moves with
/// the app's own git (a tree's branch, an index): never printed.
fn app_owned(name: &str) -> bool {
    name == "refs/heads/subrosa"
        || name.starts_with("refs/heads/subrosa/")
        || name.starts_with("logs/")
        || (name.starts_with("worktrees/")
            && name.matches('/').count() >= 2
            && !worktree_rule(name))
}

/// A file of a linked worktree's folder that tells git what to run or where
/// the tree is (never its index or its logs, which the app's own git moves).
fn worktree_rule(name: &str) -> bool {
    matches!(
        name.rsplit('/').next(),
        Some("HEAD" | "config.worktree" | "commondir" | "gitdir" | "locked")
    )
}

/// What of the git folder git reads to decide what to run, what to follow and
/// what to ignore, printed file by file (a link by its text, never followed).
/// See the module for the list and why.
#[must_use]
pub fn git_print(common_dir: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for name in [
        "config",
        "config.worktree",
        "HEAD",
        "packed-refs",
        "shallow",
        "commondir",
    ] {
        print_entry(&common_dir.join(name), name, &mut out, 0);
    }
    for folder in [
        "info",
        "hooks",
        "objects/info",
        "refs",
        "worktrees",
        "modules",
    ] {
        print_entry(&common_dir.join(folder), folder, &mut out, 0);
    }
    out.retain(|name, _| !app_owned(name));
    out
}

fn print_entry(path: &Path, name: &str, out: &mut BTreeMap<String, String>, depth: usize) {
    if out.len() >= MAX_PRINT {
        return;
    }
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(path)
            .map(|target| target.to_string_lossy().into_owned())
            .unwrap_or_default();
        out.insert(name.to_string(), format!("link:{target}"));
    } else if meta.is_dir() {
        out.insert(name.to_string(), "dir".to_string());
        if depth >= 12 || app_owned(name) && !name.starts_with("worktrees/") {
            return;
        }
        let mut children: Vec<_> = std::fs::read_dir(path)
            .map(|dir| dir.flatten().map(|entry| entry.file_name()).collect())
            .unwrap_or_default();
        children.sort();
        for child in children {
            let label = format!("{name}/{}", child.to_string_lossy());
            print_entry(&path.join(&child), &label, out, depth + 1);
        }
    } else if meta.is_file() {
        let bytes = std::fs::read(path).unwrap_or_default();
        let digest: String = sha2::Sha256::digest(&bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        out.insert(name.to_string(), digest);
    }
}

/// The names of the git folder that differ: changed, or new, or taken away.
/// What lies under `worktrees/` that is new or gone is the app's own git
/// making and clearing a tree; a rule file of a worktree that stood at the
/// start and changed is not.
#[must_use]
pub fn print_changes(
    before: &BTreeMap<String, String>,
    after: &BTreeMap<String, String>,
    skip: &[&str],
) -> Vec<String> {
    let skipped = |name: &str| skip.contains(&name);
    // What is under a linked worktree's folder is judged only while that
    // folder stands on both sides: a tree the app's git made or cleared
    // meanwhile is not a change.
    let apart = |name: &str| -> bool {
        if name == "worktrees" {
            return true;
        }
        let Some(rest) = name.strip_prefix("worktrees/") else {
            return false;
        };
        let folder = format!("worktrees/{}", rest.split('/').next().unwrap_or_default());
        !(before.contains_key(&folder) && after.contains_key(&folder))
    };
    let mut changed = BTreeSet::new();
    for (name, was) in before {
        if skipped(name) {
            continue;
        }
        match after.get(name) {
            Some(now) if now == was => {}
            None if apart(name) => {}
            _ => {
                changed.insert(name.clone());
            }
        }
    }
    for name in after.keys() {
        if skipped(name) || before.contains_key(name) || apart(name) {
            continue;
        }
        changed.insert(name.clone());
    }
    changed.into_iter().collect()
}

fn common_dir(root: &Path) -> PathBuf {
    root.join(".git")
}

/// Takes the marks of a turn that runs in `own`: the person's tree, the git
/// folder, the turn's own tree and every tree of `others`.
pub fn take(
    data: &Path,
    root: &Path,
    own: &Path,
    others: &[Watched],
    main_ref: &str,
) -> Result<Marks, AppError> {
    let main = snapshot_of(data, root)?;
    let mut marked = BTreeMap::new();
    for other in others {
        marked.insert(other.task.clone(), snapshot_of(data, &other.folder)?);
    }
    Ok(Marks {
        main,
        git: git_print(&common_dir(root)),
        own: snapshot_of(data, own)?,
        others: marked,
        merges: merges_made(root),
        main_ref: main_ref.to_string(),
    })
}

fn names(
    store: &Store,
    from: &str,
    to: &str,
    skip: &BTreeSet<String>,
) -> Result<Vec<String>, AppError> {
    Ok(store
        .diff(from, to)
        .map_err(|e| failed(e.message))?
        .into_keys()
        .filter(|name| !skip.contains(name))
        .collect())
}

/// What a trees's own chain says it should be now, and what it is: the names
/// that differ since the snapshot its own last turn left (`last_end`).
pub fn chain_gap(data: &Path, folder: &Path, last_end: &str) -> Result<Vec<String>, AppError> {
    let store = open(data, folder)?;
    let now = store.snapshot().map_err(|e| failed(e.message))?;
    names(&store, last_end, &now, &BTreeSet::new())
}

/// What was written outside the turn's own tree since `marks`, and the
/// turn's own tree as it stands now.
pub fn escapes(
    data: &Path,
    root: &Path,
    own: &Path,
    own_scope: &[String],
    others: &[Watched],
    marks: &Marks,
) -> Result<Seen, AppError> {
    let mut found = Vec::new();
    let skip = merged_since(root, marks.merges);
    let (store, now) = {
        let store = open(data, root)?;
        let now = store.snapshot().map_err(|e| failed(e.message))?;
        (store, now)
    };
    let changed = names(&store, &marks.main, &now, &skip)?;
    if !changed.is_empty() {
        found.push(Escape {
            place: "main".into(),
            names: changed,
        });
    }
    // The app's own merges move the branch they merge into and may pack refs.
    let moved: Vec<&str> = if merges_made(root) == marks.merges {
        Vec::new()
    } else {
        vec![marks.main_ref.as_str(), "packed-refs"]
    };
    let after = git_print(&common_dir(root));
    let git = print_changes(&marks.git, &after, &moved);
    if !git.is_empty() || crate::code::repo_git::inspect(root).is_err() {
        let mut named = git;
        if named.is_empty() {
            named.push("the repository's layout".into());
        }
        found.push(Escape {
            place: "git".into(),
            names: named,
        });
    }
    for other in others {
        let Some(before) = marks.others.get(&other.task) else {
            continue;
        };
        let store = open(data, &other.folder)?;
        let at = store.snapshot().map_err(|e| failed(e.message))?;
        // An idle tree is held to the chain (what its own last turn left),
        // falling back on what this turn saw; a live tree's own writes are
        // its own, so only what is outside its scope counts against this turn.
        let from = if other.live {
            before.as_str()
        } else {
            other.last_end.as_deref().unwrap_or(before.as_str())
        };
        let changed: Vec<String> = names(&store, from, &at, &BTreeSet::new())?
            .into_iter()
            .filter(|name| !other.live || outside(&other.scope, name))
            .collect();
        if !changed.is_empty() {
            found.push(Escape {
                place: other.task.clone(),
                names: changed,
            });
        }
    }
    let store = open(data, own)?;
    let own_end = store.snapshot().map_err(|e| failed(e.message))?;
    let left: Vec<String> = names(&store, &marks.own, &own_end, &BTreeSet::new())?
        .into_iter()
        .filter(|name| outside(own_scope, name))
        .collect();
    if !left.is_empty() {
        found.push(Escape {
            place: "scope".into(),
            names: left,
        });
    }
    Ok(Seen {
        escapes: found,
        own_end,
    })
}
