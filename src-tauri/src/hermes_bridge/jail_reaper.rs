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
//! The sweep stops (`SIGSTOP`) each process it finds as it reads it, and
//! its whole process group once, through a member verified at the signal
//! (under the jail, let through by the belt, still in that group); it looks
//! again until several passes in a row find nothing new or the deadline
//! passes, then kills what it froze and its groups' members under the jail:
//! when it ended quietly, everything it found is stopped, and a stopped
//! process starts nothing. The jail may resume its own processes (its
//! profile lets them signal each other): a frozen one found running again
//! is stopped again, and after the kill the sweep looks again, in rounds,
//! until one finds nothing; what its last round still finds running is
//! told and returned as a failure. A process that forks and exits in a loop changes
//! pid faster than it can be asked about: it is known by its pid and start
//! time, a pass that asked about a process gone meanwhile proves nothing,
//! and its group answers for it through a living member asked the same
//! question. A member stopped as it is read forks nothing, whatever group
//! or session it would have moved to next, and a stopped parent keeps its
//! children its own until the next pass finds them. The marker is proper
//! to this installation, so a development build beside the installed app
//! neither sweeps nor is swept by the other.
//!
//! What stays open (ADR-0140, addendum 2026-11-09): a loop whose members
//! each live shorter than the time from the table's read to their own stop,
//! and that leave their group at each fork (`setpgid`, `setsid`), can in
//! principle be missed pass after pass until the deadline: no group answers
//! for a member already gone, so only the per-process stop catches it.
//! Measured for `setpgid` at each fork: it died in 12 sweeps of 12 on a
//! simulated loaded machine and 15 of 15 under real load. `setsid` at each
//! fork is measured only paced by the test's harness, which registers each
//! new session the loop reports before it forks again (the barrier refuses
//! every signal to a session the test did not make). Such a survivor
//! keeps the jail and none of the app's privacy grants; a jailed process
//! cannot change its profile, so it cannot stop answering as the jail's.

use std::collections::HashMap;
use std::sync::Mutex;

/// The variable that carries the mark.
pub(super) const JAIL_MARK_ENV: &str = "SUBROSA_JAIL_MARK";

/// The mark of each live jailed runtime, by its leader's pid.
static MARKS: Mutex<Option<HashMap<u32, String>>> = Mutex::new(None);

/// The live runs of this app (ADR-0140, tenth and eleventh passes), read
/// in the app's own state only, never in what a jailed process carries.
/// A run is entered only where its end is certain: a runtime from its
/// spawn (`remember`) while its leader still runs, until its stop; a
/// one-off launch while the guard its caller holds lives (`live_run`).
/// Making a mark enters nothing (`new_mark`). Past `RUNS_KEPT` the oldest
/// go (a run forgotten is a dead one: its orphans may be taken).
static RUNS: Mutex<Vec<LiveEntry>> = Mutex::new(Vec::new());

/// One live run: its mark, and the leader whose life bounds it (a
/// runtime's, by pid and start time), or none for a guarded launch.
struct LiveEntry {
    mark: String,
    leader: Option<(u32, (u64, u64))>,
}

/// The most runs `RUNS` keeps.
const RUNS_KEPT: usize = 1024;

/// Enters the run `mark` in `RUNS`.
fn run_started(mark: &str, leader: Option<(u32, (u64, u64))>) {
    let mut runs = RUNS.lock().unwrap_or_else(|e| e.into_inner());
    runs.retain(|run| run.mark != mark);
    if runs.len() >= RUNS_KEPT {
        runs.remove(0);
    }
    runs.push(LiveEntry {
        mark: mark.to_string(),
        leader,
    });
}

/// The run `mark` has ended: whatever is of it from now on is any stop's
/// to take.
fn run_ended(mark: &str) {
    RUNS.lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|run| run.mark != mark);
}

/// A run entered before its launch (ADR-0140, twelfth pass), alive while
/// this guard lives: a one-off launch keeps it for its call; a runtime
/// gives it its leader once spawned (`led_by`), and lives on with that
/// leader. Dropped before that, on any path (a failed spawn, a panic), it
/// ends the run.
pub(super) struct LiveRun {
    mark: String,
    armed: bool,
}

/// Enters the run `mark` until the returned guard drops, or is led.
pub(super) fn live_run(mark: &str) -> LiveRun {
    run_started(mark, None);
    LiveRun {
        mark: mark.to_string(),
        armed: true,
    }
}

impl LiveRun {
    /// The run's leader is spawned: the run lives while it does, and until
    /// its stop (`remember`, `doomed_with`).
    pub(super) fn led_by(mut self, pid: u32) {
        self.armed = false;
        remember(pid, std::mem::take(&mut self.mark));
    }
}

impl Drop for LiveRun {
    fn drop(&mut self) {
        if self.armed {
            run_ended(&self.mark);
        }
    }
}

/// Spawns a jailed launch of the run `mark`, entered before the spawn so
/// no process of it ever exists outside a live run (ADR-0140, twelfth
/// pass); the guard comes back with the child. Without a mark, the spawn
/// alone.
pub(super) fn spawn_in_run(
    mark: Option<&str>,
    spawn: impl FnOnce() -> std::io::Result<std::process::Child>,
) -> std::io::Result<(std::process::Child, Option<LiveRun>)> {
    let run = mark.map(live_run);
    let child = spawn()?;
    #[cfg(target_os = "macos")]
    hooks::after_the_spawn();
    Ok((child, run))
}

/// The parameter of the jail's profile that names the run (ADR-0140,
/// eleventh pass): `sandbox-exec -D` sets it at the launch, and the
/// profile allows the lookup of that one service name. A process cannot
/// change its profile, so the kernel's answer for that name is the run a
/// process belongs to, whatever it does to its environment.
pub(super) const JAIL_RUN_PARAM: &str = "SUBROSA_JAIL_RUN";

/// The service name a run's processes alone may look up: this
/// installation's marker, then the run's mark.
pub(super) fn run_marker(mark: &str) -> String {
    format!(
        "{}.run.{mark}",
        super::sandbox_profile::jail_marker_service()
    )
}

/// The arguments that give a `sandbox-exec` launch the run `mark`, before
/// its `-f`.
pub(super) fn run_args(mark: &str) -> [String; 2] {
    [
        "-D".to_string(),
        format!("{JAIL_RUN_PARAM}={}", run_marker(mark)),
    ]
}

