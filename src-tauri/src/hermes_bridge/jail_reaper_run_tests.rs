//! Two jailed runs of one installation (ADR-0140, tenth and eleventh
//! passes): the stop of one never touches what the other, still running,
//! left detached, and takes every other orphan of the jail it finds (it
//! fails closed). A process's run is what its profile names (the kernel's
//! answer for `run_marker`), never its environment. Every signal goes
//! through the test barrier (`jail_reaper_gate.rs`), never mutated; what a
//! stop must spare is never registered, so a signal aimed at it is noted,
//! never sent. Clippy refuses any launch here but `watched_child`'s.
#![deny(clippy::disallowed_methods)]

use super::*;

/// What the orphan becomes.
#[derive(Clone)]
enum Orphan {
    /// A Python sleeping, the run's environment kept.
    Kept,
    /// `/bin/sleep`, with no environment at all.
    Sleep,
    /// A Python sleeping whose only variable is `SUBROSA_JAIL_MARK` set to
    /// this mark (another run's, copied).
    Carrying(String),
}

/// A double fork whose orphan leaves the session and becomes what `orphan`
/// says, once released: it writes its pid and session, then waits for a
/// byte on its standard input (`go_pipe`) before doing anything else, and
/// ends at once if the test's end of the pipe closes first (audit 14,
/// R14-2).
fn double_fork(orphan: &Orphan) -> String {
    let exec = match orphan {
        Orphan::Kept => "time.sleep(120)\n        os._exit(0)".to_string(),
        Orphan::Sleep => "os.execve(sys.argv[2], [sys.argv[2], '120'], {})".to_string(),
        Orphan::Carrying(mark) => format!(
            "os.execve('/usr/bin/python3', ['/usr/bin/python3', '-I', '-c', 'import time; time.sleep(120)'], {{'{JAIL_MARK_ENV}': '{mark}'}})"
        ),
    };
    format!(
        "import os,sys,time\nif os.fork() == 0:\n    os.setsid()\n    if os.fork() == 0:\n        open(sys.argv[1], 'w').write('%d %d' % (os.getpid(), os.getsid(0)))\n        if os.read(0, 1) != b'x':\n            os._exit(0)\n        {exec}\n    os._exit(0)\ntime.sleep(120)\n"
    )
}

