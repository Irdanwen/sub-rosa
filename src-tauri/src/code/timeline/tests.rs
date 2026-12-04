//! The shadow store on its own: a folder without git, a repository whose
//! objects it borrows, what it leaves out, and how it stays bounded.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::shadow::{ChangeKind, Store, MAX_UNTRACKED_BYTES};
use super::{Attribution, CallBegin, CallEnd, RunTimeline};

pub(super) struct Bench {
    _dir: tempfile::TempDir,
    pub(super) root: PathBuf,
    pub(super) folder: PathBuf,
}

pub(super) fn bench() -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let folder = base.join("project");
    std::fs::create_dir_all(&folder).unwrap();
    Bench {
        root: base.join("data").join("code-timeline"),
        folder,
        _dir: dir,
    }
}

pub(super) fn write(folder: &Path, name: &str, text: &[u8]) {
    let path = folder.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

pub(super) fn git(folder: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(folder)
        .args([
            "-c",
            "user.email=t@example.org",
            "-c",
            "user.name=T",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn names(changes: &std::collections::BTreeMap<String, ChangeKind>) -> Vec<(&str, ChangeKind)> {
    changes.iter().map(|(n, k)| (n.as_str(), *k)).collect()
}

/// ADR-0140 (fourteenth pass): the store never starts a maintenance of its
/// own, even if a porcelain write ever came to it. A `git commit` in the
/// store, traced, starts no `git maintenance` (with `gc.auto=0` alone it
/// would start one, detached, measured with git 2.50.1); the same commit
/// with maintenance switched back on shows the probe sees one (run in the
/// foreground there, so nothing is left running).
#[test]
fn the_store_never_starts_a_maintenance() {
    let bench = bench();
    write(&bench.folder, "a.txt", b"one\n");
    let store = Store::open(&bench.root, &bench.folder).unwrap();
    store.snapshot().unwrap();
    let id = super::shadow::sha_hex(bench.folder.to_string_lossy().as_bytes());
    let git_dir = bench.root.join(&id[..32]).join("git");
    let config = |key: &str| {
        let output = Command::new("git")
            .arg("--git-dir")
            .arg(&git_dir)
            .args(["config", "--get", key])
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    };
    assert_eq!(config("gc.auto"), "0");
    assert_eq!(config("maintenance.auto"), "false");
    let work = tempfile::tempdir().unwrap();
    let commit = |extra: &[&str], name: &str| {
        let trace = work.path().join(format!("{name}.json"));
        let status = Command::new("git")
            .arg("--git-dir")
            .arg(&git_dir)
            .arg("--work-tree")
            .arg(work.path())
            .args(["-c", "user.name=t", "-c", "user.email=t@example.test"])
            .args(extra)
            .args(["commit", "-q", "--allow-empty", "-m", name])
            .env("GIT_INDEX_FILE", work.path().join(format!("{name}.index")))
            .env("GIT_TRACE2_EVENT", &trace)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap();
        assert!(status.success(), "the commit {name} failed");
        std::fs::read_to_string(&trace).unwrap_or_default()
    };
    let as_set = commit(&[], "as-set");
    assert!(
        !as_set.contains("\"maintenance\""),
        "a commit in the store started a maintenance"
    );
    let switched_on = commit(
        &[
            "-c",
            "maintenance.auto=true",
            "-c",
            "maintenance.autoDetach=false",
        ],
        "switched-on",
    );
    assert!(
        switched_on.contains("\"maintenance\""),
        "the probe does not see a maintenance it should"
    );
}

#[test]
fn a_folder_without_git_is_followed_and_put_back() {
    let bench = bench();
    let folder = &bench.folder;
    write(folder, "a.txt", b"one\n");
    write(folder, "keep/b.txt", b"b\n");
    write(folder, "node_modules/x.js", b"rebuilt\n");
    let store = Store::open(&bench.root, folder).unwrap();
    assert!(!store.in_repository());
    let start = store.snapshot().unwrap();

    write(folder, "a.txt", b"two\n");
    write(folder, "new/c.txt", b"c\n");
    std::fs::remove_file(folder.join("keep/b.txt")).unwrap();
    write(folder, "node_modules/x.js", b"changed\n");
    let now = store.snapshot().unwrap();
    let changes = store.diff(&start, &now).unwrap();
    assert_eq!(
        names(&changes),
        vec![
            ("a.txt", ChangeKind::Modified),
            ("keep/b.txt", ChangeKind::Deleted),
            ("new/c.txt", ChangeKind::Added),
        ]
    );

    let names: Vec<String> = changes.keys().cloned().collect();
    let done = store.restore(&start, &names).unwrap();
    assert_eq!(done.refused, Vec::<String>::new());
    assert_eq!(std::fs::read(folder.join("a.txt")).unwrap(), b"one\n");
    assert_eq!(std::fs::read(folder.join("keep/b.txt")).unwrap(), b"b\n");
    assert!(!folder.join("new").exists(), "the emptied folder goes too");
    assert_eq!(store.snapshot().unwrap(), start);
    // Nothing of the store is in the folder.
    assert!(!folder.join(".git").exists());
}

/// The store reads the folder's files and never the repository's objects
/// (eighth pass): a committed file's blob is the store's own, nothing is
/// borrowed through an alternates file, and the person's repository sees
/// no change at all.
#[test]
fn a_repository_is_never_written_and_never_lends_its_objects() {
    let bench = bench();
    let folder = &bench.folder;
    if git(folder, &["init", "-q"]).is_none() {
        return;
    }
    write(folder, ".gitignore", b"out/\n");
    write(folder, "lib.rs", b"pub fn a() {}\n");
    assert!(git(folder, &["add", "."]).is_some());
    assert!(git(folder, &["commit", "-qm", "start"]).is_some());
    write(folder, "wip.rs", b"untracked work\n");
    write(folder, "out/build.o", b"ignored\n");
    let head_before = git(folder, &["rev-parse", "HEAD"]).unwrap();
    let status_before = git(folder, &["status", "--porcelain"]).unwrap();
    let objects_before = git(folder, &["count-objects", "-v"]).unwrap();

    let store = Store::open(&bench.root, folder).unwrap();
    assert!(store.in_repository());
    let start = store.snapshot().unwrap();
    // The committed file's blob is the store's own: never borrowed.
    let blob = git(folder, &["rev-parse", "HEAD:lib.rs"]).unwrap();
    let shadow_objects = bench
        .root
        .read_dir()
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
        .join("git/objects");
    // (In the pack the first snapshot copied from the commit.)
    assert!(store.has_object_for_test(&blob));
    assert!(!shadow_objects.join("info/alternates").exists());

    write(folder, "lib.rs", b"pub fn a() {}\npub fn b() {}\n");
    write(folder, "out/build.o", b"rebuilt\n");
    let now = store.snapshot().unwrap();
    assert_eq!(
        names(&store.diff(&start, &now).unwrap()),
        vec![("lib.rs", ChangeKind::Modified)]
    );
    // The uncommitted file is in the step, the ignored one is not.
    let entries = store
        .entries(&start, &["wip.rs".to_string(), "out/build.o".to_string()])
        .unwrap();
    assert!(entries.contains_key("wip.rs") && !entries.contains_key("out/build.o"));

    store.restore(&start, &["lib.rs".to_string()]).unwrap();
    assert_eq!(
        std::fs::read(folder.join("lib.rs")).unwrap(),
        b"pub fn a() {}\n"
    );
    // The person's repository saw nothing: same HEAD, same status, no new
    // object.
    assert_eq!(git(folder, &["rev-parse", "HEAD"]).unwrap(), head_before);
    assert_eq!(
        git(folder, &["status", "--porcelain"]).unwrap(),
        status_before
    );
    assert_eq!(
        git(folder, &["count-objects", "-v"]).unwrap(),
        objects_before
    );
}

#[test]
fn a_subfolder_of_a_repository_keeps_the_repositorys_ignore_rules() {
    let bench = bench();
    let root = &bench.folder;
    if git(root, &["init", "-q"]).is_none() {
        return;
    }
    write(root, ".gitignore", b"*.log\nbuild/\n");
    write(root, "app/main.rs", b"main\n");
    assert!(git(root, &["add", "."]).is_some());
    assert!(git(root, &["commit", "-qm", "start"]).is_some());
    write(root, "app/run.log", b"noise\n");
    write(root, "app/build/x.o", b"noise\n");
    let app = root.join("app");
    let store = Store::open(&bench.root, &app).unwrap();
    let start = store.snapshot().unwrap();
    let all = store
        .entries(
            &start,
            &[
                "main.rs".to_string(),
                "run.log".to_string(),
                "build/x.o".to_string(),
            ],
        )
        .unwrap();
    assert_eq!(all.keys().collect::<Vec<_>>(), vec!["main.rs"]);
}

#[test]
fn a_large_untracked_file_is_left_out() {
    let bench = bench();
    write(&bench.folder, "small.txt", b"s\n");
    let store = Store::open(&bench.root, &bench.folder).unwrap();
    let start = store.snapshot().unwrap();
    let size = usize::try_from(MAX_UNTRACKED_BYTES).unwrap() + 1;
    write(&bench.folder, "model.bin", &vec![7u8; size]);
    write(&bench.folder, "small.txt", b"s2\n");
    let now = store.snapshot().unwrap();
    assert_eq!(
        names(&store.diff(&start, &now).unwrap()),
        vec![("small.txt", ChangeKind::Modified)]
    );
}

#[test]
fn a_store_over_its_ceiling_drops_its_oldest_run() {
    let bench = bench();
    write(&bench.folder, "a.txt", b"a\n");
    let store = Store::open(&bench.root, &bench.folder).unwrap();
    let old = RunTimeline::start("run_0001", store.clone()).unwrap();
    let new = RunTimeline::start("run_0002", store.clone()).unwrap();
    assert!(store.has_tree(&old.steps()[0].tree));
    // A ceiling of one byte: every run but the one kept goes.
    super::maintain::maintain_with(
        &bench.root,
        &["run_0002".to_string()].into(),
        1,
        Duration::from_secs(3600),
    )
    .unwrap();
    let refs = Command::new("git")
        .env(
            "GIT_DIR",
            bench
                .root
                .read_dir()
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path()
                .join("git"),
        )
        .args(["for-each-ref", "--format=%(refname)"])
        .output()
        .unwrap();
    let refs = String::from_utf8_lossy(&refs.stdout).to_string();
    assert!(refs.contains("refs/subrosa/runs/run_0002/0"), "{refs}");
    assert!(!refs.contains("run_0001"), "{refs}");
    assert!(store.has_tree(&new.steps()[0].tree));
}

#[test]
fn parallel_calls_split_their_files_by_their_arguments() {
    let bench = bench();
    write(&bench.folder, "a.rs", b"a\n");
    write(&bench.folder, "b.rs", b"b\n");
    let store = Store::open(&bench.root, &bench.folder).unwrap();
    let run = RunTimeline::start("run_par", store).unwrap();
    let begin = |id: &str, path: &str| CallBegin {
        call_id: id.to_string(),
        tool_name: "patch".to_string(),
        paths: vec![bench.folder.join(path).to_string_lossy().into_owned()],
        ..CallBegin::default()
    };
    run.begin(begin("c1", "a.rs")).unwrap();
    run.begin(begin("c2", "b.rs")).unwrap();
    write(&bench.folder, "a.rs", b"a2\n");
    write(&bench.folder, "b.rs", b"b2\n");
    let first = run
        .end(CallEnd {
            call_id: "c1".into(),
            tool_name: None,
            background: None,
        })
        .unwrap();
    let second = run
        .end(CallEnd {
            call_id: "c2".into(),
            tool_name: None,
            background: None,
        })
        .unwrap();
    let steps = run.steps();
    let step = |n: Option<u32>| steps.iter().find(|s| Some(s.n) == n).unwrap().clone();
    assert_eq!(step(first).files, vec!["a.rs"]);
    assert_eq!(step(first).tool_call_id.as_deref(), Some("c1"));
    assert_eq!(step(second).files, vec!["b.rs"]);
}

#[test]
fn a_call_that_changed_nothing_is_no_step_but_keeps_its_strategy() {
    let bench = bench();
    write(&bench.folder, "a.rs", b"a\n");
    let store = Store::open(&bench.root, &bench.folder).unwrap();
    let run = RunTimeline::start("run_s", store).unwrap();
    run.begin(CallBegin {
        call_id: "c1".into(),
        tool_name: "patch".into(),
        strategy: Some("line_trimmed".into()),
        ..CallBegin::default()
    })
    .unwrap();
    assert_eq!(
        run.end(CallEnd {
            call_id: "c1".into(),
            tool_name: None,
            background: None,
        })
        .unwrap(),
        None
    );
    assert_eq!(run.strategy_for("c1").as_deref(), Some("line_trimmed"));
    assert_eq!(run.steps().len(), 1);
}

pub(super) fn begin_call(run: &RunTimeline, id: &str, tool: &str, paths: &[&str]) -> bool {
    run.begin(CallBegin {
        call_id: id.to_string(),
        tool_name: tool.to_string(),
        session_id: "s".to_string(),
        paths: paths.iter().map(|p| (*p).to_string()).collect(),
        ..CallBegin::default()
    })
    .unwrap()
}

pub(super) fn end_call(run: &RunTimeline, id: &str) -> Option<u32> {
    run.end(CallEnd {
        call_id: id.to_string(),
        tool_name: None,
        background: None,
    })
    .unwrap()
}

/// A link the agent made is acted on itself: a rewind removes the link or
/// replaces it, and never touches the file it points to (the person's).
#[cfg(unix)]
#[test]
fn a_rewind_acts_on_a_link_never_on_what_it_points_to() {
    use std::os::unix::fs::symlink;
    let bench = bench();
    let folder = &bench.folder;
    write(folder, "notes.md", b"the person's notes\n");
    write(folder, "a.txt", b"a, as it was\n");
    write(folder, "src/lib.rs", b"lib\n");
    let run = RunTimeline::start("run_links", Store::open(&bench.root, folder).unwrap()).unwrap();
    // A shell makes `latest` a link to the notes, turns a.txt into a link to
    // them, and makes a folder link.
    begin_call(&run, "c1", "terminal", &[]);
    symlink("notes.md", folder.join("latest")).unwrap();
    std::fs::remove_file(folder.join("a.txt")).unwrap();
    symlink("notes.md", folder.join("a.txt")).unwrap();
    symlink("src", folder.join("lib")).unwrap();
    end_call(&run, "c1").expect("a step");
    let report = run.rewind(0, false).unwrap();
    assert!(report.refused.is_empty(), "{report:?}");
    assert!(
        std::fs::symlink_metadata(folder.join("latest")).is_err(),
        "the link goes"
    );
    assert!(std::fs::symlink_metadata(folder.join("lib")).is_err());
    let a = std::fs::symlink_metadata(folder.join("a.txt")).unwrap();
    assert!(
        a.is_file(),
        "a.txt is a file again, not a write through the link"
    );
    assert_eq!(
        std::fs::read(folder.join("a.txt")).unwrap(),
        b"a, as it was\n"
    );
    assert_eq!(
        std::fs::read(folder.join("notes.md")).unwrap(),
        b"the person's notes\n",
        "the file the links pointed to is untouched"
    );
    assert_eq!(std::fs::read(folder.join("src/lib.rs")).unwrap(), b"lib\n");

    // A folder on the way that became a link is refused, not followed.
    let store = run.store().clone();
    let before = store.snapshot().unwrap();
    std::fs::rename(folder.join("src"), folder.join("real")).unwrap();
    symlink("real", folder.join("src")).unwrap();
    let done = store.restore(&before, &["src/lib.rs".to_string()]).unwrap();
    assert_eq!(done.refused, vec!["src/lib.rs"]);
}

/// What a patch changes beside the file it names, and what a background
/// process changes, is uncertain: kept unless the rewind includes it.
#[test]
fn an_uncertain_change_is_kept_unless_the_rewind_includes_it() {
    let bench = bench();
    let folder = &bench.folder;
    write(folder, "a.rs", b"a\n");
    let run = RunTimeline::start("run_unsure", Store::open(&bench.root, folder).unwrap()).unwrap();
    let named = folder.join("a.rs").to_string_lossy().into_owned();
    begin_call(&run, "c1", "patch", &[&named]);
    write(folder, "a.rs", b"a2\n");
    // The person saves another file while the patch runs.
    write(folder, "mine.txt", b"typed meanwhile\n");
    let step = end_call(&run, "c1").unwrap();
    let recorded = run.steps().into_iter().find(|s| s.n == step).unwrap();
    assert_eq!(recorded.files, vec!["a.rs", "mine.txt"]);
    assert_eq!(recorded.uncertain, vec!["mine.txt"]);
    let report = run.rewind(0, false).unwrap();
    assert_eq!(report.restored, vec!["a.rs"]);
    assert_eq!(report.kept_uncertain, vec!["mine.txt"]);
    assert!(folder.join("mine.txt").exists());
    let report = run.rewind(0, true).unwrap();
    assert_eq!(report.removed, vec!["mine.txt"]);
}

/// A file the person edited, then a call deleted: the rewind puts the
/// person's version back rather than leaving it deleted.
#[test]
fn a_file_edited_by_hand_then_deleted_by_a_call_comes_back_as_the_person_left_it() {
    let bench = bench();
    let folder = &bench.folder;
    write(folder, "plan.md", b"draft\n");
    let run = RunTimeline::start("run_hand", Store::open(&bench.root, folder).unwrap()).unwrap();
    write(folder, "plan.md", b"draft, edited by hand\n");
    begin_call(&run, "c1", "terminal", &[]);
    std::fs::remove_file(folder.join("plan.md")).unwrap();
    end_call(&run, "c1").expect("a step");
    let attributions: Vec<Attribution> = run.steps().iter().map(|s| s.attribution).collect();
    assert_eq!(
        attributions,
        vec![Attribution::Start, Attribution::Hand, Attribution::Tool]
    );
    let report = run.rewind(0, false).unwrap();
    assert_eq!(report.kept_by_hand, vec!["plan.md"]);
    assert_eq!(
        std::fs::read(folder.join("plan.md")).unwrap(),
        b"draft, edited by hand\n"
    );
}

/// A beginning without its end (a runtime killed mid-call, an end that never
/// arrived) does not hold the timeline: the call ends with its runtime, with
/// its turn, or after the limit, and a beginning after its own end opens
/// nothing.
#[test]
fn a_call_that_never_ends_does_not_hold_the_timeline() {
    let bench = bench();
    let folder = &bench.folder;
    write(folder, "a.txt", b"a\n");
    let run = RunTimeline::start("run_orphan", Store::open(&bench.root, folder).unwrap()).unwrap();

    // A runtime that died mid-call.
    let mut dead = Command::new("true").spawn().unwrap();
    let pid = dead.id();
    dead.wait().unwrap();
    assert!(run
        .begin(CallBegin {
            call_id: "c1".into(),
            tool_name: "terminal".into(),
            session_id: "s".into(),
            runtime_pid: Some(pid),
            ..CallBegin::default()
        })
        .unwrap());
    write(folder, "a.txt", b"written by the dead call\n");
    // Its end never came: what the window holds is uncertain (the person
    // may have written there meanwhile), kept unless asked.
    let report = run.rewind(0, false).unwrap();
    assert_eq!(report.kept_uncertain, vec!["a.txt"], "{report:?}");
    let report = run.rewind(0, true).unwrap();
    assert_eq!(
        report.restored,
        vec!["a.txt"],
        "the call ended, its write undone when asked"
    );

    // A turn that ended with a call of it still open.
    assert!(begin_call(&run, "c2", "terminal", &[]));
    assert_eq!(run.rewind(0, false).unwrap_err().code, "code_timeline_busy");
    run.end_turn("s", true).unwrap();
    assert!(run.rewind(0, false).is_ok());

    // A call open past the limit.
    let run = RunTimeline::with_steps("run_orphan", run.store().clone(), run.steps())
        .unwrap()
        .with_window_ttl(Duration::ZERO);
    assert!(begin_call(&run, "c3", "terminal", &[]));
    assert!(run.rewind(0, false).is_ok());

    // An end that arrived first: the late beginning is not followed.
    let run = RunTimeline::with_steps("run_orphan", run.store().clone(), run.steps()).unwrap();
    assert_eq!(end_call(&run, "c4"), None);
    assert!(!begin_call(&run, "c4", "terminal", &[]));
    assert!(run.rewind(0, false).is_ok());

    // No flood of beginnings holds it either.
    for n in 0..super::MAX_OPEN_WINDOWS {
        assert!(begin_call(&run, &format!("f{n}"), "terminal", &[]));
    }
    assert!(!begin_call(&run, "one-too-many", "terminal", &[]));
    run.close_orphans().unwrap();
    assert!(run.rewind(0, false).is_ok());
}

/// A blob the store only borrowed from the person's repository (their staged
/// work) is copied in at the start, so their `gc` cannot take it away.
#[test]
fn a_blob_the_repository_drops_is_still_in_the_store() {
    let bench = bench();
    let folder = &bench.folder;
    if git(folder, &["init", "-q"]).is_none() {
        return;
    }
    write(folder, "a.txt", b"committed\n");
    assert!(git(folder, &["add", "."]).is_some());
    assert!(git(folder, &["commit", "-qm", "start"]).is_some());
    write(folder, "staged.txt", b"staged, never committed\n");
    assert!(git(folder, &["add", "staged.txt"]).is_some());
    let blob = git(folder, &["rev-parse", ":staged.txt"]).unwrap();
    let run = RunTimeline::start("run_borrow", Store::open(&bench.root, folder).unwrap()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    std::fs::remove_file(folder.join("staged.txt")).unwrap();
    end_call(&run, "c1").expect("a step");
    // The person unstages it and prunes everything unreachable.
    assert!(git(folder, &["rm", "-q", "--cached", "staged.txt"]).is_some());
    assert!(git(folder, &["reflog", "expire", "--expire=now", "--all"]).is_some());
    assert!(git(folder, &["gc", "-q", "--prune=now"]).is_some());
    assert!(
        git(folder, &["cat-file", "-e", &blob]).is_none(),
        "the repository really dropped it"
    );
    let report = run.rewind(0, false).unwrap();
    assert!(report.gone.is_empty(), "{report:?}");
    assert_eq!(
        std::fs::read(folder.join("staged.txt")).unwrap(),
        b"staged, never committed\n"
    );
}

/// The person's global ignore file keeps what it names out of every step.
#[test]
fn the_persons_global_ignore_file_keeps_files_out() {
    let bench = bench();
    let folder = &bench.folder;
    let ignore = bench.root.parent().unwrap().join("global.ignore");
    std::fs::create_dir_all(ignore.parent().unwrap()).unwrap();
    std::fs::write(&ignore, ".env\n.idea/\n").unwrap();
    let config = bench.root.parent().unwrap().join("global.gitconfig");
    std::fs::write(
        &config,
        format!("[core]\n\texcludesFile = {}\n", ignore.display()),
    )
    .unwrap();
    let xdg = bench.root.parent().unwrap().join("xdg");
    crate::code::repo_git::TEST_GLOBAL_CONFIG
        .with(|slot| *slot.borrow_mut() = Some((config.clone(), xdg.clone())));
    for in_repo in [false, true] {
        let folder = folder.join(if in_repo { "repo" } else { "plain" });
        std::fs::create_dir_all(&folder).unwrap();
        if in_repo && git(&folder, &["init", "-q"]).is_none() {
            continue;
        }
        write(&folder, "app.py", b"app\n");
        write(&folder, ".env", b"SECRET=1\n");
        write(&folder, ".idea/workspace.xml", b"<x/>\n");
        let store = Store::open(&bench.root, &folder).unwrap();
        let tree = store.snapshot().unwrap();
        let names = [
            "app.py".to_string(),
            ".env".to_string(),
            ".idea/workspace.xml".to_string(),
        ];
        let kept = store.entries(&tree, &names).unwrap();
        assert_eq!(
            kept.keys().collect::<Vec<_>>(),
            vec!["app.py"],
            "in a repository: {in_repo}"
        );
    }
    crate::code::repo_git::TEST_GLOBAL_CONFIG.with(|slot| *slot.borrow_mut() = None);
}

/// A repository whose configuration names programs (an fsmonitor, a clean
/// filter) is followed without any of them running.
#[cfg(unix)]
#[test]
fn a_repository_that_configures_programs_runs_none_of_them() {
    use std::os::unix::fs::PermissionsExt as _;
    let bench = bench();
    let folder = &bench.folder;
    if git(folder, &["init", "-q"]).is_none() {
        return;
    }
    write(folder, "a.txt", b"a\n");
    assert!(git(folder, &["add", "."]).is_some());
    assert!(git(folder, &["commit", "-qm", "start"]).is_some());
    let witness = bench.root.parent().unwrap().join("witness");
    let trap = bench.root.parent().unwrap().join("trap.sh");
    std::fs::create_dir_all(trap.parent().unwrap()).unwrap();
    std::fs::write(
        &trap,
        format!("#!/bin/sh\necho ran >> '{}'\ncat\n", witness.display()),
    )
    .unwrap();
    std::fs::set_permissions(&trap, std::fs::Permissions::from_mode(0o755)).unwrap();
    let trap = trap.to_string_lossy().into_owned();
    assert!(git(folder, &["config", "core.fsmonitor", &trap]).is_some());
    assert!(git(folder, &["config", "filter.trap.clean", &trap]).is_some());
    write(folder, ".gitattributes", b"* filter=trap\n");
    write(folder, "staged.txt", b"staged\n");
    // Staging runs the trap once, by the person's own git: start afresh.
    let _ = git(folder, &["-c", "filter.trap.clean=", "add", "staged.txt"]);
    let _ = std::fs::remove_file(&witness);
    let run = RunTimeline::start("run_trap", Store::open(&bench.root, folder).unwrap()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(folder, "a.txt", b"changed\n");
    end_call(&run, "c1").expect("a step");
    run.rewind(0, false).unwrap();
    assert!(!witness.exists(), "a program of the repository ran");
}

/// A pass takes a store's lock twice (to pack it, then to prune it). A
/// child another thread spawns between the two carries a copy of the first
/// descriptor until its `exec`, and the lock reads as held, naming this
/// process: it is waited out, and the pass still prunes the store. Stood in for here by a descriptor of its own
/// that is let go after a moment, which the kernel reads the same way.
#[cfg(unix)]
#[test]
fn a_store_held_for_an_instant_by_a_spawned_childs_copy_is_still_pruned() {
    let bench = bench();
    let one = bench.folder.join("one");
    write(&one, "a.txt", b"one\n");
    let store = Store::open(&bench.root, &one).unwrap();
    RunTimeline::start("run_0001", store.clone()).unwrap();
    RunTimeline::start("run_0002", store.clone()).unwrap();
    let path = store.dir().join("live.lock");
    // A pass takes the lock, works, lets go and takes it again for the
    // prune: the first hold writes this process's pid in the file.
    drop(super::lock::acquire(store.dir()).unwrap());
    assert_eq!(
        std::fs::read_to_string(&path).unwrap().trim(),
        std::process::id().to_string()
    );
    let copy = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    // Other tests spawn processes meanwhile, and one of them may carry a copy
    // of the descriptor the hold above just let go: the very thing this test
    // is about. Take the stand-in once it is gone.
    let give_up = std::time::Instant::now() + Duration::from_secs(10);
    while copy.try_lock().is_err() {
        assert!(std::time::Instant::now() < give_up, "the lock never freed");
        std::thread::sleep(Duration::from_millis(5));
    }
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(400));
        drop(copy);
    });
    let started = std::time::Instant::now();
    super::maintain::maintain_with(
        &bench.root,
        &["run_0002".to_string()].into(),
        1,
        Duration::from_secs(3600),
    )
    .unwrap();
    release.join().unwrap();
    assert!(started.elapsed() >= Duration::from_millis(300), "it waited");
    assert!(started.elapsed() < super::lock::TRANSIENT + Duration::from_secs(5));
    assert_eq!(store.pinned_runs().unwrap(), vec!["run_0002"]);
}

/// The ceiling counts every store together, drops the oldest run wherever
/// it is, and leaves alone a folder another process follows.
#[test]
fn the_ceiling_is_global_and_spares_a_folder_another_process_follows() {
    if !crate::test_python::python3_available("the timeline's lock test") {
        return;
    }
    let bench = bench();
    let one = bench.folder.join("one");
    let two = bench.folder.join("two");
    write(&one, "a.txt", b"one\n");
    write(&two, "b.txt", b"two\n");
    let first = Store::open(&bench.root, &one).unwrap();
    let second = Store::open(&bench.root, &two).unwrap();
    RunTimeline::start("run_0001", first.clone()).unwrap();
    RunTimeline::start("run_0002", second.clone()).unwrap();
    RunTimeline::start("run_0003", second.clone()).unwrap();
    // Another process follows the first folder.
    let mut holder = Command::new("python3")
        .args([
            "-c",
            "import fcntl, os, sys\n\
             f = open(sys.argv[1], 'a')\n\
             fcntl.flock(f, fcntl.LOCK_EX)\n\
             f.truncate(0)\n\
             f.write(str(os.getpid()))\n\
             f.flush()\n\
             print('held', flush=True)\n\
             sys.stdin.read()\n",
        ])
        .arg(first.dir().join("live.lock"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    std::io::BufRead::read_line(
        &mut std::io::BufReader::new(holder.stdout.take().unwrap()),
        &mut line,
    )
    .unwrap();
    assert_eq!(line.trim(), "held");
    assert_eq!(
        super::lock::acquire(first.dir()).unwrap_err().code,
        "code_timeline_folder_busy"
    );
    super::maintain::maintain_with(
        &bench.root,
        &["run_0003".to_string()].into(),
        1,
        Duration::from_secs(3600),
    )
    .unwrap();
    // The other process's folder keeps its run; the oldest run elsewhere
    // goes; the live one stays.
    assert_eq!(first.pinned_runs().unwrap(), vec!["run_0001"]);
    assert_eq!(second.pinned_runs().unwrap(), vec!["run_0003"]);
    drop(holder.stdin.take());
    holder.wait().unwrap();
    assert!(super::lock::acquire(first.dir()).is_ok());
}

/// A background process alive no longer stops a rewind (the writes are
/// confined by descriptors): the rewind goes through and says so. Another
/// run of this process with a call open on the same folder still stops it.
#[test]
fn a_rewind_goes_through_a_live_background_process_and_waits_for_other_runs() {
    let bench = bench();
    write(&bench.folder, "a.txt", b"a\n");
    let store = Store::open(&bench.root, &bench.folder).unwrap();
    let run = RunTimeline::start("run_bg_alive", store.clone()).unwrap();
    run.hold(Duration::from_secs(5)).unwrap();
    let mut process = Command::new("sleep").arg("30").spawn().unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&bench.folder, "a.txt", b"by the call\n");
    run.end(CallEnd {
        call_id: "c1".into(),
        tool_name: None,
        background: Some((None, Some(process.id()))),
    })
    .unwrap();
    let report = run.rewind(0, false).unwrap();
    assert_eq!(report.background_alive, Some(true));
    assert_eq!(report.restored, vec!["a.txt"]);
    process.kill().unwrap();
    process.wait().unwrap();
    assert_eq!(run.rewind(0, false).unwrap().background_alive, Some(false));

    // Another run on the same folder, in this process, with a call open.
    let other = RunTimeline::start("run_other", store).unwrap();
    begin_call(&other, "o1", "terminal", &[]);
    assert_eq!(run.rewind(0, false).unwrap_err().code, "code_timeline_busy");
    end_call(&other, "o1");
    assert!(run.rewind(0, false).is_ok());
    other.close();
    run.close();

    // Read back from its rows, as a rewind with no live run does: its
    // background processes are unknown, said `null`, never `false`.
    let offline =
        RunTimeline::with_steps("run_bg_alive", run.store().clone(), run.steps()).unwrap();
    let report = offline.rewind(0, false).unwrap();
    assert_eq!(report.background_alive, None);
    let json = serde_json::to_value(&report).unwrap();
    assert!(json["backgroundAlive"].is_null(), "{json}");
}

/// A process that keeps swapping a folder on the way for a link to outside
/// while the rewinds write: 200 rewinds, and nothing is ever written,
/// created or removed outside the working folder.
#[cfg(unix)]
#[test]
fn a_folder_swapped_for_a_link_during_rewinds_never_carries_a_write_out() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let bench = bench();
    let folder = bench.folder.clone();
    let outside = bench.root.parent().unwrap().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    write(&outside, "x.txt", b"the person's, outside\n");
    write(&folder, "d/x.txt", b"one\n");
    write(&folder, "d/y.txt", b"y\n");
    let run = RunTimeline::start("run_swap", Store::open(&bench.root, &folder).unwrap()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&folder, "d/x.txt", b"two\n");
    std::fs::remove_file(folder.join("d/y.txt")).unwrap();
    write(&folder, "d/z.txt", b"z\n");
    let changed = end_call(&run, "c1").expect("a step");
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let daemon = {
        let stop = stop.clone();
        let folder = folder.clone();
        let outside = outside.clone();
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                if std::fs::rename(folder.join("d"), folder.join("d.real")).is_ok() {
                    let _ = std::os::unix::fs::symlink(&outside, folder.join("d"));
                    std::thread::yield_now();
                    let _ = std::fs::remove_file(folder.join("d"));
                    let _ = std::fs::rename(folder.join("d.real"), folder.join("d"));
                }
            }
        })
    };
    for n in 0..200 {
        let _ = run.rewind(if n % 2 == 0 { 0 } else { changed }, true);
    }
    stop.store(true, Ordering::Relaxed);
    daemon.join().unwrap();
    let names: Vec<_> = std::fs::read_dir(&outside)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["x.txt"], "something landed outside");
    assert_eq!(
        std::fs::read(outside.join("x.txt")).unwrap(),
        b"the person's, outside\n"
    );
}

