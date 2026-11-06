//! Returning the folder to a step (ADR-0124, addenda "a rewind never
//! destroys what the store does not have", 2026-11-02, and "a rewind that
//! stops is finished or undone at the next opening", 2026-11-03).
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
//!    `changed_since`. A volume that cannot exchange refuses the rewind
//!    before anything is written.
//! 3. **Keep before destroying.** Whatever the rewind sets aside that the
//!    store does not already have is written into the store and pinned at
//!    once (`kept/<id>`), before it can go (`kept_in_store`).
//!
//! And the rewind is resumable: before its first exchange it journals what
//! it is about to do (`journal`); a rewind that stops is settled at the
//! next opening of the run, and its writes are always a `Rewind` step. An
//! error after its first write returns what was done (`interrupted`), never
//! a bare error. Removals come first, the deepest first, then writes.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::journal::{self, Entry, Journal, Pending};
use super::shadow::TreeEntry;
use super::{
    keep_reason, lock, now, AppError, Attribution, Keep, LeftOut, LeftOutWhy, RewindReport,
    RunTimeline, State, Step,
};
use crate::code::confined::{Aside, Detached, Mode, New, Old, Refusal, Root, Settle, Verdict};

/// The most of one file a rewind reads to compare and keep it.
const COMPARED: u64 = 256 * 1024 * 1024;
/// The most descriptors the entries set aside may hold at once: past it,
/// they let go of theirs (and are opened again by name to be settled).
const DESCRIPTORS_AT_ONCE: usize = 64;

/// The entries a rewind set aside, kept until all are set aside (L): the
/// one place that bounds the descriptors they hold, for every loop.
#[derive(Default)]
struct SetAside {
    attached: Vec<(String, Aside)>,
    held: usize,
    detached: Vec<(String, Detached)>,
}

