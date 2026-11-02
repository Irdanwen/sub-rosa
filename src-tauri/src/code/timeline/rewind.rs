//! Returning the folder to a step (ADR-0124, addendum "a rewind never
//! destroys what the store does not have", 2026-11-02).
//!
//! Three rules hold every rewind, each on its own:
//!
//! 1. **A fresh, strict snapshot.** The rewind takes a snapshot of the
//!    folder first and reads its result itself: if it fails, the rewind is
//!    refused and touches nothing. No label decides this.
//! 2. **Compare at the moment of writing.** Each file is exchanged with
//!    what stands at its name in one step (`confined::Root::replace`), and
//!    what was set aside is compared then with the store's version of it
//!    in that fresh snapshot: anything else goes back in place, named
//!    `changed_since`.
//! 3. **Keep before destroying.** Whatever the rewind sets aside that the
//!    store does not already have is written into the store before it can
//!    go, and pinned with the rewind (`kept_in_store`).
//!
//! The rewind is a step of its own, built from its own writes (never from
//! a snapshot taken after them), so a rewind is undone by another.

use std::collections::{BTreeMap, BTreeSet};

use super::shadow::TreeEntry;
use super::{
    keep_reason, lock, now, AppError, Attribution, Keep, LeftOut, LeftOutWhy, RewindReport,
    RunTimeline, Step,
};
use crate::code::confined::{Mode, New, Old, Refusal, Root, Verdict};

/// The most of one file a rewind reads to compare and keep it.
const COMPARED: u64 = 256 * 1024 * 1024;

/// Barriers a test switches off one by one, to see each hold alone.
pub(crate) const CUT_FRESH: u8 = 1;
pub(crate) const CUT_COMPARE: u8 = 2;
pub(crate) const CUT_KEEP: u8 = 4;
pub(crate) const CUT_NOT_SEEN: u8 = 8;

