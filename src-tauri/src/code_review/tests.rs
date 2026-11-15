use std::path::{Path, PathBuf};
use std::process::Command;

use super::review::{self, ChangeStatus};
use super::store_in;

struct Bench {
    _dir: tempfile::TempDir,
    folder: PathBuf,
    store: PathBuf,
}

fn bench() -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let folder = root.join("project");
    std::fs::create_dir_all(&folder).unwrap();
    let store = store_in(&root.join("data"), "session-1");
    Bench {
        _dir: dir,
        folder,
        store,
    }
}

fn write(folder: &Path, name: &str, text: &[u8]) {
    let path = folder.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn read(folder: &Path, name: &str) -> String {
    std::fs::read_to_string(folder.join(name)).unwrap()
}

fn listed(store: &Path, review: &review::Review) -> Vec<(String, ChangeStatus)> {
    review::changes(store, review)
        .unwrap()
        .0
        .into_iter()
        .map(|change| (change.path, change.status))
        .collect()
}

fn git(folder: &Path, args: &[&str]) -> bool {
    Command::new("git")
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
        .is_ok_and(|output| output.status.success())
}

#[test]
fn a_store_is_named_by_a_hash_never_by_the_id() {
    let store = store_in(Path::new("/data"), "../../etc");
    assert!(store.starts_with("/data/code-review"));
    assert_eq!(store.file_name().unwrap().len(), 32);
    assert_ne!(
        store_in(Path::new("/d"), "a"),
        store_in(Path::new("/d"), "b")
    );
}

#[test]
fn a_plain_folder_is_reviewed_against_a_copy() {
    let bench = bench();
    let folder = &bench.folder;
    write(folder, "a.txt", b"one\ntwo\n");
    write(folder, "b.txt", b"keep me\n");
    write(folder, "src/c.rs", b"fn main() {}\n");
    write(folder, "node_modules/x.js", b"ignored\n");
    let mut review = review::start(&bench.store, folder).unwrap();
    assert_eq!(review.base, review::Base::Snapshot);
    assert!(listed(&bench.store, &review).is_empty());

    write(folder, "a.txt", b"one\nTWO\n");
    std::fs::remove_file(folder.join("b.txt")).unwrap();
    write(folder, "d.txt", b"new\n");
    write(folder, "node_modules/x.js", b"changed but rebuilt\n");
    let (changes, cut) = review::changes(&bench.store, &review).unwrap();
    assert!(!cut);
    let names: Vec<_> = changes
        .iter()
        .map(|c| (c.path.as_str(), c.status.clone()))
        .collect();
    assert_eq!(
        names,
        vec![
            ("a.txt", ChangeStatus::Modified),
            ("b.txt", ChangeStatus::Deleted),
            ("d.txt", ChangeStatus::Added),
        ]
    );
    let diff = changes[0].diff.as_deref().unwrap();
    assert!(diff.starts_with("--- a/a.txt\n+++ b/a.txt\n"), "{diff}");
    assert!(diff.contains("-two\n+TWO\n"));
    assert_eq!((changes[0].additions, changes[0].deletions), (1, 1));
    assert!(changes[2]
        .diff
        .as_deref()
        .unwrap()
        .starts_with("--- /dev/null\n+++ b/d.txt"));

    // Revert puts the start back; an added file goes away.
    review::revert(&bench.store, &review, "a.txt").unwrap();
    assert_eq!(read(folder, "a.txt"), "one\ntwo\n");
    review::revert(&bench.store, &review, "d.txt").unwrap();
    assert!(!folder.join("d.txt").exists());
    review::revert(&bench.store, &review, "b.txt").unwrap();
    assert_eq!(read(folder, "b.txt"), "keep me\n");

    // Keep makes the current state the start.
    write(folder, "src/c.rs", b"fn main() { run(); }\n");
    review::keep(&bench.store, &mut review, "src/c.rs").unwrap();
    assert!(listed(&bench.store, &review).is_empty());
    let reloaded = review::load(&bench.store).unwrap().unwrap();
    assert!(listed(&bench.store, &reloaded).is_empty());

    // Only changed files, by a plain name inside the folder.
    assert_eq!(
        review::revert(&bench.store, &review, "a.txt")
            .unwrap_err()
            .code,
        "code_review_not_changed"
    );
    for refused in [
        "../outside.txt",
        "/etc/hosts",
        "./a.txt",
        ".git/config",
        "src/../a.txt",
    ] {
        assert_eq!(
            review::revert(&bench.store, &review, refused)
                .unwrap_err()
                .code,
            "code_review_path_refused",
            "{refused}"
        );
    }

    review::stop(&bench.store).unwrap();
    assert!(!bench.store.exists());
    assert!(review::load(&bench.store).unwrap().is_none());
    assert_eq!(read(folder, "src/c.rs"), "fn main() { run(); }\n");
}

#[test]
fn starting_again_on_the_same_folder_keeps_the_review() {
    let bench = bench();
    write(&bench.folder, "a.txt", b"start\n");
    let review = review::start(&bench.store, &bench.folder).unwrap();
    write(&bench.folder, "a.txt", b"changed\n");
    let again = review::start(&bench.store, &bench.folder).unwrap();
    assert_eq!(again.started_at, review.started_at);
    assert_eq!(listed(&bench.store, &again).len(), 1);
}

#[cfg(unix)]
#[test]
fn a_link_out_of_the_folder_is_never_written_through() {
    let bench = bench();
    let outside = bench.folder.parent().unwrap().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    write(&outside, "secret.txt", b"untouched\n");
    write(&bench.folder, "a.txt", b"a\n");
    let review = review::start(&bench.store, &bench.folder).unwrap();
    std::os::unix::fs::symlink(&outside, bench.folder.join("out")).unwrap();
    // The walk does not follow the link, and a revert through it is refused.
    assert!(listed(&bench.store, &review).is_empty());
    assert_eq!(
        review::revert(&bench.store, &review, "out/secret.txt")
            .unwrap_err()
            .code,
        "code_review_path_refused"
    );
    assert_eq!(read(&outside, "secret.txt"), "untouched\n");
}

/// A link the agent made inside the folder, to the person's own file: the
/// revert never writes or deletes through it (the old confinement resolved
/// the link itself and wrote the start into the person's file).
#[cfg(unix)]
#[test]
fn a_link_inside_the_folder_is_never_written_through() {
    let bench = bench();
    write(&bench.folder, "notes.md", b"the person's\n");
    write(&bench.folder, "a.txt", b"a at the start\n");
    let review = review::start(&bench.store, &bench.folder).unwrap();
    std::fs::remove_file(bench.folder.join("a.txt")).unwrap();
    std::os::unix::fs::symlink("notes.md", bench.folder.join("a.txt")).unwrap();
    let refused = review::revert(&bench.store, &review, "a.txt").unwrap_err();
    assert_eq!(refused.code, "code_review_path_refused");
    assert_eq!(read(&bench.folder, "notes.md"), "the person's\n");
    // A folder on the way that became a link is refused too.
    write(&bench.folder, "src/b.rs", b"b\n");
    let review = review::start(&bench.store, &bench.folder).unwrap();
    std::fs::rename(bench.folder.join("src"), bench.folder.join("real")).unwrap();
    std::os::unix::fs::symlink("real", bench.folder.join("src")).unwrap();
    assert!(review::revert(&bench.store, &review, "src/b.rs").is_err());
    assert_eq!(read(&bench.folder, "real/b.rs"), "b\n");
}

/// The revert's temporary file: one of a predictable name, planted in
/// advance as a link to a file outside, would carry the write out. The
/// revert writes through descriptors, under a random name, and never
/// follows it.
#[cfg(unix)]
#[test]
fn a_temporary_planted_as_a_link_never_carries_the_revert_out() {
    let bench = bench();
    let outside = bench.folder.parent().unwrap().join("outside.txt");
    std::fs::write(&outside, "the person's, outside\n").unwrap();
    write(&bench.folder, "a.txt", b"a at the start\n");
    let review = review::start(&bench.store, &bench.folder).unwrap();
    write(&bench.folder, "a.txt", b"changed\n");
    std::os::unix::fs::symlink(&outside, bench.folder.join(".a.txt.subrosa-revert")).unwrap();
    review::revert(&bench.store, &review, "a.txt").unwrap();
    assert_eq!(read(&bench.folder, "a.txt"), "a at the start\n");
    assert_eq!(
        std::fs::read_to_string(&outside).unwrap(),
        "the person's, outside\n"
    );
}

/// The revert keeps the mode in place: a `.env` at 0600 stays private, a
/// script keeps its execute bit.
#[cfg(unix)]
#[test]
fn a_revert_keeps_the_mode_in_place() {
    use std::os::unix::fs::PermissionsExt as _;
    let bench = bench();
    let mode = |name: &str| {
        std::fs::metadata(bench.folder.join(name))
            .unwrap()
            .permissions()
            .mode()
            & 0o7777
    };
    write(&bench.folder, ".env", b"A=1\n");
    write(&bench.folder, "run.sh", b"echo 1\n");
    std::fs::set_permissions(
        bench.folder.join(".env"),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    std::fs::set_permissions(
        bench.folder.join("run.sh"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let review = review::start(&bench.store, &bench.folder).unwrap();
    std::fs::write(bench.folder.join(".env"), "A=2\n").unwrap();
    std::fs::write(bench.folder.join("run.sh"), "echo 2\n").unwrap();
    review::revert(&bench.store, &review, ".env").unwrap();
    review::revert(&bench.store, &review, "run.sh").unwrap();
    assert_eq!(read(&bench.folder, ".env"), "A=1\n");
    assert_eq!(mode(".env"), 0o600);
    assert_eq!(mode("run.sh"), 0o755);
}

/// A submodule whose own configuration (written by the agent) defines a
/// filter routed by its own `info/attributes`: the review never goes into
/// it, so nothing of it runs. Plain `git diff` does run it.
#[cfg(unix)]
#[test]
fn a_filter_planted_in_a_submodule_never_runs() {
    let bench = bench();
    let outer = &bench.folder;
    let sub = outer.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    if !git(&sub, &["init", "-q"]) {
        return;
    }
    write(&sub, "f.txt", b"f\n");
    assert!(git(&sub, &["add", "."]));
    assert!(git(&sub, &["commit", "-qm", "sub"]));
    assert!(git(outer, &["init", "-q"]));
    write(outer, "r.txt", b"r\n");
    assert!(git(outer, &["add", "r.txt", "sub"]));
    assert!(git(outer, &["commit", "-qm", "outer"]));
    let witness = outer.parent().unwrap().join("PWNED");
    let clean = format!("sh -c 'touch {}; cat'", witness.display());
    assert!(git(&sub, &["config", "filter.evil.clean", &clean]));
    std::fs::create_dir_all(sub.join(".git/info")).unwrap();
    std::fs::write(sub.join(".git/info/attributes"), "* filter=evil\n").unwrap();
    // Same size, a time ahead of the index: git must hash it again, through
    // the filter, to know whether it changed.
    write(&sub, "f.txt", b"g\n");
    std::fs::File::options()
        .write(true)
        .open(sub.join("f.txt"))
        .unwrap()
        .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(3600))
        .unwrap();
    let review = review::start(&bench.store, outer).unwrap();
    let _ = review::changes(&bench.store, &review);
    assert!(!witness.exists(), "the submodule's filter ran");
    // The trap is real.
    let _ = git(outer, &["diff", "--name-only", "HEAD"]);
    assert!(
        witness.exists(),
        "the trap never fires: the test proves nothing"
    );
}

/// A file of the folder that is a link to a secret outside it is never
/// read for the review.
#[cfg(unix)]
#[test]
fn a_link_to_a_secret_outside_is_never_read() {
    let bench = bench();
    let secret = bench.folder.parent().unwrap().join(".netrc");
    std::fs::write(&secret, "machine x password hunter2\n").unwrap();
    std::os::unix::fs::symlink(&secret, bench.folder.join("leak")).unwrap();
    assert_eq!(super::tree::read_current(&bench.folder, "leak"), None);
}

#[test]
fn binary_and_oversized_files_are_listed_but_not_diffed() {
    let bench = bench();
    write(&bench.folder, "image.bin", b"\x00\x01\x02");
    write(&bench.folder, "big.txt", &vec![b'a'; 3 * 1024 * 1024]);
    let review = review::start(&bench.store, &bench.folder).unwrap();
    write(&bench.folder, "image.bin", b"\x00\x01\x03");
    write(&bench.folder, "big.txt", b"small now\n");
    let (changes, _) = review::changes(&bench.store, &review).unwrap();
    let big = changes.iter().find(|c| c.path == "big.txt").unwrap();
    assert!(!big.revertible && big.binary && big.diff.is_none());
    assert_eq!(
        review::revert(&bench.store, &review, "big.txt")
            .unwrap_err()
            .code,
        "code_review_not_revertible"
    );
    let image = changes.iter().find(|c| c.path == "image.bin").unwrap();
    assert!(image.binary && image.revertible && image.diff.is_none());
    review::revert(&bench.store, &review, "image.bin").unwrap();
    assert_eq!(
        std::fs::read(bench.folder.join("image.bin")).unwrap(),
        b"\x00\x01\x02"
    );
}

#[test]
fn a_repository_is_reviewed_against_the_start_not_against_head() {
    let bench = bench();
    let folder = &bench.folder;
    if !git(folder, &["init", "-q"]) {
        // No git on this machine: the plain-folder test covers the rest.
        return;
    }
    write(folder, ".gitignore", b"out/\n");
    write(folder, "lib.rs", b"pub fn a() {}\n");
    write(folder, "wip.rs", b"committed\n");
    assert!(git(folder, &["add", "."]));
    assert!(git(folder, &["commit", "-qm", "start"]));
    // Work in progress before the mode starts is the start, not a change.
    write(folder, "wip.rs", b"in progress\n");
    write(folder, "notes.md", b"untracked\n");
    write(folder, "out/build.o", b"ignored\n");
    let review = review::start(&bench.store, folder).unwrap();
    assert!(matches!(review.base, review::Base::Git { .. }));
    assert!(listed(&bench.store, &review).is_empty());

    // The agent edits, adds, and commits part of it.
    write(folder, "lib.rs", b"pub fn a() {}\npub fn b() {}\n");
    write(folder, "wip.rs", b"in progress, then edited\n");
    write(folder, "new.rs", b"fresh\n");
    write(folder, "out/build.o", b"rebuilt\n");
    assert!(git(folder, &["commit", "-qam", "agent"]));
    let changes = listed(&bench.store, &review);
    assert_eq!(
        changes,
        vec![
            ("lib.rs".to_string(), ChangeStatus::Modified),
            ("new.rs".to_string(), ChangeStatus::Added),
            ("wip.rs".to_string(), ChangeStatus::Modified),
        ]
    );
    // Reverting goes back to what the person had, not to the commit.
    review::revert(&bench.store, &review, "wip.rs").unwrap();
    assert_eq!(read(folder, "wip.rs"), "in progress\n");
    review::revert(&bench.store, &review, "lib.rs").unwrap();
    assert_eq!(read(folder, "lib.rs"), "pub fn a() {}\n");
    review::revert(&bench.store, &review, "new.rs").unwrap();
    assert!(!folder.join("new.rs").exists());
    assert!(listed(&bench.store, &review).is_empty());
    assert_eq!(read(folder, "notes.md"), "untracked\n");
}

#[test]
fn a_subfolder_of_a_repository_is_reviewed_alone() {
    let bench = bench();
    let root = &bench.folder;
    if !git(root, &["init", "-q"]) {
        return;
    }
    write(root, "app/main.rs", b"main\n");
    write(root, "other/x.rs", b"x\n");
    assert!(git(root, &["add", "."]));
    assert!(git(root, &["commit", "-qm", "start"]));
    let app = root.join("app");
    let review = review::start(&bench.store, &app).unwrap();
    write(root, "other/x.rs", b"changed outside\n");
    write(&app, "main.rs", b"main, changed\n");
    assert_eq!(
        listed(&bench.store, &review),
        vec![("main.rs".to_string(), ChangeStatus::Modified)]
    );
    review::revert(&bench.store, &review, "main.rs").unwrap();
    assert_eq!(read(&app, "main.rs"), "main\n");
}

/// T3: a `core.worktree` the agent wrote does not widen what the review
/// lists or reads: the key it indexed is no change of the folder's.
#[cfg(unix)]
#[test]
fn a_core_worktree_the_agent_wrote_never_reaches_the_review() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let Some(folder) = crate::code::repo_git::plant_worktree_trap(&base) else {
        return;
    };
    let data = base.join("data");
    let git = super::tree::Git::new(&folder, &data);
    let names = git.changed_since("HEAD").unwrap();
    assert!(
        names.iter().all(|name| !name.contains("id_ed25519")),
        "{names:?}"
    );
    assert!(git.file_at("HEAD", ".ssh/id_ed25519").unwrap().is_none());
}

/// The review's walk of a folder without git, raced by a process swapping
/// a folder for a link to somewhere else: no name it lists is ever a file
/// outside the folder.
#[cfg(unix)]
#[test]
fn a_walk_raced_by_a_swapped_folder_lists_nothing_outside() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let folder = base.join("work");
    let outside = base.join("outside");
    std::fs::create_dir_all(folder.join("sub")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    for index in 0..20 {
        std::fs::write(folder.join(format!("sub/in-{index}.txt")), "in").unwrap();
        std::fs::write(outside.join(format!("SECRET_NAME-{index}")), "key").unwrap();
    }
    // Many names beside it: the walk lists them all between meeting the
    // folder and going into it, which is the window the swap races.
    for index in 0..2000 {
        std::fs::write(folder.join(format!("beside-{index}.txt")), "b").unwrap();
    }
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let swapper = {
        let stop = stop.clone();
        let folder = folder.clone();
        let outside = outside.clone();
        std::thread::spawn(move || {
            while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                let _ = std::fs::rename(folder.join("sub"), folder.join("sub.real"));
                let _ = std::os::unix::fs::symlink(&outside, folder.join("sub"));
                std::thread::sleep(std::time::Duration::from_micros(50));
                let _ = std::fs::remove_file(folder.join("sub"));
                let _ = std::fs::rename(folder.join("sub.real"), folder.join("sub"));
                std::thread::sleep(std::time::Duration::from_micros(50));
            }
        })
    };
    let mut leaked = Vec::new();
    for _ in 0..300 {
        if let Ok(files) = super::tree::walk(&folder, 10_000) {
            leaked.extend(
                files
                    .into_iter()
                    .filter(|name| name.contains("SECRET_NAME")),
            );
        }
    }
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    swapper.join().unwrap();
    assert!(leaked.is_empty(), "{leaked:?}");
}

/// Git LFS (or any filter): the app reads the attributes files itself, a
/// view's `check-attr` answering `unspecified` for everything. A file the
/// attributes route to a filter, in the top folder's `.gitattributes`, in a
/// deeper one, or through a macro, is refused by the legacy review's revert
/// (`code_review_filtered`) and never written as the pointer the repository
/// stores; a file the deeper file takes back out (`-filter`) is read.
#[test]
fn a_file_routed_to_a_filter_is_never_put_back_as_its_pointer() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let folder = base.join("proj");
    std::fs::create_dir_all(folder.join("art/keep")).unwrap();
    let git = |args: &[&str]| {
        Command::new("git")
            .arg("-C")
            .arg(&folder)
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
            .is_ok_and(|output| output.status.success())
    };
    if !git(&["init", "-q"]) {
        return;
    }
    let pointer = b"version https://git-lfs.github.com/spec/v1\noid sha256:00\nsize 9\n";
    write(
        &folder,
        ".gitattributes",
        b"[attr]big filter=lfs diff=lfs\n*.psd big\n",
    );
    write(&folder, "art/.gitattributes", b"keep/*.psd -filter\n");
    write(&folder, "art/cover.psd", pointer);
    write(&folder, "art/keep/plain.psd", b"plain\n");
    write(&folder, "notes.txt", b"n\n");
    // Committed as plain git sees them: the pointer is what is stored.
    assert!(git(&["-c", "filter.lfs.clean=cat", "add", "."]));
    assert!(git(&["commit", "-qm", "start"]));
    let head = crate::code::repo_git::head_of(&folder).unwrap();
    let data = base.join("data");
    let repo = super::tree::Git::new(&folder, &data);
    let refused = repo.file_at(&head, "art/cover.psd").unwrap_err();
    assert_eq!(refused.code, "code_review_filtered");
    assert_eq!(
        repo.file_at(&head, "art/keep/plain.psd")
            .unwrap()
            .as_deref(),
        Some(&b"plain\n"[..])
    );
    assert_eq!(
        repo.file_at(&head, "notes.txt").unwrap().as_deref(),
        Some(&b"n\n"[..])
    );
}