/// A new mark for one jailed spawn. It carries its birth (seconds and
/// microseconds since the epoch): nothing that carries it, nor anything a
/// sweep for it may touch, started before (the belt, see `Belt`), and a
/// record of an earlier run keeps that floor with the mark.
pub(super) fn new_mark() -> String {
    // Before any jailed spawn, what an earlier sweep failed to stop is
    // swept again, on a thread of its own, waited for a bounded time
    // (ADR-0140, addendum 2026-11-10).
    #[cfg(target_os = "macos")]
    rescan_kept_marks(RESCAN_WAIT);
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

/// Remembers the mark of the runtime whose leader is `pid`, and enters its
/// run, alive while that leader runs and until its stop takes the mark
/// (`doomed_with`).
pub(super) fn remember(pid: u32, mark: String) {
    #[cfg(target_os = "macos")]
    run_started(&mark, seen(pid).map(|found| (pid, found.started)));
    #[cfg(not(target_os = "macos"))]
    run_started(&mark, None);
    let mut marks = MARKS.lock().unwrap_or_else(|e| e.into_inner());
    marks.get_or_insert_with(HashMap::new).insert(pid, mark);
}

/// The mark of the runtime whose leader is `pid`.
pub(super) fn mark_of(pid: u32) -> Option<String> {
    let marks = MARKS.lock().unwrap_or_else(|e| e.into_inner());
    marks.as_ref().and_then(|marks| marks.get(&pid).cloned())
}

/// Whether `group` is the group of a jailed runtime still running: its
/// leader's pid, the key of its mark until its teardown takes it.
#[cfg(target_os = "macos")]
fn live_runtime(group: u32) -> bool {
    let marks = MARKS.lock().unwrap_or_else(|e| e.into_inner());
    marks
        .as_ref()
        .is_some_and(|marks| marks.contains_key(&group))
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

/// What a sweep did: how many processes it killed; or, when its rounds ran
/// out while processes of the jail's kept starting others (or its last look
/// could not prove the jail quiet), the pids still running at the end. On
/// such a failure the sweep's mark is kept, with what it left, the next
/// jailed spawn sweeps it again, and the person is told once
/// (`crate::hermes_jail_notice`): a caller has nothing more to do with it.
pub(super) type Swept = Result<usize, Vec<u32>>;

/// The processes to kill with a jailed runtime.
#[derive(Debug, Default)]
pub(super) struct Doomed {
    /// Each by its pid and start time.
    pids: Vec<(u32, (u64, u64))>,
    mark: Option<String>,
}

impl Doomed {
    /// Freezes them, and whatever carries the mark, descends from a frozen
    /// one or is an orphan under this installation's jail, until a pass
    /// finds nothing new; then kills them all. Returns how many.
    pub(super) fn kill(self) -> Swept {
        let Some(mark) = self.mark else {
            return Ok(0);
        };
        let floor = mark_floor(&mark);
        run_ended(&mark);
        kept_if_failed(&mark, sweep(self.pids, Some(&mark), Some(&mark), floor))
    }
}

/// Kills every process of this account whose environment carries `mark`
/// (a one-off reader's or a sign-in's leftovers), frozen first so none can
/// start another while the sweep runs.
pub(super) fn reap_mark(mark: &str) -> Swept {
    run_ended(mark);
    kept_if_failed(mark, sweep(Vec::new(), Some(mark), None, mark_floor(mark)))
}

/// Kills every orphan under this installation's jail started since the
/// spawn that made `mark`: after a one-off reader, when no sandboxed
/// runtime is up to own them, and at the app's start for each runtime an
/// earlier run left a record of.
pub(super) fn reap_jailed_orphans(mark: &str) -> Swept {
    // Not another live run's orphans (ADR-0140, tenth pass), as at a
    // runtime's stop.
    run_ended(mark);
    kept_if_failed(mark, sweep(Vec::new(), None, Some(mark), mark_floor(mark)))
}

/// What a jailed runtime of an earlier run left behind, from its record:
/// what carries its mark and the jail's orphans started since. Nothing for
/// a runtime that was not jailed.
pub(super) fn reap_an_earlier_run(mark: Option<&str>) {
    if let Some(mark) = mark {
        // A failure keeps the mark for the next spawn (`kept_if_failed`).
        let _ = reap_mark(mark);
        let _ = reap_jailed_orphans(mark);
    }
    // The app's start (a runtime of an earlier run left its record): the
    // kept marks are swept again too, on their own thread, not waited for.
    #[cfg(target_os = "macos")]
    rescan_kept_marks(std::time::Duration::ZERO);
}

/// `swept`, after keeping `mark` and what it left when it failed.
fn kept_if_failed(mark: &str, swept: Swept) -> Swept {
    #[cfg(target_os = "macos")]
    if let Err(left) = &swept {
        keep_failed(mark, left);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = mark;
    swept
}

/// The marks of failed sweeps, kept and swept again, in a module of their
/// own.
#[cfg(target_os = "macos")]
#[path = "jail_reaper_kept.rs"]
mod kept;
#[cfg(target_os = "macos")]
use kept::*;
// The code CLI keeps its failed sweeps' marks in its own folder.
#[cfg(target_os = "macos")]
pub(super) use kept::keep_failed_marks_in;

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
    hooks::deadline().unwrap_or(SWEEP_DEADLINE)
}

/// Passes in a row that find nothing new before a sweep ends.
#[cfg(target_os = "macos")]
const QUIET_PASSES: u32 = 4;

/// Passes in a row that prove nothing and freeze nothing before the sweep
/// starts pausing between them.
#[cfg(target_os = "macos")]
const IDLE_PASSES: u32 = 4;

/// Rounds after the first, each run again after a kill: what a peer of the
/// jail resumed may have forked during it. Past them, what still runs is a
/// failure of the sweep, told and returned.
#[cfg(target_os = "macos")]
const MOP_UP_ROUNDS: u32 = 2;

/// How long a round after the first may chase.
#[cfg(target_os = "macos")]
const MOP_UP_DEADLINE: std::time::Duration = std::time::Duration::from_secs(2);

/// How many times, in a row, a group is listed again for a living member
/// of the jail's when the process a question was about is gone: a loop's
/// member lives microseconds. The chase also stops as soon as the group's
/// list is the same twice (nothing new to ask) or empty.
#[cfg(target_os = "macos")]
const CHASE: u32 = 32;

/// How many chases a sweep runs for one group: a group whose living
/// members are not the jail's stops costing anything.
#[cfg(target_os = "macos")]
const CHASES_PER_GROUP: u32 = 8;

/// The sweep's test hooks, in one place (ADR-0140, addendum 2026-11-09):
/// in a build of the app, each is a no-op the compiler removes.
#[cfg(target_os = "macos")]
mod hooks {
    #[cfg(not(test))]
    pub(super) use off::*;
    #[cfg(test)]
    pub(super) use on::*;

    #[cfg(not(test))]
    mod off {
        pub(in super::super) fn deadline() -> Option<std::time::Duration> {
            None
        }
        pub(in super::super) fn after_a_pass() {}
        pub(in super::super) fn after_a_round(_round: u32) {}
        pub(in super::super) fn between_passes() {}
        pub(in super::super) fn seems_gone() -> bool {
            false
        }
        pub(in super::super) fn before_the_freeze(_pid: u32) {}
        pub(in super::super) fn after_the_group_freeze(_group: u32) {}
        pub(in super::super) fn before_the_group_signal(_group: u32, _witness: u32) {}
        pub(in super::super) fn seeded_groups() -> Vec<u32> {
            Vec::new()
        }
        pub(in super::super) fn kept_dir() -> Option<std::path::PathBuf> {
            None
        }
        pub(in super::super) fn mop_up_deadline() -> Option<std::time::Duration> {
            None
        }
        pub(in super::super) fn after_the_spawn() {}
    }

    #[cfg(test)]
    mod on {
        type Hook = Option<Box<dyn FnMut(u32)>>;

        /// What a test sets on its thread.
        #[derive(Default)]
        pub(in super::super) struct Hooks {
            /// A shorter deadline.
            pub deadline: Option<std::time::Duration>,
            /// A pause after each pass's reading (a loaded machine).
            pub slow_pass: std::time::Duration,
            /// A pause after each pass's freezing.
            pub pause_between_passes: std::time::Duration,
            /// Every question answers as about a process gone meanwhile.
            pub as_if_gone: bool,
            /// Run with each process found, before its group may be frozen.
            pub before_the_freeze: Hook,
            /// Run with each group just frozen.
            pub after_the_group_freeze: Hook,
            /// Run with each round's number after its kill (what a peer
            /// resumed may fork then).
            pub after_a_round: Hook,
            /// Run with each group and its witness, right before the
            /// group's `killpg`.
            pub before_the_group_signal: Option<Box<dyn FnMut(u32, u32)>>,
            /// Group numbers the sweep starts with as frozen (a number of
            /// the jail's that another program has since been given).
            pub seeded_groups: Vec<u32>,
            /// The folder failed sweeps keep their marks in (a test's own).
            pub kept_dir: Option<std::path::PathBuf>,
            /// A shorter deadline for the rounds after the first.
            pub mop_up_deadline: Option<std::time::Duration>,
            /// A pause right after a jailed launch's spawn (a slow start).
            pub after_the_spawn: std::time::Duration,
        }

        thread_local! {
            pub(in super::super) static HOOKS: std::cell::RefCell<Hooks> =
                std::cell::RefCell::new(Hooks::default());
        }

        /// Sets this thread's hooks with `set`, and clears them all when
        /// the returned guard drops, whatever the test's outcome.
        pub(in super::super) fn with_hooks(set: impl FnOnce(&mut Hooks)) -> Cleared {
            HOOKS.with(|hooks| set(&mut hooks.borrow_mut()));
            Cleared
        }

        pub(in super::super) struct Cleared;

        impl Drop for Cleared {
            fn drop(&mut self) {
                HOOKS.with(|hooks| *hooks.borrow_mut() = Hooks::default());
            }
        }

        pub(in super::super) fn deadline() -> Option<std::time::Duration> {
            HOOKS.with(|hooks| hooks.borrow().deadline)
        }
        pub(in super::super) fn after_a_pass() {
            std::thread::sleep(HOOKS.with(|hooks| hooks.borrow().slow_pass));
        }
        pub(in super::super) fn after_a_round(round: u32) {
            let hook = HOOKS.with(|hooks| hooks.borrow_mut().after_a_round.take());
            if let Some(mut hook) = hook {
                hook(round);
                HOOKS.with(|hooks| hooks.borrow_mut().after_a_round = Some(hook));
            }
        }

        pub(in super::super) fn between_passes() {
            std::thread::sleep(HOOKS.with(|hooks| hooks.borrow().pause_between_passes));
        }
        pub(in super::super) fn seems_gone() -> bool {
            HOOKS.with(|hooks| hooks.borrow().as_if_gone)
        }
        pub(in super::super) fn before_the_freeze(pid: u32) {
            let hook = HOOKS.with(|hooks| hooks.borrow_mut().before_the_freeze.take());
            if let Some(mut hook) = hook {
                hook(pid);
                HOOKS.with(|hooks| hooks.borrow_mut().before_the_freeze = Some(hook));
            }
        }
        pub(in super::super) fn after_the_group_freeze(group: u32) {
            let hook = HOOKS.with(|hooks| hooks.borrow_mut().after_the_group_freeze.take());
            if let Some(mut hook) = hook {
                hook(group);
                HOOKS.with(|hooks| hooks.borrow_mut().after_the_group_freeze = Some(hook));
            }
        }
        pub(in super::super) fn before_the_group_signal(group: u32, witness: u32) {
            let hook = HOOKS.with(|hooks| hooks.borrow_mut().before_the_group_signal.take());
            if let Some(mut hook) = hook {
                hook(group, witness);
                HOOKS.with(|hooks| hooks.borrow_mut().before_the_group_signal = Some(hook));
            }
        }
        pub(in super::super) fn seeded_groups() -> Vec<u32> {
            HOOKS.with(|hooks| hooks.borrow().seeded_groups.clone())
        }
        pub(in super::super) fn kept_dir() -> Option<std::path::PathBuf> {
            HOOKS.with(|hooks| hooks.borrow().kept_dir.clone())
        }
        pub(in super::super) fn mop_up_deadline() -> Option<std::time::Duration> {
            HOOKS.with(|hooks| hooks.borrow().mop_up_deadline)
        }
        pub(in super::super) fn after_the_spawn() {
            std::thread::sleep(HOOKS.with(|hooks| hooks.borrow().after_the_spawn));
        }
    }
}

/// The members of process group `group` now, from the kernel's list of that
/// group alone (`proc_listpgrppids`, which returns a count of pids,
/// measured): one call, so a question asked right after reaches a member of
/// a fork loop while it still lives.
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
    pids.truncate((filled as usize).min(pids.len()));
    pids.into_iter()
        .filter(|pid| *pid > 1)
        .map(|pid| pid as u32)
        .collect()
}

/// A living member of `group`, the belt letting it through, that `question`
/// says is the jail's. The group is listed again (`CHASE` times at most)
/// while its list changes: when the process a question was about is gone,
/// its group answers for it. A list that is the same twice, or empty, ends
/// the chase: nothing new would be asked (ADR-0140, addendum 2026-11-07,
/// D5, with that end added on 2026-11-09).
#[cfg(target_os = "macos")]
fn living_member(
    group: u32,
    belt: &Belt,
    mut question: impl FnMut(u32, Seen) -> bool,
) -> Option<(u32, Seen)> {
    let mut last: Vec<u32> = Vec::new();
    for _ in 0..CHASE {
        let members = group_members(group);
        if members.is_empty() || members == last {
            return None;
        }
        for &pid in &members {
            let Some(found) = seen(pid) else {
                continue;
            };
            if found.group == group
                && found.status != SZOMB
                && belt.refuses(pid, &found).is_none()
                && question(pid, found)
            {
                return Some((pid, found));
            }
        }
        last = members;
    }
    None
}

/// Stops process group `group` through a witness verified at the signal:
/// a living member, the belt letting it through, under the jail, in a
/// session other than the app's, still a member of `group` read right
/// before the `killpg` (`getpgid`). `first`, the process the sweep found,
/// is tried first, then the group's list (a bounded chase). Without such a
/// witness the group is not signalled by its number, which another program
/// may have been given since (ADR-0140, addendum 2026-11-09).
#[cfg(target_os = "macos")]
fn freeze_group(
    group: u32,
    first: (u32, StartTime),
    belt: &Belt,
    own_group: u32,
    own_session: libc::pid_t,
) -> bool {
    if group <= 1 || group == own_group || belt.ancestors.contains(&group) {
        return false;
    }
    // The group of another jailed runtime still running (its leader's pid
    // is its group): an orphan of the jail left in it is stopped by its
    // own pid, but the runtime is not frozen with it.
    if live_runtime(group) {
        return false;
    }
    // A group whose leader the belt refuses is not frozen whole.
    if seen_leader(group).is_some_and(|leader| belt.refuses(group, &leader).is_some()) {
        return false;
    }
    let verified = |pid: u32, found: Seen| {
        // SAFETY: getsid(2) and getpgid(2) only read.
        let session = unsafe { libc::getsid(pid as libc::pid_t) };
        found.status != SZOMB
            && belt.refuses(pid, &found).is_none()
            && session > 0
            && session != own_session
            && runs_under_the_jail(pid)
            && unsafe { libc::getpgid(pid as libc::pid_t) } == group as libc::pid_t
            && same_process(pid, found.started)
    };
    let (pid, started) = first;
    let witness = seen(pid)
        .filter(|found| found.started == started)
        .filter(|&found| verified(pid, found))
        .map(|found| (pid, found))
        .or_else(|| living_member(group, belt, verified));
    let Some((witness, _)) = witness else {
        return false;
    };
    hooks::before_the_group_signal(group, witness);
    super::jail_reaper_gate::killpg(group, libc::SIGSTOP);
    hooks::after_the_group_freeze(group);
    true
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
    /// What was gathered before the sweep, by pid and start time (its
    /// first pass only).
    initial: &'a [(u32, StartTime)],
    frozen: &'a std::collections::HashSet<(u32, StartTime)>,
    /// Each frozen process's start time, by its pid.
    frozen_pids: &'a std::collections::BTreeMap<u32, StartTime>,
    frozen_groups: &'a std::collections::BTreeSet<u32>,
    /// Processes the belt refused, each told once.
    spared: &'a std::cell::RefCell<std::collections::HashSet<(u32, StartTime)>>,
}

/// What one pass of a sweep found.
#[cfg(target_os = "macos")]
#[derive(Debug, Default)]
struct Pass {
    /// Processes to freeze (already stopped as they were found).
    fresh: Vec<(u32, Seen)>,
    /// A process ended while it was being asked about: it may have started
    /// the next one of a loop, already running, so the pass proves nothing.
    unsure: bool,
    /// How many processes the pass read.
    read: usize,
    /// A process already frozen was found running again (another process
    /// of the jail may send it `SIGCONT`), and was stopped again.
    resumed: bool,
}

#[cfg(target_os = "macos")]
impl Pass {
    /// Whether the pass counts toward the quiet ones that end a sweep.
    fn is_quiet(&self) -> bool {
        self.fresh.is_empty() && !self.unsure && !self.resumed
    }
}

/// One pass over the process table: what is linked to the sweep (gathered
/// before, child of a frozen process, member of a frozen group that is
/// under the jail itself) and what `ask` says is wanted (an orphan of the
/// jail, a carrier of the mark). `ask` answers, and whether the process is
/// still the one asked about. A process is known by its pid and start time,
/// so an answer about one that has ended never applies to the next process
/// with its pid. Read as it is listed, each process found is handed to
/// `stop_now` at once, before the next is read: a stopped process forks
/// nothing, whatever group or session it would have moved to.
#[cfg(target_os = "macos")]
fn read_pass(
    table: impl IntoIterator<Item = (u32, Option<Seen>)>,
    linked: &Linked<'_>,
    answers: &mut std::collections::HashMap<(u32, StartTime), bool>,
    ask: &mut dyn FnMut(u32, Seen) -> (bool, bool),
    stop_now: &mut dyn FnMut(u32, Seen),
) -> Pass {
    let mut pass = Pass::default();
    for (pid, seen) in table {
        pass.read += 1;
        // Listed, then gone before it could be read: it may have started
        // the next one of a loop, so the pass proves nothing.
        let Some(seen) = seen else {
            pass.unsure = true;
            continue;
        };
        if pid <= 1 || pid == linked.own || seen.status == SZOMB {
            continue;
        }
        let key = (pid, seen.started);
        if linked.frozen.contains(&key) {
            // Frozen, but not stopped: the jail's profile lets its processes
            // signal each other, and a peer resumed it. It is stopped again,
            // and the pass proves nothing.
            if seen.status != SSTOP {
                stop_now(pid, seen);
                pass.resumed = true;
            }
            continue;
        }
        // A number is not a witness: what was gathered counts if it is
        // still the process gathered (its start time) and under the jail,
        // and a child counts while its parent is still the process frozen
        // (its start time) and if it is under the jail itself.
        let wanted = (linked.initial.contains(&key)
            && runs_under_the_jail(pid)
            && noted(pid, "linked: gathered, still under the jail"))
            || (linked
                .frozen_pids
                .get(&seen.parent)
                .is_some_and(|&started| same_process(seen.parent, started))
                && runs_under_the_jail(pid)
                && noted(pid, "linked: a child of a frozen process"))
            // Nor for a member of a frozen group.
            || (linked.frozen_groups.contains(&seen.group)
                && runs_under_the_jail(pid)
                && noted(pid, "linked: a member of a frozen group"))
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
        stop_now(pid, seen);
        pass.fresh.push((pid, seen));
    }
    pass
}

/// `why`, then true: for a chain of conditions.
#[cfg(target_os = "macos")]
fn noted(pid: u32, reason: &'static str) -> bool {
    why(pid, reason);
    true
}

/// The sweep's question about one process: an orphan of the jail (when the
/// sweep looks for orphans), or a carrier of `needle` under the jail. A
/// carrier of the mark counts only under the jail: the mark is a value the
/// jail knows and can write anywhere.
#[cfg(target_os = "macos")]
fn the_jails(
    pid: u32,
    seen: Seen,
    needle: Option<&[u8]>,
    runs: Option<&Runs>,
    jailed: &mut std::collections::HashMap<(u32, StartTime), bool>,
) -> bool {
    // An orphan is taken only by the sweep of its own run (`runs`, none for
    // a sweep that takes no orphans): another run, still running, may have
    // left it (a server started in the background).
    if runs.is_some_and(|runs| orphan_of_the_jail(pid, seen, jailed) && runs.owns(pid)) {
        why(pid, "asked: an orphan of the jail, of this run");
        return true;
    }
    let carrier =
        needle.is_some_and(|needle| environment_carries(pid, needle)) && runs_under_the_jail(pid);
    if carrier {
        why(pid, "asked: carries the mark, under the jail");
    }
    carrier
}

/// The run a sweep is for (ADR-0140, tenth to twelfth passes). A
/// process's run is the kernel's answer for each run's marker
/// (`run_marker`), which its profile allows or not and which it cannot
/// change: never its environment. Which other runs are alive is read in
/// `RUNS` at each decision, never once for the sweep: a run entered while a
/// sweep goes on (before its launch) is seen by the next question. It fails
/// closed: an orphan is spared only when its profile is another live run's;
/// one of no run (launched without one, or not by this app), or of a run
/// that ended, is the stop's that finds it.
#[cfg(target_os = "macos")]
struct Runs {
    mark: String,
    run: String,
}

#[cfg(target_os = "macos")]
impl Runs {
    fn now(run: &str) -> Self {
        Self {
            mark: run.to_string(),
            run: run_marker(run),
        }
    }

    /// Whether the orphan `pid` is this stop's to take: one look-up for its
    /// own run's marker, then one per other live run, as `RUNS` stands now.
    fn owns(&self, pid: u32) -> bool {
        if may_look_up(pid, &self.run) {
            return true;
        }
        !live_runs_but(&self.mark)
            .iter()
            .any(|other| may_look_up(pid, other))
    }
}

/// The markers of the live runs other than `mark`, read under the lock:
/// a runtime's while its leader runs, a guarded launch's while its guard
/// lives.
#[cfg(target_os = "macos")]
fn live_runs_but(mark: &str) -> Vec<String> {
    RUNS.lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|other| other.mark != mark)
        .filter(|other| {
            other
                .leader
                .is_none_or(|(pid, started)| same_process(pid, started))
        })
        .map(|other| run_marker(&other.mark))
        .collect()
}

