//! The index fed by the app's own walk, and the store's batch reads and
//! writes (ADR-0124, addendum "a rewind never destroys what the store does
//! not have; the index is fed by the walk").
//!
//! Git never walks the folder for a snapshot. The app walks it once
//! (`Root::survey`, through descriptors), and hands git the list of what it
//! met: every file the index already tracks (git refreshes it, or records
//! it gone), every new file no rule ignores (filtered by `git check-ignore`
//! over that same list), and every new file ignored since the start, when
//! the rules are frozen. A folder that cannot be read is never gone into
//! and never grouped with its readable siblings: what it held keeps its
//! last recorded version, and it is named on its own. No pattern is ever
//! written for it, so twenty thousand of them cost git nothing.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::process::Command;
use std::sync::MutexGuard;
use std::time::Instant;

use super::frozen::{Frozen, LeftOut, LeftOutWhy};
use super::{
    failed, past_deadline, run_within, split_nul, stdout_of, Store, TreeEntry, MAX_UNTRACKED_BYTES,
    REBUILT_DIRS,
};
use crate::domain::types::AppError;

#[cfg(test)]
thread_local! {
    /// The index is not read back after the add (tests only: the walk's
    /// rule is then the guard left).
    pub(crate) static TEST_NO_POSTCONDITION: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The most blob bytes one `cat-file --batch` reads at once.
const BATCH_BYTES: u64 = 256 * 1024 * 1024;

/// Git's empty tree (known to every git, written or not).
pub(crate) const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// How long a content kept aside stays pinned (`kept/`): beyond, the
/// maintenance unpins it and a later `gc` may drop it.
pub(crate) const KEPT_FOR: std::time::Duration = std::time::Duration::from_secs(30 * 24 * 3600);

/// A content the store keeps aside (`Store::keep_pinned`): its id, the
/// name it belongs at, its entry, and when it was kept (seconds).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Kept {
    pub id: String,
    pub name: String,
    #[serde(skip)]
    pub entry: TreeEntry,
    pub at: u64,
}

/// What one walk-fed add recorded and left out.
pub(super) struct Walked {
    pub left_out: Vec<LeftOut>,
    /// Git said something on its error stream while it succeeded: what it
    /// said is never read (a name can be made to read like anything), but
    /// the step is not sure.
    pub said: bool,
    /// Repositories found nested by the walk (a `.git` that is one).
    pub nested: BTreeSet<String>,
}