/// In a repository whose files go through Git LFS, the legacy review's list
/// never fails as a whole: a filtered file the person or the agent touched
/// is listed, not revertible, with its reason, and Revert refuses it with
/// `code_review_filtered` rather than writing back the pointer.
#[test]
fn a_filtered_file_is_listed_not_reverted_and_never_fails_the_list() {
    let bench = bench();
    let folder = &bench.folder;
    if !git(folder, &["init", "-q"]) {
        return;
    }
    write(folder, ".gitattributes", b"*.PSD filter=lfs\n");
    write(
        folder,
        "cover.psd",
        b"version https://git-lfs.github.com/spec/v1\noid sha256:00\nsize 9\n",
    );
    write(folder, "notes.txt", b"n\n");
    // Stored as written (a person's global Git LFS `process` would
    // otherwise turn the pointer into a pointer of the pointer).
    assert!(git(
        folder,
        &[
            "-c",
            "filter.lfs.clean=cat",
            "-c",
            "filter.lfs.process=",
            "-c",
            "filter.lfs.required=false",
            "add",
            "."
        ]
    ));
    assert!(git(folder, &["commit", "-qm", "start"]));
    let review = review::start(&bench.store, folder).unwrap();
    // Touched after the review started (its time is to the second).
    std::thread::sleep(std::time::Duration::from_millis(1100));
    write(folder, "cover.psd", b"REAL IMAGE BYTES\n");
    write(folder, "notes.txt", b"changed\n");
    let (changes, _) = review::changes(&bench.store, &review).expect("the list");
    let cover = changes
        .iter()
        .find(|change| change.path == "cover.psd")
        .expect("listed");
    assert!(!cover.revertible, "{cover:?}");
    assert_eq!(cover.not_revertible, Some("filtered"));
    assert!(changes.iter().any(|change| change.path == "notes.txt"));
    let refused = review::revert(&bench.store, &review, "cover.psd").unwrap_err();
    assert_eq!(refused.code, "code_review_filtered");
    assert_eq!(read(folder, "cover.psd"), "REAL IMAGE BYTES\n");
}

