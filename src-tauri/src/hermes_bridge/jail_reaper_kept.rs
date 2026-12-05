//! The marks of failed sweeps, kept and swept again (ADR-0140, addenda of
//! 2026-11-10 and 2026-11-11): the file they are kept in, its readers and
//! writers, when each is due, and the sweep again before a jailed spawn.
//! Moved out of `jail_reaper.rs` as is; the sweep itself stays there.

use super::*;

/// The file the marks of failed sweeps are kept in, beside the runtime
/// ownership records (the app's config folder). A test names its own
/// folder; without one, a test never touches the app's.
#[cfg(target_os = "macos")]
pub(super) const KEPT_MARKS_FILE: &str = "jail-marks-to-sweep-again.json";

/// One at a time on the kept marks' file.
#[cfg(target_os = "macos")]
pub(super) static KEPT: Mutex<()> = Mutex::new(());

/// A failed sweep's mark, and what it left running, by pid and start time.
#[cfg(target_os = "macos")]
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct KeptMark {
    pub(super) mark: String,
    pub(super) left: Vec<(u32, StartTime)>,
    /// The jail's marker of the installation that kept it: the file is
    /// shared by the installed app and every development build, whose
    /// marker differs (`sandbox_profile::marker_for`). Only that
    /// installation can see its survivors; another leaves the mark alone.
    /// A mark kept before the marker was recorded has none: any
    /// installation sweeps what it left, and forgets it only once all of
    /// that is gone.
    #[serde(default)]
    pub(super) marker: Option<String>,
    /// Sweeps again that failed, and the earliest time (epoch seconds) the
    /// next may run (`backoff`).
    #[serde(default)]
    pub(super) fails: u32,
    #[serde(default)]
    pub(super) next: u64,
}

/// Failed sweeps again past which a mark is told in the log as one that
/// keeps failing; it is still swept again, never given up.
#[cfg(target_os = "macos")]
pub(super) const KEPT_TRIES: u32 = 5;

/// The wait after the first failed sweep again; it doubles at each failure,
/// up to `KEPT_BACKOFF_CAP_SECS`.
#[cfg(target_os = "macos")]
pub(super) const KEPT_BACKOFF_SECS: u64 = 60;

/// The longest wait between two sweeps again of a mark that keeps failing.
#[cfg(target_os = "macos")]
pub(super) const KEPT_BACKOFF_CAP_SECS: u64 = 30 * 60;

/// The wait before the next sweep again of a mark that failed `fails`
/// times: one minute, doubled at each failure, thirty at most.
#[cfg(target_os = "macos")]
pub(super) fn backoff(fails: u32) -> u64 {
    (KEPT_BACKOFF_SECS << fails.saturating_sub(1).min(16)).min(KEPT_BACKOFF_CAP_SECS)
}

/// Whether this run of the app swept its kept marks yet: its first sweep
/// takes every one of its installation's, due or not.
#[cfg(target_os = "macos")]
pub(super) static SWEPT_THIS_RUN: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// How long a jailed spawn waits for the kept marks' sweep, which runs on a
/// thread of its own and goes on past it.
#[cfg(target_os = "macos")]
pub(super) const RESCAN_WAIT: std::time::Duration = std::time::Duration::from_millis(500);

/// One sweep again of the kept marks at a time.
#[cfg(target_os = "macos")]
pub(super) static RESCANNING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// The folder a process without the app's window (the code CLI) keeps
/// failed sweeps' marks in, its own records' folder.
#[cfg(target_os = "macos")]
static KEPT_DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Where a process without the app's window keeps failed sweeps' marks.
#[cfg(target_os = "macos")]
pub(in super::super) fn keep_failed_marks_in(dir: &std::path::Path) {
    let _ = KEPT_DIR.set(dir.to_path_buf());
}

#[cfg(target_os = "macos")]
pub(super) fn kept_marks_path() -> Option<std::path::PathBuf> {
    if let Some(dir) = hooks::kept_dir() {
        return Some(dir.join(KEPT_MARKS_FILE));
    }
    #[cfg(not(test))]
    if let Some(dir) = KEPT_DIR.get() {
        return Some(dir.join(KEPT_MARKS_FILE));
    }
    #[cfg(not(test))]
    {
        use tauri::Manager;
        crate::carpe_diem::sidecar::app_handle()
            .and_then(|app| app.path().app_config_dir().ok())
            .map(|dir| dir.join(KEPT_MARKS_FILE))
    }
    #[cfg(test)]
    None
}

#[cfg(target_os = "macos")]
pub(super) fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|now| now.as_secs())
        .unwrap_or(0)
}

