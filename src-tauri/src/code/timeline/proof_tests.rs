//! The 29th pass (audit 28): never "verified" without an identity (V2); a
//! nested repository's identity follows a new path only on a proved rename
//! (A1c); only the repositories that predate the run, or were confirmed,
//! hold its rewind (DoS); the print has a budget every read counts in, and
//! the snapshot's deadline (B, N).

#![cfg(unix)]

use super::shadow::frozen::LeftOutWhy;
use super::shadow::git::{known_at_open, GitKnown};
use super::shadow::print::{grouped, GitPrint};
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

/// Exactly one of: an identity, the recorded fact of no repository,
/// unverified.
fn one_state(known: &GitKnown) -> bool {
    [known.top.is_some(), known.no_repository, known.unverified]
        .iter()
        .filter(|held| **held)
        .count()
        == 1
}

/// V2: every branch of `known_at_open` keeps the invariant, and none says
/// "verified" without an identity, except the recorded fact that the folder
/// was in no repository when first seen.
#[test]
fn opening_never_says_verified_without_an_identity() {
    let Some(bench) = repository() else {
        return;
    };
    let folder = bench.folder.clone();
    let location = crate::code::repo_git::locate(&folder).expect("a repository");
    let gone = crate::code::repo_git::Location {
        toplevel: folder.clone(),
        git_dir: folder.join("no-such-git"),
        common_dir: folder.join("no-such-git"),
    };
    let scratch = bench.root.parent().unwrap().join("known");
    let at = |name: &str| {
        let dir = scratch.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    };
    let kept = |name: &str, bytes: &[u8]| {
        let dir = at(name);
        std::fs::write(dir.join("git-identities"), bytes).unwrap();
        dir
    };
    let fresh = |name: &str| scratch.join(name);
    // A record that holds the identity.
    let first = known_at_open(&fresh("new_repo"), false, &folder, Some(&location));
    assert!(first.top.is_some() && one_state(&first), "{first:?}");
    let again = known_at_open(&fresh("new_repo"), true, &folder, None);
    assert_eq!(again.top, first.top);
    let cases: Vec<(&str, GitKnown, &str)> = vec![
        (
            "kept: none",
            known_at_open(&kept("none", b"none\0"), true, &folder, Some(&location)),
            "none",
        ),
        (
            "kept: unverified",
            known_at_open(
                &kept("unv", b"unverified\0"),
                true,
                &folder,
                Some(&location),
            ),
            "unverified",
        ),
        (
            "kept: unreadable",
            known_at_open(
                &kept("bad", b"\xff\xfe junk"),
                true,
                &folder,
                Some(&location),
            ),
            "unverified",
        ),
        (
            "kept: nested only",
            known_at_open(
                &kept("nest", b"nest 1 2 sub\0"),
                true,
                &folder,
                Some(&location),
            ),
            "unverified",
        ),
        (
            "earlier store, a repository",
            known_at_open(&at("old_repo"), true, &folder, Some(&location)),
            "unverified",
        ),
        (
            "earlier store, no repository",
            known_at_open(&at("old_none"), true, &folder, None),
            "unverified",
        ),
        (
            "first sight, no repository",
            known_at_open(&fresh("new_none"), false, &folder, None),
            "none",
        ),
        (
            "first sight, a .git that cannot be read",
            known_at_open(&fresh("new_gone"), false, &folder, Some(&gone)),
            "unverified",
        ),
    ];
    for (case, known, expected) in cases {
        assert!(one_state(&known), "{case}: {known:?}");
        match expected {
            "none" => assert!(known.no_repository, "{case}: {known:?}"),
            _ => assert!(known.unverified, "{case}: {known:?}"),
        }
    }
}