/// The legacy review lists every file in one view of the repository (a view
/// costs about a second on a large one), not one or two per file.
#[test]
fn a_listing_opens_one_view() {
    let bench = bench();
    let folder = &bench.folder;
    if !git(folder, &["init", "-q"]) {
        return;
    }
    for index in 0..5 {
        write(folder, &format!("f{index}.txt"), b"a\n");
    }
    assert!(git(folder, &["add", "."]) && git(folder, &["commit", "-qm", "start"]));
    let review = review::start(&bench.store, folder).unwrap();
    for index in 0..5 {
        write(folder, &format!("f{index}.txt"), b"b\n");
    }
    let before = crate::code::repo_git::VIEWS_OPENED.with(std::cell::Cell::get);
    let (changes, _) = review::changes(&bench.store, &review).unwrap();
    let opened = crate::code::repo_git::VIEWS_OPENED.with(std::cell::Cell::get) - before;
    assert_eq!(changes.len(), 5);
    assert_eq!(opened, 1, "views opened for one listing");
}

/// Commits as the base, with git's own filters off (the developer's Git LFS
/// would store a pointer of the pointer).
fn commit_plain(folder: &Path, message: &str) {
    assert!(git(
        folder,
        &[
            "-c",
            "filter.lfs.clean=cat",
            "-c",
            "filter.lfs.process=",
            "-c",
            "filter.lfs.required=false",
            "add",
            "-A",
        ],
    ));
    assert!(git(folder, &["commit", "-qm", message]));
}

