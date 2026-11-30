//! What the tests of the runs the app starts outside this module use (lot
//! X1, third pass, B-E and B-H): a fake run that leaves a grandchild behind
//! it, and a watch on that grandchild by its exact pid (and, on Windows, its
//! start), ended by the test itself however the test ends.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

/// A run that starts a grandchild, a `ping` (Windows) or a `sleep` (Unix)
/// that holds the run's own output, writes that grandchild's pid to the file
/// its first argument names (whole, by a rename), then waits: it never ends
/// by itself in a test's time.
const LEAVES_A_GRANDCHILD: &str = r#"
import os, subprocess, sys, time
out = sys.argv[1]
if os.name == "nt":
    grand, flags = ["ping", "-n", "300", "127.0.0.1"], 0x08000000
else:
    grand, flags = ["/bin/sleep", "300"], 0
child = subprocess.Popen(grand, stdin=subprocess.DEVNULL, stdout=sys.stdout,
                         stderr=subprocess.DEVNULL, creationflags=flags)
with open(out + ".part", "w") as f:
    f.write(str(child.pid))
os.replace(out + ".part", out)
time.sleep(300)
"#;

/// The Python the fake run is: `SUBROSA_WIN_PYTHON` on Windows (the PC's
/// lane names it; without it the test fails, never skips), `python3`
/// elsewhere (`None`: skipped, failed under CI).
pub(crate) fn python() -> Option<PathBuf> {
    if cfg!(windows) {
        let python = std::env::var_os("SUBROSA_WIN_PYTHON")
            .expect("on Windows this test needs SUBROSA_WIN_PYTHON, a real Python");
        return Some(PathBuf::from(python));
    }
    crate::test_python::python3_available("a run that leaves a grandchild")
        .then(|| PathBuf::from("python3"))
}

/// The fake run, writing its grandchild's pid to `out`; its stdio and its
/// session are the caller's to set.
pub(crate) fn leaving_a_grandchild(python: &Path, out: &Path) -> Command {
    let mut command = Command::new(python);
    command
        .args(["-I", "-B", "-c", LEAVES_A_GRANDCHILD])
        .arg(out)
        .env("PYTHONDONTWRITEBYTECODE", "1");
    command
}

/// A process a test's run left, by its pid (and its start on Windows), ended
/// by the test when dropped if it is still that process.
pub(crate) struct Left {
    pid: u32,
    #[cfg(windows)]
    started: Option<u64>,
}

impl Left {
    /// The grandchild whose pid the fake run wrote to `out`, waited for up
    /// to 15 s.
    pub(crate) fn grandchild_of(out: &Path) -> Self {
        let start = Instant::now();
        loop {
            if let Ok(text) = std::fs::read_to_string(out) {
                if let Ok(pid) = text.trim().parse::<u32>() {
                    return Self::new(pid);
                }
            }
            assert!(
                start.elapsed() < Duration::from_secs(15),
                "the run wrote no grandchild's pid to {}",
                out.display()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn new(pid: u32) -> Self {
        Self {
            pid,
            #[cfg(windows)]
            started: live_start(pid),
        }
    }

    /// Whether it is still the process the run started, and alive.
    pub(crate) fn alive(&self) -> bool {
        #[cfg(windows)]
        {
            self.started.is_some() && live_start(self.pid) == self.started
        }
        #[cfg(unix)]
        {
            alive_unix(self.pid)
        }
    }

    /// Whether it is gone at most `limit` from now.
    pub(crate) fn gone_within(&self, limit: Duration) -> bool {
        let start = Instant::now();
        while self.alive() {
            if start.elapsed() > limit {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        true
    }
}

impl Drop for Left {
    fn drop(&mut self) {
        if !self.alive() {
            return;
        }
        #[cfg(windows)]
        super::windows_tree::terminate(self.pid, self.started);
        #[cfg(unix)]
        if let Ok(pid) = libc::pid_t::try_from(self.pid) {
            // SAFETY: the exact pid of the process this test's run started,
            // checked alive just above.
            unsafe {
                libc::kill(pid, libc::SIGKILL);
            }
        }
    }
}

/// The start of `pid` while it runs: `None` once it has ended, even while
/// someone still holds a handle on it.
#[cfg(windows)]
fn live_start(pid: u32) -> Option<u64> {
    use windows::Win32::Foundation::{CloseHandle, FILETIME};
    use windows::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    // SAFETY: a query handle, closed below.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let (mut created, mut exited, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: four FILETIMEs this frame owns, the handle above.
    let read =
        unsafe { GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) };
    // SAFETY: the handle above.
    let _ = unsafe { CloseHandle(handle) };
    read.ok()?;
    if exited.dwHighDateTime != 0 || exited.dwLowDateTime != 0 {
        return None;
    }
    Some((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

/// Whether `pid` runs (a zombie does not, on Linux).
#[cfg(unix)]
fn alive_unix(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    #[cfg(target_os = "linux")]
    if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        let state = stat
            .rfind(')')
            .and_then(|at| stat[at + 1..].split_whitespace().next());
        return state != Some("Z");
    }
    // SAFETY: signal 0 sends nothing: is the pid there?
    unsafe { libc::kill(pid, 0) == 0 }
}
