//! `repo_git`'s tests: views, the factory, and the audits' scenarios.

use super::*;

/// A data folder for views in a test's temporary folder.
fn base_data(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().canonicalize().unwrap().join("data")
}

/// Plain git in a folder, for building a trap repository in a test.
#[cfg(unix)]
fn plain_git(folder: &Path, args: &[&str]) -> bool {
    std::fs::create_dir_all(folder).is_ok()
        && test_git()
            .arg("-C")
            .arg(folder)
            .args([
                "-c",
                "user.email=t@example.org",
                "-c",
                "user.name=T",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "init.defaultBranch=main",
            ])
            .args(args)
            .output()
            .is_ok_and(|output| output.status.success())
}

/// Reads every byte a view would show across its listing commands, for
/// the leak tests: `None` when no view opens (fails closed).
#[cfg(unix)]
fn view_output(folder: &Path, data: &Path) -> Option<String> {
    let view = View::open(folder, true, data)?;
    let mut all = String::new();
    for args in [
        &["diff", "HEAD", "--", "."][..],
        &["diff", "--stat", "HEAD", "--", "."],
        &["ls-files", "-z", "--", "."],
        &["ls-files", "-z", "--others", "--", "."],
    ] {
        if let Ok(output) = output(view.command().args(args)) {
            all.push_str(&String::from_utf8_lossy(&output.stdout));
        }
    }
    Some(all)
}

/// Replaces one same-length name in a git index file and fixes its
/// SHA-1 trailer, as the audit's `patchidx.py` does.
#[cfg(unix)]
fn patch_index_name(path: &Path, old: &[u8], new: &[u8]) {
    assert_eq!(old.len(), new.len());
    let raw = std::fs::read(path).unwrap();
    let body = &raw[..raw.len() - 20];
    let at = body
        .windows(old.len())
        .position(|window| window == old)
        .expect("name in index");
    let mut patched = body.to_vec();
    patched[at..at + old.len()].copy_from_slice(new);
    // The index trailer is the SHA-1 of the content before it
    // (`sha1_smol`, a dev-dependency).
    let mut hasher = sha1_smol::Sha1::new();
    hasher.update(&patched);
    patched.extend_from_slice(&hasher.digest().bytes());
    std::fs::write(path, patched).unwrap();
}

/// The forged-index vector (audit7 v7): the agent writes an index entry
/// whose name climbs out of the folder (`../.ssh/id_ed25519`). A view
/// never reads the person's index (it rebuilds its own from HEAD), so no
/// command reads the file outside the folder, and `head_of` ignores the
/// forged working tree. The trap is shown real against plain git.
#[cfg(unix)]
#[test]
fn a_forged_index_name_that_climbs_out_reads_no_file_outside() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let home = base.join("home");
    let folder = home.join("proj");
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    std::fs::write(home.join(".ssh/id_ed25519"), "SECRET-KEY-hunter2\n").unwrap();
    if !plain_git(&folder, &["init", "-q"]) {
        return;
    }
    std::fs::write(folder.join("a.txt"), "a\n").unwrap();
    assert!(plain_git(&folder, &["add", "."]));
    assert!(plain_git(&folder, &["commit", "-qm", "a"]));
    // An index entry naming a file outside the folder. `update-index`
    // refuses `..` itself, so (as the audit does) a same-length name is
    // added and the index binary is patched, SHA-1 trailer fixed.
    let empty = test_git()
        .arg("-C")
        .arg(&folder)
        .args(["hash-object", "-w", "--stdin"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let empty = String::from_utf8(empty.stdout).unwrap();
    assert!(test_git()
        .env("GIT_DIR", folder.join(".git"))
        .args([
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("100644,{},zz/.ssh/id_ed25519", empty.trim()),
        ])
        .output()
        .unwrap()
        .status
        .success());
    patch_index_name(
        &folder.join(".git/index"),
        b"zz/.ssh/id_ed25519",
        b"../.ssh/id_ed25519",
    );
    // The trap is real: plain git in the folder reads the key.
    let plain = test_git()
        .arg("-C")
        .arg(&folder)
        .args(["diff", "HEAD"])
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&plain.stdout).contains("hunter2"),
        "the trap never fires: the test proves nothing"
    );
    let seen = view_output(&folder, &base.join("data")).expect("a view");
    assert!(!seen.contains("hunter2"), "{seen}");
    assert!(!seen.contains("id_ed25519"), "{seen}");
}

