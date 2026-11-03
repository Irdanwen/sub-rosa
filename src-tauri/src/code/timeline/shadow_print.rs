//! What git runs or reads as rules, printed at every snapshot (ADR-0124,
//! addenda "what git runs is watched" and "an identity kept by folder").
//!
//! Every git folder git resolves for the folder is printed: the person's
//! git folder and its common folder, each nested repository's (a `.git`
//! folder, or the folder a `gitdir:` file leads to while it stays in the
//! repository), and under each of them `modules/*` (submodules, nested to
//! any depth) and `worktrees/*`. In each: `hooks/`, `info/`, `config`,
//! `config.worktree`, `commondir` and `objects/info/` (`alternates`). Each
//! entry from `lstat` alone (kind, size, inode, change time, which only the
//! kernel sets). No git is run: a nested repository is the agent's to
//! configure, and the app reads its `gitdir:` itself.
//!
//! A change makes the steps open then uncertain, with one reason per git
//! folder changed and the changed paths, at most [`DETAIL_CAP`] of each,
//! in the step's left-out list.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::Store;
use crate::code::confined::{Found, Kind, ReadRoot, Visit};

/// Labels (a path in the folder, or an absolute one outside it) to what
/// `lstat` says of each.
pub type GitPrint = BTreeMap<String, String>;

/// How many entries a print reads at most. Past it, the git folder being
/// read is printed as changed at every snapshot: a hook cannot be hidden
/// behind thousands of files.
pub const PRINT_CAP: usize = 2_000;

/// How many changed paths of one git folder a step names.
pub const DETAIL_CAP: usize = 50;

/// How deep submodules and worktrees are followed.
const DEPTH_CAP: usize = 16;

/// The value a printed git folder itself has (its root label).
const ROOT: &str = "dir:";

/// The labels whose print differs between two snapshots. A git folder that
/// appears (a nested repository found since) or goes is named by itself
/// alone.
#[must_use]
pub fn changed(before: &GitPrint, now: &GitPrint) -> Vec<String> {
    let lone: Vec<String> = now
        .iter()
        .filter(|(label, value)| value.starts_with(ROOT) && !before.contains_key(*label))
        .chain(
            before
                .iter()
                .filter(|(label, value)| value.starts_with(ROOT) && !now.contains_key(*label)),
        )
        .map(|(label, _)| format!("{label}/"))
        .collect();
    let inside_lone = |label: &str| lone.iter().any(|root| label.starts_with(root.as_str()));
    let mut labels: BTreeSet<&String> = BTreeSet::new();
    for (label, value) in now {
        if before.get(label) != Some(value) && !inside_lone(label) {
            labels.insert(label);
        }
    }
    for label in before.keys() {
        if !now.contains_key(label) && !inside_lone(label) {
            labels.insert(label);
        }
    }
    labels.into_iter().cloned().collect()
}

/// [`changed`], grouped by the git folder each label is in (its root
/// label): one entry per git folder changed, at most [`DETAIL_CAP`] paths
/// each, with how many there were.
#[must_use]
pub fn grouped(before: &GitPrint, now: &GitPrint) -> BTreeMap<String, (Vec<String>, usize)> {
    let roots: BTreeSet<&String> = now
        .iter()
        .chain(before.iter())
        .filter(|(_, value)| value.starts_with(ROOT))
        .map(|(label, _)| label)
        .collect();
    let mut groups: BTreeMap<String, (Vec<String>, usize)> = BTreeMap::new();
    for label in changed(before, now) {
        let root = roots
            .iter()
            .filter(|root| label == ***root || label.starts_with(&format!("{root}/")))
            .max_by_key(|root| root.len())
            .map_or_else(|| label.clone(), |root| (*root).clone());
        let group = groups.entry(root).or_default();
        group.1 += 1;
        if group.0.len() < DETAIL_CAP {
            group.0.push(label);
        }
    }
    groups
}

fn nanos(time: Option<std::time::SystemTime>) -> u128 {
    time.and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_nanos())
}

