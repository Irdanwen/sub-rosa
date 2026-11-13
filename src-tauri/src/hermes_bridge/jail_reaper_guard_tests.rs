//! The reaper's tests of what may be signalled and of when a pass proves
//! nothing (ADR-0140, addendum 2026-11-09), apart from
//! `jail_reaper_tests.rs` so each file stays under the size ceiling. Every
//! signal goes through the test barrier (`jail_reaper_gate.rs`), never
//! mutated.

use super::*;

/// A jailed Python that only sleeps, in a session of its own unless
/// `in_ours`, then in a group of its own in this test's session. Returns
/// once it runs under the jail (the profile applies after the exec).
fn a_jailed_sleeper(in_ours: bool) -> (super::Watched, Seen) {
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
        super::super::super::sandbox_profile::own_session(&mut sleeper);
    }
    let mut sleeper = super::spawn_watched(&mut sleeper);
    // Its own session watched too when it has one (never the harness's).
    if !in_ours {
        sleeper.session();
    }
    for () in until_the_event() {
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
fn an_outside_sleeper() -> (super::Watched, Seen) {
    let mut outside = std::process::Command::new("/bin/sleep");
    outside
        .arg("30")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    super::super::super::sandbox_profile::own_session(&mut outside);
    let mut outside = super::spawn_watched(&mut outside);
    outside.session();
    for () in until_the_event() {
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
    super::super::super::sandbox_profile::own_session(&mut leader);
    let mut leader = super::spawn_watched(&mut leader);
    let mut guard = LoopGuard::new(leader.id(), &new_mark());
    let _ = leader.wait();
    let mut old = 0u32;
    for () in until_the_event() {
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
    let before = super::super::super::jail_reaper_gate::attempts().len();
    super::super::super::jail_reaper_gate::note_only_here(true);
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
    super::super::super::jail_reaper_gate::note_only_here(false);
    let tried: Vec<_> = super::super::super::jail_reaper_gate::attempts()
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
            "import os,sys,time\nif os.fork() == 0:\n    o = os.fork()\n    if o == 0:\n        time.sleep(30)\n        os._exit(0)\n    open(sys.argv[1] + '.orphan', 'w').write(str(o))\n    os._exit(0)\nos.wait()\nopen(sys.argv[1], 'w').write('ok')\ntime.sleep(30)\n",
        ])
        .arg(pid_file.path())
        .env_clear()
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    super::super::super::sandbox_profile::own_session(&mut other);
    let mut other = super::spawn_watched(&mut other);
    let mut guard = LoopGuard::new(other.id(), &its_mark);
    for () in until_the_event() {
        if std::fs::read_to_string(pid_file.path()).is_ok_and(|text| text == "ok") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let orphan_file = format!("{}.orphan", pid_file.path().display());
    let orphan: u32 = std::fs::read_to_string(&orphan_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let _ = std::fs::remove_file(&orphan_file);
    guard.process(orphan);
    assert_eq!(
        seen(orphan).map(|found| found.parent),
        Some(1),
        "not an orphan"
    );
    remember(other.id(), its_mark);
    let _ = reap_jailed_orphans(&sweeping);
    // The orphan dies by its own pid (reaped by launchd a moment later).
    let mut orphan_gone = false;
    for () in until_the_event() {
        if seen(orphan).is_none_or(|found| found.status == SZOMB) {
            orphan_gone = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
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
    assert!(
        orphan_gone,
        "the orphan left in its group outlived the sweep"
    );
}

/// A zombie (here this test's own child, ended and not reaped:
/// `proc_pidinfo` answers `ESRCH` for it as for a pid gone, measured)
/// leaves the pass that first sees it unsure, since it may have forked
/// just before it ended; seen again, by its pid and start time (not its
/// pid alone), it is left out. A pid gone, or anything unread, leaves
/// every pass unsure, and is never taken for a zombie; another user's
/// process (launchd here) is left out.
#[test]
fn a_zombie_leaves_one_pass_unsure() {
    let mut child = super::spawn_watched(
        std::process::Command::new("/bin/sleep")
            .arg("0.3")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null()),
    );
    let pid = child.id();
    let started = seen(pid).unwrap().started;
    for () in until_the_event() {
        if read_seen(pid).is_err() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    // What a pass gets: left out, or listed and read or not.
    let pass_gets = |zombies: &mut std::collections::HashSet<(u32, StartTime)>| {
        listed_now(pid, zombies).map(|(_, found)| found.is_some())
    };
    let lost = Some(false);
    let mut fresh = std::collections::HashSet::new();
    let first_then_again = (pass_gets(&mut fresh), pass_gets(&mut fresh));
    let mut seen_before = std::collections::HashSet::from([(pid, started)]);
    let mut another_start = std::collections::HashSet::from([(pid, (0, 0))]);
    let as_a_zombie = (
        read_seen(pid).err(),
        zombie_started(pid),
        first_then_again,
        pass_gets(&mut seen_before),
        pass_gets(&mut another_start),
    );
    let _ = child.wait();
    let reaped = (
        zombie_started(pid),
        pass_gets(&mut seen_before),
        pass_gets(&mut seen_before),
    );
    assert_eq!(
        as_a_zombie,
        (Some(libc::ESRCH), Some(started), (lost, None), None, lost),
        "a zombie was left out before it was seen, or counted again"
    );
    assert_eq!(
        reaped,
        (None, lost, lost),
        "a reaped pid was not taken as lost"
    );
    assert_eq!(
        zombie_started(std::process::id()),
        None,
        "a running process was taken for a zombie"
    );
    assert!(
        listed_now(1, &mut std::collections::HashSet::new()).is_none(),
        "another user's process counted"
    );
    // Any other error proves nothing either.
    assert!(
        listed_as(
            4242,
            Err(libc::EINVAL),
            &mut std::collections::HashSet::new()
        )
        .is_some_and(|(_, found)| found.is_none()),
        "an unexpected error was left out"
    );
}

/// A quiet pass waits before the next; a pass that proves nothing and
/// froze nothing goes on at once until `IDLE_PASSES` such passes in a
/// row, then waits too; a pass that froze something goes on at once.
#[test]
fn a_pass_waits_only_when_it_is_quiet_or_idle_for_long() {
    let found = Seen {
        parent: 1,
        group: 4242,
        started: (1, 2),
        status: 2,
        uid: 501,
    };
    let quiet = Pass::default();
    let unsure = Pass {
        unsure: true,
        ..Pass::default()
    };
    let froze = Pass {
        fresh: vec![(4242, found)],
        ..Pass::default()
    };
    assert!(pause_after(&quiet, 0).is_some());
    assert!(
        pause_after(&unsure, 1).is_none(),
        "a pass that proved nothing waited at once"
    );
    assert!(
        pause_after(&unsure, IDLE_PASSES).is_some(),
        "passes idle for long never waited"
    );
    assert!(pause_after(&froze, 0).is_none());
}

/// The jail's profile lets its processes signal each other: A resumes B
/// and B resumes A (`SIGCONT`), each in a group of its own, and B forks a
/// child every 5 ms while it runs, and nothing of the session outlives the
/// stop. This whole stop passes without the stop again and without the
/// rounds too (measured: their mutants survived it); what proves those are
/// `a_frozen_process_found_running_is_stopped_again` and
/// `what_a_kill_leaves_running_dies_in_the_next_round`.
const RESUMING_PAIR: &str = "import os,signal,sys,time\nr, w = os.pipe()\na = os.fork()\nif a == 0:\n    os.setpgid(0, 0)\n    os.close(w)\n    b = int(os.read(r, 32))\n    while True:\n        try:\n            os.kill(b, signal.SIGCONT)\n        except OSError:\n            os._exit(0)\nb = os.fork()\nif b == 0:\n    os.setpgid(0, 0)\n    while True:\n        try:\n            os.kill(a, signal.SIGCONT)\n        except OSError:\n            pass\n        if os.fork() == 0:\n            os.setpgid(0, 0)\n            os.execv('/bin/sleep', ['sleep', '120'])\n        time.sleep(0.005)\nos.write(w, str(b).encode())\nopen(sys.argv[1], 'w').write(str(os.getsid(0)))\ntime.sleep(120)\n";

fn a_resuming_pair_dies() {
    // The pair's groups are not this test's: the barrier notes a freeze of
    // one (never sends it), and what stops the pair is each process's stop,
    // through the session this test made.
    super::super::super::jail_reaper_gate::note_only_here(true);
    super::a_jailed_program_dies(true, RESUMING_PAIR);
    super::super::super::jail_reaper_gate::note_only_here(false);
}

#[test]
fn a_pair_that_resumes_each_other_dies_with_the_runtime() {
    a_resuming_pair_dies();
}

#[test]
fn a_pair_that_resumes_each_other_dies_on_a_loaded_machine() {
    let _slow = super::slow_passes();
    a_resuming_pair_dies();
}

/// What a round leaves running past its deadline, the next round finds: a
/// loop whose members each move to a group of their own, with a first round
/// that ends after its first pass (a deadline of zero).
#[test]
fn a_loop_that_outlives_a_rounds_deadline_dies_in_the_next_round() {
    let _deadline = hooks::with_hooks(|hooks| hooks.deadline = Some(std::time::Duration::ZERO));
    super::super::super::jail_reaper_gate::note_only_here(true);
    super::a_loop_dies(true, "        os.setpgid(0, 0)\n");
    super::super::super::jail_reaper_gate::note_only_here(false);
}

/// A loop whose every member starts a session of its own (`setsid`) before
/// it forks. The barrier signals only what a test registered, so each
/// member tells this test's harness, through a pipe, its pid (from its
/// parent's session, already registered), then its new session, waiting
/// for the harness's answer after each before going on: the harness
/// registers what the loop it started reports, the code under test never
/// fills the barrier's list. (Its pid first: a stop sent while a member is
/// still in its parent's session may land just after its `setsid`.) Any
/// signal the barrier refused (noted here) must have aimed at a reported
/// member or session, and nothing reported may outlive the stop.
#[test]
fn a_loop_that_starts_a_session_at_each_fork_dies_with_the_runtime() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let report = dir.path().join("report");
    let answer = dir.path().join("answer");
    for fifo in [&report, &answer] {
        let path = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        // SAFETY: mkfifo(2) on a path in this test's own directory.
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    }
    let script = "import os,sys,time\nreport = open(sys.argv[1], 'w', buffering=1)\nanswer = open(sys.argv[2], 'rb', buffering=0)\ndef told(line):\n    report.write(line + '\\n')\n    return answer.read(1) == b'x'\nif os.fork() == 0:\n    while True:\n        if not told('pid %d' % os.getpid()):\n            os._exit(0)\n        os.setsid()\n        if not told('sid %d' % os.getsid(0)):\n            os._exit(0)\n        if os.fork():\n            os._exit(0)\ntime.sleep(120)\n";
    let mark = new_mark();
    let mut runtime = super::jailed_python();
    runtime
        .args(["-I", "-c", script])
        .arg(&report)
        .arg(&answer)
        .env_clear()
        .env(JAIL_MARK_ENV, &mark)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    super::super::super::sandbox_profile::own_session(&mut runtime);
    let mut runtime = super::spawn_watched(&mut runtime);
    let mut guard = super::LoopGuard::new(runtime.id(), &mark);
    // The harness: registers each member's pid, then its session, and
    // answers after each.
    let reported = std::sync::Arc::new(std::sync::Mutex::new(Vec::<(bool, u32)>::new()));
    let ended = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    {
        let reported = reported.clone();
        let ended = ended.clone();
        let (report, answer) = (report.clone(), answer.clone());
        std::thread::spawn(move || {
            use std::io::{BufRead, Write};
            let Ok(lines) = std::fs::File::open(&report) else {
                return;
            };
            let Ok(mut answers) = std::fs::OpenOptions::new().write(true).open(&answer) else {
                return;
            };
            for line in std::io::BufReader::new(lines).lines() {
                let Ok(line) = line else {
                    *ended.lock().unwrap() = "unreadable line".into();
                    return;
                };
                let told = match line.split_once(' ') {
                    Some(("pid", pid)) => pid.parse().ok().map(|pid| (true, pid)),
                    Some(("sid", sid)) => sid.parse().ok().map(|sid| (false, sid)),
                    _ => None,
                };
                let Some((is_pid, id)) = told else {
                    *ended.lock().unwrap() = format!("bad line {line:?}");
                    return;
                };
                if is_pid {
                    super::super::super::jail_reaper_gate::created_process(id);
                } else {
                    super::super::super::jail_reaper_gate::created_session(id);
                }
                reported.lock().unwrap().push((is_pid, id));
                if let Err(error) = answers.write_all(b"x") {
                    *ended.lock().unwrap() = format!("answer: {error}");
                    return;
                }
            }
            *ended.lock().unwrap() = "end of the reports".into();
        });
    }
    for () in until_the_event() {
        if reported.lock().unwrap().len() >= 40 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(reported.lock().unwrap().len() >= 40, "the loop never ran");
    let before = super::super::super::jail_reaper_gate::attempts().len();
    super::super::super::jail_reaper_gate::note_only_here(true);
    remember(runtime.id(), mark);
    super::super::super::kill_process_group(runtime.id());
    let _ = runtime.wait();
    super::super::super::jail_reaper_gate::note_only_here(false);
    let members: Vec<(bool, u32)> = reported.lock().unwrap().clone();
    let pids: Vec<u32> = members
        .iter()
        .filter(|(is_pid, _)| *is_pid)
        .map(|(_, id)| *id)
        .collect();
    let sids: Vec<u32> = members
        .iter()
        .filter(|(is_pid, _)| !*is_pid)
        .map(|(_, id)| *id)
        .collect();
    for sid in &sids {
        guard.session(*sid);
    }
    for pid in &pids {
        guard.process(*pid);
    }
    let reported_pid = |pid: u32| pids.contains(&pid);
    // A member's group, once it has its own session, is its pid.
    let reported_sid = |sid: u32| sid == runtime.id() || sids.contains(&sid) || pids.contains(&sid);
    let stray: Vec<_> = super::super::super::jail_reaper_gate::attempts()
        .into_iter()
        .skip(before)
        .filter(|attempt| !attempt.sent)
        .filter(|attempt| match attempt.target {
            super::super::super::jail_reaper_gate::Target::Process(pid) => !reported_pid(pid),
            super::super::super::jail_reaper_gate::Target::Group(group) => !reported_sid(group),
        })
        .collect();
    let running = || -> Vec<u32> {
        all_pids()
            .into_iter()
            .filter(|pid| {
                // SAFETY: getsid(2) on pids read from the process table.
                let session = unsafe { libc::getsid(*pid as libc::pid_t) } as u32;
                pids.contains(pid) || sids.contains(&session) || pids.contains(&session)
            })
            .filter(|pid| seen(*pid).is_some_and(|found| found.status != SZOMB))
            .collect()
    };
    let mut left = running();
    for () in until_the_event() {
        if left.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
        left = running();
    }
    let stray_state: Vec<_> = stray
        .iter()
        .filter_map(|attempt| match attempt.target {
            super::super::super::jail_reaper_gate::Target::Process(pid) => Some(pid),
            super::super::super::jail_reaper_gate::Target::Group(_) => None,
        })
        .map(|pid| {
            // SAFETY: getsid(2) only reads.
            let session = unsafe { libc::getsid(pid as libc::pid_t) };
            (
                pid,
                seen(pid).map(|found| (found.status, found.parent, found.group)),
                session,
            )
        })
        .collect();
    drop(guard);
    assert!(
        stray.is_empty(),
        "the sweep aimed outside the reported sessions: {stray:?}; {} reported, the last {:?}; the harness: {:?}; the stray as read: {stray_state:?}",
        members.len(),
        members.iter().rev().take(3).collect::<Vec<_>>(),
        ended.lock().unwrap()
    );
    assert!(
        left.is_empty(),
        "the session-starting loop survived: {left:?}"
    );
}

/// The kernel entry is read where its fields were measured: this process's
/// own entry holds its pid, its start time and a running state.
#[test]
fn a_kernel_entry_is_read_where_it_was_measured() {
    let me = std::process::id();
    let entry = kernel_entry(me).unwrap();
    let pid = i32::from_ne_bytes(entry[KINFO_PID..KINFO_PID + 4].try_into().unwrap());
    assert_eq!(pid as u32, me);
    assert_eq!(entry_started(&entry), Some(seen(me).unwrap().started));
    // SRUN: this process is running while it reads its own entry.
    assert_eq!(entry[KINFO_STAT], 2);
}

/// An orphan of the jail this test starts and does not register with the
/// barrier: each signal to it is noted, none sent. Returns its runtime, its
/// pid and its session.
fn an_unregistered_orphan() -> (super::Watched, u32, u32) {
    let pid_file = tempfile::NamedTempFile::new().unwrap();
    let mut runtime = super::jailed_python();
    runtime
        .args(["-I", "-c", super::DOUBLE_FORK])
        .arg(pid_file.path())
        .arg("/bin/sleep")
        .env_clear()
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    super::super::super::sandbox_profile::own_session(&mut runtime);
    let mut runtime = super::spawn_watched(&mut runtime);
    // Watched, never registered: the barrier still refuses a signal to it,
    // and the harness ends it whatever fails (audit 12, R12-1).
    runtime.session();
    let (mut orphan, mut sid) = (0u32, 0u32);
    for () in until_the_event() {
        let text = std::fs::read_to_string(pid_file.path()).unwrap_or_default();
        let mut parts = text.split_whitespace().map(str::parse::<u32>);
        if let (Some(Ok(pid)), Some(Ok(session))) = (parts.next(), parts.next()) {
            (orphan, sid) = (pid, session);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    if orphan > 0 {
        runtime.guard().watch_session(sid);
        runtime.guard().watch_process(orphan);
    }
    assert!(orphan > 0, "the orphan never started");
    for () in until_the_event() {
        if parent_of(orphan) == Some(1) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    // An orphan of launchd, or the test would go on with a process its
    // parent still holds, and a "the orphan dies" could pass by the
    // descendants' way (audit 11, R11-2).
    assert_eq!(parent_of(orphan), Some(1), "not an orphan");
    (runtime, orphan, sid)
}

/// The harness reaps the orphan it started, by its own pid, still that
/// process; whether it was running.
fn reap_the_orphan(orphan: u32) -> bool {
    let started = seen(orphan).filter(|found| found.status != SZOMB);
    if let Some(found) = started {
        if same_process(orphan, found.started) {
            // SAFETY: kill(2) on the orphan this test started, read alive
            // just before.
            unsafe {
                libc::kill(orphan as libc::pid_t, libc::SIGKILL);
            }
        }
    }
    started.is_some()
}

/// What the rounds leave running is the sweep's failure, never a success:
/// an orphan of the jail this test starts and does not register, so the
/// barrier notes each signal to it and sends none, keeps running through
/// every round, and the sweep returns it. Every signal the barrier refused
/// aimed at that orphan (its pid or its session's group), nothing else.
#[test]
fn what_the_rounds_leave_running_is_a_failure_of_the_sweep() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mark = new_mark();
    let (mut runtime, orphan, sid) = an_unregistered_orphan();
    let before = super::super::super::jail_reaper_gate::attempts().len();
    let swept = {
        let _deadline = hooks::with_hooks(|hooks| {
            hooks.deadline = Some(std::time::Duration::from_millis(200));
            hooks.mop_up_deadline = Some(std::time::Duration::from_millis(200));
        });
        super::super::super::jail_reaper_gate::note_only_here(true);
        let swept = reap_jailed_orphans(&mark);
        super::super::super::jail_reaper_gate::note_only_here(false);
        swept
    };
    let stray: Vec<_> = super::super::super::jail_reaper_gate::attempts()
        .into_iter()
        .skip(before)
        .filter(|attempt| !attempt.sent)
        .filter(|attempt| match attempt.target {
            super::super::super::jail_reaper_gate::Target::Process(pid) => pid != orphan,
            super::super::super::jail_reaper_gate::Target::Group(group) => {
                group != orphan && group != sid
            }
        })
        .collect();
    let alive = reap_the_orphan(orphan);
    let _ = runtime.kill();
    let _ = runtime.wait();
    assert!(alive, "the unregistered orphan did not keep running");
    assert!(
        matches!(&swept, Err(left) if left.contains(&orphan)),
        "the sweep did not return what it left running: {swept:?}"
    );
    assert!(stray.is_empty(), "the sweep aimed elsewhere: {stray:?}");
}

/// A failed sweep keeps its mark and what it left (by pid and start time),
/// and the next jailed spawn (`new_mark`) sweeps it again: once the harness
/// registers the orphan it started, that sweep stops it, and the mark,
/// swept clean, is forgotten. The kept file is this test's own.
#[test]
fn a_failed_sweep_keeps_its_mark_and_the_next_spawn_sweeps_it_again() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let kept = tempfile::tempdir().unwrap();
    let file = kept.path().join(KEPT_MARKS_FILE);
    let mark = new_mark();
    let (mut runtime, orphan, sid) = an_unregistered_orphan();
    crate::hermes_jail_notice::dismiss_hermes_jail_survivor_notice();
    let swept = {
        let _hooks = hooks::with_hooks(|hooks| {
            hooks.deadline = Some(std::time::Duration::from_millis(200));
            hooks.mop_up_deadline = Some(std::time::Duration::from_millis(200));
            hooks.kept_dir = Some(kept.path().to_path_buf());
        });
        super::super::super::jail_reaper_gate::note_only_here(true);
        let swept = reap_jailed_orphans(&mark);
        super::super::super::jail_reaper_gate::note_only_here(false);
        swept
    };
    let kept_then = read_kept(&file).unwrap_or_default();
    let told = crate::hermes_jail_notice::hermes_jail_survivor_notice();
    // The harness registers what it started: a sweep may now stop it.
    let mut guard = super::LoopGuard::new(sid, &mark);
    guard.process(orphan);
    // `new_mark` sweeps the kept marks on a thread of its own, waited for a
    // bounded time; the test waits for it to end, and reads what that
    // thread signalled from its own barrier (`kept::rescan_seen`).
    kept::rescan_seen::ATTEMPTS.lock().unwrap().clear();
    kept::rescan_seen::PANICKED.store(false, std::sync::atomic::Ordering::SeqCst);
    let spawn_waited = {
        let _hooks = hooks::with_hooks(|hooks| hooks.kept_dir = Some(kept.path().to_path_buf()));
        let started = std::time::Instant::now();
        let _ = new_mark();
        started.elapsed()
    };
    eprintln!("a jailed spawn waited {spawn_waited:?} for the kept marks");
    let mut gone = false;
    let mut kept_now = kept_then.clone();
    for () in until_the_event() {
        gone = seen(orphan).is_none_or(|found| found.status == SZOMB);
        kept_now = read_kept(&file).unwrap_or_default();
        if gone && kept_now.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    reap_the_orphan(orphan);
    let _ = runtime.kill();
    let _ = runtime.wait();
    drop(guard);
    assert!(swept.is_err(), "the first sweep did not fail: {swept:?}");
    assert!(
        kept_then.iter().any(|entry| entry.mark == mark
            && entry.left.iter().any(|(pid, _)| *pid == orphan)
            && entry.marker.as_deref()
                == Some(super::super::super::sandbox_profile::jail_marker_service().as_str())),
        "the failed sweep's mark was not kept with this installation's marker: {kept_then:?}"
    );
    for () in until_the_event() {
        if !RESCANNING.load(std::sync::atomic::Ordering::SeqCst) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(
        !RESCANNING.load(std::sync::atomic::Ordering::SeqCst),
        "the sweep again never ended"
    );
    let refused: Vec<_> = kept::rescan_seen::ATTEMPTS
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, sent)| !sent)
        .cloned()
        .collect();
    assert!(
        !kept::rescan_seen::PANICKED.load(std::sync::atomic::Ordering::SeqCst),
        "the sweep again's thread panicked"
    );
    assert!(
        refused.is_empty(),
        "the sweep again's thread aimed elsewhere: {refused:?}"
    );
    assert!(told, "the person was not told of the failed sweep");
    assert!(
        spawn_waited < RESCAN_WAIT + std::time::Duration::from_millis(300),
        "a jailed spawn waited {spawn_waited:?} for the kept marks"
    );
    assert!(gone, "the next spawn's sweep left the kept orphan running");
    assert!(
        kept_now.is_empty(),
        "a mark swept clean was kept: {kept_now:?}"
    );
}

/// The last look proves the jail quiet, or the sweep fails: a look that met
/// a process gone before it could be read looks again, and the last one
/// that still proves nothing is a failure, as is anything seen running.
#[test]
fn the_last_look_proves_the_jail_quiet_or_fails() {
    assert_eq!(after_looking(vec![], false, true), Looked::Clear);
    assert_eq!(after_looking(vec![], true, true), Looked::Again);
    assert_eq!(
        after_looking(vec![], true, false),
        Looked::Left(vec![]),
        "a last look that proved nothing passed"
    );
    assert_eq!(after_looking(vec![7], false, true), Looked::Left(vec![7]));
}

/// A and B resume each other in tight loops (`SIGCONT`), each in a group
/// of its own: a pass that stops one finds the other running. It dies with
/// the runtime. Like every whole stop of a loop here, this test passes
/// without the stop again too (the pair dies at the kill): what proves
/// that a resumed process is stopped again are the tests on its pass
/// (`a_frozen_process_found_running_is_stopped_again`).
const SYMMETRIC_PAIR: &str = "import os,signal,sys,time\nr, w = os.pipe()\na = os.fork()\nif a == 0:\n    os.setpgid(0, 0)\n    os.close(w)\n    b = int(os.read(r, 32))\n    while True:\n        try:\n            os.kill(b, signal.SIGCONT)\n        except OSError:\n            os._exit(0)\nb = os.fork()\nif b == 0:\n    os.setpgid(0, 0)\n    while True:\n        try:\n            os.kill(a, signal.SIGCONT)\n        except OSError:\n            os._exit(0)\nos.write(w, str(b).encode())\nopen(sys.argv[1], 'w').write(str(os.getsid(0)))\ntime.sleep(120)\n";

fn a_symmetric_pair_dies() {
    super::super::super::jail_reaper_gate::note_only_here(true);
    super::a_jailed_program_dies(true, SYMMETRIC_PAIR);
    super::super::super::jail_reaper_gate::note_only_here(false);
}

#[test]
fn a_symmetric_pair_dies_with_the_runtime() {
    a_symmetric_pair_dies();
}

#[test]
fn a_symmetric_pair_dies_on_a_loaded_machine() {
    let _slow = super::slow_passes();
    a_symmetric_pair_dies();
}

/// A frozen process read running again (a peer of the jail resumed it) is
/// stopped again, and the pass proves nothing; one read stopped is left as
/// it is. Read on a made-up table of a real process; nothing is signalled
/// (`stop_now` only records).
#[test]
fn a_frozen_process_found_running_is_stopped_again() {
    let mut sleeper = super::spawn_watched(
        std::process::Command::new("/bin/sleep")
            .arg("30")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null()),
    );
    let pid = sleeper.id();
    let running = seen(pid).unwrap();
    let stopped = Seen {
        status: SSTOP,
        ..running
    };
    let belt = Belt::for_this_app(Some((0, 0)));
    let spared = Default::default();
    let frozen = std::collections::HashSet::from([(pid, running.started)]);
    let (frozen_pids, frozen_groups) = Default::default();
    let read = |found: Seen| {
        let mut stopped_again = Vec::new();
        let pass = read_pass(
            listed(&[(pid, found)]),
            &Linked {
                own: std::process::id(),
                belt: &belt,
                spared: &spared,
                initial: &[],
                frozen: &frozen,
                frozen_pids: &frozen_pids,
                frozen_groups: &frozen_groups,
            },
            &mut HashMap::new(),
            &mut |_, _| (false, true),
            &mut |pid, _| stopped_again.push(pid),
        );
        (stopped_again, pass.is_quiet())
    };
    let (resumed, still) = (read(running), read(stopped));
    let _ = sleeper.kill();
    let _ = sleeper.wait();
    assert_eq!(
        resumed,
        (vec![pid], false),
        "a resumed frozen process was left running"
    );
    assert_eq!(
        still,
        (vec![], true),
        "a frozen process still stopped was stopped again"
    );
}

/// What runs after a round's kill (here an orphan of the jail started from
/// the hook that follows the first kill, as a peer resumed during it would
/// fork) is found by the next round, and dies.
#[test]
fn what_a_kill_leaves_running_dies_in_the_next_round() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let sweeping = new_mark();
    let (first, first_orphan, _, first_guard) =
        super::runtime_with_an_orphan(&super::jail_like(), "/bin/sleep");
    let late = std::rc::Rc::new(std::cell::RefCell::new(None));
    let started = late.clone();
    let swept = {
        let _hooks = hooks::with_hooks(|hooks| {
            hooks.after_a_round = Some(Box::new(move |round| {
                if round == 0 && started.borrow().is_none() {
                    *started.borrow_mut() = Some(super::runtime_with_an_orphan(
                        &super::jail_like(),
                        "/bin/sleep",
                    ));
                }
            }));
        });
        reap_jailed_orphans(&sweeping)
    };
    let gone = |pid: u32| {
        until_the_event().any(|_| {
            let dead = seen(pid).is_none_or(|found| found.status == SZOMB);
            if !dead {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            dead
        })
    };
    let first_gone = gone(first_orphan);
    let late = late.borrow_mut().take();
    let late_gone = late.as_ref().map(|(_, orphan, _, _)| gone(*orphan));
    for (mut runtime, _, _, guard) in [
        Some((first, first_orphan, String::new(), first_guard)),
        late,
    ]
    .into_iter()
    .flatten()
    {
        let _ = runtime.kill();
        let _ = runtime.wait();
        drop(guard);
    }
    assert!(first_gone, "the first orphan outlived the sweep: {swept:?}");
    assert_eq!(
        late_gone,
        Some(true),
        "what ran after the first kill outlived the sweep: {swept:?}"
    );
}

/// A round that froze nothing ends the sweep only if it ended quiet; one
/// its deadline ended without a quiet pass proves nothing, and the next
/// round looks again; a round that froze something kills it.
#[test]
fn a_round_that_froze_nothing_ends_the_sweep_only_when_quiet() {
    assert_eq!(after_round(false, true), AfterRound::Done);
    assert_eq!(
        after_round(false, false),
        AfterRound::LookAgain,
        "a round its deadline cut ended the sweep"
    );
    assert_eq!(after_round(true, true), AfterRound::Kill);
    assert_eq!(after_round(true, false), AfterRound::Kill);
}

/// A kept mark as this test writes it.
fn kept_entry(mark: String, marker: Option<String>, fails: u32, next: u64) -> KeptMark {
    KeptMark {
        mark,
        left: Vec::new(),
        marker,
        fails,
        next,
    }
}

/// The file is shared by the installed app and every development build,
/// whose jail's marker differs: a mark another installation kept is left
/// as it is, never swept by this one (which cannot see its survivors) and
/// never forgotten, not even by the sweep at the app's start.
#[test]
fn another_installations_kept_mark_is_left_as_it_is() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let kept = tempfile::tempdir().unwrap();
    let file = kept.path().join(KEPT_MARKS_FILE);
    let theirs = vec![kept_entry(
        new_mark(),
        Some("xyz.carpediem.subrosa.jail.another".into()),
        0,
        0,
    )];
    write_kept(&file, &theirs);
    sweep_kept_marks_at(&file, now_secs(), true);
    assert_eq!(
        read_kept(&file).unwrap_or_default(),
        theirs,
        "another installation's kept mark was swept or forgotten"
    );
}

/// A mark kept before the marker was recorded (none) may be another
/// installation's, whose survivors this one cannot see: it is forgotten
/// only once every process it left is gone (read, never signalled). One
/// whose process still runs, outside this jail, is kept as it is, without
/// a marker, and waits for its next sweep; the process is left alone.
#[test]
fn a_kept_mark_without_a_marker_is_forgotten_only_once_its_processes_are_gone() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let kept = tempfile::tempdir().unwrap();
    let file = kept.path().join(KEPT_MARKS_FILE);
    let gone = {
        let mut child = super::spawn_watched(std::process::Command::new("/bin/sleep").arg("0"));
        let pid = child.id();
        let started = seen(pid).map(|found| found.started).unwrap_or((1, 1));
        let _ = child.wait();
        (pid, started)
    };
    let mut outside = super::spawn_watched(
        std::process::Command::new("/bin/sleep")
            .arg("30")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null()),
    );
    let running = (outside.id(), seen(outside.id()).unwrap().started);
    let mut all_gone = kept_entry(new_mark(), None, 0, 0);
    all_gone.left = vec![gone];
    let mut one_running = kept_entry(new_mark(), None, 0, 0);
    one_running.left = vec![running];
    write_kept(&file, &[all_gone.clone(), one_running.clone()]);
    let now = now_secs();
    sweep_kept_marks_at(&file, now, false);
    let after = read_kept(&file).unwrap_or_default();
    let still_running = outside.try_wait().unwrap().is_none();
    let _ = outside.kill();
    let _ = outside.wait();
    assert!(
        !after.iter().any(|entry| entry.mark == all_gone.mark),
        "a mark whose processes are all gone was kept: {after:?}"
    );
    let kept_one = after
        .iter()
        .find(|entry| entry.mark == one_running.mark)
        .expect("a mark whose process still runs was forgotten");
    assert_eq!(
        kept_one.marker, None,
        "a mark seen under no jail of this one took its marker"
    );
    assert_eq!(kept_one.left, vec![running]);
    assert_eq!((kept_one.fails, kept_one.next), (1, now + backoff(1)));
    assert!(still_running, "the process outside the jail was signalled");
}

/// The wait between two sweeps again of a mark that keeps failing doubles
/// from a minute, and stops at thirty: a mark is never given up.
#[test]
fn a_failing_mark_waits_thirty_minutes_at_most() {
    assert_eq!(backoff(1), 60);
    assert_eq!(backoff(2), 120);
    assert_eq!(backoff(5), 960);
    assert_eq!(backoff(6), 30 * 60, "the wait is not capped");
    assert_eq!(backoff(1000), 30 * 60, "the wait is not capped");
}

/// A kept mark not due is left as it is by an ordinary sweep, but swept by
/// the run's first (the app's start). One that fails again, even past
/// `KEPT_TRIES` failures, is kept and waits the capped time; it is never
/// given up. Kept without a marker, it takes this installation's once one
/// of its processes is seen under this jail. The failure is an orphan of
/// the jail the barrier holds back (noted, never sent).
#[test]
fn a_kept_mark_that_keeps_failing_is_never_given_up() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let kept = tempfile::tempdir().unwrap();
    let file = kept.path().join(KEPT_MARKS_FILE);
    let marker = super::super::super::sandbox_profile::jail_marker_service();
    let failing_mark = new_mark();
    let (mut runtime, orphan, _) = an_unregistered_orphan();
    let orphan_started = seen(orphan).unwrap().started;
    // A mark born over a second after the orphan: its floor (birth less a
    // second) leaves the orphan out of its sweeps, which then end clean.
    std::thread::sleep(std::time::Duration::from_millis(1200));
    let now = now_secs();
    let later = kept_entry(new_mark(), Some(marker.clone()), 1, now + 3600);
    write_kept(
        &file,
        &[
            later.clone(),
            KeptMark {
                left: vec![(orphan, orphan_started)],
                ..kept_entry(failing_mark.clone(), None, KEPT_TRIES + 2, 0)
            },
        ],
    );
    let after = |all: bool| {
        let _hooks = hooks::with_hooks(|hooks| {
            hooks.deadline = Some(std::time::Duration::from_millis(200));
            hooks.mop_up_deadline = Some(std::time::Duration::from_millis(200));
        });
        super::super::super::jail_reaper_gate::note_only_here(true);
        sweep_kept_marks_at(&file, now, all);
        super::super::super::jail_reaper_gate::note_only_here(false);
        read_kept(&file).unwrap_or_default()
    };
    let failing = |kept: &[KeptMark]| {
        kept.iter()
            .find(|entry| entry.mark == failing_mark)
            .cloned()
    };
    let once = after(false);
    let first = failing(&once);
    // Not due again; the app's start sweeps it all the same.
    let twice = after(true);
    let second = failing(&twice);
    reap_the_orphan(orphan);
    let _ = runtime.kill();
    let _ = runtime.wait();
    assert!(once.contains(&later), "a mark not due was swept: {once:?}");
    let first = first.expect("a mark that failed again was forgotten");
    assert_eq!(first.fails, KEPT_TRIES + 3);
    assert_eq!(
        first.marker.as_deref(),
        Some(marker.as_str()),
        "a claimed mark was not kept with this marker"
    );
    assert_eq!(
        first.next,
        now + KEPT_BACKOFF_CAP_SECS,
        "a failing mark does not wait the capped time"
    );
    assert!(
        !twice.iter().any(|entry| entry.mark == later.mark),
        "the sweep at the app's start left a mark not due: {twice:?}"
    );
    let second = second.expect("a mark that failed again was forgotten");
    assert_eq!(
        second.fails,
        KEPT_TRIES + 4,
        "the sweep at the app's start skipped a failing mark"
    );
}

/// A jailed spawn waits for the kept marks' sweep a bounded time only: the
/// sweep goes on on its own thread.
#[test]
fn a_spawn_waits_for_the_kept_marks_a_bounded_time() {
    let started = std::time::Instant::now();
    let ended = within(std::time::Duration::from_millis(100), || {
        std::thread::sleep(std::time::Duration::from_secs(2));
    });
    assert!(!ended);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(1),
        "the wait was not bounded: {:?}",
        started.elapsed()
    );
}

