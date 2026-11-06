//! The 42nd pass (audit 41): what a folder holds when it leaves `InsideGit`
//! for the walk is a background's change, whatever let it go, never a
//! control file of the store (T3); the gesture with a record and a witness
//! both unreadable; and `Complained` (a name that is not UTF-8) measured,
//! through a fake of the walk declared as such. The 43rd pass (audit 42,
//! R1): a folder of the person's in a quarantine's shape keeps what the
//! trees hold through a record that cannot be read, and its catch-up takes
//! only what no tree held. The 44th pass (audit 43, RW): after a rewind,
//! the index the walk reads holds what the rewind's step holds.

#![cfg(unix)]

use super::shadow::nested::{DISCARD_STOPS, DISCARD_STOP_AT, QUARANTINE_PREFIX};
use super::shadow::Store;
use super::tests::{begin_call, bench, end_call, git, write, Bench};
use super::{Attribution, LeftOutWhy, RunTimeline};
use crate::code::confined::FAKE_NOT_UTF8;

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
        DISCARD_STOP_AT.with(|at| at.set(None));
        DISCARD_STOPS.with(|stops| stops.set(0));
        FAKE_NOT_UTF8.with(|fake| *fake.borrow_mut() = None);
    }
}

/// A `discard-git` of the agent's `tools/.git` stopped with its `.git` in
/// quarantine, then its record AND its witness cut in half (unreadable),
/// the run taken up again: the run, its store, the record's id and the
/// quarantine's path.
struct Stopped {
    run: RunTimeline,
    store: Store,
    id: String,
    quarantine: String,
}

fn stopped_with_both_unreadable(bench: &Bench) -> Stopped {
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_t3", store.clone()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    std::fs::create_dir_all(root.join("tools")).unwrap();
    git(&root.join("tools"), &["init", "-q"]).expect("git init");
    write(&root, "tools/run.sh", b"#!/bin/sh\n");
    end_call(&run, "c1").expect("c1");
    DISCARD_STOPS.with(|stops| stops.set(0));
    DISCARD_STOP_AT.with(|at| at.set(Some(2)));
    let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run.discard_git("tools/.git", false)
    }));
    DISCARD_STOP_AT.with(|at| at.set(None));
    assert!(stopped.is_err(), "not stopped");
    let dir = store.dir().join("discards");
    let mut id = String::new();
    let mut cut = 0;
    for path in std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()) {
        let ext = path
            .extension()
            .map(|ext| ext.to_string_lossy().into_owned())
            .unwrap_or_default();
        if ext == "json" {
            id = path.file_stem().unwrap().to_string_lossy().into_owned();
        }
        if ext == "json" || ext == "witness" {
            let bytes = std::fs::read(&path).unwrap();
            std::fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
            cut += 1;
        }
    }
    assert_eq!(cut, 2, "a record and its witness");
    let steps = run.steps();
    drop(run);
    let run = RunTimeline::with_steps("run_t3", store.clone(), steps).unwrap();
    run.observe().unwrap();
    let quarantine = std::fs::read_dir(root.join("tools"))
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .find(|name| name.starts_with(QUARANTINE_PREFIX))
        .map(|name| format!("tools/{name}"))
        .expect("a quarantine");
    assert!(
        run.left_out()
            .iter()
            .any(|left| left.path == quarantine && left.why == LeftOutWhy::InsideGit),
        "{:?}",
        run.left_out()
    );
    Stopped {
        run,
        store,
        id,
        quarantine,
    }
}

/// The gesture with a record and its witness both unreadable: both set
/// aside, nothing to say where the quarantine is (no `.given`), the folder
/// no longer named, and a rewind puts back and takes away.
#[test]
fn the_gesture_sets_aside_a_record_and_a_witness_both_unreadable() {
    let _reset = Reset;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let Stopped { run, store, id, .. } = stopped_with_both_unreadable(&bench);
    let n0 = run.steps().last().unwrap().n;
    begin_call(&run, "c2", "terminal", &[]);
    write(&root, "lib.rs", b"fn c2() {}\n");
    write(&root, "work/a.rs", b"agent\n");
    end_call(&run, "c2").expect("c2");
    let moved = run.set_aside_discard(&id).expect("set aside");
    let dir = store.dir().join("discards");
    let mut names: Vec<String> = moved
        .iter()
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, [format!("{id}.json"), format!("{id}.witness")]);
    assert!(dir.join(format!("set-aside/{id}.json")).exists());
    assert!(dir.join(format!("set-aside/{id}.witness")).exists());
    assert!(!dir.join(format!("{id}.given")).exists());
    run.observe().unwrap();
    assert!(
        !run.left_out()
            .iter()
            .any(|left| left.path == "." && left.why == LeftOutWhy::DiscardStopped),
        "{:?}",
        run.left_out()
    );
    let report = run.rewind(n0, false).expect("a rewind");
    assert_eq!(
        std::fs::read(root.join("lib.rs")).unwrap(),
        b"fn honest() {}\n",
        "{report:?}"
    );
    assert!(!root.join("work/a.rs").exists(), "{report:?}");
}