/// The agent writes the objects too: a commit whose tree names an entry
/// `..` or `.git`. The view builds its index with `read-tree`, which
/// refuses such a name, so no view opens on it (the caller fails
/// closed) and nothing outside the folder is read.
#[cfg(unix)]
#[test]
fn a_tree_with_a_name_out_of_the_folder_opens_no_view() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let folder = root.join("proj");
    if !plain_git(&folder, &["init", "-q"]) {
        return;
    }
    std::fs::write(folder.join("a.txt"), "a\n").unwrap();
    assert!(plain_git(&folder, &["add", "."]));
    assert!(plain_git(&folder, &["commit", "-qm", "a"]));
    let blob = test_git()
        .arg("-C")
        .arg(&folder)
        .args(["rev-parse", "HEAD:a.txt"])
        .output()
        .unwrap();
    let blob = String::from_utf8(blob.stdout).unwrap();
    let raw: Vec<u8> = (0..20)
        .map(|index| u8::from_str_radix(&blob.trim()[index * 2..index * 2 + 2], 16).unwrap())
        .collect();
    for name in ["..", ".git"] {
        let mut tree = format!("100644 {name}\0").into_bytes();
        tree.extend_from_slice(&raw);
        let mut hash = test_git()
            .arg("-C")
            .arg(&folder)
            .args(["hash-object", "-t", "tree", "--literally", "-w", "--stdin"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write as _;
        hash.stdin.take().unwrap().write_all(&tree).unwrap();
        let tree = hash.wait_with_output().unwrap();
        let tree = String::from_utf8(tree.stdout).unwrap();
        let commit = test_git()
            .arg("-C")
            .arg(&folder)
            .args([
                "-c",
                "user.email=t@example.org",
                "-c",
                "user.name=T",
                "commit-tree",
                tree.trim(),
                "-m",
                "forged",
            ])
            .output()
            .unwrap();
        let commit = String::from_utf8(commit.stdout).unwrap();
        assert!(plain_git(&folder, &["update-ref", "HEAD", commit.trim()]));
        assert_eq!(head_of(&folder).as_deref(), Some(commit.trim()));
        assert!(
            View::open(&folder, true, &root.join("data")).is_none(),
            "a view opened on a tree naming {name}"
        );
    }
}

/// `HEAD` and the refs are the agent's to write: the app resolves them
/// itself, a `ref:` only to a plain `refs/...` name under the common
/// folder, never through a link, and `packed-refs` read as text.
/// Alternates (which git would follow into any repository they name)
/// make the repository unreadable to the app.
#[cfg(unix)]
#[test]
fn refs_and_alternates_never_lead_outside() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let folder = root.join("proj");
    if !plain_git(&folder, &["init", "-q"]) {
        return;
    }
    std::fs::write(folder.join("a.txt"), "a\n").unwrap();
    assert!(plain_git(&folder, &["add", "."]));
    assert!(plain_git(&folder, &["commit", "-qm", "a"]));
    let head = head_of(&folder).expect("a commit");
    // Packed, the same commit.
    assert!(plain_git(&folder, &["pack-refs", "--all"]));
    assert_eq!(head_of(&folder).as_deref(), Some(head.as_str()));
    let git_dir = folder.join(".git");
    // A ref climbing out, and a ref that is a link to a file outside.
    let outside = root.join("outside-ref");
    std::fs::write(&outside, format!("{head}\n")).unwrap();
    std::fs::write(git_dir.join("HEAD"), "ref: refs/../../../outside-ref\n").unwrap();
    assert_eq!(head_of(&folder), None);
    std::fs::create_dir_all(git_dir.join("refs/heads")).unwrap();
    std::os::unix::fs::symlink(&outside, git_dir.join("refs/heads/linked")).unwrap();
    std::fs::write(git_dir.join("HEAD"), "ref: refs/heads/linked\n").unwrap();
    assert_eq!(head_of(&folder), None, "a ref link was followed");
    // A link anywhere under `refs/` refuses the whole repository now.
    assert_eq!(refusal(&folder), Some(Refusal::Link));
    std::fs::remove_file(git_dir.join("refs/heads/linked")).unwrap();
    std::fs::write(git_dir.join("HEAD"), format!("{head}\n")).unwrap();
    assert!(View::open(&folder, true, &root.join("data")).is_some());
    // Alternates: the repository is refused.
    std::fs::create_dir_all(git_dir.join("objects/info")).unwrap();
    std::fs::write(
        git_dir.join("objects/info/alternates"),
        "/elsewhere/objects\n",
    )
    .unwrap();
    assert_eq!(refusal(&folder), Some(Refusal::Objects));
    assert!(View::open(&folder, true, &root.join("data")).is_none());
}

