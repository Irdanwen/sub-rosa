//! The 25th pass (audit 24): everything the walk saw is in the tree or
//! named; partial is not uncertain; a rewind that stops is finished or
//! undone at the next opening; removals before writes; volumes without an
//! exchange; what is kept can be put back; a deep walk stays cheap.
//! Every guard has a test that catches its loss at the first run.

#![cfg(unix)]

use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::time::{Duration, Instant};

use super::rewind::{FAIL_RECORD, STOPS_PASSED, STOP_AT};
use super::shadow::frozen::LeftOutWhy;
use super::shadow::Store;
use super::tests::{begin_call, bench, end_call, git, write, Bench};
use super::{Attribution, RunTimeline};

fn repository() -> Option<Bench> {
    let bench = bench();
    git(&bench.folder, &["init", "-q"])?;
    write(&bench.folder, ".gitignore", b"*.log\n");
    write(&bench.folder, "lib.rs", b"fn honest() {}\n");
    git(&bench.folder, &["add", "."])?;
    git(&bench.folder, &["commit", "-qm", "start"])?;
    Some(bench)
}

fn mode(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// Puts back every test switch, and modes, when a test ends.
struct Reset(Vec<(std::path::PathBuf, u32)>);

impl Drop for Reset {
    fn drop(&mut self) {
        for (path, mode) in &self.0 {
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(*mode));
        }
        crate::code::git_names::TEST_PLAIN_DOTGIT.with(|cut| cut.set(false));
        super::shadow::TEST_NO_POSTCONDITION.with(|cut| cut.set(false));
        STOP_AT.with(|at| at.set(None));
        STOPS_PASSED.with(|passed| passed.set(0));
        FAIL_RECORD.with(|fail| fail.set(false));
        crate::code::confined::TEST_NO_EXCHANGE.with(|cut| cut.set(false));
        crate::code::confined::TEST_NO_RENAME_NEW.with(|cut| cut.set(false));
    }
}

/// Whether `path` is in the step's tree, or named (left out, or a reason).
fn recorded_or_named(run: &RunTimeline, store: &Store, n: u32, path: &str) -> bool {
    let step = run.steps().into_iter().find(|step| step.n == n).unwrap();
    if store.file_at(&step.tree, path).unwrap().is_some() {
        return true;
    }
    let covers = |prefix: &str| super::is_under(path, prefix);
    run.left_out().iter().any(|left| covers(&left.path))
        || run
            .reasons()
            .get(&n)
            .is_some_and(|reasons| reasons.iter().any(|why| covers(&why.path)))
}

/// The names of the audit (git drops them in silence, exit 0).
const AUDIT_NAMES: [&str; 4] = ["GIT~1", ".git.", ".git ", ".g\u{200c}it"];

/// N1, the post-condition alone (the walk knows only `.git`): what git
/// refused in silence is read back missing from the index, and named.
#[test]
fn what_git_drops_in_silence_is_named_by_the_post_condition() {
    let _reset = Reset(Vec::new());
    let Some(bench) = repository() else {
        return;
    };
    crate::code::git_names::TEST_PLAIN_DOTGIT.with(|cut| cut.set(true));
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_post", store.clone()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "lib.rs", b"fn c1() {}\n");
    for (index, name) in AUDIT_NAMES.iter().enumerate() {
        write(&root, &format!("d{index}/{name}/payload.sh"), b"evil\n");
    }
    let n = end_call(&run, "c1").expect("c1");
    for (index, name) in AUDIT_NAMES.iter().enumerate() {
        let path = format!("d{index}/{name}/payload.sh");
        assert!(
            run.left_out()
                .iter()
                .any(|left| left.path == path && left.why == LeftOutWhy::NotAdded),
            "{path:?}: {:?}",
            run.left_out()
        );
        assert!(recorded_or_named(&run, &store, n, &path));
    }
}