/// A kept marks' file that cannot be read as such is told, set apart
/// (`.corrupt-<time>`) and the person told; a new file starts.
#[test]
fn a_corrupt_kept_marks_file_is_set_apart_and_a_new_one_starts() {
    let kept = tempfile::tempdir().unwrap();
    let file = kept.path().join(KEPT_MARKS_FILE);
    std::fs::write(&file, b"{ not a list").unwrap();
    crate::hermes_jail_notice::dismiss_hermes_jail_survivor_notice();
    let read = read_kept(&file);
    let told = crate::hermes_jail_notice::hermes_jail_survivor_notice();
    let apart: Vec<_> = std::fs::read_dir(kept.path())
        .unwrap()
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_name().to_string_lossy().contains(".corrupt-"))
        .collect();
    assert_eq!(
        read,
        Some(Vec::new()),
        "a corrupt file did not start a new one"
    );
    assert!(!file.exists(), "the corrupt file was left in place");
    assert_eq!(apart.len(), 1, "the corrupt file was not set apart");
    assert!(told, "the person was not told");
}

/// Waits for the sweep again's thread to end; it must.
fn the_sweep_again_ends() {
    for () in until_the_event() {
        if !RESCANNING.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    panic!("the sweep again never ended");
}

/// A sweep again whose thread panics lets the next one run: the flag that
/// keeps it one at a time is reset however the thread ends, and the panic
/// is told. The first sweep again panics before reading the file (a
/// simulated panic), the second sweeps a mark whose processes are gone.
#[test]
fn a_sweep_again_that_panics_lets_the_next_one_run() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let kept = tempfile::tempdir().unwrap();
    let file = kept.path().join(KEPT_MARKS_FILE);
    write_kept(&file, &[kept_entry(new_mark(), None, 0, 0)]);
    kept::rescan_seen::PANICKED.store(false, std::sync::atomic::Ordering::SeqCst);
    kept::rescan_seen::PANIC_FIRST.store(true, std::sync::atomic::Ordering::SeqCst);
    let again = || {
        let _hooks = hooks::with_hooks(|hooks| hooks.kept_dir = Some(kept.path().to_path_buf()));
        rescan_kept_marks(std::time::Duration::ZERO);
        the_sweep_again_ends();
        read_kept(&file).unwrap_or_default()
    };
    let after_the_panic = again();
    let panicked = kept::rescan_seen::PANICKED.load(std::sync::atomic::Ordering::SeqCst);
    let after_the_next = again();
    assert!(panicked, "the simulated panic did not happen");
    assert_eq!(after_the_panic.len(), 1);
    assert!(
        after_the_next.is_empty(),
        "no sweep again ran after one panicked: {after_the_next:?}"
    );
}

