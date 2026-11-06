//! The 41st pass (audit 40, X1): no state of the store freezes the rewind
//! of the whole folder without a gesture to lift it. A record of
//! `discard-git` ends last (a stop leaves a record without its witness,
//! never a witness alone); a witness alone is set aside and named once; a
//! record that cannot be read never stops a rewind, makes every step
//! partial while it lasts, and the person sets it aside
//! (`set-aside-discard`).

#![cfg(unix)]

use super::shadow::nested::{FINISH_STOPS, FINISH_STOP_AT};
use super::shadow::Store;
use super::tests::{begin_call, bench, end_call, git, write, Bench};
use super::{LeftOutWhy, RunTimeline};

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
        FINISH_STOP_AT.with(|at| at.set(None));
        FINISH_STOPS.with(|stops| stops.set(0));
    }
}

/// c1 writes `a.rs` (one); c2 writes it again (two) and adds `new.rs`.
/// Returns c1's step.
fn two_calls(run: &RunTimeline, root: &std::path::Path) -> u32 {
    begin_call(run, "c1", "terminal", &[]);
    write(root, "a.rs", b"one\n");
    let n1 = end_call(run, "c1").expect("c1");
    begin_call(run, "c2", "terminal", &[]);
    write(root, "a.rs", b"two\n");
    write(root, "new.rs", b"agent\n");
    end_call(run, "c2").expect("c2");
    n1
}

/// A rewind to `to` that puts `a.rs` back and takes `new.rs` away.
fn rewinds(run: &RunTimeline, root: &std::path::Path, to: u32) {
    let report = run.rewind(to, true).expect("a rewind");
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
}

fn names(dir: &std::path::Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn on_the_folder(run: &RunTimeline) -> bool {
    run.left_out()
        .iter()
        .any(|left| left.path == "." && left.why == LeftOutWhy::DiscardStopped)
}

/// A stop between each removal of `finish_discard`: the next opening
/// settles what is left, no witness is ever left alone, and a rewind puts
/// back and takes away.
#[test]
fn a_stop_between_the_removals_of_a_record_freezes_nothing() {
    for point in 1..=2 {
        let _reset = Reset;
        let Some(bench) = repository() else {
            return;
        };
        let root = bench.folder.clone();
        let store = Store::open(&bench.root, &root).unwrap();
        let run = RunTimeline::start("run_x1", store.clone()).unwrap();
        let n1 = two_calls(&run, &root);
        begin_call(&run, "c3", "terminal", &[]);
        std::fs::create_dir_all(root.join("tools")).unwrap();
        git(&root.join("tools"), &["init", "-q"]).expect("git init");
        end_call(&run, "c3").expect("c3");
        FINISH_STOPS.with(|stops| stops.set(0));
        FINISH_STOP_AT.with(|at| at.set(Some(point)));
        let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run.discard_git("tools/.git", false)
        }));
        FINISH_STOP_AT.with(|at| at.set(None));
        assert!(stopped.is_err(), "point {point}: not reached");
        // The record is there, whatever the point: never a witness alone.
        let mut left = names(&store.dir().join("discards"));
        left.sort();
        assert!(
            left.iter().any(|name| name.ends_with(".json")),
            "point {point}: {left:?}"
        );
        let steps = run.steps();
        drop(run);
        let again = RunTimeline::with_steps("run_x1", store.clone(), steps).unwrap();
        again.observe().unwrap();
        assert!(
            !on_the_folder(&again),
            "point {point}: {:?}",
            again.left_out()
        );
        // Settled from the record, never a witness alone set aside.
        assert!(
            names(&store.dir().join("discards/set-aside")).is_empty(),
            "point {point}: {:?}",
            names(&store.dir().join("discards/set-aside"))
        );
        assert!(
            !names(&store.dir().join("discards"))
                .iter()
                .any(|name| name.ends_with(".json") || name.ends_with(".witness")),
            "point {point}: {:?}",
            names(&store.dir().join("discards"))
        );
        assert!(!root.join("tools/.git").exists(), "point {point}");
        rewinds(&again, &root, n1);
    }
}

/// A witness alone (no record of its id): never heard, set aside and named
/// once where its quarantine stands, and never a freeze of the folder.
#[test]
fn a_witness_alone_is_set_aside_named_once_and_freezes_nothing() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let dir = store.dir().join("discards");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("0f0f.witness"),
        b"1 2\ntools/.subrosa-discard-0f0f\n",
    )
    .unwrap();
    let run = RunTimeline::start("run_alone", store.clone()).unwrap();
    assert!(!dir.join("0f0f.witness").exists());
    assert!(dir.join("set-aside/0f0f.witness").exists());
    assert!(!on_the_folder(&run), "{:?}", run.left_out());
    let n1 = two_calls(&run, &root);
    assert!(
        !run.left_out()
            .iter()
            .any(|left| left.why == LeftOutWhy::DiscardStopped),
        "named once: {:?}",
        run.left_out()
    );
    rewinds(&run, &root, n1);
}

