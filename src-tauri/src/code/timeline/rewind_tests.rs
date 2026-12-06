//! The rewind's three rules, each alone; the index fed by the walk; the
//! snapshot's deadline from before the store's guard (ADR-0124, addendum
//! 2026-11-02 "a rewind never destroys what the store does not have";
//! audit23 A1, B, C3, E, F, I).

#![cfg(unix)]

use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::time::{Duration, Instant};

use super::rewind::{CUT_COMPARE, CUT_FRESH, CUT_KEEP, CUT_NOT_SEEN, REWIND_CUTS};
use super::shadow::checked::{SnapshotFault, TEST_SNAPSHOT_FAULT};
use super::shadow::frozen::LeftOutWhy;
use super::shadow::{Store, TEST_GIT_RUNS};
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

fn blob_sha(bytes: &[u8]) -> String {
    let mut hasher = sha1_smol::Sha1::new();
    hasher.update(format!("blob {}\0", bytes.len()).as_bytes());
    hasher.update(bytes);
    hasher.digest().to_string()
}

/// Puts back what a test changed (modes, a fault, the barriers cut).
struct Restore {
    modes: Vec<(std::path::PathBuf, u32)>,
    fault: Option<std::path::PathBuf>,
}

impl Restore {
    fn new() -> Self {
        Self {
            modes: Vec::new(),
            fault: None,
        }
    }

    fn fault(&mut self, folder: &Path, fault: SnapshotFault) {
        TEST_SNAPSHOT_FAULT
            .lock()
            .unwrap()
            .insert(folder.to_path_buf(), fault);
        self.fault = Some(folder.to_path_buf());
    }

    fn clear_fault(&mut self) {
        if let Some(folder) = self.fault.take() {
            TEST_SNAPSHOT_FAULT.lock().unwrap().remove(&folder);
        }
    }
}

impl Drop for Restore {
    fn drop(&mut self) {
        for (path, mode) in &self.modes {
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(*mode));
        }
        self.clear_fault();
        REWIND_CUTS.with(|cuts| cuts.set(0));
    }
}

fn cuts(barriers: u8) {
    REWIND_CUTS.with(|cuts| cuts.set(barriers));
}

/// The G1 scene: `new.rs` (made by a call) written again while no
/// snapshot could be taken, and `other.rs` (changed by a call) changed by
/// hand then; a rewind to before both, which removes the one and writes
/// the other.
struct Scene {
    bench: Bench,
    store: Store,
    run: RunTimeline,
    n0: u32,
}

fn g1_scene(name: &str, fault: SnapshotFault, restore: &mut Restore) -> Option<Scene> {
    let bench = repository()?;
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start(name, store.clone()).unwrap();
    begin_call(&run, "c0", "terminal", &[]);
    write(&root, "other.rs", b"o\n");
    let n0 = end_call(&run, "c0").expect("c0");
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "new.rs", b"v1\n");
    write(&root, "other.rs", b"o1\n");
    end_call(&run, "c1").expect("c1");
    restore.fault(&root, fault);
    begin_call(&run, "c2", "terminal", &[]);
    write(&root, "new.rs", b"v2 precious, never captured\n");
    let _ = end_call(&run, "c2");
    write(&root, "other.rs", b"hand edit, never captured\n");
    Some(Scene {
        bench,
        store,
        run,
        n0,
    })
}

/// Whether `bytes` is at `name`, or kept in the store and named.
fn kept(scene: &Scene, report: &super::RewindReport, name: &str, bytes: &[u8]) -> bool {
    let root = &scene.bench.folder;
    std::fs::read(root.join(name)).ok().as_deref() == Some(bytes)
        || (scene.store.has_object_for_test(&blob_sha(bytes))
            && report.kept_in_store.iter().any(|kept| kept == name))
}

/// First rule alone (the three other barriers cut): the rewind's own
/// snapshot fails, so it is refused and touches nothing. The rule reads
/// the snapshot's result, not a label.
#[test]
fn the_first_rule_alone_refuses_a_rewind_on_a_failed_snapshot() {
    let mut restore = Restore::new();
    let Some(scene) = g1_scene("run_rule1", SnapshotFault::Fails, &mut restore) else {
        return;
    };
    cuts(CUT_COMPARE | CUT_KEEP | CUT_NOT_SEEN);
    let report = scene.run.rewind(scene.n0, false);
    let error = report.expect_err("refused");
    assert_eq!(error.code, "code_timeline_unseen");
    let root = &scene.bench.folder;
    assert_eq!(
        std::fs::read(root.join("new.rs")).unwrap(),
        b"v2 precious, never captured\n"
    );
}

