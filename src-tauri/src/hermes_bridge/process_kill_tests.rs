//! The stop of a runtime's tree (lot X1): its refusals, pure, on every
//! system; a real group stop on macOS and Linux, a real tree stop on
//! Windows, each taking only processes the test started.

use super::*;

#[cfg(unix)]
#[test]
fn a_group_stop_refuses_one_or_less_out_of_range_and_the_apps_own_group() {
    let own: libc::pid_t = 4242;
    assert_eq!(group_of(0, own), Err(Refused::System));
    assert_eq!(group_of(1, own), Err(Refused::System));
    assert_eq!(group_of(u32::MAX, own), Err(Refused::OutOfRange));
    assert_eq!(
        group_of(u32::try_from(libc::pid_t::MAX).unwrap() + 1, own),
        Err(Refused::OutOfRange)
    );
    assert_eq!(group_of(4242, own), Err(Refused::Own));
    assert_eq!(group_of(2, own), Ok(2));
    assert_eq!(group_of(4243, own), Ok(4243));
}

fn entry(pid: u32, parent: u32, started: Option<u64>) -> Entry {
    Entry {
        pid,
        parent,
        started,
    }
}

#[test]
fn a_tree_stop_refuses_the_system_the_app_and_a_tree_that_holds_it() {
    let entries = [
        entry(100, 50, Some(10)),
        entry(200, 100, Some(20)),
        entry(300, 200, Some(30)),
    ];
    for root in 0..=4 {
        assert_eq!(tree_of(&entries, root, 999), Err(Refused::System));
    }
    assert_eq!(tree_of(&entries, 100, 100), Err(Refused::Own));
    // The app is a grandchild of the root: the whole stop is refused.
    assert_eq!(tree_of(&entries, 100, 300), Err(Refused::Own));
    assert_eq!(tree_of(&entries, 100, 999), Ok(vec![100, 200, 300]));
}

#[test]
fn a_tree_is_its_children_by_parent_and_start_never_a_reused_pid() {
    let entries = [
        entry(100, 50, Some(10)),
        entry(200, 100, Some(20)),
        // Its parent's pid is 100, but it started before 100 did: a pid
        // reused, not a child.
        entry(250, 100, Some(5)),
        // Its start cannot be read: never taken.
        entry(260, 100, None),
        entry(300, 200, Some(30)),
        entry(400, 7, Some(40)),
    ];
    assert_eq!(tree_of(&entries, 100, 999), Ok(vec![100, 200, 300]));
    assert_eq!(tree_of(&entries, 400, 999), Ok(vec![400]));
    // A root that is gone, or whose start is unknown: nothing.
    assert_eq!(tree_of(&entries, 777, 999), Ok(Vec::new()));
    assert_eq!(tree_of(&entries, 260, 999), Ok(Vec::new()));
}

/// Set in the copy of this test that runs in a process space of its own.
#[cfg(unix)]
const INNER: &str = "SUBROSA_X1_GROUP_STOP_INNER";

/// The stop itself: a group with a forked child, and a second group beside
/// it. The first goes whole; the second stays.
#[cfg(unix)]
fn the_stop_takes_its_group_alone() {
    use std::io::BufRead as _;
    use std::os::unix::process::CommandExt as _;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let mut doomed = Command::new("/bin/sh")
        .args(["-c", "/bin/sleep 300 & echo $!; exec /bin/sleep 300"])
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn the group to stop");
    let mut line = String::new();
    std::io::BufReader::new(doomed.stdout.take().expect("its output"))
        .read_line(&mut line)
        .expect("the forked child's pid");
    let forked: libc::pid_t = line.trim().parse().expect("a pid");
    let mut spared = Command::new("/bin/sleep")
        .arg("300")
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn the group to spare");

    kill_process_group(doomed.id());

    let start = Instant::now();
    while matches!(doomed.try_wait(), Ok(None)) {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "the leader outlived its stop"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    // The forked child, adopted elsewhere: gone too (signal 0 sends nothing).
    // SAFETY: kill(2) with signal 0 only asks whether the pid exists.
    while unsafe { libc::kill(forked, 0) } == 0 {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "the forked child outlived its group's stop"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        matches!(spared.try_wait(), Ok(None)),
        "the stop of one group took another"
    );
    kill_process_group(spared.id());
    let _ = spared.wait();
    println!("X1-GROUP-STOP-OK");
}

/// A real group stop takes the group and its forked child, and no other
/// group. On Linux it runs in a process space of its own (`bwrap
/// --unshare-pid`): a stop that reached every process of the account (the
/// `/bin/kill -KILL -<pid>` of procps-ng 4.0.2 did, 2026-11-28) then ends
/// that space alone, and this test fails instead of the machine's session.
#[cfg(unix)]
#[test]
fn a_group_stop_takes_its_group_and_no_other() {
    if std::env::var_os(INNER).is_some() || cfg!(not(target_os = "linux")) {
        the_stop_takes_its_group_alone();
        return;
    }
    let bwrap = |extra: &[&std::ffi::OsStr]| {
        let mut command = std::process::Command::new("bwrap");
        command
            .args(["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc"])
            .args(["--unshare-pid", "--die-with-parent", "--"])
            .args(extra)
            .stdin(std::process::Stdio::null());
        command
    };
    let here = bwrap(&[std::ffi::OsStr::new("/bin/true")])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    assert!(
        here,
        "on Linux this test needs bwrap (bubblewrap) to run the stop in a process space of its own"
    );
    let exe = std::env::current_exe().expect("this test binary");
    let output = bwrap(&[
        exe.as_os_str(),
        std::ffi::OsStr::new("--exact"),
        std::ffi::OsStr::new(
            "hermes_bridge::process_kill::tests::a_group_stop_takes_its_group_and_no_other",
        ),
        std::ffi::OsStr::new("--nocapture"),
        std::ffi::OsStr::new("--test-threads=1"),
    ])
    .env(INNER, "1")
    .output()
    .expect("run the stop in its own process space");
    let out = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && out.contains("X1-GROUP-STOP-OK"),
        "the stop in its own process space: {:?}\n{out}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A real tree stop on Windows: `cmd` and the `ping` it started go, a
/// second `cmd` beside them stays.
#[cfg(windows)]
#[test]
fn a_tree_stop_takes_the_tree_and_no_other() {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let spawn = || {
        Command::new("cmd.exe")
            .args(["/d", "/c", "ping -n 300 127.0.0.1 >nul"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn cmd")
    };
    let mut doomed = spawn();
    let mut spared = spawn();
    let start = Instant::now();
    let child = loop {
        let found = windows_tree::snapshot()
            .into_iter()
            .find(|entry| entry.parent == doomed.id() && entry.started.is_some());
        if let Some(found) = found {
            break found;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "cmd started no child"
        );
        std::thread::sleep(Duration::from_millis(50));
    };

    kill_process_group(doomed.id());

    let start = Instant::now();
    while matches!(doomed.try_wait(), Ok(None)) {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "the root outlived its stop"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    while windows_tree::snapshot()
        .iter()
        .any(|entry| entry.pid == child.pid && entry.started == child.started)
    {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "the child outlived its tree's stop"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        matches!(spared.try_wait(), Ok(None)),
        "the stop of one tree took another"
    );
    kill_process_group(spared.id());
    let _ = spared.wait();
}

/// What a function of macOS and Linux says on Windows: an error, in the
/// person's language, never a success.
#[test]
fn a_unix_only_function_says_so() {
    let error = not_on_windows();
    assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
    assert!(error.to_string().contains("Windows"), "{error}");
}
