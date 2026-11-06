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
        // A quarantine is taken only as the one a readable record names, by
        // the identity it recorded (RQ), never by the shape of its name: a
        // folder named like one is no `.git`. Its parents are checked like
        // any `.git`'s.
        let journaled = self.journaled_quarantine(path);
        let witnessed = journaled.then(|| self.witnessed_by(path)).flatten();
        if !is_git_entry_path(path) && !journaled {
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
                    "{parent}/{QUARANTINE_PREFIX}{}",
                    uuid::Uuid::new_v4().simple()
                )
            }
            None => format!("{QUARANTINE_PREFIX}{}", uuid::Uuid::new_v4().simple()),
        };
        let root = self.fenced_root().map_err(failed)?;
        // Journaled before it moves (Q1): a stop anywhere after leaves a
        // record the next snapshot settles first, and the walk never takes
        // the quarantine for files of the folder.
        let id = uuid::Uuid::new_v4().simple().to_string();
        let mut record = DiscardRecord {
            path: path.to_string(),
            quarantine: quarantine.clone(),
            identity,
            folder: kind == Kind::Folder,
            archive: None,
        };
        self.write_discard(&id, &record)?;
        self.write_witness(&id, &record)?;
        discard_stop();
        root.move_entry(path, &quarantine, identity).map_err(|_| {
            self.finish_discard(&id);
            AppError::new(
                "code_timeline_not_a_git",
                crate::tr!(
                    "{path} is no .git folder of this folder: nothing was removed.",
                    path = path
                ),
            )
        })?;
        discard_stop();
        // Held at once, by descriptor, checked to BE it: archived and
        // emptied through that hold, whatever its name becomes meanwhile.
        let reader = ReadRoot::open(&self.folder).map_err(failed)?;
        let held_folder = match kind {
            Kind::Folder => reader
                .folder(&quarantine)
                .ok()
                .flatten()
                .filter(|held| held.own_identity() == Some(identity)),
            _ => None,
        };
        let held_bytes = match kind {
            Kind::File => reader.read_held(&quarantine, identity, GIT_ARCHIVE_BYTES),
            _ => None,
        };
        #[cfg(test)]
        AFTER_QUARANTINE.with(|hook| {
            if let Some(hook) = hook.borrow_mut().take() {
                hook(&quarantine);
            }
        });
        let archive = match (&held_folder, held_bytes) {
            (Some(held), _) => self.archive_git(held),
            (None, Some(bytes)) => self.archive_git_file(&bytes),
            _ => None,
        };
        let Some(archive) = archive else {
            // Back at its name, as it was. Its name taken meanwhile: it stays
            // where it is, an ordinary folder from the next snapshot on
            // (named there), and the person is told where (A3).
            if root.move_entry(&quarantine, path, identity).is_err() {
                return Err(AppError::new(
                    "code_timeline_git_not_archived",
                    crate::tr!("{path} could not be archived (too large, or unreadable), and its name was taken meanwhile: it now stands at {quarantine}, an ordinary folder of the timeline. Delete it there if it is not yours.", path = path, quarantine = quarantine),
                ));
            }
            self.finish_discard(&id);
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
        discard_stop();
        record.archive = Some(pin.clone());
        self.write_discard(&id, &record)?;
        discard_stop();
        let expected = self.archived_shas(&archive)?;
        let same = |rel: &str, old: &Old| {
            let bytes = match old {
                Old::File(bytes) | Old::Executable(bytes) => bytes,
                Old::Link(target) => target,
                _ => return false,
            };
            expected.get(rel) == Some(&super::super::journal::blob_sha(bytes))
        };
        let emptied = match &held_folder {
            Some(held) => {
                root.empty_through(held, &quarantine, identity, &mut |rel, old| same(rel, old))
            }
            None => root.remove_held_file(&quarantine, identity, &mut |old| same(".git", old)),
        }
        .map_err(failed)?;
        discard_stop();
        let whole = emptied.whole();
        let stands = matches!(
            ReadRoot::open(&self.folder).map(|reader| reader.kind(&quarantine)),
            Ok(Ok(Kind::Folder | Kind::File))
        );
        // Over: what stays (changed since it was archived) stays named in
        // the report; the walk records it from now on, never in silence.
        self.finish_discard(&id);
        // A quarantine taken by its witness: its own record (unreadable)
        // and witness end with it.
        if let Some(earlier) = witnessed.filter(|_| whole) {
            self.finish_discard(&earlier);
        }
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

    /// A `.git` that is a file (`gitdir: …`), its bytes read through a
    /// descriptor held on it, archived as the one entry `.git` of a tree of
    /// its own.
    fn archive_git_file(&self, bytes: &[u8]) -> Option<String> {
        let sha = self.keep_blob(bytes).ok()?;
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

    /// The `.git` held open (`git`, checked to BE the one meant), archived
    /// through that descriptor: every file and link, in a tree of its own
    /// (paths inside it). `None` past its bounds, or when it cannot be read.
    pub(crate) fn archive_git(&self, git: &ReadRoot) -> Option<String> {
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

/// A `discard-git` journaled before its `.git` moves (Q1): where it was,
/// its quarantine name and identity, and its archive once pinned.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct DiscardRecord {
    path: String,
    quarantine: String,
    identity: (u64, u64),
    folder: bool,
    archive: Option<String>,
}

/// Where the records of `discard-git` live in the store.
const DISCARD_DIR: &str = "discards";

/// The shape of a quarantine's name (beside the `.git` it holds).
pub(crate) const QUARANTINE_PREFIX: &str = ".subrosa-discard-";

/// What settling the records of `discard-git` found.
#[derive(Debug, Default)]
pub(crate) struct Settled {
    /// The `.git` paths a stop interrupted (finished, put back, or left).
    pub named: Vec<String>,
    /// The quarantines given back to the walk as ordinary folders: what
    /// stays of a settled one, or one neither emptied nor put back (A3).
    pub left: Vec<String>,
    /// The records that cannot be read (Q1b).
    pub unreadable: Vec<String>,
}

#[cfg(test)]
thread_local! {
    /// Stop `discard-git` at its n-th stop point (a panic, as a process
    /// killed there), and how many it passed (tests only).
    pub(crate) static DISCARD_STOP_AT: std::cell::Cell<Option<usize>> =
        const { std::cell::Cell::new(None) };
    pub(crate) static DISCARD_STOPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Stop `finish_discard` between its removals (tests only).
    pub(crate) static FINISH_STOP_AT: std::cell::Cell<Option<usize>> =
        const { std::cell::Cell::new(None) };
    pub(crate) static FINISH_STOPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Stop between the witness written aside and its rename (tests only).
    pub(crate) static WITNESS_TMP_STOP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A stop inside `finish_discard` (tests only, `FINISH_STOP_AT`).
fn finish_stop() {
    #[cfg(test)]
    {
        let passed = FINISH_STOPS.with(|stops| {
            stops.set(stops.get() + 1);
            stops.get()
        });
        if FINISH_STOP_AT.with(std::cell::Cell::get) == Some(passed) {
            panic!("finish_discard stopped at its point {passed} (a test)");
        }
    }
}

fn discard_stop() {
    #[cfg(test)]
    {
        let passed = DISCARD_STOPS.with(|stops| {
            stops.set(stops.get() + 1);
            stops.get()
        });
        if DISCARD_STOP_AT.with(std::cell::Cell::get) == Some(passed) {
            panic!("discard-git stopped at its point {passed} (a test)");
        }
    }
}

impl Store {
    fn discard_dir(&self) -> std::path::PathBuf {
        self.dir.join(DISCARD_DIR)
    }

    /// Writes (or rewrites) a record and syncs it, before what it guards.
    fn write_discard(&self, id: &str, record: &DiscardRecord) -> Result<(), AppError> {
        use std::io::Write as _;
        let dir = self.discard_dir();
        std::fs::create_dir_all(&dir).map_err(failed)?;
        let path = dir.join(format!("{id}.json"));
        let temporary = dir.join(format!("{id}.tmp"));
        {
            let mut file = std::fs::File::create(&temporary).map_err(failed)?;
            file.write_all(&serde_json::to_vec(record).map_err(failed)?)
                .map_err(failed)?;
            file.sync_all().map_err(failed)?;
        }
        std::fs::rename(&temporary, &path).map_err(failed)?;
        if let Ok(folder) = std::fs::File::open(&dir) {
            let _ = folder.sync_all();
        }
        Ok(())
    }

    /// Ends a record: its witness written aside, its witness, and the
    /// record itself LAST (X1): a stop in between leaves a record without
    /// a witness, which the next opening settles, never a witness alone.
    fn finish_discard(&self, id: &str) {
        let _ = std::fs::remove_file(self.discard_dir().join(format!("{id}.witness-tmp")));
        finish_stop();
        let _ = std::fs::remove_file(self.discard_dir().join(format!("{id}.witness")));
        finish_stop();
        let _ = std::fs::remove_file(self.discard_dir().join(format!("{id}.json")));
    }

    /// The second witness of a quarantine's identity (Q1b), apart from its
    /// record: one line, its device and inode, then its name. Written with
    /// the record, before the move; read when the record cannot be.
    fn write_witness(&self, id: &str, record: &DiscardRecord) -> Result<(), AppError> {
        use std::io::Write as _;
        let dir = self.discard_dir();
        std::fs::create_dir_all(&dir).map_err(failed)?;
        let path = dir.join(format!("{id}.witness"));
        let temporary = dir.join(format!("{id}.witness-tmp"));
        {
            let mut file = std::fs::File::create(&temporary).map_err(failed)?;
            write!(
                file,
                "{} {}\n{}\n",
                record.identity.0, record.identity.1, record.quarantine
            )
            .map_err(failed)?;
            file.sync_all().map_err(failed)?;
        }
        #[cfg(test)]
        if WITNESS_TMP_STOP.with(std::cell::Cell::get) {
            panic!("stopped with the witness written aside (a test)");
        }
        std::fs::rename(&temporary, &path).map_err(failed)?;
        Ok(())
    }

    /// Each witness that can be read: the quarantine's identity and name,
    /// and the id it shares with its record.
    fn witnesses(&self) -> Vec<((u64, u64), String, String)> {
        let Ok(entries) = std::fs::read_dir(self.discard_dir()) else {
            return Vec::new();
        };
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "witness"))
            .filter_map(|path| {
                let id = path.file_stem()?.to_str()?.to_string();
                let text = std::fs::read_to_string(&path).ok()?;
                let (first, rest) = text.split_once('\n')?;
                let (dev, ino) = first.split_once(' ')?;
                let name = rest.strip_suffix('\n')?;
                Some(((dev.parse().ok()?, ino.parse().ok()?), name.to_string(), id))
            })
            .collect()
    }

    /// The records left, and the ids of those that cannot be read.
    fn discards_read(&self) -> (Vec<(String, DiscardRecord)>, Vec<String>) {
        let Ok(entries) = std::fs::read_dir(self.discard_dir()) else {
            return (Vec::new(), Vec::new());
        };
        let mut read = Vec::new();
        let mut unreadable = Vec::new();
        for path in entries.flatten().map(|entry| entry.path()) {
            let Some(id) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            if path.extension().is_none_or(|ext| ext != "json") {
                continue;
            }
            match std::fs::read(&path)
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            {
                Some(record) => read.push((id.to_string(), record)),
                None => unreadable.push(id.to_string()),
            }
        }
        (read, unreadable)
    }

    fn discards(&self) -> Vec<(String, DiscardRecord)> {
        self.discards_read().0
    }

    /// Whether `path` is the quarantine a readable record names, still the
    /// entry it recorded (its identity), on a way that holds no `.git`.
    fn journaled_quarantine(&self, path: &str) -> bool {
        let parents_ok = path
            .split('/')
            .collect::<Vec<_>>()
            .split_last()
            .is_some_and(|(_, before)| {
                before.iter().all(|part| {
                    !part.is_empty()
                        && *part != "."
                        && *part != ".."
                        && !crate::code::git_names::is_dotgit(part)
                })
            });
        if !parents_ok {
            return false;
        }
        let Some(identity) = ReadRoot::open(&self.folder)
            .ok()
            .and_then(|reader| reader.identity(path))
        else {
            return false;
        };
        // By its record, or by its second witness when the record cannot
        // be read (Q1b): the identity either holds, never the name's shape.
        self.discards()
            .iter()
            .any(|(_, record)| record.quarantine == path && record.identity == identity)
            || self
                .witnesses_heard()
                .iter()
                .any(|(witnessed, name, _)| name == path && *witnessed == identity)
    }

    /// The witnesses that count (W): each one whose own record (the same
    /// id) is there and cannot be read. A witness with no record, or whose
    /// record can be read, is never heard: the record is the authority.
    fn witnesses_heard(&self) -> Vec<((u64, u64), String, String)> {
        let unreadable = self.discards_read().1;
        self.witnesses()
            .into_iter()
            .filter(|(_, _, id)| unreadable.contains(id))
            .collect()
    }

    /// The witnesses never heard: with no record of their id, or one that
    /// can be read and names another quarantine. Named, never received.
    pub(crate) fn stray_witnesses(&self) -> Vec<String> {
        let (records, unreadable) = self.discards_read();
        self.witnesses()
            .into_iter()
            .filter(|(identity, name, id)| {
                if unreadable.contains(id) {
                    return false;
                }
                !records.iter().any(|(own, record)| {
                    own == id && record.quarantine == *name && record.identity == *identity
                })
            })
            .map(|(_, _, id)| id)
            .collect()
    }

    /// The id of the witness that names the quarantine at `path` now (its
    /// record and witness end with the gesture that removes it).
    fn witnessed_by(&self, path: &str) -> Option<String> {
        let identity = ReadRoot::open(&self.folder).ok()?.identity(path)?;
        self.witnesses_heard()
            .into_iter()
            .find(|(witnessed, name, _)| name == path && *witnessed == identity)
            .map(|(_, _, id)| id)
    }

    /// The quarantine names of the `discard-git` still journaled: the walk
    /// leaves them out by these names, never by their shape.
    pub(crate) fn pending_quarantines(&self) -> Vec<String> {
        self.discards()
            .into_iter()
            .map(|(_, record)| record.quarantine)
            .collect()
    }

    /// Settles each `discard-git` a stop left (at the next snapshot, before
    /// its walk): archived, its quarantine is emptied (compared with the
    /// archive, by descriptor); not archived, it goes back to its name when
    /// the name is free. Returns the `.git` paths to name either way; one
    /// that cannot be settled now stays journaled (and out of the walk).
    pub(crate) fn settle_discards(&self) -> Settled {
        let mut named = Vec::new();
        let mut left = Vec::new();
        let (records, unreadable) = self.discards_read();
        for (id, record) in records {
            let Ok(reader) = ReadRoot::open(&self.folder) else {
                continue;
            };
            let in_quarantine = reader.identity(&record.quarantine) == Some(record.identity);
            if !in_quarantine {
                // Never moved, or moved on by something else: nothing to
                // settle. Named when it is no longer at its name.
                if reader.identity(&record.path) != Some(record.identity) {
                    named.push(record.path.clone());
                }
                self.finish_discard(&id);
                continue;
            }
            named.push(record.path.clone());
            let Ok(root) = self.fenced_root() else {
                // Given back to the walk all the same (A3): never out of it
                // past the gesture.
                self.finish_discard(&id);
                left.push(record.quarantine.clone());
                continue;
            };
            let settled = match &record.archive {
                Some(pin) => self
                    .git(&[
                        "rev-parse",
                        "--verify",
                        &format!("{}{pin}", super::REF_ROOT),
                    ])
                    .ok()
                    .and_then(|tree| {
                        let tree = String::from_utf8_lossy(&tree).trim().to_string();
                        self.archived_shas(&tree).ok()
                    })
                    .is_some_and(|expected| {
                        let same = |rel: &str, old: &Old| {
                            let bytes = match old {
                                Old::File(bytes) | Old::Executable(bytes) => bytes,
                                Old::Link(target) => target,
                                _ => return false,
                            };
                            expected.get(rel) == Some(&super::super::journal::blob_sha(bytes))
                        };
                        let emptied = if record.folder {
                            root.empty_held(&record.quarantine, record.identity, &mut |rel, old| {
                                same(rel, old)
                            })
                        } else {
                            root.remove_held_file(&record.quarantine, record.identity, &mut |old| {
                                same(".git", old)
                            })
                        };
                        emptied.is_ok()
                    }),
                None => {
                    matches!(reader.kind(&record.path), Ok(Kind::Missing))
                        && root
                            .move_entry(&record.quarantine, &record.path, record.identity)
                            .is_ok()
                }
            };
            // Settled or not, the record ends here (A3): a quarantine is out
            // of the walk only during the gesture. What stays of it (changed
            // since it was archived, or neither emptied nor put back) is
            // given back to the walk as an ordinary folder, named where it
            // stands: the `.git` of someone else, checked by its identity,
            // never fenced.
            self.finish_discard(&id);
            let stands = matches!(
                reader.kind(&record.quarantine),
                Ok(Kind::Folder | Kind::File)
            );
            if !settled || stands {
                left.push(record.quarantine.clone());
            }
        }
        // A witness left without its record (its records all ended above,
        // save those that cannot be read) is never heard (W): set aside,
        // kept and never read again, and its quarantine named once where
        // it stands, an ordinary folder of the walk (X1).
        left.extend(self.set_aside_strays());
        // What a person's `set-aside-discard` gave back: named once.
        left.extend(self.given_back());
        Settled {
            named,
            left,
            unreadable,
        }
    }

    /// Moves each witness never heard to `discards/set-aside/`. Returns
    /// the quarantine names they witnessed.
    fn set_aside_strays(&self) -> Vec<String> {
        let strays = self.stray_witnesses();
        if strays.is_empty() {
            return Vec::new();
        }
        let witnessed: Vec<(String, String)> = self
            .witnesses()
            .into_iter()
            .map(|(_, name, id)| (id, name))
            .collect();
        let aside = self.discard_dir().join(SET_ASIDE);
        if std::fs::create_dir_all(&aside).is_err() {
            return Vec::new();
        }
        let mut names = Vec::new();
        for id in strays {
            let name = format!("{id}.witness");
            if std::fs::rename(self.discard_dir().join(&name), aside.join(&name)).is_err() {
                continue;
            }
            if let Some((_, quarantine)) = witnessed.iter().find(|(own, _)| *own == id) {
                names.push(quarantine.clone());
            }
        }
        names
    }

    /// The person's decision on a record of `discard-git` that cannot be
    /// read (X1): the record, its witness and its witness written aside
    /// move to `discards/set-aside/` (kept, never read again). The
    /// quarantine it covered is then an ordinary folder of the walk, named
    /// once at the next snapshot (its witness says where, when it can be
    /// read), and rewinds take away and put back again. Refused for an id
    /// with no record, or one that can be read (the opening settles it).
    pub(crate) fn set_aside_discard(&self, id: &str) -> Result<Vec<std::path::PathBuf>, AppError> {
        let unreadable = self.discards_read().1;
        let well_formed = !id.is_empty()
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if !well_formed || !unreadable.iter().any(|own| own == id) {
            let message = if unreadable.is_empty() {
                crate::tr!("No record of discard-git here is unreadable, so nothing was set aside.")
            } else {
                crate::tr!(
                    "No record of discard-git that cannot be read has this id ({id}), so nothing was set aside. The records that cannot be read: {ids}.",
                    id = id,
                    ids = unreadable.join(", ")
                )
            };
            let mut refused = AppError::new("code_timeline_discard_not_unreadable", message);
            refused.details = Some(serde_json::json!({ "unreadable": unreadable }));
            return Err(refused);
        }
        let given = self
            .witnesses()
            .into_iter()
            .find(|(_, _, own)| own == id)
            .map(|(_, name, _)| name);
        let aside = self.discard_dir().join(SET_ASIDE);
        std::fs::create_dir_all(&aside).map_err(failed)?;
        if let Some(name) = &given {
            let path = self.discard_dir().join(format!("{id}.given"));
            std::fs::write(&path, format!("{name}\n")).map_err(failed)?;
        }
        let mut moved = Vec::new();
        // The record last: a stop before it leaves the record as it was,
        // and the gesture can be made again.
        for name in [
            format!("{id}.witness-tmp"),
            format!("{id}.witness"),
            format!("{id}.json"),
        ] {
            let from = self.discard_dir().join(&name);
            if !from.exists() {
                continue;
            }
            let to = aside.join(&name);
            std::fs::rename(&from, &to).map_err(failed)?;
            moved.push(to);
        }
        Ok(moved)
    }

    /// The quarantines a `set-aside-discard` gave back, read once.
    fn given_back(&self) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(self.discard_dir()) else {
            return Vec::new();
        };
        let mut names = Vec::new();
        for path in entries.flatten().map(|entry| entry.path()) {
            if path.extension().is_none_or(|ext| ext != "given") {
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(&path) {
                if let Some(name) = text.strip_suffix('\n').filter(|name| !name.is_empty()) {
                    names.push(name.to_string());
                }
            }
            let _ = std::fs::remove_file(&path);
        }
        names
    }
}

/// Where witnesses never heard and records set aside by the person are
/// kept (never read again).
const SET_ASIDE: &str = "set-aside";