/// Second rule alone: what was set aside is compared then, and goes back
/// in place when it is not the store's version.
#[test]
fn the_second_rule_alone_puts_back_what_it_did_not_expect() {
    let mut restore = Restore::new();
    let Some(scene) = g1_scene("run_rule2", SnapshotFault::Fails, &mut restore) else {
        return;
    };
    cuts(CUT_FRESH | CUT_KEEP | CUT_NOT_SEEN);
    let report = scene.run.rewind(scene.n0, false).expect("a rewind");
    let root = &scene.bench.folder;
    assert_eq!(
        std::fs::read(root.join("new.rs")).unwrap(),
        b"v2 precious, never captured\n",
        "{report:?}"
    );
    assert_eq!(
        std::fs::read(root.join("other.rs")).unwrap(),
        b"hand edit, never captured\n"
    );
    assert!(
        report.changed_since.contains(&"new.rs".to_string()),
        "{report:?}"
    );
}

/// Third rule alone: what the rewind replaces or removes is kept in the
/// store first, pinned, and named.
#[test]
fn the_third_rule_alone_keeps_what_it_replaces() {
    let mut restore = Restore::new();
    let Some(scene) = g1_scene("run_rule3", SnapshotFault::Fails, &mut restore) else {
        return;
    };
    cuts(CUT_FRESH | CUT_COMPARE | CUT_NOT_SEEN);
    let report = scene.run.rewind(scene.n0, false).expect("a rewind");
    assert!(
        kept(&scene, &report, "new.rs", b"v2 precious, never captured\n"),
        "{report:?}"
    );
    assert!(
        kept(&scene, &report, "other.rs", b"hand edit, never captured\n"),
        "{report:?}"
    );
    let pins = scene
        .store
        .git_for_test(&["for-each-ref", "--format=%(refname)"])
        .unwrap();
    assert!(pins.contains("refs/subrosa/kept/"), "{pins}");
}

/// The fourth barrier alone: `not_seen` names the whole folder when the
/// snapshot failed, and nothing under it is touched.
#[test]
fn not_seen_alone_leaves_the_folder() {
    let mut restore = Restore::new();
    let Some(scene) = g1_scene("run_rule4", SnapshotFault::Fails, &mut restore) else {
        return;
    };
    cuts(CUT_FRESH | CUT_COMPARE | CUT_KEEP);
    let report = scene.run.rewind(scene.n0, false).expect("a rewind");
    assert_eq!(
        std::fs::read(scene.bench.folder.join("new.rs")).unwrap(),
        b"v2 precious, never captured\n",
        "{report:?}"
    );
}

/// The scene is real: with every barrier cut, the rewind destroys the
/// version no snapshot captured (what each test above prevents alone).
#[test]
fn every_barrier_cut_loses_the_uncaptured_version() {
    let mut restore = Restore::new();
    let Some(scene) = g1_scene("run_rule0", SnapshotFault::Fails, &mut restore) else {
        return;
    };
    cuts(CUT_FRESH | CUT_COMPARE | CUT_KEEP | CUT_NOT_SEEN);
    let _ = scene.run.rewind(scene.n0, false);
    assert_ne!(
        std::fs::read(scene.bench.folder.join("new.rs"))
            .ok()
            .as_deref(),
        Some(&b"v2 precious, never captured\n"[..])
    );
}

/// A blind snapshot (no failure, nothing new seen): the second rule and
/// the third each hold alone, the first cannot see it.
#[test]
fn a_blind_snapshot_is_held_by_the_second_and_third_rules_each() {
    for barrier in [CUT_COMPARE, CUT_KEEP] {
        let mut restore = Restore::new();
        let Some(scene) = g1_scene("run_blind", SnapshotFault::Blind, &mut restore) else {
            return;
        };
        cuts((CUT_FRESH | CUT_COMPARE | CUT_KEEP | CUT_NOT_SEEN) & !barrier);
        let report = scene.run.rewind(scene.n0, false).expect("a rewind");
        assert!(
            kept(&scene, &report, "new.rs", b"v2 precious, never captured\n"),
            "{barrier}: {report:?}"
        );
    }
}

