//! The folder's watcher (`notify`: FSEvents on macOS) feeding the
//! attribution. It only reports; the snapshots decide what changed.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use notify::{EventKind, RecursiveMode, Watcher as _};

use super::attribution::Attributor;
use super::shadow::relative_name;

/// Starts watching `folder`. `None` when the platform refuses (the
/// attribution then judges by the processes alive at snapshot time).
pub(super) fn start(
    folder: &Path,
    attributor: Arc<Mutex<Attributor>>,
) -> Option<notify::RecommendedWatcher> {
    let root: PathBuf = folder.to_path_buf();
    let handler = move |result: notify::Result<notify::Event>| {
        let Ok(event) = result else { return };
        if matches!(event.kind, EventKind::Access(_)) {
            return;
        }
        let names: Vec<String> = event
            .paths
            .iter()
            .filter_map(|path| path.strip_prefix(&root).ok())
            .filter_map(relative_name)
            .collect();
        if names.is_empty() {
            return;
        }
        let mut attributor = attributor
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for name in names {
            attributor.saw(name);
        }
    };
    let mut watcher = match notify::recommended_watcher(handler) {
        Ok(watcher) => watcher,
        Err(error) => {
            tracing::warn!(%error, "timeline: the folder cannot be watched");
            return None;
        }
    };
    if let Err(error) = watcher.watch(folder, RecursiveMode::Recursive) {
        tracing::warn!(%error, "timeline: the folder cannot be watched");
        return None;
    }
    Some(watcher)
}

/// Whether a process still runs: signal 0 on unix, the exit code of a
/// handle on Windows. A process that cannot be looked at is taken as gone on
/// Windows (the agent's own processes always can be), alive elsewhere.
pub(super) fn pid_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        let Ok(pid) = libc::pid_t::try_from(pid) else {
            return false;
        };
        if pid <= 0 {
            return false;
        }
        // SAFETY: kill(2) with signal 0 sends nothing; it only checks that
        // the process exists and may be signalled.
        let result = unsafe { libc::kill(pid, 0) };
        result == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        /// `STILL_ACTIVE`: the exit code of a process that has not exited.
        const STILL_ACTIVE: u32 = 259;
        if pid == 0 {
            return false;
        }
        // SAFETY: plain Win32 calls on a handle this function opens and
        // closes; the exit code is written into a local.
        unsafe {
            let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                return false;
            };
            let mut code = 0u32;
            let read = GetExitCodeProcess(handle, &mut code).is_ok();
            let _ = CloseHandle(handle);
            read && code == STILL_ACTIVE
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
        true
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn this_process_is_alive_and_a_finished_one_is_not() {
        assert!(super::pid_alive(std::process::id()));
        let mut child = std::process::Command::new(if cfg!(windows) { "cmd" } else { "true" })
            .args(if cfg!(windows) {
                &["/C", "exit"][..]
            } else {
                &[][..]
            })
            .spawn()
            .unwrap();
        let pid = child.id();
        child.wait().unwrap();
        assert!(!super::pid_alive(pid));
    }
}
