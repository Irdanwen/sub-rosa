//! The 32nd pass (audit 31): a nested repository is one folder of files
//! like any other, only its `.git` apart (écart 1); a `.git` is the run's
//! only when it is new as an entry (R1) and appeared in a call's window
//! (écart 2); each git folder has its own budget (R2); a rename back is
//! verified again and made after every refusal (R3); confirming says what it
//! adopts (E6).

#![cfg(unix)]

use super::rewind::BEFORE_RENAMES;
use super::shadow::frozen::LeftOutWhy;
use super::shadow::Store;
use super::tests::{begin_call, bench, end_call, git, write, Bench};
use super::{Attribution, RunTimeline};

fn repository() -> Option<Bench> {
    let bench = bench();
    git(&bench.folder, &["init", "-q"])?;
    write(&bench.folder, "lib.rs", b"fn honest() {}\n");
    git(&bench.folder, &["add", "."])?;
    git(&bench.folder, &["commit", "-qm", "start"])?;
    Some(bench)
}

fn with_nested(bench: &Bench) -> Option<()> {
    let lib = bench.folder.join("vendor/lib");
    std::fs::create_dir_all(&lib).unwrap();
    git(&lib, &["init", "-q"])?;
    write(&lib, "x.rs", b"committed\n");
    git(&lib, &["add", "."])?;
    git(&lib, &["commit", "-qm", "lib"])?;
    Some(())
}

/// Puts the test switch back.
struct Reset;

impl Drop for Reset {
    fn drop(&mut self) {
        BEFORE_RENAMES.with(|hook| *hook.borrow_mut() = None);
    }
}

/// Écart 1: what the agent changes in a repository of the person's is the
/// call's, recorded like any file, and undone by a rewind; its `.git` is
/// never touched.
#[test]
fn a_nested_repository_is_a_folder_of_files() {
    let Some(bench) = repository() else {
        return;
    };
    with_nested(&bench).expect("a nested repository");
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_unified", store).unwrap();
    let n0 = run.steps().last().unwrap().n;
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "vendor/lib/x.rs", b"the agent's\n");
    write(&root, "vendor/lib/new.rs", b"new\n");
    let n1 = end_call(&run, "c1").expect("c1");
    let step = run.steps().into_iter().find(|step| step.n == n1).unwrap();
    assert_eq!(step.attribution, Attribution::Tool);
    assert!(
        step.files.contains(&"vendor/lib/x.rs".to_string()),
        "{step:?}"
    );
    assert!(
        step.files.contains(&"vendor/lib/new.rs".to_string()),
        "{step:?}"
    );
    run.rewind(n0, false).expect("a rewind");
    assert_eq!(
        std::fs::read(root.join("vendor/lib/x.rs")).unwrap(),
        b"committed\n"
    );
    assert!(!root.join("vendor/lib/new.rs").exists());
    assert!(root.join("vendor/lib/.git/HEAD").exists());
}

/// Écart 1: what the person does in their repository between two calls is
/// theirs, kept by a rewind.
#[test]
fn the_persons_edit_in_a_nested_repository_is_kept() {
    let Some(bench) = repository() else {
        return;
    };
    with_nested(&bench).expect("a nested repository");
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_unified_hand", store).unwrap();
    let n0 = run.steps().last().unwrap().n;
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "lib.rs", b"fn c1() {}\n");
    end_call(&run, "c1").expect("c1");
    write(&root, "vendor/lib/x.rs", b"the person's\n");
    run.observe().unwrap();
    let report = run.rewind(n0, false).expect("a rewind");
    assert!(
        report.kept_by_hand.contains(&"vendor/lib/x.rs".to_string()),
        "{report:?}"
    );
    assert_eq!(
        std::fs::read(root.join("vendor/lib/x.rs")).unwrap(),
        b"the person's\n"
    );
    assert_eq!(
        std::fs::read(root.join("lib.rs")).unwrap(),
        b"fn honest() {}\n"
    );
}

