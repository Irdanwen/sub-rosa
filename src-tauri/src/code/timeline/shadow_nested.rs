//! The git folders around the person's work that a rewind must give back
//! or take away (ADR-0124, addendum "what a rewind can give back of a
//! repository").
//!
//! - **A `.git` the run made, proved.** A `.git` entry is the run's only
//!   when an earlier snapshot of the SAME run read its folder (or the
//!   nearest folder above it that existed then) in full, and found none:
//!   an observed absence (`RunGits`). Anything else is a repository of the
//!   person's, opaque and fenced. A proved `.git` is archived in the store
//!   (`archive_git`, its own tree, pinned), and a rewind to a step before
//!   it appeared takes it away file by file, each compared with its archive
//!   (`take_back_git`). Writes go under a `.git` only when it is proved.
//! - **A nested repository of the person's has its own record.** Its working
//!   tree (never its `.git`) is recorded at every snapshot in an index and
//!   a tree of its own (`archive_nested`), with the store's objects, by the
//!   same walk: never part of the folder's steps, so the repository stays
//!   opaque to them. A rewind puts back what is MISSING of it at the step,
//!   never over what stands (its history is the person's, not the
//!   timeline's), and never makes a `.git` again: it says so.

use std::collections::{BTreeMap, BTreeSet};

use super::frozen::{LeftOut, LeftOutWhy};
use super::{failed, Store, TreeEntry};
use crate::code::confined::{Kind, New, Old, Read, ReadRoot, Verdict};
use crate::domain::types::AppError;

/// How many nested repositories have their working tree recorded at most
/// at each snapshot (each costs a few git commands). Past it, the others
/// are named (`NestedNotKept`) and the step is uncertain.
pub const NESTED_KEPT_CAP: usize = 16;

/// The most entries, and bytes, a `.git` the run made is archived with.
/// Past it, it is not archived: named, and a rewind cannot take it away.
const GIT_ARCHIVE_ENTRIES: usize = 4_000;
const GIT_ARCHIVE_BYTES: u64 = 64 * 1024 * 1024;

/// What a run knows of the `.git` entries it made (kept with the run).
#[derive(Clone, Debug, Default)]
pub struct RunGits {
    /// The folders the last snapshot read in full, and those it saw without
    /// reading them (unreadable, skipped, past the length, opaque).
    listed: BTreeSet<String>,
    unlisted: BTreeSet<String>,
    /// The `.git` entries (any spelling, any identity) it met.
    gits: BTreeSet<String>,
    seen: bool,
    /// Each `.git` entry proved the run's, by its path: its identity.
    pub made: BTreeMap<String, (u64, u64)>,
}

impl RunGits {
    /// Whether the `.git` entry `entry` was absent before, as observed: the
    /// last snapshot met no entry there, and the nearest folder at or above
    /// it that it met was read in full.
    fn proves_absent(&self, entry: &str) -> bool {
        if !self.seen || self.gits.contains(entry) {
            return false;
        }
        let mut at = entry.rsplit_once('/').map_or("", |(parent, _)| parent);
        loop {
            if self.listed.contains(at) {
                return true;
            }
            if self.unlisted.contains(at) || at.is_empty() {
                return false;
            }
            at = at.rsplit_once('/').map_or("", |(parent, _)| parent);
        }
    }
}

fn key_of(name: &str) -> String {
    super::sha_hex(name.as_bytes())[..16].to_string()
}