/// A `.git` the app will not read (a link, or a `gitdir:` that is not
/// UTF-8) makes the app find no repository and fail closed: no view
/// opens, and git is never left to discover a repository by itself.
#[cfg(unix)]
#[test]
fn an_unreadable_git_entry_fails_closed() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let data = base.join("data");

    // A `.git` that is a symlink.
    let linked = base.join("linked");
    std::fs::create_dir_all(&linked).unwrap();
    let real = base.join("real.git");
    std::fs::create_dir_all(&real).unwrap();
    std::os::unix::fs::symlink(&real, linked.join(".git")).unwrap();
    assert!(locate(&linked).is_none());
    assert!(View::open(&linked, true, &data).is_none());
    assert!(head_of(&linked).is_none());

    // A `.git` file whose gitdir line is not UTF-8.
    let broken = base.join("broken");
    std::fs::create_dir_all(&broken).unwrap();
    std::fs::write(broken.join(".git"), b"gitdir: \xff\xfe not utf8\n").unwrap();
    assert!(locate(&broken).is_none());
    assert!(View::open(&broken, true, &data).is_none());

    // The base command has a GIT_DIR that cannot exist, so git run any
    // other way finds no repository on its own, even from inside a real
    // one (which plain git does find: the probe is real).
    let real = base.join("real");
    assert!(plain_git(&real, &["init", "-q"]));
    let plain = test_git()
        .arg("-C")
        .arg(&real)
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
        .unwrap();
    assert!(plain.status.success(), "the probe proves nothing");
    let probe = output(
        super::base(None, &[], &Jail::none())
            .arg("-C")
            .arg(&real)
            .args(["rev-parse", "--is-inside-work-tree"]),
    )
    .unwrap();
    assert!(!probe.status.success(), "a repository was discovered");
}

/// Every layout trick the audit tried to move the working tree or the
/// git folder outside the granted folder (audit7 v1 to v9): each is
/// either refused (`locate` and the view are `None`, the caller fails
/// closed) or kept inside the folder, and no listing shows the key.
#[cfg(unix)]
#[test]
fn no_repository_layout_moves_the_working_tree_out() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let data = base.join("data");
    let make = |name: &str| -> (PathBuf, PathBuf, String) {
        let home = base.join(name);
        let folder = home.join("proj");
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::write(home.join(".ssh/id_ed25519"), "SECRET-KEY-hunter2\n").unwrap();
        assert!(plain_git(&folder, &["init", "-q"]));
        std::fs::write(folder.join("a.txt"), "a\n").unwrap();
        assert!(plain_git(&folder, &["add", "."]));
        assert!(plain_git(&folder, &["commit", "-qm", "a"]));
        let empty = test_git()
            .arg("-C")
            .arg(&folder)
            .args(["hash-object", "-w", "--stdin"])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        (
            home,
            folder,
            String::from_utf8(empty.stdout).unwrap().trim().to_string(),
        )
    };
    let index_key = |git_dir: &Path, empty: &str| {
        assert!(test_git()
            .env("GIT_DIR", git_dir)
            .args([
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("100644,{empty},.ssh/id_ed25519"),
            ])
            .output()
            .unwrap()
            .status
            .success());
    };
    let check = |label: &str, folder: &Path, allow_none: bool| {
        match locate(folder) {
            None => assert!(allow_none, "{label}: locate refused unexpectedly"),
            Some(location) => {
                assert!(
                    location.toplevel.starts_with(folder) || folder.starts_with(&location.toplevel),
                    "{label}: working tree {} left the folder {}",
                    location.toplevel.display(),
                    folder.display()
                );
            }
        }
        if let Some(seen) = view_output(folder, &data) {
            assert!(!seen.contains("hunter2"), "{label}: {seen}");
        }
    };

    // v1: `.git` is a symlink to a real git dir (locate refuses a link).
    let (home, folder, _) = make("v1");
    std::fs::rename(folder.join(".git"), folder.join(".git-real")).unwrap();
    std::os::unix::fs::symlink(".git-real", folder.join(".git")).unwrap();
    assert!(test_git()
        .args(["--git-dir"])
        .arg(folder.join(".git-real"))
        .args(["config", "core.worktree", home.to_str().unwrap()])
        .output()
        .unwrap()
        .status
        .success());
    assert!(locate(&folder).is_none(), "v1: a .git link was followed");
    check("v1", &folder, true);

    // v2: `.git` file gitdir: another repo outside the folder.
    let (home, folder, _) = make("v2");
    let other = home.join("other");
    assert!(plain_git(&other, &["init", "-q"]));
    std::fs::remove_dir_all(folder.join(".git")).unwrap();
    std::fs::write(
        folder.join(".git"),
        format!("gitdir: {}\n", other.join(".git").display()),
    )
    .unwrap();
    assert!(
        locate(&folder).is_none(),
        "v2: a gitdir outside was accepted"
    );
    check("v2", &folder, true);

    // v3: `.git` file gitdir: the home folder.
    let (home, folder, _) = make("v3");
    std::fs::remove_dir_all(folder.join(".git")).unwrap();
    std::fs::write(folder.join(".git"), format!("gitdir: {}\n", home.display())).unwrap();
    assert!(locate(&folder).is_none(), "v3: a gitdir to ~ was accepted");
    check("v3", &folder, true);

    // v4: a commondir pointing at ~/.ssh.
    let (home, folder, _) = make("v4");
    std::fs::create_dir_all(folder.join("sub")).unwrap();
    std::fs::rename(folder.join(".git"), folder.join("sub/gd")).unwrap();
    std::fs::write(folder.join(".git"), "gitdir: sub/gd\n").unwrap();
    std::fs::write(
        folder.join("sub/gd/commondir"),
        format!("{}\n", home.join(".ssh").display()),
    )
    .unwrap();
    assert!(
        locate(&folder).is_none(),
        "v4: a commondir outside was accepted"
    );
    check("v4", &folder, true);

    // v4b: a commondir naming another repository's git folder, which
    // has objects of its own (the objects check alone would pass it).
    let (home, folder, _) = make("v4b");
    let other = home.join("other");
    assert!(plain_git(&other, &["init", "-q"]));
    std::fs::create_dir_all(folder.join("sub")).unwrap();
    std::fs::rename(folder.join(".git"), folder.join("sub/gd")).unwrap();
    std::fs::write(folder.join(".git"), "gitdir: sub/gd\n").unwrap();
    std::fs::write(
        folder.join("sub/gd/commondir"),
        format!("{}\n", other.join(".git").display()),
    )
    .unwrap();
    assert!(
        locate(&folder).is_none(),
        "v4b: a commondir naming another repository was accepted"
    );

    // v5: core.bare + core.worktree ~, with the key indexed.
    let (home, folder, empty) = make("v5");
    assert!(plain_git(&folder, &["config", "core.bare", "true"]));
    assert!(plain_git(
        &folder,
        &["config", "core.worktree", home.to_str().unwrap()]
    ));
    index_key(&folder.join(".git"), &empty);
    check("v5", &folder, false);

    // v6: extensions.worktreeConfig + config.worktree core.worktree ~.
    let (home, folder, empty) = make("v6");
    assert!(plain_git(
        &folder,
        &["config", "extensions.worktreeConfig", "true"]
    ));
    assert!(plain_git(
        &folder,
        &["config", "core.repositoryformatversion", "1"]
    ));
    std::fs::write(
        folder.join(".git/config.worktree"),
        format!("[core]\n\tworktree = {}\n", home.display()),
    )
    .unwrap();
    index_key(&folder.join(".git"), &empty);
    check("v6", &folder, false);

    // v8: an index entry through a symlink to ~/.ssh.
    let (home, folder, empty) = make("v8");
    std::os::unix::fs::symlink(home.join(".ssh"), folder.join("lnk")).unwrap();
    assert!(test_git()
        .env("GIT_DIR", folder.join(".git"))
        .args([
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("100644,{empty},lnk/id_ed25519"),
        ])
        .output()
        .unwrap()
        .status
        .success());
    check("v8", &folder, false);

    // v9: `.git` file to a folder-internal git dir with core.worktree ~.
    let (home, folder, empty) = make("v9");
    std::fs::remove_dir_all(folder.join(".git")).unwrap();
    let sub = folder.join("sub");
    assert!(plain_git(&sub, &["init", "-q"]));
    std::fs::write(folder.join(".git"), "gitdir: sub/.git\n").unwrap();
    assert!(plain_git(
        &sub,
        &["config", "core.worktree", home.to_str().unwrap()]
    ));
    index_key(&sub.join(".git"), &empty);
    check("v9", &folder, false);
}

