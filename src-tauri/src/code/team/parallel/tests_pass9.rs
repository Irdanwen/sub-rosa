//! The two lows left by the audit of the Windows lot of C7.7, pass 4
//! (2026-12-10): the walk of a tree does not go into what the index holds as
//! a submodule (mode `160000`), where git commits nothing but the link, read
//! from git and never guessed from a `.git` on the disk (low 1); and it
//! never follows a link, a junction under Windows, so it never leaves the
//! tree (low 2). Each with a mutant it kills, on every system.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::rows::TreeRow;
use super::tests_pass8::{spread, units, write};
use super::tests_support::{bench, card, card_ids, sh, skip, Bench};
use super::trees;

fn set(names: &[&str]) -> HashSet<String> {
    names.iter().map(|name| (*name).to_string()).collect()
}

// --- Low 1: a submodule of the index is measured, not gone into --------------------------------

/// `vendor/lib/` named as a submodule is not gone into: the path of 300
/// under it is not named, though it is named once the set is empty. The
/// folder itself is still measured (git makes it), and a folder next to it
/// holding a `.git` the set does not name is gone into.
#[test]
fn a_folder_the_index_holds_as_a_submodule_is_measured_but_not_gone_into() {
    let none = HashSet::new();
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path();
    write(tree, "vendor/lib/.git", "gitdir: ../../.git/modules/lib\n");
    let inside = spread(tree, "vendor/lib/", 'n', 300);
    write(tree, &inside, "x\n");

    let submodule = set(&["vendor/lib/"]);
    assert_eq!(trees::too_long_in_tree(tree, &none, &submodule), None);
    let found = trees::too_long_in_tree(tree, &none, &none).expect("gone into");
    assert!(found.name.starts_with("vendor/lib/n"), "{found:?}");

    write(
        tree,
        "vendor/fake/.git",
        "gitdir: ../../.git/modules/fake\n",
    );
    let fake = spread(tree, "vendor/fake/", 'f', 300);
    write(tree, &fake, "x\n");
    let found = trees::too_long_in_tree(tree, &none, &submodule).expect("the fake");
    assert!(found.name.starts_with("vendor/fake/f"), "{found:?}");

    // A submodule whose own folder is past 247 is named all the same.
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path();
    let long = spread(tree, "vendor/", 'l', 248);
    write(tree, &format!("{long}/.git"), "gitdir: elsewhere\n");
    let found = trees::too_long_in_tree(tree, &none, &set(&[&format!("{long}/")]));
    assert_eq!(
        found,
        Some(trees::TooLong {
            name: format!("{long}/"),
            length: 248,
            limit: 247
        })
    );
}

/// A source repository outside the project, ignoring `node_modules/` and
/// `target/`, to be a submodule or a clone.
fn source_repo(base: &Path) -> PathBuf {
    let src = base.join("libsrc");
    std::fs::create_dir_all(&src).unwrap();
    sh(&src, &["init", "-q", "-b", "main"]);
    write(&src, ".gitignore", "node_modules/\ntarget/\n");
    write(&src, "index.js", "module.exports = 1;\n");
    sh(&src, &["add", "-A"]);
    sh(
        &src,
        &[
            "-c",
            "user.email=lib@example.org",
            "-c",
            "user.name=Lib",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            "lib",
        ],
    );
    src
}

/// A bench whose base holds `vendor/lib` as a submodule, and the tree of
/// its one task with that submodule initialised in it (`git worktree add`
/// does not), as a builder may do. The source repository lives in `outside`.
async fn with_a_submodule(outside: &Path) -> (Bench, TreeRow, String) {
    let b = bench(&[card("alpha", &["src/a.rs"], 5.0)], 2).await;
    let task = card_ids(&b.pool, &b.mandate).await.remove(0);
    let src = source_repo(outside).to_string_lossy().replace('\\', "/");
    sh(
        &b.root,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            &src,
            "vendor/lib",
        ],
    );
    sh(&b.root, &["commit", "-q", "-m", "a submodule"]);
    let t = trees::ensure(&b.pool, &b.data, &b.mandate, &task)
        .await
        .unwrap_or_else(|error| panic!("{error:?}"));
    sh(
        &t.path(),
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "update",
            "--init",
            "-q",
        ],
    );
    assert!(t.path().join("vendor/lib/index.js").is_file());
    (b, t, src)
}