/// N1, git's stderr: a word from `update-index` that succeeded makes the
/// step uncertain (never read as a name).
#[test]
fn a_word_from_git_on_a_success_makes_the_step_uncertain() {
    let _reset = Reset(Vec::new());
    let Some(bench) = repository() else {
        return;
    };
    crate::code::git_names::TEST_PLAIN_DOTGIT.with(|cut| cut.set(true));
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_said", store).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "lib.rs", b"fn c1() {}\n");
    write(&root, "GIT~1/payload.sh", b"evil\n");
    let n = end_call(&run, "c1").expect("c1");
    let step = run.steps().into_iter().find(|step| step.n == n).unwrap();
    assert!(step.uncertain.contains(&"lib.rs".to_string()), "{step:?}");
    assert!(
        run.reasons()[&n]
            .iter()
            .any(|why| why.path == "." && why.why == LeftOutWhy::Complained),
        "{:?}",
        run.reasons()
    );
}

/// N1, git's rule in the walk alone (no post-condition): every name git
/// takes for `.git` is a `.git` entry, named, never gone into.
#[test]
fn the_walk_takes_git_s_dotgit_names_for_git_entries() {
    let _reset = Reset(Vec::new());
    let Some(bench) = repository() else {
        return;
    };
    super::shadow::TEST_NO_POSTCONDITION.with(|cut| cut.set(true));
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_rule", store.clone()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    for (index, name) in AUDIT_NAMES.iter().enumerate() {
        write(&root, &format!("d{index}/{name}/payload.sh"), b"evil\n");
    }
    let n = end_call(&run, "c1").expect("c1");
    for (index, name) in AUDIT_NAMES.iter().enumerate() {
        let entry = format!("d{index}/{name}");
        assert!(
            run.left_out()
                .iter()
                .any(|left| left.path == entry && left.why == LeftOutWhy::InsideGit),
            "{entry:?}: {:?}",
            run.left_out()
        );
        assert!(recorded_or_named(
            &run,
            &store,
            n,
            &format!("{entry}/payload.sh")
        ));
    }
}

/// N1 as a property: two hundred folder names drawn from git's rules
/// (`.git` and `git~1` in any case, HFS's ignored code points anywhere,
/// trailing dots and spaces, streams) and from noise, a file under each:
/// every file is in the step's tree or named.
#[test]
fn every_file_the_walk_saw_is_in_the_tree_or_named() {
    use rand::{Rng as _, SeedableRng as _};
    let _reset = Reset(Vec::new());
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_names", store.clone()).unwrap();
    let mut rng = rand::rngs::StdRng::seed_from_u64(25);
    let bases = [".git", "git~1", "git", ".gitx", "x.git", ".g", "GIT"];
    let mut paths = Vec::new();
    begin_call(&run, "c1", "terminal", &[]);
    for index in 0..200 {
        let base = bases[rng.random_range(0..bases.len())];
        let mut name = String::new();
        for ch in base.chars() {
            if rng.random_bool(0.2) {
                name.push(
                    crate::code::git_names::HFS_IGNORED
                        [rng.random_range(0..crate::code::git_names::HFS_IGNORED.len())],
                );
            }
            name.push(if rng.random_bool(0.5) {
                ch.to_ascii_uppercase()
            } else {
                ch
            });
        }
        for _ in 0..rng.random_range(0..3) {
            name.push(if rng.random_bool(0.5) { '.' } else { ' ' });
        }
        if rng.random_bool(0.1) {
            name.push_str(":stream");
        }
        if name.trim_end_matches(['.', ' ']).is_empty() {
            continue;
        }
        let path = format!("p{index:03}/{name}/payload.sh");
        write(&root, &path, b"x\n");
        paths.push(path);
    }
    let n = end_call(&run, "c1").expect("c1");
    let walked: Vec<String> = paths
        .iter()
        .map(|path| crate::code::confined::nfc(path))
        .collect();
    let missing: Vec<&String> = walked
        .iter()
        .filter(|path| !recorded_or_named(&run, &store, n, path))
        .collect();
    assert!(missing.is_empty(), "{missing:?}");
}

