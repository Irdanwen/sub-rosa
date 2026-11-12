//! Two jailed runs of one installation (ADR-0140, tenth pass): the stop of
//! one never touches what the other, still running, left detached with its
//! mark, and takes every other orphan of the jail it finds (it fails
//! closed). Every signal goes through the test barrier
//! (`jail_reaper_gate.rs`), never mutated; what a stop must spare is never
//! registered, so a signal aimed at it is noted, never sent.

use super::*;

/// What the orphan's environment holds.
#[derive(Clone)]
enum Orphan {
    /// The run's own, its mark included (the orphan stays Python: an Apple
    /// program's environment cannot be read from another process,
    /// measured: `/bin/sleep` reads as having none).
    Kept,
    /// None at all (`/bin/sleep`).
    Empty,
    /// Only `SUBROSA_JAIL_MARK` set to this mark (a Python sleeping).
    Carrying(String),
}

/// A double fork whose orphan leaves the session and becomes what `orphan`
/// says.
fn double_fork(orphan: &Orphan) -> String {
    let exec = match orphan {
        Orphan::Kept => "time.sleep(120)\n        os._exit(0)".to_string(),
        Orphan::Empty => "os.execve(sys.argv[2], [sys.argv[2], '120'], {})".to_string(),
        Orphan::Carrying(mark) => format!(
            "os.execve('/usr/bin/python3', ['/usr/bin/python3', '-I', '-c', 'import time; time.sleep(120)'], {{'{JAIL_MARK_ENV}': '{mark}'}})"
        ),
    };
    format!(
        "import os,sys,time\nif os.fork() == 0:\n    os.setsid()\n    if os.fork() == 0:\n        open(sys.argv[1], 'w').write('%d %d' % (os.getpid(), os.getsid(0)))\n        {exec}\n    os._exit(0)\ntime.sleep(120)\n"
    )
}

