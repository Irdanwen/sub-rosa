//! The 33rd pass (audit 32): a renamed repository goes through the rewind
//! like any folder (R3b); a change between calls is a background's while
//! one of the agent's processes lived since the last call (alert 2); a
//! repository of the person's that moved its `HEAD` during a call makes the
//! call's changes there uncertain (U2), and a rewind says when one now
//! differs from its commit (U3); a large file that goes is named (N5).

#![cfg(unix)]

use super::shadow::frozen::LeftOutWhy;
use super::shadow::Store;
use super::tests::{begin_call, bench, end_call, git, write, Bench};
use super::{Attribution, CallEnd, RunTimeline};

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
    write(&lib, "x.rs", b"v1\n");
    git(&lib, &["add", "."])?;
    git(&lib, &["commit", "-qm", "lib"])?;
    Some(())
}

/// R3b: the agent renames a repository of the person's and rewrites a file
/// in it. The rewind moves the folder back, then its files go through the
/// rewind like any other: `x.rs` is v1 on the disk, and the step that
/// records the rewind says what the disk holds.
#[test]
fn a_renamed_repository_goes_through_the_rewind() {
    let Some(bench) = repository() else {
        return;
    };
    with_nested(&bench).expect("a nested repository");
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_r3b", store.clone()).unwrap();
    let n0 = run.steps().last().unwrap().n;
    begin_call(&run, "c1", "terminal", &[]);
    std::fs::rename(root.join("vendor/lib"), root.join("vendor/elsewhere")).unwrap();
    write(&root, "vendor/elsewhere/x.rs", b"the agent's\n");
    end_call(&run, "c1").expect("c1");
    let report = run.rewind(n0, false).expect("a rewind");
    assert_eq!(report.renamed_back, vec!["vendor/elsewhere".to_string()]);
    assert_eq!(
        std::fs::read(root.join("vendor/lib/x.rs")).unwrap(),
        b"v1\n",
        "{report:?}"
    );
    assert!(root.join("vendor/lib/.git/HEAD").exists());
    assert!(!root.join("vendor/elsewhere").exists());
    // What the last step records is what the disk holds.
    let last = run.steps().last().unwrap().clone();
    assert_eq!(last.attribution, Attribution::Rewind);
    assert_eq!(
        store.file_at(&last.tree, "vendor/lib/x.rs").unwrap(),
        Some(b"v1\n".to_vec())
    );
    assert_eq!(
        store.file_at(&last.tree, "vendor/elsewhere/x.rs").unwrap(),
        None
    );
}

/// R3b: the person's edit made in the renamed folder, between two calls, is
/// still theirs once the folder is back at its name.
#[test]
fn the_persons_edit_in_a_renamed_repository_is_kept() {
    let Some(bench) = repository() else {
        return;
    };
    with_nested(&bench).expect("a nested repository");
    let root = bench.folder.clone();
    let run = RunTimeline::start("run_r3b_hand", Store::open(&bench.root, &root).unwrap()).unwrap();
    let n0 = run.steps().last().unwrap().n;
    begin_call(&run, "c1", "terminal", &[]);
    std::fs::rename(root.join("vendor/lib"), root.join("vendor/elsewhere")).unwrap();
    end_call(&run, "c1");
    write(&root, "vendor/elsewhere/x.rs", b"the person's\n");
    run.observe().unwrap();
    let report = run.rewind(n0, true).expect("a rewind");
    assert_eq!(
        std::fs::read(root.join("vendor/lib/x.rs")).unwrap(),
        b"the person's\n",
        "{report:?}"
    );
    assert!(
        report.kept_by_hand.contains(&"vendor/lib/x.rs".to_string()),
        "{report:?}"
    );
}

/// Alert 2: a process a call left running, dead before anything judged the
/// write it made between two calls: that change is the background's
/// (uncertain, kept unless asked), never the person's.
#[test]
fn a_change_after_a_process_lived_is_the_backgrounds() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let run = RunTimeline::start("run_alert2", Store::open(&bench.root, &root).unwrap()).unwrap();
    let n0 = run.steps().last().unwrap().n;
    // A process the call leaves running, which writes after the call and
    // is gone before anything judges that write.
    let mut child = std::process::Command::new("sleep")
        .arg("0.5")
        .spawn()
        .unwrap();
    let pid = child.id();
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "lib.rs", b"fn c1() {}\n");
    run.end(CallEnd {
        call_id: "c1".to_string(),
        tool_name: None,
        background: Some((None, Some(pid))),
    })
    .unwrap()
    .expect("c1");
    write(&root, "out.log", b"written after the call\n");
    child.wait().unwrap();
    run.observe().unwrap();
    let step = run.steps().last().unwrap().clone();
    assert!(step.files.contains(&"out.log".to_string()), "{step:?}");
    assert_eq!(step.attribution, Attribution::Background, "{step:?}");
    let report = run.rewind(n0, false).expect("a rewind");
    assert!(
        report.kept_uncertain.contains(&"out.log".to_string()),
        "{report:?}"
    );
}