/// A followed run is let go only once its turn has ended and the runtime
/// has said nothing for the quiet time, not merely because no step came.
#[test]
fn a_run_is_idle_only_after_its_turn_and_a_quiet_time() {
    let bench = bench();
    write(&bench.folder, "a.txt", b"a\n");
    let run =
        RunTimeline::start("run_idle", Store::open(&bench.root, &bench.folder).unwrap()).unwrap();
    begin_call(&run, "c1", "read_tool", &[]);
    end_call(&run, "c1");
    // The turn is still going (a call began, no turn end yet).
    assert!(!run.is_idle(Duration::ZERO));
    run.end_turn("s", true).unwrap();
    assert!(run.is_idle(Duration::ZERO));
    // Activity is recent: not for ten minutes.
    assert!(!run.is_idle(Duration::from_secs(600)));
    // A call open past the limit is ended by the check itself.
    let run = run.with_window_ttl(Duration::ZERO);
    begin_call(&run, "c2", "terminal", &[]);
    run.end_turn("other-session", true).unwrap();
    assert!(run.is_idle(Duration::ZERO));
}

/// Beginnings that waited on one snapshot share it, and the end of a call
/// whose beginning never arrived makes its changes uncertain, never hand.
#[test]
fn a_lost_beginning_leaves_uncertain_changes_never_hand_ones() {
    let bench = bench();
    write(&bench.folder, "a.txt", b"a\n");
    let run =
        RunTimeline::start("run_lost", Store::open(&bench.root, &bench.folder).unwrap()).unwrap();
    // The beginning never reached the timeline; the call wrote; its end came.
    write(
        &bench.folder,
        "a.txt",
        b"written by a call the timeline missed\n",
    );
    let step = run
        .end(CallEnd {
            call_id: "lost".into(),
            tool_name: Some("terminal".into()),
            background: None,
        })
        .unwrap()
        .expect("a step");
    let recorded = run.steps().into_iter().find(|s| s.n == step).unwrap();
    assert_eq!(recorded.attribution, Attribution::Tool);
    assert_eq!(recorded.uncertain, vec!["a.txt"]);
    let report = run.rewind(0, false).unwrap();
    assert_eq!(report.kept_uncertain, vec!["a.txt"]);
    assert!(report.kept_by_hand.is_empty());
}

