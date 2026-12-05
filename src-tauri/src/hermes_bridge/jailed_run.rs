//! One command of a trusted folder (a project hook, a command's `!cmd`,
//! lots C3.4 and C3.3) run by the APP in the runtime's jail, as a run of its
//! own (ADR-0126 addendum of the second pass, ADR-0140).
//!
//! - It is launched by `spawn_in_run` with a mark of its own: its run is
//!   entered before its spawn, named in the jail's profile (`run_args`) and
//!   carried in its environment, under the very profile the runtime it
//!   serves was started with, in a session of its own.
//! - Its output is read as it comes, both streams on threads of their own:
//!   the first 64 KiB of each kept, the rest read and dropped, and past
//!   `MAX_READ` bytes in all it is stopped: the app's memory stays bounded
//!   whatever it writes.
//! - At its end, or at its deadline, or past `MAX_READ`, its run is ended
//!   by the reaper (`doomed_with`, then `kill`): whatever descends from it,
//!   shares its session, carries its mark, or is an orphan of its run (a
//!   process that left its session with `setsid` and runs a program whose
//!   environment the system hides included) is frozen, then killed. What
//!   it started is gathered while its leader is still the app's child
//!   (`waitid` with `WNOWAIT` tells its end without reaping it); a leader
//!   past its deadline is ended first through its own group, the app's
//!   child (`killpg_child`), then waited for: a zombie would leave every
//!   pass of the sweep unsure.
//! - What could not be stopped is said (`survived`): the caller refuses.

// Off macOS nothing runs (`run` below): the reading and the waiting go
// unused there.
#![cfg_attr(not(target_os = "macos"), allow(dead_code, unused_imports))]

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// What of each stream is kept.
pub(crate) const KEPT: usize = 64 * 1024;
/// The most bytes read from both streams before the command is stopped.
pub(crate) const MAX_READ: usize = 16 * 1024 * 1024;
/// How long the readers are waited for once the run has ended.
const READERS_GRACE: Duration = Duration::from_secs(2);

/// How the runtime a command serves was launched: what the command is
/// launched with (read in the app's own command, never in the folder).
#[derive(Clone, Debug, Default)]
pub(crate) struct Launch {
    /// The runtime's jail profile (`sandbox-exec -f`); none when the runtime
    /// is not jailed: then nothing runs.
    pub(crate) profile: Option<PathBuf>,
    /// The environment the app set or removed for the runtime.
    pub(crate) envs: Vec<(OsString, Option<OsString>)>,
    /// The runtime's environment is a closed list (a code run's, ADR-0127
    /// addendum): a command it serves starts from nothing but `envs`.
    pub(crate) closed: bool,
}

impl Launch {
    /// The launch of the runtime `command` starts: its profile when it runs
    /// under `sandbox-exec -f`, and the environment it sets.
    pub(crate) fn of(command: &std::process::Command) -> Self {
        let jailed = command.get_program() == std::ffi::OsStr::new(super::SANDBOX_EXEC_PATH);
        let mut args = command.get_args();
        let mut profile = None;
        while let Some(arg) = args.next() {
            if arg == "-f" {
                profile = args.next().map(PathBuf::from);
                break;
            }
        }
        Self {
            profile: profile.filter(|_| jailed),
            closed: command.get_envs().any(|(key, value)| {
                key == std::ffi::OsStr::new(super::headless::ENV_CLOSED_MARK)
                    && value == Some(std::ffi::OsStr::new("1"))
            }),
            envs: command
                .get_envs()
                .map(|(key, value)| (key.to_os_string(), value.map(std::ffi::OsStr::to_os_string)))
                .collect(),
        }
    }
}

/// What a command run by [`run`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Ran {
    /// It started.
    pub(crate) ran: bool,
    /// Its exit code; `None` when it was killed (its deadline, its output,
    /// a signal).
    pub(crate) exit: Option<i32>,
    pub(crate) timed_out: bool,
    /// It wrote more than `MAX_READ`.
    pub(crate) overflowed: bool,
    /// Something of its run could not be stopped at its end.
    pub(crate) survived: bool,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
}

/// What the tests watch (the barrier's registration: the harness's, never
/// the code's): the leader once spawned, then the moment before its run is
/// ended.
pub(crate) trait Watch {
    fn spawned(&self, _pid: u32) {}
    fn before_the_end(&self) {}
}

/// No watch: the app.
pub(crate) struct Unwatched;

impl Watch for Unwatched {}

/// The harness's watch over every command run in this process (tests
/// that drive the service, which takes no watch of its own): installed by
/// the test, called by `run` beside its own.
#[cfg(test)]
static TEST_WATCH: std::sync::Mutex<Option<Arc<dyn Watch + Send + Sync>>> =
    std::sync::Mutex::new(None);