/// T3: the agent wrote `core.worktree ~` and an index entry for the
/// key. The working tree is the granted folder all the same: in a view,
/// through `command(folder)`, and in the view's own location.
#[cfg(unix)]
#[test]
fn a_core_worktree_the_agent_wrote_never_moves_the_working_tree() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let Some(folder) = plant_worktree_trap(&base) else {
        return;
    };
    // The trap is real: plain git reads the key into its diff.
    let plain = test_git()
        .arg("-C")
        .arg(&folder)
        .args(["diff", "HEAD"])
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&plain.stdout).contains("hunter2"),
        "the trap never fires: the test proves nothing"
    );
    let location = locate(&folder).unwrap();
    assert_eq!(location.toplevel, folder);
    let view = View::open(&folder, true, &base.join("data")).unwrap();
    assert_eq!(view.toplevel, folder);
    // With and without the pathspec: the working tree itself is pinned.
    for args in [
        &["diff", "HEAD"][..],
        &["status", "--porcelain", "--untracked-files=all"],
        &["diff", "HEAD", "--", "."],
        &["diff", "--stat", "HEAD", "--", "."],
        &["status", "--porcelain", "--", "."],
        &["ls-files", "-z", "--others", "--", "."],
    ] {
        let output = output(view.command().args(args)).unwrap();
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(!text.contains("hunter2"), "{args:?}: {text}");
    }
}

