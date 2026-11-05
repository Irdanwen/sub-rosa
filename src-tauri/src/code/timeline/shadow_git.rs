//! The git folders of the folder, known by what they ARE (ADR-0124,
//! addenda "the person's git folder is an identity taken once" and "an
//! identity kept by folder").
//!
//! The device and inode of the person's `.git` (and of the git folder it
//! leads to) are kept by FOLDER, in the store (`git-identities`), read once:
//! the first time the app sees the folder. A nested repository's `.git` gets
//! its own when the walk first finds it. None is ever read again through a
//! path the agent can point elsewhere. The walk knows each of them wherever
//! it stands and under any name (`Survey::own_git`): never recorded, never
//! gone into, named `GitMoved` when it is not at its place; a rewind is
//! refused meanwhile and never writes through one (`Store::fenced_root`).
//!
//! A store an earlier version made, with no identity kept and no run that
//! froze one, is "unverified": `.git` is named, every step is partial and a
//! rewind is refused until the person confirms the repository there is
//! theirs (`Store::confirm_git`). Nothing is taken in silence.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::frozen::{LeftOut, LeftOutWhy};
use super::{failed, Store};
use crate::domain::types::AppError;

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

    /// One line of a run's frozen record, or of the folder's.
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

/// A nested repository's `.git`, as the store keeps it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NestedGit {
    /// Its `.git` entry (a folder, or a `gitdir:` file).
    pub entry: (u64, u64),
    /// The repository's folder itself: a move of the `.git` is taken for a
    /// rename of the repository only when the folder it lands in IS this
    /// one (`Store::git_checked`). `None` for one an earlier version kept.
    pub folder: Option<(u64, u64)>,
    /// The person confirmed it (`Store::confirm_git`): it holds the rewind
    /// of every run, not only of the runs it predates.
    pub confirmed: bool,
}

impl NestedGit {
    /// Whether it is a repository of the person's for a run: one the
    /// person confirmed, or one known when the run opened (`prior`, the
    /// `.git` entries its frozen record lists; `None`, a store opened for
    /// no run, or a record an earlier version wrote: every one). Any other
    /// `.git` is foreign: named, never removed by a rewind.
    #[must_use]
    pub fn holds_rewind(&self, prior: Option<&BTreeSet<(u64, u64)>>) -> bool {
        self.confirmed || prior.is_none_or(|prior| prior.contains(&self.entry))
    }
}

/// A nested repository of the person's met renamed whole: its folder `now`
/// (where the agent put it), its `name`, and its folder's identity. A
/// rewind moves it back (`Root::move_entry`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Renamed {
    pub now: String,
    pub name: String,
    pub folder: (u64, u64),
    /// Its `.git`, as kept: verified again just before the move back.
    pub git: (u64, u64),
}

/// The git folders a store knows for its folder (`git-identities`).
///
/// Invariant (`GitKnown::checked`): exactly one of `top` (the person's git
/// folder is known), `no_repository` (the folder was in no repository when
/// the app first saw it, a fact) and `unverified` holds. Never "verified"
/// without an identity: whatever is missing or unreadable is unverified.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitKnown {
    /// The person's git folder.
    pub top: Option<GitIdentity>,
    /// The folder was in no repository when the app first saw it, or when
    /// the person confirmed it: a `.git` there since is no one's.
    pub no_repository: bool,
    /// Nothing is known of the person's git folder: a store an earlier
    /// version made, a record that cannot be read, a `.git` that could not
    /// be read when the folder was first seen. Nothing is taken through
    /// `.git` until the person confirms it.
    pub unverified: bool,
    /// Each nested repository's `.git`, by its folder.
    pub nested: BTreeMap<String, NestedGit>,
}

/// The file, in the store, that keeps [`GitKnown`].
const KNOWN_FILE: &str = "git-identities";

impl GitKnown {
    /// The invariant (see the type): an identity, or the recorded fact of
    /// no repository, or unverified; nothing else.
    #[must_use]
    pub fn checked(mut self) -> Self {
        if self.top.is_some() {
            self.no_repository = false;
            self.unverified = false;
        } else {
            self.unverified = !self.no_repository;
        }
        self
    }

