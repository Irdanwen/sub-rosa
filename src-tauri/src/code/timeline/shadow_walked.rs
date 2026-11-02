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
    failed, is_inside_any, past_deadline, run_within, split_nul, stdout_of, Store, TreeEntry,
    MAX_UNTRACKED_BYTES, REBUILT_DIRS,
};
use crate::domain::types::AppError;

/// The most blob bytes one `cat-file --batch` reads at once.
const BATCH_BYTES: u64 = 256 * 1024 * 1024;

/// What one walk-fed add recorded and left out.
pub(super) struct Walked {
    pub left_out: Vec<LeftOut>,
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
        use crate::code::confined::{Kind, Root};
        let Ok(root) = Root::open(&self.folder) else {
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
            let Some((folder, _)) = entry.rsplit_once('/') else {
                continue;
            };
            if !nested.contains(folder) && self.is_repository(entry) {
                found.insert(nfc(folder));
            }
        }
        let all_nested: BTreeSet<String> = nested.union(&found).cloned().collect();
        let walked: BTreeSet<String> = survey
            .files
            .iter()
            .map(|name| nfc(name))
            .filter(|name| !is_inside_any(name, &all_nested))
            .collect();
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
            if !walked.contains(name) && !hidden(name) && !is_inside_any(name, &all_nested) {
                gone.extend_from_slice(name.as_bytes());
                gone.push(0);
            }
        }
        if !gone.is_empty() {
            let mut command = self.shadow();
            command.args(["update-index", "--force-remove", "-z", "--stdin"]);
            stdout_of(run_within(&mut command, Some(&gone), limit)?)?;
        }
        for path in self.add_listed(wanted, limit)? {
            left_out.push(LeftOut {
                path,
                why: LeftOutWhy::NotAdded,
            });
        }
        // Each folder that cannot be read, on its own: what it held keeps
        // its last recorded version.
        for folder in &survey.unopenable {
            left_out.push(LeftOut {
                path: nfc(folder),
                why: LeftOutWhy::NotAdded,
            });
        }
        Ok(Walked {
            left_out,
            nested: found,
        })
    }

    /// `update-index --add --remove` over `paths`: a file is refreshed or
    /// added, a path gone is recorded gone. When git refuses, what it could
    /// not add is found on the disk, never in what git said: a path that no
    /// longer opens is set aside and the rest tried again, three times at
    /// most. A refusal no path explains fails the snapshot.
    fn add_listed(
        &self,
        mut paths: Vec<String>,
        limit: std::time::Duration,
    ) -> Result<Vec<String>, AppError> {
        #[cfg(test)]
        super::frozen::TEST_BEFORE_ADD.with(|hook| {
            if let Some(hook) = hook.borrow().as_ref() {
                hook();
            }
        });
        let mut refused = Vec::new();
        for _ in 0..3 {
            if paths.is_empty() {
                return Ok(refused);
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
                return Ok(refused);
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
            let mut input = Vec::new();
            for (name, entry) in changes {
                let line = match entry {
                    Some(entry) => format!("{} {}\t{name}", entry.mode, entry.sha),
                    None => format!("0 {}\t{name}", "0".repeat(40)),
                };
                input.extend_from_slice(line.as_bytes());
                input.push(0);
            }
            let mut command = self.shadow();
            with_index(&mut command);
            command.args(["update-index", "-z", "--index-info"]);
            stdout_of(run_within(&mut command, Some(&input), self.limit)?)?;
            let out = self.git_with(&["write-tree"], with_index)?;
            Ok(String::from_utf8_lossy(&out).trim().to_string())
        })();
        let _ = std::fs::remove_file(&index);
        result
    }

    /// Whether the store's configuration says the folder's file system
    /// ignores case (`core.ignorecase`, set by git when the store was made).
    pub(crate) fn ignores_case(&self) -> bool {
        self.git(&["config", "--get", "core.ignorecase"])
            .is_ok_and(|out| String::from_utf8_lossy(&out).trim() == "true")
    }
}