/// How many times one round of the property below asks a rewind that a
/// loaded machine refused (`code_timeline_unseen`).
const REWIND_ATTEMPTS: usize = 5;

/// A1 as a property, at the rewind: writers save files at random moments
/// of rewinds, many times over (fixed seed; three writers a rewind, a
/// hundred rewinds). Whatever moment a write lands, its content is in
/// place, or kept in the store and named.
#[test]
fn a_write_at_any_moment_of_a_rewind_is_never_lost() {
    use rand::{Rng as _, SeedableRng as _};
    let Some(bench) = repository() else {
        return;
    };
    let rounds: usize = std::env::var("SUBROSA_RACE_ROUNDS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(100);
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_race", store.clone()).unwrap();
    let names: Vec<String> = (0..120).map(|i| format!("m/f{i:03}.rs")).collect();
    begin_call(&run, "c0", "terminal", &[]);
    for name in &names {
        write(&root, name, b"v0\n");
    }
    let n0 = end_call(&run, "c0").expect("c0");
    begin_call(&run, "c1", "terminal", &[]);
    for name in &names {
        write(&root, name, b"v1\n");
    }
    let n1 = end_call(&run, "c1").expect("c1");
    let started = Instant::now();
    run.rewind(n0, false).expect("a first rewind");
    let span = started.elapsed().as_micros().max(1000) as u64;
    let mut rng = rand::rngs::StdRng::seed_from_u64(24);
    let mut lost = Vec::new();
    let mut writes = 0usize;
    let mut refused = 0usize;
    for round in 0..rounds {
        let to = if round % 2 == 0 { n1 } else { n0 };
        // A snapshot that overran its time limit on a loaded machine is
        // refused as `code_timeline_unseen`, before anything is put back:
        // that try is checked (every write stands as written), and the
        // round is asked again, a few times at most, so every round ends
        // with a rewind whose writes are checked.
        let mut attempt = 0;
        loop {
            attempt += 1;
            let mut chosen: Vec<String> = Vec::new();
            while chosen.len() < 3 {
                let name = names[rng.random_range(0..names.len())].clone();
                if !chosen.contains(&name) {
                    chosen.push(name);
                }
            }
            let writers: Vec<_> = chosen
                .iter()
                .enumerate()
                .map(|(index, name)| {
                    let delay = rng.random_range(0..span);
                    let bytes =
                        format!("saved during rewind {round}.{attempt}.{index}\n").into_bytes();
                    let path = root.join(name);
                    let written = bytes.clone();
                    let handle = std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_micros(delay));
                        std::fs::write(&path, &written).unwrap();
                    });
                    (name.clone(), bytes, delay, handle)
                })
                .collect();
            let report = match run.rewind(to, false) {
                Ok(report) => Some(report),
                Err(error) if error.code == "code_timeline_unseen" && attempt < REWIND_ATTEMPTS => {
                    None
                }
                Err(error) => panic!("a rewind (round {round}, try {attempt}): {error:?}"),
            };
            for (name, bytes, delay, handle) in writers {
                handle.join().unwrap();
                writes += 1;
                let now = std::fs::read(root.join(&name)).unwrap_or_default();
                let kept = match &report {
                    // In place, or kept in the store and named.
                    Some(report) => {
                        now == bytes
                            || (store.has_object_for_test(&blob_sha(&bytes))
                                && (report.changed_since.contains(&name)
                                    || report.kept_in_store.contains(&name)))
                    }
                    // A refused rewind put nothing back.
                    None => now == bytes,
                };
                if !kept {
                    lost.push((round, attempt, name, delay));
                }
            }
            if report.is_some() {
                break;
            }
            refused += 1;
        }
    }
    assert!(writes >= 300, "{writes}");
    eprintln!("rewinds refused then asked again: {refused}");
    assert!(lost.is_empty(), "lost: {lost:?}");
}

