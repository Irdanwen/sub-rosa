//! Stops every process a jailed runtime started, not only its process group
//! (ADR-0140, D5).
//!
//! The runtime starts in a session of its own and its teardown kills that
//! process group. A process that left the group with `setsid()` (a server a
//! tool started in the background, say) would survive it, still under the
//! jail but no longer anyone's. So before the group is killed, the app
//! gathers every process descending from the runtime (parent links), every
//! process still in its session, and every process whose environment carries
//! the mark each jailed spawn passes down; then it kills them all.
//!
//! And, for what escapes those three (a double fork that leaves the session,
//! loses its parent and runs an Apple-signed program, whose environment the
//! system hides): every orphan whose profile is the jail's, whoever is
//! responsible for it, which the kernel tells by whether it may look up the
//! jail's marker service and not its canary, asked again until none is left; the system's services the app uses (WebKit's) run under
//! their own profiles and are spared, whatever their name or path.
//!
//! The sweep freezes (`SIGSTOP`) what it finds, with its whole process group
//! when that group lives in a session of the jail's own, looks again until
//! several passes in a row find nothing new or the deadline passes, then
//! kills what it froze and its groups: when it ended quietly, everything it
//! found is stopped, and a stopped process starts nothing. A process that
//! forks and exits in a loop changes pid faster than it can be asked about:
//! it is known by its pid and start time, a pass that asked about a process
//! gone meanwhile proves nothing, and its group, which does not change, is
//! what gets frozen. A frozen parent, unlike a killed one, keeps its
//! children its own until the next pass finds them. The marker is proper
//! to this installation, so a development build beside the installed app
//! neither sweeps nor is swept by the other.
//!
//! What stays open: a process that calls `setsid()` again at every fork,
//! faster than a pass, could outrun the freeze until the deadline. It keeps
//! the jail and none of the app's privacy grants. A jailed process cannot
//! change its profile, so it cannot stop answering as the jail's.

use std::collections::HashMap;
use std::sync::Mutex;

/// The variable that carries the mark.
pub(super) const JAIL_MARK_ENV: &str = "SUBROSA_JAIL_MARK";

/// The mark of each live jailed runtime, by its leader's pid.
static MARKS: Mutex<Option<HashMap<u32, String>>> = Mutex::new(None);

/// A new mark for one jailed spawn. It carries its birth (seconds and
/// microseconds since the epoch): nothing that carries it, nor anything a
/// sweep for it may touch, started before (the belt, see `Belt`), and a
/// record of an earlier run keeps that floor with the mark.
pub(super) fn new_mark() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format!(
        "jail-{}-{:06}-{}",
        now.as_secs(),
        now.subsec_micros(),
        super::random_token()
    )
}

/// The floor of a sweep for `mark`: its birth, less a second for a clock
/// that stepped. `None` for a mark without one (made before this format):
/// such a sweep signals nothing.
fn mark_floor(mark: &str) -> Option<(u64, u64)> {
    let mut parts = mark.strip_prefix("jail-")?.splitn(3, '-');
    let seconds: u64 = parts.next()?.parse().ok()?;
    let micros: u64 = parts.next()?.parse().ok()?;
    parts.next()?;
    (micros < 1_000_000).then_some((seconds.checked_sub(1)?, micros))
}

/// Remembers the mark of the runtime whose leader is `pid`.
pub(super) fn remember(pid: u32, mark: String) {
    let mut marks = MARKS.lock().unwrap_or_else(|e| e.into_inner());
    marks.get_or_insert_with(HashMap::new).insert(pid, mark);
}

/// The mark of the runtime whose leader is `pid`.
pub(super) fn mark_of(pid: u32) -> Option<String> {
    let marks = MARKS.lock().unwrap_or_else(|e| e.into_inner());
    marks.as_ref().and_then(|marks| marks.get(&pid).cloned())
}

/// What to kill with the jailed runtime whose leader is `pid`, gathered
/// before its group is killed (parents still alive): its descendants, the
/// processes of its session, and those carrying its mark. Empty for a
/// runtime that is not jailed. Forgets the mark.
pub(super) fn doomed_with(pid: u32) -> Doomed {
    let mark = {
        let mut marks = MARKS.lock().unwrap_or_else(|e| e.into_inner());
        marks.as_mut().and_then(|marks| marks.remove(&pid))
    };
    match mark {
        Some(mark) => Doomed {
            pids: gather(pid, &mark),
            mark: Some(mark),
        },
        None => Doomed::default(),
    }
}

/// The processes to kill with a jailed runtime.
#[derive(Debug, Default)]
pub(super) struct Doomed {
    pids: Vec<u32>,
    mark: Option<String>,
}