/// The orphan's pid and session, once it has written them (`double_fork`).
fn orphan_written(pid_file: &std::path::Path) -> Option<(u32, u32)> {
    for () in until_the_event() {
        let text = std::fs::read_to_string(pid_file).unwrap_or_default();
        let mut parts = text.split_whitespace().map(str::parse::<u32>);
        if let (Some(Ok(pid)), Some(Ok(session))) = (parts.next(), parts.next()) {
            return Some((pid, session));
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    None
}

/// A jailed launch under the tests' profile, in a session of its own, its
/// environment carrying `mark`, its profile naming the run `mark` when
/// `named` (as the app launches a runtime or a one-off) or no run (as the
/// developer's terminal session, B2); with a detached orphan (`orphan`) or
/// only sleeping. Returns the launch, the orphan's pid and session once it
/// is an orphan of launchd, and what must live as long as the test (`Held`:
/// its profile, and the harness's watch, which ends whatever the launch
/// started when the test ends, failed or not). Nothing is registered with
/// the barrier or as a live run here.
fn a_run(
    mark: &str,
    named: bool,
    orphan: Option<&Orphan>,
) -> (super::Watched, Option<(u32, u32)>, Held) {
    a_run_by(mark, named, orphan, super::spawn_watched)
}

/// `a_run`, its command launched by `launch` (`spawn_watched`, or the
/// same through `spawn_in_run`).
fn a_run_by(
    mark: &str,
    named: bool,
    orphan: Option<&Orphan>,
    launch: impl FnOnce(&mut std::process::Command) -> super::Watched,
) -> (super::Watched, Option<(u32, u32)>, Held) {
    let pid_file = tempfile::NamedTempFile::new().unwrap();
    let profile_file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(profile_file.path(), super::jail_like()).unwrap();
    let script = match orphan {
        Some(orphan) => double_fork(orphan),
        None => "import time\ntime.sleep(120)\n".to_string(),
    };
    // The orphan, if any, waits on `go` until it is watched (R14-2).
    let (stdin, mut go) = match orphan {
        Some(_) => {
            let (read, write) = super::go_pipe();
            (read, Some(write))
        }
        None => (std::process::Stdio::null(), None),
    };
    let mut runtime = std::process::Command::new(super::super::super::SANDBOX_EXEC_PATH);
    if named {
        runtime.args(run_args(mark));
    }
    runtime
        .arg("-f")
        .arg(profile_file.path())
        .args(["/usr/bin/python3", "-I", "-c", &script])
        .arg(pid_file.path())
        .arg("/bin/sleep")
        .env_clear()
        .env(JAIL_MARK_ENV, mark)
        .stdin(stdin)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    // In a session of its own, watched by the same object (audits 12 to 14).
    let runtime = launch(&mut runtime);
    let mut watch = super::LoopGuard::watching();
    let mut found = None;
    if let Some(mut go) = go.take() {
        found = orphan_written(pid_file.path());
        if let Some((pid, session)) = found {
            watch.watch_session(session);
            watch.watch_process(pid);
            // Watched: released now, never before.
            std::io::Write::write_all(&mut go, b"x").unwrap();
        }
        let (pid, _) = found.expect("the orphan never started");
        for () in until_the_event() {
            if parent_of(pid) == Some(1) && runs_under_the_jail(pid) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert_eq!(parent_of(pid), Some(1), "not an orphan");
        assert!(runs_under_the_jail(pid), "the orphan is not jailed");
        assert_eq!(
            may_look_up(pid, &run_marker(mark)),
            named,
            "the orphan's profile does not name its run as launched"
        );
    } else {
        for () in until_the_event() {
            if runs_under_the_jail(runtime.id()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert!(runs_under_the_jail(runtime.id()), "the run is not jailed");
    }
    (
        runtime,
        found,
        Held {
            _profile: profile_file,
            _watch: watch,
        },
    )
}

/// What a launch needs kept until the test ends: the profile it runs
/// under, and the watch that ends what it started.
struct Held {
    _profile: tempfile::NamedTempFile,
    _watch: super::LoopGuard,
}

/// The harness ends what it started, by exact pid, still that process.
fn end(runtime: &mut std::process::Child, orphan: Option<(u32, u32)>) {
    if let Some((pid, _)) = orphan {
        if let Some(found) = seen(pid).filter(|found| found.status != SZOMB) {
            if same_process(pid, found.started) {
                // SAFETY: kill(2) on the orphan this test started, read
                // alive just before.
                unsafe {
                    libc::kill(pid as libc::pid_t, libc::SIGKILL);
                }
            }
        }
    }
    let _ = runtime.kill();
    let _ = runtime.wait();
}

/// The barrier's attempts since `before` aimed at `pid` or its group.
fn aimed_at(before: usize, pid: u32, group: u32) -> Vec<String> {
    super::super::super::jail_reaper_gate::attempts()
        .into_iter()
        .skip(before)
        .filter(|attempt| match attempt.target {
            super::super::super::jail_reaper_gate::Target::Process(target) => target == pid,
            super::super::super::jail_reaper_gate::Target::Group(target) => target == group,
        })
        .map(|attempt| format!("{:?} signal {}", attempt.target, attempt.signal))
        .collect()
}

/// Whether `pid` ended (or waits as a zombie): the event, awaited.
fn ends(pid: u32) -> bool {
    for () in until_the_event() {
        if seen(pid).is_none_or(|found| found.status == SZOMB) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    false
}

/// The signals the barrier refused on this thread since `before` (R8-3)
/// whose target is neither in `expected` (what the test means its stop to
/// reach) nor a process the test proves is under this binary's jail (the
/// same process as when aimed at, answering to the jail): a test that
/// sweeps with the barrier noting fails on each of them.
fn strays(before: usize, expected: &[u32]) -> Vec<String> {
    super::super::super::jail_reaper_gate::attempts()
        .into_iter()
        .skip(before)
        .filter(|attempt| !attempt.sent)
        .filter_map(|attempt| {
            let pid = match attempt.target {
                super::super::super::jail_reaper_gate::Target::Process(pid)
                | super::super::super::jail_reaper_gate::Target::Group(pid) => pid,
            };
            let jailed = attempt
                .started
                .is_some_and(|started| seen(pid).is_some_and(|found| found.started == started))
                && runs_under_the_jail(pid);
            (!expected.contains(&pid) && !jailed).then(|| {
                format!(
                    "{:?} signal {} started {:?}",
                    attempt.target, attempt.signal, attempt.started
                )
            })
        })
        .collect()
}

/// An orphan outside the jail, started now (past any floor): a stop must
/// never aim at it. Its pid, and the watch that ends it whatever fails.
fn an_outside_orphan() -> (u32, super::LoopGuard) {
    // It forks and exits; its orphan is watched as soon as its pid is known.
    let mut child = super::spawn_watched(std::process::Command::new("/usr/bin/python3").args([
            "-I",
            "-c",
            "import os\nif os.fork() == 0:\n    os.setsid()\n    if os.fork() == 0:\n        print(os.getpid(), flush=True)\n        os.execve('/bin/sleep', ['/bin/sleep', '30'], {})\n    os._exit(0)\nos._exit(0)\n",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null()));
    let mut line = String::new();
    let _ = std::io::BufRead::read_line(
        &mut std::io::BufReader::new(child.stdout.take().unwrap()),
        &mut line,
    );
    let _ = child.wait();
    let pid: u32 = line
        .trim()
        .parse()
        .expect("the outside orphan never started");
    let watch = super::watched(pid);
    for () in until_the_event() {
        if parent_of(pid) == Some(1) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert_eq!(
        parent_of(pid),
        Some(1),
        "the outside process is not an orphan"
    );
    assert!(!runs_under_the_jail(pid), "the outside orphan is jailed");
    (pid, watch)
}

/// Ends the outside orphan by its pid, still that process.
fn end_outside(pid: u32, started: Option<StartTime>) {
    if let Some(started) = started {
        if same_process(pid, started) {
            // SAFETY: kill(2) on the orphan this test started, the same
            // process (start time) as when it started.
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGKILL);
            }
        }
    }
}

/// The stop of run B while run A, alive, left `orphan` detached: whether
/// B's stop aimed at it, and what the sweep took of it, and why.
fn a_live_runs_orphan_and_another_stop(orphan: &Orphan) -> (Vec<String>, bool) {
    let mark_b = new_mark();
    let (mut run_b, _, _profile_b) = a_run(&mark_b, true, None);
    let _guard_b = super::LoopGuard::new(run_b.id(), &mark_b);
    // Run A starts after B: its orphan is past B's floor.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let mark_a = new_mark();
    let live_a = live_run(&mark_a);
    let (mut run_a, found, _profile_a) = a_run(&mark_a, true, Some(orphan));
    let orphan = found.unwrap();
    super::super::super::jail_reaper_gate::note_only_here(true);
    let _ = taken::drain();
    let before = super::super::super::jail_reaper_gate::attempts().len();
    remember(run_b.id(), mark_b);
    super::super::super::kill_process_group(run_b.id());
    let _ = run_b.wait();
    super::super::super::jail_reaper_gate::note_only_here(false);
    let mut aimed = aimed_at(before, orphan.0, orphan.1);
    aimed.extend(
        taken::drain()
            .into_iter()
            .filter(|(pid, _)| *pid == orphan.0)
            .map(|(_, why)| why.to_string()),
    );
    aimed.extend(strays(before, &[]));
    let survived = !super::ends_while_watched(orphan.0);
    end(&mut run_a, Some(orphan));
    drop(live_a);
    (aimed, survived)
}

/// What a live run left detached with its environment is spared by another
/// run's stop.
#[test]
fn a_live_runs_own_orphan_is_spared_by_another_runs_stop() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let (aimed, survived) = a_live_runs_orphan_and_another_stop(&Orphan::Kept);
    assert!(aimed.is_empty(), "B's stop aimed at A's orphan: {aimed:?}");
    assert!(survived, "the live run's orphan died");
}

/// A `/bin/sleep` a live run left detached, with no environment (and none
/// that could be read), is spared too: its profile names its run.
#[test]
fn a_live_runs_detached_sleep_is_spared_by_another_runs_stop() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let (aimed, survived) = a_live_runs_orphan_and_another_stop(&Orphan::Sleep);
    assert!(aimed.is_empty(), "B's stop aimed at A's sleep: {aimed:?}");
    assert!(survived, "the live run's sleep died");
}

/// Run B stops as the app stops it, the barrier noting: whether `pid` (the
/// orphan its stop must take, registered) ended, and the strays; an orphan
/// outside the jail, started now, is never aimed at.
fn b_stops(
    mut run_b: super::Watched,
    mark_b: String,
    pid: u32,
    session: u32,
) -> (bool, Vec<String>) {
    let (outside, _outside_watch) = an_outside_orphan();
    let outside_started = seen(outside).map(|found| found.started);
    // Another test's jailed orphan is any stop's too (it fails closed):
    // the barrier notes such a signal and sends none, and each one is
    // proved to be under this binary's jail (`strays`).
    super::super::super::jail_reaper_gate::note_only_here(true);
    let before = super::super::super::jail_reaper_gate::attempts().len();
    remember(run_b.id(), mark_b);
    super::super::super::kill_process_group(run_b.id());
    let _ = run_b.wait();
    super::super::super::jail_reaper_gate::note_only_here(false);
    let stray = strays(before, &[pid, session]);
    let ended = ends(pid);
    let outside_alive = outside_started.is_some_and(|started| same_process(outside, started));
    end_outside(outside, outside_started);
    let mut stray = stray;
    if !outside_alive {
        stray.push(format!("the outside orphan {outside} died"));
    }
    (ended, stray)
}

/// Run A (`mark_a`, alive when `a_alive`, its launch naming its run when
/// `a_named`) left `orphan` detached; run B, launched after, stops.
/// The orphan is registered, so B's stop may kill it. Whether it ended.
fn another_stop_takes(mark_a: &str, a_named: bool, a_alive: bool, orphan: &Orphan) -> bool {
    let mark_b = new_mark();
    let (run_b, _, _profile_b) = a_run(&mark_b, true, None);
    let mut guard = super::LoopGuard::new(run_b.id(), &mark_b);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let live_a = a_alive.then(|| live_run(mark_a));
    let (mut run_a, found, _profile_a) = a_run(mark_a, a_named, Some(orphan));
    let (pid, session) = found.unwrap();
    guard.session(session);
    guard.process(pid);
    let (ended, stray) = b_stops(run_b, mark_b, pid, session);
    end(&mut run_a, Some((pid, session)));
    drop(live_a);
    drop(guard);
    assert!(stray.is_empty(), "the stop aimed astray: {stray:?}");
    ended
}

/// The stopped run's own detached orphan dies with it while another run
/// still runs.
#[test]
fn the_stopped_runs_own_orphan_dies_while_another_run_lives() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mark_a = new_mark();
    let _live_a = live_run(&mark_a);
    let (mut run_a, _, _profile_a) = a_run(&mark_a, true, None);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let mark_b = new_mark();
    let (run_b, found, _profile_b) = a_run(&mark_b, true, Some(&Orphan::Sleep));
    let (pid, session) = found.unwrap();
    let mut guard = super::LoopGuard::new(run_b.id(), &mark_b);
    guard.session(session);
    guard.process(pid);
    let (ended, stray) = b_stops(run_b, mark_b, pid, session);
    end(&mut run_a, None);
    drop(guard);
    assert!(stray.is_empty(), "the stop aimed astray: {stray:?}");
    assert!(ended, "the stopped run's orphan outlived it");
}

/// The developer's terminal session (B2) is launched with no run: nobody
/// can end one (the terminal is the person's). Its orphans are the stop's
/// that finds them, as a dead run's, while it is still open.
#[test]
fn the_terminal_sessions_orphans_are_any_stops() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let script = super::super::super::sandbox_profile::jail_env_shell();
    assert!(
        !script.contains(JAIL_RUN_PARAM),
        "the terminal session names a run"
    );
    let mark = new_mark();
    assert!(
        another_stop_takes(&mark, false, false, &Orphan::Kept),
        "the terminal session's orphan outlived another run's stop"
    );
}

/// An orphan of a run that ended (or was never entered) is the stop's that
/// finds it.
#[test]
fn an_orphan_of_a_dead_run_is_killed() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    assert!(
        another_stop_takes(&new_mark(), true, false, &Orphan::Sleep),
        "a dead run's orphan outlived another run's stop"
    );
}

/// An orphan that copies a live run's mark into its environment is still
/// its own run's: it dies with its own run's stop.
#[test]
fn an_orphan_copying_a_live_runs_mark_dies_with_its_own_run() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mark_a = new_mark();
    let _live_a = live_run(&mark_a);
    let (mut run_a, _, _profile_a) = a_run(&mark_a, true, None);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let mark_b = new_mark();
    let (run_b, found, _profile_b) = a_run(&mark_b, true, Some(&Orphan::Carrying(mark_a.clone())));
    let (pid, session) = found.unwrap();
    // Its last exec (the copied environment) may come after it reported.
    let copied = until_the_event().any(|_| {
        let done = environment_carries(pid, &mark_needle(&mark_a));
        if !done {
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        done
    });
    assert!(copied, "the orphan never carried the copied mark");
    let mut guard = super::LoopGuard::new(run_b.id(), &mark_b);
    guard.session(session);
    guard.process(pid);
    let (ended, stray) = b_stops(run_b, mark_b, pid, session);
    end(&mut run_a, Some((pid, session)));
    drop(guard);
    assert!(stray.is_empty(), "the stop aimed astray: {stray:?}");
    assert!(
        ended,
        "a copied mark kept the orphan alive past its own run's stop"
    );
}

/// What a stop running on its own thread aimed at, refused (the barrier
/// noting), and its strays: `stop` runs there, each pass slowed by 400 ms.
fn a_slow_stop(
    stop: impl FnOnce() + Send + 'static,
) -> std::thread::JoinHandle<(Vec<u32>, Vec<String>)> {
    std::thread::spawn(move || {
        let _hooks = hooks::with_hooks(|hooks| {
            hooks.slow_pass = std::time::Duration::from_millis(400);
        });
        super::super::super::jail_reaper_gate::note_only_here(true);
        let before = super::super::super::jail_reaper_gate::attempts().len();
        stop();
        super::super::super::jail_reaper_gate::note_only_here(false);
        let aimed = super::super::super::jail_reaper_gate::attempts()
            .into_iter()
            .skip(before)
            .filter(|attempt| !attempt.sent)
            .map(|attempt| match attempt.target {
                super::super::super::jail_reaper_gate::Target::Process(pid)
                | super::super::super::jail_reaper_gate::Target::Group(pid) => pid,
            })
            .collect();
        (aimed, strays(before, &[]))
    })
}

/// R8-1, audit 8's trial: run B's sweep starts, and 100 ms in run A is
/// entered and leaves a `/bin/sleep` detached. Its orphan is never aimed
/// at: which runs live is read at each decision, never once for the sweep.
#[test]
fn a_run_entered_during_another_runs_sweep_is_spared() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mark_b = new_mark();
    let (mut run_b, _, _profile_b) = a_run(&mark_b, true, None);
    let _guard_b = super::LoopGuard::new(run_b.id(), &mark_b);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let sweeping = mark_b.clone();
    let sweep = a_slow_stop(move || {
        let _ = reap_jailed_orphans(&sweeping);
    });
    std::thread::sleep(std::time::Duration::from_millis(100));
    let mark_a = new_mark();
    let live_a = live_run(&mark_a);
    let (mut run_a, found, _profile_a) = a_run(&mark_a, true, Some(&Orphan::Sleep));
    let (pid, session) = found.unwrap();
    let (aimed, stray) = sweep.join().unwrap();
    let survived = !super::ends_while_watched(pid);
    end(&mut run_a, Some((pid, session)));
    drop(live_a);
    end(&mut run_b, None);
    assert!(
        !aimed.contains(&pid) && !aimed.contains(&session),
        "the sweep aimed at a run entered during it: {aimed:?}"
    );
    assert!(stray.is_empty(), "the sweep aimed astray: {stray:?}");
    assert!(survived, "the live run's orphan died");
}