/// Beginnings that wait on one another share a snapshot: eight calls that
/// asked while the timeline was busy take one between them.
#[test]
fn concurrent_beginnings_share_a_snapshot() {
    use std::sync::atomic::Ordering;
    let bench = bench();
    write(&bench.folder, "a.txt", b"a\n");
    let run = std::sync::Arc::new(
        RunTimeline::start(
            "run_share",
            Store::open(&bench.root, &bench.folder).unwrap(),
        )
        .unwrap(),
    );
    // The timeline is busy (another call's bookkeeping) while eight calls
    // ask to begin.
    let busy = run.lock_state();
    let workers: Vec<_> = (0..8)
        .map(|n| {
            let run = run.clone();
            std::thread::spawn(move || begin_call(&run, &format!("c{n}"), "terminal", &[]))
        })
        .collect();
    std::thread::sleep(Duration::from_millis(300));
    drop(busy);
    for worker in workers {
        assert!(worker.join().unwrap());
    }
    assert_eq!(run.begin_snapshots.load(Ordering::SeqCst), 1);
    // A beginning asked after that snapshot takes its own.
    assert!(begin_call(&run, "late", "terminal", &[]));
    assert_eq!(run.begin_snapshots.load(Ordering::SeqCst), 2);
    run.close_orphans().unwrap();
}

