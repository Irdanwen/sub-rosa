//! A `.git` that is no repository of the person's (ADR-0124, addendum "the
//! rewind never takes a `.git` away"): the person removes it, in one
//! explicit gesture, archived first (`Store::discard_git`). A rewind never
//! does, whatever proves it new: the person and the agent act on the same
//! disk, so neither an absence observed nor a birth time ever proves enough.
//!
//! A nested repository's working tree is no business of this module: it is
//! a folder of files like any other (`Store::snapshot_inner`).

use std::collections::BTreeMap;

use super::{failed, Store, TreeEntry};
use crate::code::confined::{Kind, New, Old, Read, ReadRoot, Verdict};
use crate::domain::types::AppError;

/// The most entries, and bytes, a `.git` is archived with before it is
/// discarded. Past it, it is not archived, and so never discarded: the
/// person removes it themselves.
const GIT_ARCHIVE_ENTRIES: usize = 4_000;
const GIT_ARCHIVE_BYTES: u64 = 64 * 1024 * 1024;

/// What `discard-git` did: where the `.git` is archived, and whether it is
/// gone whole (`false`: something in it changed while it was being taken
/// away, and stays, named).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Discarded {
    pub path: String,
    /// The store's pin that holds the archive (`runs/<run>/discarded-git/…`).
    pub archive: String,
    pub whole: bool,
}

/// Whether `path` names a `.git` entry inside the folder: plain names, the
/// last one any name git takes for `.git` (`git_names::is_dotgit`: `.GIT`,
/// `GIT~1`, `.git.`, …), no other one. Exactly what a snapshot names as a
/// foreign `.git`, so whatever the report says is removable is.
fn is_git_entry_path(path: &str) -> bool {
    let is_dotgit = crate::code::git_names::is_dotgit;
    let parts: Vec<&str> = path.split('/').collect();
    let Some((last, before)) = parts.split_last() else {
        return false;
    };
    is_dotgit(last)
        && before
            .iter()
            .all(|part| !part.is_empty() && *part != "." && *part != ".." && !is_dotgit(part))
}

impl Store {
    /// The person's explicit gesture on a `.git` that is no repository of
    /// theirs (`subrosa-code timeline discard-git`): archived in the store
    /// first, pinned with the run, then taken away file by file, each file
    /// only while it is still its archived content. Refused for a `.git` of
    /// the person's (the folder's, or a nested repository known when the
    /// run opened or confirmed), for one past the archive's bounds, and for
    /// anything that is no `.git`.
    /// `confirmed`: the `.git` is known to have appeared during the run
    /// (foreign), or the person confirmed it once more (it may predate the
    /// run); without it, refused after the other checks.
    pub fn discard_git(
        &self,
        run_id: &str,
        path: &str,
        confirmed: bool,
    ) -> Result<Discarded, AppError> {
        if !is_git_entry_path(path) {
            return Err(AppError::new(
                "code_timeline_not_a_git",
                crate::tr!(
                    "{path} is no .git folder of this folder: nothing was removed.",
                    path = path
                ),
            ));
        }
        let reader = ReadRoot::open(&self.folder).map_err(failed)?;
        let Some(identity) = reader.identity(path) else {
            return Err(AppError::new(
                "code_timeline_not_a_git",
                crate::tr!(
                    "{path} is no .git folder of this folder: nothing was removed.",
                    path = path
                ),
            ));
        };
        let known = self.git_known();
        let yours = known.top.is_some_and(|top| top.marks().contains(&identity))
            || known
                .nested
                .values()
                .filter(|nested| nested.holds_rewind(self.prior.as_ref()))
                .any(|nested| nested.entry == identity);
        if yours {
            return Err(AppError::new(
                "code_timeline_git_is_yours",
                crate::tr!("{path} is one of your repositories (known when the run started, or confirmed): it is never removed here.", path = path),
            ));
        }
        if !confirmed {
            let mut refused = AppError::new(
                "code_timeline_git_unknown_origin",
                crate::tr!(
                    "{path} may have been there before the run (it was met at the start, or under a folder that could not be read): nothing was removed. If you are sure it is not yours, confirm it once more (--unknown-origin).",
                    path = path
                ),
            );
            refused.details = Some(serde_json::json!({ "action": "confirm_unknown_origin" }));
            return Err(refused);
        }
        let archive = match reader.kind(path) {
            Ok(Kind::Folder) => self.archive_git(path),
            Ok(Kind::File) => self.archive_git_file(path),
            _ => None,
        };
        let Some(archive) = archive else {
            return Err(AppError::new(
                "code_timeline_git_not_archived",
                crate::tr!("{path} could not be archived (too large, or unreadable), so it was not removed. Remove it yourself if it is not yours.", path = path),
            ));
        };
        let pin = format!(
            "runs/{run_id}/discarded-git/{}",
            uuid::Uuid::new_v4().simple()
        );
        self.pin(&pin, &archive)?;
        let whole = self.take_away_git(path, identity, &archive)?;
        Ok(Discarded {
            path: path.to_string(),
            archive: pin,
            whole,
        })
    }

    /// A `.git` that is a file (`gitdir: …`), archived as the one entry
    /// `.git` of a tree of its own.
    fn archive_git_file(&self, path: &str) -> Option<String> {
        let reader = ReadRoot::open(&self.folder).ok()?;
        let Ok(Read::Bytes(bytes)) = reader.read_file(path, GIT_ARCHIVE_BYTES) else {
            return None;
        };
        let sha = self.keep_blob(&bytes).ok()?;
        let entries = BTreeMap::from([(
            ".git".to_string(),
            Some(TreeEntry {
                mode: "100644".to_string(),
                sha,
            }),
        )]);
        self.tree_with_many(super::walked::EMPTY_TREE, &entries)
            .ok()
    }

    /// The `.git` at `path`, archived: every file and link,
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

    /// Takes away the `.git` at `path`, archived as `archive`: each file
    /// whose content is still the archived one goes (compared at the moment
    /// of removal, one exchange each); anything else stays, and the `.git`
    /// is then said left (`false`). Never a `.git` whose identity is not
    /// the one archived.
    pub(super) fn take_away_git(
        &self,
        path: &str,
        identity: (u64, u64),
        archive: &str,
    ) -> Result<bool, AppError> {
        let root = self.fenced_root().map_err(failed)?;
        if root.identity(path) != Some(identity) {
            return Ok(false);
        }
        // A `.git` file (`gitdir: …`) is its archive's one entry.
        let is_file = matches!(root.kind(path), Ok(Kind::File));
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
            let at = if is_file {
                path.to_string()
            } else {
                format!("{path}/{name}")
            };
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
        if is_file {
            return Ok(whole);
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
        let removed = root.remove_empty_folder(path).unwrap_or(false);
        // Gone, by this removal or already: nothing of it stands.
        let gone = removed
            || matches!(
                ReadRoot::open(&self.folder).map(|reader| reader.kind(path)),
                Ok(Ok(Kind::Missing))
            );
        Ok(whole && gone)
    }
}