    /// Every identity the walk leaves out and the writes are fenced from:
    /// the person's git folder, and of each nested repository that holds
    /// the run's rewind (`prior`, see [`NestedGit::holds_rewind`]) its
    /// `.git` and its folder. A foreign one is in none: named, never
    /// removed, and its working files are recorded and undone like the
    /// rest.
    #[must_use]
    pub fn marks(&self, prior: Option<&BTreeSet<(u64, u64)>>) -> Vec<(u64, u64)> {
        let mut marks: Vec<(u64, u64)> = self.top.map(|top| top.marks()).unwrap_or_default();
        for nested in self.nested.values().filter(|n| n.holds_rewind(prior)) {
            for mark in [Some(nested.entry), nested.folder].into_iter().flatten() {
                if !marks.contains(&mark) {
                    marks.push(mark);
                }
            }
        }
        marks
    }

    /// The nested repository whose folder is `identity`.
    fn owner_of_folder(&self, identity: &(u64, u64)) -> Option<(String, NestedGit)> {
        self.nested
            .iter()
            .find(|(_, nested)| nested.folder == Some(*identity))
            .map(|(folder, nested)| (folder.clone(), *nested))
    }

    /// The nested repository whose `.git` is `identity`.
    fn owner_of(&self, identity: &(u64, u64)) -> Option<(String, NestedGit)> {
        self.nested
            .iter()
            .find(|(_, nested)| nested.entry == *identity)
            .map(|(folder, nested)| (folder.clone(), *nested))
    }

    fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut line = |text: String| {
            bytes.extend_from_slice(text.as_bytes());
            bytes.push(0);
        };
        if let Some(top) = &self.top {
            line(format!("top {}", top.encode()));
        }
        if self.no_repository {
            line("none".to_string());
        }
        if self.unverified {
            line("unverified".to_string());
        }
        for (name, nested) in &self.nested {
            if name.chars().any(char::is_control) {
                continue;
            }
            let folder = nested
                .folder
                .map_or_else(|| "- -".to_string(), |(dev, ino)| format!("{dev} {ino}"));
            line(format!(
                "nest2 {} {} {folder} {} {name}",
                nested.entry.0,
                nested.entry.1,
                u8::from(nested.confirmed)
            ));
        }
        bytes
    }

    fn decode(bytes: &[u8]) -> Self {
        let mut known = Self::default();
        for entry in bytes.split(|byte| *byte == 0).filter(|e| !e.is_empty()) {
            let Ok(text) = std::str::from_utf8(entry) else {
                continue;
            };
            if text == "unverified" {
                known.unverified = true;
            } else if text == "none" {
                known.no_repository = true;
            } else if let Some(rest) = text.strip_prefix("top ") {
                known.top = GitIdentity::decode(rest);
            } else if let Some(rest) = text.strip_prefix("nest2 ") {
                let parts: Vec<&str> = rest.splitn(6, ' ').collect();
                let [dev, ino, fdev, fino, confirmed, name] = parts.as_slice() else {
                    continue;
                };
                let (Ok(dev), Ok(ino)) = (dev.parse(), ino.parse()) else {
                    continue;
                };
                known.nested.insert(
                    (*name).to_string(),
                    NestedGit {
                        entry: (dev, ino),
                        folder: fdev.parse().ok().zip(fino.parse().ok()),
                        confirmed: *confirmed == "1",
                    },
                );
            } else if let Some(rest) = text.strip_prefix("nest ") {
                // As the 28th pass kept it: no folder, never confirmed.
                let mut parts = rest.splitn(3, ' ');
                if let (Some(dev), Some(ino), Some(name)) =
                    (parts.next(), parts.next(), parts.next())
                {
                    if let (Ok(dev), Ok(ino)) = (dev.parse(), ino.parse()) {
                        known.nested.insert(
                            name.to_string(),
                            NestedGit {
                                entry: (dev, ino),
                                folder: None,
                                confirmed: false,
                            },
                        );
                    }
                }
            }
        }
        known.checked()
    }
}

fn write_known(dir: &Path, known: &GitKnown) -> Result<(), AppError> {
    std::fs::create_dir_all(dir).map_err(failed)?;
    let path = dir.join(KNOWN_FILE);
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, known.encode()).map_err(failed)?;
    std::fs::rename(&temporary, &path).map_err(failed)
}