/// The installed app and a development build share the kept marks' file:
/// each read-modify-write holds a lock beside it. While another holds it,
/// a failed sweep's mark is not written; it waits, and goes in with the
/// next write, never lost.
#[test]
fn a_mark_kept_while_the_file_is_held_waits_and_is_not_lost() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let kept = tempfile::tempdir().unwrap();
    let file = kept.path().join(KEPT_MARKS_FILE);
    let _hooks = hooks::with_hooks(|hooks| hooks.kept_dir = Some(kept.path().to_path_buf()));
    let held = kept_lock(&file).expect("the lock");
    keep_failed("jail-held-a", &[]);
    let during = read_kept(&file).unwrap_or_default();
    drop(held);
    keep_failed("jail-held-b", &[]);
    let after = read_kept(&file).unwrap_or_default();
    assert!(
        during.is_empty(),
        "a mark was written while the file was held: {during:?}"
    );
    for mark in ["jail-held-a", "jail-held-b"] {
        assert!(
            after.iter().any(|entry| entry.mark == mark),
            "{mark} was lost: {after:?}"
        );
    }
}

/// A mark kept before the marker was recorded whose recorded process is
/// gone may have left children under this jail: it is swept all the same.
/// The child (an orphan of the jail the barrier holds back at first) is
/// returned as a survivor and merged into the mark, which takes this
/// installation's marker; once the harness lets it go, the next sweep kills
/// it, and only then is the mark forgotten.
#[test]
fn a_kept_mark_without_a_marker_is_swept_for_what_its_gone_processes_left() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let kept = tempfile::tempdir().unwrap();
    let file = kept.path().join(KEPT_MARKS_FILE);
    let mark = new_mark();
    let (mut runtime, orphan, sid) = an_unregistered_orphan();
    let orphan_started = seen(orphan).unwrap().started;
    let gone = {
        let mut child = super::spawn_watched(std::process::Command::new("/bin/sleep").arg("0"));
        let pid = child.id();
        let _ = child.wait();
        (pid, (1, 1))
    };
    let mut entry = kept_entry(mark.clone(), None, 0, 0);
    entry.left = vec![gone];
    write_kept(&file, &[entry]);
    let now = now_secs();
    let first = {
        let _hooks = hooks::with_hooks(|hooks| {
            hooks.deadline = Some(std::time::Duration::from_millis(200));
            hooks.mop_up_deadline = Some(std::time::Duration::from_millis(200));
        });
        super::super::super::jail_reaper_gate::note_only_here(true);
        sweep_kept_marks_at(&file, now, false);
        super::super::super::jail_reaper_gate::note_only_here(false);
        read_kept(&file).unwrap_or_default()
    };
    let mut guard = super::LoopGuard::new(sid, &mark);
    guard.process(orphan);
    let next = first.first().map_or(now, |entry| entry.next);
    sweep_kept_marks_at(&file, next, false);
    let second = read_kept(&file).unwrap_or_default();
    reap_the_orphan(orphan);
    let _ = runtime.kill();
    let _ = runtime.wait();
    drop(guard);
    let kept_once = first
        .iter()
        .find(|entry| entry.mark == mark)
        .expect("a mark whose gone process left a child running was forgotten");
    assert!(
        kept_once.left.contains(&(orphan, orphan_started)),
        "the sweep's survivor was not merged into the mark: {kept_once:?}"
    );
    assert_eq!(
        kept_once.marker.as_deref(),
        Some(super::super::super::sandbox_profile::jail_marker_service().as_str())
    );
    assert!(second.is_empty(), "the mark outlived its child: {second:?}");
}