impl Store {
    /// The store's guard, waited for no later than `deadline` (another
    /// snapshot, a council capture, a prune of a store nobody follows):
    /// past it, the snapshot fails rather than run late.
    pub(super) fn guard_until(
        &self,
        deadline: Instant,
        first: bool,
    ) -> Result<MutexGuard<'_, ()>, AppError> {
        loop {
            match self.lock.try_lock() {
                Ok(guard) => return Ok(guard),
                Err(std::sync::TryLockError::Poisoned(poisoned)) => {
                    return Ok(poisoned.into_inner())
                }
                Err(std::sync::TryLockError::WouldBlock) => {}
            }
            if Instant::now() >= deadline {
                return Err(past_deadline(first));
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// The rebuilt folders the person's repository tracks a file in,
    /// followed all the same (`Store::write_excludes` writes each as a
    /// negation, `!/<folder>/`).
    pub(super) fn followed_rebuilt(&self) -> BTreeSet<String> {
        let Ok(text) = std::fs::read_to_string(self.git_dir.join("info/exclude")) else {
            return BTreeSet::new();
        };
        text.lines()
            .filter_map(|line| line.strip_prefix("!/")?.strip_suffix('/'))
            .map(|pattern| {
                let mut name = String::new();
                let mut escaped = false;
                for ch in pattern.chars() {
                    if ch == '\\' && !escaped {
                        escaped = true;
                        continue;
                    }
                    escaped = false;
                    name.push(ch);
                }
                name
            })
            .collect()
    }

    /// The names the index holds.
    pub(super) fn indexed(&self) -> Result<BTreeSet<String>, AppError> {
        let listed = self.git(&["ls-files", "-z"])?;
        Ok(split_nul(&listed).map(str::to_string).collect())
    }

    /// Of `names` (none tracked), those the rules ignore now, as git
    /// decides (`check-ignore` over the list, never a walk).
    fn ignored_among(&self, names: &[String]) -> Result<BTreeSet<String>, AppError> {
        if names.is_empty() {
            return Ok(BTreeSet::new());
        }
        // `check-ignore` refuses literal pathspecs, so each name is given
        // as `./name` (git at the top of the folder): a name that starts
        // with `:` is then never read as pathspec magic.
        let mut input = Vec::new();
        for name in names {
            input.extend_from_slice(b"./");
            input.extend_from_slice(name.as_bytes());
            input.push(0);
        }
        let mut command = self.shadow();
        command.env_remove("GIT_LITERAL_PATHSPECS").args([
            "check-ignore",
            "-z",
            "--stdin",
            "--no-index",
        ]);
        let output = run_within(&mut command, Some(&input), self.limit)?;
        // 1: nothing ignored, not a failure.
        if !output.status.success() && output.status.code() != Some(1) {
            return Err(failed("git could not read the ignore rules"));
        }
        Ok(split_nul(&output.stdout)
            .map(|name| name.strip_prefix("./").unwrap_or(name).to_string())
            .collect())
    }

    /// Whether the `.git` entry `entry` makes its folder a repository, as
    /// git takes one: a folder holding `HEAD`, or a `gitdir:` file. Read
    /// through descriptors.
    fn is_repository(&self, entry: &str) -> bool {
        use crate::code::confined::{Kind, ReadRoot};
        let Ok(root) = ReadRoot::open(&self.folder) else {
            return false;
        };
        match root.kind(entry) {
            Ok(Kind::Folder) => matches!(root.kind(&format!("{entry}/HEAD")), Ok(Kind::File)),
            Ok(Kind::File) => root
                .read(entry, 4096)
                .is_some_and(|bytes| bytes.starts_with(b"gitdir:")),
            _ => false,
        }
    }

    /// Feeds the index from `survey` (see the module): returns what it
    /// left out, and the repositories it found nested.
    pub(super) fn add_walked(
        &self,
        survey: &crate::code::confined::Survey,
        indexed: &BTreeSet<String>,
        nested: &BTreeSet<String>,
        frozen: Option<&Frozen>,
        limit: std::time::Duration,
    ) -> Result<Walked, AppError> {
        let nfc = crate::code::confined::nfc;
        let mut left_out = Vec::new();
        // A `.git` that is a repository nests its folder: nothing in it is
        // recorded (the person's own, at the top, is theirs to keep).
        let mut found = BTreeSet::new();
        for entry in &survey.git_entries {
            let Some((folder, leaf)) = entry.rsplit_once('/') else {
                continue;
            };
            // Git takes a folder for a repository by a `.git` spelled so,
            // nothing else: another spelling hides content, it nests none.
            // And only the person's: one the run made is recorded like the
            // rest (`Store::holds_nested`).
            if leaf == ".git"
                && !nested.contains(folder)
                && self.is_repository(entry)
                && self.holds_nested(&nfc(folder))
            {
                found.insert(nfc(folder));
            }
        }
        let all_nested: BTreeSet<String> = nested.union(&found).cloned().collect();
        // Every file, a nested repository's included: only its `.git` is
        // left out (the walk never goes into it).
        let _ = &all_nested;
        let walked: BTreeSet<String> = survey.files.iter().map(|name| nfc(name)).collect();
        let mut wanted: Vec<String> = Vec::new();
        let mut new: Vec<String> = Vec::new();
        for name in &walked {
            if indexed.contains(name) {
                wanted.push(name.clone());
            } else {
                new.push(name.clone());
            }
        }
        // A new file over the size threshold is left out (named), never
        // hashed: a model download is not something to keep a copy of.
        let mut large = self.large_files();
        let mut found_large = false;
        new.retain(|name| {
            let big = std::fs::symlink_metadata(self.folder.join(name))
                .is_ok_and(|meta| meta.is_file() && meta.len() > MAX_UNTRACKED_BYTES);
            if big {
                left_out.push(LeftOut {
                    path: name.clone(),
                    why: LeftOutWhy::Large,
                });
                if !name.chars().any(char::is_control) && large.insert(name.clone()) {
                    found_large = true;
                }
            }
            !big
        });
        if found_large {
            super::write_list(&self.dir.join(super::LARGE_FILE), &large)?;
            self.write_excludes()?;
        }
        let ignored = self.ignored_among(&new)?;
        for name in new {
            if !ignored.contains(&name) {
                wanted.push(name);
                continue;
            }
            // Ignored now, but not when the rules were frozen: whatever
            // rule the agent wrote since, it is recorded.
            let rebuilt = name.split('/').any(|part| REBUILT_DIRS.contains(&part));
            if frozen.is_some_and(|frozen| !frozen.covers(&name)) && !rebuilt {
                wanted.push(name);
            }
        }
        // What the index holds and the walk did not meet is gone, unless
        // the walk could not see it: under a folder it could not read, one
        // it did not go into, or a nested repository.
        let unseen: BTreeSet<String> = survey
            .unopenable
            .iter()
            .chain(survey.skipped.iter())
            .chain(survey.too_long.iter())
            .map(|folder| nfc(folder))
            .collect();
        // By its folders, from the top: as many lookups as it is deep.
        let hidden = |name: &str| {
            let mut at = 0;
            while let Some(slash) = name[at..].find('/') {
                if unseen.contains(&name[..at + slash]) {
                    return true;
                }
                at += slash + 1;
            }
            unseen.contains(name)
        };
        // The walk met every file and link it could see: an entry it did
        // not meet is gone, or is a folder or a fifo now, never a file to
        // read. It leaves the index without a look at the disk.
        let mut gone = Vec::new();
        for name in indexed {
            if !walked.contains(name) && !hidden(name) {
                gone.extend_from_slice(name.as_bytes());
                gone.push(0);
            }
        }
        if !gone.is_empty() {
            let mut command = self.shadow();
            command.args(["update-index", "--force-remove", "-z", "--stdin"]);
            stdout_of(run_within(&mut command, Some(&gone), limit)?)?;
        }
        // Git's own stat cache, read by the app: a file whose `lstat` is the
        // one the index recorded (inode, size, mtime, ctime: a write always
        // changes ctime), and not written in the same moment as the index
        // (git's "racy" case), is not given to git again. Only what changed
        // is hashed and written; the post-condition below still checks
        // every file the walk met.
        let to_add = self.changed_since_index(&wanted, indexed, survey);
        let (refused, said) = self.add_listed(to_add, limit)?;
        // The post-condition: everything the walk saw is in the index, or
        // named. Read back in one listing, whatever git's rules (a path it
        // drops in silence, exit 0, is caught here).
        let now = self.indexed()?;
        let refused_set: BTreeSet<&String> = refused.iter().collect();
        #[cfg(test)]
        let wanted: Vec<String> = if TEST_NO_POSTCONDITION.with(std::cell::Cell::get) {
            Vec::new()
        } else {
            wanted
        };
        for path in &wanted {
            if now.contains(path) || refused_set.contains(path) {
                continue;
            }
            // Gone since the walk: nothing to record, nothing missed. Any
            // other error (a path too long to stat) is not gone: named.
            if matches!(
                std::fs::symlink_metadata(self.folder.join(path)),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound
            ) {
                continue;
            }
            left_out.push(LeftOut {
                path: path.clone(),
                why: LeftOutWhy::NotAdded,
            });
        }
        for path in refused {
            left_out.push(LeftOut {
                path,
                why: LeftOutWhy::NotAdded,
            });
        }
        // A rewind's temporary not settled: never a file of the folder,
        // named (the next opening of the run settles it).
        for name in &survey.aside {
            left_out.push(LeftOut {
                path: nfc(name),
                why: LeftOutWhy::SetAside,
            });
        }
        // Each folder that cannot be read, or past the walk's depth, on its
        // own: what it held keeps its last recorded version.
        for folder in survey.unopenable.iter().chain(survey.too_long.iter()) {
            left_out.push(LeftOut {
                path: nfc(folder),
                why: LeftOutWhy::NotAdded,
            });
        }
        Ok(Walked {
            left_out,
            said,
            nested: found,
        })
    }

    /// `update-index --add --remove` over `paths`: a file is refreshed or
    /// added, a path gone is recorded gone. When git refuses, what it could
    /// not add is found on the disk, never in what git said: a path that no
    /// longer opens is set aside and the rest tried again, three times at
    /// most. A refusal no path explains fails the snapshot.
    /// Of `wanted`, what may differ from the store's index: new to it, or
    /// whose `lstat` in the walk is not the one it recorded, or recorded in
    /// the same moment the index was written. Everything when the index
    /// cannot be read.
    fn changed_since_index(
        &self,
        wanted: &[String],
        indexed: &BTreeSet<String>,
        survey: &crate::code::confined::Survey,
    ) -> Vec<String> {
        let path = self.index_path();
        let (Ok(bytes), Some(written)) = (
            std::fs::read(&path),
            std::fs::metadata(&path)
                .ok()
                .and_then(|meta| meta.modified().ok()),
        ) else {
            return wanted.to_vec();
        };
        let Some(entries) = super::super::git_index::entries(&bytes) else {
            return wanted.to_vec();
        };
        let nfc = crate::code::confined::nfc;
        let stats: std::collections::HashMap<String, crate::code::confined::FileStat> = survey
            .stats
            .iter()
            .map(|(name, stat)| {
                // An ASCII name is its own NFC (most of them): no copy made
                // through the normalizer.
                let key = if name.is_ascii() {
                    name.clone()
                } else {
                    nfc(name)
                };
                (key, *stat)
            })
            .collect();
        let split = |time: Option<std::time::SystemTime>| {
            time.and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|since| (since.as_secs(), since.subsec_nanos()))
        };
        let index_time = split(Some(written));
        wanted
            .iter()
            .filter(|name| {
                if !indexed.contains(*name) {
                    return true;
                }
                let (Some(entry), Some(found)) = (entries.get(*name), stats.get(*name)) else {
                    return true;
                };
                let mtime = split(found.modified);
                let same = mtime == Some((u64::from(entry.mtime.0), entry.mtime.1))
                    && split(found.changed) == Some((u64::from(entry.ctime.0), entry.ctime.1))
                    && (found.size & 0xffff_ffff) == u64::from(entry.size)
                    && (found.inode & 0xffff_ffff) == u64::from(entry.ino);
                // Racy: written no earlier than the index itself.
                let racy = match (mtime, index_time) {
                    (Some(file), Some(index)) => file >= index,
                    _ => true,
                };
                !same || racy
            })
            .cloned()
            .collect()
    }

    pub(super) fn add_listed(
        &self,
        mut paths: Vec<String>,
        limit: std::time::Duration,
    ) -> Result<(Vec<String>, bool), AppError> {
        #[cfg(test)]
        super::frozen::TEST_BEFORE_ADD.with(|hook| {
            if let Some(hook) = hook.borrow().as_ref() {
                hook();
            }
        });
        let mut refused = Vec::new();
        for _ in 0..3 {
            if paths.is_empty() {
                return Ok((refused, false));
            }
            let mut input = Vec::new();
            for path in &paths {
                input.extend_from_slice(path.as_bytes());
                input.push(0);
            }
            let mut command = self.shadow();
            // `--replace`: a file where a folder was (or the reverse) is
            // recorded as it now stands.
            command.args([
                "update-index",
                "--add",
                "--remove",
                "--replace",
                "-z",
                "--stdin",
            ]);
            let output = run_within(&mut command, Some(&input), limit)?;
            if output.status.success() {
                return Ok((refused, !output.stderr.is_empty()));
            }
            let before = paths.len();
            paths.retain(|path| match self.readable(path.as_bytes()) {
                super::checked::Readable::Gone | super::checked::Readable::Yes => true,
                super::checked::Readable::No => {
                    refused.push(path.clone());
                    false
                }
            });
            if paths.len() == before {
                break;
            }
        }
        Err(failed("git could not record the folder"))
    }

    /// The blobs `shas` name, read by one `git cat-file --batch` (per
    /// [`BATCH_BYTES`] of them), never one git per file. A sha the store
    /// does not have is absent from the result.
    pub(crate) fn blobs(&self, shas: &[String]) -> Result<HashMap<String, Vec<u8>>, AppError> {
        let unique: BTreeSet<&String> = shas.iter().collect();
        let mut sizes: Vec<(String, u64)> = Vec::new();
        {
            let mut input = Vec::new();
            for sha in &unique {
                input.extend_from_slice(sha.as_bytes());
                input.push(b'\n');
            }
            let mut command = self.shadow();
            command.args(["cat-file", "--batch-check"]);
            let out = stdout_of(run_within(&mut command, Some(&input), self.limit)?)?;
            for line in String::from_utf8_lossy(&out).lines() {
                let mut parts = line.split(' ');
                if let (Some(sha), Some("blob"), Some(size)) =
                    (parts.next(), parts.next(), parts.next())
                {
                    sizes.push((sha.to_string(), size.parse().unwrap_or(0)));
                }
            }
        }
        let mut found = HashMap::new();
        let mut batch: Vec<&(String, u64)> = Vec::new();
        let mut bytes = 0u64;
        let flush = |batch: &mut Vec<&(String, u64)>,
                     found: &mut HashMap<String, Vec<u8>>|
         -> Result<(), AppError> {
            if batch.is_empty() {
                return Ok(());
            }
            let mut input = Vec::new();
            for (sha, _) in batch.iter() {
                input.extend_from_slice(sha.as_bytes());
                input.push(b'\n');
            }
            let mut command = self.shadow();
            command.args(["cat-file", "--batch"]);
            let out = stdout_of(run_within(&mut command, Some(&input), self.limit)?)?;
            let mut at = 0usize;
            for (sha, size) in batch.iter() {
                let Some(end) = out[at..].iter().position(|byte| *byte == b'\n') else {
                    return Err(failed("git's blob listing ended early"));
                };
                at += end + 1;
                let size = usize::try_from(*size).map_err(failed)?;
                let Some(content) = out.get(at..at + size) else {
                    return Err(failed("git's blob listing ended early"));
                };
                found.insert(sha.clone(), content.to_vec());
                at += size + 1;
            }
            batch.clear();
            Ok(())
        };
        for entry in &sizes {
            if bytes + entry.1 > BATCH_BYTES && !batch.is_empty() {
                flush(&mut batch, &mut found)?;
                bytes = 0;
            }
            bytes += entry.1;
            batch.push(entry);
        }
        flush(&mut batch, &mut found)?;
        Ok(found)
    }

    /// The blob id git itself gives `bytes` at `name`, the attributes of
    /// `attributes` (a tree: the base's) applied, never the folder's (lot
    /// C8.1, pass 10: a file the base marks `text` or `eol`, normalized by
    /// git, never by a rule of the app's). Nothing is written.
    pub fn blob_id_as_git_adds(
        &self,
        name: &str,
        bytes: &[u8],
        attributes: &str,
    ) -> Result<String, AppError> {
        let mut command = self.shadow();
        command.env("GIT_ATTR_SOURCE", attributes);
        command.args(["hash-object", "--stdin"]);
        command.arg(format!("--path={name}"));
        let out = stdout_of(run_within(&mut command, Some(bytes), self.limit)?)?;
        let sha = String::from_utf8_lossy(&out).trim().to_string();
        if sha.len() != 40 {
            return Err(failed("git gave no blob id"));
        }
        Ok(sha)
    }

    /// Writes `bytes` into the store as a blob, and returns its name.
    pub(crate) fn keep_blob(&self, bytes: &[u8]) -> Result<String, AppError> {
        let mut command = self.shadow();
        command.args(["hash-object", "-w", "--stdin", "--no-filters"]);
        let out = stdout_of(run_within(&mut command, Some(bytes), self.limit)?)?;
        let sha = String::from_utf8_lossy(&out).trim().to_string();
        if sha.len() != 40 {
            return Err(failed("git kept no blob"));
        }
        Ok(sha)
    }

    /// Writes each of `blobs` into the store in one `git fast-import` (one
    /// process, however many), and returns their ids in order (computed
    /// here, the way git does).
    pub(crate) fn keep_blobs(&self, blobs: &[Vec<u8>]) -> Result<Vec<String>, AppError> {
        if blobs.is_empty() {
            return Ok(Vec::new());
        }
        let mut input = Vec::new();
        for bytes in blobs {
            input.extend_from_slice(format!("blob\ndata {}\n", bytes.len()).as_bytes());
            input.extend_from_slice(bytes);
            input.push(b'\n');
        }
        input.extend_from_slice(b"done\n");
        let mut command = self.shadow();
        command.args(["fast-import", "--quiet", "--done"]);
        stdout_of(run_within(&mut command, Some(&input), self.limit)?)?;
        Ok(blobs
            .iter()
            .map(|bytes| super::super::journal::blob_sha(bytes))
            .collect())
    }

    /// `tree` with each name of `changes` set to its entry, or removed: one
    /// index of its own, read, edited in one `update-index`, written.
    pub(crate) fn tree_with_entries(
        &self,
        tree: &str,
        changes: &BTreeMap<String, Option<TreeEntry>>,
    ) -> Result<String, AppError> {
        let index = self
            .dir
            .join(format!("index.edit-{}", uuid::Uuid::new_v4().simple()));
        let with_index = |command: &mut Command| {
            command.env("GIT_INDEX_FILE", &index);
        };
        let result = (|| {
            self.git_with(&["read-tree", tree], with_index)?;
            let mut command = self.shadow();
            with_index(&mut command);
            command.args(["update-index", "-z", "--index-info"]);
            stdout_of(run_within(
                &mut command,
                Some(&index_info(changes)),
                self.limit,
            )?)?;
            let out = self.git_with(&["write-tree"], with_index)?;
            Ok(String::from_utf8_lossy(&out).trim().to_string())
        })();
        let _ = std::fs::remove_file(&index);
        result
    }

    /// Sets each name of `changes` in the store's own index, the walk's
    /// record of what it knows, as `tree_with_entries` sets it in a tree
    /// (RW): after a rewind, the index holds what the rewind's step holds,
    /// never the tree before it. Every reader of the index (the shape rule
    /// of Q1b, the rebuilt folders followed, the nested repositories)
    /// then reads the last tree. Under the store's guard.
    pub(crate) fn index_with_entries(
        &self,
        changes: &BTreeMap<String, Option<TreeEntry>>,
    ) -> Result<(), AppError> {
        let _guard = self.guard();
        if changes.is_empty() || !self.index_path().exists() {
            return Ok(());
        }
        let mut command = self.shadow();
        command.args(["update-index", "-z", "--index-info"]);
        stdout_of(run_within(
            &mut command,
            Some(&index_info(changes)),
            self.limit,
        )?)?;
        Ok(())
    }

    /// Writes `bytes` into the store as the content of `name` (`mode`), and
    /// pins it at once under a name of its own (`kept/<seconds>-<uuid>`),
    /// a one-entry tree that says where it belongs. Kept for
    /// [`KEPT_FOR`] (maintenance), whatever happens to the run.
    pub(crate) fn keep_pinned(
        &self,
        name: &str,
        mode: &str,
        bytes: &[u8],
    ) -> Result<(String, TreeEntry), AppError> {
        let sha = self.keep_blob(bytes)?;
        let entry = TreeEntry {
            mode: mode.to_string(),
            sha,
        };
        let mut one = BTreeMap::new();
        one.insert(name.to_string(), Some(entry.clone()));
        let tree = self.tree_with_entries(EMPTY_TREE, &one)?;
        let seconds = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        let id = format!("{seconds}-{}", uuid::Uuid::new_v4().simple());
        self.pin(&format!("kept/{id}"), &tree)?;
        Ok((id, entry))
    }

    /// Every content the store keeps aside, oldest first.
    pub fn kept(&self) -> Result<Vec<Kept>, AppError> {
        let refs = self.git(&[
            "for-each-ref",
            "--format=%(refname)",
            &format!("{}kept/", super::REF_ROOT),
        ])?;
        let mut found = Vec::new();
        for reference in String::from_utf8_lossy(&refs).lines() {
            let Some(id) = reference.strip_prefix(&format!("{}kept/", super::REF_ROOT)) else {
                continue;
            };
            let listed = self.git(&["ls-tree", "-r", "-z", reference])?;
            for line in split_nul(&listed) {
                let Some((meta, name)) = line.split_once('\t') else {
                    continue;
                };
                let mut meta = meta.split(' ');
                let (Some(mode), Some(_), Some(sha)) = (meta.next(), meta.next(), meta.next())
                else {
                    continue;
                };
                found.push(Kept {
                    id: id.to_string(),
                    name: name.to_string(),
                    entry: TreeEntry {
                        mode: mode.to_string(),
                        sha: sha.to_string(),
                    },
                    at: id
                        .split('-')
                        .next()
                        .and_then(|at| at.parse().ok())
                        .unwrap_or(0),
                });
            }
        }
        found.sort_by_key(|kept| kept.at);
        Ok(found)
    }

    /// Unpins what is kept aside since longer than [`KEPT_FOR`].
    pub(crate) fn expire_kept(&self) -> Result<(), AppError> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        for kept in self.kept()? {
            if now.saturating_sub(kept.at) > KEPT_FOR.as_secs() {
                self.unpin_prefix(&format!("kept/{}", kept.id))?;
            }
        }
        Ok(())
    }