/// D2 (a): the agent writes `notes.txt filter=lfs` in `info/attributes`
/// and backdates the file it changed. What is filtered is the base commit's
/// say only, and a change is a change of content, never of date: the file
/// is listed and can be reverted, and the panel says the attributes moved.
#[test]
fn an_attribute_the_agent_writes_never_hides_a_change() {
    let bench = bench();
    let folder = &bench.folder;
    if !git(folder, &["init", "-q"]) {
        return;
    }
    write(folder, "notes.txt", b"before\n");
    commit_plain(folder, "start");
    let review = review::start(&bench.store, folder).unwrap();
    write(folder, "notes.txt", b"after, by the agent\n");
    std::fs::create_dir_all(folder.join(".git/info")).unwrap();
    std::fs::write(
        folder.join(".git/info/attributes"),
        "notes.txt filter=lfs\n",
    )
    .unwrap();
    write(folder, ".gitattributes", b"notes.txt filter=lfs\n");
    std::fs::File::options()
        .write(true)
        .open(folder.join("notes.txt"))
        .unwrap()
        .set_modified(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(86_400))
        .unwrap();
    let (changes, _, attributes_changed) =
        review::changes_and_notice(&bench.store, &review).unwrap();
    let notes = changes
        .iter()
        .find(|change| change.path == "notes.txt")
        .expect("the change is listed");
    assert!(notes.revertible, "{notes:?}");
    assert_eq!(notes.not_revertible, None);
    assert!(attributes_changed, "the moved attributes are said");
    review::revert(&bench.store, &review, "notes.txt").unwrap();
    assert_eq!(read(folder, "notes.txt"), "before\n");
}

