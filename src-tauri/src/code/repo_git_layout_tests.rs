//! The eighth pass on `repo_git` (ADR-0124, addendum of 2026-10-31): a link
//! in the middle of a path under `.git`, objects borrowed in place, git's
//! output read without a ceiling, a reftable.

use std::io::Write as _;

use super::*;

fn plain_git(folder: &Path, args: &[&str]) -> Option<String> {
    std::fs::create_dir_all(folder).ok()?;
    let output = test_git()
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
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// A repository outside the folder, holding a secret in a packed blob (the
/// audit's `~/.ssh/vault`), and the folder's own repository beside it.
/// Returns (folder, vault, the secret blob's id).
fn vault_and_folder(base: &Path) -> Option<(PathBuf, PathBuf, String)> {
    let vault = base.join("home/.ssh/vault");
    plain_git(&vault, &["init", "-q"])?;
    std::fs::write(vault.join("token.txt"), "SECRETREPO\n").ok()?;
    plain_git(&vault, &["add", "."])?;
    plain_git(&vault, &["commit", "-qm", "s"])?;
    plain_git(&vault, &["repack", "-adq"])?;
    let secret = plain_git(&vault, &["rev-parse", "HEAD:token.txt"])?;
    let folder = base.join("home/proj");
    plain_git(&folder, &["init", "-q"])?;
    std::fs::write(folder.join("a.txt"), "a\n").ok()?;
    plain_git(&folder, &["add", "."])?;
    plain_git(&folder, &["commit", "-qm", "a"])?;
    Some((folder, vault, secret))
}

/// The audit's P1b: `.git/refs` a link to the vault's refs and
/// `.git/objects/pack` a link to its packs. A link at any level under the
/// git folder refuses the repository: no view, no `HEAD`, nothing read.
#[test]
fn a_link_in_the_middle_of_the_git_folder_refuses_the_repository() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let Some((folder, vault, _)) = vault_and_folder(&base) else {
        return;
    };
    let git = folder.join(".git");
    std::fs::remove_dir_all(git.join("refs")).unwrap();
    std::os::unix::fs::symlink(vault.join(".git/refs"), git.join("refs")).unwrap();
    assert_eq!(refusal(&folder), Some(Refusal::Link), "a refs link");
    assert!(head_of(&folder).is_none());
    assert!(View::open(&folder, true, &base.join("data")).is_none());
    // The `HEAD` resolution itself never goes through the link either, even
    // handed the location directly.
    let location = Location {
        toplevel: folder.clone(),
        git_dir: git.clone(),
        common_dir: git.clone(),
    };
    assert_eq!(resolve_head(&location), None, "a ref read through a link");

    let (folder, vault, _) = vault_and_folder(&base.join("second")).unwrap();
    let pack = folder.join(".git/objects/pack");
    std::fs::remove_dir_all(&pack).unwrap();
    std::os::unix::fs::symlink(vault.join(".git/objects/pack"), &pack).unwrap();
    assert_eq!(refusal(&folder), Some(Refusal::Link), "a pack link");
    assert!(View::open(&folder, true, &base.join("data")).is_none());
}

/// A view holds hard links to the repository's object files, made when it
/// opened: a pack directory swapped for a link to the vault, and an
/// alternates file written, after that never reach it.
#[test]
fn a_view_never_reads_objects_linked_in_after_it_opened() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let Some((folder, vault, secret)) = vault_and_folder(&base) else {
        return;
    };
    let view = View::open(&folder, true, &base.join("data")).expect("a view");
    let git = folder.join(".git");
    let objects = git.join("objects");
    std::fs::rename(objects.join("pack"), objects.join("pack.real")).unwrap();
    std::os::unix::fs::symlink(vault.join(".git/objects/pack"), objects.join("pack")).unwrap();
    std::fs::create_dir_all(objects.join("info")).unwrap();
    std::fs::write(
        objects.join("info/alternates"),
        format!("{}\n", vault.join(".git/objects").display()),
    )
    .unwrap();
    let probe = output(view.command().args(["cat-file", "-e", &secret])).unwrap();
    assert!(!probe.status.success(), "the vault's blob was readable");
    // And the view still works on its own objects: it holds them, so the
    // swap neither reaches it nor stops it (borrowing in place would now
    // be refused).
    let own = output(view.command().args(["cat-file", "-e", "HEAD:a.txt"])).unwrap();
    assert!(own.status.success(), "{own:?}");
    // The trap is real: borrowed in place, git reads it.
    let plain = test_git()
        .env("GIT_DIR", &git)
        .args(["cat-file", "-p", &secret])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&plain.stdout).contains("SECRETREPO"));
}