    /// Puts a content kept aside (`id`) back at its name, by the rewind's
    /// way: exchanged with what stands there, which is itself kept aside
    /// first when the store does not have it, then settled. Returns the
    /// name, and the id of what was kept from the name, if anything.
    pub fn restore_kept(&self, id: &str) -> Result<(String, Option<String>), AppError> {
        use crate::code::confined::{Mode, New, Old, Verdict};
        let kept = self
            .kept()?
            .into_iter()
            .find(|kept| kept.id == id)
            .ok_or_else(|| {
                AppError::new(
                    "code_timeline_no_kept",
                    "No version is kept under that name. List them first.",
                )
            })?;
        let blobs = self.blobs(std::slice::from_ref(&kept.entry.sha))?;
        let bytes = blobs
            .get(&kept.entry.sha)
            .ok_or_else(|| failed("the kept version is gone"))?;
        let new = if kept.entry.mode == "120000" {
            New::Link(bytes)
        } else {
            New::File {
                bytes,
                mode: Mode::Executable(kept.entry.mode == "100755"),
            }
        };
        let root = self.fenced_root().map_err(failed)?;
        // The rewind's own checks: a plain name inside the folder, outside
        // every nested repository.
        let nested: BTreeSet<String> = self.nested().into_iter().collect();
        if !self.may_write(&root, &kept.name, &nested) {
            return Err(AppError::new(
                "code_timeline_kept_refused",
                "The kept version belongs inside a repository nested in the folder, so it was not put back.",
            ));
        }
        let leaf = kept.name.rsplit('/').next().unwrap_or(&kept.name);
        let side = crate::code::confined::temporary_for(leaf);
        let mut saved: Option<String> = None;
        let mut failure = false;
        let mut judge = |old: &Old| {
            let kept_now = match old {
                Old::Missing => return Verdict::Keep,
                Old::File(content) | Old::Executable(content) if content == bytes => {
                    return Verdict::Keep;
                }
                // What stands there is kept aside first, with its mode.
                Old::File(content) => self.keep_pinned(&kept.name, "100644", content),
                Old::Executable(content) => self.keep_pinned(&kept.name, "100755", content),
                Old::Link(target) => self.keep_pinned(&kept.name, "120000", target),
                _ => return Verdict::Undo,
            };
            match kept_now {
                Ok((id, _)) => {
                    saved.get_or_insert(id);
                    Verdict::Keep
                }
                Err(_) => {
                    failure = true;
                    Verdict::Undo
                }
            }
        };
        let replaced = root
            .replace(&kept.name, &side, &new, 256 * 1024 * 1024, &mut judge)
            .map_err(failed)?;
        if let Some(aside) = replaced.aside {
            aside
                .settle(256 * 1024 * 1024, &mut judge)
                .map_err(failed)?;
        }
        if failure || !replaced.stands {
            return Err(AppError::new(
                "code_timeline_kept_not_restored",
                "The kept version was not put back: what stands at its name could not be kept first.",
            ));
        }
        Ok((kept.name, saved))
    }

    /// Whether the store's configuration says the folder's file system
    /// ignores case (`core.ignorecase`, set by git when the store was made).
    pub(crate) fn ignores_case(&self) -> bool {
        self.git(&["config", "--get", "core.ignorecase"])
            .is_ok_and(|out| String::from_utf8_lossy(&out).trim() == "true")
    }
}

/// `changes` as `update-index -z --index-info` reads them: an entry set,
/// or a name removed.
fn index_info(changes: &BTreeMap<String, Option<TreeEntry>>) -> Vec<u8> {
    let mut input = Vec::new();
    for (name, entry) in changes {
        let line = match entry {
            Some(entry) => format!("{} {}\t{name}", entry.mode, entry.sha),
            None => format!("0 {}\t{name}", "0".repeat(40)),
        };
        input.extend_from_slice(line.as_bytes());
        input.push(0);
    }
    input
}