#[cfg(test)]
fn test_watch() -> Option<Arc<dyn Watch + Send + Sync>> {
    TEST_WATCH
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// The harness's watch for the tests that run a folder's commands through
/// the service: each leader's session (its own, from `own_session`) is
/// registered with the reaper's test barrier as the test's own, so the
/// end of its run may stop it, and nothing else.
#[cfg(all(test, unix))]
pub(crate) fn watch_sessions_for_tests() {
    struct Sessions;
    impl Watch for Sessions {
        fn spawned(&self, pid: u32) {
            super::jail_reaper_gate::created_session(pid);
        }
    }
    *TEST_WATCH
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::new(Sessions));
}

/// One command to run.
pub(crate) struct Request<'a> {
    pub(crate) launch: &'a Launch,
    /// Run by `/bin/sh -c`.
    pub(crate) command: &'a str,
    pub(crate) cwd: &'a Path,
    pub(crate) stdin: Vec<u8>,
    pub(crate) deadline: Duration,
    /// Variables added for this command (`CLAUDE_PROJECT_DIR`...).
    pub(crate) extra: Vec<(String, String)>,
}

/// Variables never handed to a command of the folder, by name: the
/// runtime's own ways back to the app and the gateway, the shells' start-up
/// scripts, the mark (each command has its own). A closed list, and the
/// credential-shaped names below.
const WITHHELD: &[&str] = &[
    "HERMES_DASHBOARD_SESSION_TOKEN",
    "SUBROSA_CODE_COORDS",
    "SUBROSA_CODE_COORDS_FD",
    "SUBROSA_CODE_SPAWN",
    "SUBROSA_CODE_MCP_TICKET",
    "SUBROSA_CODE_MCP_URL",
    "BASH_ENV",
    "ENV",
];

/// Whether a variable's name looks like a credential: withheld too.
fn credential_shaped(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    ["TOKEN", "SECRET", "PASSWORD", "API_KEY", "COORDS", "TICKET"]
        .iter()
        .any(|part| upper.contains(part))
}

/// A reader of one stream: the first `KEPT` bytes kept, the rest counted
/// and dropped; past `MAX_READ` in all, `over` is set.
fn read_bounded(
    mut stream: impl std::io::Read + Send + 'static,
    total: Arc<AtomicUsize>,
    over: Arc<AtomicBool>,
) -> std::sync::mpsc::Receiver<Vec<u8>> {
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(read) => {
                    let room = KEPT.saturating_sub(kept.len());
                    kept.extend_from_slice(&chunk[..read.min(room)]);
                    if total.fetch_add(read, Ordering::SeqCst) + read > MAX_READ {
                        over.store(true, Ordering::SeqCst);
                    }
                }
            }
        }
        let _ = send.send(kept);
    });
    receive
}

/// Whether the process `pid`, the app's own child, has exited: it is left
/// a zombie (`WNOWAIT`), so its number names it until it is waited for.
#[cfg(unix)]
fn exited(pid: u32) -> bool {
    // SAFETY: waitid(2) on the app's own child, the info zeroed first.
    unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let done = libc::waitid(
            libc::P_PID,
            pid as libc::id_t,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        );
        done == 0 && info.si_pid() == pid as libc::pid_t
    }
}

/// Runs `request` in the runtime's jail, as a run of its own, and ends that
/// run. Nothing runs without a profile, or off macOS.
#[cfg(target_os = "macos")]
pub(crate) fn run(request: &Request<'_>, watch: &dyn Watch) -> Ran {
    run_until(request, watch, &AtomicBool::new(false))
}

/// [`run`], `ended` set the moment its leader exits, before its run is
/// swept: what a run beside it may stop on (the checks' separation, so the
/// two ends are swept together, not one after the other).
#[cfg(target_os = "macos")]
pub(crate) fn run_telling(request: &Request<'_>, watch: &dyn Watch, ended: &AtomicBool) -> Ran {
    run_with(request, watch, &AtomicBool::new(false), Some(ended))
}

/// [`run`], ended early once `stop` is set (the checks' separation, pass 3
/// of C7.3/C7.4: the project's process ends when the runner it serves has):
/// then as at its deadline, its own group first, then its whole run.
#[cfg(target_os = "macos")]
pub(crate) fn run_until(request: &Request<'_>, watch: &dyn Watch, stop: &AtomicBool) -> Ran {
    run_with(request, watch, stop, None)
}