impl Doomed {
    /// Freezes them, and whatever carries the mark, descends from a frozen
    /// one or is an orphan under this installation's jail, until a pass
    /// finds nothing new; then kills them all. Returns how many.
    pub(super) fn kill(self) -> usize {
        let Some(mark) = self.mark else {
            return 0;
        };
        let floor = mark_floor(&mark);
        sweep(self.pids, Some(&mark), true, floor)
    }
}

/// Kills every process of this account whose environment carries `mark`
/// (a one-off reader's or a sign-in's leftovers), frozen first so none can
/// start another while the sweep runs.
pub(super) fn reap_mark(mark: &str) -> usize {
    sweep(Vec::new(), Some(mark), false, mark_floor(mark))
}

/// Kills every orphan under this installation's jail started since the
/// spawn that made `mark`: after a one-off reader, when no sandboxed
/// runtime is up to own them, and at the app's start for each runtime an
/// earlier run left a record of.
pub(super) fn reap_jailed_orphans(mark: &str) -> usize {
    sweep(Vec::new(), None, true, mark_floor(mark))
}

/// What a jailed runtime of an earlier run left behind, from its record:
/// what carries its mark and the jail's orphans started since. Nothing for
/// a runtime that was not jailed.
pub(super) fn reap_an_earlier_run(mark: Option<&str>) {
    if let Some(mark) = mark {
        reap_mark(mark);
        reap_jailed_orphans(mark);
    }
}

/// How long a sweep may chase processes that keep starting others.
#[cfg(target_os = "macos")]
const SWEEP_DEADLINE: std::time::Duration = std::time::Duration::from_secs(5);

/// How long after its start a process keeps what it is: past it, a no
/// about it is kept for the rest of the sweep.
#[cfg(target_os = "macos")]
const SETTLED: std::time::Duration = std::time::Duration::from_secs(1);

/// Whether a process that started at `started` is older than `SETTLED`.
#[cfg(target_os = "macos")]
fn settled(started: StartTime) -> bool {
    let start = std::time::UNIX_EPOCH
        + std::time::Duration::from_secs(started.0)
        + std::time::Duration::from_micros(started.1);
    std::time::SystemTime::now()
        .duration_since(start)
        .is_ok_and(|age| age >= SETTLED)
}

/// The deadline, which a test may shorten.
#[cfg(target_os = "macos")]
fn sweep_deadline() -> std::time::Duration {
    #[cfg(test)]
    if let Some(deadline) = TEST_DEADLINE.with(|deadline| deadline.get()) {
        return deadline;
    }
    SWEEP_DEADLINE
}

// Tests only: a shorter deadline, and a slow pass (a loaded machine).
#[cfg(all(test, target_os = "macos"))]
thread_local! {
    static TEST_DEADLINE: std::cell::Cell<Option<std::time::Duration>> =
        const { std::cell::Cell::new(None) };
    static SLOW_PASS: std::cell::Cell<std::time::Duration> =
        const { std::cell::Cell::new(std::time::Duration::ZERO) };
}

/// Passes in a row that find nothing new before a sweep ends.
#[cfg(target_os = "macos")]
const QUIET_PASSES: u32 = 4;

// How long a sweep waits after freezing, as a loaded machine would before
// its next pass (tests only).
#[cfg(all(test, target_os = "macos"))]
thread_local! {
    static PAUSE_BETWEEN_PASSES: std::cell::Cell<std::time::Duration> =
        const { std::cell::Cell::new(std::time::Duration::ZERO) };
}

// Tests only: run with each process a pass found, just before its group
// may be frozen (a member that dies in between).
#[cfg(all(test, target_os = "macos"))]
type FreezeHook = Option<Box<dyn FnMut(u32)>>;
#[cfg(all(test, target_os = "macos"))]
thread_local! {
    static BEFORE_THE_FREEZE: std::cell::RefCell<FreezeHook> =
        const { std::cell::RefCell::new(None) };
    // Tests only: run with each group just frozen (a member that escaped
    // the stop: one forking at that instant).
    static AFTER_THE_GROUP_FREEZE: std::cell::RefCell<FreezeHook> =
        const { std::cell::RefCell::new(None) };
}