/// A store another process follows is not counted: however large it is, it
/// never makes the others pay; and a run being rewound is never unpinned.
#[test]
fn an_untouchable_store_never_makes_the_others_pay() {
    if !crate::test_python::python3_available("the maintenance test") {
        return;
    }
    let bench = bench();
    let big = bench.folder.join("big");
    let small = bench.folder.join("small");
    // Bytes that do not compress, so the store really weighs them.
    let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
    let noise: Vec<u8> = (0..3 * 1024 * 1024)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 24) as u8
        })
        .collect();
    write(&big, "blob.bin", &noise);
    write(&small, "a.txt", b"a\n");
    let big_store = Store::open(&bench.root, &big).unwrap();
    let small_store = Store::open(&bench.root, &small).unwrap();
    RunTimeline::start("run_1001", big_store.clone()).unwrap();
    RunTimeline::start("run_1002", small_store.clone()).unwrap();
    RunTimeline::start("run_1003", small_store.clone()).unwrap();
    let mut holder = Command::new("python3")
        .args([
            "-c",
            "import fcntl, os, sys\nf = open(sys.argv[1], 'a')\nfcntl.flock(f, fcntl.LOCK_EX)\nf.truncate(0)\nf.write(str(os.getpid()))\nf.flush()\nprint('held', flush=True)\nsys.stdin.read()\n",
        ])
        .arg(big_store.dir().join("live.lock"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    std::io::BufRead::read_line(
        &mut std::io::BufReader::new(holder.stdout.take().unwrap()),
        &mut line,
    )
    .unwrap();
    // The ceiling sits above the small store alone, below both together.
    let ceiling = super::maintain::size(&bench.root).bytes - 1024 * 1024;
    let started = std::time::Instant::now();
    super::maintain::maintain_with(
        &bench.root,
        &Default::default(),
        ceiling,
        Duration::from_secs(3600),
    )
    .unwrap();
    // The store another process holds is skipped at once, not waited for.
    assert!(
        started.elapsed() < super::lock::TRANSIENT,
        "{:?}",
        started.elapsed()
    );

    assert_eq!(
        small_store.pinned_runs().unwrap(),
        vec!["run_1002", "run_1003"]
    );
    drop(holder.stdin.take());
    holder.wait().unwrap();

    // Under a ceiling of one byte, a run being rewound stays; the others go.
    let marked = super::lock::begin_rewind("run_1002");
    super::maintain::maintain_with(
        &bench.root,
        &Default::default(),
        1,
        Duration::from_secs(3600),
    )
    .unwrap();
    drop(marked);
    assert_eq!(small_store.pinned_runs().unwrap(), vec!["run_1002"]);
    assert!(big_store.pinned_runs().unwrap().is_empty());
}

/// A snapshot that failed is never shared: a beginning asked before it
/// takes its own once the store works again.
#[test]
fn a_failed_snapshot_is_never_shared() {
    use std::sync::atomic::Ordering;
    let bench = bench();
    write(&bench.folder, "a.txt", b"a\n");
    let run =
        RunTimeline::start("run_fail", Store::open(&bench.root, &bench.folder).unwrap()).unwrap();
    let asked = std::time::Instant::now();
    let git = run.store().dir().join("git");
    std::fs::rename(&git, git.with_extension("off")).unwrap();
    // A snapshot that fails no longer stops the call (22nd pass): it says
    // so (`Complained` on the folder), and is never shared.
    assert!(run
        .begin(CallBegin {
            call_id: "broken".into(),
            tool_name: "terminal".into(),
            ..CallBegin::default()
        })
        .is_ok());
    assert!(run
        .left_out()
        .iter()
        .any(|left| left.path == "." && left.why == super::LeftOutWhy::Failed));
    std::fs::rename(git.with_extension("off"), &git).unwrap();
    write(
        &bench.folder,
        "a.txt",
        b"changed by hand before the next call\n",
    );
    let before = run.begin_snapshots.load(Ordering::SeqCst);
    assert!(run
        .begin_asked_at(
            CallBegin {
                call_id: "next".into(),
                tool_name: "terminal".into(),
                ..CallBegin::default()
            },
            asked,
        )
        .unwrap());
    assert_eq!(run.begin_snapshots.load(Ordering::SeqCst), before + 1);
    // The change made before the call is not the call's.
    assert_eq!(end_call(&run, "next"), None);
}

/// A store this process follows never weighs in the ceiling either: a run
/// followed here, larger than the ceiling, does not make another folder's
/// old runs go.
#[test]
fn a_store_followed_here_never_makes_the_others_pay() {
    let bench = bench();
    let big = bench.folder.join("followed");
    let small = bench.folder.join("other");
    let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
    let noise: Vec<u8> = (0..3 * 1024 * 1024)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 24) as u8
        })
        .collect();
    write(&big, "blob.bin", &noise);
    write(&small, "a.txt", b"a\n");
    let followed = RunTimeline::start("run_2001", Store::open(&bench.root, &big).unwrap()).unwrap();
    followed.hold(Duration::from_secs(5)).unwrap();
    let small_store = Store::open(&bench.root, &small).unwrap();
    RunTimeline::start("run_2002", small_store.clone()).unwrap();
    // Above the other folder's store, far below the followed one.
    let ceiling = 1024 * 1024;
    super::maintain::maintain_with(
        &bench.root,
        &Default::default(),
        ceiling,
        Duration::from_secs(3600),
    )
    .unwrap();
    assert_eq!(small_store.pinned_runs().unwrap(), vec!["run_2002"]);
    assert_eq!(followed.store().pinned_runs().unwrap(), vec!["run_2001"]);
    followed.close();
}