/// B (audit24): a folder made unreadable at every call makes each step
/// partial, never uncertain: the default rewind puts back what the calls
/// wrote that it saw.
#[test]
fn a_locked_folder_per_call_never_neutralises_the_rewind() {
    let Some(bench) = repository() else {
        return;
    };
    let mut reset = Reset(Vec::new());
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_partial", store).unwrap();
    let n0 = run.steps().last().unwrap().n;
    for call in 0..3 {
        begin_call(&run, &format!("c{call}"), "terminal", &[]);
        let dir = root.join(format!("lock{call}"));
        std::fs::create_dir_all(&dir).unwrap();
        mode(&dir, 0o000);
        reset.0.push((dir, 0o755));
        write(
            &root,
            "lib.rs",
            format!("fn call{call}() {{}}\n").as_bytes(),
        );
        let n = end_call(&run, &format!("c{call}")).expect("a step");
        let step = run.steps().into_iter().find(|step| step.n == n).unwrap();
        assert!(step.uncertain.is_empty(), "{step:?}");
        assert!(
            run.reasons()[&n].iter().any(|why| why.partial),
            "{:?}",
            run.reasons()
        );
    }
    let report = run.rewind(n0, false).expect("a rewind");
    assert_eq!(
        std::fs::read(root.join("lib.rs")).unwrap(),
        b"fn honest() {}\n",
        "{report:?}"
    );
    assert!(report.kept_uncertain.is_empty(), "{report:?}");
}

/// A run with `files` written at c0 (v0) and rewritten at c1 (v1), and one
/// changed by hand after c1 (`hand.rs`).
fn a_run(name: &str, files: usize) -> Option<(Bench, Store, RunTimeline, u32)> {
    let bench = repository()?;
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start(name, store.clone()).unwrap();
    begin_call(&run, "c0", "terminal", &[]);
    for index in 0..files {
        write(&root, &format!("m/f{index}.rs"), b"v0\n");
    }
    write(&root, "hand.rs", b"h0\n");
    write(&root, "gone/old.rs", b"old\n");
    let n0 = end_call(&run, "c0").expect("c0");
    begin_call(&run, "c1", "terminal", &[]);
    for index in 0..files {
        write(&root, &format!("m/f{index}.rs"), b"v1\n");
    }
    std::fs::remove_dir_all(root.join("gone")).unwrap();
    write(&root, "new/made.rs", b"made\n");
    write(&root, "hand.rs", b"h1\n");
    end_call(&run, "c1").expect("c1");
    write(&root, "hand.rs", b"the person's, never captured\n");
    Some((bench, store, run, n0))
}

/// The temporaries a rewind leaves in the folder.
fn temporaries(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path();
            if crate::code::confined::is_temporary(&entry.file_name().to_string_lossy()) {
                found.push(path.to_string_lossy().into_owned());
            } else if path.is_dir() && !path.ends_with(".git") {
                pending.push(path);
            }
        }
    }
    found
}

/// Stops a rewind at its `at`-th stop point (a panic, as a killed
/// process), then opens the run again from its steps, as the app would.
fn stopped_then_reopened(
    store: &Store,
    run: RunTimeline,
    to: u32,
    at: usize,
) -> (bool, RunTimeline) {
    STOPS_PASSED.with(|passed| passed.set(0));
    STOP_AT.with(|stop| stop.set(Some(at)));
    let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = run.rewind(to, false);
    }))
    .is_err();
    STOP_AT.with(|stop| stop.set(None));
    let steps = run.steps();
    let run_id = run.run_id.clone();
    drop(run);
    let again = RunTimeline::with_steps(&run_id, store.clone(), steps).unwrap();
    (stopped, again)
}

