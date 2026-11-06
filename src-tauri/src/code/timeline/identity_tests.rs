//! The 26th pass (audit 25): decide on an identity or a recorded fact,
//! never on the shape of a name. The person's git folder is known by its
//! device and inode; a stopped rewind owns only what its journal proves; a
//! temporary is one a journal lists; the walk stops where git cannot
//! record, not at a depth; journals are settled by folder; a journal that
//! cannot be read refuses the rewind; restoring a kept version keeps modes
//! and the rewind's checks.

#![cfg(unix)]

use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;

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

/// Puts back every test switch when a test ends.
struct Reset;

impl Drop for Reset {
    fn drop(&mut self) {
        STOP_AT.with(|at| at.set(None));
        STOPS_PASSED.with(|passed| passed.set(0));
        FAIL_RECORD.with(|fail| fail.set(false));
    }
}

fn named(run: &RunTimeline, path: &str, why: LeftOutWhy) -> bool {
    run.left_out()
        .iter()
        .any(|left| left.path == path && left.why == why)
}

/// A: beside the person's own `.git`, at the top of their repository,
/// every other spelling git takes for `.git` is named, and the step is
/// partial; the true `.git` is not.
#[test]
fn only_the_true_git_folder_is_exempt_at_the_top() {
    let _reset = Reset;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_true_git", store).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "lib.rs", b"fn c1() {}\n");
    for name in ["GIT~1", ".git.", ".git "] {
        write(&root, &format!("{name}/payload.sh"), b"evil\n");
    }
    let n = end_call(&run, "c1").expect("c1");
    for name in ["GIT~1", ".git.", ".git "] {
        assert!(
            named(&run, name, LeftOutWhy::InsideGit),
            "{name:?}: {:?}",
            run.left_out()
        );
    }
    assert!(
        !named(&run, ".git", LeftOutWhy::InsideGit),
        "{:?}",
        run.left_out()
    );
    assert!(
        run.reasons()[&n].iter().any(|why| why.partial),
        "{:?}",
        run.reasons()
    );
}

/// A, in a nested repository: its own `.git` is its own, any other
/// spelling beside it is named.
#[test]
fn only_a_nested_repository_s_own_git_is_exempt() {
    let _reset = Reset;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    // The person's nested repository, there before the run (one the run
    // makes is not opaque: 30th pass).
    std::fs::create_dir_all(root.join("sub")).unwrap();
    git(&root.join("sub"), &["init", "-q"]).expect("git init");
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_nested_git", store).unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "sub/GIT~1/payload.sh", b"evil\n");
    end_call(&run, "c1").expect("c1");
    // The person's repository is opaque: nothing in it is read or
    // recorded, and the step names it (partial).
    let n = run.steps().last().unwrap().n;
    assert!(
        named(&run, "sub/GIT~1", LeftOutWhy::InsideGit)
            || run
                .reasons()
                .get(&n)
                .is_some_and(|reasons| reasons.iter().any(|r| r.path == "sub" && r.partial)),
        "{:?} {:?}",
        run.left_out(),
        run.reasons()
    );
    assert!(
        !named(&run, "sub/.git", LeftOutWhy::InsideGit),
        "{:?}",
        run.left_out()
    );
}

/// C: after a rewind that stopped, only what its journal proves is the
/// rewind's: the person's edit before the next snapshot stays theirs, and
/// a later rewind keeps it.
#[test]
fn a_stopped_rewind_owns_only_what_its_journal_proves() {
    let _reset = Reset;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_proof", store).unwrap();
    begin_call(&run, "c0", "terminal", &[]);
    write(&root, "a.rs", b"v0\n");
    write(&root, "notes.md", b"n0\n");
    let n0 = end_call(&run, "c0").expect("c0");
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "a.rs", b"v1\n");
    end_call(&run, "c1").expect("c1");
    FAIL_RECORD.with(|fail| fail.set(true));
    let report = run.rewind(n0, false).expect("a partial report");
    FAIL_RECORD.with(|fail| fail.set(false));
    assert!(report.interrupted.is_some());
    // The person edits a file the journal lists, and one it does not.
    write(&root, "a.rs", b"the person's a\n");
    write(&root, "notes.md", b"the person's\n");
    run.observe().unwrap();
    let steps = run.steps();
    let owner = |file: &str| {
        steps
            .iter()
            .rev()
            .find(|step| step.files.iter().any(|f| f == file))
            .map(|step| step.attribution)
    };
    assert_eq!(owner("a.rs"), Some(Attribution::Hand), "{steps:?}");
    assert_eq!(owner("notes.md"), Some(Attribution::Hand), "{steps:?}");
    begin_call(&run, "c2", "terminal", &[]);
    write(&root, "other.rs", b"c2\n");
    end_call(&run, "c2").expect("c2");
    let later = run.rewind(n0, false).expect("a rewind");
    assert_eq!(
        std::fs::read(root.join("a.rs")).unwrap(),
        b"the person's a\n",
        "{later:?}"
    );
    assert_eq!(
        std::fs::read(root.join("notes.md")).unwrap(),
        b"the person's\n",
        "{later:?}"
    );
    assert!(
        later.kept_by_hand.contains(&"a.rs".to_string()),
        "{later:?}"
    );
}

