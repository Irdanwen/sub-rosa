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
use crate::code::confined::{Kind, Old, Read, ReadRoot};
use crate::domain::types::AppError;

/// The most entries, and bytes, a `.git` is archived with before it is
/// discarded. Past it, it is not archived, and so never discarded: the
/// person removes it themselves.
const GIT_ARCHIVE_ENTRIES: usize = 4_000;
const GIT_ARCHIVE_BYTES: u64 = 64 * 1024 * 1024;

/// What `discard-git` did: where the `.git` is archived, and whether it is
/// gone whole. When it is not, the report says what stays, and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Discarded {
    pub path: String,
    /// The store's pin that holds the archive (`runs/<run>/discarded-git/…`).
    pub archive: String,
    pub whole: bool,
    /// Kept: changed since it was archived, or unreadable (paths inside it).
    pub kept: Vec<String>,
    /// Gone elsewhere while it was removed: moved, or still linked under
    /// another name (paths inside it; `""` for the `.git` itself).
    pub elsewhere: Vec<String>,
    /// Where what stays of it stands (its quarantine name), when anything
    /// does.
    pub left_at: Option<String>,
}

/// A test's hook, given the quarantine name.
#[cfg(test)]
type QuarantineHook = Option<Box<dyn Fn(&str)>>;

#[cfg(test)]
thread_local! {
    /// Runs once the `.git` is in quarantine, with its quarantine name
    /// (tests only).
    pub(crate) static AFTER_QUARANTINE: std::cell::RefCell<QuarantineHook> =
        const { std::cell::RefCell::new(None) };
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
        // Out of the way first, whole: moved by descriptor, never over
        // anything, to a quarantine name beside it (only while it IS the
        // one checked). Archived and emptied from there.
        let kind = reader.kind(path).map_err(failed)?;
        let quarantine = match path.rsplit_once('/') {
            Some((parent, _)) => {
                format!(
                    "{parent}/.subrosa-discard-{}",
                    uuid::Uuid::new_v4().simple()
                )
            }
            None => format!(".subrosa-discard-{}", uuid::Uuid::new_v4().simple()),
        };
        let root = self.fenced_root().map_err(failed)?;
        root.move_entry(path, &quarantine, identity).map_err(|_| {
            AppError::new(
                "code_timeline_not_a_git",
                crate::tr!(
                    "{path} is no .git folder of this folder: nothing was removed.",
                    path = path
                ),
            )
        })?;
        #[cfg(test)]
        AFTER_QUARANTINE.with(|hook| {
            if let Some(hook) = hook.borrow_mut().take() {
                hook(&quarantine);
            }
        });
        let archive = match kind {
            Kind::Folder => self.archive_git(&quarantine),
            Kind::File => self.archive_git_file(&quarantine),
            _ => None,
        };
        let Some(archive) = archive else {
            // Back at its name, as it was.
            let _ = root.move_entry(&quarantine, path, identity);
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
        let expected = self.archived_shas(&archive)?;
        let same = |rel: &str, old: &Old| {
            let bytes = match old {
                Old::File(bytes) | Old::Executable(bytes) => bytes,
                Old::Link(target) => target,
                _ => return false,
            };
            expected.get(rel) == Some(&super::super::journal::blob_sha(bytes))
        };
        let emptied = match kind {
            Kind::Folder => root.empty_held(&quarantine, identity, &mut |rel, old| same(rel, old)),
            _ => root.remove_held_file(&quarantine, identity, &mut |old| same(".git", old)),
        }
        .map_err(failed)?;
        let whole = emptied.whole();
        let stands = matches!(
            ReadRoot::open(&self.folder).map(|reader| reader.kind(&quarantine)),
            Ok(Ok(Kind::Folder | Kind::File))
        );
        Ok(Discarded {
            path: path.to_string(),
            archive: pin,
            whole,
            kept: emptied.kept,
            elsewhere: emptied.elsewhere,
            left_at: stands.then_some(quarantine),
        })
    }

    /// Each path of an archive (a tree of the store) with its blob id.
    fn archived_shas(&self, archive: &str) -> Result<BTreeMap<String, String>, AppError> {
        let listed = self.git(&["ls-tree", "-r", "-z", archive])?;
        Ok(super::split_nul(&listed)
            .filter_map(|line| {
                let (meta, name) = line.split_once('\t')?;
                let sha = meta.split(' ').nth(2)?;
                Some((name.to_string(), sha.to_string()))
            })
            .collect())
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
        let mut read: Vec<(String, Vec<u8>, &str)> = Vec::new();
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
            read.push((name, bytes, mode));
        }
        // Every blob in one process.
        let blobs: Vec<Vec<u8>> = read.iter().map(|(_, bytes, _)| bytes.clone()).collect();
        let shas = self.keep_blobs(&blobs).ok()?;
        let entries: BTreeMap<String, Option<TreeEntry>> = read
            .into_iter()
            .zip(shas)
            .map(|((name, _, mode), sha)| {
                (
                    name,
                    Some(TreeEntry {
                        mode: mode.to_string(),
                        sha,
                    }),
                )
            })
            .collect();
        self.tree_with_many(super::walked::EMPTY_TREE, &entries)
            .ok()
    }
}
