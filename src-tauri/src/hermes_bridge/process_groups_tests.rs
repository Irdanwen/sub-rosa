//! The closed list of the groups the app started (lot X1, third pass): a
//! stop reaches only a group `spawn_held` wrote, its leader still the one
//! written, and the group leaves the list at its end.
//!
//! What could go wrong is tried without sending a signal where the target
//! is not the test's own: the terminal's group, an orphan's grandparent, an
//! ancestor that changes its group, a chain past the walk's bound are each
//! asked of [`decide`], which sends nothing. Only groups a test started are
//! ever signalled, and each is ended by its exact pid however the test
//! ends.

use std::io::BufRead as _;
use std::os::unix::process::CommandExt as _;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::super::*;
use super::{copy_of, lead_own_group, role};

/// The full name of a test of this module, for its copies.
fn named(test: &str) -> String {
    format!("groups_tests::{test}")
}

/// Runs the test `test` in a copy of this binary playing `role` (its own
/// group, no process space of its own: nothing it does sends a signal), and
/// returns what it printed, once it ended well.
fn in_a_copy(test: &str, role: &str, envs: &[(&str, String)]) -> String {
    let mut copy = copy_of(&named(test), role);
    for (key, value) in envs {
        copy.env(key, value);
    }
    let output = copy.output().expect("run the copy");
    let out = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        output.status.success(),
        "the copy ({role}): {:?}\n{out}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    out
}

/// Processes a test started, ended by their exact pids however it ends.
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

fn pid_of(value: u32) -> libc::pid_t {
    libc::pid_t::try_from(value).expect("a pid")
}