/// When the objects cannot be linked (another volume), the view borrows
/// them in place and checks the layout again right before each command: an
/// alternates file written after it opened makes the command find no
/// repository at all.
#[test]
fn a_borrowing_view_checks_the_layout_before_each_command() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let Some((folder, vault, secret)) = vault_and_folder(&base) else {
        return;
    };
    let mut view = View::open(&folder, true, &base.join("data")).expect("a view");
    view.borrowed = locate(&folder);
    let objects = folder.join(".git/objects");
    let ok = output(view.command().args(["cat-file", "-e", "HEAD:a.txt"])).unwrap();
    assert!(ok.status.success(), "{ok:?}");
    std::fs::create_dir_all(objects.join("info")).unwrap();
    std::fs::write(
        objects.join("info/alternates"),
        format!("{}\n", vault.join(".git/objects").display()),
    )
    .unwrap();
    let probe = output(view.command().args(["cat-file", "-e", &secret])).unwrap();
    assert!(!probe.status.success(), "the vault's blob was readable");
}

/// Git's output is read up to a ceiling: past it git is killed and the
/// error says the output was too large (a blob of tens of megabytes that
/// compresses to almost nothing), long before the time limit.
#[test]
fn an_output_over_its_ceiling_is_cut_and_said() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let folder = base.join("proj");
    if plain_git(&folder, &["init", "-q"]).is_none() {
        return;
    }
    std::fs::write(folder.join("big.txt"), vec![b'a'; 40 * 1024 * 1024]).unwrap();
    plain_git(&folder, &["add", "."]).unwrap();
    plain_git(&folder, &["commit", "-qm", "big"]).unwrap();
    let view = View::open(&folder, false, &base.join("data")).expect("a view");
    let started = std::time::Instant::now();
    let error = output_capped(
        view.command().args(["cat-file", "blob", "HEAD:big.txt"]),
        1024 * 1024,
    )
    .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::FileTooLarge, "{error}");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
    let whole = output(view.command().args(["cat-file", "blob", "HEAD:big.txt"])).unwrap();
    assert_eq!(whole.stdout.len(), 40 * 1024 * 1024);
}

/// A reftable (git 2.45 and later) is refused with its own reason rather
/// than read as an unborn branch whose every file is new.
#[test]
fn a_reftable_is_refused_with_its_reason() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let folder = base.join("proj");
    if plain_git(&folder, &["init", "-q", "--ref-format=reftable"]).is_none() {
        return;
    }
    std::fs::write(folder.join("a.txt"), "a\n").unwrap();
    plain_git(&folder, &["add", "."]).unwrap();
    plain_git(&folder, &["commit", "-qm", "a"]).unwrap();
    assert_eq!(refusal(&folder), Some(Refusal::Reftable));
    assert_eq!(Refusal::Reftable.code(), "reftable");
    assert!(View::open(&folder, true, &base.join("data")).is_none());
}

/// What a view costs to open on a real repository (its objects linked in,
/// its index built): run by hand with `SUBROSA_BENCH_REPO=<folder>` and
/// `--ignored --nocapture`.
#[test]
#[ignore = "a measurement on a repository named by the environment"]
fn measure_opening_a_view() {
    let Some(folder) = std::env::var_os("SUBROSA_BENCH_REPO").map(PathBuf::from) else {
        return;
    };
    let dir = tempfile::Builder::new()
        .prefix("view-bench-")
        .tempdir_in(env!("CARGO_MANIFEST_DIR"))
        .unwrap();
    for _ in 0..3 {
        let started = std::time::Instant::now();
        let view = View::open(&folder, true, dir.path()).expect("a view");
        let opened = started.elapsed();
        let diff = std::time::Instant::now();
        let _ = output(view.command().args(["diff", "--stat", "HEAD", "--", "."]));
        let _ = writeln!(
            std::io::stderr(),
            "view opened in {opened:?} (mirrored: {}), first diff {:?}",
            view.borrowed.is_none(),
            diff.elapsed()
        );
    }
}

/// Which files go through a filter is git's own answer (`check-attr`, which
/// reads attributes and runs nothing), and only the base commit's: a name
/// in another case (`IMG.JPG` for `*.jpg`, on a case-insensitive
/// platform), a quoted pattern with a space, a macro defined further down,
/// a byte-order mark, and a `.gitattributes` emptied in the working tree
/// while the commit still has it all count; a rule the agent writes in the
/// working tree or in `info/attributes` never does.
#[test]
fn git_says_which_files_the_base_commit_filters() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let folder = base.join("proj");
    if plain_git(&folder, &["init", "-q"]).is_none() {
        return;
    }
    let attributes = "*.jpg filter=lfs\n\"a b.psd\" filter=lfs\nlow.bin mac\n[attr]mac filter=lfs\n*.zip filter=lfs\n";
    std::fs::write(folder.join(".gitattributes"), attributes).unwrap();
    let all = [
        "IMG.JPG",
        "a b.psd",
        "low.bin",
        "im.dat",
        "gone.zip",
        "plain.txt",
        "late.txt",
    ];
    for name in all {
        std::fs::write(folder.join(name), "x\n").unwrap();
    }
    plain_git(
        &folder,
        &[
            "-c",
            "filter.lfs.clean=cat",
            "-c",
            "filter.lfs.process=",
            "add",
            ".",
        ],
    )
    .unwrap();
    plain_git(&folder, &["commit", "-qm", "start"]).unwrap();
    let head = head_of(&folder).unwrap();
    // The agent: a rule in `info/attributes`, another in the working tree,
    // and the zip line removed from the working tree.
    std::fs::create_dir_all(folder.join(".git/info")).unwrap();
    std::fs::write(folder.join(".git/info/attributes"), "im.dat filter=lfs\n").unwrap();
    std::fs::write(
        folder.join(".gitattributes"),
        attributes.replace("*.zip filter=lfs\n", "late.txt filter=lfs\n"),
    )
    .unwrap();
    let view = View::open(&folder, true, &base.join("data")).expect("a view");
    let names: Vec<String> = all.iter().map(|name| (*name).to_string()).collect();
    let filtered = view.filtered(&names, &head).unwrap();
    let mut expected = vec!["a b.psd", "gone.zip", "low.bin"];
    if cfg!(any(target_os = "macos", windows)) {
        expected.push("IMG.JPG");
    }
    expected.sort_unstable();
    assert_eq!(
        filtered.iter().map(String::as_str).collect::<Vec<_>>(),
        expected
    );
    assert!(view.attributes_changed(&head), "the agent's rules are said");
}

