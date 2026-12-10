//! The third pass of the Windows lot of C7.7 (audit of 2026-12-06, pass 2):
//! a folder made too long during the turn is refused by name before the
//! commit (git's status only warns of it and lists nothing under it), a
//! failure of `git worktree add` that may pass keeps its row `creating`, a
//! branch already there is read through git's second message, and the empty
//! branch of a tree given up is removed. Each with a mutant it kills.

use std::collections::HashSet;
use std::path::Path;

use super::tests_support::{bench, card, card_ids, skip};
use super::{layout, rows, trees, Phase};

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

fn write(dir: &Path, name: &str, text: &str) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// A name of `length` characters counted from `tree` (its separator
/// included), under `head/`, made of `letter`.
fn sized(tree: &Path, head: &str, letter: char, length: usize) -> String {
    let rest = length - units(&tree.to_string_lossy()) - 1 - units(head);
    assert!(rest > 4 && rest < 250, "tree {}", tree.display());
    format!("{head}{}", letter.to_string().repeat(rest))
}

// --- M1: the walk of the tree, on every system -------------------------------------------------

/// The walk names a folder past 247 and a file past 259 (counted from the
/// tree's path, as Windows counts), takes both at their limit, never goes
/// into what git ignores or the `.git` entry, and measures what a folder
/// holding a `.git` that is no repository holds.
#[test]
fn the_walk_of_a_tree_names_the_first_path_git_could_not_list() {
    let none = HashSet::new();

    // A folder at 247 holding a file at 259: taken.
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path();
    let folder = sized(tree, "src/", 'q', 247);
    let file = format!("{folder}/{}", "f".repeat(259 - 247 - 1));
    write(tree, &file, "x\n");
    assert_eq!(trees::too_long_in_tree(tree, &none, &HashSet::new()), None);

    // One more letter in the file: named, at 260 past 259.
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path();
    let folder = sized(tree, "src/", 'q', 247);
    let file = format!("{folder}/{}", "f".repeat(260 - 247 - 1));
    write(tree, &file, "x\n");
    assert_eq!(
        trees::too_long_in_tree(tree, &none, &HashSet::new()),
        Some(trees::TooLong {
            name: file,
            length: 260,
            limit: 259
        })
    );

    // A folder at 248, its file short of 259: named as a folder.
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path();
    let folder = sized(tree, "src/", 'q', 248);
    write(tree, &format!("{folder}/f"), "x\n");
    write(tree, "src/a.rs", "a\n");
    let found = trees::too_long_in_tree(tree, &none, &HashSet::new()).expect("the folder at 248");
    assert_eq!(found.name, format!("{folder}/"));
    assert_eq!((found.length, found.limit), (248, 247));

    // The same folder, ignored by git: not gone into, not named.
    let ignored: HashSet<String> = [format!("{folder}/")].into_iter().collect();
    assert_eq!(
        trees::too_long_in_tree(tree, &ignored, &HashSet::new()),
        None
    );
    // An ignored file past 259 is not named either.
    let long_file = sized(tree, "src/", 'l', 270);
    write(tree, &long_file, "x\n");
    let mut both = ignored.clone();
    both.insert(long_file.clone());
    assert_eq!(trees::too_long_in_tree(tree, &both, &HashSet::new()), None);
    assert_eq!(
        trees::too_long_in_tree(tree, &ignored, &HashSet::new()).map(|found| found.name),
        Some(long_file)
    );

    // `.git` itself: never gone into.
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path();
    // 270, past 259 on every system. At 300, the one name `sized` makes
    // passes its bound (a Linux name holds 255 bytes) under a short
    // temporary folder such as the NUC's `/tmp/srb-run.*/.tmp*`.
    let in_git = sized(tree, ".git/", 'g', 270);
    write(tree, &in_git, "x\n");
    assert_eq!(trees::too_long_in_tree(tree, &none, &HashSet::new()), None);
    // A folder whose `.git` is a file that leads nowhere is no repository:
    // git goes into it (Mac 2.50 and the PC's 2.56, audit of pass 3, M1),
    // so the walk measures what it holds.
    write(tree, "vendor/lib/.git", "gitdir: elsewhere\n");
    let inside = sized(tree, "vendor/lib/", 'v', 270);
    write(tree, &inside, "x\n");
    assert_eq!(
        trees::too_long_in_tree(tree, &none, &HashSet::new()).map(|found| found.name),
        Some(inside)
    );
}

// --- MB: a failure that may pass keeps the row `creating`, on every system ---------------------

