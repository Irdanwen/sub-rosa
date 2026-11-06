//! The 38th pass (audit 37): a late write into an entry of the first batch
//! a rewind set aside is seen, every entry being read again only once all
//! are set aside (L); and the one function that bounds the descriptors the
//! entries hold serves every loop, the blocked writes' included.

#![cfg(unix)]

use super::rewind::{AT_SECOND_BATCH, BATCHES};
use super::shadow::Store;
use super::tests::{begin_call, bench, end_call, git, write, Bench};
use super::RunTimeline;

fn repository() -> Option<Bench> {
    let bench = bench();
    git(&bench.folder, &["init", "-q"])?;
    write(&bench.folder, "lib.rs", b"fn honest() {}\n");
    git(&bench.folder, &["add", "."])?;
    git(&bench.folder, &["commit", "-qm", "start"])?;
    Some(bench)
}

/// Puts the test switches back.
struct Reset;

impl Drop for Reset {
    fn drop(&mut self) {
        AT_SECOND_BATCH.with(|hook| *hook.borrow_mut() = None);
        BATCHES.with(|batches| batches.set(0));
    }
}

/// L: a process holds a file the agent made open, and writes into it while
/// the rewind is setting aside later batches. The rewind reads every entry
/// again once all are set aside: the late write is seen, kept, and the
/// file is named changed since, never removed with its write.
#[test]
fn a_late_write_into_the_first_batch_is_kept() {
    use std::io::Write as _;
    let _reset = Reset;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let run = RunTimeline::start("run_l", Store::open(&bench.root, &root).unwrap()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    for index in 0..300 {
        write(&root, &format!("out/f{index:03}.txt"), b"the agent's\n");
    }
    end_call(&run, "c1").expect("c1");
    let held = std::fs::OpenOptions::new()
        .append(true)
        .open(root.join("out/f000.txt"))
        .unwrap();
    BATCHES.with(|batches| batches.set(0));
    AT_SECOND_BATCH.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            (&held).write_all(b"written late\n").unwrap();
        }));
    });
    let report = run.rewind(0, false).expect("a rewind");
    let kept = std::fs::read(root.join("out/f000.txt")).expect("kept, not removed");
    assert!(
        String::from_utf8_lossy(&kept).contains("written late"),
        "{report:?}"
    );
    assert!(
        report.changed_since.contains(&"out/f000.txt".to_string()),
        "{report:?}"
    );
    assert!(!root.join("out/f299.txt").exists(), "{report:?}");
}

/// The blocked writes' loop is bounded like the others: 300 files the agent
/// turned into folders come back under a limit of 256 descriptors (run in a
/// process of its own, so the limit touches no other test).
#[test]
fn three_hundred_files_turned_folders_come_back_under_256_descriptors() {
    use std::os::unix::process::CommandExt as _;
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command.args([
        "--exact",
        "code::timeline::batch_tests::three_hundred_files_turned_folders_inside",
        "--ignored",
        "--test-threads=1",
    ]);
    // SAFETY: setrlimit between fork and exec, on the child only.
    unsafe {
        command.pre_exec(|| {
            let limit = libc::rlimit {
                rlim_cur: 256,
                rlim_max: 256,
            };
            if libc::setrlimit(libc::RLIMIT_NOFILE, &limit) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let output = command.output().unwrap();
    let said = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{said}");
    assert!(said.contains("1 passed"), "{said}");
}

/// The body of the test above, in its own process (`--ignored`).
#[test]
#[ignore = "run by three_hundred_files_turned_folders_come_back_under_256_descriptors"]
fn three_hundred_files_turned_folders_inside() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    for index in 0..300 {
        write(&root, &format!("d/f{index:03}"), b"a file\n");
    }
    let run = RunTimeline::start("run_blocked", Store::open(&bench.root, &root).unwrap()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    for index in 0..300 {
        std::fs::remove_file(root.join(format!("d/f{index:03}"))).unwrap();
        write(&root, &format!("d/f{index:03}/inner"), b"a folder now\n");
    }
    end_call(&run, "c1").expect("c1");
    let report = run.rewind(0, false).expect("a rewind");
    assert!(report.refused.is_empty(), "{report:?}");
    for index in 0..300 {
        assert_eq!(
            std::fs::read(root.join(format!("d/f{index:03}"))).unwrap(),
            b"a file\n",
            "{report:?}"
        );
    }
}
