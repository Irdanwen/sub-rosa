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

/// How many entries a print reads at most: every entry listed, every
/// folder opened, every git folder printed counts. Past it, or past the
/// snapshot's deadline, the reading stops and the print is cut: one
/// reason, uncertain ([`grouped`]).
pub const PRINT_CAP: usize = 2_000;

/// How many changed paths of one git folder a step names.
pub const DETAIL_CAP: usize = 50;

/// How deep submodules and worktrees are followed.
const DEPTH_CAP: usize = 16;

/// The value a printed git folder itself has (its root label).
const ROOT: &str = "dir:";

/// The value of a git folder git resolves for the folder (read first, what
/// git executes in it never cut): a root label too.
const EXEC_ROOT: &str = "dir:x:";

/// The key of a print that was cut: its value names the git folder being
/// read when it stopped (then a random part: never the same twice).
const CUT_KEY: &str = "\u{1}cut";

/// The labels in `set` that are `label` or one of its prefixes, longest
/// first: as many lookups as `label` has parts (never a scan of `set`).
fn prefixes_in<'a>(label: &'a str, set: &BTreeSet<&str>) -> Option<&'a str> {
    if set.contains(label) {
        return Some(label);
    }
    let mut end = label.len();
    while let Some(slash) = label[..end].rfind('/') {
        end = slash;
        if set.contains(&label[..end]) {
            return Some(&label[..end]);
        }
    }
    None
}

/// The labels whose print differs between two snapshots. A git folder that
/// appears (a nested repository found since) or goes is named by itself
/// alone. Linear in the prints' sizes.
#[must_use]
pub fn changed(before: &GitPrint, now: &GitPrint) -> Vec<String> {
    let lone: BTreeSet<&str> = now
        .iter()
        .filter(|(label, value)| value.starts_with(ROOT) && !before.contains_key(*label))
        .chain(
            before
                .iter()
                .filter(|(label, value)| value.starts_with(ROOT) && !now.contains_key(*label)),
        )
        .map(|(label, _)| label.as_str())
        .collect();
    // Inside a lone root (not the root itself): left to the root.
    let inside_lone = |label: &str| {
        label
            .rfind('/')
            .is_some_and(|slash| prefixes_in(&label[..slash], &lone).is_some())
    };
    let mut labels: BTreeSet<&String> = BTreeSet::new();
    for (label, value) in now {
        if label != CUT_KEY && before.get(label) != Some(value) && !inside_lone(label) {
            labels.insert(label);
        }
    }
    for label in before.keys() {
        if label != CUT_KEY && !now.contains_key(label) && !inside_lone(label) {
            labels.insert(label);
        }
    }
    labels.into_iter().cloned().collect()
}

/// Two prints compared ([`grouped`]).
#[derive(Debug, Default)]
pub struct Grouped {
    /// The print now was cut: the git folder being read when it stopped.
    /// Then nothing else is said.
    pub cut: Option<String>,
    /// Each git folder changed (its root label): at most [`DETAIL_CAP`]
    /// changed paths, and how many there were.
    pub groups: BTreeMap<String, (Vec<String>, usize)>,
}

/// [`changed`], grouped by the git folder each label is in (its longest
/// root label, found by its prefixes): one entry per git folder changed.
/// A print cut short is one entry alone ([`Grouped::cut`]).
#[must_use]
pub fn grouped(before: &GitPrint, now: &GitPrint) -> Grouped {
    // Either side cut: the comparison is partial, and says so (never an
    // empty answer); what git executes, read apart and never cut, is still
    // compared in full and named.
    let cut = now
        .get(CUT_KEY)
        .or_else(|| before.get(CUT_KEY))
        .map(|cut| cut.split('\n').next().unwrap_or_default().to_string());
    let either_cut = cut.is_some();
    let roots: BTreeSet<&str> = now
        .iter()
        .chain(before.iter())
        .filter(|(_, value)| value.starts_with(ROOT))
        .map(|(label, _)| label.as_str())
        .collect();
    let mut groups: BTreeMap<String, (Vec<String>, usize)> = BTreeMap::new();
    for label in changed(before, now) {
        let root = prefixes_in(&label, &roots).unwrap_or(&label).to_string();
        if either_cut && !is_executed(&root, &label) {
            continue;
        }
        let group = groups.entry(root).or_default();
        group.1 += 1;
        if group.0.len() < DETAIL_CAP {
            group.0.push(label);
        }
    }
    Grouped { cut, groups }
}