fn value_of(found: &Found) -> String {
    format!(
        "{:?}:{}:{}:{}:{}",
        found.kind,
        found.size,
        found.inode,
        nanos(found.status_changed),
        nanos(found.modified)
    )
}

/// One printing pass, within [`PRINT_CAP`] entries.
struct Printer {
    print: GitPrint,
    budget: usize,
}

impl Printer {
    fn record(&mut self, label: String, value: String) -> bool {
        if self.budget == 0 {
            return false;
        }
        self.budget -= 1;
        self.print.insert(label, value);
        true
    }

    /// Printed as changed every time, never as the same: a git folder past
    /// the cap, or one not read whole.
    fn unread(&mut self, label: &str) {
        self.print.insert(
            format!("{label}/"),
            format!("unread:{}", uuid::Uuid::new_v4().simple()),
        );
    }

    /// The entries directly in `root`, with what `lstat` says of each.
    fn listing(root: &ReadRoot) -> std::io::Result<Vec<(String, Kind, String)>> {
        let mut here = Vec::new();
        root.visit(|found| {
            here.push((found.name.clone(), found.kind, value_of(found)));
            Visit::Skip
        })?;
        Ok(here)
    }

    /// Everything under `root`, recorded under `label`. False when cut.
    fn all(&mut self, root: &ReadRoot, label: &str) -> bool {
        let mut whole = true;
        let walked = root.visit(|found| {
            if self.record(format!("{label}/{}", found.name), value_of(found)) {
                Visit::Descend
            } else {
                whole = false;
                Visit::Stop
            }
        });
        whole && walked.is_ok()
    }

