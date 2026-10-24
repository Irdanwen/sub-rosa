//! The shadow store on its own: a folder without git, a repository whose
//! objects it borrows, what it leaves out, and how it stays bounded.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::shadow::{ChangeKind, Store, MAX_UNTRACKED_BYTES};
use super::{CallBegin, CallEnd, RunTimeline};

struct Bench {
    _dir: tempfile::TempDir,
    root: PathBuf,
    folder: PathBuf,
}

fn bench() -> Bench {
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

fn write(folder: &Path, name: &str, text: &[u8]) {
    let path = folder.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn git(folder: &Path, args: &[&str]) -> Option<String> {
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

#[test]
fn a_repository_lends_its_objects_and_is_never_written() {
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
    // The committed file's blob is read through the alternates, not copied.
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
    assert!(!shadow_objects.join(&blob[..2]).join(&blob[2..]).exists());
    let alternates = std::fs::read_to_string(shadow_objects.join("info/alternates")).unwrap();
    assert!(alternates.trim().ends_with(".git/objects"), "{alternates}");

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
    store
        .maintain_with(Some("run_0002"), 1, Duration::from_secs(3600))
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
            background: None,
        })
        .unwrap();
    let second = run
        .end(CallEnd {
            call_id: "c2".into(),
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
            background: None,
        })
        .unwrap(),
        None
    );
    assert_eq!(run.strategy_for("c1").as_deref(), Some("line_trimmed"));
    assert_eq!(run.steps().len(), 1);
}