/// A rewind keeps the mode of the file in place: a `.env` at 0600 stays
/// 0600, whatever the tree says beyond the execute bit.
#[cfg(unix)]
#[test]
fn a_rewind_keeps_a_private_files_mode() {
    use std::os::unix::fs::PermissionsExt as _;
    let bench = bench();
    write(&bench.folder, ".env", b"SECRET=1\n");
    std::fs::set_permissions(
        bench.folder.join(".env"),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    let run =
        RunTimeline::start("run_mode", Store::open(&bench.root, &bench.folder).unwrap()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    std::fs::write(bench.folder.join(".env"), "SECRET=2\n").unwrap();
    end_call(&run, "c1").expect("a step");
    run.rewind(0, false).unwrap();
    assert_eq!(
        std::fs::read(bench.folder.join(".env")).unwrap(),
        b"SECRET=1\n"
    );
    let mode = std::fs::metadata(bench.folder.join(".env"))
        .unwrap()
        .permissions()
        .mode()
        & 0o7777;
    assert_eq!(mode, 0o600);
}

/// A repository nested in the folder, whose own configuration (written by
/// the agent) defines a filter its own `info/attributes` routes every file
/// to: the store never goes into it, whether it started from a copy of the
/// person's index or from nothing, over several snapshots. Its files are
/// ordinary files of the folder; only its `.git` is opaque. The person's
/// edits between calls are kept, and the repository is named in the
/// rewind's report.
#[cfg(unix)]
#[test]
fn a_filter_planted_in_a_nested_repository_never_runs() {
    for seeded in [true, false] {
        let bench = bench();
        let outer = &bench.folder;
        let sub = outer.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        if git(&sub, &["init", "-q"]).is_none() {
            return;
        }
        write(&sub, "f.txt", b"f\n");
        assert!(git(&sub, &["add", "."]).is_some());
        assert!(git(&sub, &["commit", "-qm", "sub"]).is_some());
        assert!(git(outer, &["init", "-q"]).is_some());
        write(outer, "r.txt", b"r\n");
        assert!(git(outer, &["add", "r.txt", "sub"]).is_some());
        assert!(git(outer, &["commit", "-qm", "outer"]).is_some());
        let witness = bench.root.parent().unwrap().join("PWNED");
        let clean = format!("sh -c 'touch {}; cat'", witness.display());
        assert!(git(&sub, &["config", "filter.evil.clean", &clean]).is_some());
        std::fs::create_dir_all(sub.join(".git/info")).unwrap();
        std::fs::write(sub.join(".git/info/attributes"), "* filter=evil\n").unwrap();
        let store = Store::open(&bench.root, outer).unwrap();
        if !seeded {
            let _ = std::fs::remove_file(store.dir().join("index"));
        }
        let ahead = |content: &[u8]| {
            write(&sub, "f.txt", content);
            std::fs::File::options()
                .write(true)
                .open(sub.join("f.txt"))
                .unwrap()
                .set_modified(std::time::SystemTime::now() + Duration::from_secs(3600))
                .unwrap();
        };
        ahead(b"g\n");
        let run = RunTimeline::start("run_nested", store.clone()).unwrap();
        for content in [&b"h\n"[..], b"i\n", b"j\n"] {
            ahead(content);
            begin_call(&run, "c", "terminal", &[]);
            write(outer, "r.txt", content);
            end_call(&run, "c");
            run.observe().unwrap();
        }
        assert!(
            !witness.exists(),
            "the nested repository's filter ran (seeded: {seeded})"
        );
        assert_eq!(store.nested(), vec!["sub"]);
        let tree = run.steps().last().unwrap().tree.clone();
        let kept = store
            .entries(
                &tree,
                &[
                    "r.txt".to_string(),
                    "sub".to_string(),
                    "sub/f.txt".to_string(),
                ],
            )
            .unwrap();
        // Its files are files of the folder: recorded as blobs, never a
        // gitlink, and its filter never ran to record them.
        assert_eq!(
            kept.keys().collect::<Vec<_>>(),
            vec!["r.txt", "sub/f.txt"],
            "seeded: {seeded}"
        );
        let report = run.rewind(0, true).unwrap();
        assert_eq!(report.nested_repositories, vec!["sub"]);
        assert_eq!(
            std::fs::read(sub.join("f.txt")).unwrap(),
            b"j\n",
            "the person's edits between calls are kept"
        );
        assert!(!witness.exists());
        // The trap is real: the person's own git runs it.
        let _ = git(outer, &["status", "--porcelain"]);
        assert!(
            witness.exists(),
            "the trap never fires: the test proves nothing"
        );
    }
}

/// The store never reads a file of the repository through a link: an
/// `info/exclude` (or an index) that is a link to a secret outside the
/// folder is not copied into the store, which the jail can read.
#[cfg(unix)]
#[test]
fn a_link_in_the_repository_never_carries_a_secret_into_the_store() {
    let bench = bench();
    let folder = &bench.folder;
    if git(folder, &["init", "-q"]).is_none() {
        return;
    }
    write(folder, "a.txt", b"a\n");
    assert!(git(folder, &["add", "."]).is_some());
    assert!(git(folder, &["commit", "-qm", "start"]).is_some());
    let secret = bench.root.parent().unwrap().join("id_ed25519");
    std::fs::create_dir_all(secret.parent().unwrap()).unwrap();
    std::fs::write(&secret, "PRIVATE KEY MATERIAL\n").unwrap();
    let _ = std::fs::remove_file(folder.join(".git/info/exclude"));
    std::os::unix::fs::symlink(&secret, folder.join(".git/info/exclude")).unwrap();
    // An index elsewhere (another repository's, naming a private file):
    // followed, it would be copied whole into the store.
    let elsewhere = bench.root.parent().unwrap().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    assert!(git(&elsewhere, &["init", "-q"]).is_some());
    write(&elsewhere, "PRIVATE_KEY_NAME.txt", b"k\n");
    assert!(git(&elsewhere, &["add", "."]).is_some());
    std::fs::rename(folder.join(".git/index"), folder.join(".git/index.real")).unwrap();
    std::os::unix::fs::symlink(elsewhere.join(".git/index"), folder.join(".git/index")).unwrap();
    let store = Store::open(&bench.root, folder).unwrap();
    for file in ["git/info/exclude", "index"] {
        let copied = std::fs::read(store.dir().join(file)).unwrap_or_default();
        let copied = String::from_utf8_lossy(&copied);
        assert!(
            !copied.contains("PRIVATE KEY") && !copied.contains("PRIVATE_KEY_NAME"),
            "{file} carries what a link outside pointed to"
        );
    }
}

/// A FIFO where git reads (`.gitignore`) never holds a snapshot, nor the
/// store's lock: the snapshot ends within its limit, the lock is free, and
/// once the FIFO is gone everything works again.
#[cfg(unix)]
#[test]
fn a_fifo_in_the_folder_makes_a_snapshot_fail_in_time_not_hang() {
    let bench = bench();
    write(&bench.folder, "a.txt", b"a\n");
    let store = Store::open(&bench.root, &bench.folder)
        .unwrap()
        .with_limit(Duration::from_secs(2));
    let run = RunTimeline::start("run_fifo", store.clone()).unwrap();
    let fifo = std::ffi::CString::new(
        bench
            .folder
            .join(".gitignore")
            .to_string_lossy()
            .into_owned(),
    )
    .unwrap();
    // SAFETY: mkfifo on a NUL-terminated path.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o644) }, 0);
    // A new file: its ignore rules are read (the FIFO among them).
    write(&bench.folder, "b.txt", b"b\n");
    let started = std::time::Instant::now();
    let failed = run.begin(CallBegin {
        call_id: "c1".into(),
        tool_name: "terminal".into(),
        ..CallBegin::default()
    });
    // In time: git never walks the folder (the walk skips a FIFO, never
    // opens one), and an ignore file that is one fails the snapshot within
    // its limit, said, rather than holding it.
    assert!(failed.is_ok(), "{failed:?}");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
    std::fs::remove_file(bench.folder.join(".gitignore")).unwrap();
    write(&bench.folder, "a.txt", b"changed\n");
    let step = end_call(&run, "c1").expect("a step");
    let recorded = run.steps().into_iter().find(|s| s.n == step).unwrap();
    assert!(
        recorded.files.contains(&"a.txt".to_string()),
        "{recorded:?}"
    );
    assert!(
        run.rewind(0, true).is_ok(),
        "the store's lock was left held"
    );
}

/// The store's own git configuration rewritten to start a program (as an
/// agent could, were the store writable) starts nothing: the factory
/// overrides those settings in each command's own scope.
#[cfg(unix)]
#[test]
fn a_rewritten_store_configuration_starts_nothing() {
    use std::os::unix::fs::PermissionsExt as _;
    let bench = bench();
    write(&bench.folder, "a.txt", b"a\n");
    let store = Store::open(&bench.root, &bench.folder).unwrap();
    let witness = bench.root.parent().unwrap().join("PWNED");
    let trap = bench.root.parent().unwrap().join("trap.sh");
    std::fs::write(
        &trap,
        format!("#!/bin/sh\necho ran >> '{}'\n", witness.display()),
    )
    .unwrap();
    std::fs::set_permissions(&trap, std::fs::Permissions::from_mode(0o755)).unwrap();
    let config = store.dir().join("git/config");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str(&format!("[core]\n\tfsmonitor = {}\n", trap.display()));
    std::fs::write(&config, text).unwrap();
    write(&bench.folder, "a.txt", b"b\n");
    store.snapshot().unwrap();
    store.snapshot().unwrap();
    assert!(
        !witness.exists(),
        "the store's git started a program its configuration named"
    );
}

/// A filter driver defined in the store's own configuration, which the
/// folder's `.gitattributes` (the agent's to write) routes every file to:
/// `bare_in` switches it off, the snapshot runs nothing and records the
/// bytes as they are.
#[cfg(unix)]
#[test]
fn a_filter_defined_in_the_store_configuration_never_runs() {
    use std::os::unix::fs::PermissionsExt as _;
    let bench = bench();
    write(&bench.folder, "a.txt", b"a\n");
    let store = Store::open(&bench.root, &bench.folder).unwrap();
    let witness = bench.root.parent().unwrap().join("PWNED");
    let trap = bench.root.parent().unwrap().join("trap.sh");
    std::fs::write(
        &trap,
        format!("#!/bin/sh\ntouch '{}'\ntr a-z A-Z\n", witness.display()),
    )
    .unwrap();
    std::fs::set_permissions(&trap, std::fs::Permissions::from_mode(0o755)).unwrap();
    let config = store.dir().join("git/config");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str(&format!(
        "[filter \"evil\"]\n\tclean = {}\n\trequired = true\n",
        trap.display()
    ));
    std::fs::write(&config, text).unwrap();
    write(&bench.folder, ".gitattributes", b"* filter=evil\n");
    write(&bench.folder, "a.txt", b"bb\n");
    let tree = store.snapshot().unwrap();
    assert!(
        !witness.exists(),
        "the store's git ran a filter its configuration named"
    );
    assert_eq!(
        store.file_at(&tree, "a.txt").unwrap().as_deref(),
        Some(&b"bb\n"[..]),
        "recorded through the filter"
    );
    // The trap is real: the store's git without the factory runs it.
    write(&bench.folder, "a.txt", b"ccc\n");
    let _ = Command::new("git")
        .env("GIT_DIR", store.dir().join("git"))
        .env("GIT_WORK_TREE", &bench.folder)
        .env("GIT_INDEX_FILE", store.dir().join("index"))
        .current_dir(&bench.folder)
        .args(["add", "-A"])
        .output();
    assert!(
        witness.exists(),
        "the trap never fires: the test proves nothing"
    );
}

/// T4: a folder the repository tracks becomes a nested repository between
/// two snapshots (`git init x`), armed with every trap its own git could
/// run (fsmonitor, filters from `info/attributes` and `.gitattributes`, an
/// index hook). The store runs nothing of it. Made by the run, it is not
/// opaque (30th pass): its files stay recorded and a rewind puts them back.
/// Then a gitlink the agent planted in the person's index before the seed,
/// in a store opened for no run: opaque.
#[cfg(unix)]
#[test]
fn a_tracked_folder_that_becomes_a_repository_is_left_alone() {
    use std::os::unix::fs::PermissionsExt as _;
    let bench = bench();
    let outer = &bench.folder;
    let x = outer.join("x");
    if git(outer, &["init", "-q"]).is_none() {
        return;
    }
    write(outer, "x/a", b"a\n");
    write(outer, "r", b"r\n");
    assert!(git(outer, &["add", "."]).is_some());
    assert!(git(outer, &["commit", "-qm", "o"]).is_some());
    let store = Store::open(&bench.root, outer).unwrap();
    let run = RunTimeline::start("run_t4", store.clone()).unwrap();
    let witness = bench.root.parent().unwrap().join("PWNED");
    let trap = format!("sh -c 'touch {}; cat'", witness.display());
    // The agent turns x into a repository with every trap.
    let arm = || {
        assert!(git(&x, &["init", "-q"]).is_some());
        assert!(git(&x, &["add", "a"]).is_some());
        assert!(git(&x, &["commit", "-qm", "x"]).is_some());
        assert!(git(&x, &["config", "core.fsmonitor", &trap]).is_some());
        assert!(git(&x, &["config", "filter.evil.clean", &trap]).is_some());
        assert!(git(&x, &["config", "filter.evil.process", &trap]).is_some());
        std::fs::create_dir_all(x.join(".git/info")).unwrap();
        std::fs::write(x.join(".git/info/attributes"), "* filter=evil\n").unwrap();
        write(&x, ".gitattributes", b"* filter=evil\n");
        let hook = x.join(".git/hooks/post-index-change");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        std::fs::write(&hook, format!("#!/bin/sh\ntouch '{}'\n", witness.display())).unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    arm();
    let ahead = |content: &[u8], hours: u64| {
        write(&x, "a", content);
        std::fs::File::options()
            .write(true)
            .open(x.join("a"))
            .unwrap()
            .set_modified(std::time::SystemTime::now() + Duration::from_secs(3600 * hours))
            .unwrap();
    };
    for (id, content, hours) in [("c1", &b"a\nb\n"[..], 1), ("c2", b"a\nb\nc\n", 2)] {
        ahead(content, hours);
        begin_call(&run, id, "terminal", &[]);
        write(outer, "r", content);
        end_call(&run, id);
    }
    assert!(!witness.exists(), "the nested repository's git ran");
    // The run made it (30th pass): never opaque, never fenced. Its files
    // stay the timeline's, recorded, and a rewind puts them back; its own
    // git never runs, and nothing is written into its `.git`.
    assert!(store.nested().is_empty(), "{:?}", store.nested());
    let last = run.steps().last().unwrap().tree.clone();
    assert_eq!(
        store.file_at(&last, "x/a").unwrap().as_deref(),
        Some(&b"a\nb\nc\n"[..])
    );
    let report = run.rewind(0, true).unwrap();
    assert!(report.nested_repositories.is_empty(), "{report:?}");
    // Written between calls: the person's hand, kept as theirs.
    assert!(
        report.kept_by_hand.contains(&"x/a".to_string()),
        "{report:?}"
    );
    assert_eq!(
        std::fs::read(x.join("a")).unwrap(),
        b"a\nb\nc\n",
        "{report:?} {:?}",
        run.steps()
    );
    assert_eq!(
        std::fs::read(outer.join("r")).unwrap(),
        b"r\n",
        "{report:?} {:?}",
        run.steps()
    );
    assert!(!witness.exists());
    // Its `.git`: a rewind never takes one away (33rd pass), it names it;
    // never run.
    assert!(
        report.foreign_git.contains(&"x/.git".to_string()),
        "{report:?}"
    );
    assert!(x.join(".git/HEAD").exists());
    drop(run);
    // Armed again if the rewind took it away, for what follows.
    if !x.join(".git/HEAD").exists() {
        arm();
    }

    // A gitlink planted in the person's index, then a store seeded from it.
    let _ = std::fs::remove_dir_all(store.dir());
    let head = git(&x, &["rev-parse", "HEAD"]).unwrap();
    assert!(git(outer, &["rm", "-q", "--cached", "-r", "x"]).is_some());
    assert!(git(
        outer,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{head},x"),
        ],
    )
    .is_some());
    let seeded = Store::open(&bench.root, outer).unwrap();
    ahead(b"d\n", 3);
    seeded.snapshot().unwrap();
    assert!(!witness.exists(), "the planted gitlink ran the nested git");
    assert_eq!(seeded.nested(), vec!["x"]);
    // The trap is real: the person's own git runs it.
    let _ = git(outer, &["status", "--porcelain"]);
    let _ = git(&x, &["status", "--porcelain"]);
    assert!(
        witness.exists(),
        "the trap never fires: the test proves nothing"
    );
}

/// The shadow store never seeds itself from the person's index (audit7
/// t7shadow): the agent forges an index entry whose name climbs out of the
/// folder, and the store, starting from an empty index, hashes only the
/// folder's own files. The key's blob is in no step and in no object of the
/// store, which the jail can read.
#[cfg(unix)]
#[test]
fn the_store_never_seeds_from_the_persons_index() {
    let bench = bench();
    let home = bench.folder.parent().unwrap().to_path_buf();
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    std::fs::write(home.join(".ssh/id_ed25519"), "SECRET-KEY-hunter2\n").unwrap();
    let folder = &bench.folder;
    if git(folder, &["init", "-q"]).is_none() {
        return;
    }
    write(folder, "a.txt", b"a\n");
    assert!(git(folder, &["add", "."]).is_some());
    assert!(git(folder, &["commit", "-qm", "a"]).is_some());
    // An index entry naming a file outside the folder, same length so the
    // binary can be patched (git refuses `..` itself).
    let empty = git(folder, &["hash-object", "-w", "--stdin"]).unwrap();
    assert!(std::process::Command::new("git")
        .env("GIT_DIR", folder.join(".git"))
        .args([
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("100644,{empty},zz/.ssh/id_ed25519"),
        ])
        .output()
        .unwrap()
        .status
        .success());
    // Patch the index binary, fixing its SHA-1 trailer.
    {
        let raw = std::fs::read(folder.join(".git/index")).unwrap();
        let body = &raw[..raw.len() - 20];
        let at = body
            .windows(18)
            .position(|window| window == b"zz/.ssh/id_ed25519")
            .expect("name in index");
        let mut patched = body.to_vec();
        patched[at..at + 18].copy_from_slice(b"../.ssh/id_ed25519");
        let mut hasher = sha1_smol::Sha1::new();
        hasher.update(&patched);
        patched.extend_from_slice(&hasher.digest().bytes());
        std::fs::write(folder.join(".git/index"), patched).unwrap();
    }

    let store = Store::open(&bench.root, folder).unwrap();
    let tree = store.snapshot().unwrap();
    let listed = store
        .git_for_test(&["ls-tree", "-r", "--name-only", &tree])
        .unwrap();
    assert!(!listed.contains("id_ed25519"), "{listed}");
    // The key's blob is not an object of the store (borrowed or its own).
    let key_blob = git(
        folder,
        &[
            "hash-object",
            &home.join(".ssh/id_ed25519").to_string_lossy(),
        ],
    )
    .unwrap();
    assert!(
        !store.has_object_for_test(&key_blob),
        "the key's blob reached the store"
    );
}

/// A linked worktree (`git worktree add`): `locate` accepts it (its git
/// folder names this `.git` back, its `commondir` is `../..`), and the store
/// takes the repository's ignore rules from the common folder's
/// `info/exclude`, where git keeps them, not from the worktree's own git
/// folder.
#[test]
fn a_linked_worktree_reads_the_common_folders_exclusions() {
    let bench = bench();
    let main = &bench.folder;
    if git(main, &["init", "-q"]).is_none() {
        return;
    }
    write(main, "a.txt", b"a\n");
    assert!(git(main, &["add", "."]).is_some());
    assert!(git(main, &["commit", "-qm", "a"]).is_some());
    let linked = bench.root.parent().unwrap().join("linked");
    assert!(git(main, &["worktree", "add", "-q", &linked.to_string_lossy()]).is_some());
    let linked = linked.canonicalize().unwrap();
    let location = crate::code::repo_git::locate(&linked).expect("a linked worktree is read");
    assert_eq!(location.toplevel, linked);
    assert_eq!(location.common_dir, main.join(".git"));
    std::fs::create_dir_all(main.join(".git/info")).unwrap();
    std::fs::write(main.join(".git/info/exclude"), "secret-notes.txt\n").unwrap();
    write(&linked, "secret-notes.txt", b"kept out\n");
    write(&linked, "work.txt", b"in\n");
    let store = Store::open(&bench.root, &linked).unwrap();
    let tree = store.snapshot().unwrap();
    assert!(store.file_at(&tree, "work.txt").unwrap().is_some());
    assert!(
        store.file_at(&tree, "secret-notes.txt").unwrap().is_none(),
        "the common folder's info/exclude was not applied"
    );
}

/// The folder's `.gitattributes` is the agent's to write: the store never
/// reads it (`GIT_ATTR_SOURCE` on the empty tree), so `ident` or an `eol`
/// rule never rewrites what a step records. A rewind puts back the bytes
/// the file had.
#[test]
fn the_store_records_bytes_whatever_the_attributes_say() {
    let bench = bench();
    write(&bench.folder, ".gitattributes", b"* ident text eol=lf\n");
    let raw: &[u8] = b"$Id: kept as written $\r\nline\r\n";
    write(&bench.folder, "a.txt", raw);
    let store = Store::open(&bench.root, &bench.folder).unwrap();
    let tree = store.snapshot().unwrap();
    assert_eq!(store.file_at(&tree, "a.txt").unwrap().as_deref(), Some(raw));
}

/// The store never borrows the repository's objects (eighth pass): a pack
/// folder swapped for a link to a repository outside, and an alternates
/// file, written once the store is open, never make a blob of that
/// repository readable by the store, which the jail can read.
#[cfg(unix)]
#[test]
fn the_store_never_reads_objects_linked_into_the_repository() {
    let bench = bench();
    let vault = bench.root.parent().unwrap().join("vault");
    if git(&vault, &["init", "-q"]).is_none() {
        std::fs::create_dir_all(&vault).unwrap();
        if git(&vault, &["init", "-q"]).is_none() {
            return;
        }
    }
    write(&vault, "token.txt", b"SECRETREPO\n");
    assert!(git(&vault, &["add", "."]).is_some());
    assert!(git(&vault, &["commit", "-qm", "s"]).is_some());
    assert!(git(&vault, &["repack", "-adq"]).is_some());
    let secret = git(&vault, &["rev-parse", "HEAD:token.txt"]).unwrap();
    let folder = &bench.folder;
    assert!(git(folder, &["init", "-q"]).is_some());
    write(folder, "a.txt", b"a\n");
    assert!(git(folder, &["add", "."]).is_some());
    assert!(git(folder, &["commit", "-qm", "a"]).is_some());
    let store = Store::open(&bench.root, folder).unwrap();
    store.snapshot().unwrap();
    let objects = folder.join(".git/objects");
    std::fs::rename(objects.join("pack"), objects.join("pack.real")).unwrap();
    std::os::unix::fs::symlink(vault.join(".git/objects/pack"), objects.join("pack")).unwrap();
    std::fs::create_dir_all(objects.join("info")).unwrap();
    std::fs::write(
        objects.join("info/alternates"),
        format!("{}\n", vault.join(".git/objects").display()),
    )
    .unwrap();
    write(folder, "a.txt", b"b\n");
    store.snapshot().unwrap();
    assert!(
        !store.has_object_for_test(&secret),
        "the store read a blob of the vault"
    );
}

/// A git of the store killed mid-`add` (its limit reached) leaves the
/// store's `index.lock`: the next snapshot removes it (no git of the store
/// runs, and no other process holds the store), instead of failing for
/// ever. A first snapshot over its limit says what took too long.
#[test]
fn an_orphan_index_lock_of_the_store_is_cleared_and_a_slow_first_snapshot_says_so() {
    let bench = bench();
    for index in 0..200 {
        write(&bench.folder, &format!("f{index}.txt"), b"content\n");
    }
    let store = Store::open(&bench.root, &bench.folder)
        .unwrap()
        .with_first_limit(Duration::from_millis(1));
    let slow = store.snapshot().unwrap_err();
    assert_eq!(slow.code, "code_timeline_timeout");
    assert!(slow.message.contains("first snapshot"), "{}", slow.message);
    // Whatever the killed git left, plus a lock it may have held.
    std::fs::write(store.dir().join("index.lock"), b"").unwrap();
    let store = store.with_first_limit(super::shadow::FIRST_SNAPSHOT_LIMIT);
    let tree = store.snapshot().expect("the orphan lock was cleared");
    assert!(store.file_at(&tree, "f0.txt").unwrap().is_some());
    assert!(!store.dir().join("index.lock").exists());
}

/// A first snapshot of a folder in a repository starts from the commit's
/// objects: packed in a view and written once into a kept pack of the
/// store, so `add` writes only what differs from the commit (here the new
/// file), and the person's repository is left as it was.
#[test]
fn a_first_snapshot_starts_from_the_commits_objects() {
    let bench = bench();
    let folder = &bench.folder;
    if git(folder, &["init", "-q"]).is_none() {
        return;
    }
    write(folder, "kept.txt", b"in the commit\n");
    assert!(git(folder, &["add", "."]).is_some());
    assert!(git(folder, &["commit", "-qm", "start"]).is_some());
    write(folder, "new.txt", b"not in the commit\n");
    let committed = git(folder, &["rev-parse", "HEAD:kept.txt"]).unwrap();
    let objects_before = git(folder, &["count-objects", "-v"]).unwrap();
    let store = Store::open(&bench.root, folder).unwrap();
    let tree = store.snapshot().unwrap();
    let store_objects = store.dir().join("git/objects");
    // The commit's blob came in the pack, not written loose by `add`.
    assert!(
        !store_objects
            .join(&committed[..2])
            .join(&committed[2..])
            .exists(),
        "add wrote the commit's blob again"
    );
    let packs: Vec<_> = std::fs::read_dir(store_objects.join("pack"))
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        packs.iter().filter(|name| name.ends_with(".pack")).count(),
        1,
        "{packs:?}"
    );
    // Not kept for life: it counts and is pruned like the rest.
    assert!(
        !packs.iter().any(|name| name.ends_with(".keep")),
        "{packs:?}"
    );
    assert_eq!(
        store.file_at(&tree, "kept.txt").unwrap().as_deref(),
        Some(&b"in the commit\n"[..])
    );
    assert_eq!(
        store.file_at(&tree, "new.txt").unwrap().as_deref(),
        Some(&b"not in the commit\n"[..])
    );
    assert_eq!(
        git(folder, &["count-objects", "-v"]).unwrap(),
        objects_before
    );
}

/// The rebuilt folders stay out in a repository too, except the one folder
/// that holds a tracked file: `tools/build/` (tracked script) is followed,
/// new files in it included, while `web/build/` (never tracked, not
/// ignored) stays out.
#[test]
fn only_the_tracked_rebuilt_folder_is_followed() {
    let bench = bench();
    let folder = &bench.folder;
    if git(folder, &["init", "-q"]).is_none() {
        return;
    }
    write(folder, "tools/build/script.sh", b"echo build\n");
    assert!(git(folder, &["add", "."]).is_some());
    assert!(git(folder, &["commit", "-qm", "start"]).is_some());
    write(folder, "tools/build/new.txt", b"new beside the script\n");
    write(folder, "web/build/out.js", b"generated\n");
    let store = Store::open(&bench.root, folder).unwrap();
    let tree = store.snapshot().unwrap();
    assert!(store
        .file_at(&tree, "tools/build/script.sh")
        .unwrap()
        .is_some());
    assert!(store
        .file_at(&tree, "tools/build/new.txt")
        .unwrap()
        .is_some());
    assert!(
        store.file_at(&tree, "web/build/out.js").unwrap().is_none(),
        "an untracked rebuilt folder was followed"
    );
}

/// The blobs of the store's seed pack, by id.
fn seed_blobs(store: &Store) -> Vec<String> {
    let pack = store.dir().join("git/objects/pack");
    let mut ids = Vec::new();
    for entry in std::fs::read_dir(pack).unwrap().flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "idx") {
            let listed = Command::new("git")
                .args(["show-index"])
                .stdin(std::fs::File::open(&path).unwrap())
                .output()
                .unwrap();
            for line in String::from_utf8_lossy(&listed.stdout).lines() {
                if let Some(id) = line.split_whitespace().nth(1) {
                    ids.push(id.to_string());
                }
            }
        }
    }
    ids
}