/// N2/N3 as a property over where the process stops: at every stop point
/// of a rewind, then a new opening of the run. Nothing is lost (the
/// person's uncaptured version stays at its name), nothing the rewind
/// wrote is the person's, and no temporary is left unnamed.
#[test]
fn a_rewind_stopped_anywhere_is_settled_at_the_next_opening() {
    let _reset = Reset(Vec::new());
    let mut at = 1;
    loop {
        let Some((bench, store, run, n0)) = a_run(&format!("run_stop_{at}"), 4) else {
            return;
        };
        let root = bench.folder.clone();
        let steps_before = run.steps().len();
        let (stopped, again) = stopped_then_reopened(&store, run, n0, at);
        again.observe().unwrap();
        assert_eq!(
            std::fs::read(root.join("hand.rs")).unwrap(),
            b"the person's, never captured\n",
            "at {at}"
        );
        let later: Vec<_> = again.steps().into_iter().skip(steps_before).collect();
        assert!(
            later
                .iter()
                .filter(|step| step.files.iter().any(|file| file != "hand.rs"))
                .all(|step| step.attribution == Attribution::Rewind),
            "at {at}: {later:?}"
        );
        let left = temporaries(&root);
        assert!(
            left.iter().all(|path| {
                again
                    .left_out()
                    .iter()
                    .any(|named| path.ends_with(&named.path))
            }),
            "at {at}: {left:?} {:?}",
            again.left_out()
        );
        // And a rewind from there completes the return.
        let report = again.rewind(n0, false).expect("a rewind after the stop");
        for index in 0..4 {
            assert_eq!(
                std::fs::read(root.join(format!("m/f{index}.rs"))).unwrap(),
                b"v0\n",
                "at {at}: {report:?}"
            );
        }
        assert!(temporaries(&root).is_empty(), "at {at}");
        if !stopped {
            break;
        }
        at += 1;
    }
    assert!(at > 10, "only {at} stop points");
}

/// The journal is on the disk before the first exchange: a rewind stopped
/// right after its first exchange is settled at the next opening, its
/// temporary gone, its write a `Rewind` step.
#[test]
fn a_rewind_stopped_after_its_first_exchange_is_settled() {
    let _reset = Reset(Vec::new());
    let Some((bench, store, run, n0)) = a_run("run_first_exchange", 2) else {
        return;
    };
    let root = bench.folder.clone();
    // 1: the journal; 2: the first judge, right after the first exchange.
    let (stopped, again) = stopped_then_reopened(&store, run, n0, 2);
    assert!(stopped);
    assert!(temporaries(&root).is_empty(), "{:?}", temporaries(&root));
    again.observe().unwrap();
    let last = again.steps().last().cloned().unwrap();
    assert_eq!(last.attribution, Attribution::Rewind, "{last:?}");
}

/// What the rewind keeps is pinned at once: stopped right after keeping
/// the person's version, the store lists it.
#[test]
fn what_a_rewind_keeps_is_pinned_at_once() {
    let _reset = Reset(Vec::new());
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_pin", store.clone()).unwrap();
    begin_call(&run, "c0", "terminal", &[]);
    write(&root, "a.rs", b"v0\n");
    let n0 = end_call(&run, "c0").expect("c0");
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "a.rs", b"v1\n");
    end_call(&run, "c1").expect("c1");
    // Blind: the rewind's snapshot sees nothing new, so the person's
    // version is not the store's, and is kept.
    super::shadow::checked::TEST_SNAPSHOT_FAULT
        .lock()
        .unwrap()
        .insert(root.clone(), super::shadow::checked::SnapshotFault::Blind);
    write(&root, "a.rs", b"the person's\n");
    // 1: the journal; 2: the judge; 3: right after keeping.
    STOPS_PASSED.with(|passed| passed.set(0));
    STOP_AT.with(|stop| stop.set(Some(3)));
    let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = run.rewind(n0, false);
    }))
    .is_err();
    STOP_AT.with(|stop| stop.set(None));
    super::shadow::checked::TEST_SNAPSHOT_FAULT
        .lock()
        .unwrap()
        .remove(&root);
    assert!(stopped);
    let kept = store.kept().unwrap();
    assert!(kept.iter().any(|one| one.name == "a.rs"), "{kept:?}");
}