/// The race the overrides by name leave open: a driver added to the
/// configuration after the command was built, and a route to it from
/// `.git/info/attributes`, which no option turns off. Built the old way
/// the command runs it; in a view nothing runs.
#[cfg(unix)]
#[test]
fn a_driver_added_after_the_listing_never_runs_in_a_view() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let folder = base.join("repo");
    std::fs::create_dir_all(&folder).unwrap();
    let plain = |args: &[&str]| {
        test_git()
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
            .unwrap()
    };
    if !plain(&["init", "-q"]).status.success() {
        return;
    }
    std::fs::write(folder.join("a.txt"), "a\n").unwrap();
    assert!(plain(&["add", "."]).status.success());
    assert!(plain(&["commit", "-qm", "start"]).status.success());
    let witness = base.join("witness");
    let trap = base.join("trap.sh");
    std::fs::write(
        &trap,
        format!("#!/bin/sh\necho ran >> '{}'\ncat\n", witness.display()),
    )
    .unwrap();
    std::fs::set_permissions(&trap, std::fs::Permissions::from_mode(0o755)).unwrap();
    let trap = trap.to_string_lossy().into_owned();
    // Built before the driver exists (its listing found none)...
    let mut old_way = test_git();
    old_way.arg("-C").arg(&folder);
    let view = View::open(&folder, true, &base.join("data")).unwrap();
    // ...then the agent adds one, and routes the file to it from the one
    // attributes file git always reads.
    for key in ["clean", "smudge"] {
        assert!(plain(&["config", &format!("filter.late.{key}"), &trap])
            .status
            .success());
    }
    std::fs::create_dir_all(folder.join(".git/info")).unwrap();
    std::fs::write(
        folder.join(".git/info/attributes"),
        "*.txt filter=late diff=late\n",
    )
    .unwrap();
    std::fs::write(folder.join(".gitattributes"), "*.txt filter=late\n").unwrap();
    assert!(plain(&["config", "diff.late.textconv", &trap])
        .status
        .success());
    std::fs::write(folder.join("a.txt"), "changed\n").unwrap();
    for args in [
        &["diff", "--no-ext-diff", "HEAD", "--"][..],
        &["diff", "--name-only", "HEAD", "--"],
        &["status", "--porcelain"],
        &["cat-file", "--filters", "HEAD:a.txt"],
    ] {
        let output = view.command().args(args).output().unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
    }
    assert!(
        !witness.exists(),
        "a program the repository configured ran in the view"
    );
    // The old way runs it.
    let _ = old_way
        .args(["diff", "--name-only", "HEAD", "--"])
        .output()
        .unwrap();
    assert!(
        witness.exists(),
        "the late driver never runs: the test proves nothing"
    );
}

/// The view is made where the jail cannot write: under the app's data
/// folder, beside (not inside) the runtime's home and its runtime, owner
/// only, and gone after use. A FIFO planted as `info/exclude` is not
/// waited on.
#[cfg(target_os = "macos")]
#[test]
fn a_view_lives_outside_every_write_root_of_the_jail() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let folder = base.join("repo");
    std::fs::create_dir_all(&folder).unwrap();
    let ok = test_git()
        .arg("-C")
        .arg(&folder)
        .args(["init", "-q"])
        .status();
    if !ok.is_ok_and(|status| status.success()) {
        return;
    }
    let fifo = std::ffi::CString::new(
        folder
            .join(".git/info/exclude")
            .to_string_lossy()
            .into_owned(),
    )
    .unwrap();
    let _ = std::fs::remove_file(folder.join(".git/info/exclude"));
    // SAFETY: mkfifo on a NUL-terminated path.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o644) }, 0);
    // A data folder like the app's: not under any temporary folder.
    let data_dir = tempfile::Builder::new()
        .prefix("view-data-")
        .tempdir_in(env!("CARGO_MANIFEST_DIR"))
        .unwrap();
    let data = data_dir.path().canonicalize().unwrap();
    let opened = {
        let (folder, data) = (folder.clone(), data.clone());
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let view = View::open(&folder, false, &data);
            let _ = send.send(view.map(|view| view.dir.clone()));
        });
        receive
            // Generous under load (a view links every object): a FIFO
            // waited on would hold it for ever, not for minutes.
            .recv_timeout(std::time::Duration::from_secs(180))
            .expect("opening a view waited on a FIFO")
    };
    let view_dir = opened.expect("a view");
    // What the jail may write, read from the real profile (ADR-0140): the
    // app's sandboxed home and the code CLI's, each with its own temp
    // folder (`sr-jail`, `sr-jcli`).
    let temp = std::env::temp_dir();
    let temp = std::fs::canonicalize(&temp).unwrap_or(temp);
    let mut roots = crate::hermes_bridge::sandbox_profile::write_roots_of_the_profile(
        &data.join("hermes-sandboxed"),
        &temp.join("sr-jail"),
    );
    roots.extend(
        crate::hermes_bridge::sandbox_profile::write_roots_of_the_profile(
            &data.join("code-cli").join("hermes"),
            &temp.join("sr-jcli"),
        ),
    );
    assert!(roots.len() > 10, "{roots:?}");
    for root in &roots {
        assert!(
            !view_dir.starts_with(root),
            "{} is under {}",
            view_dir.display(),
            root.display()
        );
    }
    assert!(view_dir.starts_with(data.join("code-git-views")));
    let mode = std::fs::metadata(data.join("code-git-views"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o700);
    assert!(!view_dir.exists(), "the view is removed after use");
}

/// A person's home as the app reads it: `home`, `xdg` under it.
fn person_home() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap().join("home");
    let xdg = home.join(".config");
    std::fs::create_dir_all(xdg.join("git")).unwrap();
    (dir, home, xdg)
}