/// Against the real git, on every system: the submodule is read from the
/// index, and a deep folder it ignores does not hold the turn back; a `.git`
/// the index does not hold as a submodule (a file that leads nowhere, then
/// a real clone) is measured, and the path of 300 under it named.
#[tokio::test]
async fn a_submodule_is_read_from_the_index_and_a_false_dot_git_still_measured() {
    if skip() {
        return;
    }
    let outside = tempfile::tempdir().unwrap();
    let (b, t, src) = with_a_submodule(outside.path()).await;
    let path = t.path();
    let repo = trees::open(&path, &b.data).unwrap();
    assert_eq!(trees::submodule_names(&repo), set(&["vendor/lib/"]));

    let deep = spread(&path, "vendor/lib/node_modules/", 'n', 300);
    write(&path, &format!("{deep}/index.js"), "1\n");
    assert_eq!(sh(&path.join("vendor/lib"), &["status", "--porcelain"]), "");
    assert!(
        trees::made_too_long(&repo, &path).is_none(),
        "{:?}",
        trees::made_too_long(&repo, &path)
    );

    write(&path, "vendor/fake/.git", "gitdir: nowhere\n");
    let fake = spread(&path, "vendor/fake/", 'f', 300);
    write(&path, &format!("{fake}/x.rs"), "x\n");
    let error = trees::made_too_long(&repo, &path).expect("the false .git is measured");
    assert_eq!(error.code, trees::LONG_PATH);
    assert!(error.message.contains("vendor/fake/f"), "{error:?}");
    std::fs::remove_dir_all(path.join("vendor/fake")).unwrap();
    assert!(trees::made_too_long(&repo, &path).is_none());

    sh(&path, &["clone", "-q", &src, "tools/x"]);
    let target = spread(&path, "tools/x/target/", 't', 300);
    write(&path, &format!("{target}/out.o"), "o\n");
    let error = trees::made_too_long(&repo, &path).expect("the clone is measured");
    assert!(error.message.contains("tools/x/target/t"), "{error:?}");
    assert_eq!(trees::submodule_names(&repo), set(&["vendor/lib/"]));
}

/// Against the real git, on every system (audit of the lows, 2026-12-11):
/// a submodule taken out of the index (`git rm --cached`) and emptied of its
/// `.git` is an ordinary folder, and git commits what it holds, though HEAD
/// still holds it as a submodule. The walk reads the index, not HEAD, so it
/// goes in and names the path of 300 under it. Kills the mutant that reads
/// the submodules from HEAD (`ls-tree -r -z HEAD`).
#[tokio::test]
async fn a_submodule_taken_out_of_the_index_and_emptied_of_its_dot_git_is_measured_inside() {
    if skip() {
        return;
    }
    let outside = tempfile::tempdir().unwrap();
    let (b, t, _) = with_a_submodule(outside.path()).await;
    let path = t.path();
    let repo = trees::open(&path, &b.data).unwrap();
    sh(&path, &["rm", "--cached", "-q", "vendor/lib"]);
    let dot_git = path.join("vendor/lib/.git");
    if dot_git.is_dir() {
        std::fs::remove_dir_all(&dot_git).unwrap();
    } else {
        std::fs::remove_file(&dot_git).unwrap();
    }

    // HEAD still holds the submodule, the index no longer does, and git
    // takes the folder for an ordinary one whose files it would commit.
    assert!(
        sh(&path, &["ls-tree", "HEAD", "vendor/lib"]).starts_with("160000 "),
        "HEAD"
    );
    assert_eq!(sh(&path, &["ls-files", "--stage", "--", "vendor/lib"]), "");
    assert_eq!(
        sh(
            &path,
            &[
                "status",
                "--porcelain",
                "--untracked-files=all",
                "--",
                "vendor/lib/index.js"
            ]
        ),
        "?? vendor/lib/index.js"
    );
    assert_eq!(trees::submodule_names(&repo), HashSet::new());

    let deep = spread(&path, "vendor/lib/", 'd', 300);
    write(&path, &format!("{deep}/long.rs"), "x\n");
    let error = trees::made_too_long(&repo, &path).expect("the former submodule is measured");
    assert_eq!(error.code, trees::LONG_PATH);
    assert!(error.message.contains("vendor/lib/d"), "{error:?}");
}

// --- Low 2: a link, a junction under Windows, is never followed --------------------------------

/// A symbolic link at `link` to the folder `target`; under Windows it needs
/// the developer mode or the privilege (the PC's builder has it), `false`
/// when refused there.
fn symlink(link: &Path, target: &Path) -> bool {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        if let Err(error) = std::os::windows::fs::symlink_dir(target, link) {
            eprintln!("no symbolic link here: {error}");
            return false;
        }
    }
    assert_a_link(link);
    true
}

/// A junction at `link` to the folder `target` (`mklink /J`, which needs no
/// privilege, as pnpm makes them).
#[cfg(windows)]
fn junction(link: &Path, target: &Path) {
    let out = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "mklink /J: {} {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_a_link(link);
}

fn assert_a_link(link: &Path) {
    let kind = std::fs::symlink_metadata(link).unwrap().file_type();
    assert!(kind.is_symlink(), "{} is no link: {kind:?}", link.display());
}

/// `folder` reached through `link`: a folder, or under Windows the refusal
/// to follow a link a user made (448, see below), and nothing else.
fn crossed(link: &Path, folder: &str) {
    match std::fs::metadata(link.join(folder)) {
        Ok(meta) => assert!(meta.is_dir(), "{}", link.display()),
        Err(error) => {
            // Only Windows may refuse, and only so: elsewhere no code is read.
            let code = if cfg!(windows) {
                error.raw_os_error()
            } else {
                None
            };
            assert_eq!(code, Some(448), "{}: {error}", link.display());
        }
    }
}