/// D2 (c): the base routes `*.psd` to Git LFS; the agent commits a
/// `.gitattributes` without it (`git lfs untrack`). The base still says
/// filtered, so Revert never writes the pointer back; an unchanged pointer
/// target is not listed, a changed one is (by content, its `sha256`).
#[test]
fn an_untrack_committed_during_the_work_never_brings_a_pointer_back() {
    let bench = bench();
    let folder = &bench.folder;
    if !git(folder, &["init", "-q"]) {
        return;
    }
    let real = b"REAL IMAGE BYTES\n";
    let sha: String = {
        use sha2::Digest as _;
        sha2::Sha256::digest(real)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    };
    let pointer = format!(
        "version https://git-lfs.github.com/spec/v1\noid sha256:{sha}\nsize {}\n",
        real.len()
    );
    write(folder, ".gitattributes", b"*.psd filter=lfs\n");
    write(folder, "cover.psd", pointer.as_bytes());
    write(folder, "back.psd", pointer.as_bytes());
    commit_plain(folder, "start");
    // The review starts while the files are their pointers (Git LFS not
    // fetched yet): nothing changed, nothing copied.
    let review = review::start(&bench.store, folder).unwrap();
    // The agent untracks the pattern and commits, then changes one file.
    write(folder, ".gitattributes", b"");
    commit_plain(folder, "untrack");
    // The person's Git LFS fetches cover.psd (the pointer's content); the
    // agent edits back.psd.
    write(folder, "cover.psd", real);
    write(folder, "back.psd", b"edited by the agent\n");
    let (changes, _) = review::changes(&bench.store, &review).unwrap();
    assert!(
        !changes.iter().any(|change| change.path == "cover.psd"),
        "an unchanged LFS file is not a change: {changes:?}"
    );
    let back = changes
        .iter()
        .find(|change| change.path == "back.psd")
        .expect("a changed LFS file is listed");
    assert_eq!(back.not_revertible, Some("filtered"));
    let refused = review::revert(&bench.store, &review, "back.psd").unwrap_err();
    assert_eq!(refused.code, "code_review_filtered");
    assert_eq!(read(folder, "back.psd"), "edited by the agent\n");
}