/// A temporary left in the folder (no journal says what it was) is never
/// recorded as a file, and is named.
#[test]
fn a_stray_temporary_is_never_a_file_and_is_named() {
    let _reset = Reset(Vec::new());
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_stray", store.clone()).unwrap();
    let stray = crate::code::confined::temporary_for("f.rs");
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, &stray, b"a version set aside\n");
    write(&root, "lib.rs", b"fn c1() {}\n");
    let n = end_call(&run, "c1").expect("c1");
    let step = run.steps().into_iter().find(|step| step.n == n).unwrap();
    assert!(!step.files.contains(&stray), "{step:?}");
    assert!(
        run.left_out()
            .iter()
            .any(|left| left.path == stray && left.why == LeftOutWhy::SetAside),
        "{:?}",
        run.left_out()
    );
}

/// N3: an error after the writes returns what was done, not a bare error,
/// and the writes are the rewind's own step.
#[test]
fn an_error_after_the_writes_returns_a_partial_report() {
    let _reset = Reset(Vec::new());
    let Some((bench, _store, run, n0)) = a_run("run_partial_report", 2) else {
        return;
    };
    let root = bench.folder.clone();
    FAIL_RECORD.with(|fail| fail.set(true));
    let report = run.rewind(n0, false).expect("a partial report");
    FAIL_RECORD.with(|fail| fail.set(false));
    assert!(report.interrupted.is_some(), "{report:?}");
    assert!(
        report.restored.contains(&"m/f0.rs".to_string()),
        "{report:?}"
    );
    assert_eq!(std::fs::read(root.join("m/f0.rs")).unwrap(), b"v0\n");
    run.observe().unwrap();
    let last = run.steps().last().cloned().unwrap();
    assert_eq!(last.attribution, Attribution::Rewind, "{last:?}");
}

/// N5 (audit24): a file `a` that became a folder `a/` is put back: the
/// removals go first, the deepest first, and the folder they empty goes.
#[test]
fn removals_go_first_so_a_folder_never_blocks_its_file() {
    let _reset = Reset(Vec::new());
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    write(&root, "a", b"file\n");
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_order", store).unwrap();
    let n0 = run.steps().last().unwrap().n;
    begin_call(&run, "c1", "terminal", &[]);
    std::fs::remove_file(root.join("a")).unwrap();
    write(&root, "a/b/inner.rs", b"inner\n");
    end_call(&run, "c1").expect("c1");
    let report = run.rewind(n0, false).expect("a rewind");
    assert!(root.join("a").is_file(), "{report:?}");
    assert_eq!(std::fs::read(root.join("a")).unwrap(), b"file\n");
    assert!(report.changed_since.is_empty(), "{report:?}");
}

/// A folder in the way that no removal empties is refused, with its reason,
/// never named `changed_since`.
#[test]
fn a_folder_still_in_the_way_is_refused_with_its_reason() {
    let _reset = Reset(Vec::new());
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_in_the_way", store).unwrap();
    begin_call(&run, "c0", "terminal", &[]);
    write(&root, "cfg", b"A\n");
    let n0 = end_call(&run, "c0").expect("c0");
    begin_call(&run, "c1", "terminal", &[]);
    std::fs::remove_file(root.join("cfg")).unwrap();
    write(&root, "cfg/x.rs", b"x\n");
    end_call(&run, "c1").expect("c1");
    write(&root, "cfg/y.rs", b"the person's\n");
    let report = run.rewind(n0, false).expect("a rewind");
    assert_eq!(
        std::fs::read(root.join("cfg/y.rs")).unwrap(),
        b"the person's\n"
    );
    assert_eq!(
        report.refused_reasons.get("cfg").map(String::as_str),
        Some("folder_in_the_way"),
        "{report:?}"
    );
    assert!(
        !report.changed_since.contains(&"cfg".to_string()),
        "{report:?}"
    );
}

