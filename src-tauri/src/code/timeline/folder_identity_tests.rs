//! The 28th pass (audit 27): every git folder's identity is kept by
//! folder, read once, never taken again in silence (V2); a nested
//! repository's `.git` has its own (W2); the print follows every git folder
//! git resolves (W3, W6); `settle` writes through the fence (JS); a change
//! to what git runs is one reason per git folder (N).

#![cfg(unix)]

use std::path::Path;

use super::git_identity_tests::git_changed;
use super::shadow::frozen::LeftOutWhy;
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

fn named(run: &RunTimeline, path: &str, why: LeftOutWhy) -> bool {
    run.left_out()
        .iter()
        .any(|left| left.path == path && left.why == why)
}

fn tree_names(store: &Store, run: &RunTimeline) -> Vec<String> {
    let step = run.steps().last().cloned().unwrap();
    store
        .diff("4b825dc642cb6eb9a060e54bf8d69288fbee4904", &step.tree)
        .unwrap()
        .into_keys()
        .collect()
}

/// The agent moves the person's `.git` aside and makes a valid repository
/// of its own at `.git` (`git init`).
fn swap_for_a_valid_fake(root: &Path) {
    std::fs::rename(root.join(".git"), root.join(".git-real")).unwrap();
    git(root, &["init", "-q"]).expect("git init");
    write(root, ".git/payload.sh", b"evil\n");
}

/// V2: a store and a run an earlier version made (no identity kept for
/// the folder, none frozen by the run), opened after a swap: the folder is
/// unverified, never the fake taken in silence; the person confirms once
/// the real one is back, and the rewind works.
#[test]
fn a_run_from_before_pass_27_reopened_after_a_swap_is_unverified() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_old", store.clone()).unwrap();
    let n0 = run.steps().last().unwrap().n;
    let steps = run.steps();
    drop(run);
    // What an earlier version left: no identity for the folder, and a
    // frozen record without its `g` line.
    std::fs::remove_file(store.dir().join("git-identities")).unwrap();
    let frozen = store.dir().join("frozen/run-run_old");
    let kept: Vec<u8> = std::fs::read(&frozen)
        .unwrap()
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty() && !entry.starts_with(b"g "))
        .flat_map(|entry| entry.iter().copied().chain([0]))
        .collect();
    std::fs::write(&frozen, kept).unwrap();
    swap_for_a_valid_fake(&root);
    let again = Store::open(&bench.root, &root).unwrap().for_run("run_old");
    assert_eq!(again.git_identity(), None, "{:?}", again.git_known());
    let run = RunTimeline::with_steps("run_old", again.clone(), steps).unwrap();
    run.observe().unwrap();
    assert!(
        named(&run, ".git", LeftOutWhy::GitUnverified),
        "{:?}",
        run.left_out()
    );
    let last = run.steps().last().unwrap().n;
    assert!(
        run.reasons()
            .get(&last)
            .is_some_and(|r| r.iter().any(|r| r.partial)),
        "{:?}",
        run.reasons()
    );
    let refused = run.rewind(n0, true).map(|_| ()).unwrap_err();
    assert_eq!(refused.code, "code_timeline_git_unverified");
    assert!(
        refused.message.contains("confirm-git"),
        "{}",
        refused.message
    );
    assert!(root.join(".git-real/HEAD").exists());
    // The person puts their repository back and confirms it.
    std::fs::remove_dir_all(root.join(".git")).unwrap();
    std::fs::rename(root.join(".git-real"), root.join(".git")).unwrap();
    run.confirm_git().unwrap();
    run.observe().unwrap();
    assert!(
        !named(&run, ".git", LeftOutWhy::GitUnverified),
        "{:?}",
        run.left_out()
    );
    run.rewind(n0, false).expect("a rewind once confirmed");
}