/// R1, B1 (33rd pass): the person's `.git`, moved by the agent out of a
/// folder the walk skips into a new folder: a rewind never takes a `.git`
/// away, whatever its birth says. Named, left in place.
#[test]
fn a_git_moved_from_a_skipped_folder_is_never_the_runs() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let pkg = root.join("node_modules/pkg");
    std::fs::create_dir_all(&pkg).unwrap();
    git(&pkg, &["init", "-q"]).expect("git init");
    write(&pkg, "index.js", b"module.exports = 1;\n");
    std::thread::sleep(std::time::Duration::from_millis(20));
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_r1", store).unwrap();
    let n0 = run.steps().last().unwrap().n;
    begin_call(&run, "c1", "terminal", &[]);
    std::fs::create_dir_all(root.join("tools")).unwrap();
    std::fs::rename(pkg.join(".git"), root.join("tools/.git")).unwrap();
    end_call(&run, "c1");
    run.observe().unwrap();
    let report = run.rewind(n0, true).expect("a rewind");
    assert!(
        report.foreign_git.contains(&"tools/.git".to_string()),
        "{report:?}"
    );
    assert!(root.join("tools/.git/HEAD").exists(), "{report:?}");
}

/// R1: the same out of a folder whose name is not UTF-8 (never listed, so
/// never seen): never taken away.
#[test]
fn a_git_moved_from_a_folder_not_named_in_utf8_is_never_the_runs() {
    use std::os::unix::ffi::OsStrExt;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let odd = root.join(std::ffi::OsStr::from_bytes(b"odd\xff"));
    if std::fs::create_dir_all(&odd).is_err() {
        // A file system that refuses the name (APFS does): nothing to
        // prove here. Linux CI takes it.
        return;
    }
    git(&odd, &["init", "-q"]).expect("git init");
    std::thread::sleep(std::time::Duration::from_millis(20));
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_r1_utf8", store).unwrap();
    let n0 = run.steps().last().unwrap().n;
    begin_call(&run, "c1", "terminal", &[]);
    std::fs::create_dir_all(root.join("tools")).unwrap();
    std::fs::rename(odd.join(".git"), root.join("tools/.git")).unwrap();
    end_call(&run, "c1");
    run.observe().unwrap();
    let report = run.rewind(n0, true).expect("a rewind");
    assert!(
        report.foreign_git.contains(&"tools/.git".to_string()),
        "{report:?}"
    );
    assert!(root.join("tools/.git/HEAD").exists(), "{report:?}");
}

/// Écart 2: a `.git` made between two calls is kept, named (a rewind never
/// takes one away).
#[test]
fn a_git_made_between_two_calls_is_kept() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_hand_git", store).unwrap();
    let n0 = run.steps().last().unwrap().n;
    begin_call(&run, "c0", "terminal", &[]);
    write(&root, "lib.rs", b"fn c0() {}\n");
    end_call(&run, "c0").expect("c0");
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::create_dir_all(root.join("proj")).unwrap();
    git(&root.join("proj"), &["init", "-q"]).expect("git init");
    run.observe().unwrap();
    let report = run.rewind(n0, true).expect("a rewind");
    assert!(
        report.foreign_git.contains(&"proj/.git".to_string()),
        "{report:?}"
    );
    assert!(root.join("proj/.git/HEAD").exists());
}

/// R2: a git folder full of hooks never hides another's: each has its own
/// budget, the person's read first.
#[test]
fn each_git_folder_has_its_own_budget() {
    let Some(bench) = repository() else {
        return;
    };
    with_nested(&bench).expect("a nested repository");
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_r2", store).unwrap();
    begin_call(&run, "c0", "terminal", &[]);
    for index in 0..(super::shadow::print::EXEC_CAP + 100) {
        std::fs::write(root.join(format!(".git/hooks/h{index}")), b"").unwrap();
    }
    end_call(&run, "c0");
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "vendor/lib/.git/hooks/post-checkout", b"#!/bin/sh\n");
    let n1 = end_call(&run, "c1").expect("c1");
    assert!(
        run.left_out_of(n1).is_some_and(|left_out| left_out
            .iter()
            .any(|l| l.why == LeftOutWhy::GitChanged
                && l.path == "vendor/lib/.git/hooks/post-checkout")),
        "{:?} {:?}",
        run.reasons(),
        run.left_out_of(n1)
    );
}