/// A record that cannot be read, whose witness names a quarantine with a
/// file in it: no rewind is frozen, every step says so (partial, the
/// reason `DiscardStopped`), and the person's gesture sets it aside: the
/// quarantine is an ordinary folder, named once, and the steps after it
/// are sure of it.
#[test]
fn an_unreadable_record_freezes_nothing_and_a_gesture_sets_it_aside() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let quarantine = "tools/.subrosa-discard-0f0f";
    write(
        &root,
        &format!("{quarantine}/HEAD"),
        b"ref: refs/heads/main\n",
    );
    let store = Store::open(&bench.root, &root).unwrap();
    let dir = store.dir().join("discards");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("0f0f.json"), b"{not json").unwrap();
    let identity = crate::code::confined::ReadRoot::open(&root)
        .unwrap()
        .identity(quarantine)
        .unwrap();
    std::fs::write(
        dir.join("0f0f.witness"),
        format!("{} {}\n{quarantine}\n", identity.0, identity.1),
    )
    .unwrap();
    let run = RunTimeline::start("run_unreadable", store.clone()).unwrap();
    let n1 = two_calls(&run, &root);
    let n2 = run.steps().last().unwrap().n;
    assert!(on_the_folder(&run), "{:?}", run.left_out());
    for n in [n1, n2] {
        assert!(
            run.reasons().get(&n).is_some_and(|reasons| reasons
                .iter()
                .any(|r| r.path == "." && r.why == LeftOutWhy::DiscardStopped)),
            "step {n}: {:?}",
            run.reasons()
        );
    }
    rewinds(&run, &root, n1);
    // Taken up again: the steps still say so.
    let steps = run.steps();
    drop(run);
    let run = RunTimeline::with_steps("run_unreadable", store.clone(), steps).unwrap();
    begin_call(&run, "c2b", "terminal", &[]);
    write(&root, "b.rs", b"later\n");
    let nb = end_call(&run, "c2b").expect("c2b");
    assert!(
        run.reasons().get(&nb).is_some_and(|reasons| reasons
            .iter()
            .any(|r| r.path == "." && r.why == LeftOutWhy::DiscardStopped)),
        "step {nb}: {:?}",
        run.reasons()
    );
    std::fs::remove_file(root.join("b.rs")).unwrap();
    // The gesture: refused for an id that is not one, saying which are.
    let refused = run.set_aside_discard("abcd").unwrap_err();
    assert_eq!(refused.code, "code_timeline_discard_not_unreadable");
    assert!(refused.message.contains("0f0f"), "{}", refused.message);
    assert!(run.set_aside_discard("../0f0f").is_err());
    let moved = run.set_aside_discard("0f0f").expect("set aside");
    assert_eq!(moved.len(), 2, "{moved:?}");
    assert!(dir.join("set-aside/0f0f.json").exists());
    assert!(!dir.join("0f0f.json").exists());
    run.observe().unwrap();
    assert!(!on_the_folder(&run), "{:?}", run.left_out());
    assert!(
        run.left_out()
            .iter()
            .any(|left| left.path == quarantine && left.why == LeftOutWhy::DiscardStopped),
        "{:?}",
        run.left_out()
    );
    assert!(
        !run.left_out()
            .iter()
            .any(|left| left.why == LeftOutWhy::InsideGit),
        "an ordinary folder: {:?}",
        run.left_out()
    );
    begin_call(&run, "c3", "terminal", &[]);
    write(&root, "a.rs", b"three\n");
    write(&root, "new.rs", b"agent again\n");
    let n3 = end_call(&run, "c3").expect("c3");
    assert!(
        !run.left_out()
            .iter()
            .any(|left| left.why == LeftOutWhy::DiscardStopped),
        "named once: {:?}",
        run.left_out()
    );
    assert!(
        !run.reasons().get(&n3).is_some_and(|reasons| reasons
            .iter()
            .any(|r| r.why == LeftOutWhy::DiscardStopped && r.path == ".")),
        "{:?}",
        run.reasons()
    );
    // What the quarantine held is the folder's now, recorded as a change
    // no call made (`Background`): kept by a rewind unless asked.
    let report = run.rewind(n1, false).expect("a rewind");
    assert_eq!(
        std::fs::read(root.join("a.rs")).unwrap(),
        b"one\n",
        "{report:?}"
    );
    assert!(!root.join("new.rs").exists(), "{report:?}");
    assert!(
        root.join(format!("{quarantine}/HEAD")).exists(),
        "{report:?}"
    );
}