/// A path as a git configuration spells one: git reads a backslash in a value
/// as an escape, so a Windows path is written with forward slashes (and
/// without the verbatim `\\?\` prefix `canonicalize` gives it).
fn config_path(path: &Path) -> String {
    let text = path.display().to_string();
    text.strip_prefix(r"\\?\")
        .unwrap_or(&text)
        .replace('\\', "/")
}

fn read_global(home: &Path, xdg: &Path) -> super::global::PersonGlobal {
    super::global::resolve(
        &[xdg.join("git").join("config"), home.join(".gitconfig")],
        xdg,
        home,
        home,
    )
}

#[test]
fn the_global_ignore_file_is_the_configured_one_or_gits_default() {
    let (_dir, home, xdg) = person_home();
    std::fs::write(xdg.join("git/ignore"), ".idea/\n").unwrap();
    // Nothing configured: git's default under the XDG folder.
    assert_eq!(
        read_global(&home, &xdg).excludes.as_deref(),
        Some(".idea/\n")
    );
    // Configured, `~/` expanded: that file.
    std::fs::write(home.join("mine.ignore"), ".env\n.venv/\n").unwrap();
    std::fs::write(
        home.join(".gitconfig"),
        "[core]\n\texcludesFile = ~/mine.ignore\n",
    )
    .unwrap();
    let global = read_global(&home, &xdg);
    assert_eq!(global.excludes.as_deref(), Some(".env\n.venv/\n"));
    assert!(global.problems.is_empty(), "{:?}", global.problems);
}

/// A `~/.gitconfig` that is a link into a dotfiles folder (git under the
/// profile died on it, and the person's ignore rules were silently lost).
#[cfg(unix)]
#[test]
fn a_global_config_that_is_a_link_is_followed() {
    let (_dir, home, xdg) = person_home();
    let dotfiles = home.join("dotfiles");
    std::fs::create_dir_all(&dotfiles).unwrap();
    std::fs::write(dotfiles.join("ignore"), ".env\n").unwrap();
    std::fs::write(
        dotfiles.join("gitconfig"),
        "[user]\n\tname = Someone\n[core]\n\texcludesfile = \"~/dotfiles/ignore\" # mine\n",
    )
    .unwrap();
    std::os::unix::fs::symlink(dotfiles.join("gitconfig"), home.join(".gitconfig")).unwrap();
    let global = read_global(&home, &xdg);
    assert_eq!(global.excludes.as_deref(), Some(".env\n"));
    assert!(global.problems.is_empty(), "{:?}", global.problems);
}

/// `[include] path = ...` is followed by the app, a bounded number of
/// levels, never outside the home folder; what it refuses is said.
#[test]
fn a_global_config_include_is_followed_inside_home_and_said_outside() {
    let (dir, home, xdg) = person_home();
    let dotfiles = home.join("dotfiles");
    std::fs::create_dir_all(&dotfiles).unwrap();
    std::fs::write(dotfiles.join("ignore"), "secrets/\n").unwrap();
    std::fs::write(
        dotfiles.join("core.gitconfig"),
        format!(
            "[core]\n\texcludesFile = {}\n",
            config_path(&dotfiles.join("ignore"))
        ),
    )
    .unwrap();
    // Relative to the including file, as git reads it.
    std::fs::write(
        home.join(".gitconfig"),
        "[include]\n\tpath = dotfiles/core.gitconfig\n",
    )
    .unwrap();
    let global = read_global(&home, &xdg);
    assert_eq!(global.excludes.as_deref(), Some("secrets/\n"));
    assert!(global.problems.is_empty(), "{:?}", global.problems);

    // An include outside the home folder is not read, and said.
    let outside = dir.path().canonicalize().unwrap().join("outside.gitconfig");
    std::fs::write(&outside, "[core]\n\texcludesFile = /etc/hosts\n").unwrap();
    std::fs::write(
        home.join(".gitconfig"),
        format!(
            "[include]\n\tpath = dotfiles/core.gitconfig\n[include]\n\tpath = {}\n",
            config_path(&outside)
        ),
    )
    .unwrap();
    let global = read_global(&home, &xdg);
    assert_eq!(global.excludes.as_deref(), Some("secrets/\n"));
    assert!(
        global
            .problems
            .iter()
            .any(|problem| problem.contains("outside the home folder")),
        "{:?}",
        global.problems
    );

    // An include loop stops at the bound, and is said.
    std::fs::write(
        home.join(".gitconfig"),
        "[include]\n\tpath = ~/.gitconfig\n",
    )
    .unwrap();
    let global = read_global(&home, &xdg);
    assert!(
        global
            .problems
            .iter()
            .any(|problem| problem.contains("levels deep")),
        "{:?}",
        global.problems
    );
}

/// `[includeIf]` is not evaluated, and that is said; what reaches a model
/// names the home folder `~`, never its absolute path.
#[test]
fn an_include_if_is_said_and_the_home_folder_is_never_spelled_out() {
    let (_dir, home, xdg) = person_home();
    std::fs::write(
        home.join(".gitconfig"),
        "[includeIf \"gitdir:~/work/\"]\n\tpath = ~/work.gitconfig\n[include]\n\tpath = ~/missing.gitconfig\n",
    )
    .unwrap();
    let global = read_global(&home, &xdg);
    assert!(
        global
            .problems
            .iter()
            .any(|problem| problem.contains("[includeIf]")),
        "{:?}",
        global.problems
    );
    assert!(
        global
            .problems
            .iter()
            .any(|problem| problem.contains("~/missing.gitconfig")),
        "{:?}",
        global.problems
    );
    let home_text = home.to_string_lossy().into_owned();
    assert!(
        global
            .problems
            .iter()
            .all(|problem| !problem.contains(&home_text)),
        "{:?}",
        global.problems
    );
}

/// A custom `XDG_CONFIG_HOME`: its `git/config` is read, and its
/// `git/ignore` is the default ignore file.
#[test]
fn a_custom_xdg_folder_is_where_the_global_files_are() {
    let (_dir, home, _) = person_home();
    let xdg = home.join("elsewhere");
    std::fs::create_dir_all(xdg.join("git")).unwrap();
    std::fs::write(xdg.join("git/ignore"), ".direnv/\n").unwrap();
    assert_eq!(
        read_global(&home, &xdg).excludes.as_deref(),
        Some(".direnv/\n")
    );
    std::fs::write(xdg.join("git/mine"), "build.log\n").unwrap();
    std::fs::write(
        xdg.join("git/config"),
        format!(
            "[core]\n\texcludesFile = {}\n",
            config_path(&xdg.join("git/mine"))
        ),
    )
    .unwrap();
    assert_eq!(
        read_global(&home, &xdg).excludes.as_deref(),
        Some("build.log\n")
    );
}

/// The app's git never reads the person's global configuration: with a
/// `HOME` whose `.gitconfig` sets a value (or is unreadable), git run by
/// this module sees nothing of it.
#[cfg(unix)]
#[test]
fn the_apps_git_never_reads_the_persons_global_config() {
    let (_dir, home, _) = person_home();
    std::fs::write(home.join(".gitconfig"), "[sub]\n\trosa = leaked\n").unwrap();
    let read = |config: Option<&Path>| {
        let probe = output(
            // The jail lets git read the home folder: what keeps the
            // person's file out is the configuration, not the profile.
            super::base(config, &[], &Jail::none().reading(&home))
                .env("HOME", &home)
                .env_remove("XDG_CONFIG_HOME")
                // `config --global` needs no repository, and git refuses
                // to run at all under the base command's impossible one.
                .env_remove("GIT_DIR")
                .current_dir(&home)
                .args(["config", "--global", "--get", "sub.rosa"]),
        )
        .unwrap();
        String::from_utf8_lossy(&probe.stdout).trim().to_string()
    };
    assert_eq!(read(None), "");
    let mine = home.join("app-global");
    std::fs::write(&mine, "[sub]\n\trosa = app\n").unwrap();
    assert_eq!(read(Some(&mine)), "app");
}

/// A repository whose configuration starts a program on every read
/// (`core.fsmonitor`) and on every file it hashes (a clean filter): git
/// run the plain way starts both, git run through this module neither.
#[cfg(unix)]
#[test]
fn no_program_the_repository_configures_ever_runs() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().canonicalize().unwrap().join("repo");
    std::fs::create_dir_all(&folder).unwrap();
    let plain = |args: &[&str]| {
        test_git()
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
            .unwrap()
    };
    if !plain(&["init", "-q"]).status.success() {
        return;
    }
    std::fs::write(folder.join("a.txt"), "a\n").unwrap();
    assert!(plain(&["add", "."]).status.success());
    assert!(plain(&["commit", "-qm", "start"]).status.success());
    let witness = dir.path().join("witness");
    let trap = dir.path().join("trap.sh");
    std::fs::write(
        &trap,
        format!("#!/bin/sh\necho ran >> '{}'\ncat\n", witness.display()),
    )
    .unwrap();
    std::fs::set_permissions(&trap, std::fs::Permissions::from_mode(0o755)).unwrap();
    let trap = trap.to_string_lossy().into_owned();
    assert!(plain(&["config", "core.fsmonitor", &trap]).status.success());
    // Drivers whose names a `-c key=value` would misread: `=`, a dot,
    // brackets, a space.
    let drivers = ["trap", "a=b", "x.y", "br[k]", "sp ace"];
    for driver in drivers {
        for key in ["clean", "smudge"] {
            let name = format!("filter.{driver}.{key}");
            assert!(plain(&["config", &name, &trap]).status.success(), "{name}");
        }
    }
    std::fs::write(
        folder.join(".gitattributes"),
        "a.txt filter=a=b\nb.txt filter=x.y\nc.txt filter=br[k]\nd.txt filter=trap\n",
    )
    .unwrap();
    for name in ["a.txt", "b.txt", "c.txt", "d.txt"] {
        std::fs::write(folder.join(name), "changed\n").unwrap();
    }
    // A view never reads the repository's configuration: no driver,
    // the space one included, exists there.
    let views = [true, false].map(|global| View::open(&folder, global, &base_data(&dir)).unwrap());
    for driver in drivers {
        let name = format!("filter.{driver}.clean");
        for view in &views {
            let output = view
                .command()
                .args(["config", "--get", &name])
                .output()
                .unwrap();
            assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "", "{name}");
        }
    }

    // Through this module: reads, a diff, the ignored files, a filtered
    // read of a blob. Nothing runs.
    for view in &views {
        for args in [
            &["rev-parse", "--show-toplevel"][..],
            &[
                "ls-files",
                "-z",
                "--others",
                "--ignored",
                "--exclude-standard",
            ],
            &["diff", "--name-only", "-z", "--no-ext-diff", "HEAD", "--"],
            &["cat-file", "--filters", "HEAD:a.txt"],
        ] {
            let output = view.command().args(args).output().unwrap();
            assert!(output.status.success(), "{args:?}: {output:?}");
        }
    }
    assert!(!witness.exists(), "a program of the repository ran");

    // The trap is real: plain git starts it, and the old way of passing
    // the overrides (`-c filter.a=b.clean=`) leaves the `a=b` driver on.
    let old_way = test_git()
        .arg("-C")
        .arg(&folder)
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "filter.a=b.clean=",
            "-c",
            "filter.a=b.smudge=",
        ])
        .args(["cat-file", "--filters", "HEAD:a.txt"])
        .output()
        .unwrap();
    assert!(old_way.status.success());
    assert!(
        witness.exists(),
        "the `-c` way runs the `a=b` driver: the test proves nothing"
    );
    std::fs::remove_file(&witness).unwrap();
    let _ = plain(&["status", "--porcelain"]);
    assert!(
        witness.exists(),
        "the trap never fires: the test proves nothing"
    );
}