/// R8-1: a runtime stops while another starts, slowly (1.5 s between its
/// spawn and the rest of its start). The starting run is entered before its
/// spawn (`spawn_in_run`), so its orphan, already running, is never aimed
/// at by the stop.
#[test]
fn a_runtime_stopped_while_another_starts_spares_the_new_one() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mark_b = new_mark();
    let (run_b, _, _profile_b) = a_run(&mark_b, true, None);
    let _guard_b = super::LoopGuard::new(run_b.id(), &mark_b);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let stopping = mark_b.clone();
    let stop = a_slow_stop(move || {
        let mut run_b = run_b;
        remember(run_b.id(), stopping);
        super::super::super::kill_process_group(run_b.id());
        let _ = run_b.wait();
    });
    std::thread::sleep(std::time::Duration::from_millis(100));
    let mark_a = new_mark();
    let mut live_a = None;
    let (mut run_a, found, _profile_a) = {
        let _slow = hooks::with_hooks(|hooks| {
            hooks.after_the_spawn = std::time::Duration::from_millis(1500);
        });
        a_run_by(&mark_a, true, Some(&Orphan::Sleep), |command| {
            let (child, run) = super::spawn_watched_in_run(Some(&mark_a), command);
            live_a = run;
            child
        })
    };
    let (pid, session) = found.unwrap();
    let (aimed, stray) = stop.join().unwrap();
    let survived = !super::ends_while_watched(pid);
    end(&mut run_a, Some((pid, session)));
    drop(live_a);
    assert!(
        !aimed.contains(&pid) && !aimed.contains(&session),
        "the stop aimed at the starting run's orphan: {aimed:?}"
    );
    assert!(stray.is_empty(), "the stop aimed astray: {stray:?}");
    assert!(survived, "the starting run's orphan died");
}