/// V2: a new run opened after a move made during an earlier run keeps the
/// folder's identity: the fake is not the repository, the real one is
/// named where it stands, nothing of it enters the tree.
#[test]
fn a_new_run_after_a_move_keeps_the_folders_identity() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let first = Store::open(&bench.root, &root).unwrap();
    drop(RunTimeline::start("run_first", first).unwrap());
    swap_for_a_valid_fake(&root);
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_second", store.clone()).unwrap();
    let n0 = run.steps().last().unwrap().n;
    assert!(
        named(&run, ".git-real", LeftOutWhy::GitMoved),
        "{:?}",
        run.left_out()
    );
    assert!(
        named(&run, ".git", LeftOutWhy::InsideGit),
        "{:?}",
        run.left_out()
    );
    assert!(
        tree_names(&store, &run)
            .iter()
            .all(|name| !name.starts_with(".git-real")),
        "{:?}",
        tree_names(&store, &run)
    );
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "lib.rs", b"fn c1() {}\n");
    end_call(&run, "c1").expect("c1");
    let refused = run.rewind(n0, true).map(|_| ()).unwrap_err();
    assert_eq!(refused.code, "code_timeline_git_moved");
    assert!(
        refused.message.contains("confirm-git"),
        "{}",
        refused.message
    );
    assert!(root.join(".git-real/HEAD").exists());
}

/// V2: confirming takes the repository as it stands now, explicitly; the
/// folder's rewind works again, and the identity changed only then.
#[test]
fn confirming_takes_the_repository_as_it_stands() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_confirm", store.clone()).unwrap();
    let before = store.git_identity().unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    std::fs::rename(root.join(".git"), root.join("../elsewhere-git")).unwrap();
    git(&root, &["init", "-q"]).expect("git init");
    write(&root, "lib.rs", b"fn c1() {}\n");
    end_call(&run, "c1").expect("c1");
    assert!(
        named(&run, ".git", LeftOutWhy::GitMoved),
        "{:?}",
        run.left_out()
    );
    // Reopening never takes the new one in silence.
    let reopened = Store::open(&bench.root, &root).unwrap();
    assert_eq!(reopened.git_identity(), Some(before));
    let known = run.confirm_git().unwrap();
    assert_ne!(known.top, Some(before));
    run.observe().unwrap();
    assert!(
        !named(&run, ".git", LeftOutWhy::GitMoved),
        "{:?}",
        run.left_out()
    );
    assert!(
        !named(&run, ".git", LeftOutWhy::InsideGit),
        "{:?}",
        run.left_out()
    );
    assert_eq!(
        Store::open(&bench.root, &root).unwrap().git_identity(),
        known.top
    );
}

/// A repository nested at `vendor/lib` before the run starts.
fn with_nested(bench: &Bench) -> Option<()> {
    let lib = bench.folder.join("vendor/lib");
    std::fs::create_dir_all(&lib).unwrap();
    git(&lib, &["init", "-q"])?;
    write(&lib, "lib.c", b"int lib;\n");
    git(&lib, &["add", "."])?;
    git(&lib, &["commit", "-qm", "lib"])?;
    Some(())
}

/// W2: a nested repository's `.git` moved within it is named where it
/// stands, never recorded, and a rewind with the uncertain changes is
/// refused: nothing of the nested repository goes.
#[test]
fn a_nested_repository_s_git_moved_is_named_and_never_taken() {
    let Some(bench) = repository() else {
        return;
    };
    with_nested(&bench).expect("a nested repository");
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_nested", store.clone()).unwrap();
    let n0 = run.steps().last().unwrap().n;
    assert!(
        store.git_known().nested.contains_key("vendor/lib"),
        "{:?}",
        store.git_known()
    );
    begin_call(&run, "c1", "terminal", &[]);
    std::fs::rename(root.join("vendor/lib/.git"), root.join("vendor/lib/.gitx")).unwrap();
    write(&root, "lib.rs", b"fn c1() {}\n");
    end_call(&run, "c1").expect("c1");
    // Its folder is a folder of files (32nd pass): the walk meets its
    // `.git` under the new name, by its identity, and names it there.
    assert!(
        named(&run, "vendor/lib/.gitx", LeftOutWhy::GitMoved),
        "{:?}",
        run.left_out()
    );
    assert!(
        tree_names(&store, &run)
            .iter()
            .all(|name| !name.starts_with("vendor/lib/.gitx")),
        "{:?}",
        tree_names(&store, &run)
    );
    let refused = run.rewind(n0, true).map(|_| ()).unwrap_err();
    assert_eq!(refused.code, "code_timeline_git_moved");
    assert!(root.join("vendor/lib/.gitx/HEAD").exists());
    assert_eq!(std::fs::read(root.join("lib.rs")).unwrap(), b"fn c1() {}\n");
}