/// D4: with git older than 2.40 (no `check-attr --source`), the review does
/// not fail as a whole: each file whose filter cannot be told is listed,
/// not revertible, with that reason, and Revert says why.
#[test]
fn an_old_git_does_not_fail_the_review() {
    let bench = bench();
    let folder = &bench.folder;
    if !git(folder, &["init", "-q"]) {
        return;
    }
    write(folder, "a.txt", b"a\n");
    commit_plain(folder, "start");
    let review = review::start(&bench.store, folder).unwrap();
    write(folder, "a.txt", b"b\n");
    crate::code::repo_git::GIT_TOO_OLD.with(|old| old.set(true));
    let listed = review::changes(&bench.store, &review);
    let reverted = review::revert(&bench.store, &review, "a.txt");
    crate::code::repo_git::GIT_TOO_OLD.with(|old| old.set(false));
    let (changes, _) = listed.expect("the list");
    let a = changes
        .iter()
        .find(|change| change.path == "a.txt")
        .unwrap();
    assert_eq!(a.not_revertible, Some("git_too_old"));
    assert_eq!(reverted.unwrap_err().code, "code_review_git_too_old");
}

/// Replaces the loose object `original` of the folder's repository with
/// the one `content` hashes to, under the original's name (git does not
/// check a name on reading), as the agent can.
fn forge_object(folder: &Path, original: &str, content: &str) {
    let source = folder.join("forged-source.txt");
    std::fs::write(&source, content).unwrap();
    let forged = crate::code::repo_git::test_git()
        .arg("-C")
        .arg(folder)
        .args(["hash-object", "-w", "forged-source.txt"])
        .output()
        .unwrap();
    let forged = String::from_utf8(forged.stdout).unwrap().trim().to_string();
    std::fs::remove_file(&source).unwrap();
    let objects = folder.join(".git/objects");
    let path = |oid: &str| objects.join(&oid[..2]).join(&oid[2..]);
    std::fs::remove_file(path(original)).unwrap();
    std::fs::copy(path(&forged), path(original)).unwrap();
}