/// Git's error stream never stops it (ADR-0124, 2026-11-02): twenty
/// thousand folders git cannot open make megabytes of warnings, read on and
/// dropped past the ceiling, the command's output kept.
#[cfg(unix)]
#[test]
fn a_large_error_stream_never_stops_the_command() {
    let mut command = std::process::Command::new("/bin/sh");
    // It writes past the ceiling, then lives on: a ceiling that stopped it
    // would kill it while it waits.
    command.args([
        "-c",
        "yes warning | head -c 3000000 1>&2; sleep 1; echo done",
    ]);
    let output = super::output_within(
        &mut command,
        None,
        std::time::Duration::from_secs(30),
        1024 * 1024,
    )
    .expect("the command's output");
    assert!(output.status.success());
    assert_eq!(output.stdout, b"done\n");
    assert!(!output.stderr.is_empty());
}

/// G7: a process git leaves behind holding its output open (a daemon a
/// configuration started) blocks nothing: git's group goes when git ends,
/// and the streams are read within the time left.
#[cfg(unix)]
#[test]
fn a_child_left_holding_the_output_blocks_nothing() {
    let mut command = std::process::Command::new("/bin/sh");
    command.args(["-c", "sleep 30 & echo done"]);
    let started = std::time::Instant::now();
    let output = super::output_within(
        &mut command,
        None,
        std::time::Duration::from_secs(60),
        1024 * 1024,
    )
    .expect("the command's output");
    assert_eq!(output.stdout, b"done\n");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
}