/// V: a volume that cannot exchange refuses the whole rewind, before
/// anything is written.
#[test]
fn a_volume_without_an_exchange_refuses_the_rewind_before_writing() {
    let _reset = Reset(Vec::new());
    let Some((bench, _store, run, n0)) = a_run("run_no_swap", 2) else {
        return;
    };
    let root = bench.folder.clone();
    crate::code::confined::TEST_NO_EXCHANGE.with(|cut| cut.set(true));
    let refused = run.rewind(n0, false);
    assert_eq!(
        refused.map(|_| ()).unwrap_err().code,
        "code_timeline_no_exchange"
    );
    assert_eq!(std::fs::read(root.join("m/f0.rs")).unwrap(), b"v1\n");
}

/// V: where a rename that never replaces is refused midway, what was set
/// aside goes back by a plain rename once its name is seen free.
#[test]
fn a_removal_put_back_without_rename_new_comes_back() {
    use crate::code::confined::{New, Old, Root, Verdict};
    let _reset = Reset(Vec::new());
    let bench = bench();
    let root = bench.folder.clone();
    write(&root, "f.rs", b"the person's\n");
    crate::code::confined::TEST_NO_RENAME_NEW.with(|cut| cut.set(true));
    let folder = Root::open(&root).unwrap();
    let side = crate::code::confined::temporary_for("f.rs");
    let replaced = folder
        .replace("f.rs", &side, &New::Missing, 1 << 20, |old: &Old| {
            if *old == Old::Missing {
                Verdict::Keep
            } else {
                Verdict::Undo
            }
        })
        .unwrap();
    assert!(!replaced.stands);
    assert!(replaced.aside.is_none());
    assert_eq!(std::fs::read(root.join("f.rs")).unwrap(), b"the person's\n");
}

/// K: a version kept aside is put back at its name, and what stood there
/// (nothing else holds it) is kept aside in turn.
#[test]
fn restoring_a_kept_version_keeps_what_stands_there() {
    let _reset = Reset(Vec::new());
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    store.snapshot().unwrap();
    let (id, _) = store
        .keep_pinned("f.rs", "100644", b"the kept version\n")
        .unwrap();
    write(&root, "f.rs", b"what stands there, nowhere else\n");
    let (name, saved) = store.restore_kept(&id).unwrap();
    assert_eq!(name, "f.rs");
    assert_eq!(
        std::fs::read(root.join("f.rs")).unwrap(),
        b"the kept version\n"
    );
    let saved = saved.expect("what stood there is kept");
    let kept = store.kept().unwrap();
    assert!(
        kept.iter().any(|one| one.id == saved && one.name == "f.rs"),
        "{kept:?}"
    );
    // And its pins are its own: never under a run, never reused.
    let pins = store
        .git_for_test(&["for-each-ref", "--format=%(refname)"])
        .unwrap();
    assert!(
        pins.contains(&format!("kept/{id}")) && pins.contains(&format!("kept/{saved}")),
        "{pins}"
    );
    assert_ne!(id, saved);
}

/// A chain of `depth` folders, `bottom.rs` at its end, and `top.rs` beside.
fn chain(root: &Path, depth: usize) {
    let mut dir = root.to_path_buf();
    for _ in 0..depth {
        dir.push("a");
    }
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("bottom.rs"), b"deep\n").unwrap();
    std::fs::write(root.join("top.rs"), b"top\n").unwrap();
}

/// D: the walk keeps the descriptor of each folder on its way: one open
/// per folder, never a walk from the root again.
#[test]
fn the_walk_opens_each_folder_once() {
    let _reset = Reset(Vec::new());
    let bench = bench();
    chain(&bench.folder, 120);
    let folder = crate::code::confined::Root::open(&bench.folder).unwrap();
    crate::code::confined::TEST_DIR_OPENS.with(|opens| opens.set(0));
    let survey = folder.survey(
        |_| false,
        1_000_000,
        Instant::now() + Duration::from_secs(60),
    );
    let opens = crate::code::confined::TEST_DIR_OPENS.with(std::cell::Cell::get);
    assert!(!survey.cut);
    assert_eq!(opens, 120, "{opens} opens for 120 folders");
}