/// What a store knows of its folder's git folders when it is opened
/// (`existed`: the store was there before). Every branch ends in
/// [`GitKnown::checked`]:
/// - what the store kept;
/// - else, a store an earlier version made: unverified, whatever `.git`
///   holds now (a valid repository, one that is not, none);
/// - else (the first time the app sees the folder): the person's `.git`
///   read now, or the fact that there is no repository; a `.git` that
///   cannot be read is unverified.
pub(crate) fn known_at_open(
    dir: &Path,
    existed: bool,
    folder: &Path,
    repo: Option<&crate::code::repo_git::Location>,
) -> GitKnown {
    if let Ok(bytes) = std::fs::read(dir.join(KNOWN_FILE)) {
        return GitKnown::decode(&bytes);
    }
    if existed {
        return GitKnown::default().checked();
    }
    let known = GitKnown {
        top: repo.and_then(|repo| identity_of(folder, repo)),
        no_repository: repo.is_none(),
        ..GitKnown::default()
    }
    .checked();
    if let Err(error) = write_known(dir, &known) {
        tracing::warn!(code = %error.code, "timeline: the folder's git identity was not kept");
    }
    known
}

/// The identity of the repository's git folder now (the first time the app
/// sees the folder, or when the person confirms it: never otherwise).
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

impl Store {
    fn lock_git(&self) -> std::sync::MutexGuard<'_, GitKnown> {
        self.git
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A store of a folder no one recorded the git folder of (unverified)
    /// takes the one `run` froze when it opened (an earlier version kept it
    /// by run), and keeps it for the folder. A folder that has one keeps
    /// its own: a run never brings an older one back.
    /// The store also takes the nested repositories `run` froze when it
    /// opened: those (and the confirmed ones) are its fence and stay opaque;
    /// any other `.git` is foreign (named, never removed).
    #[must_use]
    pub fn for_run(mut self, run_id: &str) -> Self {
        let record = self.frozen(&super::super::frozen_key(run_id));
        self.prior = record
            .as_ref()
            .and_then(|frozen| frozen.prior_nested.clone());
        let frozen = record.and_then(|frozen| frozen.git);
        {
            let mut known = self.lock_git();
            if let Some(git) = frozen.filter(|_| known.unverified) {
                known.top = Some(git);
                *known = known.clone().checked();
                if let Err(error) = write_known(&self.dir, &known) {
                    tracing::warn!(code = %error.code, "timeline: the run's git identity was not kept");
                }
            }
        }
        self
    }

    /// The person's git folder this store knows, when it is verified.
    #[must_use]
    pub fn git_identity(&self) -> Option<GitIdentity> {
        self.lock_git().top
    }

    /// Everything this store knows of its folder's git folders.
    #[must_use]
    pub fn git_known(&self) -> GitKnown {
        self.lock_git().clone()
    }

    /// The identities the walk leaves out and names (`Survey::own_git`).
    pub(super) fn git_marks(&self) -> Vec<(u64, u64)> {
        let known = self.lock_git().clone();
        let mut marks = known.marks(self.prior.as_ref());
        // A nested repository's folder is a folder of files like any other,
        // at its name or under another (33rd pass): gone into, recorded,
        // written, so what the agent or the person changes in it while it is
        // renamed is seen and attributed. Only its `.git` is held; a rename
        // is known by the `.git` met in a folder that IS the repository's.
        let folders: Vec<(u64, u64)> = known.nested.values().filter_map(|own| own.folder).collect();
        let entries: Vec<(u64, u64)> = known.nested.values().map(|own| own.entry).collect();
        marks.retain(|mark| !folders.contains(mark) || entries.contains(mark));
        marks
    }

    /// Where the git folder met at `path` belongs: the place of the
    /// person's `.git`, or of the nested repository whose `.git` (or whose
    /// folder) it is. `None` for one no one kept.
    pub(crate) fn moved_from(&self, path: &str) -> Option<String> {
        let identity = crate::code::confined::ReadRoot::open(&self.folder)
            .ok()?
            .identity(path)?;
        let known = self.lock_git();
        if known.top.is_some_and(|top| top.marks().contains(&identity)) {
            return Some(".git".to_string());
        }
        if let Some((owner, _)) = known.owner_of_folder(&identity) {
            return Some(owner);
        }
        known
            .owner_of(&identity)
            .map(|(owner, _)| format!("{owner}/.git"))
    }

    /// Whether the nested repository at `folder` is the person's for this
    /// run: known when the run opened, or confirmed. One found since (not
    /// known yet) is only for a store not opened for a run (`prior` is
    /// `None`: everything there is the person's starting point). Any other
    /// is foreign: its `.git` named (`InsideGit`), never removed.
    pub(super) fn holds_nested(&self, folder: &str) -> bool {
        if let Some(nested) = self.lock_git().nested.get(folder) {
            return nested.holds_rewind(self.prior.as_ref());
        }
        self.prior.is_none()
    }