/// S1: a name of a temporary's shape that no journal lists is an ordinary
/// file: recorded, and a rewind removes it.
#[test]
fn a_temporary_no_journal_lists_is_an_ordinary_file() {
    let _reset = Reset;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_fake_side", store).unwrap();
    let n0 = run.steps().last().unwrap().n;
    let fake = format!(".tools.subrosa-{}", "0123456789abcdef".repeat(2));
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, &format!("{fake}/payload.sh"), b"evil\n");
    let n = end_call(&run, "c1").expect("c1");
    let step = run.steps().into_iter().find(|step| step.n == n).unwrap();
    assert!(
        step.files.contains(&format!("{fake}/payload.sh")),
        "{step:?}"
    );
    run.rewind(n0, false).expect("a rewind");
    assert!(!root.join(&fake).join("payload.sh").exists());
}

/// A chain of folders `depth` deep with `bottom.rs` at its end, made
/// through descriptors (its path may be past what the system takes).
fn chain(root: &Path, segment: &str, depth: usize) -> String {
    use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
    let name = std::ffi::CString::new(segment).unwrap();
    let mut dir: OwnedFd = std::fs::File::open(root).unwrap().into();
    for _ in 0..depth {
        // SAFETY: mkdirat and openat on a descriptor we own; the new one
        // is owned below.
        unsafe { libc::mkdirat(dir.as_raw_fd(), name.as_ptr(), 0o755) };
        let next = unsafe {
            libc::openat(
                dir.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW,
            )
        };
        assert!(next >= 0);
        // SAFETY: a fresh descriptor nobody else owns.
        dir = unsafe { OwnedFd::from_raw_fd(next) };
    }
    let bottom = std::ffi::CString::new("bottom.rs").unwrap();
    // SAFETY: openat creating a file in a folder we own.
    let file = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            bottom.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
            0o644 as libc::c_uint,
        )
    };
    assert!(file >= 0);
    // SAFETY: a fresh descriptor, written then closed.
    unsafe {
        libc::write(file, b"deep\n".as_ptr().cast(), 5);
        libc::close(file);
    }
    format!("{}/bottom.rs", vec![segment; depth].join("/"))
}

/// D: the walk stops where git cannot record, not at a depth: 300 folders
/// deep within git's path length are recorded, and a rewind removes them;
/// a path past it is named, the step partial, never failed.
#[test]
fn the_walk_stops_where_git_cannot_record() {
    crate::code::confined::raise_open_file_limit();
    let _reset = Reset;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_length", store.clone()).unwrap();
    let n0 = run.steps().last().unwrap().n;
    begin_call(&run, "c1", "terminal", &[]);
    let deep = chain(&root, "a", 300);
    let long = chain(&root, "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", 30);
    let n = end_call(&run, "c1").expect("c1");
    let step = run.steps().into_iter().find(|step| step.n == n).unwrap();
    assert!(step.files.contains(&deep), "a deep path git records");
    assert!(long.len() > crate::code::confined::MAX_PATH);
    assert!(
        run.left_out()
            .iter()
            .any(|left| left.why == LeftOutWhy::NotAdded
                && long.starts_with(&format!("{}/", left.path))),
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
    run.rewind(n0, false).expect("a rewind");
    let root_fd = crate::code::confined::Root::open(&root).unwrap();
    assert_eq!(
        root_fd.kind(&deep).unwrap(),
        crate::code::confined::Kind::Missing,
        "the deep file is put back"
    );
}

/// J: a stopped rewind of one run is settled by the next run opened on
/// the same folder, before its first snapshot.
#[test]
fn another_run_settles_a_stopped_rewind_of_the_folder() {
    let _reset = Reset;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_a", store.clone()).unwrap();
    begin_call(&run, "c0", "terminal", &[]);
    write(&root, "m/f.rs", b"v0\n");
    let n0 = end_call(&run, "c0").expect("c0");
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "m/f.rs", b"v1\n");
    end_call(&run, "c1").expect("c1");
    // 1: the journal; 2: the judge, right after the exchange.
    STOPS_PASSED.with(|passed| passed.set(0));
    STOP_AT.with(|stop| stop.set(Some(2)));
    let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = run.rewind(n0, false);
    }))
    .is_err();
    STOP_AT.with(|stop| stop.set(None));
    assert!(stopped);
    drop(run);
    let sides = |root: &Path| -> Vec<String> {
        std::fs::read_dir(root.join("m"))
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| crate::code::confined::is_temporary(name))
            .collect()
    };
    assert!(!sides(&root).is_empty(), "the stop left a temporary");
    let other = RunTimeline::start("run_b", store).unwrap();
    assert!(sides(&root).is_empty(), "{:?}", sides(&root));
    drop(other);
}