/// The kept marks. A missing file holds none. A file that cannot be parsed
/// is told in the log, set apart (`.corrupt-<epoch seconds>`) and the
/// person told; a new file starts empty. A file that cannot be read at all
/// is left as it is: `None`, nothing rewritten.
#[cfg(target_os = "macos")]
pub(super) fn read_kept(path: &std::path::Path) -> Option<Vec<KeptMark>> {
    match std::fs::read(path) {
        Ok(raw) => match serde_json::from_slice(&raw) {
            Ok(kept) => Some(kept),
            Err(error) => {
                let apart = path.with_extension(format!("json.corrupt-{}", now_secs()));
                let moved = std::fs::rename(path, &apart).is_ok();
                eprintln!(
                    "hermes runtime: the jail's kept marks could not be read ({error}); {}",
                    if moved {
                        format!("set apart as {}", apart.display())
                    } else {
                        "and could not be set apart".to_string()
                    }
                );
                crate::hermes_jail_notice::raise();
                moved.then(Vec::new)
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(Vec::new()),
        Err(_) => None,
    }
}

#[cfg(target_os = "macos")]
pub(super) fn write_kept(path: &std::path::Path, kept: &[KeptMark]) {
    if kept.is_empty() {
        let _ = std::fs::remove_file(path);
        return;
    }
    let Ok(raw) = serde_json::to_vec(kept) else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let staged = path.with_extension("json.new");
    if std::fs::write(&staged, raw).is_ok() {
        let _ = std::fs::rename(&staged, path);
    }
}

/// Keeps `mark` and what it left running, with this installation's marker,
/// for the next jailed spawn to sweep again, and tells the person once.
#[cfg(target_os = "macos")]
pub(super) fn keep_failed(mark: &str, left: &[u32]) {
    let left: Vec<(u32, StartTime)> = left
        .iter()
        .filter_map(|pid| seen(*pid).map(|found| (*pid, found.started)))
        .collect();
    let entry = KeptMark {
        mark: mark.to_string(),
        left,
        marker: Some(super::super::sandbox_profile::jail_marker_service()),
        fails: 0,
        next: 0,
    };
    match kept_marks_path() {
        Some(path) => {
            let _one = KEPT.lock().unwrap_or_else(|e| e.into_inner());
            let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
            pending.push(entry);
            // Another installation may hold the file: the marks wait here,
            // never lost, and go in with the next write that gets it.
            match kept_lock(&path) {
                Some(_lock) => {
                    if let Some(mut kept) = read_kept(&path) {
                        for entry in pending.drain(..) {
                            merge_kept(&mut kept, entry);
                        }
                        write_kept(&path, &kept);
                    }
                }
                None => eprintln!(
                    "hermes runtime: the jail's kept marks' file is held elsewhere; the failed sweep's mark waits for the next write"
                ),
            }
        }
        None => eprintln!("hermes runtime: the jail's failed sweep could not be kept for later"),
    }
    crate::hermes_jail_notice::raise();
}

/// Adds `entry` to the kept marks, or what it left to the same mark's.
pub(super) fn merge_kept(kept: &mut Vec<KeptMark>, entry: KeptMark) {
    match kept.iter_mut().find(|kept| kept.mark == entry.mark) {
        Some(same) => {
            for one in entry.left {
                if !same.left.contains(&one) {
                    same.left.push(one);
                }
            }
        }
        None => kept.push(entry),
    }
}

/// Marks of failed sweeps not yet written: the file was held elsewhere.
pub(super) static PENDING: Mutex<Vec<KeptMark>> = Mutex::new(Vec::new());

/// How long a write of the kept marks waits for the file's lock.
pub(super) const KEPT_LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// The kept marks' lock (an exclusive `flock` on a file beside them), held
/// for one read-modify-write: the installed app and a development build
/// share the file, and two writers at once would lose an entry. Waited for
/// `KEPT_LOCK_WAIT` at most (the other installation's read-modify-write);
/// `None` past that. Given back by an unlock when dropped
/// (`file_lock::Locked`).
pub(super) fn kept_lock(path: &std::path::Path) -> Option<crate::file_lock::Locked> {
    use std::os::fd::AsRawFd;
    let lock = path.with_extension("lock");
    if let Some(dir) = lock.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock)
        .ok()?;
    let until = std::time::Instant::now() + KEPT_LOCK_WAIT;
    loop {
        // SAFETY: flock(2) on a descriptor this function owns.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            CONTENDED.store(0, std::sync::atomic::Ordering::SeqCst);
            return Some(crate::file_lock::Locked::new(file));
        }
        if std::time::Instant::now() >= until {
            let times = CONTENDED.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            if times == KEPT_LOCK_CONTENDED {
                eprintln!(
                    "hermes runtime: the jail's kept marks' lock was held elsewhere {times} times in a row"
                );
                crate::hermes_jail_notice::raise();
            }
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Times in a row the kept marks' lock was held elsewhere.
pub(super) static CONTENDED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Past this many in a row, the log says so and the person is told.
pub(super) const KEPT_LOCK_CONTENDED: u32 = 3;

/// What sweeps again did to this installation's kept marks while the file
/// was held elsewhere, by mark: kept as it now is, or forgotten (`None`).
/// Written by the next pass that gets the lock.
pub(super) static UNWRITTEN: Mutex<Vec<(String, Option<KeptMark>)>> = Mutex::new(Vec::new());

/// The kept marks read without the lock (the file was held elsewhere):
/// whole, since every write replaces the file at once (`write_kept`); a
/// file that cannot be parsed is left as it is here, for a pass with the
/// lock to set apart.
pub(super) fn read_kept_unlocked(path: &std::path::Path) -> Option<Vec<KeptMark>> {
    match std::fs::read(path) {
        Ok(raw) => serde_json::from_slice(&raw).ok(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(Vec::new()),
        Err(_) => None,
    }
}

/// Sweeps the kept marks again on a thread of its own, one at a time, and
/// waits for it `RESCAN_WAIT` at most: a jailed spawn never waits longer.
#[cfg(target_os = "macos")]
pub(super) fn rescan_kept_marks(wait: std::time::Duration) {
    let Some(path) = kept_marks_path() else {
        return;
    };
    if RESCANNING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    // The run's first sweep again takes every kept mark.
    let all = !SWEPT_THIS_RUN.swap(true, std::sync::atomic::Ordering::SeqCst);
    within(wait, move || {
        let _rescanning = Rescanning;
        #[cfg(test)]
        rescan_seen::start();
        sweep_kept_marks_at(&path, now_secs(), all);
    });
}

/// Held by the sweep again's thread: however it ends, a panic included,
/// the next sweep again may run, and a panic is told in the log.
pub(super) struct Rescanning;

impl Drop for Rescanning {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!(
                "hermes runtime: the sweep again of the jail's kept marks stopped on a panic"
            );
        }
        #[cfg(test)]
        rescan_seen::end();
        RESCANNING.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Runs `job` on a thread of its own; whether it ended within `bound`. The
/// caller never waits longer; the job goes on.
#[cfg(target_os = "macos")]
pub(super) fn within(bound: std::time::Duration, job: impl FnOnce() + Send + 'static) -> bool {
    let (done, ended) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        job();
        let _ = done.send(());
    });
    ended.recv_timeout(bound).is_ok()
}

/// Whether a kept mark is to be swept now: this installation's
/// (`marker`), or one kept before the marker was recorded; and due at
/// `now`, or `all` (the run's first sweep).
#[cfg(target_os = "macos")]
pub(super) fn due(entry: &KeptMark, marker: &str, now: u64, all: bool) -> bool {
    entry
        .marker
        .as_deref()
        .is_none_or(|kept_by| kept_by == marker)
        && (all || entry.next <= now)
}

/// Sweeps again each kept mark of this installation, or kept without a
/// marker, that is due, or every one when `all`: what it left, what
/// carries it, the jail's orphans since its birth. Each sweep is the same as
/// any other: bound by the belt and by the question of being under the
/// jail, whatever the mark. This installation's mark swept clean is
/// forgotten; one without a marker only once every process it left is gone
/// (see the loop). One that fails again is kept and waits longer for its
/// next sweep (`backoff`), past `KEPT_TRIES` failures told in the log as
/// one that keeps failing; the person is told. Never given up: no new
/// jailed spawn is refused for it either (the person cannot see the
/// process). Another installation's marks are left as they are.
#[cfg(target_os = "macos")]
pub(super) fn sweep_kept_marks_at(path: &std::path::Path, now: u64, all: bool) {
    let _one = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    // The lock held elsewhere never stops the sweep: the file is read
    // without it, the processes are swept, and only the write waits (in
    // memory, for the next pass that gets the lock).
    let lock = kept_lock(path);
    let read = if lock.is_some() {
        read_kept(path)
    } else {
        read_kept_unlocked(path)
    };
    let Some(mut kept) = read else {
        return;
    };
    if lock.is_some() {
        for entry in PENDING.lock().unwrap_or_else(|e| e.into_inner()).drain(..) {
            merge_kept(&mut kept, entry);
        }
        for (mark, now_is) in UNWRITTEN
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain(..)
        {
            kept.retain(|entry| entry.mark != mark);
            if let Some(entry) = now_is {
                kept.push(entry);
            }
        }
    }
    if kept.is_empty() {
        if lock.is_some() {
            let _ = std::fs::remove_file(path);
        }
        return;
    }
    let swept_before: Vec<KeptMark> = kept.clone();
    let marker = super::super::sandbox_profile::jail_marker_service();
    let mut still = Vec::new();
    for mut entry in kept {
        if !due(&entry, &marker, now, all) {
            still.push(entry);
            continue;
        }
        let floor = mark_floor(&entry.mark);
        if entry.marker.is_none() {
            // Kept before the marker was recorded: possibly another
            // installation's, whose survivors this one's sweep cannot see.
            // Always swept with this marker (a process it left may be gone
            // and have left children under this jail), bound like any sweep
            // by the belt and the question of being under this jail.
            // Forgotten only when that sweep is clean AND no process it
            // recorded still lives (read only: pid and start time). Kept
            // otherwise, with the survivors the sweep returns; it takes this
            // marker only if one of them runs under this jail.
            let alive = |left: &[(u32, StartTime)]| -> Vec<(u32, StartTime)> {
                left.iter()
                    .copied()
                    .filter(|(pid, started)| same_process(*pid, *started))
                    .collect()
            };
            let before = alive(&entry.left);
            let swept = sweep(before.clone(), Some(&entry.mark), Some(&entry.mark), floor);
            let mut left = alive(&before);
            if let Err(survivors) = &swept {
                for one in survivors
                    .iter()
                    .filter_map(|pid| seen(*pid).map(|found| (*pid, found.started)))
                {
                    if !left.contains(&one) {
                        left.push(one);
                    }
                }
            }
            if swept.is_ok() && left.is_empty() {
                continue;
            }
            if left.iter().any(|(pid, _)| runs_under_the_jail(*pid)) {
                entry.marker = Some(marker.clone());
            }
            entry.left = left;
            still.push(kept_failing(entry, now));
            continue;
        }
        if let Err(left) = sweep(
            entry.left.clone(),
            Some(&entry.mark),
            Some(&entry.mark),
            floor,
        ) {
            entry.left = left
                .iter()
                .filter_map(|pid| seen(*pid).map(|found| (*pid, found.started)))
                .collect();
            still.push(kept_failing(entry, now));
        }
    }
    if lock.is_some() {
        write_kept(path, &still);
        return;
    }
    // Not written: what changed waits for a pass with the lock.
    let mut unwritten = UNWRITTEN.lock().unwrap_or_else(|e| e.into_inner());
    for entry in swept_before {
        let now_is = still.iter().find(|kept| kept.mark == entry.mark).cloned();
        if now_is.as_ref() != Some(&entry) {
            unwritten.retain(|(mark, _)| *mark != entry.mark);
            unwritten.push((entry.mark, now_is));
        }
    }
}

/// A kept mark whose sweep again failed: one failure more, its next sweep
/// later (`backoff`), the log told past `KEPT_TRIES`, the person told.
#[cfg(target_os = "macos")]
pub(super) fn kept_failing(mut entry: KeptMark, now: u64) -> KeptMark {
    entry.fails += 1;
    entry.next = now + backoff(entry.fails);
    if entry.fails >= KEPT_TRIES {
        eprintln!(
            "hermes runtime: the jail's mark {} failed {} sweeps again; it is swept again every {} s at most",
            entry.mark, entry.fails, KEPT_BACKOFF_CAP_SECS
        );
    }
    crate::hermes_jail_notice::raise();
    entry
}

/// Tests only: what the sweep again's thread did. The test barrier is the
/// thread's own (`jail_reaper_gate::attempts`), so its signals are copied
/// here when the thread ends, with whether it panicked; and a test may set
/// that thread's barrier to note only, or make it panic first.
#[cfg(test)]
pub(super) mod rescan_seen {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Mutex;

    /// Each signal the thread tried: its target, and whether it was sent.
    pub(in super::super) static ATTEMPTS: Mutex<
        Vec<(crate::hermes_bridge::jail_reaper_gate::Target, bool)>,
    > = Mutex::new(Vec::new());
    pub(in super::super) static PANICKED: AtomicBool = AtomicBool::new(false);
    pub(in super::super) static NOTE_ONLY: AtomicBool = AtomicBool::new(false);
    pub(in super::super) static PANIC_FIRST: AtomicBool = AtomicBool::new(false);

    pub(super) fn start() {
        if NOTE_ONLY.load(Ordering::SeqCst) {
            crate::hermes_bridge::jail_reaper_gate::note_only_here(true);
        }
        if PANIC_FIRST.swap(false, Ordering::SeqCst) {
            panic!("a simulated panic in the sweep again");
        }
    }

    pub(super) fn end() {
        if std::thread::panicking() {
            PANICKED.store(true, Ordering::SeqCst);
        }
        let attempts = crate::hermes_bridge::jail_reaper_gate::attempts();
        ATTEMPTS.lock().unwrap_or_else(|e| e.into_inner()).extend(
            attempts
                .into_iter()
                .map(|attempt| (attempt.target, attempt.sent)),
        );
    }
}
