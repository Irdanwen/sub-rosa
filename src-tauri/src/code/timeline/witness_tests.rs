//! The 40th pass (audit 39): an entry is removed only while it is still
//! exactly the one printed (P1); a witness counts only for its own record,
//! there and unreadable (W); a gesture leaves no witness written aside.

#![cfg(unix)]

use super::shadow::nested::{DISCARD_STOPS, DISCARD_STOP_AT, WITNESS_TMP_STOP};
use super::shadow::Store;
use super::tests::{begin_call, bench, end_call, git, write, Bench};
use super::RunTimeline;
use crate::code::confined::DURING_PRINT;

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
        DURING_PRINT.with(|hook| *hook.borrow_mut() = None);
        DISCARD_STOP_AT.with(|at| at.set(None));
        DISCARD_STOPS.with(|stops| stops.set(0));
        WITNESS_TMP_STOP.with(|stop| stop.set(false));
    }
}

/// P1: a process writes one byte, of the same length, into a file the
/// agent made while the rewind prints it to settle it. The file is no
/// longer exactly the one printed: kept (put back at its name) and named,
/// never removed with the write.
#[test]
fn a_write_during_the_print_is_kept_and_said() {
    use std::os::unix::fs::FileExt as _;
    let _reset = Reset;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let run = RunTimeline::start("run_p1", Store::open(&bench.root, &root).unwrap()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "big/z.bin", &vec![b'a'; 1024 * 1024]);
    end_call(&run, "c1").expect("c1");
    let held = std::fs::OpenOptions::new()
        .write(true)
        .open(root.join("big/z.bin"))
        .unwrap();
    DURING_PRINT.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            held.write_at(b"X", 0).unwrap();
        }));
    });
    let report = run.rewind(0, false).expect("a rewind");
    let kept = std::fs::read(root.join("big/z.bin")).expect("kept at its name");
    assert_eq!(kept[0], b'X', "{report:?}");
    assert!(
        report.changed_since.contains(&"big/z.bin".to_string()),
        "{report:?}"
    );
}

/// Writes a witness of `id` naming `name` with its identity now.
fn forge_witness(store: &Store, root: &std::path::Path, id: &str, name: &str) {
    let identity = crate::code::confined::ReadRoot::open(root)
        .unwrap()
        .identity(name)
        .unwrap();
    std::fs::create_dir_all(store.dir().join("discards")).unwrap();
    std::fs::write(
        store.dir().join(format!("discards/{id}.witness")),
        format!("{} {}\n{name}\n", identity.0, identity.1),
    )
    .unwrap();
}

/// W1: a witness alone, no record of its id, naming a folder of the
/// person's: never heard. Refused; at the next snapshot set aside and its
/// folder named once, never the whole folder (X1).
#[test]
fn a_witness_without_its_record_is_never_heard() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    write(&root, "src/notes/a.md", b"the person's\n");
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_w1", store.clone()).unwrap();
    forge_witness(&store, &root, "lonely", "src/notes");
    let refused = run.discard_git("src/notes", true).unwrap_err();
    assert_eq!(refused.code, "code_timeline_not_a_git");
    assert!(root.join("src/notes/a.md").exists());
    run.observe().unwrap();
    assert!(
        run.left_out()
            .iter()
            .any(|l| l.why == super::LeftOutWhy::DiscardStopped && l.path == "src/notes"),
        "{:?}",
        run.left_out()
    );
    assert!(
        !run.left_out().iter().any(|l| l.path == "."),
        "{:?}",
        run.left_out()
    );
    assert!(store
        .dir()
        .join("discards/set-aside/lonely.witness")
        .exists());
    assert!(root.join("src/notes/a.md").exists());
}

/// W2: a readable record of a real gesture stopped, and a witness of another
/// id naming a folder of the person's: the witness is never heard.
#[test]
fn a_witness_of_another_id_is_never_heard() {
    let _reset = Reset;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    write(&root, "src/notes/a.md", b"the person's\n");
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_w2", store.clone()).unwrap();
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
    forge_witness(&store, &root, "another", "src/notes");
    let refused = run.discard_git("src/notes", true).unwrap_err();
    assert_eq!(refused.code, "code_timeline_not_a_git");
    assert!(root.join("src/notes/a.md").exists());
}

/// A gesture stopped with its witness written aside: the next opening
/// settles it and leaves no `<id>.witness-tmp` behind.
#[test]
fn no_witness_written_aside_is_left() {
    let _reset = Reset;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_tmp", store.clone()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    std::fs::create_dir_all(root.join("tools")).unwrap();
    git(&root.join("tools"), &["init", "-q"]).expect("git init");
    end_call(&run, "c1").expect("c1");
    WITNESS_TMP_STOP.with(|stop| stop.set(true));
    let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run.discard_git("tools/.git", false)
    }));
    WITNESS_TMP_STOP.with(|stop| stop.set(false));
    assert!(stopped.is_err());
    let steps = run.steps();
    drop(run);
    let again = RunTimeline::with_steps("run_tmp", store.clone(), steps).unwrap();
    again.observe().unwrap();
    let left: Vec<_> = std::fs::read_dir(store.dir().join("discards"))
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    assert!(left.is_empty(), "{left:?}");
    assert!(root.join("tools/.git/HEAD").exists());
}
