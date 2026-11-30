//! The trees, their merge, their cleanup and the watch, on real git
//! repositories and real folders (lot C7.7). The loop's own tests, with the
//! executor and a fake operator, are in `tests_loop.rs`.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::json;

use super::layout;
use super::merge::{self, Merged, Sent, CUTS};
use super::rows::{self, TreeRow};
use super::schedule::{admit, overlaps, would_cycle, Candidate, Wait};
use super::tests_support::{bench, card, card_ids, sh, skip, Bench};
use super::watch;
use super::{clean, trees, Phase};
use crate::code::team::orchestrator::ledger::{self, Intent};
use crate::code::team::orchestrator::{Outcome, Phase as LoopPhase};

async fn ensure(b: &Bench, task: &str) -> TreeRow {
    trees::ensure(&b.pool, &b.data, &b.mandate, task)
        .await
        .unwrap()
}

/// What the control and the decision of a card leave behind when it is done.
async fn controlled(b: &Bench, task: &str) {
    ledger::note(
        &b.pool,
        &Intent {
            mandate_id: &b.mandate,
            task_id: task,
            phase: LoopPhase::Decision,
            attempt: 0,
            turn: 0,
            role: "app",
            tree: &b.root.to_string_lossy(),
            paid: false,
            wanted_usd: 0.0,
            floor_usd: 0.0,
            detail: json!({}),
        },
        Outcome::Done,
    )
    .await
    .unwrap();
    ledger::set_card_status(&b.pool, task, "done")
        .await
        .unwrap();
}

fn write(dir: &Path, name: &str, text: &str) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn head(root: &Path) -> String {
    sh(root, &["rev-parse", "HEAD"])
}

fn two_cards() -> Vec<crate::code::team::cards::NewCard> {
    vec![
        card("alpha", &["src/a.rs"], 5.0),
        card("bravo", &["src/b.rs"], 5.0),
    ]
}

// --- ADR-0014: one process, one granted folder ---------------------------------