/// T3: no witness says where the quarantine was, yet what it holds (the
/// agent's `.git`, and a file the agent put there while it was hidden) is
/// a background's change once it leaves `InsideGit`: never the person's
/// hand, kept by a rewind without the uncertain changes, taken away with
/// them.
#[test]
fn a_folder_that_leaves_inside_git_is_a_background_change_without_any_witness() {
    let _reset = Reset;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let Stopped {
        run,
        id,
        quarantine,
        ..
    } = stopped_with_both_unreadable(&bench);
    let n0 = run.steps().last().unwrap().n;
    begin_call(&run, "c2", "terminal", &[]);
    std::fs::write(root.join(&quarantine).join("payload.sh"), b"evil\n").unwrap();
    end_call(&run, "c2");
    let before = run.steps().last().unwrap().n;
    run.set_aside_discard(&id).expect("set aside");
    run.observe().unwrap();
    let given: Vec<_> = run
        .steps()
        .into_iter()
        .filter(|step| step.n > before)
        .filter(|step| {
            step.files
                .iter()
                .any(|file| file.starts_with(&format!("{quarantine}/")))
        })
        .collect();
    assert!(!given.is_empty(), "{:?}", run.steps());
    for step in &given {
        assert_eq!(step.attribution, Attribution::Background, "{step:?}");
    }
    let payload = root.join(&quarantine).join("payload.sh");
    let kept = run.rewind(n0, false).expect("a rewind");
    assert!(payload.exists(), "{kept:?}");
    assert!(
        kept.kept_uncertain
            .iter()
            .any(|name| name == &format!("{quarantine}/payload.sh")),
        "{kept:?}"
    );
    let all = run.rewind(n0, true).expect("a rewind with the uncertain");
    assert!(!payload.exists(), "{all:?}");
    assert!(!root.join(&quarantine).join("HEAD").exists(), "{all:?}");
}

/// `Complained` measured: the walk meets a name that is not UTF-8 (a FAKE:
/// no volume of macOS keeps one, so the walk is handed one in place of a
/// real file's name). The folder is named, the steps say so, the rewind
/// still puts back and takes away, and the file is never touched.
#[test]
fn a_name_that_is_not_utf8_never_freezes_the_rewind() {
    let _reset = Reset;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    write(&root, "bad-name.txt", b"the person's\n");
    FAKE_NOT_UTF8.with(|fake| *fake.borrow_mut() = Some("bad-name.txt".into()));
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_utf8", store).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "a.rs", b"one\n");
    let n1 = end_call(&run, "c1").expect("c1");
    begin_call(&run, "c2", "terminal", &[]);
    write(&root, "a.rs", b"two\n");
    write(&root, "new.rs", b"agent\n");
    let n2 = end_call(&run, "c2").expect("c2");
    assert!(
        run.left_out()
            .iter()
            .any(|left| left.path == "." && left.why == LeftOutWhy::Complained),
        "{:?}",
        run.left_out()
    );
    assert!(
        run.reasons()
            .get(&n2)
            .is_some_and(|reasons| reasons.iter().any(|r| r.why == LeftOutWhy::Complained)),
        "{:?}",
        run.reasons()
    );
    let report = run.rewind(n1, true).expect("a rewind");
    assert_eq!(
        std::fs::read(root.join("a.rs")).unwrap(),
        b"one\n",
        "{report:?}"
    );
    assert!(!root.join("new.rs").exists(), "{report:?}");
    assert!(
        !report.not_seen.iter().any(|left| left.path == "."),
        "{report:?}"
    );
    assert_eq!(
        std::fs::read(root.join("bad-name.txt")).unwrap(),
        b"the person's\n"
    );
}

/// A folder of the person's in a quarantine's shape, its files recorded at
/// the start, then a record of `discard-git` that cannot be read.
fn persons_shaped_folder(bench: &Bench) -> (RunTimeline, String, u32) {
    let root = bench.folder.clone();
    let shaped = format!("src/{QUARANTINE_PREFIX}{}", "a".repeat(32));
    write(&root, &format!("{shaped}/notes.md"), b"notes v1\n");
    write(&root, &format!("{shaped}/plan.md"), b"plan\n");
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_r1", store.clone()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "lib.rs", b"fn c1() {}\n");
    end_call(&run, "c1").expect("c1");
    let dir = store.dir().join("discards");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("broken.json"), b"{not json").unwrap();
    begin_call(&run, "c2", "terminal", &[]);
    write(&root, "lib.rs", b"fn c2() {}\n");
    let n2 = end_call(&run, "c2").expect("c2");
    (run, shaped, n2)
}