/// Why a sweep took a process (ADR-0140, tenth pass): in tests, kept on
/// the sweeping thread's list (`taken`) and told on stderr when
/// `SUBROSA_REAPER_WHY` is set; nothing otherwise.
#[cfg(target_os = "macos")]
fn why(pid: u32, reason: &'static str) {
    #[cfg(test)]
    taken::note(pid, reason);
    #[cfg(not(test))]
    let _ = (pid, reason);
}

/// The tests' list of what the sweeps took, and why.
#[cfg(all(test, target_os = "macos"))]
pub(super) mod taken {
    thread_local! {
        static TAKEN: std::cell::RefCell<Vec<(u32, &'static str)>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    pub(in super::super) fn note(pid: u32, reason: &'static str) {
        if std::env::var_os("SUBROSA_REAPER_WHY").is_some() {
            eprintln!("reaper took pid {pid}: {reason}");
        }
        TAKEN.with(|taken| taken.borrow_mut().push((pid, reason)));
    }

    /// What this thread's sweeps took since the last call, and why.
    pub(in super::super) fn drain() -> Vec<(u32, &'static str)> {
        TAKEN.with(|taken| std::mem::take(&mut *taken.borrow_mut()))
    }
}

/// Freeze (`SIGSTOP`) everything found, look again, until several passes
/// in a row find nothing new or the deadline passes; then `SIGKILL` every
/// frozen one and its groups' members under the jail.
///
/// A process that forks and exits in a loop lives a few microseconds under
/// each pid: asking about it (its environment, its profile) usually answers
/// about a process already gone. So a process is known by its pid and its
/// start time, never by its pid alone (such a loop goes through pids fast
/// enough to reuse one); an answer about a process that ended while being
/// asked is neither kept nor taken as "not ours", and the pass that met it
/// proves nothing. What a pass finds is stopped as it is read; a stopped
/// process forks nothing, and its children stay its own until the next pass
/// finds them. When the process a question was about is gone, its group
/// answers for it through a living member asked the same question. A group
/// is frozen whole once, and only through a witness verified at the signal
/// (`freeze_group`).
#[cfg(target_os = "macos")]
fn sweep(
    initial: Vec<(u32, StartTime)>,
    mark: Option<&str>,
    orphans: Option<&str>,
    floor: Option<StartTime>,
) -> Swept {
    use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
    let own = std::process::id();
    let belt = Belt::for_this_app(floor);
    let spared = std::cell::RefCell::new(HashSet::new());
    // SAFETY: getpgrp(2) and getsid(2) on the app itself cannot fail.
    let own_group = unsafe { libc::getpgrp() } as u32;
    let own_session = unsafe { libc::getsid(0) };
    let needle = mark.map(mark_needle);
    // The orphans it takes are `orphans`' run's only (ADR-0140, tenth pass).
    let runs = orphans.map(Runs::now);
    // Whether a process carries the mark or is an orphan under the jail:
    // asked once per process, so a pass stays fast.
    let mut answers: HashMap<(u32, StartTime), bool> = HashMap::new();
    let mut jailed: HashMap<(u32, StartTime), bool> = HashMap::new();
    let mut chases: HashMap<u32, u32> = HashMap::new();
    // The zombies seen, by pid and start time (see `listed_now`).
    let mut zombies: HashSet<(u32, StartTime)> = HashSet::new();
    let mut initial = initial;
    let mut killed = 0;
    // Rounds: freeze until quiet (or the deadline), kill, then look again,
    // since what a peer resumed may have forked during the kill. A round
    // that froze nothing and ended quiet ends the sweep; the last one only
    // looks.
    let mut ended_quiet = false;
    for round in 0..=MOP_UP_ROUNDS + 1 {
        let look_only = round > MOP_UP_ROUNDS;
        let deadline = if round == 0 {
            sweep_deadline()
        } else {
            hooks::mop_up_deadline().unwrap_or(MOP_UP_DEADLINE)
        };
        // After a round that ended quiet, every process it froze was
        // stopped at its kill; one quiet pass then shows nothing was left.
        let quiet_needed = if round > 0 && ended_quiet {
            1
        } else {
            QUIET_PASSES
        };
        let mut frozen: HashSet<(u32, StartTime)> = HashSet::new();
        // A frozen process ends only if something kills it (another process
        // of the same jail may): every signal below checks first that the
        // pid is still the process found, by its start time.
        let mut frozen_pids: BTreeMap<u32, StartTime> = BTreeMap::new();
        let mut frozen_groups: BTreeSet<u32> = if round == 0 {
            hooks::seeded_groups().into_iter().collect()
        } else {
            BTreeSet::new()
        };
        let started = std::time::Instant::now();
        let mut first = true;
        let mut quiet = 0;
        let mut idle = 0;
        let mut looks = 0;
        ended_quiet = false;
        loop {
            let pass = read_pass(
                all_pids()
                    .into_iter()
                    .filter_map(|pid| listed_now(pid, &mut zombies)),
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
                &mut |pid, found| {
                    let answer = !hooks::seems_gone()
                        && the_jails(pid, found, needle.as_deref(), runs.as_ref(), &mut jailed);
                    let still = !hooks::seems_gone() && same_process(pid, found.started);
                    if answer || still {
                        return (answer, still);
                    }
                    // Gone while asked (a fork loop's member lives
                    // microseconds, and a loaded machine makes every question
                    // late): its group answers for it, through a living
                    // member the belt lets through and that is the jail's by
                    // the same question (ADR-0140, addendum 2026-11-09). The
                    // group is then frozen in this pass, its witness found
                    // again by the same bounded chase (`freeze_group`).
                    let tries = chases.entry(found.group).or_insert(0);
                    if found.group <= 1 || found.group == own_group || *tries >= CHASES_PER_GROUP {
                        return (false, false);
                    }
                    *tries += 1;
                    let stand_in = living_member(found.group, &belt, |member, member_found| {
                        the_jails(
                            member,
                            member_found,
                            needle.as_deref(),
                            runs.as_ref(),
                            &mut jailed,
                        )
                    });
                    (stand_in.is_some(), false)
                },
                &mut |pid, found| {
                    if !look_only {
                        stop_if_same(pid, found.started);
                    }
                },
            );
            if look_only {
                // What the rounds left running, told and returned; a look
                // that met a process gone proves nothing, and looks again.
                looks += 1;
                let left: Vec<u32> = pass.fresh.iter().map(|(pid, _)| *pid).collect();
                match after_looking(left, pass.unsure, looks < LOOKS) {
                    Looked::Clear => return Ok(killed),
                    Looked::Again => {
                        std::thread::sleep(std::time::Duration::from_millis(15));
                        continue;
                    }
                    Looked::Left(left) => {
                        eprintln!(
                            "hermes runtime: the jail's sweep gave up after {} rounds, still running (or not proved quiet): {left:?}",
                            MOP_UP_ROUNDS + 1
                        );
                        return Err(left);
                    }
                }
            }
            first = false;
            hooks::after_a_pass();
            // Past the deadline the round ends, but never before freezing
            // what this pass found: a deadline passed makes a sweep shorter,
            // never more permissive.
            let deadline_passed = started.elapsed() > deadline;
            idle = if pass.is_quiet() || !pass.fresh.is_empty() || pass.resumed {
                0
            } else {
                idle + 1
            };
            let pause = pause_after(&pass, idle);
            if pass.is_quiet() {
                quiet += 1;
                if quiet >= quiet_needed {
                    ended_quiet = true;
                    break;
                }
                if deadline_passed {
                    break;
                }
                std::thread::sleep(pause.unwrap_or_default());
                continue;
            }
            quiet = 0;
            for (pid, found) in pass.fresh {
                hooks::before_the_freeze(pid);
                // Once per group: a member running in a group already frozen
                // (one that forked at the stop) is stopped as it is read,
                // which a second `killpg` did not improve (measured,
                // 2026-11-09).
                if !frozen_groups.contains(&found.group)
                    && freeze_group(
                        found.group,
                        (pid, found.started),
                        &belt,
                        own_group,
                        own_session,
                    )
                {
                    frozen_groups.insert(found.group);
                }
                stop_if_same(pid, found.started);
                if same_process(pid, found.started) {
                    frozen.insert((pid, found.started));
                    frozen_pids.insert(pid, found.started);
                }
            }
            if deadline_passed {
                break;
            }
            hooks::between_passes();
            if let Some(pause) = pause {
                std::thread::sleep(pause);
            }
        }
        initial = Vec::new();
        let froze = !(frozen.is_empty() && frozen_groups.is_empty());
        match after_round(froze, ended_quiet) {
            AfterRound::Done => return Ok(killed),
            AfterRound::LookAgain => continue,
            AfterRound::Kill => {}
        }
        killed += kill_the_frozen(&frozen, &frozen_groups, &belt, own);
        hooks::after_a_round(round);
    }
    unreachable!("the last round only looks, and returns")
}

/// How many times the last pass may look, while each look meets a process
/// gone before it could be read.
#[cfg(target_os = "macos")]
const LOOKS: u32 = 3;

/// What the last look says.
#[cfg(target_os = "macos")]
#[derive(Debug, PartialEq, Eq)]
enum Looked {
    /// Nothing of the jail's running, and every process read: done.
    Clear,
    /// Nothing seen, but a process went before it could be read: look again.
    Again,
    /// What still runs (none seen, if no look was ever sure): a failure.
    Left(Vec<u32>),
}

#[cfg(target_os = "macos")]
fn after_looking(left: Vec<u32>, unsure: bool, may_look_again: bool) -> Looked {
    if !left.is_empty() {
        Looked::Left(left)
    } else if !unsure {
        Looked::Clear
    } else if may_look_again {
        Looked::Again
    } else {
        Looked::Left(Vec::new())
    }
}

/// What follows a round.
#[cfg(target_os = "macos")]
#[derive(Debug, PartialEq, Eq)]
enum AfterRound {
    /// It froze nothing and ended quiet: the sweep is done.
    Done,
    /// It froze nothing, but its deadline ended it without a quiet pass,
    /// which proves nothing: the next round looks again.
    LookAgain,
    /// What it froze is killed, and the next round looks again.
    Kill,
}

#[cfg(target_os = "macos")]
fn after_round(froze: bool, ended_quiet: bool) -> AfterRound {
    match (froze, ended_quiet) {
        (true, _) => AfterRound::Kill,
        (false, true) => AfterRound::Done,
        (false, false) => AfterRound::LookAgain,
    }
}

/// The kill at the end of a round. A round that ended quietly left every
/// process it found stopped (a member of a frozen group or a child of a
/// frozen process still running is found again, a frozen one resumed by a
/// peer is stopped again, and a pass that meets one is not quiet), and a
/// stopped process starts nothing: one kill each is enough; what a peer
/// resumed during the kill, the next round finds. Each by its pid and start
/// time, checked just before the signal; a frozen group's members one by
/// one, never its number, and each under the jail itself, since the number
/// may have been given to another program.
#[cfg(target_os = "macos")]
fn kill_the_frozen(
    frozen: &std::collections::HashSet<(u32, StartTime)>,
    frozen_groups: &std::collections::BTreeSet<u32>,
    belt: &Belt,
    own: u32,
) -> usize {
    let mut killed = 0;
    for (pid, started) in frozen {
        if kill_if_same(*pid, *started) {
            killed += 1;
        }
    }
    if !frozen_groups.is_empty() {
        for pid in all_pids() {
            let Some(found) = seen(pid) else {
                continue;
            };
            if pid != own
                && found.status != SZOMB
                && frozen_groups.contains(&found.group)
                && belt.refuses(pid, &found).is_none()
                && runs_under_the_jail(pid)
                && kill_if_same(pid, found.started)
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
    _initial: Vec<(u32, (u64, u64))>,
    _mark: Option<&str>,
    _orphans: Option<&str>,
    _floor: Option<(u64, u64)>,
) -> Swept {
    Ok(0)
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
fn gather(leader: u32, mark: &str) -> Vec<(u32, StartTime)> {
    let own = std::process::id();
    let needle = mark_needle(mark);
    let runs = Runs::now(mark);
    let table: Vec<(u32, u32)> = all_pids()
        .into_iter()
        .filter_map(|pid| parent_of(pid).map(|parent| (pid, parent)))
        .collect();
    let mut doomed: Vec<u32> = table
        .iter()
        .filter(|(pid, parent)| {
            // SAFETY: getsid(2) on a pid read from the process table.
            let session = unsafe { libc::getsid(*pid as libc::pid_t) };
            let reason = if session == leader as libc::pid_t {
                Some("gathered: in the runtime's session")
            } else if environment_carries(*pid, &needle) && runs_under_the_jail(*pid) {
                Some("gathered: carries the mark, under the jail")
            } else if *parent == 1 && runs_under_the_jail(*pid) && runs.owns(*pid) {
                Some("gathered: an orphan of the jail, of this run")
            } else {
                None
            };
            reason.inspect(|reason| why(*pid, reason)).is_some()
        })
        .map(|(pid, _)| *pid)
        .collect();
    let mut frontier = vec![leader];
    frontier.extend(doomed.iter().copied());
    while let Some(parent) = frontier.pop() {
        for (pid, _) in table.iter().filter(|(_, of)| *of == parent) {
            if !doomed.contains(pid) {
                why(*pid, "gathered: a descendant by parent link");
                doomed.push(*pid);
                frontier.push(*pid);
            }
        }
    }
    doomed.retain(|pid| *pid != own && *pid != leader);
    doomed
        .into_iter()
        .filter_map(|pid| seen(pid).map(|found| (pid, found.started)))
        .collect()
}

#[cfg(not(target_os = "macos"))]
fn gather(_leader: u32, _mark: &str) -> Vec<(u32, (u64, u64))> {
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
    // SAFETY: no operation: only whether a profile applies.
    let sandboxed = unsafe { sandbox_check(pid as libc::pid_t, std::ptr::null(), 0) } > 0;
    sandboxed
        && may_look_up(pid, &super::sandbox_profile::jail_marker_service())
        && !may_look_up(pid, super::sandbox_profile::JAIL_CANARY_SERVICE)
}

/// The kernel's answer: whether `pid`'s profile lets it look up the
/// service `name` (about 1.2 to 1.6 microseconds a call, measured). An
/// unsandboxed process may look up anything.
#[cfg(target_os = "macos")]
pub(super) fn may_look_up(pid: u32, name: &str) -> bool {
    const SANDBOX_FILTER_GLOBAL_NAME: libc::c_int = 2;
    const SANDBOX_CHECK_NO_REPORT: libc::c_int = 0x4000_0000;
    let Ok(name) = std::ffi::CString::new(name) else {
        return false;
    };
    // SAFETY: the operation and the name are NUL-terminated and outlive the
    // call; the check reads the kernel's answer for that process.
    unsafe {
        sandbox_check(
            pid as libc::pid_t,
            c"mach-lookup".as_ptr(),
            SANDBOX_FILTER_GLOBAL_NAME | SANDBOX_CHECK_NO_REPORT,
            name.as_ptr(),
        ) == 0
    }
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

/// The state of a stopped process (`SSTOP`).
#[cfg(target_os = "macos")]
const SSTOP: u32 = 4;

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
    read_seen(pid).ok()
}

/// One pid of the list as a pass reads it: what the table says of it, or
/// `None` when it could not be read (gone since the list was read, it may
/// have started the next member of a loop): such a pass proves nothing.
/// A zombie (`proc_pidinfo` answers `ESRCH` for one too, measured) proves
/// nothing the first time it is seen, since it may have forked just before
/// it ended; after that it is left out, since it forks nothing more and
/// every child it made is in any list read since. `zombies` holds those
/// seen, by pid and start time; the runtime's own leader, killed with its
/// group and reaped by the app after the sweep, is one. Another user's
/// process (`EPERM`), which the belt refuses anyway, is left out; any
/// other error proves nothing.
#[cfg(target_os = "macos")]
fn listed_now(
    pid: u32,
    zombies: &mut std::collections::HashSet<(u32, StartTime)>,
) -> Option<(u32, Option<Seen>)> {
    listed_as(pid, read_seen(pid), zombies)
}

/// `listed_now` once `pid` was read (`read`: what the table said, or its
/// `errno`).
#[cfg(target_os = "macos")]
fn listed_as(
    pid: u32,
    read: Result<Seen, i32>,
    zombies: &mut std::collections::HashSet<(u32, StartTime)>,
) -> Option<(u32, Option<Seen>)> {
    match read {
        Ok(found) => Some((pid, Some(found))),
        Err(libc::EPERM) => None,
        Err(libc::ESRCH) => match zombie_started(pid) {
            Some(started) if !zombies.insert((pid, started)) => None,
            _ => Some((pid, None)),
        },
        Err(_) => Some((pid, None)),
    }
}

/// The size of one kernel entry (`kinfo_proc`), and where its fields
/// are: `p_starttime` (seconds, then microseconds) at 0 and 8, `p_stat` at
/// 36, `p_pid` at 40. Measured, and checked against a real entry by a test
/// (the `libc` crate has no `kinfo_proc` for this target).
#[cfg(target_os = "macos")]
const KINFO_SIZE: usize = 648;
#[cfg(target_os = "macos")]
const KINFO_STAT: usize = 36;
#[cfg(all(test, target_os = "macos"))]
const KINFO_PID: usize = 40;

/// The kernel's entry for `pid` (`KERN_PROC_PID`), whole, or `None`: an
/// error, a pid without an entry, an entry of another size.
#[cfg(target_os = "macos")]
fn kernel_entry(pid: u32) -> Option<[u8; KINFO_SIZE]> {
    let mut name = [
        libc::CTL_KERN,
        libc::KERN_PROC,
        libc::KERN_PROC_PID,
        pid as libc::c_int,
    ];
    let mut entry = [0u8; KINFO_SIZE];
    let mut size = entry.len();
    // SAFETY: the buffer holds `size` bytes; the call writes at most that.
    let read = unsafe {
        libc::sysctl(
            name.as_mut_ptr(),
            name.len() as libc::c_uint,
            entry.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    (read == 0 && size == KINFO_SIZE).then_some(entry)
}

/// When the zombie `pid` started, from its kernel entry. `None` for
/// anything else, an error included: what cannot be read is never taken
/// for a zombie (only a state of 5, `SZOMB`, makes one).
#[cfg(target_os = "macos")]
fn zombie_started(pid: u32) -> Option<StartTime> {
    let entry = kernel_entry(pid)?;
    if u32::from(entry[KINFO_STAT]) != SZOMB {
        return None;
    }
    entry_started(&entry)
}

/// The start time a kernel entry holds.
#[cfg(target_os = "macos")]
fn entry_started(entry: &[u8; KINFO_SIZE]) -> Option<StartTime> {
    let seconds = i64::from_ne_bytes(entry[0..8].try_into().ok()?);
    let micros = i32::from_ne_bytes(entry[8..12].try_into().ok()?);
    Some((u64::try_from(seconds).ok()?, u64::try_from(micros).ok()?))
}

/// The pause before the next pass. A quiet pass waits a little. A pass
/// that proves nothing and froze nothing goes on at once, while a loop's
/// next member may be running, until `IDLE_PASSES` such passes in a row:
/// then it waits too, so a busy machine is not read over and over until
/// the deadline. A pass that froze something goes on at once.
#[cfg(target_os = "macos")]
fn pause_after(pass: &Pass, idle: u32) -> Option<std::time::Duration> {
    (pass.is_quiet() || idle >= IDLE_PASSES).then_some(std::time::Duration::from_millis(15))
}

/// What the table says of `pid`, or why it says nothing (`errno`).
#[cfg(target_os = "macos")]
fn read_seen(pid: u32) -> Result<Seen, i32> {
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
    if read != size {
        return Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(0));
    }
    Ok(Seen {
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
    with_environment(pid, |area| environment_entries_hold(area, entry)).unwrap_or(false)
}

/// `read` over `pid`'s `KERN_PROCARGS2` area; `None` when it cannot be
/// read.
#[cfg(target_os = "macos")]
fn with_environment<T>(pid: u32, read: impl FnOnce(&[u8]) -> T) -> Option<T> {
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
        let status = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                3,
                buffer.as_mut_ptr().cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        (status == 0).then(|| read(&buffer[..size.min(buffer.len())]))
    })
}

/// In a `KERN_PROCARGS2` area (argc, the executable's path, padding, argc
/// arguments, then the environment's entries until an empty one), whether
/// one environment entry is exactly `entry`.
#[cfg(target_os = "macos")]
fn environment_entries_hold(area: &[u8], entry: &[u8]) -> bool {
    environment_entries(area).is_some_and(|entries| entries.contains(&entry))
}

/// The environment's entries in a `KERN_PROCARGS2` area; `None` when the
/// area does not read as one.
#[cfg(target_os = "macos")]
fn environment_entries(area: &[u8]) -> Option<Vec<&[u8]>> {
    let argc = area.get(..4).and_then(|bytes| bytes.try_into().ok())?;
    let argc = usize::try_from(i32::from_ne_bytes(argc)).ok()?;
    let rest = &area[4..];
    // The executable's path, then the padding after it.
    let path_end = rest.iter().position(|byte| *byte == 0)?;
    let rest = &rest[path_end..];
    let start = rest
        .iter()
        .position(|byte| *byte != 0)
        .unwrap_or(rest.len());
    let mut strings = rest[start..].split(|byte| *byte == 0);
    for _ in 0..argc {
        strings.next()?;
    }
    Some(strings.take_while(|string| !string.is_empty()).collect())
}

#[cfg(test)]
#[cfg(target_os = "macos")]
#[path = "jail_reaper_tests.rs"]
mod tests;