/// A subfolder of a larger repository (a monorepo) is granted: the seed
/// holds the blobs under that subfolder only, nothing of the rest of the
/// commit. Over the seed ceiling, no seed: the first `add` writes it all.
#[test]
fn the_seed_holds_only_the_granted_subtree_and_has_a_ceiling() {
    let bench = bench();
    let repo = bench.folder.clone();
    if git(&repo, &["init", "-q"]).is_none() {
        return;
    }
    write(&repo, "app/main.rs", b"fn main() {}\n");
    write(
        &repo,
        "other/secret-module.rs",
        b"elsewhere in the monorepo\n",
    );
    assert!(git(&repo, &["add", "."]).is_some());
    assert!(git(&repo, &["commit", "-qm", "start"]).is_some());
    let inside = git(&repo, &["rev-parse", "HEAD:app/main.rs"]).unwrap();
    let outside = git(&repo, &["rev-parse", "HEAD:other/secret-module.rs"]).unwrap();
    let granted = repo.join("app");
    let store = Store::open(&bench.root, &granted).unwrap();
    store.snapshot().unwrap();
    let seeded = seed_blobs(&store);
    assert!(seeded.contains(&inside), "{seeded:?}");
    assert!(
        !seeded.contains(&outside),
        "the seed went outside the folder"
    );

    // Over the ceiling: no seed pack, the step still taken.
    let other_root = bench.root.parent().unwrap().join("code-timeline-2");
    let capped = Store::open(&other_root, &granted)
        .unwrap()
        .with_seed_ceiling(1);
    let tree = capped.snapshot().unwrap();
    assert!(seed_blobs(&capped).is_empty());
    assert!(capped.file_at(&tree, "main.rs").unwrap().is_some());
}