/// Whether `label`, in the git folder `root` (any: the person's, a
/// submodule's, a worktree's), is what git executes or reads as rules for
/// every command, read apart within [`EXEC_CAP`]: the folder itself,
/// `hooks/`, `config`, `config.worktree`, `commondir`, `info/attributes`.
fn is_executed(root: &str, label: &str) -> bool {
    let rest = label
        .strip_prefix(root)
        .unwrap_or(label)
        .trim_start_matches('/');
    rest.is_empty()
        || rest == "hooks"
        || rest.starts_with("hooks/")
        || matches!(
            rest,
            "config" | "config.worktree" | "commondir" | "info/attributes"
        )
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

/// How many entries what git EXECUTES is read with, at most, apart from
/// [`PRINT_CAP`] (a legitimate `hooks/` holds about twenty): `hooks/`,
/// `config`, `config.worktree`, `commondir` and `info/attributes` of EVERY
/// git folder git resolves for the folder (submodules and worktrees
/// included), and the listings that reach them, are read first, never cut
/// by the rest. Past it, the git folder being read has its `hooks/` named
/// as changed at every snapshot.
pub const EXEC_CAP: usize = 4_000;

/// How many entries each git folder's executed part is read with, at most
/// (its own budget, R2): one folder full of hooks never hides another's. The
/// person's git folders are read first, the worktrees and submodules after.
/// Past it, that folder's `hooks/` is named as unread; past [`EXEC_CAP`],
/// every git folder left is.
pub const EXEC_PER_FOLDER: usize = 400;

/// The entries directly in a folder: name, kind, what `lstat` says.
type Listing = Vec<(String, Kind, String)>;

/// One printing pass: what git executes within [`EXEC_CAP`], never cut;
/// the rest within [`PRINT_CAP`] entries and a deadline.
struct Printer {
    print: GitPrint,
    budget: usize,
    deadline: std::time::Instant,
    /// The git folder being read when the pass stopped.
    cut: Option<String>,
    /// Reading what git executes (its own budgets, no cut).
    executing: bool,
    exec_budget: usize,
    /// What is left of the git folder being read, and its label.
    folder_left: usize,
    current: String,
    /// Past the budget of the git folder being read.
    exec_over: bool,
    /// The git folders still to read (the person's first), and every git
    /// folder read, for the rest.
    queue: std::collections::VecDeque<(String, ReadRoot, usize)>,
    met: Vec<(String, ReadRoot, Listing)>,
}

impl Printer {
    /// One more entry read (listed, opened, or printed) for the git folder
    /// `label`: false, and the pass cut, past the budget or the deadline.
    /// What git executes counts in its own budget, and is never cut.
    fn spend(&mut self, label: &str) -> bool {
        if self.executing {
            if self.exec_budget == 0 || self.folder_left == 0 {
                if !self.exec_over {
                    self.exec_over = true;
                    self.print.insert(
                        format!("{}/hooks/", self.current),
                        format!("unread:{}", uuid::Uuid::new_v4().simple()),
                    );
                }
                return false;
            }
            self.exec_budget -= 1;
            self.folder_left -= 1;
            return true;
        }
        if self.cut.is_some() {
            return false;
        }
        if self.budget == 0 || std::time::Instant::now() >= self.deadline {
            self.cut = Some(label.to_string());
            return false;
        }
        self.budget -= 1;
        true
    }

    fn stopped(&self) -> bool {
        if self.executing {
            self.exec_over
        } else {
            self.cut.is_some()
        }
    }

    fn unread(&mut self, at: &str) {
        self.print.insert(
            format!("{at}/"),
            format!("unread:{}", uuid::Uuid::new_v4().simple()),
        );
    }

    /// The entries directly in `root`, each one counted, with what `lstat`
    /// says of each; `None` once the pass stopped.
    fn listing(&mut self, root: &ReadRoot, label: &str) -> Option<Listing> {
        let mut here = Vec::new();
        let listed = root.visit(|found| {
            if !self.spend(label) {
                return Visit::Stop;
            }
            here.push((found.name.clone(), found.kind, value_of(found)));
            Visit::Skip
        });
        if listed.is_err() {
            self.unread(label);
        }
        (!self.stopped()).then_some(here)
    }

    /// A folder of `root` opened, counted.
    fn open(&mut self, root: &ReadRoot, name: &str, label: &str) -> Option<ReadRoot> {
        if !self.spend(label) {
            return None;
        }
        root.folder(name).ok().flatten()
    }

    /// Everything under `root`, recorded under `at`, for the git folder
    /// `label`.
    fn all(&mut self, root: &ReadRoot, at: &str, label: &str) {
        let walked = root.visit(|found| {
            if !self.spend(label) {
                return Visit::Stop;
            }
            self.print
                .insert(format!("{at}/{}", found.name), value_of(found));
            Visit::Descend
        });
        if walked.is_err() {
            self.unread(at);
        }
    }

    /// What git executes in the git folder `root` (`label`), and in every
    /// submodule and worktree under it: read within [`EXEC_CAP`]. Each git
    /// folder met is kept for the rest (`met`).
    fn executed(&mut self, root: ReadRoot, label: &str, depth: usize) {
        self.current = label.to_string();
        self.folder_left = EXEC_PER_FOLDER;
        self.exec_over = false;
        let Some(here) = self.listing(&root, label) else {
            return;
        };
        for (name, kind, value) in &here {
            if self.exec_over {
                break;
            }
            let at = format!("{label}/{name}");
            let is_folder = *kind == Kind::Folder;
            match name.as_str() {
                "config" | "config.worktree" | "commondir" => {
                    self.print.insert(at, value.clone());
                }
                "hooks" => {
                    self.print.insert(at.clone(), value.clone());
                    if let Some(inside) = is_folder.then(|| self.open(&root, name, label)).flatten()
                    {
                        self.all(&inside, &at, label);
                    }
                }
                "info" if is_folder => {
                    if let Some(info) = self.open(&root, name, label) {
                        if let Some(found) = info.stat("attributes") {
                            self.print
                                .insert(format!("{at}/attributes"), value_of(&found));
                        }
                    }
                }
                // Reaching the submodules and worktrees counts in the whole
                // budget only: they are git folders of their own, each read
                // later with its own budget (or named unread).
                "modules" if is_folder && depth < DEPTH_CAP => {
                    let left = std::mem::replace(&mut self.folder_left, usize::MAX);
                    if let Some(inside) = self.open(&root, name, label) {
                        self.modules(&inside, &at, label, depth + 1);
                    }
                    self.folder_left = left;
                }
                "worktrees" if is_folder && depth < DEPTH_CAP => {
                    let left = std::mem::replace(&mut self.folder_left, usize::MAX);
                    self.worktrees(&root, name, &at, label, depth);
                    self.folder_left = left;
                }
                _ => {}
            }
        }
        self.met.push((label.to_string(), root, here));
    }

    /// `worktrees/`: each folder in it is a git folder, queued.
    fn worktrees(&mut self, root: &ReadRoot, name: &str, at: &str, label: &str, depth: usize) {
        let Some(inside) = self.open(root, name, label) else {
            return;
        };
        let Some(trees) = self.listing(&inside, label) else {
            return;
        };
        for (tree, kind, value) in trees {
            if kind != Kind::Folder || self.exec_over {
                continue;
            }
            let tree_label = format!("{at}/{tree}");
            let Some(one) = self.open(&inside, &tree, &tree_label) else {
                continue;
            };
            self.print
                .insert(tree_label.clone(), format!("{EXEC_ROOT}{value}"));
            // Read after the person's git folders.
            self.queue.push_back((tree_label, one, depth + 1));
        }
    }

    /// `modules/`: a folder holding `HEAD` is a submodule's git folder; any
    /// other is part of a submodule's name. Every folder listed and opened
    /// counts.
    fn modules(&mut self, root: &ReadRoot, at: &str, label: &str, depth: usize) {
        let Some(here) = self.listing(root, label) else {
            return;
        };
        for (name, kind, value) in here {
            if kind != Kind::Folder || self.exec_over {
                continue;
            }
            let Some(inside) = self.open(root, &name, label) else {
                continue;
            };
            let module = format!("{at}/{name}");
            if matches!(inside.kind("HEAD"), Ok(Kind::File)) {
                self.print
                    .insert(module.clone(), format!("{EXEC_ROOT}{value}"));
                self.queue.push_back((module, inside, depth));
            } else if depth < DEPTH_CAP {
                self.modules(&inside, &module, label, depth + 1);
            }
        }
    }

    /// The rest of a git folder: `info/` and `objects/info/`, within the
    /// common budget and the deadline (cuttable).
    fn rest(&mut self, root: &ReadRoot, label: &str, here: &[(String, Kind, String)]) {
        for (name, kind, value) in here {
            if self.cut.is_some() {
                return;
            }
            if *kind != Kind::Folder {
                continue;
            }
            let at = format!("{label}/{name}");
            match name.as_str() {
                "info" => {
                    self.print.insert(at.clone(), value.clone());
                    if let Some(inside) = self.open(root, name, label) {
                        self.all(&inside, &at, label);
                    }
                }
                "objects" => {
                    if let Some(objects) = self.open(root, name, label) {
                        if let Some(info) = self.open(&objects, "info", label) {
                            self.print.insert(format!("{at}/info"), String::new());
                            self.all(&info, &format!("{at}/info"), label);
                        }
                    }
                }
                _ => {}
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

    /// The print of what git runs or reads as rules (see the module),
    /// within [`PRINT_CAP`] entries and `deadline` (the snapshot's): past
    /// either, the reading stops and the print says it was cut.
    pub(crate) fn git_print(
        &self,
        nested: &BTreeSet<String>,
        deadline: std::time::Instant,
    ) -> GitPrint {
        let mut printer = Printer {
            print: GitPrint::new(),
            budget: PRINT_CAP,
            deadline,
            cut: None,
            executing: true,
            exec_budget: EXEC_CAP,
            folder_left: EXEC_PER_FOLDER,
            current: String::new(),
            exec_over: false,
            queue: std::collections::VecDeque::new(),
            met: Vec::new(),
        };
        // First, what git executes, of every git folder git resolves for the
        // folder, submodules and worktrees included: never cut by the rest.
        for (label, path) in self.printed_git_folders(nested) {
            let meta = std::fs::symlink_metadata(&path);
            let own = match &meta {
                Ok(meta) => format!("{EXEC_ROOT}{}", entry_print(meta)),
                Err(_) => format!("{EXEC_ROOT}missing"),
            };
            printer.print.insert(label.clone(), own);
            if !meta.is_ok_and(|meta| meta.is_dir()) {
                continue;
            }
            match ReadRoot::open(&path) {
                Ok(root) => printer.queue.push_back((label, root, 0)),
                Err(_) => printer.unread(&label),
            }
        }
        // The person's git folders first (in the order above), then the
        // worktrees and submodules they lead to; past the whole budget, every
        // git folder left is named unread.
        while let Some((label, root, depth)) = printer.queue.pop_front() {
            if printer.exec_budget == 0 {
                printer.print.insert(
                    format!("{label}/hooks/"),
                    format!("unread:{}", uuid::Uuid::new_v4().simple()),
                );
                continue;
            }
            printer.executed(root, &label, depth);
        }
        // Then the rest, within the common budget and the deadline.
        printer.executing = false;
        for (label, root, here) in std::mem::take(&mut printer.met) {
            if !printer.spend(&label) {
                break;
            }
            printer.rest(&root, &label, &here);
        }
        if let Some(folder) = printer.cut.take() {
            printer.print.insert(
                CUT_KEY.to_string(),
                format!("{folder}\n{}", uuid::Uuid::new_v4().simple()),
            );
        }
        printer.print
    }
}
