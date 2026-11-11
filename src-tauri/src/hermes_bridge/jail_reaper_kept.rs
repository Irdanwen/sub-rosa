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
    match kept_marks_path() {
        Some(path) => {
            let _one = KEPT.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(mut kept) = read_kept(&path) {
                match kept.iter_mut().find(|entry| entry.mark == mark) {
                    Some(entry) => {
                        for one in left {
                            if !entry.left.contains(&one) {
                                entry.left.push(one);
                            }
                        }
                    }
                    None => kept.push(KeptMark {
                        mark: mark.to_string(),
                        left,
                        marker: Some(super::super::sandbox_profile::jail_marker_service()),
                        fails: 0,
                        next: 0,
                    }),
                }
                write_kept(&path, &kept);
            }
        }
        None => eprintln!("hermes runtime: the jail's failed sweep could not be kept for later"),
    }
    crate::hermes_jail_notice::raise();
}

/// Sweeps the kept marks again on a thread of its own, one at a time, and
/// waits for it `RESCAN_WAIT` at most: a jailed spawn never waits longer.
#[cfg(target_os = "macos")]
pub(super) fn rescan_kept_marks() {
    let Some(path) = kept_marks_path() else {
        return;
    };
    if RESCANNING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    // The app's start: its first jailed spawn sweeps every kept mark.
    let all = !SWEPT_THIS_RUN.swap(true, std::sync::atomic::Ordering::SeqCst);
    within(RESCAN_WAIT, move || {
        sweep_kept_marks_at(&path, now_secs(), all);
        RESCANNING.store(false, std::sync::atomic::Ordering::SeqCst);
    });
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
    let Some(kept) = read_kept(path) else {
        return;
    };
    if kept.is_empty() {
        return;
    }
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
            // Forgotten only once every process it left is gone (read
            // only); those still there are swept with this marker; while
            // any lives the mark is kept, and takes this marker only if one
            // of them runs under this jail.
            let alive = |left: &[(u32, StartTime)]| -> Vec<(u32, StartTime)> {
                left.iter()
                    .copied()
                    .filter(|(pid, started)| same_process(*pid, *started))
                    .collect()
            };
            let before = alive(&entry.left);
            if before.is_empty() {
                continue;
            }
            let _ = sweep(before.clone(), Some(&entry.mark), true, floor);
            let after = alive(&before);
            if after.is_empty() {
                continue;
            }
            if after.iter().any(|(pid, _)| runs_under_the_jail(*pid)) {
                entry.marker = Some(marker.clone());
            }
            entry.left = after;
            still.push(kept_failing(entry, now));
            continue;
        }
        if let Err(left) = sweep(entry.left.clone(), Some(&entry.mark), true, floor) {
            entry.left = left
                .iter()
                .filter_map(|pid| seen(*pid).map(|found| (*pid, found.started)))
                .collect();
            still.push(kept_failing(entry, now));
        }
    }
    write_kept(path, &still);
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