/// R1 (the auditor's): through the record that cannot be read, the
/// person's files stay in the walk (never shown as gone), the person's
/// edit is theirs, nothing of it comes back uncertain after the gesture,
/// and a rewind with the uncertain changes keeps every one of them.
#[test]
fn a_persons_folder_in_a_quarantines_shape_is_never_taken_out_of_the_walk() {
    let _reset = Reset;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let (run, shaped, n2) = persons_shaped_folder(&bench);
    let notes = format!("{shaped}/notes.md");
    let plan = format!("{shaped}/plan.md");
    write(&root, &notes, b"notes v2\n");
    run.observe().unwrap();
    run.set_aside_discard("broken").expect("set aside");
    run.observe().unwrap();
    assert!(
        !run.left_out().iter().any(|left| left.path == shaped),
        "{:?}",
        run.left_out()
    );
    for step in run.steps().into_iter().filter(|step| step.n > n2) {
        let mine = step.files.iter().any(|f| *f == notes || *f == plan);
        if mine {
            assert_eq!(step.attribution, Attribution::Hand, "{step:?}");
            assert_eq!(
                step.files,
                std::slice::from_ref(&notes),
                "only the edit: {step:?}"
            );
            assert!(step.uncertain.is_empty(), "{step:?}");
        }
    }
    let report = run.rewind(n2, true).expect("a rewind with the uncertain");
    assert!(!report.removed.contains(&plan), "{report:?}");
    assert_eq!(std::fs::read(root.join(&plan)).unwrap(), b"plan\n");
    assert_eq!(
        std::fs::read(root.join(&notes)).unwrap(),
        b"notes v2\n",
        "{report:?}"
    );
}

/// R1, the catch-up: the same folder holds a file no tree recorded (made
/// through the fault, hidden) when the gesture lets it go, and the person
/// edits a file the trees hold just before. Only the new file is caught up
/// (a background's change); the edit stays the person's.
#[test]
fn the_catch_up_of_a_folder_given_back_takes_only_what_no_tree_held() {
    let _reset = Reset;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let (run, shaped, n2) = persons_shaped_folder(&bench);
    let notes = format!("{shaped}/notes.md");
    let draft = format!("{shaped}/draft.md");
    write(&root, &draft, b"new through the fault\n");
    run.observe().unwrap();
    assert!(
        run.left_out()
            .iter()
            .any(|left| left.path == shaped && left.why == LeftOutWhy::InsideGit),
        "{:?}",
        run.left_out()
    );
    write(&root, &notes, b"notes v3\n");
    run.set_aside_discard("broken").expect("set aside");
    run.observe().unwrap();
    let after: Vec<_> = run.steps().into_iter().filter(|s| s.n > n2).collect();
    let of = |name: &str| {
        after
            .iter()
            .find(|step| step.files.iter().any(|f| f == name))
            .cloned()
            .unwrap_or_else(|| panic!("{name}: {after:?}"))
    };
    assert_eq!(of(&draft).attribution, Attribution::Background, "{after:?}");
    assert_eq!(of(&notes).attribution, Attribution::Hand, "{after:?}");
    let report = run.rewind(n2, true).expect("a rewind with the uncertain");
    assert_eq!(
        std::fs::read(root.join(&notes)).unwrap(),
        b"notes v3\n",
        "{report:?}"
    );
    assert!(!root.join(&draft).exists(), "{report:?}");
}

/// RW (the auditor's): a rewind through the fault puts back a file of a
/// folder in a quarantine's shape. The next steps never show it gone, and
/// it stays in the walk (the folder is not named).
#[test]
fn a_file_a_rewind_puts_back_through_the_fault_stays_in_the_walk() {
    let _reset = Reset;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let shaped = format!("{QUARANTINE_PREFIX}{}", "e".repeat(32));
    let known = format!("{shaped}/known.sh");
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_rw", store.clone()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, &known, b"#!/bin/sh\n");
    let n1 = end_call(&run, "c1").expect("c1");
    let dir = store.dir().join("discards");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("broken.json"), b"{not json").unwrap();
    begin_call(&run, "c2", "terminal", &[]);
    std::fs::remove_file(root.join(&known)).unwrap();
    write(&root, "lib.rs", b"fn c2() {}\n");
    end_call(&run, "c2").expect("c2");
    let report = run.rewind(n1, false).expect("a rewind");
    assert!(root.join(&known).exists(), "{report:?}");
    let rewound = report.step.expect("a rewind step");
    begin_call(&run, "c3", "terminal", &[]);
    write(&root, "other.rs", b"fn c3() {}\n");
    end_call(&run, "c3").expect("c3");
    run.observe().unwrap();
    for step in run.steps().into_iter().filter(|step| step.n > rewound) {
        assert!(!step.files.contains(&known), "shown gone: {step:?}");
    }
    assert!(
        !run.left_out().iter().any(|left| left.path == shaped),
        "{:?}",
        run.left_out()
    );
    assert!(root.join(&known).exists());
}
