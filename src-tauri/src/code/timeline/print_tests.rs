//! The 39th pass (audit 38): what a rewind sets aside is kept by its print,
//! never its bytes (M); an entry no longer the one set aside is said, for a
//! removal and for a write (S6, `Settle::Changed`); one that cannot be
//! settled is named (S5); a quarantine is known by a second witness (Q1b).

#![cfg(unix)]

use super::rewind::{AT_SECOND_BATCH, BATCHES};
use super::shadow::nested::{DISCARD_STOPS, DISCARD_STOP_AT};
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
        DISCARD_STOP_AT.with(|at| at.set(None));
        DISCARD_STOPS.with(|stops| stops.set(0));
    }
}

/// The entry `leaf` set aside under in `dir`, by its temporary's shape.
fn aside_of(dir: &std::path::Path, leaf: &str) -> std::path::PathBuf {
    std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(&format!(".{leaf}.subrosa-")))
        })
        .expect("set aside")
}

/// A run where the agent made 100 files under `a/`, and a rewind to the
/// start about to take them away, `hook` run when the second batch lets go.
fn rewind_with(
    id: &str,
    hook: impl Fn(&std::path::Path) + 'static,
) -> (Bench, super::RewindReport) {
    let bench = repository().expect("git");
    let root = bench.folder.clone();
    let run = RunTimeline::start(id, Store::open(&bench.root, &root).unwrap()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    for index in 0..100 {
        write(&root, &format!("a/f{index:03}.txt"), b"the agent's\n");
    }
    end_call(&run, "c1").expect("c1");
    BATCHES.with(|batches| batches.set(0));
    let at = root.clone();
    AT_SECOND_BATCH.with(|slot| {
        *slot.borrow_mut() = Some(Box::new(move || hook(&at)));
    });
    let report = run.rewind(0, false).expect("a rewind");
    (bench, report)
}

/// `Settle::Changed`, another identity: the entry set aside replaced by
/// another before the settling. Kept where it is, the name named changed,
/// never removed with what replaced it.
#[test]
fn another_entry_in_place_of_the_aside_is_kept_and_said() {
    let _reset = Reset;
    let (bench, report) = rewind_with("run_changed", |root| {
        let aside = aside_of(&root.join("a"), "f000.txt");
        std::fs::write(root.join("other.txt"), b"another\n").unwrap();
        std::fs::rename(root.join("other.txt"), &aside).unwrap();
    });
    let root = &bench.folder;
    assert!(
        report.changed_since.contains(&"a/f000.txt".to_string()),
        "{report:?}"
    );
    assert!(
        !report.removed.contains(&"a/f000.txt".to_string()),
        "{report:?}"
    );
    let kept = aside_of(&root.join("a"), "f000.txt");
    assert_eq!(std::fs::read(kept).unwrap(), b"another\n");
}

/// `Settle::Changed`, a hard link: the same inode under another name. The
/// entry is the one set aside (same identity, same bytes): it goes from its
/// temporary name; the other link keeps its bytes. Nothing else is touched.
#[test]
fn a_hard_link_to_the_aside_keeps_its_bytes() {
    let _reset = Reset;
    let (bench, report) = rewind_with("run_link", |root| {
        let aside = aside_of(&root.join("a"), "f000.txt");
        std::fs::hard_link(&aside, root.join("linked.txt")).unwrap();
    });
    let root = &bench.folder;
    assert_eq!(
        std::fs::read(root.join("linked.txt")).unwrap(),
        b"the agent's\n"
    );
    assert!(!root.join("a/f000.txt").exists(), "{report:?}");
    assert!(
        !report.changed_since.contains(&"a/f000.txt".to_string()),
        "{report:?}"
    );
}

/// S5, a parent replaced by a link: the way to what was set aside is
/// refused. Named (`not_settled`, its reason), never silent, and what was
/// set aside stays where the folder went.
#[test]
fn a_parent_replaced_by_a_link_is_named_not_settled() {
    let _reset = Reset;
    let (bench, report) = rewind_with("run_s5", |root| {
        std::fs::rename(root.join("a"), root.join("a_moved")).unwrap();
        std::os::unix::fs::symlink(root.join("a_moved"), root.join("a")).unwrap();
    });
    let root = &bench.folder;
    assert!(
        report.not_settled.contains(&"a/f000.txt".to_string()),
        "{report:?}"
    );
    assert!(
        report
            .refused_reasons
            .get("a/f000.txt")
            .is_some_and(|why| why.starts_with("not_settled")),
        "{report:?}"
    );
    assert!(
        !report.removed.contains(&"a/f000.txt".to_string()),
        "{report:?}"
    );
    // Nothing is lost: what was set aside is where the folder went.
    let _ = aside_of(&root.join("a_moved"), "f000.txt");
}

/// S6, a write: the name holds what the step had (restored); what stood
/// there before, set aside, was replaced since: kept apart, named.
#[test]
fn a_write_whose_aside_changed_is_restored_and_said() {
    let _reset = Reset;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    for index in 0..100 {
        write(&root, &format!("w/f{index:03}.txt"), b"v0\n");
    }
    let run = RunTimeline::start("run_s6", Store::open(&bench.root, &root).unwrap()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    for index in 0..100 {
        write(&root, &format!("w/f{index:03}.txt"), b"the agent's\n");
    }
    end_call(&run, "c1").expect("c1");
    BATCHES.with(|batches| batches.set(0));
    let at = root.clone();
    AT_SECOND_BATCH.with(|slot| {
        *slot.borrow_mut() = Some(Box::new(move || {
            let aside = aside_of(&at.join("w"), "f000.txt");
            std::fs::write(at.join("other.txt"), b"another\n").unwrap();
            std::fs::rename(at.join("other.txt"), &aside).unwrap();
        }));
    });
    let report = run.rewind(0, false).expect("a rewind");
    assert_eq!(std::fs::read(root.join("w/f000.txt")).unwrap(), b"v0\n");
    assert!(
        report.restored.contains(&"w/f000.txt".to_string()),
        "{report:?}"
    );
    assert!(
        report.aside_changed.contains(&"w/f000.txt".to_string()),
        "{report:?}"
    );
}

/// Q1b: the record of a quarantine cannot be read, its second witness can:
/// `discard-git` knows it by the identity the witness holds.
#[test]
fn a_quarantine_is_known_by_its_second_witness() {
    let _reset = Reset;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_witness", store.clone()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    std::fs::create_dir_all(root.join("tools")).unwrap();
    git(&root.join("tools"), &["init", "-q"]).expect("git init");
    end_call(&run, "c1").expect("c1");
    DISCARD_STOPS.with(|stops| stops.set(0));
    DISCARD_STOP_AT.with(|point| point.set(Some(2)));
    let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run.discard_git("tools/.git", false)
    }));
    DISCARD_STOP_AT.with(|point| point.set(None));
    assert!(stopped.is_err());
    let steps = run.steps();
    drop(run);
    // The record cannot be read; the witness can.
    for entry in std::fs::read_dir(store.dir().join("discards"))
        .unwrap()
        .flatten()
    {
        if entry.path().extension().is_some_and(|ext| ext == "json") {
            std::fs::write(entry.path(), b"{not json").unwrap();
        }
    }
    let quarantine = std::fs::read_dir(root.join("tools"))
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .find(|name| name.starts_with(".subrosa-discard"))
        .map(|name| format!("tools/{name}"))
        .expect("a quarantine");
    let again = RunTimeline::with_steps("run_witness", store, steps).unwrap();
    again.observe().unwrap();
    let discarded = again
        .discard_git(&quarantine, true)
        .expect("known by its witness");
    assert!(discarded.whole, "{discarded:?}");
    assert!(!root.join(&quarantine).exists());
}