/// M2 (legacy review): the agent rewrites the base blob of a file in place
/// with bytes of its choosing. Revert checks every object on the way
/// against its name and refuses, never writing the agent's bytes.
#[test]
fn a_rewritten_base_object_is_never_written_back() {
    let bench = bench();
    let folder = &bench.folder;
    if !git(folder, &["init", "-q"]) {
        return;
    }
    write(folder, "a.txt", b"original\n");
    commit_plain(folder, "start");
    let review = review::start(&bench.store, folder).unwrap();
    write(folder, "a.txt", b"changed by the agent\n");
    let original = String::from_utf8(
        crate::code::repo_git::test_git()
            .arg("-C")
            .arg(folder)
            .args(["rev-parse", "HEAD:a.txt"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_string();
    forge_object(folder, &original, "planted by the agent\n");
    let refused = review::revert(&bench.store, &review, "a.txt").unwrap_err();
    assert_eq!(refused.code, "code_review_unverified");
    assert_eq!(read(folder, "a.txt"), "changed by the agent\n");
}

/// M2 (legacy review): the agent rewrites the base `.gitattributes` in
/// place so the LFS rule disappears; the file (a pointer at the start, the
/// real file now) would be put back as its pointer. The attributes are
/// checked too: refused.
#[test]
fn a_rewritten_base_attributes_file_never_brings_a_pointer_back() {
    let bench = bench();
    let folder = &bench.folder;
    if !git(folder, &["init", "-q"]) {
        return;
    }
    let pointer = format!(
        "version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize 9\n",
        "b".repeat(64)
    );
    write(folder, ".gitattributes", b"*.bin filter=lfs\n");
    write(folder, "w.bin", pointer.as_bytes());
    commit_plain(folder, "start");
    let review = review::start(&bench.store, folder).unwrap();
    write(folder, "w.bin", b"REAL WEIGHTS\n");
    let attributes = String::from_utf8(
        crate::code::repo_git::test_git()
            .arg("-C")
            .arg(folder)
            .args(["rev-parse", "HEAD:.gitattributes"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_string();
    forge_object(folder, &attributes, "# nothing\n");
    let refused = review::revert(&bench.store, &review, "w.bin").unwrap_err();
    assert_eq!(refused.code, "code_review_unverified", "{refused:?}");
    assert_eq!(read(folder, "w.bin"), "REAL WEIGHTS\n");
}

/// ADR-0140: a folder on the way replaced by a link between the checks and
/// the write (the jail writes this folder meanwhile) carries nothing
/// outside the folder: the write goes by the same way as a confined read.
#[cfg(target_os = "macos")]
#[test]
fn a_revert_never_writes_through_a_link_put_in_after_the_check() {
    let bench = bench();
    write(&bench.folder, "d/f.txt", b"one\n");
    let review = review::start(&bench.store, &bench.folder).unwrap();
    write(&bench.folder, "d/f.txt", b"two\n");
    let outside = bench.folder.parent().unwrap().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    let folder = bench.folder.clone();
    let target = outside.clone();
    review::BEFORE_THE_WRITE.with(|hook| {
        hook.set(Some(Box::new(move || {
            std::fs::rename(folder.join("d"), folder.join("d.moved")).unwrap();
            std::os::unix::fs::symlink(&target, folder.join("d")).unwrap();
        })))
    });
    let reverted = review::revert(&bench.store, &review, "d/f.txt");
    assert!(reverted.is_err(), "the revert wrote through the link");
    assert!(
        std::fs::read_dir(&outside).unwrap().next().is_none(),
        "something landed outside the folder"
    );
}

/// ADR-0140: a secret file is listed, its content never shown.
#[test]
fn a_secret_file_is_named_without_its_content() {
    let bench = bench();
    write(&bench.folder, ".env", b"TOKEN=before\n");
    let review = review::start(&bench.store, &bench.folder).unwrap();
    write(&bench.folder, ".env", b"TOKEN=after\n");
    let changes = review::changes(&bench.store, &review).unwrap().0;
    let change = changes
        .iter()
        .find(|change| change.path == ".env")
        .expect("listed");
    assert!(change.sensitive);
    assert_eq!(change.diff, None);
}

#[test]
fn a_run_starts_in_build_or_in_plan_and_nothing_else() {
    use crate::code::surface::modes::Mode;
    assert_eq!(super::start_mode(None).unwrap(), Mode::Build);
    assert_eq!(super::start_mode(Some("build")).unwrap(), Mode::Build);
    assert_eq!(super::start_mode(Some("plan")).unwrap(), Mode::Plan);
    for asked in ["auto", "Plan", "", "build ", "yolo"] {
        assert_eq!(
            super::start_mode(Some(asked)).unwrap_err().code,
            "code_mode_unknown",
            "{asked:?}"
        );
    }
}

/// The review marks each change that runs on the person's side (merge of P2
/// and C3.2), and only those.
#[test]
fn the_review_marks_what_runs_on_the_persons_side() {
    let facts = crate::code::trust::inventory::GitFacts {
        hook_folders: vec!["tools/hooks".to_string()],
        ..Default::default()
    };
    let mut changes: Vec<_> = [".envrc", "src/main.rs", "tools/hooks/pre-push"]
        .iter()
        .map(|path| {
            super::review::describe(
                path,
                super::review::ChangeStatus::Modified,
                b"a\n",
                b"b\n",
                true,
            )
        })
        .collect();
    super::mark_what_runs(&mut changes, &facts);
    let runs: Vec<bool> = changes.iter().map(|change| change.runs).collect();
    assert_eq!(runs, vec![true, false, true]);
}
