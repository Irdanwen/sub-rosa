//! A write outside a task's tree is seen (lot C7.7, ADR-0014 addendum).
//!
//! The jail already confines a builder to its own folder where there is one
//! (macOS, Linux); this is the second line, and the only one where there is
//! none: the app takes a snapshot of the person's tree and of every OTHER
//! tree before a turn, and the same after, through the shadow store the code
//! timeline already is (`timeline::Store`, which reads no filter and runs no
//! program). Any difference is a write that is not the turn's own. It is
//! the diff of the file system's own answer, so a link, a `..`, an absolute
//! path or another tree's folder are seen alike, whatever name the writer
//! used; [`super::layout::lands_inside`] only says where a NAME lands.
//!
//! The git folder of the person's repository has no snapshot (it is never
//! tracked): what in it runs or is read as a rule (`config`, the hooks, the
//! attributes) is hashed whole.
//!
//! What a merge of the app writes in the person's tree is not an escape:
//! [`note_merge`] records the names it changed, and a mark taken before it
//! does not count them. A change the person makes by hand in their tree
//! during a turn IS seen (the pilot looks, and the card goes on); that false
//! alarm is the price of not guessing who wrote.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use sha2::Digest as _;

use crate::code::timeline::{Store, TIMELINE_DIR};
use crate::domain::types::AppError;

/// What was seen of the tree and of the others, at a turn's start.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marks {
    /// The person's tree (the granted folder, trees left out).
    pub main: String,
    /// The print of the git folder's rules.
    pub git: String,
    /// Every other live tree, by card.
    pub others: BTreeMap<String, String>,
    /// How many merges the app had made when the marks were taken.
    pub merges: usize,
}

/// A write that is not the turn's own.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Escape {
    /// `main`, `git`, or the card whose tree it was.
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
            "git" => format!("The turn changed your repository's rules ({names})."),
            _ => format!("The turn wrote in the tree of another task ({names})."),
        }
    }
}

static MERGES: LazyLock<Mutex<Vec<BTreeSet<String>>>> = LazyLock::new(|| Mutex::new(Vec::new()));

/// The app merged: these names changed in the person's tree by its own hand.
pub fn note_merge(names: BTreeSet<String>) {
    MERGES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(names);
}

fn merged_since(count: usize) -> BTreeSet<String> {
    MERGES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .skip(count)
        .flatten()
        .cloned()
        .collect()
}

fn merges_made() -> usize {
    MERGES.lock().unwrap_or_else(PoisonError::into_inner).len()
}

fn failed(error: impl std::fmt::Display) -> AppError {
    AppError::new("code_team_watch_failed", error.to_string())
}

fn snapshot(data: &Path, folder: &Path) -> Result<(Store, String), AppError> {
    let store = Store::open(&data.join(TIMELINE_DIR), folder).map_err(|e| failed(e.message))?;
    let tree = store.snapshot().map_err(|e| failed(e.message))?;
    Ok((store, tree))
}

/// The print of what the git folder holds that is read as a rule: its
/// configuration, its hooks, its attributes. Links are hashed by their text,
/// never followed.
#[must_use]
pub fn git_print(common_dir: &Path) -> String {
    let mut hash = sha2::Sha256::new();
    for name in ["config", "info/attributes"] {
        hash.update(name.as_bytes());
        hash.update(std::fs::read(common_dir.join(name)).unwrap_or_default());
    }
    walk_print(&common_dir.join("hooks"), "hooks", &mut hash, 0);
    hash.finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn walk_print(path: &Path, label: &str, hash: &mut sha2::Sha256, depth: usize) {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    hash.update(label.as_bytes());
    if meta.file_type().is_symlink() {
        if let Ok(target) = std::fs::read_link(path) {
            hash.update(target.to_string_lossy().as_bytes());
        }
    } else if meta.is_dir() && depth < 8 {
        let mut names: Vec<_> = std::fs::read_dir(path)
            .map(|dir| dir.flatten().map(|entry| entry.file_name()).collect())
            .unwrap_or_default();
        names.sort();
        for name in names {
            walk_print(
                &path.join(&name),
                &format!("{label}/{}", name.to_string_lossy()),
                hash,
                depth + 1,
            );
        }
    } else if meta.is_file() {
        hash.update(std::fs::read(path).unwrap_or_default());
    }
}

/// The person's repository folder of `root`.
fn common_dir(root: &Path) -> PathBuf {
    root.join(".git")
}

/// Takes the marks: the person's tree, the git rules, and every tree of
/// `others` (card, folder). The turn's own tree is not marked, it writes
/// there.
pub fn take(data: &Path, root: &Path, others: &[(String, PathBuf)]) -> Result<Marks, AppError> {
    let (_, main) = snapshot(data, root)?;
    let mut marked = BTreeMap::new();
    for (task, folder) in others {
        let (_, tree) = snapshot(data, folder)?;
        marked.insert(task.clone(), tree);
    }
    Ok(Marks {
        main,
        git: git_print(&common_dir(root)),
        others: marked,
        merges: merges_made(),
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

/// What was written outside the turn's own tree since `marks`.
pub fn escapes(
    data: &Path,
    root: &Path,
    others: &[(String, PathBuf)],
    marks: &Marks,
) -> Result<Vec<Escape>, AppError> {
    let mut found = Vec::new();
    let skip = merged_since(marks.merges);
    let (store, now) = snapshot(data, root)?;
    let changed = names(&store, &marks.main, &now, &skip)?;
    if !changed.is_empty() {
        found.push(Escape {
            place: "main".into(),
            names: changed,
        });
    }
    if git_print(&common_dir(root)) != marks.git {
        found.push(Escape {
            place: "git".into(),
            names: vec![".git".into()],
        });
    }
    for (task, folder) in others {
        let Some(before) = marks.others.get(task) else {
            continue;
        };
        let (store, now) = snapshot(data, folder)?;
        let changed = names(&store, before, &now, &BTreeSet::new())?;
        if !changed.is_empty() {
            found.push(Escape {
                place: task.clone(),
                names: changed,
            });
        }
    }
    Ok(found)
}
