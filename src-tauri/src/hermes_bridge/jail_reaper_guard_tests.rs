//! The reaper's tests of what may be signalled and of when a pass proves
//! nothing (ADR-0140, addendum 2026-11-09), apart from
//! `jail_reaper_tests.rs` so each file stays under the size ceiling. Every
//! signal goes through the test barrier (`jail_reaper_gate.rs`), never
//! mutated.

use super::*;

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
        super::super::super::sandbox_profile::own_session(&mut sleeper);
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
    super::super::super::sandbox_profile::own_session(&mut outside);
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
    super::super::super::sandbox_profile::own_session(&mut leader);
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
    let mut other = other.spawn().unwrap();
    let mut guard = LoopGuard::new(other.id(), &its_mark);
    for _ in 0..100 {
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
    reap_jailed_orphans(&sweeping);
    // The orphan dies by its own pid (reaped by launchd a moment later).
    let mut orphan_gone = false;
    for _ in 0..40 {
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
    let mut child = std::process::Command::new("/bin/sleep")
        .arg("0.3")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let pid = child.id();
    let started = seen(pid).unwrap().started;
    for _ in 0..200 {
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