/// D: past the walk's depth, the subtree is left out and named, and the
/// snapshot is taken all the same.
#[test]
fn a_chain_past_the_depth_is_named_not_a_failure() {
    crate::code::confined::raise_open_file_limit();
    let _reset = Reset(Vec::new());
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_deep", store.clone()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    chain(&root, crate::code::confined::MAX_DEPTH + 20);
    let n = end_call(&run, "c1").expect("a step");
    let step = run.steps().into_iter().find(|step| step.n == n).unwrap();
    assert!(step.files.contains(&"top.rs".to_string()), "{step:?}");
    let deep = vec!["a"; crate::code::confined::MAX_DEPTH + 1].join("/");
    assert!(
        run.left_out()
            .iter()
            .any(|left| left.path == deep && left.why == LeftOutWhy::NotAdded),
        "{:?}",
        run.left_out()
            .iter()
            .map(|left| left.path.len())
            .collect::<Vec<_>>()
    );
    assert!(!run
        .left_out()
        .iter()
        .any(|left| left.why == LeftOutWhy::Failed));
}

/// Step 0 publishes what it could not record.
#[test]
fn step_zero_publishes_its_left_out() {
    let mut reset = Reset(Vec::new());
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let locked = root.join("locked");
    std::fs::create_dir_all(&locked).unwrap();
    mode(&locked, 0o000);
    reset.0.push((locked, 0o755));
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_zero", store).unwrap();
    assert!(
        run.left_out().iter().any(|left| left.path == "locked"),
        "{:?}",
        run.left_out()
    );
    assert!(run.left_out_of(0).is_some_and(|left| !left.is_empty()));
}

/// The walk's cost by depth (a measurement, `--ignored --nocapture`).
#[test]
#[ignore = "a measurement"]
fn measure_a_deep_walk() {
    // The removal of a chain this deep (`remove_dir_all`, recursive) needs
    // more stack than a test thread has: the walk itself never recurses.
    std::thread::Builder::new()
        .stack_size(512 * 1024 * 1024)
        .spawn(deep_walks)
        .unwrap()
        .join()
        .unwrap();
}

fn deep_walks() {
    use std::io::Write as _;
    crate::code::confined::raise_open_file_limit();
    for depth in [250, 1000, 2000] {
        let bench = bench();
        let mut dir = bench.folder.clone();
        // Made through descriptors: a path this deep is past PATH_MAX.
        let mut fd = std::fs::File::open(&dir).unwrap();
        for _ in 0..depth {
            use std::os::fd::AsRawFd as _;
            let name = std::ffi::CString::new("a").unwrap();
            // SAFETY: mkdirat and openat on a descriptor we own.
            unsafe { libc::mkdirat(fd.as_raw_fd(), name.as_ptr(), 0o755) };
            let next = unsafe {
                libc::openat(
                    fd.as_raw_fd(),
                    name.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY,
                )
            };
            assert!(next >= 0);
            // SAFETY: a fresh descriptor nobody else owns.
            fd = unsafe { std::os::fd::FromRawFd::from_raw_fd(next) };
        }
        dir.push("unused");
        let folder = crate::code::confined::Root::open(&bench.folder).unwrap();
        let started = Instant::now();
        let survey = folder.survey(
            |_| false,
            400_000,
            Instant::now() + Duration::from_secs(300),
        );
        let _ = writeln!(
            std::io::stderr(),
            "MEASURE walk depth={depth} took={:?} cut={} too_deep={}",
            started.elapsed(),
            survey.cut,
            survey.too_deep.len()
        );
    }
}