/// M: the peak memory of a rewind that takes away 600 files of 1 MiB the
/// agent made stays bounded (run in a process of its own: the peak is that
/// process's).
#[test]
fn a_large_rewind_keeps_prints_not_bytes() {
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "code::timeline::print_tests::a_large_rewind_inside",
            "--ignored",
            "--test-threads=1",
            "--nocapture",
        ])
        .output()
        .unwrap();
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{said}");
    assert!(said.contains("1 passed"), "{said}");
}

/// The peak resident memory of this process, in bytes.
fn peak() -> u64 {
    // SAFETY: getrusage into a zeroed buffer we own.
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    // SAFETY: as above.
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) };
    // Bytes on macOS, kilobytes on Linux.
    let max = u64::try_from(usage.ru_maxrss).unwrap_or(0);
    if cfg!(target_os = "macos") {
        max
    } else {
        max * 1024
    }
}

/// The body of the test above, in its own process (`--ignored`).
#[test]
#[ignore = "run by a_large_rewind_keeps_prints_not_bytes"]
fn a_large_rewind_inside() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let run = RunTimeline::start("run_m", Store::open(&bench.root, &root).unwrap()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    let megabyte: Vec<u8> = (0..1024 * 1024).map(|byte| (byte % 251) as u8).collect();
    for index in 0..600 {
        let mut bytes = megabyte.clone();
        bytes[..8].copy_from_slice(&(index as u64).to_le_bytes());
        write(&root, &format!("gen/f{index:03}.bin"), &bytes);
    }
    end_call(&run, "c1").expect("c1");
    let before = peak();
    let report = run.rewind(0, false).expect("a rewind");
    let after = peak();
    eprintln!("MEASURE peak before {before}, after {after}");
    assert!(!root.join("gen/f000.bin").exists(), "{report:?}");
    assert!(after < 250 * 1024 * 1024, "peak {after} bytes");
}