#[cfg(target_os = "macos")]
fn run_with(
    request: &Request<'_>,
    watch: &dyn Watch,
    stop: &AtomicBool,
    told: Option<&AtomicBool>,
) -> Ran {
    use std::process::{Command, Stdio};
    let Some(profile) = request.launch.profile.as_deref() else {
        return Ran::default();
    };
    let mark = super::jail_reaper::new_mark();
    let mut command = Command::new(super::SANDBOX_EXEC_PATH);
    command
        .args(super::jail_reaper::run_args(&mark))
        .arg("-f")
        .arg(profile)
        .args(["/bin/sh", "-c", request.command]);
    // A closed environment stays closed: nothing of this process's.
    if request.launch.closed {
        command.env_clear();
    }
    for (key, value) in &request.launch.envs {
        match value {
            Some(value) => command.env(key, value),
            None => command.env_remove(key),
        };
    }
    let names: Vec<OsString> = std::env::vars_os()
        .map(|(key, _)| key)
        .chain(request.launch.envs.iter().map(|(key, _)| key.clone()))
        .collect();
    for name in names {
        let text = name.to_string_lossy();
        if WITHHELD.contains(&text.as_ref()) || credential_shaped(&text) {
            command.env_remove(&name);
        }
    }
    crate::child_env::scrub(&mut command);
    for (key, value) in &request.extra {
        command.env(key, value);
    }
    command.env(super::jail_reaper::JAIL_MARK_ENV, &mark);
    super::sandbox_profile::own_session(&mut command);
    command
        .current_dir(request.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let spawned = super::jail_reaper::spawn_in_run(Some(&mark), || command.spawn());
    let (mut child, run) = match spawned {
        Ok(spawned) => spawned,
        Err(error) => {
            tracing::warn!(%error, "a command of the folder did not start");
            return Ran::default();
        }
    };
    let pid = child.id();
    // The run's leader: its end gathers what it started (`doomed_with`).
    if let Some(run) = run {
        run.led_by(pid);
    }
    watch.spawned(pid);
    #[cfg(test)]
    let harness = test_watch();
    #[cfg(test)]
    if let Some(harness) = &harness {
        harness.spawned(pid);
    }
    let total = Arc::new(AtomicUsize::new(0));
    let over = Arc::new(AtomicBool::new(false));
    let stdout = child
        .stdout
        .take()
        .map(|stream| read_bounded(stream, total.clone(), over.clone()));
    let stderr = child
        .stderr
        .take()
        .map(|stream| read_bounded(stream, total.clone(), over.clone()));
    if let Some(mut stdin) = child.stdin.take() {
        let bytes = request.stdin.clone();
        std::thread::spawn(move || {
            let _ = std::io::Write::write_all(&mut stdin, &bytes);
        });
    }
    let started = Instant::now();
    let mut ended = false;
    while started.elapsed() < request.deadline {
        if exited(pid) {
            ended = true;
            break;
        }
        if over.load(Ordering::SeqCst) || stop.load(Ordering::SeqCst) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let overflowed = over.load(Ordering::SeqCst);
    if let Some(told) = told {
        told.store(true, Ordering::SeqCst);
    }
    watch.before_the_end();
    #[cfg(test)]
    if let Some(harness) = &harness {
        harness.before_the_end();
    }
    // The run ends here, whatever happened. What it started is gathered
    // while its leader is still the app's child (a zombie if it ended): its
    // descendants, its session, what carries its mark; then the leader, if
    // it ended, is waited for (a zombie would leave every pass unsure);
    // then all of it, and every orphan of its run (one that left its
    // session and runs a program whose environment the system hides), is
    // frozen and killed.
    let doomed = super::jail_reaper::doomed_with(pid);
    if !ended {
        // Past its deadline or its bound: its own group, which the app holds
        // as its child, first, so the leader ends before the sweep looks.
        super::jail_reaper_gate::killpg_child(&child, libc::SIGKILL);
    }
    let status = child.wait().ok();
    let swept = doomed.kill();
    let mut survived = swept.is_err();
    let mut take = |receiver: Option<std::sync::mpsc::Receiver<Vec<u8>>>| match receiver {
        Some(receiver) => match receiver.recv_timeout(READERS_GRACE) {
            Ok(kept) => kept,
            // A stream still open: a process of the run holds it.
            Err(_) => {
                survived = true;
                Vec::new()
            }
        },
        None => Vec::new(),
    };
    let stdout = take(stdout);
    let stderr = take(stderr);
    let exit = if ended && !overflowed {
        status.and_then(|status| status.code())
    } else {
        None
    };
    Ran {
        ran: true,
        exit,
        timed_out: !ended && !overflowed,
        overflowed,
        survived,
        stdout,
        stderr,
    }
}

/// Off macOS there is no jail to run a folder's command in: nothing runs.
#[cfg(not(target_os = "macos"))]
pub(crate) fn run(_request: &Request<'_>, _watch: &dyn Watch) -> Ran {
    Ran::default()
}

/// Off macOS: nothing runs.
#[cfg(not(target_os = "macos"))]
pub(crate) fn run_until(_request: &Request<'_>, _watch: &dyn Watch, _stop: &AtomicBool) -> Ran {
    Ran::default()
}

/// Off macOS: nothing runs.
#[cfg(not(target_os = "macos"))]
pub(crate) fn run_telling(_request: &Request<'_>, _watch: &dyn Watch, _ended: &AtomicBool) -> Ran {
    Ran::default()
}

#[cfg(test)]
#[cfg(target_os = "macos")]
#[path = "jailed_run_tests.rs"]
mod tests;