/// The members of process group `group` now, from the kernel's list of that
/// group alone (`proc_listpgrppids`): one call, so a question asked right
/// after reaches a member of a fork loop while it still lives, where a walk
/// of the whole process table comes too late on a loaded machine.
#[cfg(target_os = "macos")]
fn group_members(group: u32) -> Vec<u32> {
    let mut pids: Vec<libc::c_int> = vec![0; 256];
    let size = (pids.len() * std::mem::size_of::<libc::c_int>()) as libc::c_int;
    // SAFETY: the buffer holds `size` bytes; the call writes at most that.
    let filled =
        unsafe { libc::proc_listpgrppids(group as libc::pid_t, pids.as_mut_ptr().cast(), size) };
    if filled <= 0 {
        return Vec::new();
    }
    // The count of pids written (measured), not a size in bytes as
    // `proc_listpids` returns.
    let count = (filled as usize).min(pids.len());
    pids.truncate(count);
    pids.into_iter()
        .filter(|pid| *pid > 1)
        .map(|pid| pid as u32)
        .collect()
}

/// How many times, in a row, a group is asked for a living member that is
/// the jail's when the one it stands for is gone: a loop's member lives
/// microseconds, and each try lists the group afresh.
#[cfg(target_os = "macos")]
const STAND_IN_CHASE: u32 = 64;

/// How many times a sweep asks a group to answer for a member gone while
/// asked (`sweep`): a group whose living members are not the jail's stops
/// costing a walk of the process table.
#[cfg(target_os = "macos")]
const STAND_IN_TRIES: u32 = 8;

// Tests only: every question a pass asks answers as about a process gone
// while asked (a loaded machine, at its worst).
#[cfg(all(test, target_os = "macos"))]
thread_local! {
    static AS_IF_GONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The sweep's question about one process: an orphan of the jail (when the
/// sweep looks for orphans), or a carrier of `needle` under the jail. A
/// carrier of the mark counts only under the jail: the mark is a value the
/// jail knows and can write anywhere.
#[cfg(target_os = "macos")]
fn the_jails(
    pid: u32,
    seen: Seen,
    orphans: bool,
    needle: Option<&[u8]>,
    jailed: &mut std::collections::HashMap<(u32, StartTime), bool>,
) -> bool {
    (orphans && orphan_of_the_jail(pid, seen, jailed))
        || (needle.is_some_and(|needle| environment_carries(pid, needle))
            && runs_under_the_jail(pid))
}

/// [`seen`], under a name a closure that shadows `seen` can call.
#[cfg(target_os = "macos")]
fn seen_of(pid: u32) -> Option<Seen> {
    seen(pid)
}

/// A living member of `group` the belt lets through, in `session` when it
/// is known, and itself under the jail (`under`: `runs_under_the_jail`), so
/// a group number reused once a loop ended is never taken for the jail's:
/// its pid, start time and session.
#[cfg(target_os = "macos")]
fn living_member(
    group: u32,
    session: Option<i32>,
    belt: &Belt,
    mut under: impl FnMut(u32) -> bool,
) -> Option<(u32, StartTime, i32)> {
    group_members(group).into_iter().find_map(|pid| {
        let seen = seen(pid)?;
        if seen.group != group
            || seen.status == SZOMB
            || belt.refuses(pid, &seen).is_some()
            || !under(pid)
        {
            return None;
        }
        // SAFETY: getsid(2) on a pid read from the process table.
        let found = unsafe { libc::getsid(pid as libc::pid_t) };
        (found > 0 && session.is_none_or(|session| session == found)).then_some((
            pid,
            seen.started,
            found,
        ))
    })
}

/// The production belt (ADR-0140, addendum of 2026-11-03), which holds
/// whatever the sweep believes about a process: it never signals pid 1 or
/// below, the app or one of its ancestors, a process of another user, or a
/// process started before the spawn the sweep is for. Without a floor it
/// signals nothing.
#[cfg(target_os = "macos")]
#[derive(Debug)]
struct Belt {
    own: u32,
    ancestors: std::collections::HashSet<u32>,
    uid: u32,
    floor: Option<StartTime>,
}

#[cfg(target_os = "macos")]
impl Belt {
    fn for_this_app(floor: Option<StartTime>) -> Self {
        let own = std::process::id();
        let mut ancestors = std::collections::HashSet::new();
        let mut pid = own;
        while let Some(parent) = parent_of(pid) {
            if parent <= 1 || !ancestors.insert(parent) {
                break;
            }
            pid = parent;
        }
        // SAFETY: getuid(2) cannot fail.
        let uid = unsafe { libc::getuid() };
        Self {
            own,
            ancestors,
            uid,
            floor,
        }
    }

    /// Why the belt refuses `pid`, or `None` when it may be signalled.
    fn refuses(&self, pid: u32, seen: &Seen) -> Option<&'static str> {
        if pid <= 1 {
            Some("pid 1 or below")
        } else if pid == self.own || self.ancestors.contains(&pid) {
            Some("the app or one of its ancestors")
        } else if seen.uid != self.uid {
            Some("another user's")
        } else if self.floor.is_none_or(|floor| seen.started < floor) {
            Some("started before the jailed spawn")
        } else {
            None
        }
    }
}