#[cfg(test)]
thread_local! {
    /// Runs when the second batch lets go of its descriptors (tests only:
    /// a late write into an entry of the first).
    pub(crate) static AT_SECOND_BATCH: std::cell::RefCell<Option<Box<dyn Fn()>>> =
        const { std::cell::RefCell::new(None) };
    pub(crate) static BATCHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl SetAside {
    fn keep(&mut self, name: &str, aside: Aside) {
        self.held += aside.descriptors();
        self.attached.push((name.to_string(), aside));
        if self.held >= DESCRIPTORS_AT_ONCE {
            self.let_go();
        }
    }

    /// The batch held lets go of its descriptors.
    fn let_go(&mut self) {
        for (name, aside) in self.attached.drain(..) {
            self.detached.push((name, aside.detach()));
        }
        self.held = 0;
        #[cfg(test)]
        {
            let batches = BATCHES.with(|batches| {
                batches.set(batches.get() + 1);
                batches.get()
            });
            if batches == 2 {
                AT_SECOND_BATCH.with(|hook| {
                    if let Some(hook) = hook.borrow_mut().take() {
                        hook();
                    }
                });
            }
        }
    }

    /// Every entry, in the order set aside.
    fn all(mut self) -> Vec<(String, Detached)> {
        if !self.attached.is_empty() {
            self.let_go();
        }
        self.detached
    }
}

/// Barriers a test switches off one by one, to see each hold alone.
pub(crate) const CUT_FRESH: u8 = 1;
pub(crate) const CUT_COMPARE: u8 = 2;
pub(crate) const CUT_KEEP: u8 = 4;
pub(crate) const CUT_NOT_SEEN: u8 = 8;

#[cfg(test)]
thread_local! {
    /// The barriers switched off on this thread (tests only).
    pub(crate) static REWIND_CUTS: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
    /// Stop the rewind at its n-th stop point (a panic, as a process
    /// killed there), and how many it passed (tests only).
    pub(crate) static STOP_AT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    pub(crate) static STOPS_PASSED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Recording the rewind's step fails (tests only).
    pub(crate) static FAIL_RECORD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
thread_local! {
    /// Runs after the journal is written and before the renames back
    /// (tests only: a `.git` swapped in that moment).
    pub(crate) static BEFORE_RENAMES: std::cell::RefCell<Option<Box<dyn Fn()>>> =
        const { std::cell::RefCell::new(None) };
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

/// A point where a test may stop the rewind as a killed process would.
fn stop_point() {
    #[cfg(test)]
    {
        let passed = STOPS_PASSED.with(|passed| {
            passed.set(passed.get() + 1);
            passed.get()
        });
        if STOP_AT.with(std::cell::Cell::get) == Some(passed) {
            panic!("the rewind stops at point {passed}");
        }
    }
}

/// Git's name for `bytes` as a blob.
fn blob_sha(bytes: &[u8]) -> String {
    journal::blob_sha(bytes)
}

/// Whether what was set aside is exactly what the store has of the name
/// (`None`: nothing).
fn is_expected(old: &Old, expected: Option<&TreeEntry>) -> bool {
    match (old, expected) {
        (Old::Missing, None) => true,
        (Old::Link(target), Some(entry)) if entry.mode == "120000" => blob_sha(target) == entry.sha,
        (Old::File(bytes) | Old::Executable(bytes), Some(entry))
            if entry.mode == "100644" || entry.mode == "100755" =>
        {
            blob_sha(bytes) == entry.sha
        }
        _ => false,
    }
}

/// What the rewind saw of one name while writing it.
#[derive(Default)]
struct Seen {
    differed: bool,
    /// The id of what it kept in the store, pinned at once.
    kept: Option<String>,
}

/// What a rewind is writing: its plan and what it did so far.
struct Writing<'a> {
    root: &'a Root,
    wanted: &'a BTreeMap<String, Option<TreeEntry>>,
    renamed: &'a BTreeMap<String, String>,
    expected: &'a BTreeMap<String, TreeEntry>,
    sides: &'a BTreeMap<String, String>,
    blobs: &'a HashMap<String, Vec<u8>>,
    nested: &'a BTreeSet<String>,
    /// The folders the target step has: a removal that empties one never
    /// takes it away (it would come back another folder, its mode and
    /// identity lost).
    standing: &'a BTreeSet<String>,
    /// What the rewind wrote, for its own step.
    written: BTreeMap<String, Option<TreeEntry>>,
    wrote_any: bool,
}

impl RunTimeline {
    /// What the rewind decides about an entry it set aside: the store's
    /// version goes (the first rule's snapshot said it is there); anything
    /// else is kept in the store and pinned at once (third rule) and goes
    /// back (second rule).
    fn judge(&self, name: &str, old: &Old, want: Option<&TreeEntry>, seen: &mut Seen) -> Verdict {
        stop_point();
        if is_expected(old, want) {
            return Verdict::Keep;
        }
        seen.differed = true;
        // Third rule: before it can go, it is in the store, pinned.
        if !cut(CUT_KEEP) {
            let saved = match old {
                Old::File(bytes) => self.store.keep_pinned(name, "100644", bytes).map(Some),
                Old::Executable(bytes) => self.store.keep_pinned(name, "100755", bytes).map(Some),
                Old::Link(target) => self.store.keep_pinned(name, "120000", target).map(Some),
                // Nothing stood there: nothing to keep.
                Old::Missing => Ok(None),
                // Not read whole: it can only go back.
                _ => return Verdict::Undo,
            };
            match saved {
                Ok(Some((id, _))) => {
                    seen.kept.get_or_insert(id);
                    stop_point();
                }
                Ok(None) => {}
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

    /// Writes or removes `name` (one exchange); returns what it set aside,
    /// to settle. A folder in the way is returned as such, to try again.
    fn write_one(
        &self,
        writing: &mut Writing<'_>,
        report: &mut RewindReport,
        name: &str,
    ) -> Result<Option<Aside>, Refusal> {
        let entry = writing.wanted.get(name).cloned().flatten();
        if !self.store.may_write(writing.root, name, writing.nested) {
            report.refused.push(name.to_string());
            report
                .refused_reasons
                .insert(name.to_string(), "nested_repository".to_string());
            return Ok(None);
        }
        let new = match &entry {
            None => New::Missing,
            Some(entry) if entry.mode == "160000" => return Ok(None),
            Some(entry) => match writing.blobs.get(&entry.sha) {
                None => {
                    report.gone.push(name.to_string());
                    return Ok(None);
                }
                Some(bytes) if entry.mode == "120000" => New::Link(bytes),
                Some(bytes) => New::File {
                    bytes,
                    mode: Mode::Executable(entry.mode == "100755"),
                },
            },
        };
        let on_disk = writing
            .renamed
            .get(name)
            .map_or(name, String::as_str)
            .to_string();
        let side = writing.sides.get(name).cloned().unwrap_or_default();
        let want = writing.expected.get(name);
        let mut seen = Seen::default();
        let replaced = writing
            .root
            .replace(&on_disk, &side, &new, COMPARED, |old| {
                self.judge(name, old, want, &mut seen)
            })?;
        writing.wrote_any = true;
        stop_point();
        if replaced.stands {
            if let Some(from) = writing.renamed.get(name) {
                if writing.root.rename_case(from, name).is_err() {
                    report.refused.push(name.to_string());
                }
                writing.written.insert(from.clone(), None);
            }
            match entry {
                Some(_) => report.restored.push(name.to_string()),
                None => report.removed.push(name.to_string()),
            }
            writing.written.insert(name.to_string(), entry);
        }
        if seen.differed && !report.changed_since.iter().any(|known| known == name) {
            report.changed_since.push(name.to_string());
        }
        if let Some(id) = seen.kept {
            report.kept_in_store.push(name.to_string());
            report.kept_ids.insert(name.to_string(), id);
        }
        // A removal takes away the folders it empties, from the deepest,
        // up to the first one the target step has.
        let climb = ancestors(name)
            .take_while(|folder| !writing.standing.contains(*folder))
            .count();
        Ok(replaced.aside.map(|aside| aside.climb_at_most(climb)))
    }

    /// Every entry set aside is read again before it goes: a late write
    /// to it is kept, put back in place, and the name is no longer the
    /// rewind's. Each is opened again by its name and settled only while it
    /// IS the one set aside; one that is no longer is kept where it is and
    /// named, never removed.
    fn settle_all(
        &self,
        writing: &mut Writing<'_>,
        report: &mut RewindReport,
        asides: Vec<(String, Detached)>,
    ) {
        for (name, aside) in asides {
            let want = writing.expected.get(&name);
            let mut seen = Seen::default();
            let settled = writing.root.settle_detached(aside, COMPARED, |old| {
                self.judge(&name, old, want, &mut seen)
            });
            stop_point();
            // A removal whose entry is no longer the one set aside: kept, the
            // name never removed. A write's: the name holds what the rewind
            // wrote (restored); what stood there before, set aside, changed
            // since and is kept apart, named (S6).
            let removal = writing.wanted.get(&name).is_some_and(Option::is_none);
            match settled {
                Ok(Settle::Done(true)) => {
                    writing.written.remove(&name);
                    report.restored.retain(|restored| *restored != name);
                    report.removed.retain(|removed| *removed != name);
                    if !report.changed_since.contains(&name) {
                        report.changed_since.push(name.clone());
                    }
                }
                Ok(Settle::Changed) if removal => {
                    writing.written.remove(&name);
                    report.removed.retain(|removed| *removed != name);
                    if !report.changed_since.contains(&name) {
                        report.changed_since.push(name.clone());
                    }
                }
                Ok(Settle::Changed) => {
                    if !report.aside_changed.contains(&name) {
                        report.aside_changed.push(name.clone());
                    }
                }
                Ok(Settle::Done(false)) => {}
                // Not settled (the way to it refused, an error): named, never
                // silent (S5). What was set aside stays where it is.
                Err(refusal) => {
                    if removal {
                        writing.written.remove(&name);
                        report.removed.retain(|removed| *removed != name);
                    }
                    report.not_settled.push(name.clone());
                    report
                        .refused_reasons
                        .insert(name.clone(), format!("not_settled: {refusal}"));
                }
            }
            if let Some(id) = seen.kept {
                if !report.kept_in_store.contains(&name) {
                    report.kept_in_store.push(name.clone());
                }
                report.kept_ids.entry(name).or_insert(id);
            }
        }
    }

    /// Removals first, the deepest first, then writes: every entry they
    /// set aside is kept, without its descriptors past a batch, and read
    /// again only once all of them are set aside (L): a late write to any
    /// of them is seen, whenever in the rewind it landed. Then they are
    /// settled (the folders removals empty go), and a write a folder
    /// blocked is tried once more, and named `refused` with its reason if
    /// it is still blocked.
    fn apply(&self, writing: &mut Writing<'_>, report: &mut RewindReport) {
        let mut removals: Vec<String> = writing
            .wanted
            .iter()
            .filter(|(_, entry)| entry.is_none())
            .map(|(name, _)| name.clone())
            .collect();
        removals.sort_by_key(|name| std::cmp::Reverse(name.matches('/').count()));
        let writes: Vec<String> = writing
            .wanted
            .iter()
            .filter(|(_, entry)| entry.is_some())
            .map(|(name, _)| name.clone())
            .collect();
        let mut kept = SetAside::default();
        for name in &removals {
            match self.write_one(writing, report, name) {
                Ok(Some(aside)) => kept.keep(name, aside),
                Ok(None) => {}
                Err(refusal) => refuse(report, name, &refusal),
            }
        }
        let mut blocked = Vec::new();
        for name in &writes {
            match self.write_one(writing, report, name) {
                Ok(Some(aside)) => kept.keep(name, aside),
                Ok(None) => {}
                Err(Refusal::FolderInTheWay) => blocked.push(name.clone()),
                Err(refusal) => refuse(report, name, &refusal),
            }
        }
        self.settle_all(writing, report, kept.all());
        let mut kept = SetAside::default();
        for name in &blocked {
            match self.write_one(writing, report, name) {
                Ok(Some(aside)) => kept.keep(name, aside),
                Ok(None) => {}
                Err(refusal) => refuse(report, name, &refusal),
            }
        }
        self.settle_all(writing, report, kept.all());
    }

    /// The rewind's own step, from what it wrote (never from a snapshot
    /// after it).
    fn record_rewind(
        &self,
        state: &mut State,
        to: u32,
        written: &BTreeMap<String, Option<TreeEntry>>,
        report: &mut RewindReport,
    ) -> Result<(), AppError> {
        stop_point();
        #[cfg(test)]
        if FAIL_RECORD.with(std::cell::Cell::get) {
            return Err(super::shadow::failed("injected by a test"));
        }
        if written.is_empty() {
            return Ok(());
        }
        let tree = self.store.tree_with_entries(&state.last_tree, written)?;
        if tree == state.last_tree {
            return Ok(());
        }
        // The index follows the step (RW): what the rewind wrote is known
        // to the next snapshot as it is to the last tree. Should it fail,
        // the next snapshot's walk still reads the disk; said.
        if let Err(error) = self.store.index_with_entries(written) {
            tracing::warn!(code = %error.code, "timeline: the index could not follow a rewind");
        }
        let files: Vec<String> = self
            .store
            .diff(&state.last_tree, &tree)?
            .into_keys()
            .collect();
        let before = state.last_tree.clone();
        let n = state.next_n;
        self.record(
            state,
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
        stop_point();
        Ok(())
    }

    /// Puts a version kept aside (`id`) back at its name, by the rewind's
    /// way and under its checks: refused while a call is open (it would
    /// fall in that call's window), and under the run's state, so no step
    /// is taken meanwhile. What it writes is the person's doing: the next
    /// snapshot records it as such.
    pub fn restore_kept(&self, id: &str) -> Result<(String, Option<String>), AppError> {
        let mut state = self.lock_state();
        self.expire_locked(&mut state)?;
        if let Some(refusal) = self.rewind_refusal() {
            return Err(refusal);
        }
        self.store.restore_kept(id)
    }

    /// The person's decision that the repository at `.git` now (and each
    /// nested repository's) is theirs (`Store::confirm_git`): under the
    /// run's state, refused while a call is open.
    pub fn confirm_git(&self) -> Result<super::shadow::git::GitKnown, AppError> {
        let mut state = self.lock_state();
        self.expire_locked(&mut state)?;
        if let Some(refusal) = self.rewind_refusal() {
            return Err(refusal);
        }
        self.store.confirm_git()
    }

    /// The person's gesture on a `.git` that is no repository of theirs
    /// (`Store::discard_git`): archived with the run, then taken away. Under
    /// the run's state, refused while a call is open.
    pub fn discard_git(
        &self,
        path: &str,
        unknown_origin: bool,
    ) -> Result<super::shadow::nested::Discarded, AppError> {
        let mut state = self.lock_state();
        self.expire_locked(&mut state)?;
        if let Some(refusal) = self.rewind_refusal() {
            return Err(refusal);
        }
        // The origins this session learnt, on disk first: one reading for
        // a run followed here and one taken up elsewhere.
        self.keep_missed(&state);
        super::discard_git(&self.store, &self.run_id, path, unknown_origin)
    }

    /// Sets aside the journals of this folder that cannot be read (the
    /// person decided: [`journal::set_aside_unreadable`]), under the run's
    /// state so no snapshot runs meanwhile, and refused while a call is
    /// open. The next snapshot records what they set aside as ordinary
    /// files.
    pub fn set_aside_journals(&self) -> Result<Vec<std::path::PathBuf>, AppError> {
        let mut state = self.lock_state();
        self.expire_locked(&mut state)?;
        if let Some(refusal) = self.rewind_refusal() {
            return Err(refusal);
        }
        journal::set_aside_unreadable(&self.store)
    }

    /// Sets aside a record of `discard-git` that cannot be read (the person
    /// decided: [`Store::set_aside_discard`]), under the run's state, and
    /// refused while a call is open. The quarantine it covered is an
    /// ordinary folder at the next snapshot, named once.
    pub fn set_aside_discard(&self, id: &str) -> Result<Vec<std::path::PathBuf>, AppError> {
        let mut state = self.lock_state();
        self.expire_locked(&mut state)?;
        if let Some(refusal) = self.rewind_refusal() {
            return Err(refusal);
        }
        self.store.set_aside_discard(id)
    }

    /// Returns the folder to step `to`: every file that differs from that
    /// step's tree is put back (written, or removed when the step did not
    /// have it), except the files changed after it by hand, which keep the
    /// person's last version, and, unless `include_uncertain`, the files
    /// whose change after it is uncertain, which keep theirs too. See the
    /// module for the three rules and the journal.
    pub fn rewind(&self, to: u32, include_uncertain: bool) -> Result<RewindReport, AppError> {
        self.rewind_with(to, include_uncertain, false)
    }

    /// [`Self::rewind`]; `keep_moved_repos`: what a call changed in a nested
    /// repository of the person's whose branch, index or commit moved during
    /// that call is kept as the call left it (by default it is undone like
    /// any change of the call, and the repository is named).
    pub fn rewind_with(
        &self,
        to: u32,
        include_uncertain: bool,
        keep_moved_repos: bool,
    ) -> Result<RewindReport, AppError> {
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
        // The person's git folder away from its place (moved, or replaced
        // by another): nothing is put back until it is back. Known by the
        // identity the run took when it opened, never by the name `.git`.
        // A repository of the person's the agent renamed, whole, goes back
        // to its name, AFTER every refusal, with the journal (below). Here,
        // only the plan: one whose folder and `.git` are still the ones kept
        // and whose name is free. Any other keeps refusing the rewind.
        let renames = self.plan_renames(&state);
        let left_out: Vec<LeftOut> = state
            .left_out
            .iter()
            .filter(|left| !renames.iter().any(|renamed| renamed.now == left.path))
            .cloned()
            .collect();
        if let Some(refused) = git_moved_refusal(&left_out, |path| self.store.moved_from(path)) {
            return Err(refused);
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
        // A stopped rewind whose journal cannot be read: what it set aside is
        // not known, so nothing is put back until the person decides (the
        // journal's place is in the error's details).
        let unreadable = journal::sides(&self.store).unreadable;
        if !unreadable.is_empty() {
            return Err(journal::unreadable_refusal(&unreadable));
        }
        // Never through the person's git folder, wherever it stands now.
        let root = self.store.fenced_root().map_err(super::shadow::failed)?;
        // Second rule's ground: a volume that cannot exchange two names in
        // one step (exFAT, FAT, SMB, some NFS) refuses the whole rewind,
        // before anything is written. Without descriptors (Windows) the
        // quarantine move stands in for it, and the report says so.
        let without_exchange = !cfg!(unix);
        if cfg!(unix) && !root.can_exchange() {
            return Err(AppError::new(
                "code_timeline_no_exchange",
                "This folder's disk cannot swap two files in one step, so nothing was put back.",
            ));
        }
        // A repository of the person's the agent renamed, whole, goes back
        // to its name first, AFTER every refusal, journaled; then a strict
        // snapshot sees it there, and its files go through this rewind like
        // any other (compared, exchanged, kept): nothing under its name is
        // taken as written without being written or compared.
        let renamed_step = self.put_back_renames(&mut state, to, &renames, &root)?;
        let renamed_back: Vec<String> = renames.iter().map(|r| r.now.clone()).collect();
        // The fence again, now that each folder is back at its name (a
        // folder away from it was held whole; at its name it is written).
        let root = if renames.is_empty() {
            root
        } else {
            self.store.fenced_root().map_err(super::shadow::failed)?
        };
        // A file under a renamed folder's name is the file the steps knew
        // under the name the agent gave it (`now`): the person's edit made
        // there is still theirs.
        let alias = |name: &str| -> Option<String> {
            renames.iter().find_map(|renamed| {
                name.strip_prefix(&format!("{}/", renamed.name))
                    .map(|rest| format!("{}/{rest}", renamed.now))
            })
        };
        let changes = self.store.diff(&target.tree, &state.last_tree)?;
        // What the target step's snapshot could not record (this session's
        // record; `None` when the run was taken up again since).
        // What the target step's snapshot hid: this session's record, or
        // the one kept with the run (K1b); `None` when the run began under
        // an earlier version that kept none.
        let step_hidden: Option<Vec<String>> = match self.lock_view().step_left_out.get(&to) {
            Some(left_out) => Some(super::hidden_folders(left_out)),
            None => state
                .hidden_from
                .is_some_and(|from| to >= from)
                .then(|| state.step_hidden.get(&to).cloned().unwrap_or_default()),
        };
        // What the snapshot named and could not record, whatever the reason
        // (a folder it could not read, a file over the size threshold, a
        // folder left out whole): the rewind did not see it, so leaves it.
        let mut not_seen: Vec<LeftOut> = state
            .left_out
            .iter()
            .filter(|left| {
                // Not what the snapshot could not see: a reason, or a nested
                // repository gone whose files ARE recorded (32nd pass).
                !matches!(
                    left.why,
                    LeftOutWhy::Complained
                        | LeftOutWhy::More
                        | LeftOutWhy::GitGone
                        | LeftOutWhy::GitChanged
                        | LeftOutWhy::GitPrintCut
                        // Only ever a reason: it hides nothing, and never
                        // freezes the rewind of the folder (X1).
                        | LeftOutWhy::DiscardStopped
                )
            })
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
            without_exchange,
            ..RewindReport::default()
        };
        // Each file goes back to the target, or to the last version the
        // person (or an uncertain writer) left after it.
        let mut sources: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (name, kind) in &changes {
            if report
                .not_seen
                .iter()
                .any(|left| super::is_under(name, &left.path))
            {
                continue;
            }
            // Recorded late (first seen under a folder a snapshot could not
            // read or left out): it may have been there at the step, so it
            // is never removed, even with the uncertain changes. Seen late,
            // kept; a later version of it may still go back to its first.
            // Only when its hidden folder already stood at the step (in its
            // tree, or left out by its snapshot): a folder the agent made
            // after it, then hid, is the run's, undone like the rest (K1).
            if *kind == super::shadow::ChangeKind::Added {
                if let Some(folder) = state.late.get(name) {
                    match self.stood_at(&target, folder, step_hidden.as_deref())? {
                        Some(true) => {
                            report.kept_late.push(name.clone());
                            continue;
                        }
                        Some(false) => {}
                        // Not known (a record an earlier version did not
                        // keep): never kept as seen late. Uncertain, named,
                        // and undone with the uncertain changes.
                        None => {
                            report.late_unproven.push(name.clone());
                            if !include_uncertain {
                                report.kept_uncertain.push(name.clone());
                                continue;
                            }
                        }
                    }
                }
            }
            // A call's change in a repository of the person's that moved
            // during that call (R1): undone and named, or kept when asked.
            let moved = steps
                .iter()
                .filter(|step| step.n > to && step.files.iter().any(|f| f == name))
                .filter_map(|step| state.repo_moved.get(&step.n))
                .flatten()
                .find(|folder| super::is_under(name, folder))
                .cloned();
            if moved.is_some() && keep_moved_repos {
                report.kept_moved_repo.push(name.clone());
                continue;
            }
            let known_as = alias(name);
            let keeper = steps
                .iter()
                .rev()
                .filter(|step| {
                    step.n > to
                        && step
                            .files
                            .iter()
                            .any(|f| f == name || known_as.as_deref() == Some(f.as_str()))
                })
                .filter_map(|step| {
                    keep_reason(step, name, include_uncertain).map(|why| (why, step))
                })
                .next();
            match keeper {
                None => {
                    if let Some(folder) = moved {
                        if !report.moved_repos.contains(&folder) {
                            report.moved_repos.push(folder);
                        }
                    }
                    sources
                        .entry(target.tree.clone())
                        .or_default()
                        .push(name.clone());
                }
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
            let mut asked = names.clone();
            asked.extend(names.iter().filter_map(|name| alias(name)));
            let then = self.store.entries(tree, &asked)?;
            for name in names {
                // A keeper's version under the name the agent gave it.
                let then_at = then.get(name).or_else(|| {
                    (*tree != target.tree)
                        .then(|| alias(name))
                        .flatten()
                        .and_then(|known_as| then.get(&known_as))
                });
                // A kept file already as its keeper left it is not touched.
                if *tree != target.tree && then_at == expected.get(name) {
                    continue;
                }
                wanted.insert(name.clone(), then_at.cloned());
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
        let nested: BTreeSet<String> = self.store.nested().into_iter().collect();
        // The journal, before the first exchange: what is about to be done,
        // the temporaries it will use, and the tree it means to leave,
        // pinned.
        let mut intended = wanted.clone();
        for from in renamed.values() {
            intended.insert(from.clone(), None);
        }
        let after = self.store.tree_with_entries(&state.last_tree, &intended)?;
        let id = uuid::Uuid::new_v4().simple().to_string();
        self.store.pin(&format!("rewinding/{id}"), &after)?;
        let mut sides = BTreeMap::new();
        let mut entries = Vec::new();
        for (name, entry) in &wanted {
            let on_disk = renamed.get(name).unwrap_or(name).clone();
            let leaf = on_disk.rsplit('/').next().unwrap_or(&on_disk).to_string();
            let side = crate::code::confined::temporary_for(&leaf);
            sides.insert(name.clone(), side.clone());
            entries.push(Entry {
                name: name.clone(),
                on_disk,
                side,
                before: expected.get(name).map(|entry| entry.sha.clone()),
                after: entry.as_ref().map(|entry| entry.sha.clone()),
            });
        }
        let journal = Journal {
            id: id.clone(),
            run: self.run_id.clone(),
            to,
            before: state.last_tree.clone(),
            after,
            entries,
            renamed: Vec::new(),
        };
        let path = match journal.write(&self.store) {
            Ok(path) => path,
            Err(error) => {
                let _ = self.store.unpin_prefix(&format!("rewinding/{id}"));
                return Err(error);
            }
        };
        stop_point();
        // The folders the target step has, on the way to each removal.
        let on_the_way: Vec<String> = wanted
            .iter()
            .filter(|(_, entry)| entry.is_none())
            .flat_map(|(name, _)| ancestors(name).map(str::to_string).collect::<Vec<_>>())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut standing: BTreeSet<String> = self
            .store
            .entries(&target.tree, &on_the_way)?
            .into_iter()
            .filter(|(_, entry)| entry.mode == "040000")
            .map(|(name, _)| name)
            .collect();
        // And the empty folders it had (the store records files only): kept
        // with the run (Q2). Not known (a run an earlier version began):
        // every folder on the way stands, the side that never takes one.
        // Past the record's cap (E), the same: and said.
        match state
            .hidden_from
            .filter(|from| to >= *from)
            .and_then(|_| state.empty.at(to))
        {
            Some(empty) => standing.extend(empty),
            None => {
                if !on_the_way.is_empty() {
                    report.empty_folders_unknown = true;
                }
                standing.extend(on_the_way.iter().cloned());
            }
        }
        let mut writing = Writing {
            root: &root,
            wanted: &wanted,
            renamed: &renamed,
            expected: &expected,
            sides: &sides,
            blobs: &blobs,
            nested: &nested,
            standing: &standing,
            written: BTreeMap::new(),
            wrote_any: false,
        };
        self.apply(&mut writing, &mut report);
        let written = std::mem::take(&mut writing.written);
        let wrote_any = writing.wrote_any;
        match self.record_rewind(&mut state, to, &written, &mut report) {
            Ok(()) => journal::finish(&self.store, &path, &id),
            Err(error) if !wrote_any => {
                journal::finish(&self.store, &path, &id);
                return Err(error);
            }
            // After a write, an error returns what was done, and what the
            // rewind wrote is recorded as its own at the next snapshot.
            Err(error) => {
                tracing::warn!(code = %error.code, "timeline: a rewind stopped after writing");
                report.interrupted = Some(error.message);
                state.rewind_pending = Some(Pending { to, id, path });
            }
        }
        report.renamed_back = renamed_back;
        if !report.moved_repos.is_empty() {
            report.moved_repos_note = Some(crate::tr!(
                "The repository {repositories} changed branch or commit during a call: its files were put back as before that call, even when that was your own git checkout. If it was yours, run your git command again, or rewind with --keep-moved-repos to keep them.",
                repositories = report.moved_repos.join(", ")
            ));
        }
        self.say_differs_from_commit(&written, &mut report);
        if report.step.is_none() {
            report.step = renamed_step;
        }
        // A rewind never takes a `.git` away: each foreign one is named, for
        // the person to remove in one gesture (`discard-git`). The person's
        // nested repositories whose `.git` is missing are said (never made
        // again).
        self.say_foreign_gits(&state, &mut report);
        self.say_missing_gits(&mut report);
        // What the rewind wrote is not the person's: the watcher's reports
        // of it are dropped.
        self.lock_attributor().forget_seen();
        Ok(report)
    }

    /// Puts each planned rename back (`plan_renames`), journaled first,
    /// each verified again by descriptor just before (its folder and its
    /// `.git` still the ones kept): one that fails undoes the ones made and
    /// refuses the rewind. Then a strict snapshot sees the folder as it
    /// stands, and what it shows under the renamed folders is the rewind's
    /// own step (observed, never assumed); anything else that changed is
    /// attributed as usual. The step's number, when one was taken.
    fn put_back_renames(
        &self,
        state: &mut State,
        to: u32,
        renames: &[super::shadow::git::Renamed],
        root: &Root,
    ) -> Result<Option<u32>, AppError> {
        if renames.is_empty() {
            return Ok(None);
        }
        let id = uuid::Uuid::new_v4().simple().to_string();
        let journal = Journal {
            id: id.clone(),
            run: self.run_id.clone(),
            to,
            before: state.last_tree.clone(),
            after: state.last_tree.clone(),
            entries: Vec::new(),
            renamed: renames
                .iter()
                .map(|renamed| (renamed.now.clone(), renamed.name.clone()))
                .collect(),
        };
        let path = journal.write(&self.store)?;
        #[cfg(test)]
        BEFORE_RENAMES.with(|hook| {
            if let Some(hook) = hook.borrow().as_ref() {
                hook();
            }
        });
        let mut done: Vec<&super::shadow::git::Renamed> = Vec::new();
        for renamed in renames {
            if !self.put_back_renamed(renamed) {
                for back in done.iter().rev() {
                    let _ = root.move_entry(&back.name, &back.now, back.folder);
                }
                journal::finish(&self.store, &path, &id);
                let mut refused = git_moved_refusal(
                    &[LeftOut {
                        path: renamed.now.clone(),
                        why: LeftOutWhy::GitMoved,
                    }],
                    |path| self.store.moved_from(path),
                )
                .unwrap_or_else(|| AppError::new("code_timeline_git_moved", "moved"));
                refused.details = Some(serde_json::json!({ "moved": [renamed.now.clone()] }));
                return Err(refused);
            }
            done.push(renamed);
        }
        let seen = self.snapshot_as(state, true);
        journal::finish(&self.store, &path, &id);
        let tree = seen?;
        let under = |path: &str| {
            renames.iter().any(|renamed| {
                super::is_under(path, &renamed.name) || super::is_under(path, &renamed.now)
            })
        };
        let changed = self.store.diff(&state.last_tree, &tree)?;
        let ours: Vec<String> = changed.into_keys().filter(|path| under(path)).collect();
        let mut step = None;
        if !ours.is_empty() {
            let now = self.store.entries(&tree, &ours)?;
            let seen: BTreeMap<String, Option<TreeEntry>> = ours
                .iter()
                .map(|path| (path.clone(), now.get(path).cloned()))
                .collect();
            let mut report = RewindReport::default();
            self.record_rewind(state, to, &seen, &mut report)?;
            step = report.step;
        }
        if tree != state.last_tree {
            self.record_between(state, &tree)?;
        }
        Ok(step)
    }

    /// Whether `folder` stood at the step `target`: in its tree, or under
    /// what its snapshot left out. Unknown (a run taken up again, its record
    /// of that snapshot gone): taken as standing, the side that keeps.
    /// `None` when not known: the target step's hidden folders were never
    /// kept (a run an earlier version began).
    fn stood_at(
        &self,
        target: &Step,
        folder: &str,
        hidden: Option<&[String]>,
    ) -> Result<Option<bool>, AppError> {
        if folder == "." {
            return Ok(Some(true));
        }
        if !self
            .store
            .entries(&target.tree, &[folder.to_string()])?
            .is_empty()
        {
            return Ok(Some(true));
        }
        Ok(hidden.map(|hidden| hidden.iter().any(|path| super::is_under(folder, path))))
    }

    /// The renames back a rewind can make: each repository of the person's
    /// the agent renamed, whose folder and `.git` are still the ones kept,
    /// and whose name is free.
    fn plan_renames(&self, state: &State) -> Vec<super::shadow::git::Renamed> {
        let Ok(root) = crate::code::confined::ReadRoot::open(self.store.folder()) else {
            return Vec::new();
        };
        state
            .renamed
            .iter()
            .filter(|renamed| {
                root.identity(&renamed.now) == Some(renamed.folder)
                    && root.identity(&format!("{}/.git", renamed.now)) == Some(renamed.git)
                    && matches!(
                        root.kind(&renamed.name),
                        Ok(crate::code::confined::Kind::Missing)
                    )
            })
            .cloned()
            .collect()
    }

    /// Moves one repository back to its name, verified again by descriptor
    /// just before: its `.git` still the one kept, then its folder (checked
    /// by `move_entry` itself), never over anything.
    /// Whether it went back (the refusal that follows says why not).
    fn put_back_renamed(&self, renamed: &super::shadow::git::Renamed) -> bool {
        let Ok(root) = self.store.fenced_root() else {
            return false;
        };
        root.identity(&format!("{}/.git", renamed.now)) == Some(renamed.git)
            && root
                .move_entry(&renamed.now, &renamed.name, renamed.folder)
                .is_ok()
    }

    /// Names, after a rewind, each nested repository of the person's whose
    /// folder stands and whose `.git` is missing: never made again.
    fn say_missing_gits(&self, report: &mut RewindReport) {
        let Ok(root) = crate::code::confined::ReadRoot::open(self.store.folder()) else {
            return;
        };
        for name in self.store.git_known().nested.keys() {
            if matches!(root.kind(name), Ok(crate::code::confined::Kind::Folder))
                && matches!(
                    root.kind(&format!("{name}/.git")),
                    Ok(crate::code::confined::Kind::Missing)
                )
            {
                report.nested_git_missing.push(name.clone());
            }
        }
    }

    /// The person's nested repositories where the rewind wrote a file away
    /// from what their index (their commit, once committed) holds: said,
    /// so `git status` there is no surprise (U3). Read from the index's
    /// bytes, never with git; an index that cannot be read says nothing.
    fn say_differs_from_commit(
        &self,
        written: &BTreeMap<String, Option<TreeEntry>>,
        report: &mut RewindReport,
    ) {
        if written.is_empty() {
            return;
        }
        let Ok(reader) = crate::code::confined::ReadRoot::open(self.store.folder()) else {
            return;
        };
        let mut differs: Vec<String> = Vec::new();
        let mut unread: Vec<String> = Vec::new();
        for folder in self.store.repo_states().into_keys() {
            let prefix = format!("{folder}/");
            let ours: Vec<(&String, &Option<TreeEntry>)> = written
                .iter()
                .filter(|(name, _)| name.starts_with(&prefix))
                .collect();
            if ours.is_empty() {
                continue;
            }
            let name = format!("{folder}/.git/index");
            if matches!(reader.kind(&name), Ok(crate::code::confined::Kind::Missing)) {
                continue;
            }
            // Past its bounds (a forged one), or unreadable: said, never
            // guessed.
            let Some(index) = reader
                .read(&name, super::git_index::INDEX_BYTES)
                .and_then(|bytes| super::git_index::blobs(&bytes))
            else {
                unread.push(folder);
                continue;
            };
            let away = ours.iter().any(|(name, entry)| {
                let inside = &name[prefix.len()..];
                index.get(inside) != entry.as_ref().map(|entry| &entry.sha)
            });
            if away {
                differs.push(folder);
            }
        }
        if !unread.is_empty() {
            report.unread_index_note = Some(crate::tr!(
                "The index of {repositories} could not be read: whether each one still matches its commit after the rewind is not said.",
                repositories = unread.join(", ")
            ));
            report.unread_index = unread;
        }
        if differs.is_empty() {
            return;
        }
        report.differs_from_commit_note = Some(crate::tr!(
            "The rewind put back files in {repositories} that differ from what was committed there: each repository now differs from its commit (git status shows it).",
            repositories = differs.join(", ")
        ));
        report.differs_from_commit = differs;
    }

    /// Names each `.git` that is no repository of the person's (`InsideGit`
    /// in the snapshot the rewind took): left in place, never removed, and
    /// said, for the person to remove in one gesture if it is not theirs.
    fn say_foreign_gits(&self, state: &State, report: &mut RewindReport) {
        let mut foreign: Vec<String> = state
            .left_out
            .iter()
            .filter(|left| left.why == LeftOutWhy::InsideGit)
            .map(|left| left.path.clone())
            .collect();
        foreign.sort();
        foreign.dedup();
        if foreign.is_empty() {
            return;
        }
        report.foreign_git_note = Some(crate::tr!(
            "A git repository appeared at {paths} during the work. It was not removed: if it is not yours, delete it (subrosa-code timeline discard-git).",
            paths = foreign.join(", ")
        ));
        report.foreign_git = foreign;
    }
}

/// The folders on the way to `name`, the deepest first.
fn ancestors(name: &str) -> impl Iterator<Item = &str> {
    let mut at = name.len();
    std::iter::from_fn(move || {
        let slash = name[..at].rfind('/')?;
        at = slash;
        Some(&name[..slash])
    })
}

/// Why a rewind is refused while a git folder that holds it (the person's,
/// or a nested repository's that predates the run or was confirmed) is away
/// from its place, or while the folder's repository is not verified: where,
/// and what to do. A foreign `.git` (`InsideGit`) never refuses it.
fn git_moved_refusal(
    left_out: &[LeftOut],
    moved_from: impl Fn(&str) -> Option<String>,
) -> Option<AppError> {
    if left_out
        .iter()
        .any(|left| left.why == LeftOutWhy::GitUnverified)
    {
        let mut refused = AppError::new(
            "code_timeline_git_unverified",
            crate::tr!(
                "This folder's git repository has not been verified since an update, so nothing was put back. If the .git there is yours, confirm it (subrosa-code timeline confirm-git), then rewind again."
            ),
        );
        refused.details = Some(serde_json::json!({ "action": "confirm_git" }));
        return Some(refused);
    }
    let moved: Vec<&str> = left_out
        .iter()
        .filter(|left| left.why == LeftOutWhy::GitMoved)
        .map(|left| left.path.as_str())
        .collect();
    if moved.is_empty() {
        return None;
    }
    // Where each kept repository went: the place it was kept at, and where
    // it stands now. Confirming adopts what is at the place, not this.
    let places: Vec<String> = moved
        .iter()
        .map(|now| match moved_from(now) {
            Some(from) if from != *now => {
                crate::tr!("{from} is now at {now}", from = from, now = now)
            }
            _ => (*now).to_string(),
        })
        .collect();
    let mut refused = AppError::new(
        "code_timeline_git_moved",
        crate::tr!(
            "A git folder of this folder was moved or replaced ({paths}), so nothing was put back. Put it back where it was and rewind again. Confirming the repository as it stands (subrosa-code timeline confirm-git) adopts the .git now at each name, not the one moved away: check first that each one is yours.",
            paths = places.join(", ")
        ),
    );
    refused.details = Some(serde_json::json!({ "moved": moved, "action": "confirm_git" }));
    Some(refused)
}

/// Names a refused write with its reason.
fn refuse(report: &mut RewindReport, name: &str, refusal: &Refusal) {
    report.refused.push(name.to_string());
    let reason = match refusal {
        Refusal::FolderInTheWay => "folder_in_the_way",
        Refusal::LinkOnTheWay => "link_on_the_way",
        Refusal::NotInside => "not_inside",
        Refusal::RepositoryGit => "repository_git",
        Refusal::Io(_) => "io",
    };
    report
        .refused_reasons
        .insert(name.to_string(), reason.to_string());
}