/// W2: a nested repository renamed whole is still a repository, named
/// where the agent put it. Its files are recorded under that name (33rd
/// pass: what changes in it is seen), its `.git` never.
#[test]
fn a_nested_repository_renamed_whole_stays_a_repository() {
    let Some(bench) = repository() else {
        return;
    };
    with_nested(&bench).expect("a nested repository");
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_renamed", store.clone()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    std::fs::rename(root.join("vendor/lib"), root.join("vendor/lib2")).unwrap();
    end_call(&run, "c1");
    run.observe().unwrap();
    assert!(
        // Named where the agent put it (31st pass): its name is never
        // taken from there, and a rewind moves it back.
        run.left_out()
            .iter()
            .any(|l| l.why == LeftOutWhy::GitMoved && l.path == "vendor/lib2"),
        "{:?}",
        run.left_out()
    );
    let names = tree_names(&store, &run);
    assert!(
        names.iter().any(|name| name == "vendor/lib2/lib.c"),
        "{names:?}"
    );
    assert!(
        names.iter().all(|name| !name.contains(".git/")),
        "{names:?}"
    );
    assert!(store.git_known().nested.contains_key("vendor/lib"));
}

/// W3: a submodule's git folder under `modules/` (nested to any depth) and
/// a worktree's `config.worktree` are printed.
#[test]
fn modules_and_worktrees_are_printed() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    write(&root, ".git/modules/sub/HEAD", b"ref: refs/heads/main\n");
    write(
        &root,
        ".git/modules/sub/modules/deep/HEAD",
        b"ref: refs/heads/main\n",
    );
    write(&root, ".git/worktrees/w/HEAD", b"ref: refs/heads/w\n");
    write(&root, ".git/worktrees/w/config.worktree", b"\n");
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_modules", store).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(
        &root,
        ".git/modules/sub/hooks/post-checkout",
        b"#!/bin/sh\n",
    );
    let n1 = end_call(&run, "c1").expect("c1");
    assert!(
        git_changed(
            &run,
            n1,
            ".git/modules/sub",
            ".git/modules/sub/hooks/post-checkout"
        ),
        "{:?} {:?}",
        run.reasons(),
        run.left_out_of(n1)
    );
    begin_call(&run, "c2", "terminal", &[]);
    write(&root, ".git/modules/sub/modules/deep/config", b"[core]\n");
    let n2 = end_call(&run, "c2").expect("c2");
    assert!(
        git_changed(
            &run,
            n2,
            ".git/modules/sub/modules/deep",
            ".git/modules/sub/modules/deep/config"
        ),
        "{:?} {:?}",
        run.reasons(),
        run.left_out_of(n2)
    );
    begin_call(&run, "c3", "terminal", &[]);
    write(
        &root,
        ".git/worktrees/w/config.worktree",
        b"[core]\nhooksPath=/x\n",
    );
    let n3 = end_call(&run, "c3").expect("c3");
    assert!(
        git_changed(
            &run,
            n3,
            ".git/worktrees/w",
            ".git/worktrees/w/config.worktree"
        ),
        "{:?} {:?}",
        run.reasons(),
        run.left_out_of(n3)
    );
}

/// W3: the folder a nested repository's `gitdir:` file leads to, inside
/// the repository, is printed.
#[test]
fn a_gitdir_target_is_printed() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    write(&root, "store/sub.git/HEAD", b"ref: refs/heads/main\n");
    write(&root, "store/sub.git/config", b"[core]\n");
    write(&root, "sub/.git", b"gitdir: ../store/sub.git\n");
    write(&root, "sub/a.c", b"a\n");
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_gitdir", store).unwrap();
    run.observe().unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "store/sub.git/hooks/pre-push", b"#!/bin/sh\n");
    let n1 = end_call(&run, "c1").expect("c1");
    assert!(
        git_changed(&run, n1, "store/sub.git", "store/sub.git/hooks/pre-push"),
        "{:?} {:?}",
        run.reasons(),
        run.left_out_of(n1)
    );
}