    /// What each nested repository of the person's says of its own state:
    /// `HEAD`, its index and its refs, by `lstat` (size, inode, the time its
    /// inode changed), never read and never run. A checkout, a commit, a
    /// reset or a branch moved changes it. By folder, for those standing at
    /// their name.
    pub(crate) fn repo_states(&self) -> BTreeMap<String, String> {
        let Ok(root) = crate::code::confined::ReadRoot::open(&self.folder) else {
            return BTreeMap::new();
        };
        let prior = self.prior.clone();
        let folders: Vec<String> = self
            .lock_git()
            .nested
            .iter()
            .filter(|(_, nested)| nested.holds_rewind(prior.as_ref()))
            .map(|(folder, _)| folder.clone())
            .collect();
        let line = |found: &crate::code::confined::Found| {
            let changed = found
                .status_changed
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |since| since.as_nanos());
            format!("{}:{}:{}:{changed}\n", found.name, found.size, found.inode)
        };
        let mut states = BTreeMap::new();
        for folder in folders {
            let git = format!("{folder}/.git");
            if !matches!(root.kind(&git), Ok(crate::code::confined::Kind::Folder)) {
                continue;
            }
            let mut text = String::new();
            for leaf in ["HEAD", "index", "packed-refs", "ORIG_HEAD", "MERGE_HEAD"] {
                if let Some(found) = root.stat(&format!("{git}/{leaf}")) {
                    text.push_str(&line(&found));
                }
            }
            if let Ok(Some(refs)) = root.folder(&format!("{git}/refs")) {
                let mut count = 0usize;
                let _ = refs.visit(|found| {
                    count += 1;
                    if count > 4_000 {
                        return crate::code::confined::Visit::Stop;
                    }
                    text.push_str(&line(found));
                    crate::code::confined::Visit::Descend
                });
            }
            states.insert(folder, super::sha_hex(text.as_bytes()));
        }
        states
    }

    /// The `.git` entries of the nested repositories known now: what a run
    /// freezes when it opens (`Frozen::prior_nested`), the ones that hold
    /// its rewind when they move.
    pub(super) fn nested_git_entries(&self) -> BTreeSet<(u64, u64)> {
        self.lock_git()
            .nested
            .values()
            .map(|nested| nested.entry)
            .collect()
    }

    /// The folders, that stand, of the nested repositories that hold the
    /// rewind (that predate the run, `prior`, or were confirmed): such a
    /// repository stays opaque while its `.git` is away, so the person's
    /// files in it are never taken for the call's (a rewind would remove
    /// them). A foreign one is let go instead: what is in it is recorded,
    /// late and uncertain, and nothing can be hidden in it.
    pub(super) fn known_nested_folders(
        &self,
        prior: Option<&BTreeSet<(u64, u64)>>,
    ) -> BTreeSet<String> {
        let Ok(root) = crate::code::confined::ReadRoot::open(&self.folder) else {
            return BTreeSet::new();
        };
        self.lock_git()
            .nested
            .iter()
            .filter(|(_, nested)| nested.holds_rewind(prior))
            .filter(|(folder, _)| {
                matches!(root.kind(folder), Ok(crate::code::confined::Kind::Folder))
            })
            .map(|(folder, _)| folder.clone())
            .collect()
    }

    /// The person's decision: the repository at `.git` now, and each
    /// nested repository's `.git`, are theirs (every one then holds the
    /// rewind of every run). Read now and kept for the folder, replacing
    /// what was kept (the only way an identity changes).
    pub fn confirm_git(&self) -> Result<GitKnown, AppError> {
        let repo = super::find_repo(&self.folder);
        let mut fresh = GitKnown {
            top: repo
                .as_ref()
                .and_then(|repo| identity_of(&self.folder, repo)),
            no_repository: repo.is_none(),
            ..GitKnown::default()
        };
        if let Ok(root) = crate::code::confined::ReadRoot::open(&self.folder) {
            // A nested repository already known keeps its identities while
            // its folder stands at its name: one the agent moved away stays
            // named where it is, and an impostor put in its place is not
            // taken for it. One whose name is gone is let go.
            for (name, own) in self.git_known().nested {
                if matches!(root.kind(&name), Ok(crate::code::confined::Kind::Folder)) {
                    fresh.nested.insert(
                        name,
                        NestedGit {
                            confirmed: true,
                            ..own
                        },
                    );
                }
            }
            let taken: Vec<(u64, u64)> = fresh
                .nested
                .values()
                .flat_map(|own| [Some(own.entry), own.folder])
                .flatten()
                .collect();
            for repository in self.nested() {
                if fresh.nested.contains_key(&repository) {
                    continue;
                }
                let folder = root.identity(&repository);
                if folder.is_some_and(|folder| taken.contains(&folder)) {
                    continue;
                }
                if let Some(entry) = root.identity(&format!("{repository}/.git")) {
                    if taken.contains(&entry) {
                        continue;
                    }
                    fresh.nested.insert(
                        repository.clone(),
                        NestedGit {
                            entry,
                            folder,
                            confirmed: true,
                        },
                    );
                }
            }
        }
        let fresh = fresh.checked();
        write_known(&self.dir, &fresh)?;
        *self.lock_git() = fresh.clone();
        Ok(fresh)
    }

    /// The folder held open for a write, refusing any way through a git
    /// folder this store knows, wherever it stands now. The timeline's only
    /// writer (every other opening is a `ReadRoot`).
    pub(crate) fn fenced_root(&self) -> std::io::Result<crate::code::confined::Root> {
        self.fenced_root_without(None)
    }

    /// [`Store::fenced_root`] without one mark (`except`): a nested
    /// repository's folder whose files are being given back, its `.git`
    /// still held.
    pub(crate) fn fenced_root_without(
        &self,
        except: Option<(u64, u64)>,
    ) -> std::io::Result<crate::code::confined::Root> {
        let marks: Vec<(u64, u64)> = self
            .git_marks()
            .into_iter()
            .filter(|mark| Some(*mark) != except)
            .collect();
        let root = crate::code::confined::Root::open(&self.folder)?;
        Ok(root.fenced(&marks))
    }

    /// Where the walk met a known git folder away from its place, and the
    /// place of one it did not meet: never recorded, named. The person's,
    /// one that predates the run (`prior`: the `.git` entries the run froze
    /// when it opened; `None`, every one) or one the person confirmed holds
    /// the rewind (`GitMoved`); a foreign one is named without holding it
    /// (`InsideGit`). And `.git` named `GitUnverified` while the folder
    /// is. Keeps what the walk learnt: a nested repository found since (its
    /// identities read now, the first time), one renamed whole (proved), one
    /// gone with its folder.
    pub(super) fn git_checked(
        &self,
        survey: &crate::code::confined::Survey,
        nested: &BTreeSet<String>,
        prior: Option<&BTreeSet<(u64, u64)>>,
    ) -> (Vec<LeftOut>, Vec<Renamed>) {
        let mut renames: Vec<Renamed> = Vec::new();
        let mut known = self.lock_git();
        let before = known.clone();
        let root = crate::code::confined::ReadRoot::open(&self.folder).ok();
        let identity_at = |name: &str| root.as_ref().and_then(|root| root.identity(name));
        let holds = |nested: &NestedGit| nested.holds_rewind(prior);
        let mut moved: Vec<LeftOut> = Vec::new();
        let mut gone_named: Vec<LeftOut> = Vec::new();
        let mut name = |path: String, holds_rewind: bool| {
            moved.push(LeftOut {
                path,
                why: if holds_rewind {
                    LeftOutWhy::GitMoved
                } else {
                    LeftOutWhy::InsideGit
                },
            });
        };
        let mut top_in_place = false;
        let mut top_elsewhere = false;
        for (path, identity) in &survey.own_git {
            if let Some(top) = known.top.filter(|top| top.marks().contains(identity)) {
                if top.at_top && path == ".git" {
                    top_in_place = true;
                } else {
                    top_elsewhere = true;
                    name(path.clone(), true);
                }
                continue;
            }
            // A nested repository's folder met under another name: it IS
            // that folder (its device and inode). It stays the repository,
            // opaque, and is named where it stands (`GitMoved`); its name is
            // never taken from where the agent put it. Whole (its `.git`
            // inside still the one kept), a rewind puts it back at its name.
            if let Some((owner, found)) = known.owner_of_folder(identity) {
                if *path != owner {
                    name(path.clone(), holds(&found));
                    if identity_at(&format!("{path}/.git")) == Some(found.entry) {
                        renames.push(Renamed {
                            now: path.clone(),
                            name: owner,
                            folder: *identity,
                            git: found.entry,
                        });
                    }
                }
                continue;
            }
            let Some((owner, found)) = known.owner_of(identity) else {
                name(path.clone(), true);
                continue;
            };
            match path.strip_suffix("/.git") {
                Some(folder) if folder == owner => {}
                // The repository renamed whole: its `.git` in the folder that
                // IS its own (by identity). Named where the folder stands;
                // a rewind moves it back.
                Some(folder) if found.folder.is_some() && identity_at(folder) == found.folder => {
                    name(folder.to_string(), holds(&found));
                    if holds(&found) {
                        renames.push(Renamed {
                            now: folder.to_string(),
                            name: owner,
                            folder: found.folder.unwrap_or_default(),
                            git: found.entry,
                        });
                    }
                }
                // Moved, or into a folder that is not the repository's own:
                // never adopted by its path.
                _ => name(path.clone(), holds(&found)),
            }
        }
        // The nested repositories the walk does not go into (opaque): their
        // `.git` is looked up.
        // Met elsewhere than at its own name (a folder met at its name is
        // in place).
        let met: BTreeSet<(u64, u64)> = survey
            .own_git
            .iter()
            .filter(|(path, id)| {
                known
                    .owner_of_folder(id)
                    .is_none_or(|(owner, _)| owner != *path)
            })
            .map(|(_, id)| *id)
            .collect();
        let folders: Vec<(String, NestedGit)> =
            known.nested.iter().map(|(f, n)| (f.clone(), *n)).collect();
        for (folder, found) in folders {
            if met.contains(&found.entry) || found.folder.is_some_and(|own| met.contains(&own)) {
                continue;
            }
            if identity_at(&format!("{folder}/.git")) == Some(found.entry) {
                if found.folder.is_none() {
                    // Kept by an earlier pass without its folder: read now,
                    // while its `.git` is at its place.
                    if let Some(own) = known.nested.get_mut(&folder) {
                        own.folder = identity_at(&folder);
                    }
                }
                continue;
            }
            let gone = root.as_ref().is_some_and(|root| {
                matches!(root.kind(&folder), Ok(crate::code::confined::Kind::Missing))
            });
            // Its folder under another name, without the `.git` kept (gone,
            // or swapped): no rename, named where the folder stands, and a
            // rewind refused until it is back (R).
            let elsewhere = if gone {
                found.folder.and_then(|own| {
                    survey
                        .listed
                        .iter()
                        .find(|listed| identity_at(listed) == Some(own))
                        .cloned()
                })
            } else {
                None
            };
            if let Some(now) = elsewhere {
                name(now, holds(&found));
            } else if gone {
                // The repository went with its folder: named, its identity
                // kept (a rewind gives back its working tree), until the
                // person confirms the folder as it stands.
                if holds(&found) {
                    gone_named.push(LeftOut {
                        path: folder.clone(),
                        why: LeftOutWhy::GitGone,
                    });
                } else {
                    known.nested.remove(&folder);
                }
            } else {
                name(format!("{folder}/.git"), holds(&found));
            }
        }
        // A nested repository found since: its identities read now, the
        // first time.
        for folder in nested {
            if known.nested.contains_key(folder) {
                continue;
            }
            let Some(entry) = identity_at(&format!("{folder}/.git")) else {
                continue;
            };
            // The person's git folder, moved into a folder whose files git
            // tracks (which makes it a nested repository for the walk).
            if known.top.is_some_and(|top| top.marks().contains(&entry)) {
                top_elsewhere = true;
                name(format!("{folder}/.git"), true);
                continue;
            }
            // Only the person's starting point is learnt (a store opened
            // for no run, or a run's step 0): one found during a run is
            // foreign, never laundered into theirs.
            if prior.is_none() && known.owner_of(&entry).is_none() {
                known.nested.insert(
                    folder.clone(),
                    NestedGit {
                        entry,
                        folder: identity_at(folder),
                        confirmed: false,
                    },
                );
            }
        }
        // Not at its place and met nowhere: replaced, or moved out of sight.
        if known.top.is_some_and(|top| top.at_top) && !top_in_place && !top_elsewhere {
            name(".git".to_string(), true);
        }
        if *known != before {
            if let Err(error) = write_known(&self.dir, &known) {
                tracing::warn!(code = %error.code, "timeline: the nested repositories' identities were not kept");
            }
        }
        moved.extend(gone_named);
        if known.unverified {
            moved.push(LeftOut {
                path: ".git".to_string(),
                why: LeftOutWhy::GitUnverified,
            });
        }
        (moved, renames)
    }
}
