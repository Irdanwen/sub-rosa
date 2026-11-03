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

/// The git folders a store knows for its folder (`git-identities`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitKnown {
    /// The person's git folder.
    pub top: Option<GitIdentity>,
    /// The folder is in a repository whose git folder no one recorded (a
    /// store an earlier version made): nothing is taken through `.git`
    /// until the person confirms it.
    pub unverified: bool,
    /// Each nested repository's `.git` entry, by its folder.
    pub nested: BTreeMap<String, (u64, u64)>,
}

/// The file, in the store, that keeps [`GitKnown`].
const KNOWN_FILE: &str = "git-identities";

impl GitKnown {
    /// Every identity the walk and the writes know.
    #[must_use]
    pub fn marks(&self) -> Vec<(u64, u64)> {
        let mut marks: Vec<(u64, u64)> = self.top.map(|top| top.marks()).unwrap_or_default();
        for identity in self.nested.values() {
            if !marks.contains(identity) {
                marks.push(*identity);
            }
        }
        marks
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
        if self.unverified {
            line("unverified".to_string());
        }
        for (name, (dev, ino)) in &self.nested {
            if !name.chars().any(char::is_control) {
                line(format!("nest {dev} {ino} {name}"));
            }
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
            } else if let Some(rest) = text.strip_prefix("top ") {
                known.top = GitIdentity::decode(rest);
            } else if let Some(rest) = text.strip_prefix("nest ") {
                let mut parts = rest.splitn(3, ' ');
                if let (Some(dev), Some(ino), Some(name)) =
                    (parts.next(), parts.next(), parts.next())
                {
                    if let (Ok(dev), Ok(ino)) = (dev.parse(), ino.parse()) {
                        known.nested.insert(name.to_string(), (dev, ino));
                    }
                }
            }
        }
        known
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
/// (`existed`: the store was there before): what it kept; else, for a store
/// made now (the first time the app sees the folder), the person's `.git`
/// read now and kept; else, a store an earlier version made, unverified.
pub(super) fn known_at_open(
    dir: &Path,
    existed: bool,
    folder: &Path,
    repo: Option<&crate::code::repo_git::Location>,
) -> GitKnown {
    if let Ok(bytes) = std::fs::read(dir.join(KNOWN_FILE)) {
        return GitKnown::decode(&bytes);
    }
    let Some(repo) = repo else {
        return GitKnown::default();
    };
    if existed {
        return GitKnown {
            unverified: true,
            ..GitKnown::default()
        };
    }
    let known = GitKnown {
        top: identity_of(folder, repo),
        ..GitKnown::default()
    };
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
    #[must_use]
    pub fn for_run(self, run_id: &str) -> Self {
        let frozen = self
            .frozen(&super::super::frozen_key(run_id))
            .and_then(|frozen| frozen.git);
        {
            let mut known = self.lock_git();
            if let Some(git) = frozen.filter(|_| known.unverified && known.top.is_none()) {
                known.top = Some(git);
                known.unverified = false;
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
        self.lock_git().marks()
    }

    /// The person's decision: the repository at `.git` now, and each
    /// nested repository's `.git`, are theirs. Read now and kept for the
    /// folder, replacing what was kept (the only way an identity changes).
    pub fn confirm_git(&self) -> Result<GitKnown, AppError> {
        let repo = super::find_repo(&self.folder);
        let mut fresh = GitKnown {
            top: repo
                .as_ref()
                .and_then(|repo| identity_of(&self.folder, repo)),
            ..GitKnown::default()
        };
        if let Ok(root) = crate::code::confined::ReadRoot::open(&self.folder) {
            for repository in self.nested() {
                if let Some(identity) = root.identity(&format!("{repository}/.git")) {
                    fresh.nested.insert(repository, identity);
                }
            }
        }
        write_known(&self.dir, &fresh)?;
        *self.lock_git() = fresh.clone();
        Ok(fresh)
    }

    /// The folder held open for a write, refusing any way through a git
    /// folder this store knows, wherever it stands now. The timeline's only
    /// writer (every other opening is a `ReadRoot`).
    pub(crate) fn fenced_root(&self) -> std::io::Result<crate::code::confined::Root> {
        let root = crate::code::confined::Root::open(&self.folder)?;
        Ok(root.fenced(&self.git_marks()))
    }

    /// The nested repositories the walk met under another name than
    /// their own folder's `.git`, whole (a nested repository renamed): its
    /// files are not the timeline's.
    pub(super) fn nested_moved_whole(
        &self,
        survey: &crate::code::confined::Survey,
    ) -> BTreeSet<String> {
        let known = self.lock_git();
        survey
            .own_git
            .iter()
            .filter(|(_, identity)| known.nested.values().any(|own| own == identity))
            .filter_map(|(name, _)| name.strip_suffix("/.git").map(str::to_string))
            .collect()
    }

    /// Where the walk met a known git folder away from its place, and the
    /// place of one it did not meet: named `GitMoved`, never recorded; and
    /// `.git` named `GitUnverified` while the folder is. Keeps what the walk
    /// learnt: a nested repository found since (its identity read now, the
    /// first time), one renamed whole, one gone with its folder.
    pub(super) fn git_checked(
        &self,
        survey: &crate::code::confined::Survey,
        nested: &BTreeSet<String>,
    ) -> Vec<LeftOut> {
        let mut known = self.lock_git();
        let before = known.clone();
        let root = crate::code::confined::ReadRoot::open(&self.folder).ok();
        let identity_at = |name: &str| root.as_ref().and_then(|root| root.identity(name));
        let mut moved: Vec<String> = Vec::new();
        let mut top_in_place = false;
        let mut top_elsewhere = false;
        for (name, identity) in &survey.own_git {
            if let Some(top) = known.top.filter(|top| top.marks().contains(identity)) {
                if top.at_top && name == ".git" {
                    top_in_place = true;
                } else {
                    top_elsewhere = true;
                    moved.push(name.clone());
                }
                continue;
            }
            let owner = known
                .nested
                .iter()
                .find(|(_, own)| *own == identity)
                .map(|(folder, _)| folder.clone());
            match (owner, name.strip_suffix("/.git")) {
                // At its place, or its folder renamed whole.
                (Some(owner), Some(folder)) => {
                    if owner != folder {
                        known.nested.remove(&owner);
                        known.nested.insert(folder.to_string(), *identity);
                    }
                }
                _ => moved.push(name.clone()),
            }
        }
        // The nested repositories the walk does not go into: their `.git`
        // is looked up; one found since gets its identity now.
        let met: BTreeSet<(u64, u64)> = survey.own_git.iter().map(|(_, id)| *id).collect();
        let folders: Vec<(String, (u64, u64))> = known
            .nested
            .iter()
            .map(|(f, id)| (f.clone(), *id))
            .collect();
        for (folder, identity) in folders {
            if met.contains(&identity) {
                continue;
            }
            let now = identity_at(&format!("{folder}/.git"));
            if now == Some(identity) {
                continue;
            }
            let gone = root.as_ref().is_some_and(|root| {
                matches!(root.kind(&folder), Ok(crate::code::confined::Kind::Missing))
            });
            if gone {
                // The repository went with its folder: nothing left to keep.
                known.nested.remove(&folder);
            } else {
                moved.push(format!("{folder}/.git"));
            }
        }
        for folder in nested {
            if known.nested.contains_key(folder) {
                continue;
            }
            let Some(identity) = identity_at(&format!("{folder}/.git")) else {
                continue;
            };
            // The person's git folder, moved into a folder whose files git
            // tracks (which makes it a nested repository for the walk).
            if known.top.is_some_and(|top| top.marks().contains(&identity)) {
                top_elsewhere = true;
                moved.push(format!("{folder}/.git"));
                continue;
            }
            if !known.nested.values().any(|own| *own == identity) {
                known.nested.insert(folder.clone(), identity);
            }
        }
        // Not at its place and met nowhere: replaced, or moved out of sight.
        if known.top.is_some_and(|top| top.at_top) && !top_in_place && !top_elsewhere {
            moved.push(".git".to_string());
        }
        if *known != before {
            if let Err(error) = write_known(&self.dir, &known) {
                tracing::warn!(code = %error.code, "timeline: the nested repositories' identities were not kept");
            }
        }
        let mut left_out: Vec<LeftOut> = moved
            .into_iter()
            .map(|path| LeftOut {
                path,
                why: LeftOutWhy::GitMoved,
            })
            .collect();
        if known.unverified {
            left_out.push(LeftOut {
                path: ".git".to_string(),
                why: LeftOutWhy::GitUnverified,
            });
        }
        left_out
    }
}