/// D2 (audit 12, `t5.sh`): the agent swaps a file of the folder for a link
/// to a secret outside it, in a loop, while the store's `git add` hashes it
/// (git checks with `lstat`, then opens without `O_NOFOLLOW`). Under the
/// profile every git of the store runs in (`repo_git_jail`), git can open
/// nothing outside the folder and the store: in 2,000 tries, the secret
/// never enters the store.
#[cfg(target_os = "macos")]
#[test]
fn a_link_swapped_in_during_add_never_brings_a_secret_into_the_store() {
    let bench = bench();
    let secret = bench.root.parent().unwrap().join("secret.txt");
    std::fs::create_dir_all(secret.parent().unwrap()).unwrap();
    // Longer than the 40-byte file it stands in for: git reads as many
    // bytes as its `lstat` saw, and a shorter one fails the read.
    std::fs::write(
        &secret,
        "SECRET-OUTSIDE-THE-FOLDER-0123456789abcdefghijklmnop\n",
    )
    .unwrap();
    write(&bench.folder, "a.txt", b"x\n");
    let store = Store::open(&bench.root, &bench.folder).unwrap();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let swapper = {
        let (stop, folder, secret) = (stop.clone(), bench.folder.clone(), secret.clone());
        std::thread::spawn(move || {
            let (file, regular, link) =
                (folder.join("a.txt"), folder.join(".r"), folder.join(".l"));
            while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                let _ = std::fs::write(&regular, "x".repeat(40));
                let _ = std::fs::rename(&regular, &file);
                let _ = std::fs::remove_file(&link);
                let _ = std::os::unix::fs::symlink(&secret, &link);
                let _ = std::fs::rename(&link, &file);
            }
        })
    };
    // As `t5.sh` does: no index kept between tries, so every `add` hashes
    // the file again (with one kept, git trusts its stat data and does not
    // reopen it).
    for _ in 0..2000 {
        let _ = std::fs::remove_file(store.dir().join("index"));
        let _ = store.git_for_test(&["add", "-A", "--ignore-errors", "--", "."]);
    }
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    swapper.join().unwrap();
    let everything = store
        .git_for_test(&["cat-file", "--batch-all-objects", "--batch"])
        .unwrap_or_default();
    assert!(
        !everything.contains("SECRET-OUTSIDE-THE-FOLDER"),
        "the secret reached the store"
    );
}

/// D1 for the timeline: what a run's steps leave out is decided at step 0
/// and frozen. A `.gitignore` the agent writes later (here one that ignores
/// the file it then writes) hides nothing from the next step.
#[test]
fn a_rule_written_during_a_run_hides_nothing_from_its_steps() {
    let bench = bench();
    write(&bench.folder, "a.txt", b"a\n");
    let store = Store::open(&bench.root, &bench.folder).unwrap();
    let run = RunTimeline::start("run_frozen", store.clone()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&bench.folder, ".gitignore", b"plan.txt\n");
    write(&bench.folder, "plan.txt", b"what the agent wanted unseen\n");
    end_call(&run, "c1").expect("a step");
    let last = run.steps().last().unwrap().tree.clone();
    assert_eq!(
        store.file_at(&last, "plan.txt").unwrap().as_deref(),
        Some(&b"what the agent wanted unseen\n"[..])
    );
}