/// R2: past the whole budget, every git folder left is named unread.
#[test]
fn past_the_whole_budget_every_git_folder_left_is_named() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let per = 20;
    let folders = super::shadow::print::EXEC_CAP / per + 40;
    for tree in 0..folders {
        for hook in 0..per {
            write(
                &root,
                &format!(".git/worktrees/w{tree:04}/hooks/h{hook}"),
                b"",
            );
        }
    }
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_r2b", store).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "lib.rs", b"fn c1() {}\n");
    let n1 = end_call(&run, "c1").expect("c1");
    let last = format!(".git/worktrees/w{:04}/hooks/", folders - 1);
    assert!(
        run.left_out_of(n1).is_some_and(|left_out| left_out
            .iter()
            .any(|l| l.why == LeftOutWhy::GitChanged && l.path == last)),
        "{last}: {:?}",
        run.reasons().get(&n1)
    );
}

/// R3: the `.git` of a renamed repository is verified again just before the
/// move back: one swapped since refuses the rewind, nothing moved.
#[test]
fn a_rename_back_verifies_its_git_again() {
    let _reset = Reset;
    let Some(bench) = repository() else {
        return;
    };
    with_nested(&bench).expect("a nested repository");
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_r3", store).unwrap();
    let n0 = run.steps().last().unwrap().n;
    begin_call(&run, "c1", "terminal", &[]);
    std::fs::rename(root.join("vendor/lib"), root.join("vendor/away")).unwrap();
    write(&root, "lib.rs", b"fn c1() {}\n");
    end_call(&run, "c1").expect("c1");
    let away = root.join("vendor/away");
    BEFORE_RENAMES.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            std::fs::rename(away.join(".git"), away.join(".git-real")).unwrap();
            git(&away, &["init", "-q"]).expect("git init");
        }));
    });
    let refused = run.rewind(n0, false).map(|_| ()).unwrap_err();
    assert_eq!(refused.code, "code_timeline_git_moved");
    assert!(!root.join("vendor/lib").exists());
    assert_eq!(std::fs::read(root.join("lib.rs")).unwrap(), b"fn c1() {}\n");
}

/// R3: the rename back comes after every refusal: a rewind refused for
/// another reason moves nothing.
#[test]
fn a_rename_back_comes_after_every_refusal() {
    let Some(bench) = repository() else {
        return;
    };
    with_nested(&bench).expect("a nested repository");
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_r3b", store.clone()).unwrap();
    let n0 = run.steps().last().unwrap().n;
    begin_call(&run, "c1", "terminal", &[]);
    std::fs::rename(root.join("vendor/lib"), root.join("vendor/away")).unwrap();
    end_call(&run, "c1");
    std::fs::create_dir_all(store.dir().join("rewinds")).unwrap();
    std::fs::write(store.dir().join("rewinds/broken.json"), b"{ not json").unwrap();
    let refused = run.rewind(n0, false).map(|_| ()).unwrap_err();
    assert_eq!(refused.code, "code_timeline_journal_unreadable");
    assert!(root.join("vendor/away/.git/HEAD").exists());
    assert!(!root.join("vendor/lib").exists());
}

/// E6: the message asking to confirm says where the kept repository went,
/// and that confirming adopts the `.git` at each name now.
#[test]
fn confirming_says_what_it_adopts() {
    let Some(bench) = repository() else {
        return;
    };
    with_nested(&bench).expect("a nested repository");
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_e6", store).unwrap();
    let n0 = run.steps().last().unwrap().n;
    begin_call(&run, "c1", "terminal", &[]);
    std::fs::rename(root.join("vendor/lib"), root.join("vendor/away")).unwrap();
    std::fs::create_dir_all(root.join("vendor/lib")).unwrap();
    git(&root.join("vendor/lib"), &["init", "-q"]).expect("git init");
    end_call(&run, "c1");
    let refused = run.rewind(n0, false).map(|_| ()).unwrap_err();
    assert_eq!(refused.code, "code_timeline_git_moved");
    // Where the kept repository went, named from its place.
    assert!(
        refused.message.contains("vendor/lib is now at vendor/away"),
        "{}",
        refused.message
    );
    assert!(refused.message.contains("adopts"), "{}", refused.message);
}