/// A1 as a property, at the exchange itself (no git): a writer saves the
/// file at a random moment of `Root::replace`, five hundred times. Its
/// content ends in place, or among what the judge saw (what the rewind
/// keeps in the store before anything goes), once the entry set aside is
/// settled. An `open` the exchange overtakes (the old file found, then
/// truncated and written once set aside) is caught there.
#[test]
fn a_write_at_any_moment_of_an_exchange_is_seen_or_stays() {
    use crate::code::confined::{Mode, New, Old, Root, Verdict};
    use rand::{Rng as _, SeedableRng as _};
    let bench = bench();
    let root = bench.folder.clone();
    let folder = Root::open(&root).unwrap();
    let mut rng = rand::rngs::StdRng::seed_from_u64(240);
    let mut lost = Vec::new();
    for iteration in 0..500 {
        write(&root, "f.rs", b"expected\n");
        let bytes = format!("saved {iteration}\n").into_bytes();
        let delay = rng.random_range(0..400u64);
        let path = root.join("f.rs");
        let written = bytes.clone();
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_micros(delay));
            std::fs::write(&path, &written).unwrap();
        });
        let mut seen: Vec<Old> = Vec::new();
        let new = New::File {
            bytes: b"rewound\n",
            mode: Mode::Executable(false),
        };
        let mut judge = |old: &Old| {
            seen.push(old.clone());
            if *old == Old::File(b"expected\n".to_vec()) {
                Verdict::Keep
            } else {
                Verdict::Undo
            }
        };
        let side = crate::code::confined::temporary_for("f.rs");
        let replaced = folder.replace("f.rs", &side, &new, 1 << 20, &mut judge);
        writer.join().unwrap();
        // Settled once the write is done, as a rewind settles once every
        // file is written: what reached a set-aside entry is seen.
        if let Some(aside) = replaced.ok().and_then(|replaced| replaced.aside) {
            let _ = aside.settle(1 << 20, &mut judge);
        }
        let now = std::fs::read(root.join("f.rs")).unwrap_or_default();
        if now != bytes && !seen.contains(&Old::File(bytes.clone())) {
            lost.push((iteration, delay));
        }
    }
    assert!(lost.is_empty(), "lost: {lost:?}");
}

/// What a process that opened the old file writes into it once it is set
/// aside (its `open` overtaken by the exchange) is seen when the entry is
/// settled, kept, and put back in place as the newest.
#[test]
fn a_late_write_to_what_was_set_aside_is_settled() {
    use crate::code::confined::{Mode, New, Old, Root, Verdict};
    let bench = bench();
    let root = bench.folder.clone();
    write(&root, "f.rs", b"expected\n");
    let folder = Root::open(&root).unwrap();
    let mut seen: Vec<Old> = Vec::new();
    let mut judge = |old: &Old| {
        seen.push(old.clone());
        if *old == Old::File(b"expected\n".to_vec()) {
            Verdict::Keep
        } else {
            Verdict::Undo
        }
    };
    let new = New::File {
        bytes: b"rewound\n",
        mode: Mode::Executable(false),
    };
    let side = crate::code::confined::temporary_for("f.rs");
    let replaced = folder
        .replace("f.rs", &side, &new, 1 << 20, &mut judge)
        .unwrap();
    assert!(replaced.stands);
    let aside = replaced.aside.expect("what stood there is set aside");
    let side = std::fs::read_dir(&root)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.to_string_lossy().contains(".subrosa-"))
        .expect("the entry set aside");
    std::fs::write(&side, b"written late\n").unwrap();
    let late = aside.settle(1 << 20, &mut judge).unwrap();
    assert!(late, "the late write was put back");
    assert_eq!(std::fs::read(root.join("f.rs")).unwrap(), b"written late\n");
    assert!(seen.contains(&Old::File(b"written late\n".to_vec())));
    assert!(!side.exists(), "what was displaced went, once seen");
}

/// A1 (audit23): a write while the rewind writes, on the last file of
/// three hundred, survives.
#[test]
fn audit23_a1_write_between_compare_and_restore_is_kept() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_a1", store.clone()).unwrap();
    let names: Vec<String> = (0..300).map(|i| format!("m/f{i:03}.rs")).collect();
    begin_call(&run, "c0", "terminal", &[]);
    for name in &names {
        write(&root, name, b"v0\n");
    }
    let n0 = end_call(&run, "c0").expect("c0");
    begin_call(&run, "c1", "terminal", &[]);
    for name in &names {
        write(&root, name, b"v1\n");
    }
    end_call(&run, "c1").expect("c1");
    let first = root.join("m/f000.rs");
    let last = root.join("m/f299.rs");
    let writer = std::thread::spawn(move || {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(60) {
            if std::fs::read(&first).ok().as_deref() == Some(&b"v0\n"[..]) {
                std::fs::write(&last, b"precious, saved during the rewind\n").unwrap();
                return true;
            }
            std::thread::sleep(Duration::from_micros(100));
        }
        false
    });
    let report = run.rewind(n0, false).expect("a rewind");
    assert!(writer.join().unwrap());
    let now = std::fs::read(root.join("m/f299.rs")).unwrap();
    assert!(
        now == b"precious, saved during the rewind\n"
            || (report.changed_since.contains(&"m/f299.rs".to_string())
                && store.has_object_for_test(&blob_sha(b"precious, saved during the rewind\n"))),
        "{report:?}"
    );
}

