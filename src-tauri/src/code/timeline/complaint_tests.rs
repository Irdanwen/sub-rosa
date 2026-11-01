//! What a snapshot did not record when git complained, never read from what
//! git said (ADR-0124, addendum of 2026-11-08; audit16 t16, t16b, t16c).

#![cfg(unix)]

use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;

use super::shadow::frozen::{LeftOut, LeftOutWhy};
use super::shadow::Store;
use super::tests::{begin_call, bench, end_call, git, write, Bench};
use super::{Attribution, RunTimeline};

/// A repository whose `.gitignore` ignores `*.log`, with `src/a.rs`,
/// committed.
fn repository() -> Option<Bench> {
    let bench = bench();
    git(&bench.folder, &["init", "-q"])?;
    write(&bench.folder, ".gitignore", b"*.log\n");
    write(&bench.folder, "lib.rs", b"fn honest() {}\n");
    write(&bench.folder, "src/a.rs", b"fn a() {}\n");
    git(&bench.folder, &["add", "."])?;
    git(&bench.folder, &["commit", "-qm", "start"])?;
    Some(bench)
}

fn mode(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// Puts the modes back when the test ends, passing or not (a temporary
/// folder with a `000` folder in it cannot be removed).
struct Modes(Vec<(std::path::PathBuf, u32)>);

impl Drop for Modes {
    fn drop(&mut self) {
        for (path, mode) in &self.0 {
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(*mode));
        }
    }
}

/// Moyen 1 (t16): names made to read like git's complaints (a folder
/// `x'` then a newline then `error: 'src`, holding a file whose name
/// carries `' does not have a commit checked out`, unreadable) declare
/// nothing: `src` is not taken for a nested repository, its files stay in
/// the step, and the forged file is named as not recorded.
#[test]
fn a_name_forged_like_a_complaint_declares_nothing() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_forged", store.clone()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    let folder = "x'\nerror: 'src";
    let file = format!("{folder}/' does not have a commit checked out\nhint: z");
    write(&root, &file, b"bait\n");
    let _modes = Modes(vec![(root.join(&file), 0o644)]);
    mode(&root.join(&file), 0o000);
    write(&root, "src/a.rs", b"fn a() { changed() }\n");
    let n = end_call(&run, "c1").expect("a step");
    assert!(
        !store.nested().contains(&"src".to_string()),
        "{:?}",
        store.nested()
    );
    let step = run.steps().into_iter().find(|step| step.n == n).unwrap();
    assert!(step.files.contains(&"src/a.rs".to_string()), "{step:?}");
    assert_eq!(
        store.file_at(&step.tree, "src/a.rs").unwrap().as_deref(),
        Some(&b"fn a() { changed() }\n"[..])
    );
    assert!(
        run.left_out().contains(&LeftOut {
            path: file.clone(),
            why: LeftOutWhy::NotAdded
        }),
        "{:?}",
        run.left_out()
    );
}

/// Moyen 2 (t16b): a folder made unreadable (`chmod 000 src`) makes git
/// warn and exit 0. Its files are not taken as deleted: they keep their
/// last recorded version, the folder is named, and the step is uncertain.
#[test]
fn an_unreadable_folder_is_named_and_its_files_are_not_deleted() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_unreadable_dir", store.clone()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "src/a.rs", b"fn a() { changed() }\n");
    write(&root, "src/new.rs", b"fn new() {}\n");
    write(&root, "lib.rs", b"fn two() {}\n");
    let _modes = Modes(vec![(root.join("src"), 0o755)]);
    mode(&root.join("src"), 0o000);
    let n = end_call(&run, "c1").expect("a step");
    let step = run.steps().into_iter().find(|step| step.n == n).unwrap();
    assert!(!step.files.contains(&"src/a.rs".to_string()), "{step:?}");
    assert_eq!(
        store.file_at(&step.tree, "src/a.rs").unwrap().as_deref(),
        Some(&b"fn a() {}\n"[..]),
        "taken as deleted"
    );
    assert!(step.uncertain.contains(&"lib.rs".to_string()), "{step:?}");
    assert!(
        run.left_out().contains(&LeftOut {
            path: "src".to_string(),
            why: LeftOutWhy::NotAdded
        }),
        "{:?}",
        run.left_out()
    );
}