#[cfg(test)]
thread_local! {
    /// The barriers switched off on this thread (tests only).
    pub(crate) static REWIND_CUTS: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

fn cut(barrier: u8) -> bool {
    #[cfg(test)]
    {
        REWIND_CUTS.with(|cuts| cuts.get() & barrier != 0)
    }
    #[cfg(not(test))]
    {
        let _ = barrier;
        false
    }
}

/// Git's name for `bytes` as a blob.
fn blob_sha(bytes: &[u8]) -> String {
    let mut hasher = sha1_smol::Sha1::new();
    hasher.update(format!("blob {}\0", bytes.len()).as_bytes());
    hasher.update(bytes);
    hasher.digest().to_string()
}

/// Whether what was set aside is exactly what the store has of the name
/// (`None`: nothing).
fn is_expected(old: &Old, expected: Option<&TreeEntry>) -> bool {
    match (old, expected) {
        (Old::Missing, None) => true,
        (Old::Link(target), Some(entry)) if entry.mode == "120000" => blob_sha(target) == entry.sha,
        (Old::File(bytes), Some(entry)) if entry.mode == "100644" || entry.mode == "100755" => {
            blob_sha(bytes) == entry.sha
        }
        _ => false,
    }
}

impl RunTimeline {
    /// What the rewind decides about an entry it set aside: the store's
    /// version goes (the first rule's snapshot said it is there); anything
    /// else is kept in the store first (third rule) and goes back (second
    /// rule). `differed` and `kept` say what was seen.
    fn judge(
        &self,
        old: &Old,
        want: Option<&TreeEntry>,
        differed: &mut bool,
        kept: &mut Option<TreeEntry>,
    ) -> Verdict {
        if is_expected(old, want) {
            return Verdict::Keep;
        }
        *differed = true;
        // Third rule: before it can go, it is in the store.
        if !cut(CUT_KEEP) {
            let saved = match old {
                Old::File(bytes) => self.store.keep_blob(bytes).map(|sha| {
                    Some(TreeEntry {
                        mode: "100644".to_string(),
                        sha,
                    })
                }),
                Old::Link(target) => self.store.keep_blob(target).map(|sha| {
                    Some(TreeEntry {
                        mode: "120000".to_string(),
                        sha,
                    })
                }),
                // Nothing stood there: nothing to keep.
                Old::Missing => Ok(None),
                // Not read whole: it can only go back.
                _ => return Verdict::Undo,
            };
            match saved {
                // The first content kept is the one pinned (a later one, a
                // write that landed meanwhile, is put back in place).
                Ok(Some(entry)) if kept.is_none() => *kept = Some(entry),
                Ok(_) => {}
                Err(_) => return Verdict::Undo,
            }
        }
        // Second rule: what is not the store's version goes back.
        if cut(CUT_COMPARE) {
            Verdict::Keep
        } else {
            Verdict::Undo
        }
    }

    /// Returns the folder to step `to`: every file that differs from that
    /// step's tree is put back (written, or removed when the step did not
    /// have it), except the files changed after it by hand, which keep the
    /// person's last version, and, unless `include_uncertain`, the files
    /// whose change after it is uncertain, which keep theirs too. See the
    /// module for the three rules.
    pub fn rewind(&self, to: u32, include_uncertain: bool) -> Result<RewindReport, AppError> {
        let mut state = self.lock_state();
        // A call that never ended is ended first.
        self.expire_locked(&mut state)?;
        if let Some(refusal) = self.rewind_refusal() {
            return Err(refusal);
        }
        // First rule: a snapshot taken now, whose own result is read. What
        // the person changed since the last step is recorded, as theirs.
        let mut unseen = false;
        let tree = match self.snapshot_as(&mut state, true) {
            Ok(tree) => tree,
            Err(error) => {
                tracing::warn!(code = %error.code, "timeline: a rewind's snapshot could not be taken");
                if !cut(CUT_FRESH) {
                    return Err(AppError::new(
                        "code_timeline_unseen",
                        "The folder could not be read just now, so nothing was put back. Try again in a moment.",
                    ));
                }
                unseen = true;
                state.last_tree.clone()
            }
        };
        if tree != state.last_tree {
            self.record_between(&mut state, &tree)?;
        }
        // Maintenance never unpins a run while it is being rewound.
        let _rewinding = lock::begin_rewind(&self.run_id);
        let steps = self.lock_view().steps.clone();
        let Some(target) = steps.iter().find(|step| step.n == to).cloned() else {
            return Err(AppError::new(
                "code_timeline_no_step",
                "This run has no such step.",
            ));
        };
        if !self.store.has_tree(&target.tree) {
            return Err(AppError::new(
                "code_timeline_step_gone",
                "This step is no longer kept: the timeline dropped it to stay within its size limit.",
            ));
        }
        let changes = self.store.diff(&target.tree, &state.last_tree)?;
        // What the snapshot named and could not record, whatever the reason
        // (a folder it could not read, a file over the size threshold, a
        // folder left out whole): the rewind did not see it, so leaves it.
        let mut not_seen: Vec<LeftOut> = state
            .left_out
            .iter()
            .filter(|left| !matches!(left.why, LeftOutWhy::Complained | LeftOutWhy::More))
            .cloned()
            .collect();
        if unseen {
            not_seen.push(LeftOut {
                path: ".".to_string(),
                why: LeftOutWhy::Failed,
            });
        }
        if cut(CUT_NOT_SEEN) {
            not_seen.clear();
        }
        let mut report = RewindReport {
            to,
            background_alive: self.is_followed().then(|| self.background_alive()),
            nested_repositories: self.store.nested(),
            not_seen,
            ..RewindReport::default()
        };
        // Each file goes back to the target, or to the last version the
        // person (or an uncertain writer) left after it.
        let mut sources: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for name in changes.keys() {
            if report
                .not_seen
                .iter()
                .any(|left| super::is_under(name, &left.path))
            {
                continue;
            }
            let keeper = steps
                .iter()
                .rev()
                .filter(|step| step.n > to && step.files.iter().any(|f| f == name))
                .filter_map(|step| {
                    keep_reason(step, name, include_uncertain).map(|why| (why, step))
                })
                .next();
            match keeper {
                None => sources
                    .entry(target.tree.clone())
                    .or_default()
                    .push(name.clone()),
                Some((why, step)) => {
                    match why {
                        Keep::Hand => report.kept_by_hand.push(name.clone()),
                        Keep::Uncertain => report.kept_uncertain.push(name.clone()),
                    }
                    if step.tree != state.last_tree {
                        sources
                            .entry(step.tree.clone())
                            .or_default()
                            .push(name.clone());
                    }
                }
            }
        }
        // What each name gets, and what the disk should hold of it now (the
        // store's version, in the fresh snapshot).
        let names: Vec<String> = sources.values().flatten().cloned().collect();
        let mut expected = self.store.entries(&state.last_tree, &names)?;
        let mut wanted: BTreeMap<String, Option<TreeEntry>> = BTreeMap::new();
        for (tree, names) in &sources {
            let then = self.store.entries(tree, names)?;
            for name in names {
                // A kept file already as its keeper left it is not touched.
                if *tree != target.tree && then.get(name) == expected.get(name) {
                    continue;
                }
                wanted.insert(name.clone(), then.get(name).cloned());
            }
        }
        // A name whose case alone changed, on a file system that ignores
        // case, is one file: written where it stands, then renamed.
        let mut renamed: BTreeMap<String, String> = BTreeMap::new();
        if self.store.ignores_case() {
            let gone: Vec<String> = wanted
                .iter()
                .filter(|(_, entry)| entry.is_none())
                .map(|(name, _)| name.clone())
                .collect();
            for from in gone {
                let twin = wanted
                    .iter()
                    .find(|(name, entry)| {
                        entry.is_some()
                            && **name != from
                            && name.to_lowercase() == from.to_lowercase()
                            && !expected.contains_key(*name)
                    })
                    .map(|(name, _)| name.clone());
                if let Some(to) = twin {
                    wanted.remove(&from);
                    if let Some(entry) = expected.get(&from).cloned() {
                        expected.insert(to.clone(), entry);
                    }
                    renamed.insert(to, from);
                }
            }
        }
        // Every blob to write, read by one batch.
        let shas: Vec<String> = wanted
            .values()
            .flatten()
            .filter(|entry| entry.mode != "160000")
            .map(|entry| entry.sha.clone())
            .collect();
        let blobs = self.store.blobs(&shas)?;
        let root = Root::open(self.store.folder()).map_err(super::shadow::failed)?;
        let nested: BTreeSet<String> = self.store.nested().into_iter().collect();
        // What the rewind writes, for its own step; what it kept in the
        // store that is not in place, pinned with it.
        let mut written: BTreeMap<String, Option<TreeEntry>> = BTreeMap::new();
        let mut kept: BTreeMap<String, TreeEntry> = BTreeMap::new();
        // What was set aside, settled once every file is written: a write
        // that reached a set-aside entry meanwhile is seen then.
        let mut asides = Vec::new();
        for (name, entry) in &wanted {
            if !self.store.may_write(&root, name, &nested) {
                report.refused.push(name.clone());
                continue;
            }
            let new = match entry {
                None => New::Missing,
                Some(entry) if entry.mode == "160000" => continue,
                Some(entry) => match blobs.get(&entry.sha) {
                    None => {
                        report.gone.push(name.clone());
                        continue;
                    }
                    Some(bytes) if entry.mode == "120000" => New::Link(bytes),
                    Some(bytes) => New::File {
                        bytes,
                        mode: Mode::Executable(entry.mode == "100755"),
                    },
                },
            };
            let on_disk = renamed.get(name).unwrap_or(name);
            let want = expected.get(name);
            let mut differed = false;
            let mut kept_here: Option<TreeEntry> = None;
            let outcome = root.replace(on_disk, &new, COMPARED, |old| {
                self.judge(old, want, &mut differed, &mut kept_here)
            });
            let outcome = outcome.map(|replaced| {
                if let Some(aside) = replaced.aside {
                    asides.push((name.clone(), aside));
                }
                replaced.stands
            });
            match outcome {
                Ok(true) => {
                    if let Some(from) = renamed.get(name) {
                        if root.rename_case(from, name).is_err() {
                            report.refused.push(name.clone());
                        }
                        written.insert(from.clone(), None);
                    }
                    match entry {
                        Some(_) => report.restored.push(name.clone()),
                        None => report.removed.push(name.clone()),
                    }
                    written.insert(name.clone(), entry.clone());
                    if differed {
                        report.changed_since.push(name.clone());
                    }
                }
                Ok(false) | Err(Refusal::FolderInTheWay) => {
                    report.changed_since.push(name.clone());
                }
                Err(_) => report.refused.push(name.clone()),
            }
            if let Some(entry) = kept_here {
                report.kept_in_store.push(name.clone());
                kept.insert(name.clone(), entry);
            }
        }
        // Every entry set aside is read again before it goes: a late write
        // to it is kept, put back in place, and the name is no longer the
        // rewind's.
        for (name, aside) in asides {
            let want = expected.get(&name);
            let mut differed = false;
            let mut kept_here: Option<TreeEntry> = None;
            let late = aside.settle(COMPARED, |old| {
                self.judge(old, want, &mut differed, &mut kept_here)
            });
            if matches!(late, Ok(true)) {
                written.remove(&name);
                report.restored.retain(|restored| *restored != name);
                report.removed.retain(|removed| *removed != name);
                if !report.changed_since.contains(&name) {
                    report.changed_since.push(name.clone());
                }
            }
            if let Some(entry) = kept_here {
                if !report.kept_in_store.contains(&name) {
                    report.kept_in_store.push(name.clone());
                }
                kept.entry(name).or_insert(entry);
            }
        }
        // The rewind's own step, from what it wrote.
        if !written.is_empty() {
            let tree = self.store.tree_with_entries(&state.last_tree, &written)?;
            if tree != state.last_tree {
                let files: Vec<String> = self
                    .store
                    .diff(&state.last_tree, &tree)?
                    .into_keys()
                    .collect();
                let before = state.last_tree.clone();
                let n = state.next_n;
                self.record(
                    &mut state,
                    Step {
                        n,
                        attribution: Attribution::Rewind,
                        tool_call_id: None,
                        tool_name: None,
                        args_digest: None,
                        strategy: None,
                        tree: tree.clone(),
                        before_tree: Some(before),
                        files,
                        uncertain: Vec::new(),
                        rewound_to: Some(to),
                        cost_usd: None,
                        at: now(),
                    },
                    None,
                );
                report.step = Some(n);
                state.last_tree = tree;
            }
        }
        if !kept.is_empty() {
            let kept: BTreeMap<String, Option<TreeEntry>> = kept
                .into_iter()
                .map(|(name, entry)| (name, Some(entry)))
                .collect();
            let tree = self.store.tree_with_entries(&state.last_tree, &kept)?;
            let at = report.step.unwrap_or(to);
            if let Err(error) = self
                .store
                .pin(&format!("runs/{}/kept-{at}", self.run_id), &tree)
            {
                tracing::warn!(code = %error.code, "timeline: what a rewind kept was not pinned");
            }
        }
        // What the rewind wrote is not the person's: the watcher's reports
        // of it are dropped.
        self.lock_attributor().forget_seen();
        Ok(report)
    }
}
