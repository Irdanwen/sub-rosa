//! The stop of a runtime's tree (lot X1): its refusals, pure, on every
//! system; a real group stop on macOS and Linux, a real tree stop on
//! Windows, each taking only processes the test started.

use super::*;

/// The lib's test binary on Windows asks for Common Controls 6, as the
/// app's manifest does (lot X1): it links what the app links, and without
/// it the loader stops it before any test (`STATUS_ENTRYPOINT_NOT_FOUND`,
/// `comctl32!TaskDialogIndirect`). A linker directive of this test module
/// alone, so the app's own manifest is untouched.
#[cfg(windows)]
#[used]
#[link_section = ".drectve"]
static COMMON_CONTROLS_6: [u8; 168] = *b" /MANIFESTDEPENDENCY:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\" ";

/// The closed list of the groups the app started (lot X1, third pass).
#[cfg(unix)]
#[path = "process_groups_tests.rs"]
mod groups_tests;

#[cfg(unix)]
#[test]
fn a_group_stop_refuses_one_or_less_out_of_range_and_the_apps_own_group() {
    let own: libc::pid_t = 4242;
    let ancestors: [libc::pid_t; 2] = [4100, 3900];
    assert_eq!(group_of(0, own, &ancestors), Err(Refused::System));
    assert_eq!(group_of(1, own, &ancestors), Err(Refused::System));
    assert_eq!(
        group_of(u32::MAX, own, &ancestors),
        Err(Refused::OutOfRange)
    );
    assert_eq!(
        group_of(
            u32::try_from(libc::pid_t::MAX).unwrap() + 1,
            own,
            &ancestors
        ),
        Err(Refused::OutOfRange)
    );
    assert_eq!(group_of(4242, own, &ancestors), Err(Refused::Own));
    assert_eq!(group_of(4100, own, &ancestors), Err(Refused::Ancestor));
    assert_eq!(group_of(3900, own, &ancestors), Err(Refused::Ancestor));
    assert_eq!(group_of(2, own, &ancestors), Ok(2));
    assert_eq!(group_of(4243, own, &ancestors), Ok(4243));
}