fn unlink(link: &Path) {
    #[cfg(unix)]
    std::fs::remove_file(link).unwrap();
    #[cfg(windows)]
    std::fs::remove_dir(link).unwrap();
}

/// Links to a folder outside the tree, and a link to the tree itself: the
/// walk follows none, so it names nothing and ends, and the folder outside
/// is left as it was. On Unix they are symbolic links. Under Windows the
/// folder outside is reached by a junction and by a symbolic link, and the
/// tree by a junction. Through a link, a folder of 245 holds a file of 266,
/// named if the link were followed, while every path the test itself opens
/// stays short: the tree sits 200 units deep, the folder outside near the
/// top of the same temporary folder. A link of 250 is measured as a file
/// (within 259), never as a folder (past 247).
///
/// On the build PC (Windows 11, build 26200) a link a user made, a junction
/// or a symbolic link, is not followed: opening through it fails with
/// `ERROR_UNTRUSTED_MOUNT_POINT` (448), the refusal uv met there too. Not
/// Windows in general: the SSH session the suite runs in enforces the
/// redirection trust policy (`flags=0x1`) on its whole chain, from its
/// `sshd.exe` down to this test, and the policy refuses a mount point a user
/// who is no administrator made; the system's own links are followed there
/// (audit probes of 2026-12-11). There a link leads nowhere, so this test
/// proves the walk leaves it alone but cannot tell a walk that tries to
/// follow it; where links are followed (Unix, a Windows process without that
/// policy, as the desktop app), it does.
#[test]
fn the_walk_follows_no_link_and_never_leaves_the_tree() {
    let none = HashSet::new();
    let root = tempfile::tempdir().unwrap();
    let top = units(&root.path().to_string_lossy());
    // The tree at 200 units: `<root>/<t...>/tree`.
    let tree = root.path().join("t".repeat(200 - top - 6)).join("tree");
    std::fs::create_dir_all(&tree).unwrap();
    let tree = tree.as_path();
    assert_eq!(units(&tree.to_string_lossy()), 200);
    let outside = root.path().join("target");
    let folder = "o".repeat(40);
    let file = format!("{folder}/{}", "x".repeat(20));
    write(&outside, &file, "x\n");
    write(tree, "src/a.rs", "a\n");
    assert_eq!(
        units(&format!("{}/sym/{folder}", tree.to_string_lossy())),
        245
    );
    assert_eq!(
        units(&format!("{}/sym/{file}", tree.to_string_lossy())),
        266
    );

    let mut links = Vec::new();
    let sym = tree.join("sym");
    let made = symlink(&sym, &outside);
    assert!(made || cfg!(windows));
    if made {
        crossed(&sym, &folder);
        links.push(sym);
    }
    #[cfg(unix)]
    {
        let round = tree.join("round");
        assert!(symlink(&round, tree));
        links.push(round);
    }
    #[cfg(windows)]
    {
        let out = tree.join("out");
        junction(&out, &outside);
        crossed(&out, &folder);
        links.push(out);
        let round = tree.join("round");
        junction(&round, tree);
        links.push(round);
    }

    assert_eq!(trees::too_long_in_tree(tree, &none, &none), None);

    let long = tree.join("k".repeat(250 - 200 - 1));
    if symlink(&long, &outside) {
        assert_eq!(trees::too_long_in_tree(tree, &none, &none), None);
        unlink(&long);
    }

    for link in &links {
        unlink(link);
    }
    assert!(outside.join(&file).is_file());
}

// --- Under Windows, against the real git -------------------------------------------------------

#[cfg(windows)]
mod on_windows {
    use super::super::tests_pass8::{spread, write};
    use super::super::tests_support::{sh, skip};
    use super::super::trees;
    use super::with_a_submodule;

    /// The audit's case (pass 4, low 1): a submodule initialised in the
    /// tree, holding a folder of 262 it ignores itself, beside a change of
    /// `src/a.rs`. Git commits `src/a.rs` alone and never anything under the
    /// submodule: so does the turn, where it was refused before.
    #[tokio::test]
    async fn a_submodule_holding_a_deep_folder_it_ignores_does_not_hold_the_turn_back() {
        if skip() {
            return;
        }
        let outside = tempfile::tempdir().unwrap();
        let (b, t, _) = with_a_submodule(outside.path()).await;
        let path = t.path();
        write(&path, "src/a.rs", "pub fn a() -> u32 { 42 }\n");
        let deep = spread(&path, "vendor/lib/node_modules/", 'n', 262);
        write(&path, &format!("{deep}/index.js"), "1\n");

        let commit = trees::commit_work(&b.data, &t, "the turn's work")
            .unwrap_or_else(|error| panic!("{error:?}"))
            .expect("a commit");
        let names = sh(&path, &["show", "--name-only", "--format=", &commit]);
        assert_eq!(names, "src/a.rs");
        assert_eq!(
            sh(&b.root, &["rev-parse", &format!("refs/heads/{}", t.branch)]),
            commit
        );
        assert!(path.join(&deep).join("index.js").is_file());
    }
}