/// Making a mark enters no run; a run entered before its launch lives
/// while its guard does, then while its leader does, until its stop.
#[test]
fn a_run_is_entered_only_where_its_end_is_certain() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let alive = |mark: &str| live_runs_but("none").contains(&run_marker(mark));
    let made = new_mark();
    assert!(!alive(&made), "making a mark entered a run");
    let one_off = new_mark();
    let guard = live_run(&one_off);
    assert!(alive(&one_off));
    drop(guard);
    assert!(!alive(&one_off), "the one-off outlived its guard");
    let failed = new_mark();
    let spawned = spawn_in_run(Some(&failed), || {
        Err(std::io::Error::other("the spawn failed"))
    });
    assert!(spawned.is_err());
    assert!(!alive(&failed), "a failed spawn left its run alive");
    let mark = new_mark();
    let mut run = None;
    let (mut runtime, _, _profile) = a_run_by(&mark, true, None, |command| {
        let (child, entered) = super::spawn_watched_in_run(Some(&mark), command);
        run = entered;
        child
    });
    let _guard = super::LoopGuard::new(runtime.id(), &mark);
    assert!(alive(&mark), "a run entered before its spawn is not alive");
    run.unwrap().led_by(runtime.id());
    assert!(alive(&mark), "a led run is not alive");
    let _ = runtime.kill();
    let _ = runtime.wait();
    assert!(!alive(&mark), "a runtime's run outlived its leader");
    let _ = doomed_with(runtime.id());
    run_ended(&mark);
}

