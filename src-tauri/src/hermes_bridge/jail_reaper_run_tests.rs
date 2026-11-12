//! Two jailed runs of one installation (ADR-0140, tenth and eleventh
//! passes): the stop of one never touches what the other, still running,
//! left detached, and takes every other orphan of the jail it finds (it
//! fails closed). A process's run is what its profile names (the kernel's
//! answer for `run_marker`), never its environment. Every signal goes
//! through the test barrier (`jail_reaper_gate.rs`), never mutated; what a
//! stop must spare is never registered, so a signal aimed at it is noted,
//! never sent.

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
/// says.
fn double_fork(orphan: &Orphan) -> String {
    let exec = match orphan {
        Orphan::Kept => "time.sleep(120)\n        os._exit(0)".to_string(),
        Orphan::Sleep => "os.execve(sys.argv[2], [sys.argv[2], '120'], {})".to_string(),
        Orphan::Carrying(mark) => format!(
            "os.execve('/usr/bin/python3', ['/usr/bin/python3', '-I', '-c', 'import time; time.sleep(120)'], {{'{JAIL_MARK_ENV}': '{mark}'}})"
        ),
    };
    format!(
        "import os,sys,time\nif os.fork() == 0:\n    os.setsid()\n    if os.fork() == 0:\n        open(sys.argv[1], 'w').write('%d %d' % (os.getpid(), os.getsid(0)))\n        {exec}\n    os._exit(0)\ntime.sleep(120)\n"
    )
}