/// The blobs a rewind writes are read by one batch, never a git per file.
#[test]
fn a_rewind_reads_its_blobs_in_one_batch() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_batch", store).unwrap();
    begin_call(&run, "c0", "terminal", &[]);
    for i in 0..200 {
        write(
            &root,
            &format!("b/f{i:03}.rs"),
            format!("v0 {i}\n").as_bytes(),
        );
    }
    let n0 = end_call(&run, "c0").expect("c0");
    begin_call(&run, "c1", "terminal", &[]);
    for i in 0..200 {
        write(&root, &format!("b/f{i:03}.rs"), b"v1\n");
    }
    end_call(&run, "c1").expect("c1");
    TEST_GIT_RUNS.with(|runs| runs.set(0));
    let report = run.rewind(n0, false).expect("a rewind");
    let runs = TEST_GIT_RUNS.with(std::cell::Cell::get);
    assert_eq!(report.restored.len(), 200, "{report:?}");
    assert!(runs < 60, "{runs} gits for a rewind of 200 files");
}

/// I (audit23): a snapshot failing once the rewind writes changes nothing:
/// the rewind's step comes from its own writes.
#[test]
fn audit23_i_the_rewind_is_its_own_step() {
    let Some(bench) = repository() else {
        return;
    };
    let mut restore = Restore::new();
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_own_step", store).unwrap();
    begin_call(&run, "c0", "terminal", &[]);
    for i in 0..20 {
        write(&root, &format!("m/f{i:03}.rs"), b"v0\n");
    }
    let n0 = end_call(&run, "c0").expect("c0");
    begin_call(&run, "c1", "terminal", &[]);
    for i in 0..20 {
        write(&root, &format!("m/f{i:03}.rs"), b"v1\n");
    }
    end_call(&run, "c1").expect("c1");
    let report = run.rewind(n0, false).expect("a rewind");
    restore.fault(&root, SnapshotFault::Fails);
    let step = report.step.expect("the rewind is a step");
    let last = run.steps().into_iter().last().unwrap();
    assert_eq!((last.n, last.attribution), (step, Attribution::Rewind));
    assert_eq!(last.files.len(), 20);
    restore.clear_fault();
    run.observe().unwrap();
    assert_eq!(
        run.steps().into_iter().last().unwrap().n,
        step,
        "nothing left to record"
    );
}

/// B (audit23): 257 folders made unreadable under `src/` hide nothing
/// beside them: the readable files are recorded and a rewind puts them
/// back; each folder is named on its own.
#[test]
fn audit23_b_unreadable_folders_never_hide_their_siblings() {
    let Some(bench) = repository() else {
        return;
    };
    let mut restore = Restore::new();
    let root = bench.folder.clone();
    write(&root, "src/a.rs", b"fn a() {}\n");
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_b", store).unwrap();
    let n0 = run.steps().last().unwrap().n;
    begin_call(&run, "c1", "terminal", &[]);
    for i in 0..257 {
        let dir = root.join(format!("src/h{i:03}"));
        std::fs::create_dir_all(&dir).unwrap();
        mode(&dir, 0o000);
        restore.modes.push((dir, 0o755));
    }
    write(&root, "src/a.rs", b"fn a() { the_agent_rewrote_it() }\n");
    write(&root, "src/new.rs", b"fn new() {}\n");
    end_call(&run, "c1").expect("c1");
    let named: Vec<String> = run
        .left_out()
        .into_iter()
        .filter(|left| left.why == LeftOutWhy::NotAdded)
        .map(|left| left.path)
        .collect();
    assert_eq!(named.len(), 257, "{named:?}");
    assert!(!named.contains(&"src".to_string()));
    // The step is partial, not uncertain (25th pass): the default rewind
    // puts back what the call wrote that it saw, and names what it did not.
    let report = run.rewind(n0, false).expect("a rewind");
    assert!(report.kept_uncertain.is_empty(), "{report:?}");
    assert!(
        !report.not_seen.iter().any(|left| left.path == "src"),
        "{report:?}"
    );
    assert_eq!(
        std::fs::read(root.join("src/a.rs")).unwrap(),
        b"fn a() {}\n",
        "{report:?}"
    );
    assert!(!root.join("src/new.rs").exists(), "{report:?}");
}