/// A leader that ended before it is led (gone, or a zombie not yet reaped)
/// leaves no run alive: its run ends at once, failing closed (R9-1).
#[test]
fn a_leader_gone_before_it_is_led_ends_its_run() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let alive = |mark: &str| live_runs_but("none").contains(&run_marker(mark));
    for reaped in [true, false] {
        let mark = new_mark();
        let (mut child, run) = super::spawn_watched_in_run(
            Some(&mark),
            std::process::Command::new("/usr/bin/true")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null()),
        );
        let pid = child.id();
        if reaped {
            let _ = child.wait();
        } else {
            // Ended, not reaped: a zombie, whose start only the kernel's
            // entry still gives.
            for () in until_the_event() {
                if zombie_started(pid).is_some() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            assert!(
                zombie_started(pid).is_some(),
                "the leader never became a zombie"
            );
        }
        assert!(alive(&mark), "the run was not entered before its spawn");
        run.unwrap().led_by(pid);
        assert!(
            !alive(&mark),
            "a leader gone before it was led left its run alive (reaped: {reaped})"
        );
        let _ = child.wait();
        let _ = doomed_with(pid);
    }
}

/// A run whose leader dies after it was led is dead (audit 11, R11-1):
/// left out of every decision, its orphan taken at the next stop, and the
/// mark entered again holds one entry, not a stale one beside it.
#[test]
fn a_leader_dying_after_it_is_led_ends_its_run() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let alive = |mark: &str| live_runs_but("none").contains(&run_marker(mark));
    // Run B first: the stop that will find A's orphan, its floor before it.
    let mark_b = new_mark();
    let (run_b, _, _profile_b) = a_run(&mark_b, true, None);
    let guard = super::LoopGuard::new(run_b.id(), &mark_b);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let mark_a = new_mark();
    let mut entered = None;
    let (mut leader, found, _profile_a) =
        a_run_by(&mark_a, true, Some(&Orphan::Sleep), |command| {
            let (child, run) = super::spawn_watched_in_run(Some(&mark_a), command);
            entered = run;
            child
        });
    let (pid, session) = found.unwrap();
    // Registered at once: whatever fails below, the harness ends them; and
    // the orphan is the next stop's to take.
    let mut guard_a = super::LoopGuard::new(leader.id(), &mark_a);
    guard_a.session(session);
    guard_a.process(pid);
    entered.unwrap().led_by(leader.id());
    assert!(alive(&mark_a), "a led run whose leader runs is not alive");
    assert_eq!(
        entries_of(&mark_a),
        1,
        "the guarded entry outlived the lead"
    );
    // The leader dies: the test's own child, by its exact pid.
    let _ = leader.kill();
    let _ = leader.wait();
    assert!(!alive(&mark_a), "a run outlived its leader");
    let (ended, stray) = b_stops(run_b, mark_b, pid, session);
    run_started(&mark_a, None);
    let entries = entries_of(&mark_a);
    run_ended(&mark_a);
    let _ = doomed_with(leader.id());
    end(&mut leader, Some((pid, session)));
    drop(guard_a);
    drop(guard);
    assert!(stray.is_empty(), "the stop aimed astray: {stray:?}");
    assert!(
        ended,
        "the orphan of a run whose leader died outlived the next stop"
    );
    assert_eq!(
        entries, 1,
        "the mark entered again holds more than one entry"
    );
}