/// Whether `pid` is still there (signal 0 sends nothing).
fn alive(pid: libc::pid_t) -> bool {
    // SAFETY: kill(2) with signal 0 only asks whether the pid exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

/// A group of its own, a shell that forked a sleeper and stays: the
/// shell's pid (the group) and the sleeper's.
fn a_group(held: bool) -> (std::process::Child, libc::pid_t) {
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", "/bin/sleep 120 & echo $!; exec /bin/sleep 120"])
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = if held {
        spawn_held(&mut command)
    } else {
        command.spawn()
    }
    .expect("the group");
    let mut line = String::new();
    std::io::BufReader::new(child.stdout.take().expect("its output"))
        .read_line(&mut line)
        .expect("the sleeper's pid");
    (child, line.trim().parse().expect("a pid"))
}

/// A group the app started is stopped whole: its leader and the child it
/// forked (the stop of a runtime's tree, JUN-338). The only signal goes to
/// the group this test started and wrote.
#[test]
fn kill_process_group_reaps_a_forked_child() {
    let (mut leader, forked) = a_group(true);
    let exact = Exact(vec![forked, pid_of(leader.id())]);
    kill_process_group(leader.id());
    let start = Instant::now();
    while alive(forked) || matches!(leader.try_wait(), Ok(None)) {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "a held group outlived its stop"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(exact);
}

/// A group an earlier launch of the app started (its leader not this
/// process's child, so no thread watches its end) is held for its stop
/// alone: the stop takes the leader and the child it forked, by `killpg`
/// (a `kill` of the leader alone would leave the child), then the group
/// leaves the list.
#[test]
fn an_adopted_group_is_stopped_whole_then_let_go() {
    // A leader in a session of its own, with a child, whose parent ends at
    // once: adopted by init, as a runtime whose app crashed.
    let mut outer = Command::new("/usr/bin/perl")
        .args([
            "-MPOSIX",
            "-e",
            "$| = 1; if (fork() == 0) { POSIX::setsid(); my $c = fork(); if ($c == 0) { exec '/bin/sleep', '120' } print \"$$ $c\\n\"; exec '/bin/sleep', '120' } exit 0",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the outer perl");
    let mut line = String::new();
    std::io::BufReader::new(outer.stdout.take().expect("its output"))
        .read_line(&mut line)
        .expect("the leader's and its child's pids");
    let _ = outer.wait();
    let pids: Vec<libc::pid_t> = line
        .split_whitespace()
        .map(|pid| pid.parse().expect("a pid"))
        .collect();
    let (leader, child) = (pids[0], pids[1]);
    let exact = Exact(vec![child, leader]);
    // SAFETY: getpgid only reads.
    assert_eq!(
        unsafe { libc::getpgid(leader) },
        leader,
        "the leader leads its group"
    );
    let value = u32::try_from(leader).expect("a pid");
    assert_eq!(
        decide(value),
        Err(Refused::NotHeld),
        "not held before its record is checked"
    );
    while_adopted(value, || kill_process_group(value));
    let start = Instant::now();
    while alive(child) || alive(leader) {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "an adopted group outlived its stop (leader {}, child {})",
            alive(leader),
            alive(child)
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!groups::held(value), "an adopted group stayed in the list");
    drop(exact);
}

/// A group the app did not start is refused, and lives: a shell this test
/// started by a plain `spawn`, in a group of its own.
#[test]
fn a_group_the_app_did_not_start_is_refused_and_lives() {
    let (mut leader, forked) = a_group(false);
    let exact = Exact(vec![forked, pid_of(leader.id())]);
    assert_eq!(decide(leader.id()), Err(Refused::NotHeld));
    kill_process_group(leader.id());
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        matches!(leader.try_wait(), Ok(None)) && alive(forked),
        "a stop took a group the app never started"
    );
    drop(exact);
    let _ = leader.wait();
}

/// A held group whose leader is no longer the process written (its pid
/// given again, as the stop would find it) is refused, and lives.
#[test]
fn a_group_whose_leader_was_given_again_is_refused_and_lives() {
    let (mut leader, forked) = a_group(true);
    let exact = Exact(vec![forked, pid_of(leader.id())]);
    assert_eq!(decide(leader.id()), Ok(pid_of(leader.id())));
    groups::write_another_start_for_tests(leader.id());
    assert_eq!(decide(leader.id()), Err(Refused::LeaderChanged));
    kill_process_group(leader.id());
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        matches!(leader.try_wait(), Ok(None)) && alive(forked),
        "a stop took a group whose leader was not the one written"
    );
    drop(exact);
    let _ = leader.wait();
}

/// A held group leaves the list at its end, and a stop of its number is
/// refused from then on (its pid may be given again).
#[test]
fn a_held_group_leaves_the_list_at_its_end() {
    let mut leader = spawn_held(
        Command::new("/bin/sleep")
            .arg("1")
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    )
    .expect("the group");
    let exact = Exact(vec![pid_of(leader.id())]);
    assert!(
        groups::held(leader.id()),
        "a group spawn_held started was not written"
    );
    let start = Instant::now();
    // Not reaped here: the leader's end is seen by the list's own watch.
    while groups::held(leader.id()) {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "an ended group stayed in the list"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(decide(leader.id()), Err(Refused::NotHeld));
    drop(exact);
    let _ = leader.wait();
}

/// A leader that ends alone takes its group with it: the child it left
/// running is dead 2 s after it at most, no stop asked (lot X1, B-G).
#[test]
fn a_child_left_by_a_leader_that_ended_alone_dies_with_its_group() {
    let mut leader = spawn_held(
        Command::new("/bin/sh")
            .args(["-c", "/bin/sleep 120 & echo $!"])
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    )
    .expect("the group");
    let mut line = String::new();
    std::io::BufReader::new(leader.stdout.take().expect("its output"))
        .read_line(&mut line)
        .expect("the sleeper's pid");
    let left: libc::pid_t = line.trim().parse().expect("a pid");
    let exact = Exact(vec![left]);
    // The leader's end, seen without reaping it (its owner reaps it).
    // SAFETY: an all-zero `siginfo_t` is a valid value of a plain C struct.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    // SAFETY: waitid(2) on this test's own child, into a struct it owns.
    let waited = unsafe {
        libc::waitid(
            libc::P_PID,
            libc::id_t::try_from(leader.id()).expect("a pid"),
            &mut info,
            libc::WEXITED | libc::WNOWAIT,
        )
    };
    assert_eq!(waited, 0, "the leader's end");
    let ended = Instant::now();
    while alive(left) {
        assert!(
            ended.elapsed() < Duration::from_secs(2),
            "the child a leader left outlived it by 2 s"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(exact);
    let _ = leader.wait();
}

/// A leader its owner reaps at once (a kill, then a wait, as a deadline
/// does) still takes its group: the watch often sees its end only once it
/// was reaped. Five rounds; each child is dead 2 s after at most.
#[test]
fn a_child_left_by_a_leader_its_owner_reaped_at_once_dies_with_its_group() {
    for round in 0..5 {
        let (mut leader, left) = a_group(true);
        let exact = Exact(vec![left]);
        let _ = leader.kill();
        let _ = leader.wait();
        let ended = Instant::now();
        while alive(left) {
            assert!(
                ended.elapsed() < Duration::from_secs(2),
                "round {round}: the child of a reaped leader outlived it by 2 s"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(exact);
    }
}

/// The parent of `pid` as this test reads it, apart from the code tested.
fn parent(pid: libc::pid_t) -> Option<libc::pid_t> {
    super::super::parent_of(pid)
}

/// The real chain is walked to its top, the first process whose parent is
/// init (on macOS, past `login`, root's, between a terminal and its shell:
/// the terminal), and the top's group, the terminal's, is refused, as is
/// every ancestor's, by both guards. Nothing is signalled (lot X1, M-A).
#[test]
fn the_terminals_group_is_refused_up_the_real_chain() {
    let chain = ancestor_chain();
    let (top, top_group) = *chain.last().expect("an ancestor");
    assert!(
        chain.len() < 64,
        "a real chain past the walk's bound: {chain:?}"
    );
    assert_eq!(
        parent(top),
        Some(1),
        "the walk stopped before the first child of init: {chain:?}"
    );
    for (pid, group) in &chain {
        // A group this process cannot see (0: outside its process space,
        // when the suite runs in one) is no group it could name.
        let Ok(value) = u32::try_from(*group) else {
            continue;
        };
        if value == 0 {
            continue;
        }
        assert!(
            decide(value).is_err(),
            "the group of ancestor {pid} would be stopped"
        );
        assert!(
            matches!(second_guard(value), Err(Refused::Ancestor | Refused::Own)),
            "the second guard lets ancestor {pid}'s group {group} through: {chain:?}"
        );
    }
    // SAFETY: getpgrp only reads.
    let own = unsafe { libc::getpgrp() };
    let own = u32::try_from(own).expect("a group");
    assert_eq!(second_guard(own), Err(Refused::Own));
    assert!(decide(u32::try_from(top_group).expect("a group")).is_err());
}

/// What a copy of the tests below says it decided for the group it was
/// asked about.
const TARGET: &str = "SUBROSA_X1_GROUPS_TARGET";
const REPORT: &str = "SUBROSA_X1_GROUPS_REPORT";

/// An orphan, adopted by init once its parent ended, still refuses the
/// group of its grandparent (this test, its launcher's launcher), though
/// its walk no longer finds it: the group was never one the app started.
#[test]
fn an_orphans_grandparents_group_is_refused() {
    const NAME: &str = "an_orphans_grandparents_group_is_refused";
    match role().as_deref() {
        None => {
            let dir = tempfile::tempdir().expect("a folder");
            let report = dir.path().join("report");
            // SAFETY: getpgrp only reads.
            let own = unsafe { libc::getpgrp() };
            in_a_copy(
                NAME,
                "mid",
                &[
                    (TARGET, own.to_string()),
                    (REPORT, report.display().to_string()),
                ],
            );
            let start = Instant::now();
            let said = loop {
                if let Ok(text) = std::fs::read_to_string(&report) {
                    if text.ends_with('\n') {
                        break text;
                    }
                }
                assert!(
                    start.elapsed() < Duration::from_secs(30),
                    "the orphan never said"
                );
                std::thread::sleep(Duration::from_millis(50));
            };
            assert!(said.starts_with("refused"), "the orphan: {said}");
        }
        Some("mid") => {
            lead_own_group();
            let mut orphan = copy_of(&named(NAME), "orphan");
            orphan.stdout(Stdio::null()).stderr(Stdio::null());
            // The orphan's parent ends now, never waiting for it: it is
            // adopted by init, which reaps it.
            #[allow(clippy::zombie_processes)]
            let _orphan = orphan.spawn().expect("the orphan");
            println!("X1-ORPHAN-MID-OK");
        }
        Some("orphan") => {
            lead_own_group();
            let report = std::env::var(REPORT).expect("its report");
            let target: u32 = std::env::var(TARGET)
                .expect("its target")
                .parse()
                .expect("a group");
            // SAFETY: getppid only reads.
            let born_of = unsafe { libc::getppid() };
            let start = Instant::now();
            // SAFETY: as above.
            while unsafe { libc::getppid() } == born_of && start.elapsed() < Duration::from_secs(10)
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            let said = match decide(target) {
                Err(refused) => format!("refused {refused:?} walk={:?}\n", ancestor_groups()),
                Ok(group) => format!("would stop {group}\n"),
            };
            let _ = std::fs::write(report, said);
        }
        Some(other) => panic!("no such part: {other}"),
    }
}

/// An ancestor that changes its group while the walk reads it is refused
/// every time: its parent copy flips between its own group and its
/// parent's, and the leaf asks for its group a thousand times.
#[test]
fn an_ancestor_that_changes_its_group_is_refused() {
    const NAME: &str = "an_ancestor_that_changes_its_group_is_refused";
    match role().as_deref() {
        None => {
            let out = in_a_copy(NAME, "flip", &[]);
            assert!(out.contains("X1-FLIP-REFUSED"), "{out}");
        }
        Some("flip") => {
            lead_own_group();
            // SAFETY: getpid/getppid/getpgid only read.
            let (me, other) = unsafe { (libc::getpid(), libc::getpgid(libc::getppid())) };
            let mut leaf = copy_of(&named(NAME), "leaf")
                .env(TARGET, me.to_string())
                .stdout(Stdio::piped())
                .spawn()
                .expect("the leaf");
            let mut own = true;
            while matches!(leaf.try_wait(), Ok(None)) {
                own = !own;
                // SAFETY: setpgid(2) on this process, between its own group
                // and its parent's, in its own session.
                unsafe {
                    libc::setpgid(0, if own { 0 } else { other });
                }
            }
            // SAFETY: back to a group of its own before it ends.
            unsafe {
                libc::setpgid(0, 0);
            }
            let mut out = String::new();
            std::io::Read::read_to_string(&mut leaf.stdout.take().expect("its output"), &mut out)
                .expect("the leaf's output");
            print!("{out}");
        }
        Some("leaf") => {
            lead_own_group();
            let target: u32 = std::env::var(TARGET)
                .expect("its target")
                .parse()
                .expect("a group");
            let accepted = (0..1000).filter(|_| decide(target).is_ok()).count();
            assert_eq!(
                accepted, 0,
                "an ancestor's group was accepted {accepted} times in 1000"
            );
            println!("X1-FLIP-REFUSED");
        }
        Some(other) => panic!("no such part: {other}"),
    }
}

/// How many processes stand between the top copy and the leaf.
const DEPTH: usize = 70;

/// One level of the chain: `sh -c DEEP DEEP <n> <program> <args>…` becomes a
/// `perl` that leads a group of its own and waits for the next level, until
/// the last, which becomes the program.
const DEEP: &str = "n=$1; shift; if [ \"$n\" -gt 0 ]; then exec /usr/bin/perl -e 'setpgrp(0, 0); exit(system(@ARGV) >> 8)' /bin/sh -c \"$0\" \"$0\" $((n - 1)) \"$@\"; else exec \"$@\"; fi";

/// A chain longer than the walk's bound (64): the leaf refuses every
/// ancestor's group. Each level leads a group of its own (a `perl` that
/// calls `setpgrp` and waits for the next), so the second guard is held
/// past the grandparent, level by level up to 64 (lot X1, B-K), and the
/// closed list refuses the levels past it, the top copy's group included.
/// Nothing is signalled.
#[test]
fn a_chain_past_the_walks_bound_is_refused_at_every_level() {
    const NAME: &str = "a_chain_past_the_walks_bound_is_refused_at_every_level";
    match role().as_deref() {
        None => {
            let out = in_a_copy(NAME, "top", &[]);
            assert!(out.contains("X1-DEEP-REFUSED"), "{out}");
        }
        Some("top") => {
            lead_own_group();
            let leaf = copy_of(&named(NAME), "leaf");
            let mut chain = Command::new("/bin/sh");
            chain
                .args(["-c", DEEP, DEEP, &DEPTH.to_string()])
                .arg(leaf.get_program())
                .args(leaf.get_args())
                .stdin(Stdio::null());
            for (key, value) in leaf.get_envs() {
                if let Some(value) = value {
                    chain.env(key, value);
                }
            }
            let output = chain.output().expect("the chain");
            let out = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success(),
                "the chain: {:?}\n{out}\n{}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            );
            print!("{out}");
        }
        Some("leaf") => {
            lead_own_group();
            // The chain read apart from the code tested, unbounded.
            let mut walked = Vec::new();
            // SAFETY: getppid only reads.
            let mut pid = unsafe { libc::getppid() };
            while pid > 1 && walked.len() < 4 * DEPTH {
                // SAFETY: getpgid only reads.
                walked.push((pid, unsafe { libc::getpgid(pid) }));
                pid = parent(pid).unwrap_or(0);
            }
            assert!(
                walked.len() > DEPTH,
                "the chain is not that deep: {}",
                walked.len()
            );
            for (level, (pid, group)) in walked.iter().enumerate().take(DEPTH + 1) {
                let value = u32::try_from(*group).expect("a group");
                assert!(
                    decide(value).is_err(),
                    "level {level} (pid {pid}, group {group}) would be stopped"
                );
                if level < 64 {
                    assert_eq!(
                        second_guard(value),
                        Err(Refused::Ancestor),
                        "the second guard forgot level {level} (pid {pid}, group {group})"
                    );
                }
            }
            println!("X1-DEEP-REFUSED levels={}", walked.len());
        }
        Some(other) => panic!("no such part: {other}"),
    }
}