/// What an earlier version left: no identity for the folder, and a frozen
/// record without its `g` line.
fn as_an_earlier_version_left(store: &Store, run: &str) {
    std::fs::remove_file(store.dir().join("git-identities")).unwrap();
    let frozen = store.dir().join(format!("frozen/run-{run}"));
    let kept: Vec<u8> = std::fs::read(&frozen)
        .unwrap()
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty() && !entry.starts_with(b"g "))
        .flat_map(|entry| entry.iter().copied().chain([0]))
        .collect();
    std::fs::write(&frozen, kept).unwrap();
}

/// V2: an earlier store whose `.git` is no valid repository now (only a
/// `HEAD`), or is gone, is unverified: nothing of the moved repository is
/// put back or removed.
#[test]
fn an_earlier_store_without_a_valid_git_is_unverified() {
    for invalid in [true, false] {
        let Some(bench) = repository() else {
            return;
        };
        let root = bench.folder.clone();
        let store = Store::open(&bench.root, &root).unwrap();
        let run = RunTimeline::start("run_v2", store.clone()).unwrap();
        let n0 = run.steps().last().unwrap().n;
        let steps = run.steps();
        drop(run);
        as_an_earlier_version_left(&store, "run_v2");
        std::fs::rename(root.join(".git"), root.join(".git-real")).unwrap();
        if invalid {
            write(&root, ".git/HEAD", b"ref: refs/heads/main\n");
        }
        let again = Store::open(&bench.root, &root).unwrap().for_run("run_v2");
        assert!(again.git_known().unverified, "{:?}", again.git_known());
        let run = RunTimeline::with_steps("run_v2", again, steps).unwrap();
        run.observe().unwrap();
        assert!(
            named(&run, ".git", LeftOutWhy::GitUnverified),
            "{invalid}: {:?}",
            run.left_out()
        );
        let refused = run.rewind(n0, true).map(|_| ()).unwrap_err();
        assert_eq!(refused.code, "code_timeline_git_unverified");
        assert!(root.join(".git-real/HEAD").exists());
    }
}

/// A repository nested at `vendor/lib` (with `x.rs`) before the run.
fn with_nested(bench: &Bench) -> Option<()> {
    let lib = bench.folder.join("vendor/lib");
    std::fs::create_dir_all(&lib).unwrap();
    git(&lib, &["init", "-q"])?;
    write(&lib, "x.rs", b"the person's\n");
    git(&lib, &["add", "."])?;
    git(&lib, &["commit", "-qm", "lib"])?;
    Some(())
}

/// A1c: a nested repository's `.git` moved into a new folder is not its
/// rename: it is `GitMoved`, never adopted there; the repository's folder
/// stays opaque (its `x.rs` never the call's), and the rewind, uncertain
/// changes included, is refused: nothing the person had goes.
#[test]
fn a_nested_git_moved_into_a_new_folder_is_never_adopted() {
    let Some(bench) = repository() else {
        return;
    };
    with_nested(&bench).expect("a nested repository");
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_a1c", store.clone()).unwrap();
    let n0 = run.steps().last().unwrap().n;
    begin_call(&run, "c1", "terminal", &[]);
    std::fs::create_dir_all(root.join("newdir")).unwrap();
    std::fs::rename(root.join("vendor/lib/.git"), root.join("newdir/.git")).unwrap();
    write(&root, "newdir/agent.rs", b"the agent's\n");
    end_call(&run, "c1").expect("c1");
    assert!(
        named(&run, "newdir/.git", LeftOutWhy::GitMoved),
        "{:?}",
        run.left_out()
    );
    let known = store.git_known();
    assert!(known.nested.contains_key("vendor/lib"), "{known:?}");
    assert!(!known.nested.contains_key("newdir"), "{known:?}");
    let names = tree_names(&store, &run);
    // The repository's files are the folder's files (32nd pass): none of
    // them is the call's.
    let last = run.steps().last().cloned().unwrap();
    assert!(
        last.files.iter().all(|n| !n.starts_with("vendor/lib")),
        "{last:?}"
    );
    // The agent's own file beside it is the call's, as any other.
    assert!(names.contains(&"newdir/agent.rs".to_string()), "{names:?}");
    let refused = run.rewind(n0, true).map(|_| ()).unwrap_err();
    assert_eq!(refused.code, "code_timeline_git_moved");
    assert!(refused.message.contains("check"), "{}", refused.message);
    assert_eq!(
        std::fs::read(root.join("vendor/lib/x.rs")).unwrap(),
        b"the person's\n"
    );
    assert!(root.join("newdir/.git/HEAD").exists());
}