/// The reaper's tests start a process in one place only (ADR-0140,
/// seventeenth and eighteenth passes): `watched_child`, which takes the
/// child in a guard bound to its pid and start before handing it back. The
/// proof is clippy's (`disallowed-methods`, denied in the three files, which
/// sees a call by any path, alias or import); this reading of the text only
/// backs it up, for what clippy cannot name (a function declared here in an
/// `extern` block). The places that break it, by file and line.
fn launches_outside_spawn_watched(text: &str) -> Vec<usize> {
    let tokens = [
        format!(".{}(", "spawn"),
        format!(".{}()", "status"),
        format!(".{}()", "output"),
        format!("Command::{}", "spawn"),
        format!("libc::{}", "fork"),
        format!("libc::{}", "vfork"),
        format!("libc::{}", "posix_spawn"),
        format!("libc::{}", "exec"),
        format!("libc::{}", "system"),
        format!("libc::{}", "popen"),
        format!("CommandExt::{}", "exec"),
        format!(".{}()", "exec"),
        format!("extern {}", "\"C\""),
    ];
    let lines: Vec<&str> = text.lines().collect();
    // The launch point's body, from its `fn` line to its end.
    let mut inside = vec![false; lines.len()];
    for name in ["fn watched_child("] {
        if let Some(start) = lines.iter().position(|line| line.starts_with(name)) {
            let end = lines[start..]
                .iter()
                .position(|line| *line == "}")
                .map_or(lines.len(), |offset| start + offset);
            for flag in &mut inside[start..=end.min(lines.len() - 1)] {
                *flag = true;
            }
        }
    }
    lines
        .iter()
        .enumerate()
        .filter(|(index, line)| {
            !inside[*index]
                && !line.trim_start().starts_with("//")
                && tokens.iter().any(|token| line.contains(token.as_str()))
        })
        .map(|(index, _)| index + 1)
        .collect()
}