/// U2, R1 (34th pass, the pilot's decision): the person checks out another
/// branch of their nested repository while a call is open. Nothing tells it
/// from an agent's commit: the call's changes there are undone by default,
/// the repository named; kept when the rewind is asked to keep them.
#[test]
fn a_checkout_during_a_call_is_named_and_undone() {
    let Some(bench) = repository() else {
        return;
    };
    with_nested(&bench).expect("a nested repository");
    let root = bench.folder.clone();
    let lib = root.join("vendor/lib");
    git(&lib, &["checkout", "-qb", "other"]).expect("branch");
    write(&lib, "x.rs", b"v2\n");
    git(&lib, &["commit", "-qam", "v2"]).expect("commit");
    git(&lib, &["checkout", "-q", "-"]).expect("back");
    let run = RunTimeline::start("run_u2", Store::open(&bench.root, &root).unwrap()).unwrap();
    let n0 = run.steps().last().unwrap().n;
    begin_call(&run, "c1", "terminal", &[]);
    git(&lib, &["checkout", "-q", "other"]).expect("checkout");
    let n1 = end_call(&run, "c1").expect("c1");
    assert!(
        run.reasons().get(&n1).is_some_and(|reasons| reasons
            .iter()
            .any(|r| r.why == LeftOutWhy::RepoMoved && r.path == "vendor/lib")),
        "{:?}",
        run.reasons()
    );
    let kept = run.rewind_with(n0, false, true).expect("a rewind");
    assert_eq!(
        std::fs::read(lib.join("x.rs")).unwrap(),
        b"v2\n",
        "{kept:?}"
    );
    assert!(
        kept.kept_moved_repo
            .contains(&"vendor/lib/x.rs".to_string()),
        "{kept:?}"
    );
    let report = run.rewind(n0, false).expect("a rewind");
    assert_eq!(
        std::fs::read(lib.join("x.rs")).unwrap(),
        b"v1\n",
        "{report:?}"
    );
    assert_eq!(report.moved_repos, vec!["vendor/lib".to_string()]);
    assert!(
        report
            .moved_repos_note
            .as_deref()
            .is_some_and(|note| note.contains("vendor/lib")),
        "{report:?}"
    );
}

/// U3: the person commits the agent's change between two calls; a rewind
/// of the call gives the file back, and says the repository now differs
/// from its commit.
#[test]
fn a_rewind_under_a_commit_says_so() {
    let Some(bench) = repository() else {
        return;
    };
    with_nested(&bench).expect("a nested repository");
    let root = bench.folder.clone();
    let lib = root.join("vendor/lib");
    let run = RunTimeline::start("run_u3", Store::open(&bench.root, &root).unwrap()).unwrap();
    let n0 = run.steps().last().unwrap().n;
    begin_call(&run, "c1", "terminal", &[]);
    write(&lib, "x.rs", b"the agent's\n");
    end_call(&run, "c1").expect("c1");
    git(&lib, &["commit", "-qam", "keep it"]).expect("commit");
    run.observe().unwrap();
    let report = run.rewind(n0, false).expect("a rewind");
    assert_eq!(
        std::fs::read(lib.join("x.rs")).unwrap(),
        b"v1\n",
        "{report:?}"
    );
    assert_eq!(report.differs_from_commit, vec!["vendor/lib".to_string()]);
    assert!(
        report
            .differs_from_commit_note
            .as_deref()
            .is_some_and(|note| note.contains("vendor/lib")),
        "{report:?}"
    );
}

