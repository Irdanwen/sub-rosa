//! The reaper's tests (ADR-0140), apart from `jail_reaper.rs` so the module
//! stays under the size ceiling. Every signal goes through the test barrier
//! (`jail_reaper_gate.rs`), never mutated.

use super::*;

/// Stopping a jailed runtime kills every jailed orphan of the app: the
/// two tests that make one take turns.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// ADR-0140 (D5): a grandchild that left the runtime's session with
/// `setsid()` dies with the runtime all the same.
#[test]
fn a_process_that_left_the_session_dies_with_the_runtime() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mark = new_mark();
    let pid_file = tempfile::NamedTempFile::new().unwrap();
    let mut runtime = jailed_python();
    runtime
        .args([
            "-I",
            "-c",
            "import os,subprocess,sys,time\np=subprocess.Popen(['/bin/sleep','120'],start_new_session=True)\nopen(sys.argv[1],'w').write(str(p.pid))\ntime.sleep(120)\n",
        ])
        .arg(pid_file.path())
        // Never the harness's pipes: a survivor would hold them open.
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .env(JAIL_MARK_ENV, &mark);
    super::super::sandbox_profile::own_session(&mut runtime);
    let mut runtime = runtime.spawn().unwrap();
    let mut guard = LoopGuard::new(runtime.id(), &mark);
    let mut grandchild = 0u32;
    for _ in 0..100 {
        if let Ok(text) = std::fs::read_to_string(pid_file.path()) {
            if let Ok(pid) = text.trim().parse() {
                grandchild = pid;
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(grandchild > 0, "the grandchild never started");
    guard.session(grandchild);
    guard.process(grandchild);
    remember(runtime.id(), mark);
    // The runtime's teardown.
    super::super::kill_process_group(runtime.id());
    let _ = runtime.wait();
    // SAFETY: kill(2) with signal 0 only asks whether the pid exists.
    let alive = |pid: u32| unsafe { libc::kill(pid as libc::pid_t, 0) } == 0;
    let mut gone = false;
    for _ in 0..40 {
        if !alive(grandchild) {
            gone = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    if !gone {
        // SAFETY: cleanup of the test's own process.
        unsafe { libc::kill(grandchild as libc::pid_t, libc::SIGKILL) };
    }
    assert!(gone, "the grandchild outlived the runtime");
    assert_eq!(mark_of(runtime.id()), None);
}

/// A profile like the jail's as the reaper sees it: the marker allowed,
/// the canary refused.
fn jail_like() -> String {
    format!(
        "(version 1)\n(allow default)\n(deny mach-lookup (global-name \"{}\"))\n",
        super::super::sandbox_profile::JAIL_CANARY_SERVICE
    )
}

/// A stopped process (`p_stat`).
const SSTOP: u32 = 4;

/// A made-up table, every process read.
fn listed(table: &[(u32, Seen)]) -> impl Iterator<Item = (u32, Option<Seen>)> + '_ {
    table.iter().map(|&(pid, found)| (pid, Some(found)))
}

const DOUBLE_FORK: &str = "import os,sys,time\nif os.fork() == 0:\n    os.setsid()\n    if os.fork() == 0:\n        open(sys.argv[1], 'w').write('%d %d' % (os.getpid(), os.getsid(0)))\n        os.execve(sys.argv[2], [sys.argv[2], '120'], {})\n    os._exit(0)\ntime.sleep(120)\n";

/// The child gives up the app's responsibility (the private disclaim
/// attribute) and its session in one `posix_spawn`, with no environment.
const DISCLAIMED_SPAWN: &str = "import ctypes,os,sys,time\nlibc = ctypes.CDLL(None)\nif os.fork() == 0:\n    attr = ctypes.c_void_p()\n    libc.posix_spawnattr_init(ctypes.byref(attr))\n    d = libc.responsibility_spawnattrs_setdisclaim\n    d.argtypes = [ctypes.POINTER(ctypes.c_void_p), ctypes.c_int]\n    d(ctypes.byref(attr), 1)\n    libc.posix_spawnattr_setflags.argtypes = [ctypes.POINTER(ctypes.c_void_p), ctypes.c_short]\n    libc.posix_spawnattr_setflags(ctypes.byref(attr), 0x0400)\n    prog = sys.argv[2].encode()\n    argv = (ctypes.c_char_p * 3)(prog, b'120', None)\n    envp = (ctypes.c_char_p * 1)(None)\n    pid = ctypes.c_int()\n    libc.posix_spawn.argtypes = [ctypes.POINTER(ctypes.c_int), ctypes.c_char_p, ctypes.c_void_p, ctypes.POINTER(ctypes.c_void_p), ctypes.c_void_p, ctypes.c_void_p]\n    libc.posix_spawn(ctypes.byref(pid), prog, None, ctypes.byref(attr), argv, envp)\n    open(sys.argv[1], 'w').write(str(pid.value))\n    os._exit(0)\ntime.sleep(120)\n";

/// Python under a profile like the jail's: a carrier of the mark counts
/// only under the jail (ADR-0140, D2 of the audit).
fn jailed_python() -> std::process::Command {
    static PROFILE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    let profile = PROFILE.get_or_init(|| {
        let path = std::env::temp_dir().join(format!("sr-jail-like-{}.sb", std::process::id()));
        std::fs::write(&path, jail_like()).unwrap();
        path
    });
    let mut command = std::process::Command::new(super::super::SANDBOX_EXEC_PATH);
    command.arg("-f").arg(profile).arg("/usr/bin/python3");
    command
}

/// A runtime under `profile` whose child double-forks, leaves the
/// session and execs `program` with an empty environment: an orphan of
/// launchd without the mark. Returns the runtime and the orphan's pid.
fn runtime_with_an_orphan(
    profile: &str,
    program: &str,
) -> (std::process::Child, u32, String, LoopGuard) {
    runtime_with_an_orphan_by(profile, program, DOUBLE_FORK)
}

fn runtime_with_an_orphan_by(
    profile: &str,
    program: &str,
    script: &str,
) -> (std::process::Child, u32, String, LoopGuard) {
    let mark = new_mark();
    let pid_file = tempfile::NamedTempFile::new().unwrap();
    let profile_file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(profile_file.path(), profile).unwrap();
    let mut runtime = std::process::Command::new(super::super::SANDBOX_EXEC_PATH);
    runtime
        .arg("-f")
        .arg(profile_file.path())
        .args(["/usr/bin/python3", "-I", "-c", script])
        .arg(pid_file.path())
        .arg(program)
        // Never the harness's pipes: a survivor would hold them open.
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .env(JAIL_MARK_ENV, &mark);
    super::super::sandbox_profile::own_session(&mut runtime);
    let runtime = runtime.spawn().unwrap();
    let mut guard = LoopGuard::new(runtime.id(), &mark);
    let mut orphan = 0u32;
    let mut session = None;
    for _ in 0..100 {
        if let Ok(text) = std::fs::read_to_string(pid_file.path()) {
            // The orphan's pid, then its session's when it gives one.
            let mut parts = text.split_whitespace().map(|part| part.parse::<u32>());
            if let Some(Ok(pid)) = parts.next() {
                orphan = pid;
                session = parts.next().and_then(Result::ok);
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(orphan > 0, "the orphan never started");
    guard.process(orphan);
    // A spawn with `POSIX_SPAWN_SETSID` leads its own session; a double
    // fork's session is its vanished middle process's.
    guard.session(session.unwrap_or(orphan));
    for _ in 0..40 {
        if parent_of(orphan) == Some(1) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert_eq!(parent_of(orphan), Some(1), "not an orphan");
    (runtime, orphan, mark, guard)
}

/// Stops the runtime as the app does; whether `orphan` died with it.
fn stop_and_check(mut runtime: std::process::Child, orphan: u32, mark: String) -> bool {
    remember(runtime.id(), mark);
    super::super::kill_process_group(runtime.id());
    let _ = runtime.wait();
    // SAFETY: kill(2) with signal 0 only asks whether the pid exists.
    let alive = |pid: u32| unsafe { libc::kill(pid as libc::pid_t, 0) } == 0;
    for _ in 0..40 {
        if !alive(orphan) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    // SAFETY: cleanup of the test's own process.
    unsafe { libc::kill(orphan as libc::pid_t, libc::SIGKILL) };
    false
}

/// ADR-0140 (F1): a double fork that leaves the session, loses its
/// parent and runs an Apple-signed program with an empty environment
/// dies with the runtime too.
#[test]
fn an_orphan_apple_program_without_the_mark_dies_with_the_runtime() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let (runtime, orphan, mark, _guard) = runtime_with_an_orphan(&jail_like(), "/bin/sleep");
    assert!(
        stop_and_check(runtime, orphan, mark),
        "the orphan outlived the runtime"
    );
}

/// ADR-0140 (M2): a program copied under a name ending in `.xpc` dies
/// too: the reaper looks at the profile, not the path.
#[test]
fn an_orphan_named_like_an_xpc_service_dies_with_the_runtime() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("wait.c");
    std::fs::write(
        &source,
        "#include <unistd.h>\nint main(void){for(;;)pause();}\n",
    )
    .unwrap();
    let program = dir.path().join("a.xpc/Contents/MacOS/a");
    std::fs::create_dir_all(program.parent().unwrap()).unwrap();
    let built = std::process::Command::new("/usr/bin/cc")
        .arg(&source)
        .arg("-o")
        .arg(&program)
        .status();
    if !built.is_ok_and(|status| status.success()) {
        eprintln!("no C compiler here; skipped");
        return;
    }
    let (runtime, orphan, mark, _guard) =
        runtime_with_an_orphan(&jail_like(), &program.to_string_lossy());
    assert!(
        stop_and_check(runtime, orphan, mark),
        "the .xpc copy outlived the runtime"
    );
}

/// 7th pass: an orphan that gave up the app's responsibility (disclaim)
/// and its session in one spawn, with no environment, dies too.
#[test]
fn a_disclaimed_orphan_dies_with_the_runtime() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let (runtime, orphan, mark, _guard) =
        runtime_with_an_orphan_by(&jail_like(), "/bin/sleep", DISCLAIMED_SPAWN);
    assert!(
        stop_and_check(runtime, orphan, mark),
        "the disclaimed orphan outlived the runtime"
    );
}

/// 7th pass: a tool's profile that allows everything is not the jail's.
#[test]
fn an_orphan_under_an_allow_everything_profile_is_spared() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let (runtime, orphan, mark, _guard) =
        runtime_with_an_orphan("(version 1)\n(allow default)\n", "/bin/sleep");
    assert!(
        !stop_and_check(runtime, orphan, mark),
        "an allow-everything orphan was killed"
    );
}

/// Final pass: a process that forks and exits in a tight loop (a new
/// pid as fast as the system gives one) is frozen with its group, then
/// killed, with everything it started: found by the mark it carries.
#[test]
fn a_process_that_keeps_changing_pid_dies_with_the_runtime() {
    a_looping_process_dies(true);
}

/// The same loop without the mark (its environment emptied): found only
/// as an orphan under the jail.
#[test]
fn a_looping_orphan_of_the_jail_dies_with_the_runtime() {
    a_looping_process_dies(false);
}

/// The two loops on a loaded machine (2026-11-09: each failed once in a
/// full suite under load, never alone): every pass of the sweep is slow
/// between finding a process and freezing it, so the loop's member found is
/// always gone by then (it lives microseconds). Its group is frozen through
/// a living member all the same.
#[test]
fn a_process_that_keeps_changing_pid_dies_on_a_loaded_machine() {
    let _slow = slow_passes();
    a_looping_process_dies(true);
}

/// The same, unmarked: found only as an orphan under the jail.
#[test]
fn a_looping_orphan_of_the_jail_dies_on_a_loaded_machine() {
    let _slow = slow_passes();
    a_looping_process_dies(false);
}

/// The cause of those two failures (ADR-0140, addendum 2026-11-09): on a loaded
/// machine every question a pass asks can come after the process it is
/// about is gone (a loop's member lives microseconds), and nothing was ever
/// found. Here every direct question answers as about a process gone: the
/// group of two orphans of the jail answers for them, through a living
/// member asked the same question, and both die. Without that, nothing.
#[test]
fn a_group_answers_for_a_member_gone_while_asked() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let script = "import os,sys,time\npids = []\nfor _ in range(2):\n    child = os.fork()\n    if child == 0:\n        time.sleep(120)\n        os._exit(0)\n    pids.append(str(child))\nopen(sys.argv[1], 'w').write(' '.join(pids))\n";
    let mark = new_mark();
    let pid_file = tempfile::NamedTempFile::new().unwrap();
    let mut parent = jailed_python();
    parent
        .args(["-I", "-c", script])
        .arg(pid_file.path())
        .env_clear()
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    super::super::sandbox_profile::own_session(&mut parent);
    let mut parent = parent.spawn().unwrap();
    let mut guard = LoopGuard::new(parent.id(), &mark);
    let _ = parent.wait();
    let mut children: Vec<u32> = Vec::new();
    for _ in 0..100 {
        if let Ok(text) = std::fs::read_to_string(pid_file.path()) {
            children = text
                .split_whitespace()
                .filter_map(|pid| pid.parse().ok())
                .collect();
            if children.len() == 2 {
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert_eq!(children.len(), 2, "the orphans never started");
    for child in &children {
        guard.process(*child);
        assert_eq!(
            seen(*child).map(|seen| seen.parent),
            Some(1),
            "not an orphan"
        );
    }
    // Past `SETTLED`, so a no about them would be kept.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    {
        let _hooks = hooks::with_hooks(|hooks| {
            hooks.as_if_gone = true;
            hooks.deadline = Some(std::time::Duration::from_secs(2));
        });
        reap_jailed_orphans(&mark);
    }
    let mut gone = false;
    for _ in 0..40 {
        if children
            .iter()
            .all(|child| seen(*child).is_none_or(|seen| seen.status == SZOMB))
        {
            gone = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(
        gone,
        "orphans of the jail outlived a sweep whose every question came late"
    );
}

/// The cause found under load (2026-11-09, traced): a fork loop's group
/// was frozen once, but a member forking at that instant left a child the
/// stop never reached, and the loop went on. Here the group is resumed
/// right after its first freeze (the escape, at its worst): the loop dies
/// all the same.
#[test]
fn a_loop_resumed_after_its_group_froze_dies_all_the_same() {
    let resumed = std::rc::Rc::new(std::cell::Cell::new(0u32));
    let count = resumed.clone();
    let _hooks = hooks::with_hooks(|hooks| {
        hooks.slow_pass = std::time::Duration::from_millis(150);
        hooks.after_the_group_freeze = Some(Box::new(move |group| {
            count.set(count.get() + 1);
            if count.get() == 1 {
                // Through the barrier: only a group this test created
                // and registered (`LoopGuard`) is resumed.
                super::super::jail_reaper_gate::killpg(group, libc::SIGCONT);
            }
        }));
    });
    a_looping_process_dies(true);
    assert!(resumed.get() >= 1, "the loop's group was never frozen");
}

/// A group number the jail had frozen
/// and that another program has since been given (simulated: the sweep
/// starts with the number of a group this test made OUTSIDE the jail as
/// one of its frozen groups) is never signalled: not by number, not member
/// by member, not as a link. The barrier only notes here, so a signal the
/// reaper tried would show, and would not be sent.
#[test]
fn a_recycled_group_number_is_never_signalled() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mark = new_mark();
    // Started after the mark: the belt alone would let it through.
    let mut outside = std::process::Command::new("/bin/sleep");
    outside
        .arg("30")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    super::super::sandbox_profile::own_session(&mut outside);
    let mut outside = outside.spawn().unwrap();
    let group = outside.id();
    for _ in 0..40 {
        if seen(group).is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let before = super::super::jail_reaper_gate::attempts().len();
    super::super::jail_reaper_gate::note_only_here(true);
    {
        let _hooks = hooks::with_hooks(|hooks| {
            hooks.seeded_groups = vec![group];
            hooks.deadline = Some(std::time::Duration::from_millis(500));
        });
        reap_mark(&mark);
        // And asked directly, with itself as the hint.
        let belt = Belt::for_this_app(mark_floor(&mark));
        let found = seen(group).unwrap();
        // SAFETY: getpgrp(2) and getsid(2) on the test itself.
        let (own_group, own_session) = unsafe { (libc::getpgrp() as u32, libc::getsid(0)) };
        assert!(!freeze_group(
            group,
            (group, found.started),
            &belt,
            own_group,
            own_session
        ));
    }
    super::super::jail_reaper_gate::note_only_here(false);
    let tried: Vec<_> = super::super::jail_reaper_gate::attempts()
        .into_iter()
        .skip(before)
        .filter(|attempt| {
            matches!(
                attempt.target,
                super::super::jail_reaper_gate::Target::Process(pid)
                    | super::super::jail_reaper_gate::Target::Group(pid) if pid == group
            )
        })
        .collect();
    let alive = outside.try_wait().unwrap().is_none();
    let _ = outside.kill();
    let _ = outside.wait();
    assert!(
        tried.is_empty(),
        "the reaper tried to signal a recycled group: {tried:?}"
    );
    assert!(alive);
}

/// The chase for a member of a group ends as soon as the group's list
/// is the same twice: a group of the person's (here one this test started,
/// outside the jail), whose members are never the jail's, is asked about
/// once, not `CHASE` times. Nothing is signalled.
#[test]
fn a_chase_ends_on_a_group_that_does_not_change() {
    let mark = new_mark();
    let belt = Belt::for_this_app(mark_floor(&mark));
    let mut outside = std::process::Command::new("/bin/sleep");
    outside
        .arg("30")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    super::super::sandbox_profile::own_session(&mut outside);
    let mut outside = outside.spawn().unwrap();
    let group = outside.id();
    for _ in 0..40 {
        if seen(group).is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let mut asked = 0;
    let found = living_member(group, &belt, |_, _| {
        asked += 1;
        false
    });
    let _ = outside.kill();
    let _ = outside.wait();
    assert!(found.is_none());
    assert_eq!(
        asked, 1,
        "a group that did not change was asked {asked} times"
    );
}

/// Slow passes on this thread while the returned guard lives: a loaded
/// machine, between reading a pass and freezing what it found.
fn slow_passes() -> hooks::Cleared {
    hooks::with_hooks(|hooks| hooks.slow_pass = std::time::Duration::from_millis(150))
}

fn a_looping_process_dies(marked: bool) {
    a_loop_dies(marked, "")
}

/// A loop whose every member moves to a
/// process group of its own (`setpgid(0, 0)`) right after the fork: no
/// group stays to freeze. Each member found is stopped as it is read, and a
/// stopped member forks nothing. Its new groups were not created by this
/// test as groups, so the barrier notes a signal to one (never sends it):
/// what kills the loop here is the stop of each member, through its
/// session, which this test made.
#[test]
fn a_loop_that_changes_group_at_each_fork_dies_with_the_runtime() {
    super::super::jail_reaper_gate::note_only_here(true);
    a_loop_dies(true, "        os.setpgid(0, 0)\n");
    super::super::jail_reaper_gate::note_only_here(false);
}

/// The same on a loaded machine.
#[test]
fn a_loop_that_changes_group_at_each_fork_dies_on_a_loaded_machine() {
    let _slow = slow_passes();
    super::super::jail_reaper_gate::note_only_here(true);
    a_loop_dies(true, "        os.setpgid(0, 0)\n");
    super::super::jail_reaper_gate::note_only_here(false);
}

/// A fork loop (`moves`: what each new member runs first), its first member
/// in a session of its own; the loop must not outlive the runtime's stop.
fn a_loop_dies(marked: bool, moves: &str) {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let loop_script = format!("import os,sys,time\nif os.fork() == 0:\n    os.setsid()\n    open(sys.argv[1], 'w').write(str(os.getpid()))\n    while True:\n        if os.fork():\n            os._exit(0)\n{moves}time.sleep(120)\n");
    let loop_script = loop_script.as_str();
    let mark = new_mark();
    let sid_file = tempfile::NamedTempFile::new().unwrap();
    let profile_file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(profile_file.path(), jail_like()).unwrap();
    let mut runtime = std::process::Command::new(super::super::SANDBOX_EXEC_PATH);
    runtime
        .arg("-f")
        .arg(profile_file.path())
        .args(["/usr/bin/python3", "-I", "-c", loop_script])
        .arg(sid_file.path())
        .env_clear()
        // Never the harness's pipes: a survivor would hold them open.
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    if marked {
        runtime.env(JAIL_MARK_ENV, &mark);
    }
    super::super::sandbox_profile::own_session(&mut runtime);
    let mut runtime = runtime.spawn().unwrap();
    // Whatever happens next, the loop dies with the test.
    let mut guard = LoopGuard::new(runtime.id(), &mark);
    let mut sid = 0i32;
    for _ in 0..100 {
        if let Ok(text) = std::fs::read_to_string(sid_file.path()) {
            if let Ok(value) = text.trim().parse() {
                sid = value;
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(sid > 0, "the loop never started");
    guard.session(sid as u32);
    std::thread::sleep(std::time::Duration::from_millis(300));
    // The session of each group's witness, right before its `killpg`.
    let witnessed = std::rc::Rc::new(std::cell::RefCell::new(Vec::<(u32, i32)>::new()));
    let before = super::super::jail_reaper_gate::attempts().len();
    {
        let record = witnessed.clone();
        let _hooks = hooks::with_hooks(|hooks| {
            hooks.before_the_group_signal = Some(Box::new(move |group, witness| {
                // SAFETY: getsid(2) on the witness, alive and checked.
                let session = unsafe { libc::getsid(witness as libc::pid_t) };
                record.borrow_mut().push((group, session));
            }))
        });
        remember(runtime.id(), mark);
        super::super::kill_process_group(runtime.id());
        let _ = runtime.wait();
    }
    // A signal the barrier refused (noted here, never sent) aimed at the
    // loop: a group whose witness was in the loop's session, or the
    // runtime's. Anything else is a process of someone else's.
    let ours = [sid, runtime.id() as i32];
    let stray: Vec<_> = super::super::jail_reaper_gate::attempts()
        .into_iter()
        .skip(before)
        .filter(|attempt| !attempt.sent)
        .filter(|attempt| match attempt.target {
            super::super::jail_reaper_gate::Target::Group(group) => !witnessed
                .borrow()
                .iter()
                .any(|(seen, session)| *seen == group && ours.contains(session)),
            super::super::jail_reaper_gate::Target::Process(_) => true,
        })
        .collect();
    assert!(
        stray.is_empty(),
        "the sweep aimed at something outside the loop: {stray:?}"
    );
    // What is left in the loop's session and still running (a killed
    // process waits a moment to be reaped by launchd).
    let running_in_session = || -> Vec<(u32, Seen)> {
        all_pids()
            .into_iter()
            // SAFETY: getsid(2) on pids read from the process table.
            .filter(|pid| unsafe { libc::getsid(*pid as libc::pid_t) } == sid)
            .filter_map(|pid| seen(pid).map(|seen| (pid, seen)))
            .filter(|(_, seen)| seen.status != SZOMB)
            .collect()
    };
    let mut left = running_in_session();
    for _ in 0..40 {
        if left.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
        left = running_in_session();
    }
    assert!(left.is_empty(), "the looping process survived: {left:?}");
}

/// The start sweep spares what a live runtime started: a jailed process
/// whose jailed parent's parent is the app is nobody's orphan.
#[test]
fn a_live_runtimes_processes_are_spared() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let script = "import os,sys,time\nchild = os.fork()\nif child == 0:\n    time.sleep(120)\n    os._exit(0)\nopen(sys.argv[1], 'w').write(str(child))\ntime.sleep(120)\n";
    let mark = new_mark();
    let pid_file = tempfile::NamedTempFile::new().unwrap();
    let profile_file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(profile_file.path(), jail_like()).unwrap();
    let mut runtime = std::process::Command::new(super::super::SANDBOX_EXEC_PATH);
    runtime
        .arg("-f")
        .arg(profile_file.path())
        .args(["/usr/bin/python3", "-I", "-c", script])
        .arg(pid_file.path())
        .env_clear()
        .env(JAIL_MARK_ENV, &mark)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    super::super::sandbox_profile::own_session(&mut runtime);
    let mut runtime = runtime.spawn().unwrap();
    let _guard = LoopGuard::new(runtime.id(), &mark);
    let mut child = 0u32;
    for _ in 0..100 {
        if let Ok(text) = std::fs::read_to_string(pid_file.path()) {
            if let Ok(value) = text.trim().parse() {
                child = value;
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(child > 0, "the runtime never started its child");
    assert!(runs_under_the_jail(child), "the child is not jailed");
    reap_jailed_orphans(&mark);
    let alive = seen(child).is_some_and(|seen| seen.status != SZOMB);
    super::super::kill_process_group(runtime.id());
    let _ = runtime.wait();
    assert!(alive, "the start sweep killed a live runtime's process");
}

/// A pass that asked about a process gone meanwhile proves nothing: the
/// process may have started the next one of a loop, already running.
/// Deterministic: the question is answered by a stand-in.
#[test]
fn a_pass_that_met_a_process_gone_while_asked_is_not_quiet() {
    let table = [(
        4242,
        Seen {
            parent: 1,
            group: 4242,
            started: (1, 2),
            status: 2,
            uid: 501,
        },
    )];
    let (frozen, frozen_pids, frozen_groups) = Default::default();
    let belt = Belt {
        own: 1000,
        ancestors: Default::default(),
        uid: 501,
        floor: Some((0, 0)),
    };
    let spared = Default::default();
    let linked = Linked {
        own: 1000,
        belt: &belt,
        spared: &spared,
        initial: &[],
        frozen: &frozen,
        frozen_pids: &frozen_pids,
        frozen_groups: &frozen_groups,
    };
    let mut answers = HashMap::new();
    let gone = read_pass(
        listed(&table),
        &linked,
        &mut answers,
        &mut |_, _| (false, false),
        &mut |_, _| {},
    );
    assert!(gone.fresh.is_empty());
    assert!(
        !gone.is_quiet(),
        "a pass that met a process gone while asked counted as quiet"
    );
    // The same process, asked again and still there, is a quiet pass.
    let mut answers = HashMap::new();
    let still = read_pass(
        listed(&table),
        &linked,
        &mut answers,
        &mut |_, _| (false, true),
        &mut |_, _| {},
    );
    assert!(still.is_quiet());
    // And a later process under the same pid is asked again.
    let mut asked = 0;
    let later = [(
        4242,
        Seen {
            started: (3, 4),
            ..table[0].1
        },
    )];
    read_pass(
        listed(&later),
        &linked,
        &mut answers,
        &mut |_, _| {
            asked += 1;
            (true, true)
        },
        &mut |_, _| {},
    );
    assert_eq!(asked, 1, "an answer about an ended process was reused");
}

/// The child of an orphan of the jail is one too, while its parent is
/// alive: the newest pid of a loop that forks and exits has a parent
/// still exiting. Deterministic: both live until the test ends.
#[test]
fn the_child_of_an_orphan_of_the_jail_is_one() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // The runtime starts an orphan (it exits), whose child sleeps.
    let script = "import os,sys,time\nif os.fork() == 0:\n    child = os.fork()\n    if child == 0:\n        time.sleep(120)\n        os._exit(0)\n    open(sys.argv[1], 'w').write('%d %d' % (os.getpid(), child))\n    time.sleep(120)\n    os._exit(0)\nos._exit(0)\n";
    let mark = new_mark();
    let pid_file = tempfile::NamedTempFile::new().unwrap();
    let profile_file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(profile_file.path(), jail_like()).unwrap();
    let mut runtime = std::process::Command::new(super::super::SANDBOX_EXEC_PATH);
    runtime
        .arg("-f")
        .arg(profile_file.path())
        .args(["/usr/bin/python3", "-I", "-c", script])
        .arg(pid_file.path())
        .env_clear()
        .env(JAIL_MARK_ENV, &mark)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    super::super::sandbox_profile::own_session(&mut runtime);
    let mut runtime = runtime.spawn().unwrap();
    let _guard = LoopGuard::new(runtime.id(), &mark);
    let mut pids = (0u32, 0u32);
    for _ in 0..100 {
        if let Ok(text) = std::fs::read_to_string(pid_file.path()) {
            let parts: Vec<u32> = text.split(' ').filter_map(|p| p.parse().ok()).collect();
            if let [orphan, child] = parts[..] {
                pids = (orphan, child);
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let (orphan, child) = pids;
    assert!(orphan > 0 && child > 0, "the orphan never started");
    let _ = runtime.wait();
    for _ in 0..40 {
        if parent_of(orphan) == Some(1) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert_eq!(parent_of(orphan), Some(1), "not an orphan");
    assert_eq!(parent_of(child), Some(orphan));
    let mut jailed = HashMap::new();
    let orphan_seen = seen(orphan).unwrap();
    let child_seen = seen(child).unwrap();
    assert!(orphan_of_the_jail(orphan, orphan_seen, &mut jailed));
    assert!(
        orphan_of_the_jail(child, child_seen, &mut jailed),
        "the child of an orphan of the jail was not taken for one"
    );
}

/// Hardened (ADR-0140, addendum 2026-11-09): a member taken in place of the one
/// found must be under the jail itself. A group of the person's, outside
/// the jail (here a process this test started, in a session of its own,
/// after the mark), is never taken for the jail's, whatever its number.
/// Nothing is signalled.
#[test]
fn a_member_taken_in_place_of_the_one_found_is_under_the_jail() {
    let mark = new_mark();
    let belt = Belt::for_this_app(mark_floor(&mark));
    let mut outside = std::process::Command::new("/bin/sleep");
    outside
        .arg("30")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    super::super::sandbox_profile::own_session(&mut outside);
    let mut outside = outside.spawn().unwrap();
    let group = outside.id();
    let mut started = false;
    for _ in 0..40 {
        if seen(group).is_some() {
            started = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let taken = living_member(group, &belt, |pid, _| runs_under_the_jail(pid));
    let without_the_check = living_member(group, &belt, |_, _| true);
    let _ = outside.kill();
    let _ = outside.wait();
    assert!(started);
    assert_eq!(
        taken.map(|(pid, _)| pid),
        None,
        "a process outside the jail was taken for the jail's"
    );
    assert_eq!(
        without_the_check.map(|(pid, _)| pid),
        Some(group),
        "the test's own process was not seen: the check above proves nothing"
    );
}

/// ADR-0140, addendum 2026-11-09: the member that had its group
/// recognized is gone by the time the group is frozen (a fork loop's
/// member lives microseconds; here the test kills and reaps it right
/// then). The group is frozen through a living member all the same: an
/// unmarked child of the dead member, in its session, dies with it.
#[test]
fn a_group_is_frozen_through_a_living_member_when_the_one_found_is_gone() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let script = "import os,sys,time\nchild = os.fork()\nif child == 0:\n    os.execve('/bin/sleep', ['/bin/sleep', '120'], {})\nopen(sys.argv[1], 'w').write(str(child))\ntime.sleep(120)\n";
    let mark = new_mark();
    let pid_file = tempfile::NamedTempFile::new().unwrap();
    let mut found = jailed_python();
    found
        .args(["-I", "-c", script])
        .arg(pid_file.path())
        .env_clear()
        .env(JAIL_MARK_ENV, &mark)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    super::super::sandbox_profile::own_session(&mut found);
    let found = found.spawn().unwrap();
    let found_pid = found.id();
    let _guard = LoopGuard::new(found_pid, &mark);
    let mut child = 0u32;
    for _ in 0..100 {
        if let Ok(text) = std::fs::read_to_string(pid_file.path()) {
            if let Ok(pid) = text.trim().parse() {
                child = pid;
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(child > 0, "the child never started");
    let needle = mark_needle(&mark);
    for _ in 0..40 {
        if !environment_carries(child, &needle) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(
        !environment_carries(child, &needle),
        "the child kept the mark"
    );
    // The member found dies, and is reaped, just before its group may
    // be frozen.
    let found = std::rc::Rc::new(std::cell::RefCell::new(Some(found)));
    let held = found.clone();
    {
        let _hooks = hooks::with_hooks(|hooks| {
            hooks.before_the_freeze = Some(Box::new(move |pid| {
                if pid == found_pid {
                    if let Some(mut found) = held.borrow_mut().take() {
                        let _ = found.kill();
                        let _ = found.wait();
                    }
                }
            }));
        });
        reap_mark(&mark);
    }
    assert!(
        found.borrow().is_none(),
        "the sweep never found the marked member"
    );
    let mut gone = false;
    for _ in 0..40 {
        if seen(child).is_none_or(|seen| seen.status == SZOMB) {
            gone = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(
        gone,
        "the group outlived its member: its living child was let go"
    );
}

/// A one-off reader's leftover that left its session and dropped the
/// mark dies with its marked parent: the parent is frozen, not killed,
/// so the child stays its child until the next pass finds it there.
/// Killed first, the parent would hand it to launchd, unmarked and out
/// of reach (there is no orphan search for a reader's leftovers).
#[test]
fn a_child_that_dropped_the_mark_dies_with_its_frozen_parent() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let script = "import os,sys,time\nchild = os.fork()\nif child == 0:\n    os.setsid()\n    os.execve('/bin/sleep', ['/bin/sleep', '120'], {})\nopen(sys.argv[1], 'w').write(str(child))\ntime.sleep(120)\n";
    let mark = new_mark();
    let pid_file = tempfile::NamedTempFile::new().unwrap();
    let mut reader = jailed_python();
    reader
        .args(["-I", "-c", script])
        .arg(pid_file.path())
        .env_clear()
        .env(JAIL_MARK_ENV, &mark)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    super::super::sandbox_profile::own_session(&mut reader);
    let mut reader = reader.spawn().unwrap();
    let mut guard = LoopGuard::new(reader.id(), &mark);
    let mut child = 0u32;
    for _ in 0..100 {
        if let Ok(text) = std::fs::read_to_string(pid_file.path()) {
            if let Ok(pid) = text.trim().parse() {
                child = pid;
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(child > 0, "the child never started");
    guard.session(child);
    // Until the child runs `sleep`, without the mark.
    let needle = mark_needle(&mark);
    for _ in 0..40 {
        if !environment_carries(child, &needle) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(
        !environment_carries(child, &needle),
        "the child kept the mark"
    );
    // A loaded machine: the next pass comes after the parent, were it
    // killed, would have handed the child to launchd.
    {
        let _hooks = hooks::with_hooks(|hooks| {
            hooks.pause_between_passes = std::time::Duration::from_millis(300);
        });
        reap_mark(&mark);
    }
    let _ = reader.wait();
    let mut gone = false;
    for _ in 0..40 {
        if seen(child).is_none_or(|seen| seen.status == SZOMB) {
            gone = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(gone, "the child that dropped the mark outlived the sweep");
}

/// A member of a marked process's group that is neither marked nor its
/// child (an orphan of launchd that dropped the mark) dies with the
/// group, frozen whole.
#[test]
fn an_unmarked_member_of_a_found_group_dies_with_it() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let script = "import os,sys,time\na = os.fork()\nif a == 0:\n    b = os.fork()\n    if b == 0:\n        time.sleep(0.3)\n        os.execve('/bin/sleep', ['/bin/sleep', '120'], {})\n    open(sys.argv[1], 'w').write(str(b))\n    os._exit(0)\nos.waitpid(a, 0)\ntime.sleep(120)\n";
    let mark = new_mark();
    let pid_file = tempfile::NamedTempFile::new().unwrap();
    let mut reader = jailed_python();
    reader
        .args(["-I", "-c", script])
        .arg(pid_file.path())
        .env_clear()
        .env(JAIL_MARK_ENV, &mark)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    super::super::sandbox_profile::own_session(&mut reader);
    let mut reader = reader.spawn().unwrap();
    let _guard = LoopGuard::new(reader.id(), &mark);
    let mut member = 0u32;
    for _ in 0..100 {
        if let Ok(text) = std::fs::read_to_string(pid_file.path()) {
            if let Ok(pid) = text.trim().parse() {
                member = pid;
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(member > 0, "the member never started");
    let needle = mark_needle(&mark);
    for _ in 0..40 {
        if parent_of(member) == Some(1) && !environment_carries(member, &needle) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert_eq!(parent_of(member), Some(1), "not an orphan");
    assert!(
        !environment_carries(member, &needle),
        "the member kept the mark"
    );
    assert_eq!(seen(member).map(|seen| seen.group), Some(reader.id()));
    reap_mark(&mark);
    let _ = reader.wait();
    let mut gone = false;
    for _ in 0..40 {
        if seen(member).is_none_or(|seen| seen.status == SZOMB) {
            gone = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(gone, "an unmarked member of the group outlived the sweep");
}

/// A mark carries its birth; one without it (made before this format)
/// gives no floor, and a sweep without a floor signals nothing.
#[test]
fn a_mark_carries_its_floor() {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let (seconds, _) = mark_floor(&new_mark()).expect("a new mark has a floor");
    assert!(
        seconds + 1 >= now && seconds <= now,
        "floor {seconds}, now {now}"
    );
    assert_eq!(mark_floor("jail-3f9a0c"), None);
    assert_eq!(mark_floor("jail-12-1000000-x"), None);
    assert_eq!(mark_floor("jail-12-5"), None);
    assert_eq!(mark_floor("jail-12-000005-x"), Some((11, 5)));
}

/// The belt, one guard at a time: whatever a sweep believes, it never
/// signals pid 1, the app or an ancestor, another user's process, one
/// started before the spawn, or anything when it has no floor.
#[test]
fn the_belt_refuses_each_process_it_guards() {
    let belt = Belt {
        own: 1000,
        ancestors: [900].into_iter().collect(),
        uid: 501,
        floor: Some((100, 0)),
    };
    let later = Seen {
        parent: 1,
        group: 2000,
        started: (100, 5),
        status: 2,
        uid: 501,
    };
    assert_eq!(belt.refuses(2000, &later), None);
    assert!(belt.refuses(1, &later).is_some(), "pid 1");
    assert!(belt.refuses(1000, &later).is_some(), "the app");
    assert!(belt.refuses(900, &later).is_some(), "an ancestor");
    let other_user = Seen { uid: 0, ..later };
    assert!(belt.refuses(2000, &other_user).is_some(), "another user");
    let earlier = Seen {
        started: (99, 999_999),
        ..later
    };
    assert!(belt.refuses(2000, &earlier).is_some(), "started before");
    let no_floor = Belt {
        floor: None,
        ..belt
    };
    assert!(no_floor.refuses(2000, &later).is_some(), "no floor");
}

/// A process that carries a mark but started before the mark's spawn
/// is spared; one started after dies.
#[test]
fn a_marked_process_older_than_its_mark_is_spared() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    // Born two seconds from now: its floor is one second from now.
    let mark = format!("jail-{}-000000-{}", now + 2, super::super::random_token());
    let spawn = |mark: &str| {
        // Not `/bin/sleep`: the system hides an Apple program's
        // environment, mark included.
        let mut sleeper = jailed_python();
        sleeper
            .args(["-I", "-c", "import time\ntime.sleep(120)\n"])
            .env_clear()
            .env(JAIL_MARK_ENV, mark)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        super::super::sandbox_profile::own_session(&mut sleeper);
        sleeper.spawn().unwrap()
    };
    let mut older = spawn(&mark);
    let mut guard = LoopGuard::new(older.id(), &mark);
    std::thread::sleep(std::time::Duration::from_millis(1500));
    let mut newer = spawn(&mark);
    guard.session(newer.id());
    // Until `/usr/bin/python3` (an Apple shim, its environment hidden)
    // has become the interpreter, whose environment shows the mark.
    let needle = mark_needle(&mark);
    for id in [older.id(), newer.id()] {
        for _ in 0..60 {
            if environment_carries(id, &needle) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(environment_carries(id, &needle), "the mark is not readable");
    }
    assert!(seen(older.id()).unwrap().started < mark_floor(&mark).unwrap());
    assert!(seen(newer.id()).unwrap().started >= mark_floor(&mark).unwrap());
    reap_mark(&mark);
    let mut newer_gone = false;
    for _ in 0..40 {
        if newer.try_wait().unwrap().is_some() {
            newer_gone = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let older_alive = older.try_wait().unwrap().is_none();
    let _ = older.kill();
    let _ = older.wait();
    let _ = newer.kill();
    let _ = newer.wait();
    assert!(older_alive, "a process older than its mark was killed");
    assert!(newer_gone, "a process newer than its mark lived");
}

/// The dangerous mutant, as a test: every process answers as the
/// jail's. Behind the barrier (note only, on this thread), the sweep
/// never aims at a process older than the spawn, spares the test's own
/// older orphan, and still kills the newer one.
#[test]
fn a_sweep_that_takes_every_process_for_the_jails_touches_nothing_older() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let (old_runtime, old, _old_mark, _old_guard) =
        runtime_with_an_orphan(&jail_like(), "/bin/sleep");
    std::thread::sleep(std::time::Duration::from_millis(1200));
    let (new_runtime, new, mark, _new_guard) = runtime_with_an_orphan(&jail_like(), "/bin/sleep");
    let floor = mark_floor(&mark).unwrap();
    assert!(seen(old).unwrap().started < floor);
    super::super::jail_reaper_gate::note_only_here(true);
    FAKE_UNDER.with(|fake| fake.set(true));
    reap_jailed_orphans(&mark);
    FAKE_UNDER.with(|fake| fake.set(false));
    super::super::jail_reaper_gate::note_only_here(false);
    let attempts = super::super::jail_reaper_gate::attempts();
    let old_alive = seen(old).is_some_and(|seen| seen.status != SZOMB);
    let mut new_gone = false;
    for _ in 0..40 {
        if seen(new).is_none_or(|seen| seen.status == SZOMB) {
            new_gone = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    for runtime in [old_runtime, new_runtime] {
        let mut runtime = runtime;
        super::super::kill_process_group(runtime.id());
        let _ = runtime.wait();
    }
    let older: Vec<_> = attempts
        .iter()
        .filter(|attempt| attempt.started.is_some_and(|started| started < floor))
        .collect();
    assert!(
        older.is_empty(),
        "aimed at processes older than the spawn: {older:?}"
    );
    use super::super::jail_reaper_gate::Target;
    assert!(
        !attempts
            .iter()
            .any(|attempt| attempt.target == Target::Process(old)),
        "aimed at the older orphan"
    );
    assert!(
        attempts
            .iter()
            .any(|attempt| attempt.target == Target::Process(new)
                && attempt.signal == libc::SIGSTOP
                && attempt.sent),
        "never froze the newer orphan"
    );
    assert!(old_alive, "the older orphan was killed");
    assert!(new_gone, "the newer orphan outlived the sweep");
}

/// The mark is one whole environment entry: never inside another entry
/// (a `PWD` naming a folder called after the mark), never an argument.
#[test]
fn the_mark_is_a_whole_environment_entry() {
    let entry = b"SUBROSA_JAIL_MARK=jail-1-000001-abc";
    let area = |argv: &[&[u8]], env: &[&[u8]]| {
        let mut area = (argv.len() as i32).to_ne_bytes().to_vec();
        area.extend_from_slice(b"/usr/bin/tool\0\0\0\0");
        for arg in argv {
            area.extend_from_slice(arg);
            area.push(0);
        }
        for var in env {
            area.extend_from_slice(var);
            area.push(0);
        }
        area.push(0);
        area
    };
    let exact = area(&[b"tool"], &[b"HOME=/x", entry]);
    assert!(environment_entries_hold(&exact, entry));
    let in_pwd = area(
        &[b"tool"],
        &[b"PWD=/work/SUBROSA_JAIL_MARK=jail-1-000001-abc"],
    );
    assert!(!environment_entries_hold(&in_pwd, entry));
    let as_argument = area(&[b"tool", entry], &[b"HOME=/x"]);
    assert!(!environment_entries_hold(&as_argument, entry));
    let longer = area(&[b"tool"], &[b"SUBROSA_JAIL_MARK=jail-1-000001-abcd"]);
    assert!(!environment_entries_hold(&longer, entry));
}

/// The final kill checks the pid is still the process found: a wrong
/// start time (the pid given to another process since) sends nothing.
#[test]
fn a_kill_checks_the_start_time_first() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mark = new_mark();
    let mut sleeper = std::process::Command::new("/bin/sleep");
    sleeper
        .arg("120")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    super::super::sandbox_profile::own_session(&mut sleeper);
    let mut sleeper = sleeper.spawn().unwrap();
    let _guard = LoopGuard::new(sleeper.id(), &mark);
    let started = seen(sleeper.id()).unwrap().started;
    let other = (started.0.saturating_sub(10), started.1);
    assert!(!kill_if_same(sleeper.id(), other));
    assert!(sleeper.try_wait().unwrap().is_none(), "killed by pid alone");
    assert!(kill_if_same(sleeper.id(), started));
    assert!(sleeper.wait().is_ok());
}

/// Outside the jail, a process is never taken for a carrier of the
/// mark: not with the mark inside its `PWD`, not as an argument, not
/// even with the exact entry. Through the barrier, in note-only mode:
/// the sweep may not even aim at them. A jailed carrier is the control.
#[test]
fn a_process_outside_the_jail_is_never_taken_for_the_marks() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mark = new_mark();
    let entry = format!("{JAIL_MARK_ENV}={mark}");
    let sleeping = "import time\ntime.sleep(120)\n";
    // /usr/bin/python3 hands over to an interpreter whose environment
    // the system shows (an Apple program's it hides).
    let spawn = |mut command: std::process::Command| {
        command
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        super::super::sandbox_profile::own_session(&mut command);
        command.spawn().unwrap()
    };
    let mut in_pwd = std::process::Command::new("/usr/bin/python3");
    in_pwd
        .args(["-I", "-c", sleeping])
        .env_clear()
        .env("PWD", format!("/work/{entry}"));
    let mut in_pwd = spawn(in_pwd);
    let mut as_argument = std::process::Command::new("/usr/bin/python3");
    as_argument.args(["-I", "-c", sleeping, &entry]).env_clear();
    let mut as_argument = spawn(as_argument);
    let mut unjailed = std::process::Command::new("/usr/bin/python3");
    unjailed
        .args(["-I", "-c", sleeping])
        .env_clear()
        .env(JAIL_MARK_ENV, &mark);
    let mut unjailed = spawn(unjailed);
    let mut jailed = jailed_python();
    jailed
        .args(["-I", "-c", sleeping])
        .env_clear()
        .env(JAIL_MARK_ENV, &mark);
    let mut jailed = spawn(jailed);
    let mut guard = LoopGuard::new(in_pwd.id(), &mark);
    for child in [&as_argument, &unjailed, &jailed] {
        guard.session(child.id());
    }
    let outside = [in_pwd.id(), as_argument.id(), unjailed.id()];
    // Until each interpreter runs (the shim's environment is hidden).
    let needle = mark_needle(&mark);
    for _ in 0..60 {
        if environment_carries(unjailed.id(), &needle) && environment_carries(jailed.id(), &needle)
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(environment_carries(jailed.id(), &needle));
    assert!(environment_carries(unjailed.id(), &needle));
    assert!(!environment_carries(in_pwd.id(), &needle));
    assert!(!environment_carries(as_argument.id(), &needle));
    let doomed = gather(999_998, &mark);
    super::super::jail_reaper_gate::note_only_here(true);
    reap_mark(&mark);
    super::super::jail_reaper_gate::note_only_here(false);
    let attempts = super::super::jail_reaper_gate::attempts();
    use super::super::jail_reaper_gate::Target;
    let aimed: Vec<_> = attempts
        .iter()
        .filter(|attempt| {
            outside.iter().any(|pid| {
                attempt.target == Target::Process(*pid) || attempt.target == Target::Group(*pid)
            })
        })
        .collect();
    let jailed_hit = attempts
        .iter()
        .any(|attempt| attempt.target == Target::Process(jailed.id()) && attempt.sent);
    for child in [&mut in_pwd, &mut as_argument, &mut unjailed, &mut jailed] {
        let _ = child.kill();
        let _ = child.wait();
    }
    assert!(
        outside
            .iter()
            .all(|pid| !doomed.iter().any(|(gathered, _)| gathered == pid)),
        "gathered a process outside the jail: {doomed:?} {outside:?}"
    );
    assert!(
        aimed.is_empty(),
        "aimed at a process outside the jail: {aimed:?}"
    );
    assert!(jailed_hit, "the jailed carrier was not stopped");
}

/// A no is asked again on the next pass: a process may become the
/// jail's after it was first asked about (`sandbox-exec` applies its
/// profile, a shim execs into its program, under the same pid and
/// start time). Measured on CI: a carrier asked too early was never
/// stopped. Deterministic: the question is answered by a stand-in.
#[test]
fn a_no_is_asked_again() {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    let young = (now.as_secs(), u64::from(now.subsec_micros()));
    let table = [(
        4242,
        Seen {
            parent: 1,
            group: 4242,
            started: young,
            status: 2,
            uid: 501,
        },
    )];
    let (frozen, frozen_pids, frozen_groups) = Default::default();
    let belt = Belt {
        own: 1000,
        ancestors: Default::default(),
        uid: 501,
        floor: Some((0, 0)),
    };
    let spared = Default::default();
    let linked = Linked {
        own: 1000,
        belt: &belt,
        spared: &spared,
        initial: &[],
        frozen: &frozen,
        frozen_pids: &frozen_pids,
        frozen_groups: &frozen_groups,
    };
    let mut answers = HashMap::new();
    let first = read_pass(
        listed(&table),
        &linked,
        &mut answers,
        &mut |_, _| (false, true),
        &mut |_, _| {},
    );
    assert!(first.fresh.is_empty());
    let then = read_pass(
        listed(&table),
        &linked,
        &mut answers,
        &mut |_, _| (true, true),
        &mut |_, _| {},
    );
    assert_eq!(then.fresh.len(), 1, "a no was kept");
    // A settled process's no is kept: passes stay fast.
    let old = [(
        4343,
        Seen {
            started: (1, 2),
            ..table[0].1
        },
    )];
    let mut asked = 0;
    for _ in 0..2 {
        read_pass(
            listed(&old),
            &linked,
            &mut answers,
            &mut |_, _| {
                asked += 1;
                (false, true)
            },
            &mut |_, _| {},
        );
    }
    assert_eq!(asked, 1);
    // And the orphan question the same way.
    let mut sleeper = std::process::Command::new("/bin/sleep");
    sleeper.arg("5");
    let mut sleeper = sleeper.spawn().unwrap();
    let mut jailed = HashMap::new();
    let found = seen(sleeper.id()).unwrap();
    assert!(!orphan_of_the_jail(sleeper.id(), found, &mut jailed));
    FAKE_UNDER.with(|fake| fake.set(true));
    let now = orphan_of_the_jail(sleeper.id(), found, &mut jailed);
    FAKE_UNDER.with(|fake| fake.set(false));
    let _ = sleeper.kill();
    let _ = sleeper.wait();
    assert!(now, "a no about the jail's profile was kept");
}

/// A pass that outlasts the deadline (a loaded machine) still freezes
/// what it found: a deadline passed makes a sweep shorter, never more
/// permissive. Deterministic: a short deadline and a slow pass.
#[test]
fn a_slow_pass_past_the_deadline_still_freezes_what_it_found() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mark = new_mark();
    let mut carrier = jailed_python();
    carrier
        .args(["-I", "-c", "import time\ntime.sleep(120)\n"])
        .env_clear()
        .env(JAIL_MARK_ENV, &mark)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    super::super::sandbox_profile::own_session(&mut carrier);
    let mut carrier = carrier.spawn().unwrap();
    let _guard = LoopGuard::new(carrier.id(), &mark);
    let needle = mark_needle(&mark);
    for _ in 0..60 {
        if environment_carries(carrier.id(), &needle) && runs_under_the_jail(carrier.id()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    {
        let _hooks = hooks::with_hooks(|hooks| {
            hooks.deadline = Some(std::time::Duration::from_millis(100));
            hooks.slow_pass = std::time::Duration::from_millis(300);
        });
        reap_mark(&mark);
    }
    let mut gone = false;
    for _ in 0..40 {
        if carrier.try_wait().unwrap().is_some() {
            gone = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let _ = carrier.kill();
    let _ = carrier.wait();
    assert!(gone, "what a slow pass found was let go at the deadline");
}

/// Kills a looping test process for good, whatever the test's outcome:
/// its sessions (the loop's group and session never change) and what
/// carries its mark are frozen and killed until, several passes in a
/// row, none of them is left running.
/// It also registers with the test barrier (`jail_reaper_gate`) what the
/// test created, and forgets it at the end (a pid may be reused).
/// A jailed Python that only sleeps, in a session of its own unless
/// `in_ours`, then in a group of its own in this test's session. Returns
/// once it runs under the jail (the profile applies after the exec).
fn a_jailed_sleeper(in_ours: bool) -> (std::process::Child, Seen) {
    let mut sleeper = jailed_python();
    sleeper
        .args(["-I", "-c", "import time\ntime.sleep(30)\n"])
        .env_clear()
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    if in_ours {
        std::os::unix::process::CommandExt::process_group(&mut sleeper, 0);
    } else {
        super::super::sandbox_profile::own_session(&mut sleeper);
    }
    let sleeper = sleeper.spawn().unwrap();
    for _ in 0..100 {
        if runs_under_the_jail(sleeper.id()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(
        runs_under_the_jail(sleeper.id()),
        "the sleeper is not jailed"
    );
    let found = seen(sleeper.id()).unwrap();
    (sleeper, found)
}

/// A process outside the jail that only sleeps, in a session of its own.
fn an_outside_sleeper() -> (std::process::Child, Seen) {
    let mut outside = std::process::Command::new("/bin/sleep");
    outside
        .arg("30")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    super::super::sandbox_profile::own_session(&mut outside);
    let outside = outside.spawn().unwrap();
    for _ in 0..40 {
        if seen(outside.id()).is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let found = seen(outside.id()).unwrap();
    (outside, found)
}

/// A number is not a witness (ADR-0140, addendum 2026-11-09): a child is
/// linked to a frozen process only while that pid is still the process
/// frozen (its start time) and if the child is under the jail itself; and
/// what was gathered before the sweep counts only if it is still the
/// process gathered and under the jail. Read on a made-up table of real
/// processes; nothing is signalled (`stop_now` does nothing here).
#[test]
fn a_link_by_number_alone_takes_nothing() {
    let (mut jailed, jailed_seen) = a_jailed_sleeper(false);
    let (mut outside, outside_seen) = an_outside_sleeper();
    let me = std::process::id();
    let my_start = seen(me).unwrap().started;
    let belt = Belt::for_this_app(Some((0, 0)));
    let spared = Default::default();
    let frozen = Default::default();
    let frozen_groups = Default::default();
    let found = |initial: &[(u32, StartTime)],
                 frozen_pids: &std::collections::BTreeMap<u32, StartTime>,
                 pid: u32,
                 seen: Seen| {
        let linked = Linked {
            own: me,
            belt: &belt,
            spared: &spared,
            initial,
            frozen: &frozen,
            frozen_pids,
            frozen_groups: &frozen_groups,
        };
        read_pass(
            listed(&[(pid, seen)]),
            &linked,
            &mut HashMap::new(),
            &mut |_, _| (false, true),
            &mut |_, _| {},
        )
        .fresh
        .len()
    };
    let none = std::collections::BTreeMap::new();
    let me_frozen = std::collections::BTreeMap::from([(me, my_start)]);
    let me_recycled = std::collections::BTreeMap::from([(me, (0, 0))]);
    let child_of_me = |seen: Seen| Seen { parent: me, ..seen };
    // The links that hold.
    let parent_link = found(&[], &me_frozen, jailed.id(), child_of_me(jailed_seen));
    let gathered = found(
        &[(jailed.id(), jailed_seen.started)],
        &none,
        jailed.id(),
        jailed_seen,
    );
    // A parent's pid now another process's.
    let recycled_parent = found(&[], &me_recycled, jailed.id(), child_of_me(jailed_seen));
    // A child outside the jail.
    let outside_child = found(&[], &me_frozen, outside.id(), child_of_me(outside_seen));
    // A gathered pid now another process's.
    let recycled_gathered = found(&[(jailed.id(), (0, 0))], &none, jailed.id(), jailed_seen);
    // A gathered process outside the jail.
    let outside_gathered = found(
        &[(outside.id(), outside_seen.started)],
        &none,
        outside.id(),
        outside_seen,
    );
    for child in [&mut jailed, &mut outside] {
        let _ = child.kill();
        let _ = child.wait();
    }
    assert_eq!((parent_link, gathered), (1, 1), "the links do not hold");
    assert_eq!(recycled_parent, 0, "a recycled parent's pid linked a child");
    assert_eq!(outside_child, 0, "a child outside the jail was linked");
    assert_eq!(recycled_gathered, 0, "a recycled gathered pid was taken");
    assert_eq!(
        outside_gathered, 0,
        "a gathered process outside the jail was taken"
    );
}

/// A process listed and gone before it could be read may have started
/// the next one of a loop: the pass is not quiet.
#[test]
fn a_process_gone_before_it_is_read_leaves_the_pass_unsure() {
    let (frozen, frozen_pids, frozen_groups) = Default::default();
    let belt = Belt::for_this_app(Some((0, 0)));
    let spared = Default::default();
    let linked = Linked {
        own: std::process::id(),
        belt: &belt,
        spared: &spared,
        initial: &[],
        frozen: &frozen,
        frozen_pids: &frozen_pids,
        frozen_groups: &frozen_groups,
    };
    let pass = read_pass(
        [(4242, None)],
        &linked,
        &mut HashMap::new(),
        &mut |_, _| (false, true),
        &mut |_, _| {},
    );
    assert!(
        !pass.is_quiet(),
        "a pass that lost a process counted as quiet"
    );
}

/// A group is frozen only through a witness that passes every check at
/// the signal: still in the group (`getpgid`), outside the app's session,
/// let through by the belt. Each case below fails one check alone; the
/// barrier only notes, so a signal tried would show and not be sent.
#[test]
fn a_group_is_frozen_only_through_a_witness_that_passes_every_check() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: getpgrp(2) and getsid(2) on the test itself.
    let (own_group, own_session) = unsafe { (libc::getpgrp() as u32, libc::getsid(0)) };
    let young = Belt::for_this_app(Some((0, 0)));
    // In another group: a jailed witness offered for a group outside the
    // jail, whose own members could never witness.
    let (mut jailed, jailed_seen) = a_jailed_sleeper(false);
    let (mut outside, _) = an_outside_sleeper();
    // In the app's session.
    let (mut ours, ours_seen) = a_jailed_sleeper(true);
    // Older than the belt's floor, in a group whose leader is gone.
    let pid_file = tempfile::NamedTempFile::new().unwrap();
    let mut leader = jailed_python();
    leader
        .args([
            "-I",
            "-c",
            "import os,sys,time\np = os.fork()\nif p == 0:\n    time.sleep(30)\n    os._exit(0)\nopen(sys.argv[1], 'w').write(str(p))\n",
        ])
        .arg(pid_file.path())
        .env_clear()
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    super::super::sandbox_profile::own_session(&mut leader);
    let mut leader = leader.spawn().unwrap();
    let mut guard = LoopGuard::new(leader.id(), &new_mark());
    let _ = leader.wait();
    let mut old = 0u32;
    for _ in 0..100 {
        if let Ok(pid) = std::fs::read_to_string(pid_file.path())
            .unwrap_or_default()
            .trim()
            .parse()
        {
            old = pid;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(old > 0, "the old member never started");
    guard.process(old);
    let old_seen = seen(old).unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    let floor_after_it = Belt::for_this_app(Some((now.as_secs(), u64::from(now.subsec_micros()))));
    let before = super::super::jail_reaper_gate::attempts().len();
    super::super::jail_reaper_gate::note_only_here(true);
    let in_another_group = freeze_group(
        outside.id(),
        (jailed.id(), jailed_seen.started),
        &young,
        own_group,
        own_session,
    );
    let in_our_session = freeze_group(
        ours.id(),
        (ours.id(), ours_seen.started),
        &young,
        own_group,
        own_session,
    );
    let refused_by_the_belt = freeze_group(
        leader.id(),
        (old, old_seen.started),
        &floor_after_it,
        own_group,
        own_session,
    );
    super::super::jail_reaper_gate::note_only_here(false);
    let tried: Vec<_> = super::super::jail_reaper_gate::attempts()
        .into_iter()
        .skip(before)
        .collect();
    for child in [&mut jailed, &mut outside, &mut ours] {
        let _ = child.kill();
        let _ = child.wait();
    }
    drop(guard);
    assert!(!in_another_group, "a witness out of the group froze it");
    assert!(
        !in_our_session,
        "a witness in the app's session froze its group"
    );
    assert!(
        !refused_by_the_belt,
        "a witness the belt refuses froze its group"
    );
    assert!(tried.is_empty(), "signals tried: {tried:?}");
}

/// An orphan of the jail left in the group of ANOTHER jailed runtime still
/// running is stopped by its own pid; that runtime is not frozen with it
/// (ADR-0140, addendum 2026-11-09).
#[test]
fn a_live_runtime_is_not_frozen_for_an_orphan_left_in_its_group() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let sweeping = new_mark();
    let its_mark = new_mark();
    let pid_file = tempfile::NamedTempFile::new().unwrap();
    let mut other = jailed_python();
    other
        .args([
            "-I",
            "-c",
            "import os,sys,time\nif os.fork() == 0:\n    if os.fork() == 0:\n        time.sleep(30)\n        os._exit(0)\n    os._exit(0)\nos.wait()\nopen(sys.argv[1], 'w').write('ok')\ntime.sleep(30)\n",
        ])
        .arg(pid_file.path())
        .env_clear()
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    super::super::sandbox_profile::own_session(&mut other);
    let mut other = other.spawn().unwrap();
    let guard = LoopGuard::new(other.id(), &its_mark);
    for _ in 0..100 {
        if std::fs::read_to_string(pid_file.path()).is_ok_and(|text| text == "ok") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    remember(other.id(), its_mark);
    reap_jailed_orphans(&sweeping);
    // Its teardown would take the mark; here the test forgets it.
    let _ = doomed_with(other.id());
    let running =
        seen(other.id()).is_some_and(|found| found.status != SZOMB && found.status != SSTOP);
    let _ = other.kill();
    let _ = other.wait();
    drop(guard);
    assert!(
        running,
        "a live runtime was frozen for an orphan in its group"
    );
}

struct LoopGuard {
    sessions: Vec<i32>,
    pids: Vec<u32>,
    needle: Vec<u8>,
}

impl LoopGuard {
    fn new(session: u32, mark: &str) -> Self {
        let mut guard = Self {
            sessions: Vec::new(),
            pids: Vec::new(),
            needle: mark_needle(mark),
        };
        guard.session(session);
        guard
    }

    /// A session (and its leader's group) the test started.
    fn session(&mut self, session: u32) {
        super::super::jail_reaper_gate::created_session(session);
        self.sessions.push(session as i32);
    }

    /// A process the test started.
    fn process(&mut self, pid: u32) {
        super::super::jail_reaper_gate::created_process(pid);
        self.pids.push(pid);
    }
}

impl Drop for LoopGuard {
    fn drop(&mut self) {
        for pid in &self.pids {
            // SAFETY: kill(2) on a process the test started.
            unsafe {
                libc::kill(*pid as libc::pid_t, libc::SIGKILL);
            }
        }
        let own = std::process::id();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let mut quiet = 0;
        while quiet < 4 && std::time::Instant::now() < deadline {
            let mut running = false;
            for pid in all_pids() {
                if pid <= 1 || pid == own {
                    continue;
                }
                let Some(seen) = seen(pid) else {
                    continue;
                };
                // SAFETY: getsid(2) on a pid read from the process table.
                let session = unsafe { libc::getsid(pid as libc::pid_t) };
                if seen.status != SZOMB
                    && (self.sessions.contains(&session) || environment_carries(pid, &self.needle))
                {
                    running = true;
                    if self.sessions.contains(&session) {
                        // SAFETY: killpg(2) on a session of the test's
                        // loop, seen running right now: its leader's
                        // group, never the harness's.
                        unsafe {
                            libc::killpg(session, libc::SIGSTOP);
                            libc::killpg(session, libc::SIGKILL);
                        }
                    }
                    // SAFETY: kill(2) on a process of the test's loop.
                    unsafe {
                        libc::kill(pid as libc::pid_t, libc::SIGSTOP);
                        libc::kill(pid as libc::pid_t, libc::SIGKILL);
                    }
                }
            }
            if running {
                quiet = 0;
            } else {
                quiet += 1;
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
        }
        for session in &self.sessions {
            super::super::jail_reaper_gate::forget_session(*session as u32);
        }
        for pid in &self.pids {
            super::super::jail_reaper_gate::forget_process(*pid);
        }
    }
}

/// ADR-0140 (M2): an orphan of the app under another profile (as the
/// system's WebKit services are) is spared.
#[test]
fn an_orphan_under_another_profile_is_spared() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // As WebKit's profiles do: a list of services, not the jail's marker.
    let other = "(version 1)\n(allow default)\n(deny mach-lookup)\n(allow mach-lookup (global-name \"com.apple.system.opendirectoryd.libinfo\"))\n";
    let (runtime, orphan, mark, _guard) = runtime_with_an_orphan(other, "/bin/sleep");
    assert!(
        !stop_and_check(runtime, orphan, mark),
        "an orphan of another profile was killed"
    );
}