#[test]
fn every_launch_of_the_tests_is_spawn_watched() {
    for (file, text) in [
        ("jail_reaper_tests.rs", include_str!("jail_reaper_tests.rs")),
        (
            "jail_reaper_guard_tests.rs",
            include_str!("jail_reaper_guard_tests.rs"),
        ),
        (
            "jail_reaper_run_tests.rs",
            include_str!("jail_reaper_run_tests.rs"),
        ),
    ] {
        assert_eq!(
            launches_outside_spawn_watched(text),
            Vec::<usize>::new(),
            "{file}"
        );
    }
    // The rule sees a launch anywhere else, whatever comment stands above.
    let elsewhere = format!(
        "// Ends by itself at once.\nlet child = Command::new(\"/bin/sleep\").arg(\"120\").{}().unwrap();\nlet _ = Command::new(\"/bin/sh\").{}();\nextern {} {{ fn vfork() -> i32; }}\n",
        "spawn", "status", "\"C\""
    );
    assert_eq!(launches_outside_spawn_watched(&elsewhere), vec![2, 3, 4]);
}

/// What `spawn_watched` hands back is ended with its guard, whatever the
/// test did with it: a process left running when the test ends is ended
/// at once, well before it would end by itself (through
/// `spawn_watched_in_run` too).
#[test]
fn a_launch_ends_with_its_guard() {
    for in_run in [false, true] {
        let mut sleep = std::process::Command::new("/bin/sleep");
        sleep
            .arg("30")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        let (launch, run) = if in_run {
            super::spawn_watched_in_run(None, &mut sleep)
        } else {
            (super::spawn_watched(&mut sleep), None)
        };
        let pid = launch.id();
        let started = seen(pid).map(|found| found.started);
        assert!(started.is_some(), "the launch never started");
        drop(launch);
        drop(run);
        // Ended by the guard at once, not after its own 30 s.
        assert!(
            super::ends_while_watched(pid),
            "a launch outlived its guard (through spawn_in_run: {in_run})"
        );
    }
}

/// `a_run_by` watches its launch's session by the launch itself.
#[test]
fn a_run_watches_its_launchs_session() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mark = new_mark();
    let (runtime, _, _held) = a_run(&mark, true, None);
    assert!(
        runtime.watches_own_session(),
        "a_run_by did not watch its launch's session"
    );
}