impl Store {
    fn lock_run(&self) -> Option<std::sync::MutexGuard<'_, RunGits>> {
        self.run.as_ref().map(|run| {
            run.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        })
    }

    /// The identities of the `.git` entries proved the run's.
    pub(super) fn run_made_entries(&self) -> Vec<(u64, u64)> {
        self.lock_run()
            .map(|run| run.made.values().copied().collect())
            .unwrap_or_default()
    }

    /// The `.git` entries proved the run's, with their identities.
    #[must_use]
    pub fn run_made_gits(&self) -> BTreeMap<String, (u64, u64)> {
        self.lock_run()
            .map(|run| run.made.clone())
            .unwrap_or_default()
    }

    /// Takes back what a run knew of the `.git` entries it made (a run taken
    /// up again).
    pub fn keep_run_made_gits(&self, made: BTreeMap<String, (u64, u64)>) {
        if let Some(mut run) = self.lock_run() {
            run.made.extend(made);
        }
    }

    /// Whether the `.git` at `path` is one the run made (by its identity).
    pub(super) fn is_run_made_git(&self, path: &str, identity: Option<(u64, u64)>) -> bool {
        let Some(identity) = identity else {
            return false;
        };
        self.lock_run()
            .is_some_and(|run| run.made.get(path) == Some(&identity))
    }

    /// Before the walk: the repositories found from the index (a folder
    /// that holds a `.git` entry), proved the run's the same way, so a
    /// repository the run made is never taken for the person's because it
    /// was found before the walk.
    pub(super) fn prove_found(&self, folders: &BTreeSet<String>, known: &[(u64, u64)]) {
        let Some(mut run) = self.lock_run() else {
            return;
        };
        let root = ReadRoot::open(&self.folder).ok();
        for folder in folders {
            let entry = format!("{folder}/.git");
            if run.made.contains_key(&entry) || !run.proves_absent(&entry) {
                continue;
            }
            if let Some(identity) = root.as_ref().and_then(|root| root.identity(&entry)) {
                if !known.contains(&identity) {
                    run.made.insert(entry, identity);
                }
            }
        }
    }

    /// After the walk: each new `.git` entry whose absence the last
    /// snapshot observed is the run's; then what this walk read is the proof
    /// for the next one.
    pub(super) fn prove_run_made(
        &self,
        survey: &crate::code::confined::Survey,
        known: &[(u64, u64)],
    ) {
        let Some(mut run) = self.lock_run() else {
            return;
        };
        let root = ReadRoot::open(&self.folder).ok();
        for entry in &survey.git_entries {
            if run.made.contains_key(entry) {
                continue;
            }
            if !run.proves_absent(entry) {
                continue;
            }
            let Some(identity) = root.as_ref().and_then(|root| root.identity(entry)) else {
                continue;
            };
            if !known.contains(&identity) {
                run.made.insert(entry.clone(), identity);
            }
        }
        if survey.cut {
            run.seen = false;
            return;
        }
        // A folder that held a `.git` entry proves no absence under it.
        run.gits = survey
            .git_entries
            .iter()
            .chain(survey.own_git.iter().map(|(name, _)| name))
            .cloned()
            .collect();
        run.listed = survey.listed.iter().cloned().collect();
        run.unlisted = survey
            .unopenable
            .iter()
            .chain(&survey.skipped)
            .chain(&survey.too_long)
            .chain(&survey.aside)
            .chain(survey.own_git.iter().map(|(name, _)| name))
            .cloned()
            .collect();
        run.seen = true;
    }

    /// The `.git` the run made at `path`, archived: every file and link,
    /// read through descriptors, in a tree of its own (paths inside it).
    /// `None` past its bounds, or when it cannot be read.
    pub(crate) fn archive_git(&self, path: &str) -> Option<String> {
        let root = ReadRoot::open(&self.folder).ok()?;
        let git = root.folder(path).ok()??;
        let mut found: Vec<(String, Kind)> = Vec::new();
        let mut over = false;
        git.visit(|entry| {
            if found.len() >= GIT_ARCHIVE_ENTRIES {
                over = true;
                return crate::code::confined::Visit::Stop;
            }
            found.push((entry.name.clone(), entry.kind));
            crate::code::confined::Visit::Descend
        })
        .ok()?;
        if over {
            return None;
        }
        let mut total = 0u64;
        let mut entries: BTreeMap<String, Option<TreeEntry>> = BTreeMap::new();
        for (name, kind) in found {
            let (bytes, mode) = match kind {
                Kind::File => {
                    let mode = match git.mode(&name) {
                        Ok(Some(bits)) if bits & 0o111 != 0 => "100755",
                        _ => "100644",
                    };
                    match git.read_file(&name, GIT_ARCHIVE_BYTES) {
                        Ok(Read::Bytes(bytes)) => (bytes, mode),
                        _ => return None,
                    }
                }
                Kind::Link => (git.read_link(&name).ok()??, "120000"),
                _ => continue,
            };
            total += bytes.len() as u64;
            if total > GIT_ARCHIVE_BYTES {
                return None;
            }
            let sha = self.keep_blob(&bytes).ok()?;
            entries.insert(
                name,
                Some(TreeEntry {
                    mode: mode.to_string(),
                    sha,
                }),
            );
        }
        self.tree_with_many(super::walked::EMPTY_TREE, &entries)
            .ok()
    }

    /// What `lstat` says of everything in the `.git` at `path`, in one
    /// line: a new archive is taken only when it changed.
    pub(crate) fn git_folder_print(&self, path: &str) -> Option<String> {
        let root = ReadRoot::open(&self.folder).ok()?;
        let git = root.folder(path).ok()??;
        let mut text = String::new();
        let mut count = 0usize;
        git.visit(|entry| {
            count += 1;
            if count > GIT_ARCHIVE_ENTRIES {
                return crate::code::confined::Visit::Stop;
            }
            let changed = entry
                .status_changed
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |since| since.as_nanos());
            text.push_str(&format!(
                "{}:{}:{}:{changed}\n",
                entry.name, entry.size, entry.inode
            ));
            crate::code::confined::Visit::Descend
        })
        .ok()?;
        Some(super::sha_hex(text.as_bytes()))
    }

    /// Takes away the `.git` the run made at `path`, archived as `archive`:
    /// each file whose content is still the archived one goes (compared at
    /// the moment of removal, one exchange each); anything else stays, and
    /// the `.git` is then said left (`false`). Never a `.git` whose identity
    /// is not the one proved.
    pub(crate) fn take_back_git(
        &self,
        path: &str,
        identity: (u64, u64),
        archive: &str,
    ) -> Result<bool, AppError> {
        let root = self.fenced_root().map_err(failed)?;
        if root.identity(path) != Some(identity) {
            return Ok(false);
        }
        let listed = self.git(&["ls-tree", "-r", "-z", archive])?;
        let mut files: Vec<(String, TreeEntry)> = Vec::new();
        for line in super::split_nul(&listed) {
            let Some((meta, name)) = line.split_once('\t') else {
                continue;
            };
            let mut meta = meta.split(' ');
            if let (Some(mode), Some(_), Some(sha)) = (meta.next(), meta.next(), meta.next()) {
                files.push((
                    name.to_string(),
                    TreeEntry {
                        mode: mode.to_string(),
                        sha: sha.to_string(),
                    },
                ));
            }
        }
        files.sort_by_key(|(name, _)| std::cmp::Reverse(name.matches('/').count()));
        let mut whole = true;
        for (name, entry) in files {
            let at = format!("{path}/{name}");
            let side =
                crate::code::confined::temporary_for(name.rsplit('/').next().unwrap_or(&name));
            let mut kept = true;
            let removed = root.replace(&at, &side, &New::Missing, 256 * 1024 * 1024, |old| {
                let same = match old {
                    Old::Missing => true,
                    Old::File(bytes) | Old::Executable(bytes) => {
                        super::super::journal::blob_sha(bytes) == entry.sha
                    }
                    Old::Link(target) => super::super::journal::blob_sha(target) == entry.sha,
                    _ => false,
                };
                kept = !same;
                if same {
                    Verdict::Keep
                } else {
                    Verdict::Undo
                }
            });
            match removed {
                Ok(replaced) => {
                    if let Some(aside) = replaced.aside {
                        let late = aside.settle(256 * 1024 * 1024, |old| match old {
                            Old::Missing => Verdict::Keep,
                            _ => Verdict::Undo,
                        });
                        if matches!(late, Ok(true)) {
                            whole = false;
                        }
                    }
                    if kept {
                        whole = false;
                    }
                }
                Err(_) => whole = false,
            }
        }
        // The folders it leaves empty, the deepest first.
        let reader = ReadRoot::open(&self.folder).map_err(failed)?;
        let mut folders: Vec<String> = Vec::new();
        if let Some(git) = reader.folder(path).ok().flatten() {
            let _ = git.visit(|entry| {
                if entry.kind == Kind::Folder {
                    folders.push(entry.name.clone());
                }
                crate::code::confined::Visit::Descend
            });
        }
        folders.sort_by_key(|name| std::cmp::Reverse(name.matches('/').count()));
        for folder in folders {
            let _ = root.remove_empty_folder(&format!("{path}/{folder}"));
        }
        let gone = root.remove_empty_folder(path).unwrap_or(false);
        Ok(whole && gone)
    }

    /// The working tree of the nested repository at `name` (never its
    /// `.git`, never what the fence holds), recorded in an index and a tree
    /// of its own: the store's objects, the same walk and the same add as a
    /// snapshot, paths as the folder names them. `None` when it cannot be
    /// read whole (cut, unreadable): the step says so.
    pub(crate) fn archive_nested(
        &self,
        name: &str,
        folder_identity: Option<(u64, u64)>,
        deadline: std::time::Instant,
    ) -> Option<String> {
        let root = ReadRoot::open(&self.folder).ok()?;
        // Its folder, through descriptors, and the one the store knows.
        if folder_identity.is_some() && root.identity(name) != folder_identity {
            return None;
        }
        let inside = root.folder(name).ok()??;
        let survey = inside.survey_with(
            |sub| {
                let leaf = sub.rsplit('/').next().unwrap_or(sub);
                super::REBUILT_DIRS.contains(&leaf)
            },
            |_, _| false,
            &self.git_marks(),
            super::checked::SURVEY_CAP,
            deadline,
        );
        if survey.cut || !survey.unopenable.is_empty() {
            return None;
        }
        let index = self.dir.join("nested-index").join(key_of(name));
        std::fs::create_dir_all(index.parent()?).ok()?;
        let own = self.with_index(index);
        let mut paths: BTreeSet<String> = survey
            .files
            .iter()
            .map(|file| crate::code::confined::nfc(&format!("{name}/{file}")))
            .filter(|path| {
                std::fs::symlink_metadata(self.folder.join(path))
                    .is_ok_and(|meta| meta.len() <= super::MAX_UNTRACKED_BYTES)
            })
            .collect();
        paths.extend(own.indexed().ok()?);
        let limit = deadline.saturating_duration_since(std::time::Instant::now());
        own.add_listed(paths.into_iter().collect(), limit).ok()?;
        let tree = own.git(&["write-tree"]).ok()?;
        Some(String::from_utf8_lossy(&tree).trim().to_string())
    }

    /// The working trees of the person's nested repositories now (see
    /// `archive_nested`), at most [`NESTED_KEPT_CAP`]; one whose folder is
    /// gone is the empty tree, and named `GitGone` (its identity kept until
    /// the person confirms). What could not be recorded is named.
    pub(super) fn nested_kept(
        &self,
        nested: &BTreeSet<String>,
        deadline: std::time::Instant,
    ) -> (BTreeMap<String, String>, Vec<LeftOut>) {
        let known = self.git_known();
        let made = self.run_made_entries();
        let root = ReadRoot::open(&self.folder).ok();
        let mut kept = BTreeMap::new();
        let mut named = Vec::new();
        for (index, (name, own)) in known
            .nested
            .iter()
            .filter(|(_, own)| own.holds_rewind(self.prior.as_ref(), &made))
            .enumerate()
        {
            let here = root
                .as_ref()
                .is_some_and(|root| matches!(root.kind(name), Ok(Kind::Folder)));
            if !here {
                if !nested.contains(name) {
                    kept.insert(name.clone(), super::walked::EMPTY_TREE.to_string());
                }
                continue;
            }
            if index >= NESTED_KEPT_CAP {
                named.push(LeftOut {
                    path: name.clone(),
                    why: LeftOutWhy::NestedNotKept,
                });
                continue;
            }
            match self.archive_nested(name, own.folder, deadline) {
                Some(tree) => {
                    kept.insert(name.clone(), tree);
                }
                None => named.push(LeftOut {
                    path: name.clone(),
                    why: LeftOutWhy::NestedNotKept,
                }),
            }
        }
        (kept, named)
    }

    /// The tree the nested repository `name` had at step `to` of `run`:
    /// the last one recorded at or before it.
    pub(crate) fn nested_tree_at(&self, run: &str, name: &str, to: u32) -> Option<String> {
        let prefix = format!("{}nested/{run}/{}/", super::REF_ROOT, key_of(name));
        let refs = self
            .git(&["for-each-ref", "--format=%(refname) %(objectname)", &prefix])
            .ok()?;
        String::from_utf8_lossy(&refs)
            .lines()
            .filter_map(|line| {
                let (reference, tree) = line.split_once(' ')?;
                let n: u32 = reference.strip_prefix(&prefix)?.parse().ok()?;
                (n <= to).then(|| (n, tree.to_string()))
            })
            .max_by_key(|(n, _)| *n)
            .map(|(_, tree)| tree)
    }

    /// Pins the nested repository `name`'s tree for step `n` of `run`.
    pub(crate) fn pin_nested(&self, run: &str, name: &str, n: u32, tree: &str) {
        if let Err(error) = self.pin(&format!("nested/{run}/{}/{n}", key_of(name)), tree) {
            tracing::warn!(code = %error.code, "timeline: a nested repository's tree was not pinned");
        }
    }

    /// Puts back, from `tree` (the nested repository `name` at the step),
    /// every file that is MISSING now, never over anything that stands, and
    /// never into its `.git` (the fence holds it). Returns the files put
    /// back, and whether its `.git` is missing (never made again).
    pub(crate) fn put_back_nested(
        &self,
        name: &str,
        tree: &str,
    ) -> Result<(Vec<String>, bool), AppError> {
        let known = self.git_known();
        let own = known.nested.get(name).copied();
        // The fence without this repository's folder (its files are being
        // put back), its `.git` still held.
        let root = self
            .fenced_root_without(own.and_then(|own| own.folder))
            .map_err(failed)?;
        let listed = self.git(&["ls-tree", "-r", "-z", tree])?;
        let mut wanted: Vec<(String, TreeEntry)> = Vec::new();
        for line in super::split_nul(&listed) {
            let Some((meta, path)) = line.split_once('\t') else {
                continue;
            };
            let mut meta = meta.split(' ');
            if let (Some(mode), Some(_), Some(sha)) = (meta.next(), meta.next(), meta.next()) {
                if path.starts_with(&format!("{name}/")) && !path.contains("/.git/") {
                    wanted.push((
                        path.to_string(),
                        TreeEntry {
                            mode: mode.to_string(),
                            sha: sha.to_string(),
                        },
                    ));
                }
            }
        }
        let missing: Vec<(String, TreeEntry)> = wanted
            .into_iter()
            .filter(|(path, _)| matches!(root.kind(path), Ok(Kind::Missing)))
            .collect();
        let shas: Vec<String> = missing.iter().map(|(_, entry)| entry.sha.clone()).collect();
        let blobs = self.blobs(&shas)?;
        let mut done = Vec::new();
        for (path, entry) in missing {
            let Some(bytes) = blobs.get(&entry.sha) else {
                continue;
            };
            let new = if entry.mode == "120000" {
                New::Link(bytes)
            } else {
                New::File {
                    bytes,
                    mode: crate::code::confined::Mode::Executable(entry.mode == "100755"),
                }
            };
            let side =
                crate::code::confined::temporary_for(path.rsplit('/').next().unwrap_or(&path));
            // Only where nothing stands: anything else goes back.
            let replaced = root.replace(&path, &side, &new, 256 * 1024 * 1024, |old| {
                if matches!(old, Old::Missing) {
                    Verdict::Keep
                } else {
                    Verdict::Undo
                }
            });
            if let Ok(replaced) = replaced {
                if let Some(aside) = replaced.aside {
                    let _ = aside.settle(256 * 1024 * 1024, |old| {
                        if matches!(old, Old::Missing) {
                            Verdict::Keep
                        } else {
                            Verdict::Undo
                        }
                    });
                }
                if replaced.stands {
                    done.push(path);
                }
            }
        }
        let git_missing = matches!(root.kind(&format!("{name}/.git")), Ok(Kind::Missing));
        Ok((done, git_missing))
    }
}