// Tests only: every process answers as the jail's, as a sweep that lost
// the check would see them (the belt must hold anyway).
#[cfg(all(test, target_os = "macos"))]
thread_local! {
    static FAKE_UNDER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// What links a process to a sweep without asking about it.
#[cfg(target_os = "macos")]
struct Linked<'a> {
    own: u32,
    belt: &'a Belt,
    /// The pids gathered before the sweep (its first pass only).
    initial: &'a [u32],
    frozen: &'a std::collections::HashSet<(u32, StartTime)>,
    frozen_pids: &'a std::collections::BTreeSet<u32>,
    frozen_groups: &'a std::collections::BTreeSet<u32>,
    /// Processes the belt refused, each told once.
    spared: &'a std::cell::RefCell<std::collections::HashSet<(u32, StartTime)>>,
}

/// What one pass of a sweep found.
#[cfg(target_os = "macos")]
#[derive(Debug, Default)]
struct Pass {
    /// Processes to freeze.
    fresh: Vec<(u32, Seen)>,
    /// A process ended while it was being asked about: it may have started
    /// the next one of a loop, already running, so the pass proves nothing.
    unsure: bool,
}

#[cfg(target_os = "macos")]
impl Pass {
    /// Whether the pass counts toward the quiet ones that end a sweep.
    fn is_quiet(&self) -> bool {
        self.fresh.is_empty() && !self.unsure
    }
}

/// One pass over the process table: what is linked to the sweep (gathered
/// before, child of a frozen process, member of a frozen group) and what
/// `ask` says is wanted (an orphan of the jail, a carrier of the mark).
/// `ask` answers, and whether the process is still the one asked about. A
/// process is known by its pid and start time, so an answer about one that
/// has ended never applies to the next process with its pid.
#[cfg(target_os = "macos")]
fn read_pass(
    table: &[(u32, Seen)],
    linked: &Linked<'_>,
    answers: &mut std::collections::HashMap<(u32, StartTime), bool>,
    ask: &mut dyn FnMut(u32, Seen) -> (bool, bool),
) -> Pass {
    let mut pass = Pass::default();
    for &(pid, seen) in table {
        if pid <= 1 || pid == linked.own || seen.status == SZOMB {
            continue;
        }
        let key = (pid, seen.started);
        if linked.frozen.contains(&key) {
            continue;
        }
        let wanted = linked.initial.contains(&pid)
            || linked.frozen_pids.contains(&seen.parent)
            || linked.frozen_groups.contains(&seen.group)
            // A process can become the jail's just after it starts
            // (`sandbox-exec` applies the profile, a shim execs into its
            // program, under the same pid and start time): a no about a
            // process younger than `SETTLED` is asked again on the next pass
            // (measured on CI: a carrier asked too early was never stopped).
            || match answers.get(&key) {
                Some(answer) => *answer,
                None => {
                    let (answer, still) = ask(pid, seen);
                    if answer || settled(seen.started) {
                        answers.insert(key, answer);
                    }
                    pass.unsure |= !still;
                    answer
                }
            };
        if !wanted {
            continue;
        }
        if let Some(reason) = linked.belt.refuses(pid, &seen) {
            if linked.spared.borrow_mut().insert(key) {
                eprintln!("hermes runtime: the jail's sweep spared pid {pid}: {reason}");
            }
            continue;
        }
        pass.fresh.push((pid, seen));
    }
    pass
}