/// C3 (audit23): a file over the size threshold that no snapshot recorded
/// is in `not_seen` with its own reason, and left whole, the comparison
/// and the keeping cut.
#[test]
fn audit23_c3_a_large_file_is_not_seen_for_its_reason() {
    let Some(bench) = repository() else {
        return;
    };
    let _restore = Restore::new();
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_c3", store).unwrap();
    begin_call(&run, "c0", "terminal", &[]);
    write(&root, "data.bin", b"small\n");
    let n0 = end_call(&run, "c0").expect("c0");
    begin_call(&run, "c1", "terminal", &[]);
    std::fs::remove_file(root.join("data.bin")).unwrap();
    end_call(&run, "c1").expect("c1");
    let big = vec![b'x'; 11 * 1024 * 1024];
    std::fs::write(root.join("data.bin"), &big).unwrap();
    run.observe().unwrap();
    cuts(CUT_COMPARE | CUT_KEEP);
    let report = run.rewind(n0, false).expect("a rewind");
    assert_eq!(
        std::fs::metadata(root.join("data.bin")).unwrap().len(),
        big.len() as u64
    );
    assert!(
        report
            .not_seen
            .iter()
            .any(|left| left.path == "data.bin" && left.why == LeftOutWhy::Large),
        "{report:?}"
    );
    assert!(report.changed_since.is_empty(), "{report:?}");
}

/// E (audit23): a change of case alone, on a file system that ignores
/// case, is one file: the rewind renames it back, and names nothing
/// changed.
#[test]
fn audit23_e_a_change_of_case_is_renamed_back() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    if !store.ignores_case() {
        return;
    }
    let run = RunTimeline::start("run_case", store).unwrap();
    begin_call(&run, "c0", "terminal", &[]);
    write(&root, "Readme.md", b"T\n");
    let n0 = end_call(&run, "c0").expect("c0");
    begin_call(&run, "c1", "terminal", &[]);
    std::fs::remove_file(root.join("Readme.md")).unwrap();
    end_call(&run, "c1").expect("c1");
    begin_call(&run, "c2", "terminal", &[]);
    write(&root, "readme.md", b"L\n");
    end_call(&run, "c2").expect("c2");
    let report = run.rewind(n0, false).expect("a rewind");
    let names: Vec<String> = std::fs::read_dir(&root)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        names.contains(&"Readme.md".to_string()),
        "{names:?} {report:?}"
    );
    assert_eq!(std::fs::read(root.join("Readme.md")).unwrap(), b"T\n");
    assert!(report.changed_since.is_empty(), "{report:?}");
}

/// F (audit23): the snapshot's deadline runs from before the store's guard
/// is waited for. A guard held past it makes the snapshot fail, in time.
#[test]
fn audit23_f_the_deadline_starts_before_the_guard() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root)
        .unwrap()
        .with_limit(Duration::from_secs(1));
    let run = RunTimeline::start("run_f", store.clone()).unwrap();
    write(&root, "lib.rs", b"fn f() {}\n");
    let holder = store.clone();
    let (held, release) = std::sync::mpsc::channel();
    let holding = std::thread::spawn(move || {
        let _guard = holder.hold_guard_for_test();
        held.send(()).unwrap();
        std::thread::sleep(Duration::from_secs(4));
    });
    release.recv().unwrap();
    let started = Instant::now();
    let _ = run.observe();
    let took = started.elapsed();
    holding.join().unwrap();
    assert!(took < Duration::from_secs(3), "{took:?}");
    assert!(
        run.left_out()
            .iter()
            .any(|left| left.why == LeftOutWhy::Failed),
        "{:?}",
        run.left_out()
    );
}