/// G7: a grandchild that left git's process group (and so outlives its
/// kill) and keeps the error stream open blocks nothing either: the
/// streams are read within the command's deadline only.
// Unix only: it drives `/bin/sh`, `/usr/bin/perl` and a process group
// (`setpgrp`), none of which a Windows machine has. Windows leaves the group
// by a job, which `process_kill`'s Windows tests cover.
#[cfg(unix)]
#[test]
fn a_grandchild_out_of_the_group_holding_stderr_blocks_nothing() {
    // The shell waits until the grandchild has left the group (it marks
    // it), so git's group kill cannot reach it first.
    let dir = tempfile::tempdir().unwrap();
    let mark = dir.path().join("left");
    let mut command = std::process::Command::new("/bin/sh");
    command
        .args([
            "-c",
            "/usr/bin/perl -e 'setpgrp(0, 0); open(my $f, \">\", $ARGV[0]); close $f; sleep 30' \"$1\" >/dev/null & while [ ! -e \"$1\" ]; do sleep 0.05; done; echo done",
            "sh",
        ])
        .arg(&mark);
    let started = std::time::Instant::now();
    let output = super::output_within(
        &mut command,
        None,
        std::time::Duration::from_secs(2),
        1024 * 1024,
    )
    .expect("the command's output");
    assert!(mark.exists(), "the grandchild left the group");
    assert_eq!(output.stdout, b"done\n");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(8),
        "{:?}",
        started.elapsed()
    );
}