/// U3: a rewind that leaves a repository as its commit says nothing.
#[test]
fn a_rewind_back_to_the_commit_says_nothing() {
    let Some(bench) = repository() else {
        return;
    };
    with_nested(&bench).expect("a nested repository");
    let root = bench.folder.clone();
    let lib = root.join("vendor/lib");
    let run = RunTimeline::start("run_u3b", Store::open(&bench.root, &root).unwrap()).unwrap();
    let n0 = run.steps().last().unwrap().n;
    begin_call(&run, "c1", "terminal", &[]);
    write(&lib, "x.rs", b"the agent's\n");
    end_call(&run, "c1").expect("c1");
    let report = run.rewind(n0, false).expect("a rewind");
    assert_eq!(std::fs::read(lib.join("x.rs")).unwrap(), b"v1\n");
    assert!(report.differs_from_commit.is_empty(), "{report:?}");
}

/// N5: a file over the size threshold (never recorded) the agent deletes,
/// in a nested repository as anywhere: the step names it.
#[test]
fn a_large_file_that_goes_is_named() {
    let Some(bench) = repository() else {
        return;
    };
    with_nested(&bench).expect("a nested repository");
    let root = bench.folder.clone();
    let size = usize::try_from(super::shadow::MAX_UNTRACKED_BYTES).unwrap() + 1024;
    write(&root, "vendor/lib/data.bin", &vec![7u8; size]);
    let run = RunTimeline::start("run_n5", Store::open(&bench.root, &root).unwrap()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    std::fs::remove_file(root.join("vendor/lib/data.bin")).unwrap();
    let n1 = end_call(&run, "c1").expect("a step that names it");
    assert!(
        run.reasons().get(&n1).is_some_and(|reasons| reasons
            .iter()
            .any(|r| r.why == LeftOutWhy::Large && r.path == "vendor/lib/data.bin")),
        "{:?}",
        run.reasons()
    );
    assert!(
        run.left_out_of(n1).is_some_and(|left| left
            .iter()
            .any(|l| l.why == LeftOutWhy::Large && l.path == "vendor/lib/data.bin")),
        "{:?}",
        run.left_out_of(n1)
    );
}

/// Cost (7): a file is not given to git again while its `lstat` is the one
/// the index recorded. A write that keeps the size and puts the mtime back
/// still changes the ctime: it is recorded.
#[test]
fn a_write_that_hides_its_mtime_is_still_recorded() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    write(&root, "a.txt", b"aaaa\n");
    let store = Store::open(&bench.root, &root).unwrap();
    store.snapshot().unwrap();
    let old = std::fs::metadata(root.join("a.txt"))
        .unwrap()
        .modified()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    // A snapshot that sees it unchanged (not racy any more).
    store.snapshot().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    write(&root, "a.txt", b"bbbb\n");
    std::fs::File::options()
        .write(true)
        .open(root.join("a.txt"))
        .unwrap()
        .set_modified(old)
        .unwrap();
    let tree = store.snapshot().unwrap();
    assert_eq!(
        store.file_at(&tree, "a.txt").unwrap(),
        Some(b"bbbb\n".to_vec())
    );
}

/// The cost of a call's end with one nested repository of 20,000 files
/// (run by hand: `--ignored`, alone: the git count is the process's).
#[test]
#[ignore = "a measurement"]
fn measure_a_large_nested_repository() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let lib = root.join("vendor/big");
    std::fs::create_dir_all(&lib).unwrap();
    git(&lib, &["init", "-q"]).expect("git init");
    for folder in 0..200 {
        let dir = lib.join(format!("d{folder:03}"));
        std::fs::create_dir_all(&dir).unwrap();
        for file in 0..100 {
            std::fs::write(dir.join(format!("f{file:03}.rs")), b"fn f() {}\n").unwrap();
        }
    }
    let started = std::time::Instant::now();
    let run = RunTimeline::start("run_big", Store::open(&bench.root, &root).unwrap()).unwrap();
    eprintln!("MEASURE big: start {:?}", started.elapsed());
    let commands =
        || crate::code::repo_git::GIT_COMMANDS.load(std::sync::atomic::Ordering::Relaxed);
    for call in 0..5 {
        let id = format!("c{call}");
        begin_call(&run, &id, "terminal", &[]);
        write(
            &lib,
            "d000/f000.rs",
            format!("fn c{call}() {{}}\n").as_bytes(),
        );
        let before = commands();
        let started = std::time::Instant::now();
        end_call(&run, &id).expect("a step");
        eprintln!(
            "MEASURE big: call end {:?}, {} git",
            started.elapsed(),
            commands() - before
        );
    }
}
