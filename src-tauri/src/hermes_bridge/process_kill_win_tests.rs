//! The Windows stop, third pass of lot X1: it acts only on a run the app
//! started (`windows_job`'s table), a run whose root ends alone leaves
//! nothing behind it (B-G), and no process of a run leaves its job (B-E).
//! Every process here is one the test started, held by its guard
//! ([`Leftovers`]) however the test ends.

use super::*;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Every pid now.
fn pids() -> std::collections::HashSet<u32> {
    named_snapshot()
        .into_iter()
        .map(|(pid, _, _)| pid)
        .collect()
}

/// The `count` new `ping`s whose parent is `parent`, each with its start,
/// waited for up to 10 s.
fn pings_of(
    parent: u32,
    before: &std::collections::HashSet<u32>,
    count: usize,
) -> Vec<(u32, Option<u64>)> {
    let start = Instant::now();
    loop {
        let pings: Vec<u32> = named_snapshot()
            .into_iter()
            .filter(|(pid, of, name)| *of == parent && name == "ping.exe" && !before.contains(pid))
            .map(|(pid, _, _)| pid)
            .collect();
        if pings.len() >= count {
            let entries = windows_tree::snapshot();
            return pings
                .into_iter()
                .map(|pid| {
                    let started = entries
                        .iter()
                        .find(|entry| entry.pid == pid)
                        .and_then(|entry| entry.started);
                    (pid, started)
                })
                .collect();
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{parent} started {} ping(s), not {count}",
            pings.len()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Whether `pid` (started at `started`) is gone by `deadline`.
fn gone_by(pid: u32, started: Option<u64>, deadline: Instant) -> bool {
    while still_there(pid, started) {
        if Instant::now() > deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

/// `cmd /d /c <line>`, its output thrown away.
fn cmd(line: &str) -> Command {
    use std::os::windows::process::CommandExt as _;
    let mut command = Command::new("cmd.exe");
    command
        .raw_arg(format!("/d /c \"{line}\""))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

/// B-G: a run whose root ends by itself (a `cmd` that leaves a `start /b`
/// ping, then returns): with no stop asked, what it left is gone at most
/// 2 s after the root's end, and the run leaves the table; a run beside it
/// lives, until its own stop, which takes its entry too.
#[test]
fn a_runs_job_ends_when_its_root_ends_alone() {
    let before = pids();
    let mut leftovers = Leftovers::default();
    let lone = leftovers.own(
        spawn_held(&mut cmd(
            "start \"\" /b ping -n 300 127.0.0.5 >nul & ping -n 4 127.0.0.1 >nul",
        ))
        .expect("the lone run, in its job"),
    );
    let beside = leftovers.own(
        spawn_held(&mut cmd("ping -n 300 127.0.0.6 >nul")).expect("the run beside, in its job"),
    );
    let lone_pid = leftovers.child(lone).id();
    let beside_pid = leftovers.child(beside).id();
    assert!(windows_job::held(lone_pid) && windows_job::held(beside_pid));
    // Its detached ping and the one it waits for; the one beside.
    let lone_pings = pings_of(lone_pid, &before, 2);
    let beside_pings = pings_of(beside_pid, &before, 1);
    for (pid, _) in lone_pings.iter().chain(&beside_pings) {
        leftovers.hold(*pid);
    }

    // The root ends by itself: nothing asks for a stop.
    let start = Instant::now();
    while matches!(leftovers.child(lone).try_wait(), Ok(None)) {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "the root did not end by itself"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let ended = Instant::now();
    for (pid, started) in &lone_pings {
        assert!(
            gone_by(*pid, *started, ended + Duration::from_secs(2)),
            "ping {pid}, left by a root that ended, outlived it by more than 2 s"
        );
    }
    while windows_job::held(lone_pid) {
        assert!(
            ended.elapsed() < Duration::from_secs(2),
            "the run stayed in the table after its root's end"
        );
        std::thread::sleep(Duration::from_millis(20));
    }

    assert!(
        matches!(leftovers.child(beside).try_wait(), Ok(None)),
        "the end of one run took another"
    );
    for (pid, started) in &beside_pings {
        assert!(
            still_there(*pid, *started),
            "the end of one run took another's ping"
        );
    }
    kill_process_group(beside_pid);
    assert!(
        !windows_job::held(beside_pid),
        "a stopped run stayed in the table"
    );
    let _ = leftovers.child(beside).wait();
}

/// A process the app did not start by `spawn_held` (a plain spawn, so in no
/// table) is refused (`NotHeld`): neither its job nor its tree is touched,
/// and it lives with its child.
#[test]
fn a_stop_of_a_process_the_app_did_not_hold_is_refused() {
    let before = pids();
    let mut leftovers = Leftovers::default();
    let plain = leftovers.own(
        cmd("ping -n 300 127.0.0.7 >nul")
            .spawn()
            .expect("a process outside the table"),
    );
    let pid = leftovers.child(plain).id();
    let pings = pings_of(pid, &before, 1);
    leftovers.hold(pings[0].0);
    assert!(!windows_job::held(pid));

    assert_eq!(stop_held(pid), Err(Refused::NotHeld));
    kill_process_group(pid);
    std::thread::sleep(Duration::from_millis(500));

    assert!(
        matches!(leftovers.child(plain).try_wait(), Ok(None)),
        "a stop took a process the app did not hold"
    );
    assert!(
        still_there(pings[0].0, pings[0].1),
        "a stop took the child of a process the app did not hold"
    );
}

/// A run whose entered start is no longer its root's (as when its pid was
/// given again) is refused (`LeaderChanged`) and lives, its entry kept;
/// with its true start written back, the same stop takes it and its entry.
#[test]
fn a_stop_of_a_root_whose_start_changed_is_refused() {
    let before = pids();
    let mut leftovers = Leftovers::default();
    let run = leftovers
        .own(spawn_held(&mut cmd("ping -n 300 127.0.0.8 >nul")).expect("a run, in its job"));
    let pid = leftovers.child(run).id();
    let pings = pings_of(pid, &before, 1);
    leftovers.hold(pings[0].0);
    let real = windows_tree::start_of(pid).expect("the root's start");
    windows_job::forge_start(pid, real.wrapping_add(1));

    assert_eq!(stop_held(pid), Err(Refused::LeaderChanged));
    kill_process_group(pid);
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        matches!(leftovers.child(run).try_wait(), Ok(None)),
        "a stop took a root whose start was not the one entered"
    );
    assert!(still_there(pings[0].0, pings[0].1));
    assert!(windows_job::held(pid), "a refused stop changed the table");

    windows_job::forge_start(pid, real);
    kill_process_group(pid);
    let start = Instant::now();
    while matches!(leftovers.child(run).try_wait(), Ok(None)) {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "the root outlived its stop"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        gone_soon(pings[0].0, pings[0].1),
        "its ping outlived the stop"
    );
    assert!(!windows_job::held(pid), "a stopped run stayed in the table");
}

/// What a run's process does to leave its job, in Python (ctypes): each
/// attempt starts a `ping` and prints `ESC <attempt> pid=<pid>`, or
/// `refused=<error>` (the audit's `axb_a_runs_process_that_leaves_its_job`).
const ESCAPES: &str = r#"
import ctypes, ctypes.wintypes as w, subprocess, sys
k = ctypes.WinDLL("kernel32", use_last_error=True)
CREATE_BREAKAWAY_FROM_JOB = 0x01000000
CREATE_NO_WINDOW = 0x08000000
class BASIC(ctypes.Structure):
    _fields_ = [("PerProcessUserTimeLimit", ctypes.c_int64), ("PerJobUserTimeLimit", ctypes.c_int64),
                ("LimitFlags", w.DWORD), ("MinimumWorkingSetSize", ctypes.c_size_t),
                ("MaximumWorkingSetSize", ctypes.c_size_t), ("ActiveProcessLimit", w.DWORD),
                ("Affinity", ctypes.c_size_t), ("PriorityClass", w.DWORD), ("SchedulingClass", w.DWORD)]
class IO(ctypes.Structure):
    _fields_ = [(n, ctypes.c_uint64) for n in ("r", "wr", "o", "rt", "wt", "ot")]
class EXT(ctypes.Structure):
    _fields_ = [("Basic", BASIC), ("Io", IO), ("ProcessMemoryLimit", ctypes.c_size_t),
                ("JobMemoryLimit", ctypes.c_size_t), ("PeakProcessMemoryUsed", ctypes.c_size_t),
                ("PeakJobMemoryUsed", ctypes.c_size_t)]
k.CreateJobObjectW.restype = w.HANDLE
k.GetCurrentProcess.restype = w.HANDLE
def nested(flags):
    job = k.CreateJobObjectW(None, None)
    info = EXT(); info.Basic.LimitFlags = flags
    ok1 = k.SetInformationJobObject(w.HANDLE(job), 9, ctypes.byref(info), ctypes.sizeof(info))
    ok2 = k.AssignProcessToJobObject(w.HANDLE(job), w.HANDLE(k.GetCurrentProcess()))
    print(f"ESC nested set={bool(ok1)} assigned={bool(ok2)}", flush=True)
    return job
def ping(label, host, flags=0):
    try:
        p = subprocess.Popen(["ping", "-n", "120", host], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                             stderr=subprocess.DEVNULL, creationflags=flags | CREATE_NO_WINDOW)
        print(f"ESC {label} pid={p.pid}", flush=True)
    except OSError as e:
        print(f"ESC {label} refused={e!a}", flush=True)
mode = sys.argv[1]
if mode == "flag":
    ping("flag", "127.0.0.11", CREATE_BREAKAWAY_FROM_JOB)
elif mode == "nested-breakaway-ok":
    job = nested(0x0800)  # JOB_OBJECT_LIMIT_BREAKAWAY_OK
    ping("nested-breakaway-ok", "127.0.0.12", CREATE_BREAKAWAY_FROM_JOB)
elif mode == "nested-silent":
    job = nested(0x1000)  # JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK
    ping("nested-silent", "127.0.0.13")
"#;

/// B-E: no process of a run leaves its job. A run's Python asks for
/// `CREATE_BREAKAWAY_FROM_JOB` (refused), then puts itself in a nested job
/// that allows a way out, by the flag or silently, and starts a `ping`
/// there: each `ping` is still in the run's job, so it goes with the run
/// when its root, the Python, ends (at most 3 s after its output closed).
#[test]
fn a_runs_process_cannot_leave_its_job() {
    use std::io::Read as _;
    let python = std::env::var_os("SUBROSA_WIN_PYTHON")
        .expect("this test needs SUBROSA_WIN_PYTHON, a real Python");
    let mut leftovers = Leftovers::default();
    let mut flag_refused = false;
    let mut left = Vec::new();
    for mode in ["flag", "nested-breakaway-ok", "nested-silent"] {
        let at = leftovers.own(
            spawn_held(
                Command::new(&python)
                    .args(["-I", "-B", "-c", ESCAPES, mode])
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null()),
            )
            .expect("the run's Python, in its job"),
        );
        // Bytes, then text: `-I` leaves `PYTHONIOENCODING` aside, and a
        // pipe's text is in the console's code page, not UTF-8.
        let mut raw = Vec::new();
        let _ = leftovers
            .child(at)
            .stdout
            .take()
            .expect("its output")
            .read_to_end(&mut raw);
        let out = String::from_utf8_lossy(&raw).into_owned();
        let closed = Instant::now();
        let _ = leftovers.child(at).wait();
        println!("X1P3 escape mode={mode}\n{out}");
        for line in out.lines() {
            if mode == "flag" && line.contains("refused=") {
                flag_refused = true;
            }
            if let Some(pid) = line
                .split("pid=")
                .nth(1)
                .and_then(|pid| pid.trim().parse::<u32>().ok())
            {
                let started = windows_tree::start_of(pid);
                leftovers.hold(pid);
                left.push((mode, pid, started, closed));
            }
        }
    }
    assert!(
        flag_refused,
        "CREATE_BREAKAWAY_FROM_JOB was not refused in a run's job"
    );
    for (mode, pid, started, closed) in left {
        assert!(
            gone_by(pid, started, closed + Duration::from_secs(3)),
            "a run's ping ({mode}) outlived the run: it left its job, or the job did not end with its root"
        );
    }
}