/// `git worktree add` fails for a lock another git holds on the branch: the
/// failure is git's own (`code_team_tree_failed`), the row stays `creating`
/// (never given up for what may pass), and once the lock is gone the next
/// ask makes the tree.
#[tokio::test]
async fn a_tree_git_failed_to_make_for_a_lock_keeps_its_row_and_is_made_once_it_is_gone() {
    if skip() {
        return;
    }
    let b = bench(&[card("alpha", &["src/a.rs"], 5.0)], 2).await;
    let task = card_ids(&b.pool, &b.mandate).await.remove(0);
    let branch = layout::branch_of(&task).unwrap();
    let lock = b
        .root
        .join(".git/refs/heads")
        .join(format!("{branch}.lock"));
    std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
    std::fs::write(&lock, "").unwrap();

    let error = trees::ensure(&b.pool, &b.data, &b.mandate, &task)
        .await
        .unwrap_err();
    assert_eq!(error.code, "code_team_tree_failed", "{error:?}");
    let row = rows::of_task(&b.pool, &task).await.unwrap().unwrap();
    assert_eq!(row.phase, Phase::Creating, "{row:?}");
    assert!(!row.path().exists(), "{row:?}");

    std::fs::remove_file(&lock).unwrap();
    let row = trees::ensure(&b.pool, &b.data, &b.mandate, &task)
        .await
        .unwrap_or_else(|error| panic!("{error:?}"));
    assert_eq!(row.phase, Phase::Ready, "{row:?}");
    assert!(row.path().join("src/a.rs").is_file());
}

// --- Under Windows, against the real git -------------------------------------------------------

#[cfg(windows)]
mod on_windows {
    use super::super::tests_support::{bench, card, card_ids, sh, skip, Bench};
    use super::super::{layout, rows, trees, Phase};
    use super::{sized, units, write};

    async fn one_card() -> (Bench, String) {
        let b = bench(&[card("alpha", &["src/a.rs"], 5.0)], 2).await;
        let task = card_ids(&b.pool, &b.mandate).await.remove(0);
        (b, task)
    }

    fn tip(b: &Bench, branch: &str) -> String {
        sh(&b.root, &["rev-parse", &format!("refs/heads/{branch}")])
    }

    /// M1: the builder leaves a folder of 262 characters (its file at 267)
    /// next to a change of `src/a.rs`. Git's status lists neither under the
    /// folder: the commit is refused by name, nothing is committed, both
    /// files stay. Once the folder is shorter, the whole work is committed;
    /// a long folder git ignores is no refusal.
    #[tokio::test]
    async fn a_folder_made_too_long_in_the_turn_is_refused_before_anything_is_committed() {
        if skip() {
            return;
        }
        let (b, task) = one_card().await;
        let t = trees::ensure(&b.pool, &b.data, &b.mandate, &task)
            .await
            .unwrap_or_else(|error| panic!("{error:?}"));
        let path = t.path();
        write(&path, "src/a.rs", "pub fn a() -> u32 { 10 }\n");
        let folder = sized(&path, "src/", 'q', 262);
        let file = format!("{folder}/x.rs");
        write(&path, &file, "pub fn x() {}\n");
        assert_eq!(units(&path.join(&file).to_string_lossy()), 267);

        let error = trees::commit_work(&b.data, &t, "the turn's work").unwrap_err();
        assert_eq!(error.code, trees::LONG_PATH, "{error:?}");
        assert!(
            error.message.contains("core.longpaths")
                && error.message.contains("Nothing was committed")
                && error.message.contains("Sub Rosa did not commit")
                && error.message.contains("262 > 247"),
            "{error:?}"
        );
        assert_eq!(tip(&b, &t.branch), t.base_commit);
        assert!(path.join(&file).is_file());
        assert_eq!(
            std::fs::read_to_string(path.join("src/a.rs")).unwrap(),
            "pub fn a() -> u32 { 10 }\n"
        );

        // Shorter: everything is committed, the change and the file.
        std::fs::rename(path.join(&folder), path.join("src/short")).unwrap();
        let commit = trees::commit_work(&b.data, &t, "the turn's work")
            .unwrap_or_else(|error| panic!("{error:?}"))
            .expect("a commit");
        let names = sh(&path, &["show", "--name-only", "--format=", &commit]);
        assert!(
            names.lines().any(|line| line == "src/a.rs")
                && names.lines().any(|line| line == "src/short/x.rs"),
            "{names}"
        );

        // A folder past 247 that git ignores: not a refusal.
        let ignored = sized(&path, "src/", 'i', 262);
        write(&path, &format!("{ignored}/y.rs"), "pub fn y() {}\n");
        write(&path, ".gitignore", "/src/iii*/\n");
        let commit = trees::commit_work(&b.data, &t, "the turn's work")
            .unwrap_or_else(|error| panic!("{error:?}"))
            .expect("a commit");
        let names = sh(&path, &["show", "--name-only", "--format=", &commit]);
        assert_eq!(names.trim(), ".gitignore", "{names}");
    }

