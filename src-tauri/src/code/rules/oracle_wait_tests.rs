//! The wait for a line's process space pauses between two looks (lot X1,
//! second pass, B8): a line that leaves a process alive 2 s costs the wait
//! a few hundredths of a second of processor, where a loop with no pause
//! burnt the 2 s. Linux only (the wait is Linux's).
//!
//! Measured where it runs: while the line runs, a thread reads `/proc` for
//! the wait's bash (its `$0` is `oracle-wait`) among this copy's
//! descendants, and keeps the processor time each one reached. A first
//! version read `RUSAGE_CHILDREN`, which did not see the wait's time: the
//! mutant with no pause passed it.

use std::collections::HashMap;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{macos_sandbox, oracle_here, World};

/// `pid`'s parent and processor time (user + system, in clock ticks), from
/// `/proc/<pid>/stat`, read after the name's closing parenthesis.
fn stat_of(pid: u32) -> Option<(u32, u64)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let fields: Vec<&str> = stat[stat.rfind(')')? + 1..].split_whitespace().collect();
    // After the name: state (0), ppid (1), ..., utime (11), stime (12).
    let parent = fields.get(1)?.parse().ok()?;
    let time = fields.get(11)?.parse::<u64>().ok()? + fields.get(12)?.parse::<u64>().ok()?;
    Some((parent, time))
}

/// Whether `pid` descends from `root`, up the parents (bounded).
fn descends_from(mut pid: u32, root: u32) -> bool {
    for _ in 0..64 {
        let Some((parent, _)) = stat_of(pid) else {
            return false;
        };
        if parent == root {
            return true;
        }
        if parent <= 1 {
            return false;
        }
        pid = parent;
    }
    false
}

/// The processor time each `oracle-wait` bash under this process reached.
fn sample(seen: &Mutex<HashMap<u32, u64>>) {
    let me = std::process::id();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return;
    };
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|n| n.parse::<u32>().ok())
        else {
            continue;
        };
        let cmdline = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
        if !cmdline.windows(13).any(|w| w == b"\0oracle-wait\0") || !descends_from(pid, me) {
            continue;
        }
        if let Some((_, time)) = stat_of(pid) {
            let mut seen = seen.lock().unwrap();
            let kept = seen.entry(pid).or_insert(0);
            *kept = (*kept).max(time);
        }
    }
}

#[test]
fn the_wait_for_a_lines_space_pauses_between_two_looks() {
    const INNER: &str = "SUBROSA_X1_ORACLE_WAIT_INNER";
    if macos_sandbox() || !oracle_here() {
        return;
    }
    if std::env::var_os(INNER).is_none() {
        // A copy of this test, alone: no other line's wait beside it.
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "code::rules::oracle_tests::wait_tests::the_wait_for_a_lines_space_pauses_between_two_looks"])
            .args(["--nocapture", "--test-threads=1"])
            .env(INNER, "1")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&output.stdout);
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success() && err.contains("X1-WAIT-PAUSES"),
            "{out}\n{err}"
        );
        return;
    }
    // SAFETY: sysconf only reads.
    let ticks = u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) })
        .unwrap()
        .max(1);
    let world = World::new();
    let seen = Arc::new(Mutex::new(HashMap::new()));
    let done = Arc::new(AtomicBool::new(false));
    let sampler = {
        let (seen, done) = (seen.clone(), done.clone());
        std::thread::spawn(move || {
            while !done.load(Ordering::SeqCst) {
                sample(&seen);
                std::thread::sleep(Duration::from_millis(50));
            }
        })
    };
    let started = Instant::now();
    let (_, errors) = world.run("( read -r -t 2 _ <> <(:) ) & echo late", &world.next_tag());
    let elapsed = started.elapsed();
    done.store(true, Ordering::SeqCst);
    sampler.join().unwrap();
    let seen = seen.lock().unwrap();
    assert!(!seen.is_empty(), "the wait's bash was never seen\n{errors}");
    let cpu = Duration::from_millis(seen.values().sum::<u64>() * 1000 / ticks);
    assert!(
        elapsed >= Duration::from_millis(1500),
        "not waited for: {elapsed:?}\n{errors}"
    );
    assert!(
        cpu < Duration::from_millis(600),
        "the wait burnt {cpu:?} in {elapsed:?}"
    );
    eprintln!(
        "X1-WAIT-PAUSES cpu={cpu:?} elapsed={elapsed:?} seen={}",
        seen.len()
    );
}

/// The wait has a bound of its own, 30 s on its clock, whatever the
/// oracle's stall allows (lot X1, third pass, B-K): the stall set past it,
/// a line that leaves a process alive 100 s and costing nothing ends at
/// about 30 s, never by the stall.
#[test]
fn the_wait_for_a_lines_space_ends_by_its_own_bound() {
    if macos_sandbox() || !oracle_here() {
        return;
    }
    let world = World::new();
    world.stall.set(Duration::from_secs(60));
    let started = Instant::now();
    let (_, errors) = world.run(
        "( read -r -t 100 _ <> <(:) ) & echo late",
        &world.next_tag(),
    );
    let elapsed = started.elapsed();
    assert!(
        !errors.contains("[oracle] killed after a stall"),
        "the wait had no bound of its own: the stall ended it at {elapsed:?}\n{errors}"
    );
    assert!(
        elapsed >= Duration::from_secs(29) && elapsed < Duration::from_secs(45),
        "the wait's own bound is not about 30 s: {elapsed:?}\n{errors}"
    );
}