/// H1 and H2 (audit23) still hold: a hard link to a file outside is
/// replaced, never written through; a folder where a file was keeps what
/// it holds.
#[test]
fn audit23_h_links_and_folders_in_the_way() {
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let outside = root.parent().unwrap().join("outside.txt");
    std::fs::write(&outside, b"outside\n").unwrap();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_h", store).unwrap();
    begin_call(&run, "c0", "terminal", &[]);
    write(&root, "cfg", b"A\n");
    let n0 = end_call(&run, "c0").expect("c0");
    begin_call(&run, "c1", "terminal", &[]);
    std::fs::remove_file(root.join("lib.rs")).unwrap();
    std::fs::hard_link(&outside, root.join("lib.rs")).unwrap();
    std::fs::remove_file(root.join("cfg")).unwrap();
    write(&root, "cfg/x.rs", b"x\n");
    end_call(&run, "c1").expect("c1");
    write(&root, "cfg/y.rs", b"precious\n");
    let report = run.rewind(n0, false).expect("a rewind");
    assert_eq!(std::fs::read(&outside).unwrap(), b"outside\n");
    assert_eq!(
        std::fs::read(root.join("lib.rs")).unwrap(),
        b"fn honest() {}\n",
        "{report:?}"
    );
    assert_eq!(
        std::fs::read(root.join("cfg/y.rs")).unwrap(),
        b"precious\n",
        "{report:?}"
    );
}

/// What a rewind of a thousand files costs, and how long it holds the
/// run's state (a measurement, `--ignored --nocapture`).
#[test]
#[ignore = "a measurement"]
fn measure_a_rewind_of_a_thousand_files() {
    use std::io::Write as _;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = std::sync::Arc::new(RunTimeline::start("run_measure_rewind", store).unwrap());
    let names: Vec<String> = (0..1000).map(|i| format!("m/f{i:04}.rs")).collect();
    begin_call(&run, "c0", "terminal", &[]);
    for name in &names {
        write(&root, name, b"fn before() {}\n");
    }
    let n0 = end_call(&run, "c0").expect("c0");
    begin_call(&run, "c1", "terminal", &[]);
    for name in &names {
        write(&root, name, b"fn after() { a_longer_body_than_before() }\n");
    }
    end_call(&run, "c1").expect("c1");
    TEST_GIT_RUNS.with(|runs| runs.set(0));
    let started = Instant::now();
    let report = run.rewind(n0, false).unwrap();
    let took = started.elapsed();
    let runs = TEST_GIT_RUNS.with(std::cell::Cell::get);
    let _ = writeln!(
        std::io::stderr(),
        "MEASURE rewind files=1000 took={took:?} gits={runs} restored={} changed_since={}",
        report.restored.len(),
        report.changed_since.len()
    );
}

/// What a snapshot costs with `SUBROSA_LOCKED_N` folders in `0o000`,
/// under `src/` or at the top (`SUBROSA_LOCKED_TOP`), and what a reader
/// waits (a measurement).
#[test]
#[ignore = "a measurement"]
fn measure_a_snapshot_with_locked_folders() {
    use std::io::Write as _;
    let n: usize = std::env::var("SUBROSA_LOCKED_N")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(20_000);
    let top = std::env::var_os("SUBROSA_LOCKED_TOP").is_some();
    let Some(bench) = repository() else {
        return;
    };
    let mut restore = Restore::new();
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_measure_locked", store).unwrap();
    for index in 0..n {
        let folder = if top {
            root.join(format!("x{index:06}"))
        } else {
            root.join(format!("src/x{index:06}"))
        };
        std::fs::create_dir_all(&folder).unwrap();
        mode(&folder, 0o000);
        restore.modes.push((folder, 0o755));
    }
    let started = Instant::now();
    let first = run.observe();
    let first_took = started.elapsed();
    let mut calls = Vec::new();
    for index in 0..3 {
        let call = format!("c{index}");
        begin_call(&run, &call, "terminal", &[]);
        write(&root, "lib.rs", format!("fn v{index}() {{}}\n").as_bytes());
        let started = Instant::now();
        let ended = end_call(&run, &call);
        calls.push((started.elapsed(), ended.is_some()));
    }
    let _ = writeln!(
        std::io::stderr(),
        "MEASURE locked n={n} top={top} first_observe={first_took:?} ok={} calls={calls:?} left_out={}",
        first.is_ok(),
        run.left_out().len()
    );
}