/// An automatic `gc` of the repository while a view links its objects: a
/// fan-out folder removed since the listing, and a loose object removed
/// before it is linked, are skipped; the view is not refused for them. A
/// folder swapped for a link still is.
#[test]
fn objects_a_gc_removes_while_a_view_opens_are_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let folder = base.join("proj");
    if plain_git(&folder, &["init", "-q"]).is_none() {
        return;
    }
    std::fs::write(folder.join("a.txt"), "a\n").unwrap();
    plain_git(&folder, &["add", "."]).unwrap();
    plain_git(&folder, &["commit", "-qm", "a"]).unwrap();
    let objects = crate::code::confined::Root::open(&folder.join(".git/objects")).unwrap();
    let into = base.join("into");
    std::fs::create_dir_all(&into).unwrap();
    // Fan-out names no object of this repository has (the commit's name
    // changes with the second it is made, so no name is written in here).
    let store = folder.join(".git/objects");
    let mut absent = (0..=255u8)
        .map(|byte| format!("{byte:02x}"))
        .filter(|name| !store.join(name).exists());
    let gone = absent.next().unwrap();
    let swapped = absent.next().unwrap();
    // A fan-out folder listed, then gone.
    assert!(!store.join(&gone).exists());
    assert!(mirror_folder(&objects, &gone, &into).is_ok());
    // A loose object listed, then gone before its link.
    let blob = plain_git(&folder, &["rev-parse", "HEAD:a.txt"]).unwrap();
    let fan = objects.folder(&blob[..2]).unwrap().unwrap();
    let target = into.join(&blob[..2]);
    std::fs::create_dir_all(&target).unwrap();
    // Every object of that fan-out goes as it is listed: the commit's or
    // the tree's name can share the blob's first two digits (one run in a
    // hundred or so), and must not be linked either.
    let fan_dir = folder.join(".git/objects").join(&blob[..2]);
    let linked = fan
        .link_files_into(
            |leaf| {
                let _ = std::fs::remove_file(fan_dir.join(leaf));
                true
            },
            &target,
        )
        .unwrap();
    assert_eq!(linked, 0);
    // A link where a fan-out folder was: refused.
    assert!(!store.join(&swapped).exists());
    std::os::unix::fs::symlink(&base, store.join(&swapped)).unwrap();
    assert!(mirror_folder(&objects, &swapped, &into).is_err());
}

/// What Revert writes is decided from the commit's objects, each hashed
/// again against its name: a file under a `.gitattributes` that starts with
/// a byte-order mark (which git skips only in a working tree) is filtered,
/// read from a scratch folder of the view's; a plain file is its bytes; a
/// missing one is absent.
#[test]
fn a_verified_entry_reads_checked_attributes_bom_included() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let folder = base.join("proj");
    if plain_git(&folder, &["init", "-q"]).is_none() {
        return;
    }
    std::fs::write(folder.join(".gitattributes"), "\u{feff}*.jpg filter=lfs\n").unwrap();
    std::fs::create_dir_all(folder.join("sub")).unwrap();
    std::fs::write(folder.join("sub/img.jpg"), "pointer\n").unwrap();
    std::fs::write(folder.join("plain.txt"), "plain\n").unwrap();
    plain_git(
        &folder,
        &[
            "-c",
            "filter.lfs.clean=cat",
            "-c",
            "filter.lfs.process=",
            "add",
            ".",
        ],
    )
    .unwrap();
    plain_git(&folder, &["commit", "-qm", "start"]).unwrap();
    let head = head_of(&folder).unwrap();
    let view = View::open(&folder, true, &base.join("data")).expect("a view");
    let image = view.verified_entry(&head, "sub/img.jpg").unwrap();
    assert_eq!(
        image,
        VerifiedEntry::File {
            bytes: b"pointer\n".to_vec(),
            filtered: true,
        }
    );
    assert_eq!(
        view.verified_entry(&head, "plain.txt").unwrap(),
        VerifiedEntry::File {
            bytes: b"plain\n".to_vec(),
            filtered: false,
        }
    );
    assert_eq!(
        view.verified_entry(&head, "missing.txt").unwrap(),
        VerifiedEntry::Absent
    );
}