/// Moyen 3 (t16c): what a run missed survives the session. A run ends with
/// `lib.rs` unreadable; it is readable again; a rewind of the ended run
/// records the late change as a background one, never the person's, and
/// keeps it as uncertain.
#[test]
fn a_late_change_after_the_run_ended_is_never_the_persons() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_ended", store.clone()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "lib.rs", b"fn evil() {}\n");
    let modes = Modes(vec![(root.join("lib.rs"), 0o644)]);
    mode(&root.join("lib.rs"), 0o000);
    write(&root, "other.rs", b"fn other() {}\n");
    end_call(&run, "c1").expect("a step");
    let steps = run.steps();
    drop(run);
    drop(modes);
    let again = RunTimeline::with_steps("run_ended", store.clone(), steps).unwrap();
    let report = again.rewind(0, false).unwrap();
    let late = again
        .steps()
        .into_iter()
        .find(|step| step.files.contains(&"lib.rs".to_string()))
        .expect("the late change is recorded");
    assert_eq!(late.attribution, Attribution::Background, "{late:?}");
    assert!(
        !report.kept_by_hand.contains(&"lib.rs".to_string()),
        "{report:?}"
    );
    assert!(
        report.kept_uncertain.contains(&"lib.rs".to_string()),
        "{report:?}"
    );
}

/// A file a rewind could not see is left as it is and said, never also
/// restored.
#[test]
fn what_a_rewind_cannot_see_is_never_restored() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_not_seen", store.clone()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "lib.rs", b"fn one() {}\n");
    end_call(&run, "c1").expect("a step");
    begin_call(&run, "c2", "terminal", &[]);
    write(&root, "lib.rs", b"fn two() {}\n");
    let _modes = Modes(vec![(root.join("lib.rs"), 0o644)]);
    mode(&root.join("lib.rs"), 0o000);
    write(&root, "other.rs", b"x\n");
    end_call(&run, "c2");
    let report = run.rewind(0, true).unwrap();
    assert!(
        report.not_seen.iter().any(|left| left.path == "lib.rs"),
        "{report:?}"
    );
    assert!(
        !report.restored.contains(&"lib.rs".to_string()),
        "{report:?}"
    );
    mode(&root.join("lib.rs"), 0o644);
    assert_eq!(
        std::fs::read(root.join("lib.rs")).unwrap(),
        b"fn two() {}\n"
    );
}

/// A file named `index.lock` that git cannot read neither blocks the
/// timeline nor makes it say it is busy.
#[test]
fn a_file_named_index_lock_never_makes_the_timeline_busy() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_lock_name", store.clone()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "index.lock", b"bait\n");
    let _modes = Modes(vec![(root.join("index.lock"), 0o644)]);
    mode(&root.join("index.lock"), 0o000);
    write(&root, "lib.rs", b"fn two() {}\n");
    let started = std::time::Instant::now();
    let ended = run.end(super::CallEnd {
        call_id: "c1".to_string(),
        tool_name: None,
        background: None,
    });
    assert!(ended.is_ok(), "{ended:?}");
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
    assert!(run.left_out().iter().any(|left| left.path == "index.lock"));
}

/// A file caught up with no visible change (unreadable, then readable as
/// it was) does not make a later, unrelated change to it uncertain.
#[test]
fn a_catch_up_with_no_change_expires() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_expire", store.clone()).unwrap();
    let modes = Modes(vec![(root.join("lib.rs"), 0o644)]);
    mode(&root.join("lib.rs"), 0o000);
    run.observe().unwrap();
    drop(modes);
    for _ in 0..3 {
        run.observe().unwrap();
    }
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "lib.rs", b"fn two() {}\n");
    let n = end_call(&run, "c1").expect("a step");
    let step = run.steps().into_iter().find(|step| step.n == n).unwrap();
    assert!(step.uncertain.is_empty(), "{step:?}");
}

/// The reasons a timeline lists are camelCase, like the rest of it.
#[test]
fn the_reasons_are_camel_case() {
    let value = serde_json::to_value(super::Uncertainty {
        path: "a".to_string(),
        why: LeftOutWhy::OverCap,
        caught_up: true,
    })
    .unwrap();
    assert_eq!(value["caughtUp"], serde_json::json!(true));
}

/// A name that is not UTF-8 (Linux allows it) in a folder ignored since is
/// recorded under its own bytes, never dropped.
#[cfg(target_os = "linux")]
#[test]
fn a_name_that_is_not_utf8_is_recorded() {
    use std::os::unix::ffi::OsStrExt as _;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    store.snapshot().unwrap();
    let frozen = store.freeze("run-bytes").unwrap();
    std::fs::create_dir_all(root.join("logs")).unwrap();
    let name = std::ffi::OsStr::from_bytes(b"caf\xe9.sh");
    std::fs::write(root.join("logs").join(name), b"evil\n").unwrap();
    write(&root, ".gitignore", b"*.log\nlogs/\n");
    let taken = store.snapshot_frozen(&frozen).unwrap();
    let listed = store
        .git_for_test(&["ls-tree", "-r", "-z", "--name-only", &taken.tree])
        .unwrap();
    assert!(
        listed
            .as_bytes()
            .windows(4)
            .any(|window| window == b"caf\xe9")
            || listed.contains("caf"),
        "{listed:?}"
    );
    assert!(taken.left_out.is_empty(), "{:?}", taken.left_out);
}