/// Freeze (`SIGSTOP`) everything found, look again, until several passes
/// in a row find nothing new or the deadline passes; then `SIGKILL` every
/// frozen one and its groups.
///
/// A process that forks and exits in a loop lives a few microseconds under
/// each pid: asking about it (its environment, its profile) usually answers
/// about a process already gone. So a process is known by its pid and its
/// start time, never by its pid alone (such a loop goes through pids fast
/// enough to reuse one); an answer about a process that ended while being
/// asked is neither kept nor taken as "not ours", and the pass that met it
/// proves nothing. The first member caught has its whole process group
/// frozen when it lives in a session other than the app's (every jailed
/// spawn starts one, and no process can join a group of another session):
/// the member alive right now is frozen with it, whichever pid it has by
/// then, and a frozen process starts nothing.
#[cfg(target_os = "macos")]
fn sweep(initial: Vec<u32>, mark: Option<&str>, orphans: bool, floor: Option<StartTime>) -> usize {
    use std::collections::{BTreeSet, HashMap, HashSet};
    let own = std::process::id();
    let belt = Belt::for_this_app(floor);
    let spared = std::cell::RefCell::new(HashSet::new());
    // SAFETY: getpgrp(2) and getsid(2) on the app itself cannot fail.
    let own_group = unsafe { libc::getpgrp() } as u32;
    let own_session = unsafe { libc::getsid(0) };
    let needle = mark.map(mark_needle);
    let mut frozen: HashSet<(u32, StartTime)> = HashSet::new();
    // A frozen process ends only if something kills it (another process of
    // the same jail may): every signal below checks first that the pid is
    // still the process found, by its start time.
    let mut frozen_pids: BTreeSet<u32> = BTreeSet::new();
    let mut frozen_groups: BTreeSet<u32> = BTreeSet::new();
    // Whether a process carries the mark or is an orphan under the jail:
    // asked once per process, so a pass stays fast.
    let mut answers: HashMap<(u32, StartTime), bool> = HashMap::new();
    let mut jailed: HashMap<(u32, StartTime), bool> = HashMap::new();
    let mut stand_in_tries: HashMap<u32, u32> = HashMap::new();
    let started = std::time::Instant::now();
    let mut first = true;
    let mut quiet = 0;
    loop {
        let table: Vec<(u32, Seen)> = all_pids()
            .into_iter()
            .filter_map(|pid| seen(pid).map(|seen| (pid, seen)))
            .collect();
        let pass = read_pass(
            &table,
            &Linked {
                own,
                belt: &belt,
                spared: &spared,
                initial: if first { &initial[..] } else { &[] },
                frozen: &frozen,
                frozen_pids: &frozen_pids,
                frozen_groups: &frozen_groups,
            },
            &mut answers,
            &mut |pid, seen| {
                let answer = {
                    #[cfg(test)]
                    let as_if_gone = AS_IF_GONE.with(std::cell::Cell::get);
                    #[cfg(not(test))]
                    let as_if_gone = false;
                    !as_if_gone && the_jails(pid, seen, orphans, needle.as_deref(), &mut jailed)
                };
                let still = same_process(pid, seen.started) && {
                    #[cfg(test)]
                    let still = !AS_IF_GONE.with(std::cell::Cell::get);
                    #[cfg(not(test))]
                    let still = true;
                    still
                };
                if answer || still {
                    return (answer, still);
                }
                // Gone while asked (a fork loop's member lives microseconds,
                // and a loaded machine makes every question late): its group
                // answers for it, through a living member that the belt lets
                // through and that is the jail's by the same question
                // (ADR-0140, addendum 2026-11-09). Its group is then
                // frozen through that member (`living_member` below).
                let tries = stand_in_tries.entry(seen.group).or_insert(0);
                if seen.group <= 1 || seen.group == own_group || *tries >= STAND_IN_TRIES {
                    return (false, false);
                }
                *tries += 1;
                for _ in 0..STAND_IN_CHASE {
                    let stand_in = living_member(seen.group, None, &belt, |member| {
                        seen_of(member).is_some_and(|member_seen| {
                            the_jails(member, member_seen, orphans, needle.as_deref(), &mut jailed)
                        })
                    });
                    if stand_in.is_some() {
                        return (true, false);
                    }
                    if group_members(seen.group).is_empty() {
                        break;
                    }
                }
                (false, false)
            },
        );
        first = false;
        #[cfg(test)]
        if std::env::var_os("SR_REAPER_TRACE").is_some() {
            eprintln!(
                "REAPER-TRACE t={:?} table={} fresh={:?} unsure={} frozen={} groups={:?}",
                started.elapsed(),
                table.len(),
                pass.fresh
                    .iter()
                    .map(|(pid, seen)| (*pid, seen.group))
                    .collect::<Vec<_>>(),
                pass.unsure,
                frozen.len(),
                frozen_groups
            );
        }
        #[cfg(test)]
        std::thread::sleep(SLOW_PASS.with(|slow| slow.get()));
        // Past the deadline the sweep ends, but never before freezing what
        // this pass found: a deadline passed makes a sweep shorter, never
        // more permissive.
        let deadline_passed = started.elapsed() > sweep_deadline();
        if pass.is_quiet() {
            quiet += 1;
            if quiet >= QUIET_PASSES || deadline_passed {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
            continue;
        }
        quiet = 0;
        let fresh = pass.fresh;
        for (pid, seen) in fresh {
            #[cfg(test)]
            BEFORE_THE_FREEZE.with(|hook| {
                if let Some(hook) = hook.borrow_mut().as_mut() {
                    hook(pid);
                }
            });
            // SAFETY: getsid(2) on a pid read from the process table.
            let session = unsafe { libc::getsid(pid as libc::pid_t) };
            // A group whose leader the belt refuses is not frozen whole.
            let leader_refused = seen_leader(seen.group)
                .is_some_and(|leader| belt.refuses(seen.group, &leader).is_some());
            if seen.group > 1
                && seen.group != own_group
                && !belt.ancestors.contains(&seen.group)
                && !leader_refused
            {
                // The group is the jail's from the moment one member was
                // recognized. That member may be gone already (a loop's
                // member lives microseconds, and a loaded machine makes a
                // pass long): the group is then frozen through a living
                // member, in the same session as far as it was seen, that
                // the belt lets through (ADR-0140, addendum 2026-11-07, D5).
                // A group's number is not reused while it has a member.
                // A group already frozen is frozen again when a pass finds
                // a new member running in it: a member that was forking
                // when the group was stopped leaves a child the stop never
                // reached, which goes on looping (measured, 2026-11-09).
                let by = if session > 0 && same_process(pid, seen.started) {
                    Some((pid, seen.started, session))
                } else {
                    living_member(
                        seen.group,
                        (session > 0).then_some(session),
                        &belt,
                        runs_under_the_jail,
                    )
                };
                if let Some((member, member_started, member_session)) = by {
                    if member_session != own_session && same_process(member, member_started) {
                        frozen_groups.insert(seen.group);
                        super::jail_reaper_gate::killpg(seen.group, libc::SIGSTOP);
                        #[cfg(test)]
                        AFTER_THE_GROUP_FREEZE.with(|hook| {
                            if let Some(hook) = hook.borrow_mut().as_mut() {
                                hook(seen.group);
                            }
                        });
                    }
                }
            }
            stop_if_same(pid, seen.started);
            if same_process(pid, seen.started) {
                frozen.insert((pid, seen.started));
                frozen_pids.insert(pid);
            }
        }
        if deadline_passed {
            break;
        }
        #[cfg(test)]
        std::thread::sleep(PAUSE_BETWEEN_PASSES.with(|pause| pause.get()));
    }
    // A sweep that ended quietly left every process it found stopped (a
    // member of a frozen group or a child of a frozen process still running
    // is found again, and a pass that finds one is not quiet), and a
    // stopped process starts nothing: one kill each is enough. Each by its
    // pid and start time, checked just before the signal; a frozen group's
    // members one by one, never its number, which may have been reused.
    let mut killed = 0;
    for (pid, started) in &frozen {
        if kill_if_same(*pid, *started) {
            killed += 1;
        }
    }
    if !frozen_groups.is_empty() {
        for pid in all_pids() {
            let Some(seen) = seen(pid) else {
                continue;
            };
            if pid != own
                && seen.status != SZOMB
                && frozen_groups.contains(&seen.group)
                && belt.refuses(pid, &seen).is_none()
                && kill_if_same(pid, seen.started)
            {
                killed += 1;
            }
        }
    }
    if killed > 0 {
        eprintln!("hermes runtime: stopped {killed} process(es) its jail had left behind");
    }
    killed
}

#[cfg(not(target_os = "macos"))]
fn sweep(
    _initial: Vec<u32>,
    _mark: Option<&str>,
    _orphans: bool,
    _floor: Option<(u64, u64)>,
) -> usize {
    0
}

#[cfg(target_os = "macos")]
fn mark_needle(mark: &str) -> Vec<u8> {
    format!("{JAIL_MARK_ENV}={mark}").into_bytes()
}

/// Freezes `pid` if it is still the process that started at `started`.
#[cfg(target_os = "macos")]
fn stop_if_same(pid: u32, started: StartTime) -> bool {
    same_process(pid, started) && super::jail_reaper_gate::kill(pid, libc::SIGSTOP)
}

/// Kills `pid` if it is still the process that started at `started`: a pid
/// freed since (its process killed by another of the jail) and given to
/// someone else is left alone.
#[cfg(target_os = "macos")]
fn kill_if_same(pid: u32, started: StartTime) -> bool {
    same_process(pid, started) && super::jail_reaper_gate::kill(pid, libc::SIGKILL)
}

/// The runtime's descendants by parent link, the processes of its session
/// (its pid is its session's), and those carrying its mark.
#[cfg(target_os = "macos")]
fn gather(leader: u32, mark: &str) -> Vec<u32> {
    let own = std::process::id();
    let needle = mark_needle(mark);
    let table: Vec<(u32, u32)> = all_pids()
        .into_iter()
        .filter_map(|pid| parent_of(pid).map(|parent| (pid, parent)))
        .collect();
    let mut doomed: Vec<u32> = table
        .iter()
        .filter(|(pid, parent)| {
            // SAFETY: getsid(2) on a pid read from the process table.
            let session = unsafe { libc::getsid(*pid as libc::pid_t) };
            session == leader as libc::pid_t
                || (environment_carries(*pid, &needle) && runs_under_the_jail(*pid))
                || (*parent == 1 && runs_under_the_jail(*pid))
        })
        .map(|(pid, _)| *pid)
        .collect();
    let mut frontier = vec![leader];
    frontier.extend(doomed.iter().copied());
    while let Some(parent) = frontier.pop() {
        for (pid, _) in table.iter().filter(|(_, of)| *of == parent) {
            if !doomed.contains(pid) {
                doomed.push(*pid);
                frontier.push(*pid);
            }
        }
    }
    doomed.retain(|pid| *pid != own && *pid != leader);
    doomed
}

#[cfg(not(target_os = "macos"))]
fn gather(_leader: u32, _mark: &str) -> Vec<u32> {
    Vec::new()
}

#[cfg(target_os = "macos")]
extern "C" {
    fn sandbox_check(
        pid: libc::pid_t,
        operation: *const libc::c_char,
        filter: libc::c_int,
        ...
    ) -> libc::c_int;
}

/// Whether `pid` runs under the jail's profile (M2, 7th pass): sandboxed,
/// allowed the jail's marker service and refused its canary. Only the
/// jail's profile allows the marker; a profile that allows everything (a
/// tool's `(allow default)`) also allows the canary and is left alone.
/// Whoever is responsible for the process (it may have disclaimed the app)
/// does not matter. A path asked of another process is answered "denied"
/// whatever its profile, measured; a service name is answered truly.
#[cfg(target_os = "macos")]
pub(super) fn runs_under_the_jail(pid: u32) -> bool {
    #[cfg(test)]
    if FAKE_UNDER.with(|fake| fake.get()) {
        return true;
    }
    const SANDBOX_FILTER_GLOBAL_NAME: libc::c_int = 2;
    const SANDBOX_CHECK_NO_REPORT: libc::c_int = 0x4000_0000;
    let allowed = |name: &str| {
        let Ok(name) = std::ffi::CString::new(name) else {
            return false;
        };
        // SAFETY: the operation and the name are NUL-terminated and outlive
        // the call; the check reads the kernel's answer for that process.
        unsafe {
            sandbox_check(
                pid as libc::pid_t,
                c"mach-lookup".as_ptr(),
                SANDBOX_FILTER_GLOBAL_NAME | SANDBOX_CHECK_NO_REPORT,
                name.as_ptr(),
            ) == 0
        }
    };
    // SAFETY: no operation: only whether a profile applies.
    let sandboxed = unsafe { sandbox_check(pid as libc::pid_t, std::ptr::null(), 0) } > 0;
    sandboxed
        && allowed(&super::sandbox_profile::jail_marker_service())
        && !allowed(super::sandbox_profile::JAIL_CANARY_SERVICE)
}

/// Whether `pid` runs under this installation's jail with no live process
/// outside the jail above it: an orphan of the jail, or a process whose
/// jailed parent is one (a loop that forks and exits leaves its newest pid
/// with a parent still exiting). A process a live runtime started has the
/// runtime above it, whose parent is the app: it is spared.
#[cfg(target_os = "macos")]
fn orphan_of_the_jail(
    pid: u32,
    seen: Seen,
    jailed: &mut std::collections::HashMap<(u32, StartTime), bool>,
) -> bool {
    let (mut pid, mut seen) = (pid, seen);
    for _ in 0..64 {
        let key = (pid, seen.started);
        // A no about a process that just started is asked again (it may
        // be under the jail on the next pass), and nothing is kept about a
        // process that ended while asked.
        let under = match jailed.get(&key) {
            Some(under) => *under,
            None => {
                let under = runs_under_the_jail(pid);
                if (under || settled(seen.started)) && same_process(pid, seen.started) {
                    jailed.insert(key, under);
                }
                under
            }
        };
        if !under {
            return false;
        }
        if seen.parent <= 1 {
            return true;
        }
        match self::seen(seen.parent) {
            // Its parent has ended: it is an orphan already.
            None => return true,
            Some(above) if above.status == SZOMB => return true,
            Some(above) => {
                pid = seen.parent;
                seen = above;
            }
        }
    }
    false
}

/// When a process started, as the kernel tells it (seconds, microseconds).
#[cfg(target_os = "macos")]
type StartTime = (u64, u64);

/// The state of a zombie (`SZOMB`): ended, waiting to be reaped.
#[cfg(target_os = "macos")]
const SZOMB: u32 = 5;

/// What the process table says of one process.
#[cfg(target_os = "macos")]
#[derive(Clone, Copy, Debug)]
struct Seen {
    parent: u32,
    group: u32,
    started: StartTime,
    status: u32,
    uid: u32,
}

#[cfg(target_os = "macos")]
fn seen(pid: u32) -> Option<Seen> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: the buffer is one `proc_bsdinfo`.
    let read = unsafe {
        libc::proc_pidinfo(
            pid as libc::c_int,
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            size,
        )
    };
    (read == size).then_some(Seen {
        parent: info.pbi_ppid,
        group: info.pbi_pgid,
        started: (info.pbi_start_tvsec, info.pbi_start_tvusec),
        status: info.pbi_status,
        uid: info.pbi_uid,
    })
}