    /// MA: the task's branch is already there, with a commit of its own
    /// holding a folder of 252 (`HEAD` is short, so the launch and the base
    /// pass). `-b` fails for the branch, the checkout of the branch for the
    /// path: the second message of git names it. The row is given up by
    /// name, no folder is left, and the branch keeps its commit.
    #[tokio::test]
    async fn a_branch_already_there_with_a_folder_too_long_is_refused_by_name_and_kept() {
        if skip() {
            return;
        }
        let (b, task) = one_card().await;
        let root = b.root.to_string_lossy().into_owned();
        let branch = layout::branch_of(&task).unwrap();
        let tree = layout::path_of(&b.root, &task).unwrap();
        sh(&b.root, &["checkout", "-q", "-b", &branch]);
        let folder = sized(&tree, "src/", 'd', 252);
        write(&b.root, &format!("{folder}/f"), "deep\n");
        sh(&b.root, &["add", "-A"]);
        sh(
            &b.root,
            &["commit", "-q", "-m", "a deep folder on the task's branch"],
        );
        let own = tip(&b, &branch);
        sh(&b.root, &["checkout", "-q", "main"]);
        assert!(!b.root.join(&folder).exists());
        assert!(trees::launch_refusal(2, &root, &[task.as_str()]).is_none());

        let error = trees::ensure(&b.pool, &b.data, &b.mandate, &task)
            .await
            .unwrap_err();
        assert_eq!(error.code, trees::LONG_PATH, "{error:?}");
        assert!(
            error.message.contains("Filename too long") && error.message.contains("core.longpaths"),
            "{error:?}"
        );
        let row = rows::of_task(&b.pool, &task).await.unwrap().unwrap();
        assert_eq!(row.phase, Phase::Discarded, "{row:?}");
        assert!(!row.path().exists(), "{row:?}");
        assert_eq!(tip(&b, &branch), own, "the branch's own commit is kept");

        let again = trees::ensure(&b.pool, &b.data, &b.mandate, &task)
            .await
            .unwrap_err();
        assert_eq!(again.message, error.message);
        assert_eq!(tip(&b, &branch), own);
    }

    /// B4 of the audit: a `creating` row whose tree git cannot make (a
    /// folder of 252 at the base) is given up, and the branch `-b` made for
    /// it, empty, is removed.
    #[tokio::test]
    async fn the_empty_branch_of_a_tree_given_up_is_removed() {
        if skip() {
            return;
        }
        let (b, task) = one_card().await;
        let root = b.root.to_string_lossy().into_owned();
        let tree = layout::path_of(&b.root, &task).unwrap();
        let folder = sized(&tree, "src/", 'd', 252);
        write(&b.root, &format!("{folder}/f"), "deep\n");
        sh(&b.root, &["add", "-A"]);
        sh(&b.root, &["commit", "-q", "-m", "a deep folder"]);
        let head = sh(&b.root, &["rev-parse", "HEAD"]);
        let main_ref = sh(&b.root, &["symbolic-ref", "HEAD"]);
        let rel = layout::rel_of(&task).unwrap();
        let branch = layout::branch_of(&task).unwrap();
        rows::insert_creating(
            &b.pool, &b.mandate, &task, &root, &rel, &branch, &head, &main_ref,
        )
        .await
        .unwrap();

        let error = trees::ensure(&b.pool, &b.data, &b.mandate, &task)
            .await
            .unwrap_err();
        assert_eq!(error.code, trees::LONG_PATH, "{error:?}");
        let row = rows::of_task(&b.pool, &task).await.unwrap().unwrap();
        assert_eq!(row.phase, Phase::Discarded, "{row:?}");
        assert_eq!(
            sh(&b.root, &["branch", "--list", &branch]),
            "",
            "the empty branch is removed"
        );
        assert_eq!(sh(&b.root, &["rev-parse", "HEAD"]), head);
    }
}