/// A jailed launch under the tests' profile, in a session of its own, its
/// environment carrying `mark`, its profile naming the run `mark` when
/// `named` (as the app launches a runtime or a one-off) or no run (as the
/// developer's terminal session, B2); with a detached orphan (`orphan`) or
/// only sleeping. Returns the launch, and the orphan's pid and session once
/// it is an orphan of launchd. Nothing is registered with the barrier or
/// as a live run here.
fn a_run(
    mark: &str,
    named: bool,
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
        assert_eq!(
            may_look_up(pid, &run_marker(mark)),
            named,
            "the orphan's profile does not name its run as launched"
        );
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
    let survived = !ends(orphan.0);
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

/// Run A (`mark_a`, alive when `a_alive`, its launch naming its run when
/// `a_named`) left `orphan` detached; run B, launched after, stops.
/// The orphan is registered, so B's stop may kill it. Whether it ended.
fn another_stop_takes(mark_a: &str, a_named: bool, a_alive: bool, orphan: &Orphan) -> bool {
    let mark_b = new_mark();
    let (mut run_b, _, _profile_b) = a_run(&mark_b, true, None);
    let mut guard = super::LoopGuard::new(run_b.id(), &mark_b);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let live_a = a_alive.then(|| live_run(mark_a));
    let (mut run_a, found, _profile_a) = a_run(mark_a, a_named, Some(orphan));
    let (pid, session) = found.unwrap();
    guard.session(session);
    guard.process(pid);
    // Another test's jailed orphan is any stop's too (it fails closed):
    // the barrier notes such a signal and sends none.
    super::super::super::jail_reaper_gate::note_only_here(true);
    remember(run_b.id(), mark_b);
    super::super::super::kill_process_group(run_b.id());
    let _ = run_b.wait();
    super::super::super::jail_reaper_gate::note_only_here(false);
    let ended = ends(pid);
    end(&mut run_a, Some((pid, session)));
    drop(live_a);
    drop(guard);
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
    let (mut run_b, found, _profile_b) = a_run(&mark_b, true, Some(&Orphan::Sleep));
    let (pid, session) = found.unwrap();
    let mut guard = super::LoopGuard::new(run_b.id(), &mark_b);
    guard.session(session);
    guard.process(pid);
    // Another test's jailed orphan is any stop's too (it fails closed):
    // the barrier notes such a signal and sends none.
    super::super::super::jail_reaper_gate::note_only_here(true);
    remember(run_b.id(), mark_b);
    super::super::super::kill_process_group(run_b.id());
    let _ = run_b.wait();
    super::super::super::jail_reaper_gate::note_only_here(false);
    let ended = ends(pid);
    end(&mut run_a, None);
    drop(guard);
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
    let (mut run_b, found, _profile_b) =
        a_run(&mark_b, true, Some(&Orphan::Carrying(mark_a.clone())));
    let (pid, session) = found.unwrap();
    // Its last exec (the copied environment) may come after it reported.
    let copied = (0..80).any(|_| {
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
    // Another test's jailed orphan is any stop's too (it fails closed):
    // the barrier notes such a signal and sends none.
    super::super::super::jail_reaper_gate::note_only_here(true);
    remember(run_b.id(), mark_b);
    super::super::super::kill_process_group(run_b.id());
    let _ = run_b.wait();
    super::super::super::jail_reaper_gate::note_only_here(false);
    let ended = ends(pid);
    end(&mut run_a, Some((pid, session)));
    drop(guard);
    assert!(
        ended,
        "a copied mark kept the orphan alive past its own run's stop"
    );
}

/// Making a mark enters no run; a runtime's run lives while its leader
/// does and ends with its stop; a one-off's while its guard lives.
#[test]
fn a_run_is_entered_only_where_its_end_is_certain() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let alive = |mark: &str| Runs::now("none").others.contains(&run_marker(mark));
    let made = new_mark();
    assert!(!alive(&made), "making a mark entered a run");
    let one_off = new_mark();
    let guard = live_run(&one_off);
    assert!(alive(&one_off));
    drop(guard);
    assert!(!alive(&one_off), "the one-off outlived its guard");
    let mark = new_mark();
    let (mut runtime, _, _profile) = a_run(&mark, true, None);
    let _guard = super::LoopGuard::new(runtime.id(), &mark);
    remember(runtime.id(), mark.clone());
    assert!(alive(&mark), "a remembered runtime is not a live run");
    let _ = runtime.kill();
    let _ = runtime.wait();
    assert!(!alive(&mark), "a runtime's run outlived its leader");
    let _ = doomed_with(runtime.id());
    run_ended(&mark);
}

/// Every place that enters a run, against the table of what ends it: a
/// new one fails here until it is written down with its end.
#[test]
fn every_entered_run_has_an_end() {
    let sources = [
        // The runtime: entered at its spawn, ended by its stop
        // (`kill_process_group`, `doomed_with`) or with its leader.
        (
            "hermes_bridge.rs",
            include_str!("../hermes_bridge.rs"),
            "jail_reaper::remember(",
            1,
        ),
        // The code CLI's runtime: entered at its spawn, ended by its
        // shutdown (`kill_process_group`) or with its leader.
        (
            "headless.rs",
            include_str!("headless.rs"),
            "jail_reaper::remember(",
            1,
        ),
        (
            "headless.rs",
            include_str!("headless.rs"),
            "jail_reaper::live_run",
            0,
        ),
        // A sandboxed sign-in: a guard in its blocking closure.
        (
            "hermes_bridge.rs",
            include_str!("../hermes_bridge.rs"),
            "jail_reaper::live_run",
            1,
        ),
        // A one-off reader: a guard for the call.
        (
            "admin_once.rs",
            include_str!("admin_once.rs"),
            "jail_reaper::live_run",
            1,
        ),
        (
            "mcp_login.rs",
            include_str!("mcp_login.rs"),
            "jail_reaper::live_run",
            0,
        ),
        (
            "mcp_login.rs",
            include_str!("mcp_login.rs"),
            "jail_reaper::remember(",
            0,
        ),
        (
            "admin_once.rs",
            include_str!("admin_once.rs"),
            "jail_reaper::remember(",
            0,
        ),
        (
            "sandbox_profile.rs",
            include_str!("sandbox_profile.rs"),
            "jail_reaper::live_run",
            0,
        ),
        (
            "sandbox_profile.rs",
            include_str!("sandbox_profile.rs"),
            "jail_reaper::remember(",
            0,
        ),
        // Only `remember` and `live_run` enter one.
        (
            "jail_reaper.rs",
            include_str!("jail_reaper.rs"),
            "run_started(",
            4,
        ),
    ];
    for (file, text, needle, expected) in sources {
        assert_eq!(text.matches(needle).count(), expected, "{file}: {needle}");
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