/// The leader of `group` as the table sees it, when it is still running.
#[cfg(target_os = "macos")]
fn seen_leader(group: u32) -> Option<Seen> {
    seen(group).filter(|leader| leader.group == group)
}

/// Whether `pid` is still the process that started at `started`.
#[cfg(target_os = "macos")]
fn same_process(pid: u32, started: StartTime) -> bool {
    seen(pid).is_some_and(|seen| seen.started == started && seen.status != SZOMB)
}

#[cfg(target_os = "macos")]
fn parent_of(pid: u32) -> Option<u32> {
    seen(pid).map(|seen| seen.parent)
}

#[cfg(target_os = "macos")]
fn all_pids() -> Vec<u32> {
    // SAFETY: a null buffer asks for the count only.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    if count <= 0 {
        return Vec::new();
    }
    let mut pids: Vec<libc::c_int> = vec![0; count as usize + 64];
    let size = (pids.len() * std::mem::size_of::<libc::c_int>()) as libc::c_int;
    // SAFETY: the buffer holds `size` bytes.
    let filled = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), size) };
    if filled <= 0 {
        return Vec::new();
    }
    pids.truncate(filled as usize);
    pids.into_iter()
        .filter(|pid| *pid > 0)
        .map(|pid| pid as u32)
        .collect()
}