/// The kept marks' file is named after the stem the jail's profile refuses.
#[test]
fn the_kept_marks_carry_the_name_the_jail_is_refused() {
    let stem = super::super::super::sandbox_profile::KEPT_MARKS_STEM;
    assert!(KEPT_MARKS_FILE.starts_with(&format!("{stem}.")));
}

/// A lock held elsewhere (here by this test) never keeps a kept mark's
/// survivor alive: the sweep again reads the file without the lock and
/// kills it; only the write waits, in memory, and the next pass that gets
/// the lock forgets the mark.
#[test]
fn a_lock_held_elsewhere_never_keeps_a_survivor_alive() {
    let _turn = super::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let kept = tempfile::tempdir().unwrap();
    let file = kept.path().join(KEPT_MARKS_FILE);
    let mark = new_mark();
    let (mut runtime, orphan, sid) = an_unregistered_orphan();
    let mut guard = super::LoopGuard::new(sid, &mark);
    guard.process(orphan);
    let marker = super::super::super::sandbox_profile::jail_marker_service();
    let mut entry = kept_entry(mark.clone(), Some(marker), 0, 0);
    entry.left = vec![(orphan, seen(orphan).unwrap().started)];
    write_kept(&file, &[entry]);
    let held = kept_lock(&file).expect("the lock");
    sweep_kept_marks_at(&file, now_secs(), false);
    let mut gone = false;
    for () in until_the_event() {
        if seen(orphan).is_none_or(|found| found.status == SZOMB) {
            gone = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let while_held = read_kept(&file).unwrap_or_default();
    drop(held);
    sweep_kept_marks_at(&file, now_secs(), false);
    let after = read_kept(&file).unwrap_or_default();
    reap_the_orphan(orphan);
    let _ = runtime.kill();
    let _ = runtime.wait();
    drop(guard);
    assert!(gone, "a lock held elsewhere kept the survivor alive");
    assert_eq!(while_held.len(), 1, "the file was written without the lock");
    assert!(
        after.is_empty(),
        "the mark swept clean was not forgotten: {after:?}"
    );
}

/// The harness's guard ends a pid only while it is the process handed in,
/// by its start (audit 13, R13-1): a live pid handed in with a start that
/// is not its own (as a pid given to another process since) is spared;
/// with its own, ended.
#[test]
fn the_guard_spares_a_reused_pid_and_ends_the_same() {
    let sleeper = super::spawn_watched(
        std::process::Command::new("/bin/sleep")
            .arg("30")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null()),
    );
    let pid = sleeper.id();
    let started = seen(pid).unwrap().started;
    let another = (started.0.saturating_sub(10), started.1);
    let mut guard = super::LoopGuard::watching();
    guard.watch_process_started(pid, Some(another));
    drop(guard);
    let spared = !super::ends_while_watched(pid);
    let mut guard = super::LoopGuard::watching();
    guard.watch_process_started(pid, Some(started));
    drop(guard);
    let ended = until_the_event().any(|()| {
        let gone = seen(pid).is_none_or(|found| found.status == SZOMB);
        if !gone {
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        gone
    });
    drop(sleeper);
    assert!(
        spared,
        "the guard ended a pid that was not the process handed in"
    );
    assert!(ended, "the guard left the process handed in running");
}

/// A session is ended only while its number still leads the session
/// handed in (audit 13, R13-2): a number that now leads another process
/// (as simulated by a leader's start that is not its own) is left alone;
/// with its leader's own start, the session is ended.
#[test]
fn the_guard_leaves_a_session_led_by_another_alone() {
    let mut sleep = std::process::Command::new("/bin/sleep");
    sleep
        .arg("30")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    super::super::super::sandbox_profile::own_session(&mut sleep);
    let leader = super::spawn_watched(&mut sleep);
    let pid = leader.id();
    let started = seen(pid).unwrap().started;
    let another = (started.0.saturating_sub(10), started.1);
    let mut guard = super::LoopGuard::watching();
    guard.watch_session_led(pid, Some(another));
    drop(guard);
    let spared = !super::ends_while_watched(pid);
    let mut guard = super::LoopGuard::watching();
    guard.watch_session_led(pid, Some(started));
    drop(guard);
    let ended = until_the_event().any(|()| {
        let gone = seen(pid).is_none_or(|found| found.status == SZOMB);
        if !gone {
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        gone
    });
    drop(leader);
    assert!(
        spared,
        "the guard ended a session its number no longer leads"
    );
    assert!(ended, "the guard left the session handed in running");
}
