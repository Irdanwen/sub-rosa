//! The runs of this app (ADR-0140, tenth to twelfth passes): which are
//! alive, the guard that enters one before its launch, and its end. Moved
//! out of `jail_reaper.rs` as is; what a sweep makes of them stays there.

use super::*;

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
    // Read by `live_runs_but`, macOS's alone.
    #[cfg(target_os = "macos")]
    leader: Option<(u32, (u64, u64))>,
}

/// The most runs `RUNS` keeps.
const RUNS_KEPT: usize = 1024;

/// Enters the run `mark` in `RUNS`.
pub(super) fn run_started(mark: &str, leader: Option<(u32, (u64, u64))>) {
    let mut runs = RUNS.lock().unwrap_or_else(|e| e.into_inner());
    runs.retain(|run| run.mark != mark);
    if runs.len() >= RUNS_KEPT {
        runs.remove(0);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = leader;
    runs.push(LiveEntry {
        mark: mark.to_string(),
        #[cfg(target_os = "macos")]
        leader,
    });
}

/// How many entries `RUNS` holds for `mark` (tests only): one at most.
#[cfg(all(test, target_os = "macos"))]
pub(super) fn entries_of(mark: &str) -> usize {
    RUNS.lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|run| run.mark == mark)
        .count()
}

/// The run `mark` has ended: whatever is of it from now on is any stop's
/// to take.
pub(super) fn run_ended(mark: &str) {
    RUNS.lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|run| run.mark != mark);
}

/// A run entered before its launch (ADR-0140, twelfth pass), alive while
/// this guard lives: a one-off launch keeps it for its call; a runtime
/// gives it its leader once spawned (`led_by`), and lives on with that
/// leader. Dropped before that, on any path (a failed spawn, a panic), it
/// ends the run.
pub(in super::super) struct LiveRun {
    mark: String,
    armed: bool,
}

/// Enters the run `mark` until the returned guard drops, or is led.
pub(in super::super) fn live_run(mark: &str) -> LiveRun {
    run_started(mark, None);
    LiveRun {
        mark: mark.to_string(),
        armed: true,
    }
}

impl LiveRun {
    /// The run's leader is spawned: the run lives while it does, and until
    /// its stop (`remember`, `doomed_with`).
    pub(in super::super) fn led_by(mut self, pid: u32) {
        self.armed = false;
        super::remember(pid, std::mem::take(&mut self.mark));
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
pub(in super::super) fn spawn_in_run(
    mark: Option<&str>,
    spawn: impl FnOnce() -> std::io::Result<std::process::Child>,
) -> std::io::Result<(std::process::Child, Option<LiveRun>)> {
    let run = mark.map(live_run);
    let child = spawn()?;
    #[cfg(target_os = "macos")]
    super::hooks::after_the_spawn();
    Ok((child, run))
}

/// The markers of the live runs other than `mark`, read under the lock:
/// a runtime's while its leader runs, a guarded launch's while its guard
/// lives.
#[cfg(target_os = "macos")]
pub(super) fn live_runs_but(mark: &str) -> Vec<String> {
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
