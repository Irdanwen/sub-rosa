//! The person's git folder, known by what it IS and watched for what git
//! runs (ADR-0124, addendum "the person's git folder is an identity taken
//! once, and what git runs is watched").
//!
//! Its device and inode (and those of its `gitdir:` file, in a linked
//! worktree) are read once, when the store is opened for a run, and kept
//! with the run's frozen rules: never read again through the path `.git`,
//! which the agent can point at a folder of its own. The walk then knows
//! that folder wherever it stands and under any name (`Survey::own_git`):
//! never recorded, never gone into, named when it is not at its place, and
//! a rewind refuses while it is away and never writes through it
//! (`Root::fenced`). Any other entry git takes for `.git` is `InsideGit`.
//!
//! What git runs or reads as rules (`hooks/`, `config`, `info/`,
//! `commondir`, in the person's git folder, its common folder and each
//! known nested repository's) is printed at every snapshot from `lstat`
//! alone (kind, size, inode, change time, which only the kernel sets): a
//! change makes the step uncertain and names the path, before the person's
//! next `git`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::frozen::{LeftOut, LeftOutWhy};
use super::Store;

/// The person's git folder, by device and inode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GitIdentity {
    /// The `.git` entry at the top of the repository (a folder, or a
    /// `gitdir:` file).
    pub entry: (u64, u64),
    /// The git folder it is, or leads to.
    pub dir: (u64, u64),
    /// Whether that entry was the folder's own `.git` (the folder is the top
    /// of the repository) when it was read.
    pub at_top: bool,
}

impl GitIdentity {
    /// The identities the walk and the writes know it by.
    #[must_use]
    pub fn marks(&self) -> Vec<(u64, u64)> {
        if self.entry == self.dir {
            vec![self.entry]
        } else {
            vec![self.entry, self.dir]
        }
    }

    /// One line of a run's frozen record.
    pub(super) fn encode(&self) -> String {
        format!(
            "{} {} {} {} {}",
            self.entry.0,
            self.entry.1,
            self.dir.0,
            self.dir.1,
            u8::from(self.at_top)
        )
    }

    pub(super) fn decode(text: &str) -> Option<Self> {
        let parts: Vec<u64> = text
            .split(' ')
            .map(str::parse)
            .collect::<Result<_, _>>()
            .ok()?;
        match parts.as_slice() {
            [a, b, c, d, top] if *top <= 1 => Some(Self {
                entry: (*a, *b),
                dir: (*c, *d),
                at_top: *top == 1,
            }),
            _ => None,
        }
    }
}

/// The identity of the repository's git folder now (when a store is
/// opened for a run: never again afterwards).
#[cfg(unix)]
pub(super) fn identity_of(
    folder: &Path,
    repo: &crate::code::repo_git::Location,
) -> Option<GitIdentity> {
    use std::os::unix::fs::MetadataExt as _;
    let entry = std::fs::symlink_metadata(repo.toplevel.join(".git")).ok()?;
    let dir = std::fs::symlink_metadata(&repo.git_dir).ok()?;
    if entry.file_type().is_symlink() || !dir.is_dir() {
        return None;
    }
    Some(GitIdentity {
        entry: (entry.dev(), entry.ino()),
        dir: (dir.dev(), dir.ino()),
        at_top: repo.toplevel == folder,
    })
}

#[cfg(not(unix))]
pub(super) fn identity_of(
    _folder: &Path,
    _repo: &crate::code::repo_git::Location,
) -> Option<GitIdentity> {
    None
}

/// What git runs or reads as rules, printed: a label (a path in the folder,
/// or an absolute one outside it) to what `lstat` says of it.
pub type GitPrint = BTreeMap<String, String>;

/// How many entries a print reads at most. Past it, the folder that holds
/// more is printed as changed at every snapshot: an agent cannot hide a hook
/// behind thousands of files.
pub const PRINT_CAP: usize = 2_000;

/// The value a printed git folder itself has (its root label), so a folder
/// that appears or goes is named once, not once per hook it holds.
const ROOT: &str = "dir:";

/// The labels whose print differs between two snapshots. A git folder that
/// appears (a nested repository found since) or goes is named by itself
/// alone.
#[must_use]
pub fn changed(before: &GitPrint, now: &GitPrint) -> Vec<String> {
    // The roots only one side has.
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

/// The top entries of a git folder that are printed (and gone into, for the
/// folders).
const PRINTED: [&str; 5] = ["hooks", "info", "config", "config.worktree", "commondir"];

fn nanos(time: Option<std::time::SystemTime>) -> u128 {
    time.and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_nanos())
}