/// The real chain of this test's ancestors: its parent's group first, and
/// every group up to init's, each a group a process of the chain is in.
#[cfg(unix)]
#[test]
fn the_ancestors_groups_are_read_up_the_real_chain() {
    let groups = ancestor_groups();
    // SAFETY: getppid/getpgid only read.
    let parent_group = unsafe { libc::getpgid(libc::getppid()) };
    assert_eq!(groups.first(), Some(&parent_group), "{groups:?}");
    assert!(groups.iter().all(|group| *group > 0), "{groups:?}");
    assert!(groups.len() <= MAX_ANCESTORS, "{groups:?}");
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

/// Set in a copy of a test: the part of it the copy plays.
#[cfg(unix)]
const INNER: &str = "SUBROSA_X1_GROUP_STOP_INNER";

/// The top copy's pid, for the leaf of the ancestors' test (its
/// grandparent).
#[cfg(unix)]
const TOP: &str = "SUBROSA_X1_GROUP_STOP_TOP";

/// A copy of this test binary that runs the test `name` of this module
/// alone, playing `role`, in a group of its own (made before it runs).
#[cfg(unix)]
fn copy_of(name: &str, role: &str) -> std::process::Command {
    use std::os::unix::process::CommandExt as _;
    let exe = std::env::current_exe().expect("this test binary");
    let mut command = std::process::Command::new(exe);
    command
        .args([
            "--exact",
            &format!("hermes_bridge::process_kill::tests::{name}"),
        ])
        .args(["--nocapture", "--test-threads=1"])
        .env(INNER, role)
        .process_group(0)
        .stdin(std::process::Stdio::null());
    command
}

/// The part of `name` a copy plays (`None` in the test itself).
#[cfg(unix)]
fn role() -> Option<String> {
    std::env::var(INNER).ok()
}

/// Makes the copy lead a group of its own, or stops it before anything is
/// signalled: a stop that goes wrong in a copy must end that copy alone,
/// never the suite that runs it.
#[cfg(unix)]
fn lead_own_group() {
    // SAFETY: getpgrp/getpid/setpgid on this process only.
    unsafe {
        if libc::getpgrp() != libc::getpid() {
            libc::setpgid(0, 0);
        }
        assert_eq!(
            libc::getpgrp(),
            libc::getpid(),
            "a copy must lead its own group before it stops anything"
        );
    }
}

/// Runs the test `name` in a sacrificial copy playing `role`, and asserts
/// it ended well and printed `ok`. The copy leads a group of its own; on
/// Linux it runs in a process space of its own too (`bwrap
/// --unshare-pid`): procps-ng 4.0.2 reads `/bin/kill -KILL -123456` as
/// `kill(-1, SIGKILL)`, every process of the account (it keeps the first
/// digit, 2026-11-28), and a stop that does so ends that space alone. A
/// stop that takes a group it must refuse kills the copy (or its parent)
/// with SIGKILL: the copy's status says so.
#[cfg(unix)]
fn in_a_sacrificial_copy(name: &str, role: &str, ok: &str) {
    use std::os::unix::process::CommandExt as _;
    let copy = copy_of(name, role);
    let output = if cfg!(target_os = "linux") {
        let bwrap = |extra: &[&std::ffi::OsStr]| {
            let mut command = std::process::Command::new("bwrap");
            command
                .args(["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc"])
                .args(["--unshare-pid", "--die-with-parent", "--"])
                .args(extra)
                .process_group(0)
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
        let mut extra = vec![copy.get_program()];
        extra.extend(copy.get_args());
        let mut command = bwrap(&extra);
        for (key, value) in copy.get_envs() {
            if let Some(value) = value {
                command.env(key, value);
            }
        }
        command.output()
    } else {
        let mut copy = copy;
        copy.output()
    }
    .expect("run the copy");
    let out = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && out.contains(ok),
        "the copy ({role}): {:?}\n{out}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The stop itself: a group with a forked child, and a second group beside
/// it. The first goes whole; the second stays.
#[cfg(unix)]
fn the_stop_takes_its_group_alone() {
    use std::io::BufRead as _;
    use std::os::unix::process::CommandExt as _;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let mut doomed = spawn_held(
        Command::new("/bin/sh")
            .args(["-c", "/bin/sleep 300 & echo $!; exec /bin/sleep 300"])
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    )
    .expect("spawn the group to stop");
    let mut line = String::new();
    std::io::BufReader::new(doomed.stdout.take().expect("its output"))
        .read_line(&mut line)
        .expect("the forked child's pid");
    let forked: libc::pid_t = line.trim().parse().expect("a pid");
    let mut spared = spawn_held(
        Command::new("/bin/sleep")
            .arg("300")
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    )
    .expect("spawn the group to spare");

    // From here this process can start nothing (its own copy of the test,
    // see below): a stop that runs a program to signal, a `/bin/kill`,
    // cannot, and its group outlives it. `killpg(2)` needs no process.
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit/setrlimit on a struct this frame owns; the soft
    // limit only goes down.
    unsafe {
        assert_eq!(libc::getrlimit(libc::RLIMIT_NPROC, &mut limit), 0);
        limit.rlim_cur = 0;
        assert_eq!(libc::setrlimit(libc::RLIMIT_NPROC, &limit), 0);
    }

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
/// group, without starting a program. It runs in a sacrificial copy (its
/// limit of processes lowered to none does not reach the other tests).
#[cfg(unix)]
#[test]
fn a_group_stop_takes_its_group_and_no_other() {
    if role().is_some() {
        lead_own_group();
        the_stop_takes_its_group_alone();
        return;
    }
    in_a_sacrificial_copy(
        "a_group_stop_takes_its_group_and_no_other",
        "stop",
        "X1-GROUP-STOP-OK",
    );
}

/// The app's own group is never stopped, on the real group (`getpgrp`):
/// a copy that leads its group, with a witness in it, asks for the stop of
/// that group (and of 0, 1, -1 and past `pid_t`); the copy and its witness
/// must live (lot X1, second pass, M1). A guard that let one through would
/// end the copy by its own `killpg`.
#[cfg(unix)]
#[test]
fn a_stop_of_the_apps_own_group_is_refused_on_its_real_group() {
    use std::process::{Command, Stdio};
    if role().is_none() {
        in_a_sacrificial_copy(
            "a_stop_of_the_apps_own_group_is_refused_on_its_real_group",
            "own",
            "X1-OWN-GROUP-SPARED",
        );
        return;
    }
    lead_own_group();
    let mut witness = Command::new("/bin/sleep")
        .arg("120")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the witness, in the copy's group");
    // SAFETY: getpgrp only reads.
    let own = u32::try_from(unsafe { libc::getpgrp() }).expect("a group");
    let beyond = u32::try_from(libc::pid_t::MAX).unwrap() + 1;
    for value in [own, 0, 1, u32::MAX, beyond] {
        kill_process_group(value);
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(
            matches!(witness.try_wait(), Ok(None)),
            "the stop of {value} took the copy's own group"
        );
    }
    // SAFETY: the witness this copy started, by its exact pid.
    unsafe {
        libc::kill(witness.id() as libc::pid_t, libc::SIGKILL);
    }
    let _ = witness.wait();
    println!("X1-OWN-GROUP-SPARED");
}

/// No ancestor's group is ever stopped, up the real chain (lot X1, second
/// pass, B2): three copies, each leading its group, top, middle and leaf.
/// The leaf asks for the stop of its parent's group and of its
/// grandparent's; both must live and say so. A guard that forgot the
/// ancestors, or stopped at the parent, would end one of them by SIGKILL.
#[cfg(unix)]
#[test]
fn a_stop_of_an_ancestors_group_is_refused_up_the_chain() {
    const NAME: &str = "a_stop_of_an_ancestors_group_is_refused_up_the_chain";
    let Some(role) = role() else {
        in_a_sacrificial_copy(NAME, "top", "X1-ANCESTOR-top-SPARED");
        return;
    };
    lead_own_group();
    match role.as_str() {
        "top" | "mid" => {
            let next = if role == "top" { "mid" } else { "leaf" };
            let mut child = copy_of(NAME, next);
            if role == "mid" {
                // SAFETY: getppid only reads.
                child.env(TOP, unsafe { libc::getppid() }.to_string());
            }
            let output = child.output().expect("the next copy");
            let out = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && out.contains(&format!("X1-ANCESTOR-{next}-SPARED")),
                "the {next} copy: {:?}\n{out}\n{}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            );
            // A stop of this group that arrives late is still seen.
            std::thread::sleep(std::time::Duration::from_millis(300));
            println!("X1-ANCESTOR-{role}-SPARED");
        }
        "leaf" => {
            // SAFETY: getppid only reads.
            let parent = unsafe { libc::getppid() };
            let top: libc::pid_t = std::env::var(TOP)
                .expect("the top copy's pid")
                .parse()
                .expect("a pid");
            for ancestor in [parent, top] {
                // SAFETY: getpgid only reads.
                let group = unsafe { libc::getpgid(ancestor) };
                assert_eq!(group, ancestor, "each copy leads its own group");
                kill_process_group(u32::try_from(group).expect("a group"));
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
            println!("X1-ANCESTOR-leaf-SPARED");
        }
        other => panic!("no such part: {other}"),
    }
}

/// What `tracing` emits while `body` runs.
#[cfg(unix)]
fn logs_from(body: impl FnOnce()) -> String {
    use std::sync::{Arc, Mutex};
    #[derive(Clone, Default)]
    struct Captured(Arc<Mutex<Vec<u8>>>);
    impl std::io::Write for Captured {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Captured {
        type Writer = Captured;
        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }
    let captured = Captured::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(captured.clone())
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .finish();
    tracing::subscriber::with_default(subscriber, body);
    let bytes = captured.0.lock().unwrap().clone();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// A `killpg` that fails says so, with its group and its errno, and does
/// nothing else (lot X1, second pass, B3): the pid of a process that leads
/// no group (`ESRCH`, nothing can be sent), and the process is left as it
/// was.
#[cfg(unix)]
#[test]
fn a_failed_group_stop_is_logged_with_its_group_and_errno() {
    use std::io::BufRead as _;
    use std::os::unix::process::CommandExt as _;
    use std::process::{Command, Stdio};

    /// The processes this test started, ended by their exact pids however
    /// it ends: the sleeper first, while its shell still holds its pid.
    struct Exact(Vec<libc::pid_t>);
    impl Drop for Exact {
        fn drop(&mut self) {
            for pid in &self.0 {
                // SAFETY: a process this test started, by its exact pid.
                unsafe {
                    libc::kill(*pid, libc::SIGKILL);
                }
            }
        }
    }

    let mut shell = Command::new("/bin/sh")
        .args(["-c", "/bin/sleep 120 & echo $!; wait"])
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the shell");
    let mut line = String::new();
    std::io::BufReader::new(shell.stdout.take().expect("its output"))
        .read_line(&mut line)
        .expect("the sleeper's pid");
    let sleeper: libc::pid_t = line.trim().parse().expect("a pid");
    let shell_pid = libc::pid_t::try_from(shell.id()).expect("a pid");
    let exact = Exact(vec![sleeper, shell_pid]);
    // Written as held, its leader the sleeper itself: the stop reaches
    // `killpg`, which finds no group of that number.
    let held = groups::write_for_tests(u32::try_from(sleeper).expect("a pid"));

    let logs = logs_from(|| kill_process_group(u32::try_from(sleeper).expect("a pid")));
    groups::release(sleeper, held);

    assert!(logs.contains("a process-group stop failed"), "{logs}");
    assert!(logs.contains(&format!("pgid={sleeper}")), "{logs}");
    assert!(logs.contains(&format!("errno={}", libc::ESRCH)), "{logs}");
    // SAFETY: signal 0 sends nothing: is the sleeper still there?
    assert_eq!(
        unsafe { libc::kill(sleeper, 0) },
        0,
        "the failed stop did something else"
    );
    drop(exact);
    let _ = shell.wait();
}

/// What a Windows test started, ended however the test ends, a failed
/// assertion included (lot X1, second pass, B10). It owns the children the
/// test spawned, so their pids cannot be given to another process while it
/// ends them: each one's job, itself, and what it started (by a walk of the
/// guard's own, [`descendants_of`]); and the processes it holds by their
/// exact pid and start. A test that
/// fails before its own cleanup leaves nothing running (a `ping` left alive
/// once held the suite's output file).
#[cfg(windows)]
#[derive(Default)]
struct Leftovers {
    children: Vec<std::process::Child>,
    exact: Vec<(u32, Option<u64>)>,
}

#[cfg(windows)]
impl Leftovers {
    /// Takes `child`; [`Leftovers::child`] gives it back by the index.
    fn own(&mut self, child: std::process::Child) -> usize {
        self.children.push(child);
        self.children.len() - 1
    }

    fn child(&mut self, at: usize) -> &mut std::process::Child {
        &mut self.children[at]
    }

    /// `pid`, by its start as a snapshot reads it now.
    fn hold(&mut self, pid: u32) {
        let started = windows_tree::snapshot()
            .into_iter()
            .find(|entry| entry.pid == pid)
            .and_then(|entry| entry.started);
        self.exact.push((pid, started));
    }
}

/// What `roots` started, by a walk of the guard's own over `entries`
/// (a child names its parent and started no earlier), never through the
/// stop under test: a broken stop must not keep the guard from ending
/// what it left.
#[cfg(windows)]
fn descendants_of(entries: &[Entry], roots: &[u32]) -> Vec<(u32, Option<u64>)> {
    let mut found: Vec<Entry> = entries
        .iter()
        .filter(|entry| roots.contains(&entry.pid))
        .copied()
        .collect();
    let mut at = 0;
    while let Some(parent) = found.get(at).copied() {
        at += 1;
        for entry in entries {
            let child = entry.parent == parent.pid
                && entry.pid != parent.pid
                && entry
                    .started
                    .zip(parent.started)
                    .is_some_and(|(c, p)| c >= p)
                && !found.iter().any(|known| known.pid == entry.pid);
            if child {
                found.push(*entry);
            }
        }
    }
    found
        .into_iter()
        .filter(|entry| !roots.contains(&entry.pid))
        .map(|entry| (entry.pid, entry.started))
        .collect()
}

#[cfg(windows)]
impl Drop for Leftovers {
    fn drop(&mut self) {
        // Their handles are still open here: their pids are still theirs.
        let roots: Vec<u32> = self.children.iter().map(std::process::Child::id).collect();
        let below = descendants_of(&windows_tree::snapshot(), &roots);
        for child in &mut self.children {
            windows_job::stop(child.id());
            let _ = child.kill();
            let _ = child.wait();
        }
        for (pid, started) in below.iter().chain(&self.exact) {
            windows_tree::terminate(*pid, *started);
        }
    }
}

/// Every process now, with its parent and its program's name.
#[cfg(windows)]
fn named_snapshot() -> Vec<(u32, u32, String)> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    let mut out = Vec::new();
    // SAFETY: a snapshot handle, closed below.
    let Ok(snap) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return out;
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: u32::try_from(std::mem::size_of::<PROCESSENTRY32W>()).unwrap(),
        ..Default::default()
    };
    // SAFETY: an entry sized as the API asks, on the snapshot above.
    let mut more = unsafe { Process32FirstW(snap, &mut entry) }.is_ok();
    while more {
        let len = entry
            .szExeFile
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(entry.szExeFile.len());
        let name = String::from_utf16_lossy(&entry.szExeFile[..len]).to_lowercase();
        out.push((entry.th32ProcessID, entry.th32ParentProcessID, name));
        // SAFETY: as for the first entry.
        more = unsafe { Process32NextW(snap, &mut entry) }.is_ok();
    }
    // SAFETY: the snapshot opened above.
    let _ = unsafe { CloseHandle(snap) };
    out
}

/// Whether `pid` is still the process that started at `started`.
#[cfg(windows)]
fn still_there(pid: u32, started: Option<u64>) -> bool {
    windows_tree::snapshot()
        .iter()
        .any(|entry| entry.pid == pid && entry.started == started)
}

/// Waits up to 5 s for `pid` (started at `started`) to be gone.
#[cfg(windows)]
fn gone_soon(pid: u32, started: Option<u64>) -> bool {
    let start = std::time::Instant::now();
    while still_there(pid, started) {
        if start.elapsed() > std::time::Duration::from_secs(5) {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    true
}

/// A real tree stop on Windows, the second line, called alone (a process
/// the app did not put in a job; the stop itself never reaches it for such
/// a pid, lot X1, third pass): `cmd` and the `ping` it started go, a second
/// `cmd` beside them stays.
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
    let mut leftovers = Leftovers::default();
    let doomed = leftovers.own(spawn());
    let spared = leftovers.own(spawn());
    let doomed_pid = leftovers.child(doomed).id();
    let start = Instant::now();
    let child = loop {
        let found = windows_tree::snapshot()
            .into_iter()
            .find(|entry| entry.parent == doomed_pid && entry.started.is_some());
        if let Some(found) = found {
            break found;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "cmd started no child"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    leftovers.hold(child.pid);
    // The spared tree's `ping` too, by its exact pid: a stop that left it
    // would leave it to the guard.
    let spared_pid = leftovers.child(spared).id();
    let start = Instant::now();
    let spared_child = loop {
        let found = windows_tree::snapshot()
            .into_iter()
            .find(|entry| entry.parent == spared_pid && entry.started.is_some());
        if let Some(found) = found {
            break found;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "the second cmd started no child"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    leftovers.hold(spared_child.pid);

    assert_eq!(stop_tree(doomed_pid), Ok(()));

    let start = Instant::now();
    while matches!(leftovers.child(doomed).try_wait(), Ok(None)) {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "the root outlived its stop"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        gone_soon(child.pid, child.started),
        "the child outlived its tree's stop"
    );
    assert!(
        matches!(leftovers.child(spared).try_wait(), Ok(None)),
        "the stop of one tree took another"
    );
    // Its own cleanup when it passes; the guard is for when it fails.
    let _ = stop_tree(leftovers.child(spared).id());
    let _ = leftovers.child(spared).wait();
}

/// The guard of the Windows tests ends what it holds when a test fails:
/// a `ping` it holds is gone once the failing test has unwound.
#[cfg(windows)]
#[test]
fn a_failed_tests_processes_are_ended_by_its_guard() {
    use std::process::{Command, Stdio};
    let mut ping = Command::new("ping.exe")
        .args(["-n", "300", "127.0.0.4"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn ping");
    let pid = ping.id();
    let started = windows_tree::snapshot()
        .into_iter()
        .find(|entry| entry.pid == pid)
        .and_then(|entry| entry.started);
    let failed = std::panic::catch_unwind(|| {
        let mut leftovers = Leftovers::default();
        leftovers.hold(pid);
        panic!("a test that fails before its cleanup");
    });
    assert!(failed.is_err());
    let ended = gone_soon(pid, started);
    let _ = ping.kill();
    let _ = ping.wait();
    assert!(ended, "the guard left the failed test's ping running");
}

/// A process a run started whose parent has ended (a `cmd` that returns at
/// once after `start /b`: Windows ties it to no tree) goes with its run's
/// stop, by the run's job (lot X1, second pass, B1); a run beside it, in a
/// job of its own, stays.
#[cfg(windows)]
#[test]
fn a_detached_grandchild_goes_with_its_runs_job() {
    use std::os::windows::process::CommandExt as _;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let before: std::collections::HashSet<u32> = named_snapshot()
        .into_iter()
        .map(|(pid, _, _)| pid)
        .collect();
    let mut leftovers = Leftovers::default();
    let root = leftovers.own(
        spawn_held(
            Command::new("cmd.exe")
                .raw_arg(
                    "/d /c \"cmd /d /c start \"\" /b ping -n 300 127.0.0.2 >nul & ping -n 301 127.0.0.1 >nul\"",
                )
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
        )
        .expect("spawn the run's cmd in its job"),
    );
    let spared = leftovers.own(
        spawn_held(
            Command::new("cmd.exe")
                .args(["/d", "/c", "ping -n 300 127.0.0.3 >nul"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
        )
        .expect("spawn the other run's cmd in its job"),
    );
    let root_pid = leftovers.child(root).id();
    let spared_pid = leftovers.child(spared).id();
    let start = Instant::now();
    let (orphan, child) = loop {
        let now = named_snapshot();
        let live: std::collections::HashSet<u32> = now.iter().map(|(pid, _, _)| *pid).collect();
        let pings: Vec<&(u32, u32, String)> = now
            .iter()
            .filter(|(pid, _, name)| name == "ping.exe" && !before.contains(pid))
            .collect();
        let child = pings
            .iter()
            .find(|(_, parent, _)| *parent == root_pid)
            .map(|(pid, _, _)| *pid);
        let orphan = pings
            .iter()
            .find(|(_, parent, _)| {
                *parent != root_pid && *parent != spared_pid && !live.contains(parent)
            })
            .map(|(pid, _, _)| *pid);
        if let (Some(orphan), Some(child)) = (orphan, child) {
            break (orphan, child);
        }
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "no detached ping and child ping: {pings:?}"
        );
        std::thread::sleep(Duration::from_millis(100));
    };
    leftovers.hold(orphan);
    leftovers.hold(child);
    let entries = windows_tree::snapshot();
    let started = |pid: u32| {
        entries
            .iter()
            .find(|e| e.pid == pid)
            .and_then(|e| e.started)
    };
    let (orphan_started, child_started) = (started(orphan), started(child));
    // No tree reaches it: the snapshot's tree of the root does not hold it.
    let tree = tree_of(&entries, root_pid, 0).expect("the root's tree");
    assert!(
        !tree.contains(&orphan),
        "the detached ping is in its tree: {tree:?}"
    );

    kill_process_group(root_pid);

    let stop = Instant::now();
    while matches!(leftovers.child(root).try_wait(), Ok(None)) {
        assert!(
            stop.elapsed() < Duration::from_secs(5),
            "the root outlived its stop"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        gone_soon(child, child_started),
        "the child ping outlived its run's stop"
    );
    assert!(
        gone_soon(orphan, orphan_started),
        "the detached ping outlived its run's stop: it was not in the run's job"
    );
    assert!(
        matches!(leftovers.child(spared).try_wait(), Ok(None)),
        "the stop of one run's job took another run"
    );
    // Its own cleanup when it passes; the guard is for when it fails.
    kill_process_group(leftovers.child(spared).id());
    let _ = leftovers.child(spared).wait();
}

/// What a function of macOS and Linux says on Windows: an error, in the
/// person's language, never a success.
#[test]
fn a_unix_only_function_says_so() {
    let error = not_on_windows();
    assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
    assert!(error.to_string().contains("Windows"), "{error}");
}

/// The verdict of the Windows stop's table (lot X1, third pass), pure: a
/// root the table does not hold is refused, one whose start is not the one
/// it entered (or cannot be read) too; only the root it entered goes.
#[test]
fn a_stop_goes_only_for_a_root_the_table_holds_with_its_start() {
    assert_eq!(held_verdict(None, Some(10)), Err(Refused::NotHeld));
    assert_eq!(held_verdict(None, None), Err(Refused::NotHeld));
    assert_eq!(
        held_verdict(Some(10), Some(11)),
        Err(Refused::LeaderChanged)
    );
    assert_eq!(held_verdict(Some(10), None), Err(Refused::LeaderChanged));
    assert_eq!(held_verdict(Some(10), Some(10)), Ok(()));
}

/// The Windows stop's table of the runs the app started, the end of a run
/// whose root ends alone, and the way out of a job (lot X1, third pass).
#[cfg(windows)]
#[path = "process_kill_win_tests.rs"]
mod win;