/// Whether the environment of `pid` (`KERN_PROCARGS2`, which only a process
/// of the same account may read) holds `entry` as one whole entry
/// (`SUBROSA_JAIL_MARK=<mark>`): never in an argument, never inside another
/// entry (a `PWD` naming a folder called after the mark).
#[cfg(target_os = "macos")]
fn environment_carries(pid: u32, entry: &[u8]) -> bool {
    // One buffer per thread, reused: a sweep asks about every process
    // several times a second.
    thread_local! {
        static BUFFER: std::cell::RefCell<Vec<u8>> = std::cell::RefCell::new(vec![0u8; 1 << 20]);
    }
    BUFFER.with(|buffer| {
        let mut buffer = buffer.borrow_mut();
        let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as libc::c_int];
        // The size query answers short; the area is at most `KERN_ARGMAX`.
        let mut size: libc::size_t = buffer.len();
        // SAFETY: the buffer holds `size` bytes.
        let read = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                3,
                buffer.as_mut_ptr().cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        read == 0 && environment_entries_hold(&buffer[..size.min(buffer.len())], entry)
    })
}

/// In a `KERN_PROCARGS2` area (argc, the executable's path, padding, argc
/// arguments, then the environment's entries until an empty one), whether
/// one environment entry is exactly `entry`.
#[cfg(target_os = "macos")]
fn environment_entries_hold(area: &[u8], entry: &[u8]) -> bool {
    let Some(argc) = area.get(..4).and_then(|bytes| bytes.try_into().ok()) else {
        return false;
    };
    let Ok(argc) = usize::try_from(i32::from_ne_bytes(argc)) else {
        return false;
    };
    let rest = &area[4..];
    // The executable's path, then the padding after it.
    let Some(path_end) = rest.iter().position(|byte| *byte == 0) else {
        return false;
    };
    let rest = &rest[path_end..];
    let start = rest
        .iter()
        .position(|byte| *byte != 0)
        .unwrap_or(rest.len());
    let mut strings = rest[start..].split(|byte| *byte == 0);
    for _ in 0..argc {
        if strings.next().is_none() {
            return false;
        }
    }
    strings
        .take_while(|string| !string.is_empty())
        .any(|string| string == entry)
}

#[cfg(test)]
#[cfg(target_os = "macos")]
#[path = "jail_reaper_tests.rs"]
mod tests;