/// A1c: the repository's folder gone and its `.git` found in another
/// folder is still no rename: the folder it landed in is not the
/// repository's (another inode), so it is `GitMoved` and the rewind refused.
#[test]
fn a_nested_git_found_in_another_folder_after_its_own_went_is_not_a_rename() {
    let Some(bench) = repository() else {
        return;
    };
    with_nested(&bench).expect("a nested repository");
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_a1d", store.clone()).unwrap();
    let n0 = run.steps().last().unwrap().n;
    begin_call(&run, "c1", "terminal", &[]);
    std::fs::create_dir_all(root.join("newdir")).unwrap();
    std::fs::rename(root.join("vendor/lib/.git"), root.join("newdir/.git")).unwrap();
    std::fs::remove_dir_all(root.join("vendor/lib")).unwrap();
    end_call(&run, "c1");
    run.observe().unwrap();
    assert!(
        named(&run, "newdir/.git", LeftOutWhy::GitMoved),
        "{:?}",
        run.left_out()
    );
    assert!(
        !store.git_known().nested.contains_key("newdir"),
        "{:?}",
        store.git_known()
    );
    let refused = run.rewind(n0, true).map(|_| ()).unwrap_err();
    assert_eq!(refused.code, "code_timeline_git_moved");
    assert!(root.join("newdir/.git/HEAD").exists());
}

/// DoS: a repository the agent made during the run, its `.git` moved, is
/// named (and opaque) but never holds the rewind of everything else.
#[test]
fn a_repository_the_run_made_never_holds_the_rewind() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_dos", store).unwrap();
    let n0 = run.steps().last().unwrap().n;
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "lib.rs", b"fn agent() {}\n");
    std::fs::create_dir_all(root.join("tmpx")).unwrap();
    git(&root.join("tmpx"), &["init", "-q"]).expect("git init");
    end_call(&run, "c1").expect("c1");
    begin_call(&run, "c2", "terminal", &[]);
    std::fs::rename(root.join("tmpx/.git"), root.join("tmpx/.gitx")).unwrap();
    end_call(&run, "c2");
    run.observe().unwrap();
    // The run made it: its moved `.git` is an ordinary folder (30th pass),
    // recorded, and the rewind of everything takes it away too.
    run.rewind(n0, false)
        .expect("the rewind of everything else");
    assert_eq!(
        std::fs::read(root.join("lib.rs")).unwrap(),
        b"fn honest() {}\n"
    );
    assert!(!root.join("tmpx/.gitx/HEAD").exists());
}

/// B: every entry listed counts in the print's budget: a git folder with
/// more entries than the budget is cut, one reason, uncertain, and nothing
/// else about what git runs.
#[test]
fn a_listing_counts_in_the_budget_and_a_cut_print_is_one_reason() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    // Plain files in `worktrees/`: listed, never printed one by one, each
    // counted (in the budget of what git executes, which the listing that
    // reaches the worktrees belongs to).
    std::fs::create_dir_all(root.join(".git/worktrees")).unwrap();
    for index in 0..(super::shadow::print::EXEC_CAP + 500) {
        std::fs::write(root.join(format!(".git/worktrees/f{index}")), b"").unwrap();
    }
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_budget", store).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "lib.rs", b"fn c1() {}\n");
    let n1 = end_call(&run, "c1").expect("c1");
    // Past its budget, `hooks/` is named: one reason for the git folder,
    // uncertain.
    let about_git: Vec<_> = run.reasons()[&n1]
        .iter()
        .filter(|r| matches!(r.why, LeftOutWhy::GitChanged | LeftOutWhy::GitPrintCut))
        .map(|r| (r.path.clone(), r.why, r.partial))
        .collect();
    assert_eq!(about_git.len(), 1, "{about_git:?}");
    assert!(!about_git[0].2, "{about_git:?}");
    assert!(
        run.left_out_of(n1).is_some_and(|left_out| left_out
            .iter()
            .any(|l| l.why == LeftOutWhy::GitChanged && l.path == ".git/hooks/")),
        "{:?}",
        run.left_out_of(n1)
    );
}