    /// One git folder held open (see the module).
    fn git_folder(&mut self, root: &ReadRoot, label: &str, depth: usize) {
        let Ok(here) = Self::listing(root) else {
            self.unread(label);
            return;
        };
        let mut whole = true;
        for (name, kind, value) in here {
            let at = format!("{label}/{name}");
            let folder = || {
                (kind == Kind::Folder)
                    .then(|| root.folder(&name).ok().flatten())
                    .flatten()
            };
            match name.as_str() {
                "config" | "config.worktree" | "commondir" => {
                    whole &= self.record(at, value);
                }
                "hooks" | "info" => {
                    whole &= self.record(at.clone(), value);
                    if let Some(inside) = folder() {
                        whole &= self.all(&inside, &at);
                    }
                }
                "objects" => {
                    if let Some(info) =
                        folder().and_then(|objects| objects.folder("info").ok().flatten())
                    {
                        whole &= self.record(format!("{at}/info"), String::new());
                        whole &= self.all(&info, &format!("{at}/info"));
                    }
                }
                "modules" if depth < DEPTH_CAP => {
                    if let Some(inside) = folder() {
                        self.modules(&inside, &at, depth + 1);
                    }
                }
                "worktrees" if depth < DEPTH_CAP => {
                    if let Some(inside) = folder() {
                        if let Ok(trees) = Self::listing(&inside) {
                            for (tree, kind, value) in trees {
                                let Some(one) = (kind == Kind::Folder)
                                    .then(|| inside.folder(&tree).ok().flatten())
                                    .flatten()
                                else {
                                    continue;
                                };
                                let tree_label = format!("{at}/{tree}");
                                self.print
                                    .insert(tree_label.clone(), format!("{ROOT}{value}"));
                                self.git_folder(&one, &tree_label, depth + 1);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        if !whole {
            self.unread(label);
        }
    }

    /// `modules/`: a folder holding `HEAD` is a submodule's git folder,
    /// printed as one; any other is part of a submodule's name.
    fn modules(&mut self, root: &ReadRoot, label: &str, depth: usize) {
        let Ok(here) = Self::listing(root) else {
            self.unread(label);
            return;
        };
        for (name, kind, value) in here {
            if kind != Kind::Folder {
                continue;
            }
            let Some(inside) = root.folder(&name).ok().flatten() else {
                continue;
            };
            let at = format!("{label}/{name}");
            if matches!(inside.kind("HEAD"), Ok(Kind::File)) {
                self.print.insert(at.clone(), format!("{ROOT}{value}"));
                self.git_folder(&inside, &at, depth);
            } else if depth < DEPTH_CAP {
                self.modules(&inside, &at, depth + 1);
            }
        }
    }
}

#[cfg(unix)]
fn entry_print(meta: &std::fs::Metadata) -> String {
    use std::os::unix::fs::MetadataExt as _;
    format!(
        "{}:{}:{}:{}:{}",
        meta.mode(),
        meta.ino(),
        meta.size(),
        meta.ctime(),
        meta.ctime_nsec()
    )
}

#[cfg(not(unix))]
fn entry_print(meta: &std::fs::Metadata) -> String {
    format!("{}:{:?}", meta.len(), meta.modified().ok())
}

impl Store {
    /// The git folders printed (see the module): `(label, path)`.
    fn printed_git_folders(&self, nested: &BTreeSet<String>) -> Vec<(String, PathBuf)> {
        let mut dirs: Vec<PathBuf> = Vec::new();
        let mut entries: Vec<PathBuf> = Vec::new();
        if let Some(repo) = &self.repo {
            dirs.push(repo.git_dir.clone());
            dirs.push(repo.common_dir.clone());
        }
        // Where a `gitdir:` may lead: inside the person's repository, or
        // inside the folder.
        let within = |path: &Path| {
            path.starts_with(&self.folder)
                || self
                    .repo
                    .as_ref()
                    .is_some_and(|repo| path.starts_with(&repo.toplevel))
        };
        let root = ReadRoot::open(&self.folder).ok();
        for repository in nested {
            let entry = format!("{repository}/.git");
            match root.as_ref().map(|root| root.kind(&entry)) {
                Some(Ok(Kind::Folder)) => dirs.push(self.folder.join(&entry)),
                Some(Ok(Kind::File)) => {
                    // The entry itself (rewritten to lead elsewhere), and
                    // the folder it leads to.
                    entries.push(self.folder.join(&entry));
                    let target = root
                        .as_ref()
                        .and_then(|root| root.read(&entry, 4096))
                        .and_then(|bytes| String::from_utf8(bytes).ok())
                        .and_then(|text| {
                            Some(
                                text.lines()
                                    .next()?
                                    .strip_prefix("gitdir:")?
                                    .trim()
                                    .to_string(),
                            )
                        })
                        .map(|named| self.folder.join(repository).join(named))
                        .and_then(|path| std::fs::canonicalize(path).ok())
                        .filter(|path| within(path));
                    dirs.extend(target);
                }
                _ => {}
            }
        }
        let label_of = |path: &Path| match path.strip_prefix(&self.folder) {
            Ok(inside) => inside.to_string_lossy().into_owned(),
            Err(_) => path.to_string_lossy().into_owned(),
        };
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for path in entries {
            out.push((label_of(&path), path));
        }
        for dir in dirs {
            let key = std::fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
            if seen.insert(key) {
                out.push((label_of(&dir), dir));
            }
        }
        out
    }

    /// The print of what git runs or reads as rules (see the module).
    pub(crate) fn git_print(&self, nested: &BTreeSet<String>) -> GitPrint {
        let mut printer = Printer {
            print: GitPrint::new(),
            budget: PRINT_CAP,
        };
        for (label, path) in self.printed_git_folders(nested) {
            let own = match std::fs::symlink_metadata(&path) {
                Ok(meta) => format!("{ROOT}{}", entry_print(&meta)),
                Err(_) => format!("{ROOT}missing"),
            };
            let is_dir = std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir());
            printer.print.insert(label.clone(), own);
            if !is_dir {
                continue;
            }
            match ReadRoot::open(&path) {
                Ok(root) => printer.git_folder(&root, &label, 0),
                Err(_) => printer.unread(&label),
            }
        }
        printer.print
    }
}