/// A tree lives under the granted folder: the gate that validates a working
/// folder accepts both, the tree is covered by the grant, and the process
/// that serves the granted folder serves the requirement of the loop (its
/// folder, never the tree's), so nothing ever restarts. A tree that leaves
/// the folder through a link is not served.
#[tokio::test]
async fn a_tree_is_served_by_the_process_granted_its_folder() {
    if skip() {
        return;
    }
    let b = bench(&two_cards(), 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let tree = ensure(&b, &ids[0]).await;
    let granted = crate::hermes_working_dir::validate_for_tests(
        &b.root.to_string_lossy(),
        Some(&b.dir.path().join("home")),
        Some(&b.data),
    )
    .unwrap();
    let inner = crate::hermes_working_dir::validate_for_tests(
        &tree.path().to_string_lossy(),
        Some(&b.dir.path().join("home")),
        Some(&b.data),
    )
    .unwrap();
    assert_eq!(granted.path, b.root);
    assert!(inner.path.starts_with(&granted.path) && inner.path != granted.path);
    assert!(layout::served_by(&b.root, &tree.path()));
    assert!(
        !layout::served_by(&b.root, &b.root),
        "the folder is not a tree of itself"
    );
    // The loop asks of the process the folder it was granted: the serving
    // comparison of ADR-0014 holds, so no restart, no sibling session dies.
    let live = granted.path.to_string_lossy().into_owned();
    let required = Some(Some(granted.path.clone()));
    assert!(crate::hermes_working_dir::serves(Some(&live), &required));
    // What would restart it: another folder.
    let other = Some(Some(b.dir.path().join("elsewhere")));
    assert!(!crate::hermes_working_dir::serves(Some(&live), &other));
    // The loop's own requirement never names a tree.
    let snapshot = ledger::load(&b.pool, &b.mandate).await.unwrap();
    assert_eq!(snapshot.row.tree, live);
    // A parent made of a link out of the folder is not served.
    let outside = b.dir.path().join("outside");
    std::fs::create_dir_all(outside.join("task_x")).unwrap();
    std::fs::remove_dir_all(b.root.join(".subrosa")).ok();
    std::fs::create_dir_all(b.root.join(".subrosa")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, b.root.join(".subrosa/worktrees")).unwrap();
    #[cfg(unix)]
    assert!(!layout::served_by(
        &b.root,
        &b.root.join(".subrosa/worktrees/task_x")
    ));
}

#[test]
fn a_tree_is_named_from_an_id_the_app_made_and_nothing_else() {
    assert_eq!(
        layout::rel_of("task_0123abcd").as_deref(),
        Some(".subrosa/worktrees/task_0123abcd")
    );
    for bad in [
        "", "..", "a/b", "a\\b", "-x", ".git", "a b", "x\0", "task:1", "con",
    ] {
        assert!(layout::rel_of(bad).is_none(), "{bad:?}");
        assert!(layout::branch_of(bad).is_none(), "{bad:?}");
    }
    assert!(layout::rel_of(&"a".repeat(65)).is_none());
    let root = Path::new("/p");
    assert_eq!(
        layout::task_of(root, Path::new("/p/.subrosa/worktrees/task_1")).as_deref(),
        Some("task_1")
    );
    for not in [
        "/p/.subrosa/worktrees",
        "/p/.subrosa/worktrees/task_1/src",
        "/p/.subrosa/worktrees/../x",
        "/p/src/task_1",
        "/q/.subrosa/worktrees/task_1",
    ] {
        assert!(layout::task_of(root, Path::new(not)).is_none(), "{not}");
    }
}

#[test]
fn a_name_lands_inside_its_tree_or_elsewhere() {
    let tree = Path::new("/p/.subrosa/worktrees/task_1");
    assert!(layout::lands_inside(tree, "src/a.rs"));
    assert!(layout::lands_inside(
        tree,
        "/p/.subrosa/worktrees/task_1/src/a.rs"
    ));
    for out in [
        "../task_2/src/a.rs",
        "../../../src/a.rs",
        "/p/src/a.rs",
        "/etc/passwd",
        ".git/hooks/pre-commit",
        "src/../.git/config",
        "..",
        "",
        ".",
    ] {
        assert!(!layout::lands_inside(tree, out), "{out}");
    }
}

// --- A tree is a durable row ------------------------------------------------------

#[tokio::test]
async fn a_tree_is_made_under_the_folder_and_never_made_twice() {
    if skip() {
        return;
    }
    let b = bench(&two_cards(), 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let first = ensure(&b, &ids[0]).await;
    assert_eq!(first.phase, Phase::Ready);
    assert_eq!(
        first.path(),
        b.root.join(".subrosa/worktrees").join(&ids[0])
    );
    assert!(first.path().join(".git").exists());
    assert!(first.path().join("src/a.rs").is_file());
    let identity = first.identity().unwrap();
    // The builder's work in progress.
    write(&first.path(), "src/a.rs", "pub fn a() -> u32 { 11 }\n");
    write(&first.path(), "src/new.rs", "pub fn new() {}\n");
    // A restart finds the row and the folder, and touches neither.
    let again = ensure(&b, &ids[0]).await;
    assert_eq!(again.id, first.id);
    assert_eq!(
        std::fs::read_to_string(first.path().join("src/a.rs")).unwrap(),
        "pub fn a() -> u32 { 11 }\n"
    );
    assert!(first.path().join("src/new.rs").is_file());
    assert_eq!(trees::still_there(&again), true);
    assert_eq!(again.identity(), Some(identity));
    // The person's folder is untouched, and the trees are out of its status.
    assert_eq!(sh(&b.root, &["status", "--porcelain"]), "");
    let exclude = std::fs::read_to_string(b.root.join(".git/info/exclude")).unwrap();
    assert_eq!(exclude.lines().filter(|l| *l == "/.subrosa/").count(), 1);
    ensure(&b, &ids[1]).await;
    let exclude = std::fs::read_to_string(b.root.join(".git/info/exclude")).unwrap();
    assert_eq!(exclude.lines().filter(|l| *l == "/.subrosa/").count(), 1);
    assert_eq!(
        rows::of_mandate(&b.pool, &b.mandate).await.unwrap().len(),
        2
    );
}

#[tokio::test]
async fn a_cut_before_git_leaves_a_row_the_restart_makes_good() {
    if skip() {
        return;
    }
    let b = bench(&two_cards(), 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    // The row was written, git never ran.
    let head = head(&b.root);
    rows::move_head(&b.pool, &b.mandate, "refs/heads/main", "", &head)
        .await
        .unwrap();
    trees::ensure_parent(&b.root).unwrap();
    rows::insert_creating(
        &b.pool,
        &b.mandate,
        &ids[0],
        &b.root.to_string_lossy(),
        &layout::rel_of(&ids[0]).unwrap(),
        &layout::branch_of(&ids[0]).unwrap(),
        &head,
        "refs/heads/main",
    )
    .await
    .unwrap();
    let made = ensure(&b, &ids[0]).await;
    assert_eq!(made.phase, Phase::Ready);
    assert!(made.path().join("src/a.rs").is_file());
    // A cut AFTER git made the folder: the row says creating, the folder is
    // there with work in it. It is adopted, not made again.
    let second = rows::insert_creating(
        &b.pool,
        &b.mandate,
        &ids[1],
        &b.root.to_string_lossy(),
        &layout::rel_of(&ids[1]).unwrap(),
        &layout::branch_of(&ids[1]).unwrap(),
        &head,
        "refs/heads/main",
    )
    .await
    .unwrap();
    sh(
        &b.root,
        &[
            "worktree",
            "add",
            "-b",
            &second.branch,
            &second.path().to_string_lossy(),
            &head,
        ],
    );
    write(&second.path(), "src/b.rs", "pub fn b() -> u32 { 22 }\n");
    let adopted = ensure(&b, &ids[1]).await;
    assert_eq!(adopted.phase, Phase::Ready);
    assert_eq!(
        std::fs::read_to_string(adopted.path().join("src/b.rs")).unwrap(),
        "pub fn b() -> u32 { 22 }\n",
        "the work in the folder is kept"
    );
}

#[tokio::test]
async fn a_ready_tree_whose_folder_is_gone_is_never_made_again() {
    if skip() {
        return;
    }
    let b = bench(&two_cards(), 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let tree = ensure(&b, &ids[0]).await;
    std::fs::remove_dir_all(tree.path()).unwrap();
    let error = trees::ensure(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap_err();
    assert_eq!(error.code, "code_team_tree_lost");
    assert!(!tree.path().exists(), "nothing was made in its place");
    // The folder replaced by another one is not the one made either: the
    // made one is moved away and kept, so the new one cannot take its inode
    // (ext4 hands a freed inode out again at once).
    let second = ensure(&b, &ids[1]).await;
    std::fs::rename(second.path(), b.dir.path().join("moved-away")).unwrap();
    std::fs::create_dir_all(second.path()).unwrap();
    let error = trees::ensure(&b.pool, &b.data, &b.mandate, &ids[1])
        .await
        .unwrap_err();
    assert_eq!(error.code, "code_team_tree_lost");
}

#[tokio::test]
async fn a_tree_is_refused_where_the_branch_moved_or_is_none() {
    if skip() {
        return;
    }
    let b = bench(&two_cards(), 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    ensure(&b, &ids[0]).await;
    write(&b.root, "README.md", "# changed\n");
    sh(&b.root, &["commit", "-q", "-am", "the person moves on"]);
    let error = trees::ensure(&b.pool, &b.data, &b.mandate, &ids[1])
        .await
        .unwrap_err();
    assert_eq!(error.code, "code_team_base_moved");
    assert!(!b.root.join(".subrosa/worktrees").join(&ids[1]).exists());
    // A link where the trees' parent goes: nothing is made through it.
    let victim = b.dir.path().join("victim");
    std::fs::create_dir_all(&victim).unwrap();
    std::fs::remove_dir_all(b.root.join(".subrosa")).unwrap();
    std::fs::create_dir_all(b.root.join(".subrosa")).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&victim, b.root.join(".subrosa/worktrees")).unwrap();
        assert!(trees::ensure_parent(&b.root).is_err());
        assert_eq!(std::fs::read_dir(&victim).unwrap().count(), 0);
    }
}

// --- The merge ----------------------------------------------------------------------

#[tokio::test]
async fn trees_merge_one_after_the_other_after_their_control() {
    if skip() {
        return;
    }
    let b = bench(&two_cards(), 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let (a, c) = (ensure(&b, &ids[0]).await, ensure(&b, &ids[1]).await);
    write(&a.path(), "src/a.rs", "pub fn a() -> u32 { 10 }\n");
    write(&c.path(), "src/b.rs", "pub fn b() -> u32 { 20 }\n");
    write(&c.path(), "src/extra.rs", "pub fn extra() {}\n");
    // Before the control nothing is merged.
    let early = merge::merge(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap();
    assert_eq!(early, Err(Sent::NotControlled));
    assert_eq!(sh(&b.root, &["rev-list", "--count", "HEAD"]), "1");
    controlled(&b, &ids[0]).await;
    controlled(&b, &ids[1]).await;
    let one = merge::merge(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap();
    let Ok(Merged::Commit { names, .. }) = one else {
        panic!("{one:?}");
    };
    assert_eq!(names, BTreeSet::from(["src/a.rs".to_string()]));
    let two = merge::merge(&b.pool, &b.data, &b.mandate, &ids[1])
        .await
        .unwrap();
    assert!(matches!(two, Ok(Merged::Commit { .. })), "{two:?}");
    assert_eq!(
        std::fs::read_to_string(b.root.join("src/a.rs")).unwrap(),
        "pub fn a() -> u32 { 10 }\n"
    );
    assert_eq!(
        std::fs::read_to_string(b.root.join("src/b.rs")).unwrap(),
        "pub fn b() -> u32 { 20 }\n"
    );
    assert!(b.root.join("src/extra.rs").is_file());
    assert_eq!(sh(&b.root, &["status", "--porcelain"]), "");
    // Two merge commits, the branch and the loop agree.
    assert_eq!(sh(&b.root, &["rev-list", "--count", "HEAD"]), "5");
    let settings = rows::settings(&b.pool, &b.mandate).await.unwrap().unwrap();
    assert_eq!(settings.expected_head, head(&b.root));
    for task in &ids {
        assert_eq!(
            rows::of_task(&b.pool, task).await.unwrap().unwrap().phase,
            Phase::Merged
        );
    }
    // And the same tree is not merged again.
    assert_eq!(
        merge::merge(&b.pool, &b.data, &b.mandate, &ids[0])
            .await
            .unwrap(),
        Err(Sent::NotReady)
    );
}

/// A merge needs BOTH the card marked done and its decision line saying
/// done: a card marked by hand, or a decision whose card was not marked,
/// opens nothing.
#[tokio::test]
async fn a_card_marked_done_by_hand_or_a_decision_alone_opens_no_merge() {
    if skip() {
        return;
    }
    let b = bench(&two_cards(), 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let (a, c) = (ensure(&b, &ids[0]).await, ensure(&b, &ids[1]).await);
    write(&a.path(), "src/a.rs", "pub fn a() -> u32 { 10 }\n");
    write(&c.path(), "src/b.rs", "pub fn b() -> u32 { 20 }\n");
    ledger::set_card_status(&b.pool, &ids[0], "done")
        .await
        .unwrap();
    ledger::note(
        &b.pool,
        &Intent {
            mandate_id: &b.mandate,
            task_id: &ids[1],
            phase: LoopPhase::Decision,
            attempt: 0,
            turn: 0,
            role: "app",
            tree: &b.root.to_string_lossy(),
            paid: false,
            wanted_usd: 0.0,
            floor_usd: 0.0,
            detail: json!({}),
        },
        Outcome::Done,
    )
    .await
    .unwrap();
    for id in &ids {
        let sent = merge::merge(&b.pool, &b.data, &b.mandate, id)
            .await
            .unwrap();
        assert_eq!(sent, Err(Sent::NotControlled), "{id}");
    }
    assert_eq!(sh(&b.root, &["rev-list", "--count", "HEAD"]), "1");
    assert_eq!(sh(&b.root, &["status", "--porcelain"]), "");
    // A decision that said retry, however recent, is no done either.
    ledger::set_card_status(&b.pool, &ids[1], "done")
        .await
        .unwrap();
    assert!(matches!(
        merge::merge(&b.pool, &b.data, &b.mandate, &ids[1])
            .await
            .unwrap(),
        Ok(Merged::Commit { .. })
    ));
}

#[tokio::test]
async fn a_conflict_goes_back_to_the_pilot_and_writes_nothing_in_the_folder() {
    if skip() {
        return;
    }
    let cards = vec![
        card("one", &["src/types.rs"], 5.0),
        card("two", &["src/types.rs"], 5.0),
    ];
    let b = bench(&cards, 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let (a, c) = (ensure(&b, &ids[0]).await, ensure(&b, &ids[1]).await);
    let shape = |field: &str| {
        format!("pub struct Shared {{\n    pub one: {field},\n    pub two: u32,\n}}\n")
    };
    write(&a.path(), "src/types.rs", &shape("u64"));
    write(&c.path(), "src/types.rs", &shape("i32"));
    controlled(&b, &ids[0]).await;
    controlled(&b, &ids[1]).await;
    assert!(matches!(
        merge::merge(&b.pool, &b.data, &b.mandate, &ids[0])
            .await
            .unwrap(),
        Ok(Merged::Commit { .. })
    ));
    let before_head = head(&b.root);
    let before_file = std::fs::read(b.root.join("src/types.rs")).unwrap();
    let sent = merge::merge(&b.pool, &b.data, &b.mandate, &ids[1])
        .await
        .unwrap();
    assert_eq!(sent, Err(Sent::Conflict(vec!["src/types.rs".to_string()])));
    // Nothing was written in the person's folder.
    assert_eq!(head(&b.root), before_head);
    assert_eq!(
        std::fs::read(b.root.join("src/types.rs")).unwrap(),
        before_file
    );
    assert!(!String::from_utf8_lossy(&before_file).contains("<<<<<<<"));
    assert_eq!(sh(&b.root, &["status", "--porcelain"]), "");
    assert!(!b.root.join(".git/MERGE_HEAD").exists());
    let tree = rows::of_task(&b.pool, &ids[1]).await.unwrap().unwrap();
    assert_eq!(tree.phase, Phase::Ready, "the tree is kept for the pilot");
    assert_eq!(
        std::fs::read_to_string(tree.path().join("src/types.rs")).unwrap(),
        shape("i32")
    );
}

#[tokio::test]
async fn a_branch_the_person_moved_and_a_path_they_changed_send_the_merge_back() {
    if skip() {
        return;
    }
    let b = bench(&two_cards(), 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let (a, c) = (ensure(&b, &ids[0]).await, ensure(&b, &ids[1]).await);
    write(&a.path(), "src/a.rs", "pub fn a() -> u32 { 10 }\n");
    write(&c.path(), "src/b.rs", "pub fn b() -> u32 { 20 }\n");
    controlled(&b, &ids[0]).await;
    controlled(&b, &ids[1]).await;
    // A path of the person's, changed and not committed, where the merge writes.
    write(&b.root, "src/a.rs", "pub fn a() -> u32 { 999 }\n");
    let dirty = merge::merge(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap();
    assert!(
        matches!(dirty, Err(Sent::Dirty(ref names)) if names == &vec!["src/a.rs".to_string()]),
        "{dirty:?}"
    );
    assert_eq!(
        std::fs::read_to_string(b.root.join("src/a.rs")).unwrap(),
        "pub fn a() -> u32 { 999 }\n",
        "the person's change is untouched"
    );
    // The branch moved: the person committed.
    sh(&b.root, &["commit", "-q", "-am", "mine"]);
    let moved = merge::merge(&b.pool, &b.data, &b.mandate, &ids[1])
        .await
        .unwrap();
    assert_eq!(moved, Err(Sent::BaseMoved));
    assert!(!b
        .root
        .join("src/b.rs")
        .read_to_string_is("pub fn b() -> u32 { 20 }\n"));
    assert_eq!(head(&b.root), sh(&b.root, &["rev-parse", "main"]));
    assert_eq!(
        sh(&b.root, &["rev-list", "--count", "HEAD"]),
        "2",
        "the person's commit stands alone"
    );
}

trait ReadIs {
    fn read_to_string_is(&self, text: &str) -> bool;
}

impl ReadIs for std::path::PathBuf {
    fn read_to_string_is(&self, text: &str) -> bool {
        std::fs::read_to_string(self).is_ok_and(|read| read == text)
    }
}

#[tokio::test]
async fn two_merges_never_run_together_in_a_folder() {
    if skip() {
        return;
    }
    let b = bench(&two_cards(), 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let (a, c) = (ensure(&b, &ids[0]).await, ensure(&b, &ids[1]).await);
    write(&a.path(), "src/a.rs", "pub fn a() -> u32 { 10 }\n");
    write(&c.path(), "src/b.rs", "pub fn b() -> u32 { 20 }\n");
    controlled(&b, &ids[0]).await;
    controlled(&b, &ids[1]).await;
    // The database itself refuses a second merge in the folder.
    assert!(rows::begin_merge(&b.pool, &a.id, "h", "t", "c")
        .await
        .unwrap());
    let error = rows::begin_merge(&b.pool, &c.id, "h", "t", "c")
        .await
        .unwrap_err();
    assert_eq!(error.code, "code_team_merge_busy");
    // A merge begun and cut is the folder's one until a restart settles it.
    let busy = merge::merge(&b.pool, &b.data, &b.mandate, &ids[1])
        .await
        .unwrap();
    assert!(busy.is_err());
    rows::advance(&b.pool, &a.id, Phase::Merging, Phase::Ready, "undone")
        .await
        .unwrap();
    // Together, the two merges go one after the other and both land.
    let (one, two) = tokio::join!(
        merge::merge(&b.pool, &b.data, &b.mandate, &ids[0]),
        merge::merge(&b.pool, &b.data, &b.mandate, &ids[1])
    );
    assert!(matches!(one.unwrap(), Ok(Merged::Commit { .. })));
    assert!(matches!(two.unwrap(), Ok(Merged::Commit { .. })));
    assert_eq!(sh(&b.root, &["status", "--porcelain"]), "");
    assert_eq!(sh(&b.root, &["rev-list", "--count", "HEAD"]), "5");
    assert!(b
        .root
        .join("src/b.rs")
        .read_to_string_is("pub fn b() -> u32 { 20 }\n"));
    assert!(b
        .root
        .join("src/a.rs")
        .read_to_string_is("pub fn a() -> u32 { 10 }\n"));
}

/// A death at each point of a merge, and what a restart makes of it.
#[tokio::test]
async fn a_merge_cut_anywhere_is_finished_or_undone_by_the_restart() {
    if skip() {
        return;
    }
    for (point, expect) in [
        ("merge_after_begin", "undone"),
        ("merge_between_tree_and_ref", "merged"),
        ("merge_after_apply", "merged"),
    ] {
        let b = bench(&two_cards(), 2).await;
        let ids = card_ids(&b.pool, &b.mandate).await;
        let a = ensure(&b, &ids[0]).await;
        write(&a.path(), "src/a.rs", "pub fn a() -> u32 { 10 }\n");
        controlled(&b, &ids[0]).await;
        let root = b.root.to_string_lossy().into_owned();
        CUTS.lock().unwrap().push((point.to_string(), root.clone()));
        let (pool, data, mandate, task) = (
            b.pool.clone(),
            b.data.clone(),
            b.mandate.clone(),
            ids[0].clone(),
        );
        let cut =
            tokio::spawn(async move { merge::merge(&pool, &data, &mandate, &task).await }).await;
        CUTS.lock().unwrap().retain(|(_, folder)| *folder != root);
        assert!(
            cut.is_err() || cut.unwrap().is_err(),
            "{point}: the merge died there"
        );
        let row = rows::of_task(&b.pool, &ids[0]).await.unwrap().unwrap();
        assert_eq!(row.phase, Phase::Merging, "{point}: the row says so");
        let said = merge::recover(&b.pool, &b.data, &b.mandate).await.unwrap();
        assert_eq!(said.len(), 1, "{point}");
        let row = rows::of_task(&b.pool, &ids[0]).await.unwrap().unwrap();
        match expect {
            "merged" => {
                assert_eq!(row.phase, Phase::Merged, "{point}");
                assert_eq!(head(&b.root), row.merge_commit, "{point}");
                assert!(b
                    .root
                    .join("src/a.rs")
                    .read_to_string_is("pub fn a() -> u32 { 10 }\n"));
                assert_eq!(sh(&b.root, &["status", "--porcelain"]), "", "{point}");
            }
            _ => {
                assert_eq!(row.phase, Phase::Ready, "{point}");
                assert!(b
                    .root
                    .join("src/a.rs")
                    .read_to_string_is("pub fn a() -> u32 { 1 }\n"));
                // And the merge goes through when it is asked again.
                let again = merge::merge(&b.pool, &b.data, &b.mandate, &ids[0])
                    .await
                    .unwrap();
                assert!(matches!(again, Ok(Merged::Commit { .. })), "{again:?}");
            }
        }
    }
}

// --- The cleanup --------------------------------------------------------------------

#[cfg(unix)]
#[tokio::test]
async fn clearing_a_tree_follows_no_link_and_trusts_only_the_folder_it_made() {
    if skip() {
        return;
    }
    let b = bench(&two_cards(), 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let a = ensure(&b, &ids[0]).await;
    // What the agent could leave in a tree: a link to a folder of the
    // person's, one to a file, one up to the whole project.
    let victim = b.dir.path().join("victim");
    std::fs::create_dir_all(victim.join("deep")).unwrap();
    std::fs::write(victim.join("deep/key"), "secret").unwrap();
    std::os::unix::fs::symlink(&victim, a.path().join("to-victim")).unwrap();
    std::os::unix::fs::symlink(victim.join("deep/key"), a.path().join("to-key")).unwrap();
    std::os::unix::fs::symlink(&b.root, a.path().join("to-root")).unwrap();
    write(&a.path(), "src/new/deep/file.rs", "x");
    // A tree in progress is never cleared.
    let refused = clean::clear(&b.pool, &b.data, &a).await.unwrap_err();
    assert_eq!(refused.code, "code_team_clean_refused");
    assert!(a.path().is_dir());
    rows::advance(&b.pool, &a.id, Phase::Ready, Phase::Discarded, "given up")
        .await
        .unwrap();
    let a = rows::of_task(&b.pool, &ids[0]).await.unwrap().unwrap();
    let cleared = clean::clear(&b.pool, &b.data, &a).await.unwrap();
    assert!(cleared.whole, "{cleared:?}");
    assert!(!a.path().exists());
    assert_eq!(
        std::fs::read_to_string(victim.join("deep/key")).unwrap(),
        "secret"
    );
    assert!(b.root.join("src/a.rs").is_file());
    assert_eq!(
        rows::of_task(&b.pool, &ids[0])
            .await
            .unwrap()
            .unwrap()
            .phase,
        Phase::Cleaned
    );
    // The branch and git's memory of the tree are gone too.
    assert_eq!(sh(&b.root, &["branch", "--list", &a.branch]), "");
    assert!(!sh(&b.root, &["worktree", "list"]).contains(&ids[0]));
}

#[cfg(unix)]
#[tokio::test]
async fn a_folder_swapped_for_another_is_not_cleared() {
    if skip() {
        return;
    }
    let b = bench(&two_cards(), 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let a = ensure(&b, &ids[0]).await;
    rows::advance(&b.pool, &a.id, Phase::Ready, Phase::Discarded, "given up")
        .await
        .unwrap();
    let a = rows::of_task(&b.pool, &ids[0]).await.unwrap().unwrap();
    // The folder is moved away and another takes its name.
    let moved = b.dir.path().join("moved");
    std::fs::rename(a.path(), &moved).unwrap();
    std::fs::create_dir_all(a.path()).unwrap();
    std::fs::write(a.path().join("precious.txt"), "mine").unwrap();
    let cleared = clean::clear(&b.pool, &b.data, &a).await.unwrap();
    assert!(!cleared.whole);
    assert_eq!(
        std::fs::read_to_string(a.path().join("precious.txt")).unwrap(),
        "mine"
    );
    assert!(moved.join("src/a.rs").is_file());
    assert_eq!(
        rows::of_task(&b.pool, &ids[0])
            .await
            .unwrap()
            .unwrap()
            .phase,
        Phase::Discarded
    );
    // The `.subrosa/worktrees` parent itself replaced by a link: nothing
    // is removed through it.
    std::fs::remove_dir_all(a.path()).unwrap();
    let outside = b.dir.path().join("outside");
    std::fs::create_dir_all(outside.join(&ids[0])).unwrap();
    std::fs::write(outside.join(&ids[0]).join("keep"), "k").unwrap();
    std::fs::remove_dir_all(b.root.join(".subrosa/worktrees")).unwrap();
    std::os::unix::fs::symlink(&outside, b.root.join(".subrosa/worktrees")).unwrap();
    let _ = clean::clear(&b.pool, &b.data, &a).await;
    assert_eq!(
        std::fs::read_to_string(outside.join(&ids[0]).join("keep")).unwrap(),
        "k"
    );
}

// --- The watch ----------------------------------------------------------------------

#[tokio::test]
async fn a_write_outside_the_tree_is_seen_wherever_it_lands() {
    if skip() {
        return;
    }
    let b = bench(&two_cards(), 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let (a, c) = (ensure(&b, &ids[0]).await, ensure(&b, &ids[1]).await);
    let others = vec![(ids[1].clone(), c.path())];
    let marks = watch::take(&b.data, &b.root, &others).unwrap();
    // Its own tree: not an escape.
    write(&a.path(), "src/a.rs", "pub fn a() -> u32 { 5 }\n");
    assert_eq!(
        watch::escapes(&b.data, &b.root, &others, &marks).unwrap(),
        vec![]
    );
    // The person's folder, by a relative name that climbs out.
    write(
        &a.path(),
        "../../../src/a.rs",
        "pub fn a() -> u32 { 666 }\n",
    );
    let seen = watch::escapes(&b.data, &b.root, &others, &marks).unwrap();
    assert!(
        seen.iter()
            .any(|e| e.place == "main" && e.names == vec!["src/a.rs".to_string()]),
        "{seen:?}"
    );
    sh(&b.root, &["checkout", "--", "src/a.rs"]);
    // An absolute path in the folder.
    write(&b.root, "src/c.rs", "pub fn c() -> u32 { 30 }\n");
    let seen = watch::escapes(&b.data, &b.root, &others, &marks).unwrap();
    assert!(
        seen.iter()
            .any(|e| e.place == "main" && e.names == vec!["src/c.rs".to_string()]),
        "{seen:?}"
    );
    sh(&b.root, &["checkout", "--", "src/c.rs"]);
    // Another tree.
    write(&c.path(), "src/b.rs", "pub fn b() -> u32 { 77 }\n");
    let seen = watch::escapes(&b.data, &b.root, &others, &marks).unwrap();
    assert!(
        seen.iter()
            .any(|e| e.place == ids[1] && e.names == vec!["src/b.rs".to_string()]),
        "{seen:?}"
    );
    // The git folder's rules: a hook, and the configuration.
    let fresh = watch::take(&b.data, &b.root, &[]).unwrap();
    write(
        &b.root,
        ".git/hooks/post-commit",
        "#!/bin/sh\ntouch /tmp/x\n",
    );
    let seen = watch::escapes(&b.data, &b.root, &[], &fresh).unwrap();
    assert!(seen.iter().any(|e| e.place == "git"), "{seen:?}");
    // And a merge of the app's own is not one.
    std::fs::remove_file(b.root.join(".git/hooks/post-commit")).unwrap();
    let fresh = watch::take(&b.data, &b.root, &[]).unwrap();
    watch::note_merge(BTreeSet::new());
    assert_eq!(
        watch::escapes(&b.data, &b.root, &[], &fresh).unwrap(),
        vec![]
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_write_through_a_link_is_seen_where_it_lands() {
    if skip() {
        return;
    }
    let b = bench(&two_cards(), 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let a = ensure(&b, &ids[0]).await;
    std::os::unix::fs::symlink(&b.root, a.path().join("up")).unwrap();
    let marks = watch::take(&b.data, &b.root, &[]).unwrap();
    // The link was made by the builder; a write through it lands in the
    // folder, and the file system is what answers.
    write(&a.path(), "up/src/d.rs", "pub fn d() -> u32 { 444 }\n");
    let seen = watch::escapes(&b.data, &b.root, &[], &marks).unwrap();
    assert!(
        seen.iter()
            .any(|e| e.place == "main" && e.names == vec!["src/d.rs".to_string()]),
        "{seen:?}"
    );
}

// --- The schedule -------------------------------------------------------------------

fn cand(id: &str, scope: &[&str], after: Option<&str>) -> Candidate {
    Candidate {
        id: id.into(),
        scope: scope.iter().map(|s| (*s).to_string()).collect(),
        after: after.map(str::to_string),
    }
}

#[test]
fn scopes_that_may_touch_the_same_file_never_start_together() {
    let s = |names: &[&str]| names.iter().map(|n| (*n).to_string()).collect::<Vec<_>>();
    assert!(!overlaps(&s(&["src/a.rs"]), &s(&["src/b.rs"])));
    assert!(overlaps(&s(&["src/a.rs"]), &s(&["src/a.rs"])));
    assert!(overlaps(&s(&["src/"]), &s(&["src/a.rs"])));
    assert!(overlaps(&s(&["src/**"]), &s(&["src/deep/a.rs"])));
    assert!(!overlaps(&s(&["src/ab"]), &s(&["src/a"])));
    // What cannot be read as a plain place may touch anything.
    for odd in [
        vec![],
        s(&[""]),
        s(&["../x"]),
        s(&["/etc"]),
        s(&["src/*.rs"]),
        s(&[".git/config"]),
    ] {
        assert!(overlaps(&odd, &s(&["src/a.rs"])), "{odd:?}");
    }
    let waiting = vec![
        cand("a", &["src/a.rs"], None),
        cand("b", &["src/b.rs"], None),
        cand("t1", &["src/types.rs"], None),
        cand("t2", &["src/types.rs"], None),
        cand("c", &["src/c.rs"], None),
    ];
    let none = |_: &str| Wait::Over;
    assert_eq!(admit(&waiting, &[], 3, &none), vec!["a", "b", "t1"]);
    assert_eq!(admit(&waiting, &[], 8, &none), vec!["a", "b", "t1", "c"]);
    assert_eq!(
        admit(&waiting, &[cand("x", &["src/a.rs"], None)], 8, &none),
        vec!["b", "t1", "c"]
    );
    assert_eq!(admit(&waiting, &[], 1, &none), vec!["a"]);
    // The pilot's serialization.
    let serial = vec![cand("late", &["src/z.rs"], Some("a"))];
    assert!(admit(&serial, &[], 4, &|_: &str| Wait::Pending).is_empty());
    assert!(admit(&serial, &[], 4, &|_: &str| Wait::Never).is_empty());
    assert_eq!(admit(&serial, &[], 4, &|_: &str| Wait::Over), vec!["late"]);
    assert!(would_cycle(&[("a".into(), "b".into())], "b", "a"));
    assert!(!would_cycle(&[("a".into(), "b".into())], "c", "a"));
}