/// J: a snapshot of the folder settles a stopped rewind first, without
/// any run being opened again.
#[test]
fn a_snapshot_settles_a_stopped_rewind_of_the_folder() {
    let _reset = Reset;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_snap", store.clone()).unwrap();
    begin_call(&run, "c0", "terminal", &[]);
    write(&root, "m/f.rs", b"v0\n");
    let n0 = end_call(&run, "c0").expect("c0");
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "m/f.rs", b"v1\n");
    end_call(&run, "c1").expect("c1");
    STOPS_PASSED.with(|passed| passed.set(0));
    STOP_AT.with(|stop| stop.set(Some(2)));
    let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = run.rewind(n0, false);
    }))
    .is_err();
    STOP_AT.with(|stop| stop.set(None));
    assert!(stopped);
    let temporaries = || -> usize {
        std::fs::read_dir(root.join("m"))
            .unwrap()
            .flatten()
            .filter(|entry| {
                crate::code::confined::is_temporary(&entry.file_name().to_string_lossy())
            })
            .count()
    };
    assert_eq!(temporaries(), 1, "the stop left a temporary");
    store.snapshot().unwrap();
    assert_eq!(temporaries(), 0);
}

/// A journal that cannot be read is never passed over: the folder is
/// named, and its rewind refused with its reason.
#[test]
fn a_journal_that_cannot_be_read_refuses_the_rewind() {
    let _reset = Reset;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_bad_journal", store.clone()).unwrap();
    let n0 = run.steps().last().unwrap().n;
    std::fs::create_dir_all(store.dir().join("rewinds")).unwrap();
    std::fs::write(store.dir().join("rewinds/broken.json"), b"{ not json").unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    write(&root, "lib.rs", b"fn c1() {}\n");
    end_call(&run, "c1").expect("c1");
    assert!(
        named(&run, ".", LeftOutWhy::SetAside),
        "{:?}",
        run.left_out()
    );
    let refused = run.rewind(n0, false).map(|_| ()).unwrap_err();
    assert_eq!(refused.code, "code_timeline_journal_unreadable");
    assert_eq!(std::fs::read(root.join("lib.rs")).unwrap(), b"fn c1() {}\n");
}

/// K1: restoring a kept version keeps the mode of what stood there.
#[test]
fn restoring_a_kept_version_keeps_modes() {
    let _reset = Reset;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    let store = Store::open(&bench.root, &root).unwrap();
    store.snapshot().unwrap();
    let (id, _) = store
        .keep_pinned("tool.sh", "100755", b"#!/bin/sh\necho kept\n")
        .unwrap();
    write(&root, "tool.sh", b"#!/bin/sh\necho there\n");
    std::fs::set_permissions(root.join("tool.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let (_, saved) = store.restore_kept(&id).unwrap();
    let saved = saved.expect("what stood there is kept");
    let kept = store.kept().unwrap();
    let entry = kept.iter().find(|one| one.id == saved).expect("kept");
    assert_eq!(entry.entry.mode, "100755");
    let mode = std::fs::metadata(root.join("tool.sh"))
        .unwrap()
        .permissions()
        .mode();
    assert!(mode & 0o111 != 0, "{mode:o}");
}

/// K2: restoring a kept version passes the rewind's checks: refused while
/// a call is open; into a nested repository's working tree like anywhere.
#[test]
fn restoring_a_kept_version_passes_the_rewind_s_checks() {
    let _reset = Reset;
    let Some(bench) = repository() else {
        return;
    };
    let root = bench.folder.clone();
    // The person's nested repository: its working tree is a folder of
    // files (32nd pass), a kept version goes back into it like anywhere.
    std::fs::create_dir_all(root.join("sub")).unwrap();
    git(&root.join("sub"), &["init", "-q"]).expect("git init");
    write(&root, "sub/x.rs", b"x\n");
    let store = Store::open(&bench.root, &root).unwrap();
    let run = RunTimeline::start("run_restore_checks", store.clone()).unwrap();
    let (id, _) = store.keep_pinned("f.rs", "100644", b"kept\n").unwrap();
    begin_call(&run, "c1", "terminal", &[]);
    let busy = run.restore_kept(&id).map(|_| ()).unwrap_err();
    assert_eq!(busy.code, "code_timeline_busy");
    end_call(&run, "c1");
    let (inside, _) = store.keep_pinned("sub/x.rs", "100644", b"kept\n").unwrap();
    run.restore_kept(&inside)
        .expect("into a repository's working tree");
    assert_eq!(std::fs::read(root.join("sub/x.rs")).unwrap(), b"kept\n");
    assert!(root.join("sub/.git/HEAD").exists());
}