/// A launch runs in a session of its own by default, watched with it: what
/// it leaves in the background dies with its guard (audit 14, R14-3).
#[test]
fn a_launch_leaves_nothing_behind_its_guard() {
    let pid_file = tempfile::NamedTempFile::new().unwrap();
    let mut shell = std::process::Command::new("/bin/sh");
    shell
        .args(["-c", "/bin/sleep 120 &\necho $! > \"$1\"\n", "sh"])
        .arg(pid_file.path())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let mut launch = super::spawn_watched(&mut shell);
    let mut left = 0u32;
    for () in until_the_event() {
        let text = std::fs::read_to_string(pid_file.path()).unwrap_or_default();
        if let Ok(pid) = text.trim().parse() {
            left = pid;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert!(left > 0, "the shell never wrote its background pid");
    // Ends what is left whatever the check below finds, after it.
    let _after = super::watched(left);
    let _ = launch.wait();
    drop(launch);
    assert!(
        super::ends_while_watched(left),
        "a process left in the background outlived its launch's guard"
    );
}

/// An orphan of `a_run_by` does nothing until the test watches it, and if
/// the test fails before (its end of `go_pipe` dropped), it ends by itself:
/// nothing is ever left unwatched in that window (audit 14, R14-2).
#[test]
fn an_orphan_never_released_ends_by_itself() {
    let pid_file = tempfile::NamedTempFile::new().unwrap();
    let (stdin, go) = super::go_pipe();
    let mut command = std::process::Command::new("/usr/bin/python3");
    command
        .args(["-I", "-c", &double_fork(&Orphan::Sleep)])
        .arg(pid_file.path())
        .arg("/bin/sleep")
        .env_clear()
        .stdin(stdin)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let runtime = super::spawn_watched(&mut command);
    let (pid, session) = orphan_written(pid_file.path()).expect("the orphan never started");
    // Ends what is left whatever the check below finds, after it.
    let mut after = super::LoopGuard::watching();
    after.watch_session(session);
    after.watch_process(pid);
    // As a test failing before the release.
    drop(go);
    let ended = super::ends_while_watched(pid);
    drop(runtime);
    drop(after);
    assert!(ended, "an orphan never released outlived its test");
}

/// What enters a run, file by file, in every source of the crate but the
/// tests': calls of `jail_reaper::remember`, `live_run`, `spawn_in_run`
/// and `led_by`, and in `jail_reaper.rs` the entering itself
/// (`run_started`).
fn entered_runs(
    sources: impl IntoIterator<Item = (String, String)>,
) -> std::collections::BTreeMap<String, usize> {
    const CALLS: [&str; 5] = [
        "jail_reaper::remember(",
        "jail_reaper::live_run",
        "jail_reaper::spawn_in_run",
        ".led_by(",
        "run_started(",
    ];
    let mut found = std::collections::BTreeMap::new();
    for (path, text) in sources {
        let count: usize = CALLS.iter().map(|call| text.matches(call).count()).sum();
        if count > 0 {
            found.insert(path, count);
        }
    }
    found
}

/// Every source of the crate (`src/`), its tests' files left out.
fn crate_sources() -> Vec<(String, String)> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut out = Vec::new();
    let mut folders = vec![root.clone()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if !name.ends_with(".rs") || name.ends_with("tests.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let relative = path
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            out.push((relative, text));
        }
    }
    out
}

/// Every place that enters a run, against the table of what ends it (the
/// ADR's): a new one, in any file, fails here until it is written down.
const ENTERED_RUNS: &[(&str, usize)] = &[
    // The runtime: entered before its spawn (`spawn_in_run`), led by its
    // leader, ended by its stop (`doomed_with`) or with that leader.
    ("hermes_bridge.rs", 3),
    // The code CLI's runtime: the same, ended by its shutdown
    // (`kill_process_group`) or with its leader.
    ("hermes_bridge/headless.rs", 2),
    // An external engine (lot C4.3): the same as the CLI's runtime,
    // entered before its spawn, led by its leader, ended by its shutdown
    // (`kill_process_group`) or with that leader.
    ("hermes_bridge/headless/engine.rs", 2),
    // A chat's Code mode runtime (lot C4.1b): the same, ended by its stop
    // (`kill_process_group`, at Code mode's end, its run's change, the
    // app's exit) or with its leader.
    ("hermes_bridge/code_runtime.rs", 2),
    // A one-off reader: a guard for the call.
    ("hermes_bridge/admin_once.rs", 1),
    // A trusted folder's hook or command (ADR-0126, second pass of C3.4):
    // entered before its spawn, led by its leader, ended by `doomed_with`
    // at its end, its deadline or its bound.
    ("hermes_bridge/jailed_run.rs", 2),
    // The guard, the leader, the entering: only `live_run` and `remember`
    // enter one, `spawn_in_run` through `live_run`.
    ("hermes_bridge/jail_reaper.rs", 2),
    ("hermes_bridge/jail_reaper_runs.rs", 2),
];

#[test]
fn every_entered_run_has_an_end() {
    let table: std::collections::BTreeMap<String, usize> = ENTERED_RUNS
        .iter()
        .map(|(path, count)| (path.to_string(), *count))
        .collect();
    assert_eq!(entered_runs(crate_sources()), table);
    // A call added in a new file fails it.
    let mut sources = crate_sources();
    sources.push((
        "a_new_file.rs".to_string(),
        "let _run = super::jail_reaper::live_run(&mark);".to_string(),
    ));
    assert_ne!(entered_runs(sources), table);
}

/// Which profiles answer as the jail: only one that allows this
/// installation's marker, and only the jail's own profile does
/// (`build_sandbox_profile`; the reaper and the kept marks read it). Git's
/// profiles (`jailed_git`) and every other `sandbox-exec` of the crate
/// allow no such name: their processes are never the reaper's, neither
/// taken nor spared (ADR-0140, twelfth pass, the table of launches).
#[test]
fn only_the_jails_profile_names_its_marker() {
    let found: std::collections::BTreeMap<String, usize> = crate_sources()
        .into_iter()
        .filter_map(|(path, text)| {
            let count = text.matches("jail_marker_service()").count();
            (count > 0).then_some((path, count))
        })
        .collect();
    let expected: std::collections::BTreeMap<String, usize> = [
        ("hermes_bridge/sandbox_profile.rs", 2),
        ("hermes_bridge/jail_reaper.rs", 2),
        ("hermes_bridge/jail_reaper_kept.rs", 2),
    ]
    .iter()
    .map(|(path, count)| (path.to_string(), *count))
    .collect();
    assert_eq!(found, expected);
}

/// Another lot's test binary writes its jail with its own marker: its
/// processes never answer as this binary's jail, and this binary's do.
#[test]
fn another_test_binarys_jail_is_not_ours() {
    let sleeper = |profile: String| {
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), profile).unwrap();
        let child = super::spawn_watched(
            std::process::Command::new(super::super::super::SANDBOX_EXEC_PATH)
                .arg("-f")
                .arg(file.path())
                .args(["/bin/sleep", "30"])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null()),
        );
        (child, file)
    };
    let other = super::super::super::sandbox_profile::marker_for(std::path::Path::new(
        "/elsewhere/target/debug/deps/os_june_lib-0000000000000000",
    ));
    let (mut theirs, _theirs_file) = sleeper(super::jail_like_of(&other));
    let (mut ours, _ours_file) = sleeper(super::jail_like());
    let mut recognized = (false, false);
    for () in until_the_event() {
        recognized = (
            runs_under_the_jail(theirs.id()),
            runs_under_the_jail(ours.id()),
        );
        if recognized.1 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let _ = theirs.kill();
    let _ = theirs.wait();
    let _ = ours.kill();
    let _ = ours.wait();
    assert!(!recognized.0, "another lot's jail answered as ours");
    assert!(recognized.1, "this binary's own jail was not recognized");
}