/// W6: `objects/info/alternates` is printed.
#[test]
fn alternates_are_printed() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_alternates", store).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(
        &root,
        ".git/objects/info/alternates",
        b"/tmp/elsewhere/objects\n",
    );
    let n1 = end_call(&run, "c1").expect("c1");
    assert!(
        git_changed(&run, n1, ".git", ".git/objects/info/alternates"),
        "{:?} {:?}",
        run.reasons(),
        run.left_out_of(n1)
    );
}

/// N: many changes in one git folder are one reason, and at most fifty
/// paths named.
#[test]
fn changes_to_what_git_runs_are_one_reason_per_git_folder() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_grouped", store).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    for index in 0..80 {
        write(&root, &format!(".git/hooks/h{index}"), b"#!/bin/sh\n");
    }
    let n1 = end_call(&run, "c1").expect("c1");
    let reasons: Vec<_> = run.reasons()[&n1]
        .iter()
        .filter(|r| r.why == LeftOutWhy::GitChanged)
        .map(|r| r.path.clone())
        .collect();
    assert_eq!(reasons, vec![".git".to_string()]);
    let detail = run
        .left_out_of(n1)
        .unwrap()
        .iter()
        .filter(|l| l.why == LeftOutWhy::GitChanged)
        .count();
    assert_eq!(detail, super::shadow::print::DETAIL_CAP);
}

/// JS: `settle` writes through the fence: a temporary whose way goes
/// through a known git folder is left in place and named.
#[test]
fn settle_never_writes_through_a_git_folder() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    write(&root, "tools/hook.sh", b"#!/bin/sh\n");
    let store = Store::open(&bench.root, &root).unwrap();
    let side = crate::code::confined::temporary_for("hook.sh");
    let content = b"what the store expects\n";
    let journal = super::journal::Journal {
        id: "j1".to_string(),
        run: "run_js".to_string(),
        to: 0,
        before: "4b825dc642cb6eb9a060e54bf8d69288fbee4904".to_string(),
        after: "4b825dc642cb6eb9a060e54bf8d69288fbee4904".to_string(),
        entries: vec![super::journal::Entry {
            name: "tools/hook.sh".to_string(),
            on_disk: "tools/hook.sh".to_string(),
            side: side.clone(),
            before: Some(super::journal::blob_sha(content)),
            after: None,
        }],
        renamed: Vec::new(),
    };
    journal.write(&store).unwrap();
    std::fs::remove_dir_all(root.join("tools")).unwrap();
    std::fs::rename(root.join(".git"), root.join("tools")).unwrap();
    std::fs::write(root.join("tools").join(&side), content).unwrap();
    let named = super::journal::settle(&store);
    assert!(root.join("tools").join(&side).exists(), "{named:?}");
    assert!(named.contains(&format!("tools/{side}")), "{named:?}");
}

/// JS: no opening of the folder in the timeline writes, but the fenced one
/// (`Store::fenced_root`): every other is a `ReadRoot`.
#[test]
fn the_timeline_writes_only_through_the_fence() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/code/timeline");
    let mut writers = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".rs") || name.ends_with("tests.rs") {
            continue;
        }
        let text = std::fs::read_to_string(entry.path()).unwrap();
        let count = text.matches("Root::open(").count() - text.matches("ReadRoot::open(").count();
        if count > 0 {
            writers.push((name, count));
        }
    }
    let parent = std::fs::read_to_string(dir.with_extension("rs")).unwrap();
    let parent_count =
        parent.matches("Root::open(").count() - parent.matches("ReadRoot::open(").count();
    assert_eq!(parent_count, 0);
    assert_eq!(
        writers,
        vec![("shadow_git.rs".to_string(), 1)],
        "{writers:?}"
    );
}