/// A jailed run carrying `mark`, under the tests' profile, in a session of
/// its own; with a detached orphan (`orphan`, see `double_fork`) or only
/// sleeping. Returns the runtime, and the orphan's
/// pid and session once it is an orphan of launchd. Nothing is registered
/// with the barrier here: the caller registers what its sweep may signal.
fn a_run(
    mark: &str,
    orphan: Option<&Orphan>,
) -> (
    std::process::Child,
    Option<(u32, u32)>,
    tempfile::NamedTempFile,
) {
    let pid_file = tempfile::NamedTempFile::new().unwrap();
    let profile_file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(profile_file.path(), super::jail_like()).unwrap();
    let script = match orphan {
        Some(orphan) => double_fork(orphan),
        None => "import time\ntime.sleep(120)\n".to_string(),
    };
    let mut runtime = std::process::Command::new(super::super::super::SANDBOX_EXEC_PATH);
    runtime
        .arg("-f")
        .arg(profile_file.path())
        .args(["/usr/bin/python3", "-I", "-c", &script])
        .arg(pid_file.path())
        .arg("/bin/sleep")
        .env_clear()
        .env(JAIL_MARK_ENV, mark)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    super::super::super::sandbox_profile::own_session(&mut runtime);
    let runtime = runtime.spawn().unwrap();
    let mut found = None;
    if orphan.is_some() {
        for _ in 0..100 {
            let text = std::fs::read_to_string(pid_file.path()).unwrap_or_default();
            let mut parts = text.split_whitespace().map(str::parse::<u32>);
            if let (Some(Ok(pid)), Some(Ok(session))) = (parts.next(), parts.next()) {
                found = Some((pid, session));
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        let (pid, _) = found.expect("the orphan never started");
        for _ in 0..80 {
            if parent_of(pid) == Some(1) && runs_under_the_jail(pid) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert_eq!(parent_of(pid), Some(1), "not an orphan");
        assert!(runs_under_the_jail(pid), "the orphan is not jailed");
    } else {
        for _ in 0..80 {
            if runs_under_the_jail(runtime.id()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
    }
    (runtime, found, profile_file)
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

/// Whether `pid` ended (or waits as a zombie) within two seconds.
fn ends(pid: u32) -> bool {
    for _ in 0..40 {
        if seen(pid).is_none_or(|found| found.status == SZOMB) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    false
}

/// The stop of run B, while run A still runs: what A left detached with
/// A's mark is never aimed at, and lives on. What the sweep took, and why,
/// is told when it fails.
#[test]
fn a_live_runs_own_orphan_is_spared_by_another_runs_stop() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mark_b = new_mark();
    let (mut run_b, _, _profile_b) = a_run(&mark_b, None);
    let _guard_b = super::LoopGuard::new(run_b.id(), &mark_b);
    // Run A starts after B: its orphan is past B's floor.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let mark_a = new_mark();
    let (mut run_a, orphan, _profile_a) = a_run(&mark_a, Some(&Orphan::Kept));
    let orphan = orphan.unwrap();
    super::super::super::jail_reaper_gate::note_only_here(true);
    let _ = taken::drain();
    let before = super::super::super::jail_reaper_gate::attempts().len();
    remember(run_b.id(), mark_b);
    super::super::super::kill_process_group(run_b.id());
    let _ = run_b.wait();
    super::super::super::jail_reaper_gate::note_only_here(false);
    let took: Vec<_> = taken::drain()
        .into_iter()
        .filter(|(pid, _)| *pid == orphan.0)
        .collect();
    let aimed = aimed_at(before, orphan.0, orphan.1);
    let survived = !ends(orphan.0);
    end(&mut run_a, Some(orphan));
    assert!(
        aimed.is_empty() && took.is_empty(),
        "B's stop aimed at A's orphan {orphan:?}: {aimed:?}; taken: {took:?}"
    );
    assert!(survived, "the live run's orphan died");
}

/// B stops while A runs; B's orphan (`orphan`) is registered, so the stop
/// may kill it. Whether it ended.
fn b_stops_while_a_runs(mark_a: &str, orphan: &Orphan) -> bool {
    let (mut run_a, _, _profile_a) = a_run(mark_a, None);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let mark_b = new_mark();
    let (mut run_b, found, _profile_b) = a_run(&mark_b, Some(orphan));
    let (pid, session) = found.unwrap();
    let mut guard = super::LoopGuard::new(run_b.id(), &mark_b);
    guard.session(session);
    guard.process(pid);
    remember(run_b.id(), mark_b);
    super::super::super::kill_process_group(run_b.id());
    let _ = run_b.wait();
    let ended = ends(pid);
    end(&mut run_a, Some((pid, session)));
    drop(guard);
    ended
}

/// The stopped run's own detached orphan, carrying its mark, dies with it
/// while another run still runs.
#[test]
fn the_stopped_runs_own_orphan_dies_while_another_run_lives() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    assert!(
        b_stops_while_a_runs(&new_mark(), &Orphan::Kept),
        "the stopped run's orphan outlived it"
    );
}

/// An orphan with no mark (none at all, or an Apple program's that cannot
/// be read) is the stop's that finds it, another run alive or not: the
/// sweep fails closed.
#[test]
fn an_orphan_without_a_mark_is_killed() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    assert!(
        b_stops_while_a_runs(&new_mark(), &Orphan::Empty),
        "an orphan without a mark outlived the stop"
    );
}

/// An orphan carrying the mark of a run that ended, or of no run at all,
/// is the stop's that finds it.
#[test]
fn an_orphan_with_a_dead_runs_mark_is_killed() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let dead = new_mark();
    run_ended(&dead);
    let made_up = "jail-1-000000-madeup".to_string();
    for mark in [dead, made_up] {
        assert!(
            b_stops_while_a_runs(&new_mark(), &Orphan::Carrying(mark.clone())),
            "an orphan carrying {mark} outlived the stop"
        );
    }
}

/// An orphan that forges a live run's mark is spared by another run's
/// stop, and dies with the stop of the run it claims (the bounded limit of
/// an identity the process itself carries).
#[test]
fn an_orphan_forging_a_live_runs_mark_dies_with_that_run() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mark_a = new_mark();
    let (mut run_a, _, _profile_a) = a_run(&mark_a, None);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let mark_b = new_mark();
    let (mut run_b, found, _profile_b) = a_run(&mark_b, Some(&Orphan::Carrying(mark_a.clone())));
    let (pid, session) = found.unwrap();
    let mut guard = super::LoopGuard::new(run_b.id(), &mark_b);
    guard.session(session);
    guard.process(pid);
    guard.session(run_a.id());
    super::super::super::jail_reaper_gate::note_only_here(true);
    let before = super::super::super::jail_reaper_gate::attempts().len();
    remember(run_b.id(), mark_b);
    super::super::super::kill_process_group(run_b.id());
    let _ = run_b.wait();
    let aimed = aimed_at(before, pid, session);
    let spared = !ends(pid);
    remember(run_a.id(), mark_a);
    super::super::super::kill_process_group(run_a.id());
    let _ = run_a.wait();
    super::super::super::jail_reaper_gate::note_only_here(false);
    let ended_with_a = ends(pid);
    end(&mut run_a, Some((pid, session)));
    drop(guard);
    assert!(
        aimed.is_empty() && spared,
        "a live run's forged mark was not spared by another stop: {aimed:?}"
    );
    assert!(ended_with_a, "the forger outlived the run it claimed");
}

/// A run is alive from its mark's making to its end, read in the app's
/// state only: a one-off reader's sweeps (`reap_mark`, then
/// `reap_jailed_orphans`) each end it, whatever they found.
#[test]
fn a_one_off_readers_sweeps_end_its_run() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let alive = |mark: &str| {
        RUNS.lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|run| run == mark)
    };
    for by_orphans in [false, true] {
        let mark = new_mark();
        assert!(alive(&mark), "a new mark is not a live run");
        let _ = if by_orphans {
            reap_jailed_orphans(&mark)
        } else {
            reap_mark(&mark)
        };
        assert!(
            !alive(&mark),
            "the run outlived its sweep (orphans: {by_orphans})"
        );
    }
}

/// Another lot's test binary writes its jail with its own marker: its
/// processes never answer as this binary's jail, and this binary's do.
#[test]
fn another_test_binarys_jail_is_not_ours() {
    let sleeper = |profile: String| {
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), profile).unwrap();
        let child = std::process::Command::new(super::super::super::SANDBOX_EXEC_PATH)
            .arg("-f")
            .arg(file.path())
            .args(["/bin/sleep", "30"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        (child, file)
    };
    let other = super::super::super::sandbox_profile::marker_for(std::path::Path::new(
        "/elsewhere/target/debug/deps/os_june_lib-0000000000000000",
    ));
    let (mut theirs, _theirs_file) = sleeper(super::jail_like_of(&other));
    let (mut ours, _ours_file) = sleeper(super::jail_like());
    let mut recognized = (false, false);
    for _ in 0..40 {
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