impl Store {
    /// Takes the identity of the git folder kept with `run`'s frozen rules
    /// (taken when the run opened), rather than the one this store read
    /// when it was opened: a run taken up again, or rewound by another
    /// process, never reads it again through `.git`.
    pub fn for_run(mut self, run_id: &str) -> Self {
        if let Some(git) = self
            .frozen(&super::super::frozen_key(run_id))
            .and_then(|frozen| frozen.git)
        {
            self.git = Some(git);
        }
        self
    }

    /// The person's git folder this store knows (see the module).
    #[must_use]
    pub fn git_identity(&self) -> Option<GitIdentity> {
        self.git
    }

    /// The folder held open for a write, refusing any way through the
    /// person's git folder, wherever it stands now.
    pub(crate) fn fenced_root(&self) -> std::io::Result<crate::code::confined::Root> {
        let root = crate::code::confined::Root::open(&self.folder)?;
        Ok(match self.git {
            Some(git) => root.fenced(&git.marks()),
            None => root,
        })
    }

    /// The person's git folder where the walk met it under another name or
    /// in another place, and at `.git` when it is not at its place (moved,
    /// or replaced): named `GitMoved`, never recorded.
    pub(super) fn git_moved(
        &self,
        survey: &crate::code::confined::Survey,
        nested: &BTreeSet<String>,
    ) -> Vec<LeftOut> {
        let Some(git) = self.git else {
            return Vec::new();
        };
        let marks = git.marks();
        let mut moved: Vec<String> = survey
            .own_git
            .iter()
            .filter(|name| !(git.at_top && *name == ".git"))
            .cloned()
            .collect();
        // A nested repository is never walked into: its `.git` is looked up.
        if let Ok(root) = crate::code::confined::Root::open(&self.folder) {
            for repository in nested {
                let name = format!("{repository}/.git");
                if root
                    .identity(&name)
                    .is_some_and(|found| marks.contains(&found))
                {
                    moved.push(name);
                }
            }
        }
        let in_place = !git.at_top || survey.own_git.iter().any(|name| name == ".git");
        if !in_place && moved.is_empty() {
            moved.push(".git".to_string());
        }
        moved
            .into_iter()
            .map(|path| LeftOut {
                path,
                why: LeftOutWhy::GitMoved,
            })
            .collect()
    }

    /// The print of what git runs or reads as rules (see the module): the
    /// repository's git folder and its common folder, and each nested
    /// repository's `.git`.
    pub(crate) fn git_print(&self, nested: &BTreeSet<String>) -> GitPrint {
        let mut dirs: Vec<PathBuf> = Vec::new();
        if let Some(repo) = &self.repo {
            dirs.push(repo.git_dir.clone());
            if repo.common_dir != repo.git_dir {
                dirs.push(repo.common_dir.clone());
            }
        }
        dirs.extend(
            nested
                .iter()
                .map(|name| self.folder.join(name).join(".git")),
        );
        let mut print = GitPrint::new();
        let mut budget = PRINT_CAP;
        for dir in dirs {
            let label = match dir.strip_prefix(&self.folder) {
                Ok(inside) => inside.to_string_lossy().into_owned(),
                Err(_) => dir.to_string_lossy().into_owned(),
            };
            print_dir(&mut print, &label, &dir, &mut budget);
        }
        print
    }
}

/// Prints one git folder into `print` (see [`Store::git_print`]).
fn print_dir(print: &mut GitPrint, label: &str, dir: &Path, budget: &mut usize) {
    use crate::code::confined::{Root, Visit};
    // The entry itself: a folder swapped, a `gitdir:` file rewritten.
    let own = match std::fs::symlink_metadata(dir) {
        Ok(meta) => format!("{ROOT}{}", entry_print(&meta)),
        Err(_) => format!("{ROOT}missing"),
    };
    print.insert(label.to_string(), own);
    let Ok(root) = Root::open(dir) else {
        return;
    };
    let mut cut = false;
    let walked = root.visit(|found| {
        let top = found.name.split('/').next().unwrap_or(&found.name);
        if !PRINTED.contains(&top) {
            return Visit::Skip;
        }
        if *budget == 0 {
            cut = true;
            return Visit::Stop;
        }
        *budget -= 1;
        print.insert(
            format!("{label}/{}", found.name),
            format!(
                "{:?}:{}:{}:{}:{}",
                found.kind,
                found.size,
                found.inode,
                nanos(found.status_changed),
                nanos(found.modified)
            ),
        );
        Visit::Descend
    });
    // Past the cap, or a folder that could not be read whole: printed as
    // changed every time, never as the same.
    if cut || walked.is_err() {
        print.insert(
            format!("{label}/"),
            format!("unread:{}", uuid::Uuid::new_v4().simple()),
        );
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