/// B: the print stops at the snapshot's deadline, and says it was cut.
#[test]
fn the_print_stops_at_the_deadline() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let nested = std::collections::BTreeSet::new();
    let whole = store.git_print(
        &nested,
        std::time::Instant::now() + std::time::Duration::from_secs(60),
    );
    assert!(grouped(&GitPrint::new(), &whole).cut.is_none());
    let late = store.git_print(&nested, std::time::Instant::now());
    assert!(grouped(&GitPrint::new(), &late).cut.is_some(), "{late:?}");
}

/// B: comparing two prints finds each label's git folder by its prefixes,
/// never by a scan of every git folder: ten thousand new git folders are
/// compared in well under a second (the scan took minutes).
#[test]
fn grouping_is_linear() {
    let before = GitPrint::new();
    let mut now = GitPrint::new();
    for index in 0..10_000 {
        let root = format!(".git/worktrees/w{index}");
        now.insert(format!("{root}/config.worktree"), "x".to_string());
        now.insert(root, "dir:x".to_string());
    }
    let started = std::time::Instant::now();
    let compared = grouped(&before, &now);
    let took = started.elapsed();
    assert_eq!(compared.groups.len(), 10_000);
    assert!(took < std::time::Duration::from_secs(3), "{took:?}");
}

/// The audit's cases, measured by hand (`--ignored`, on the scratch
/// volume): 20,000 `worktrees/w*/worktrees/z` and 20,000
/// `modules/m*/x/y` without `HEAD` in the person's `.git`; the print is cut
/// and `observe` stays within the snapshot's deadline.
#[test]
#[ignore = "a measurement"]
fn measure_the_print_at_its_limits() {
    for case in ["worktrees", "modules"] {
        let Some(bench) = repository() else {
            return;
        };
        let root = bench.folder.clone();
        let store = Store::open(&bench.root, &root).unwrap();
        let run = RunTimeline::start("run_measure", store).unwrap();
        let base = root.join(".git").join(case);
        for index in 0..20_000 {
            let leaf = match case {
                "worktrees" => base.join(format!("w{index}/worktrees/z")),
                _ => base.join(format!("m{index}/x/y")),
            };
            std::fs::create_dir_all(leaf).unwrap();
        }
        begin_call(&run, "c1", "terminal", &[]);
        write(&root, "lib.rs", b"fn c1() {}\n");
        let started = std::time::Instant::now();
        let n1 = end_call(&run, "c1").expect("c1");
        let took = started.elapsed();
        // Cut, or past the budget of what git executes (`hooks/` named).
        let cut = run.reasons()[&n1]
            .iter()
            .any(|r| matches!(r.why, LeftOutWhy::GitPrintCut | LeftOutWhy::GitChanged));
        eprintln!("MEASURE {case}: 20,000 entries, call end {took:?}, cut {cut}");
        let started = std::time::Instant::now();
        run.observe().unwrap();
        eprintln!("MEASURE {case}: observe {:?}", started.elapsed());
        assert!(cut);
        drop(run);
        // A deep tree: removed on a thread with room for it.
        let base = base.clone();
        std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(move || std::fs::remove_dir_all(base))
            .unwrap()
            .join()
            .unwrap()
            .unwrap();
    }
}
