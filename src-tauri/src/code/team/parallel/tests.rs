//! The trees, their merge, their cleanup and the watch, on real git
//! repositories and real folders (lot C7.7). The loop's own tests, with the
//! executor and a fake operator, are in `tests_loop.rs`.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::json;

#[cfg(unix)]
use super::clean;
use super::layout;
use super::merge::{self, Merged, Sent, CUTS, HOOKS};
use super::rows::{self, TreeRow};
use super::schedule::{admit, overlaps, would_cycle, Candidate, Wait};
use super::tests_support::{bench, card, card_ids, sh, skip, Bench};
use super::watch;
use super::{trees, Phase};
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
    // The same place: the working folder's check keeps the standard library's
    // spelling (verbatim under Windows), the loop the app's plain one.
    assert_eq!(crate::code::repo_git::plain_path(&granted.path), b.root);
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
    // The loop's own requirement never names a tree: its folder, through the
    // same check as any requirement (`validate_working_dir`), is the granted
    // one, whatever the spelling it was recorded in (plain under Windows).
    let snapshot = ledger::load(&b.pool, &b.mandate).await.unwrap();
    let required = crate::hermes_working_dir::validate_for_tests(
        &snapshot.row.tree,
        Some(&b.dir.path().join("home")),
        Some(&b.data),
    )
    .unwrap();
    assert_eq!(required.path.to_string_lossy(), live);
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
    assert!(trees::still_there(&again));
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
    #[cfg(unix)]
    {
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
    // Refused before anything was begun: no merge was written down.
    let tree = rows::of_task(&b.pool, &ids[1]).await.unwrap().unwrap();
    assert_eq!(
        tree.merge_from, "",
        "the base was compared before the merge began"
    );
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

fn watched(task: &str, folder: std::path::PathBuf, scope: &[&str], live: bool) -> watch::Watched {
    watch::Watched {
        task: task.to_string(),
        folder,
        scope: scope.iter().map(|s| (*s).to_string()).collect(),
        live,
        last_end: None,
    }
}

#[tokio::test]
async fn a_write_outside_the_tree_is_seen_wherever_it_lands() {
    if skip() {
        return;
    }
    let b = bench(&two_cards(), 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let (a, c) = (ensure(&b, &ids[0]).await, ensure(&b, &ids[1]).await);
    let scope_a = vec!["src/a.rs".to_string()];
    let others = vec![watched(&ids[1], c.path(), &["src/b.rs"], false)];
    let marks = watch::take(&b.data, &b.root, &a.path(), &others, "refs/heads/main").unwrap();
    let look = |marks: &watch::Marks, others: &[watch::Watched]| {
        watch::escapes(&b.data, &b.root, &a.path(), &scope_a, others, marks).unwrap()
    };
    // Its own tree, in its scope: not an escape.
    write(&a.path(), "src/a.rs", "pub fn a() -> u32 { 5 }\n");
    assert_eq!(look(&marks, &others).escapes, vec![]);
    // Its own tree, outside its scope: the scope's exit.
    write(&a.path(), "src/extra.rs", "pub fn x() {}\n");
    let seen = look(&marks, &others);
    assert!(
        seen.escapes
            .iter()
            .any(|e| e.place == "scope" && e.names == vec!["src/extra.rs".to_string()]),
        "{seen:?}"
    );
    std::fs::remove_file(a.path().join("src/extra.rs")).unwrap();
    // The person's folder, by a relative name that climbs out.
    write(
        &a.path(),
        "../../../src/a.rs",
        "pub fn a() -> u32 { 666 }\n",
    );
    let seen = look(&marks, &others);
    assert!(
        seen.escapes
            .iter()
            .any(|e| e.place == "main" && e.names == vec!["src/a.rs".to_string()]),
        "{seen:?}"
    );
    sh(&b.root, &["checkout", "--", "src/a.rs"]);
    // An absolute path in the folder.
    write(&b.root, "src/c.rs", "pub fn c() -> u32 { 30 }\n");
    let seen = look(&marks, &others);
    assert!(
        seen.escapes
            .iter()
            .any(|e| e.place == "main" && e.names == vec!["src/c.rs".to_string()]),
        "{seen:?}"
    );
    sh(&b.root, &["checkout", "--", "src/c.rs"]);
    // Another tree no turn of its card has open: any change.
    write(&c.path(), "src/b.rs", "pub fn b() -> u32 { 77 }\n");
    let seen = look(&marks, &others);
    assert!(
        seen.escapes
            .iter()
            .any(|e| e.place == ids[1] && e.names == vec!["src/b.rs".to_string()]),
        "{seen:?}"
    );
    // The same tree with a turn open: its own file is its own, a file
    // outside its scope is not.
    let live = vec![watched(&ids[1], c.path(), &["src/b.rs"], true)];
    assert_eq!(look(&marks, &live).escapes, vec![]);
    write(&c.path(), "src/stray.rs", "pub fn s() {}\n");
    let seen = look(&marks, &live);
    assert!(
        seen.escapes
            .iter()
            .any(|e| e.place == ids[1] && e.names == vec!["src/stray.rs".to_string()]),
        "{seen:?}"
    );
    // And a merge of the app's own is not one.
    std::fs::remove_file(c.path().join("src/stray.rs")).unwrap();
    sh(&c.path(), &["checkout", "--", "src/b.rs"]);
    let fresh = watch::take(&b.data, &b.root, &a.path(), &[], "refs/heads/main").unwrap();
    watch::note_merge(&b.root, BTreeSet::new());
    assert_eq!(
        watch::escapes(&b.data, &b.root, &a.path(), &scope_a, &[], &fresh)
            .unwrap()
            .escapes,
        vec![]
    );
}

/// What a tree's own last turn left is what it must still be when anything
/// looks again: a change made while no turn of its own was open is seen.
#[tokio::test]
async fn a_tree_that_changed_between_its_turns_is_seen_by_the_chain() {
    if skip() {
        return;
    }
    let b = bench(&two_cards(), 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let c = ensure(&b, &ids[1]).await;
    write(&c.path(), "src/b.rs", "pub fn b() -> u32 { 20 }\n");
    let end = watch::snapshot_of(&b.data, &c.path()).unwrap();
    assert!(watch::chain_gap(&b.data, &c.path(), &end)
        .unwrap()
        .is_empty());
    write(&c.path(), "src/b.rs", "pub fn b() -> u32 { 999 }\n");
    assert_eq!(
        watch::chain_gap(&b.data, &c.path(), &end).unwrap(),
        vec!["src/b.rs".to_string()]
    );
    // The chain beats what the other turn happened to see at its start: a
    // turn that began AFTER the change still reports it for the idle tree.
    let a = ensure(&b, &ids[0]).await;
    let mut idle = watched(&ids[1], c.path(), &["src/b.rs"], false);
    idle.last_end = Some(end);
    let marks = watch::take(
        &b.data,
        &b.root,
        &a.path(),
        &[idle.clone()],
        "refs/heads/main",
    )
    .unwrap();
    let seen = watch::escapes(
        &b.data,
        &b.root,
        &a.path(),
        &["src/a.rs".to_string()],
        &[idle],
        &marks,
    )
    .unwrap();
    assert!(
        seen.escapes
            .iter()
            .any(|e| e.place == ids[1] && e.names == vec!["src/b.rs".to_string()]),
        "{seen:?}"
    );
}

/// What of the git folder git reads to decide what to run or follow is
/// printed at the start and compared at the end; what the app's own git
/// makes is not a change.
#[tokio::test]
async fn the_git_folders_rules_are_printed_whole_and_compared_with_the_start() {
    if skip() {
        return;
    }
    let b = bench(&two_cards(), 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let a = ensure(&b, &ids[0]).await;
    let scope = vec!["src/a.rs".to_string()];
    let git = b.root.join(".git");
    let main = sh(&b.root, &["rev-parse", "HEAD"]);
    let look = |marks: &watch::Marks| {
        watch::escapes(&b.data, &b.root, &a.path(), &scope, &[], marks).unwrap()
    };
    let take = || watch::take(&b.data, &b.root, &a.path(), &[], "refs/heads/main").unwrap();
    let marks = take();
    // The app's own git: a second tree, a commit on a tree's branch.
    let second = ensure(&b, &ids[1]).await;
    write(&second.path(), "src/b.rs", "pub fn b() -> u32 { 2 }\n");
    trees::commit_work(&b.data, &second, "work").unwrap();
    assert_eq!(look(&marks).escapes, vec![], "the app's git is not a write");
    type Step = Box<dyn Fn()>;
    let cases: Vec<(&str, Step, Step)> = vec![
        (
            "config",
            Box::new({
                let g = git.clone();
                move || {
                    let mut c = std::fs::read_to_string(g.join("config")).unwrap();
                    c.push_str("[include]\n\tpath = /elsewhere\n");
                    std::fs::write(g.join("config"), c).unwrap();
                }
            }),
            Box::new({
                let g = git.clone();
                move || {
                    let c = std::fs::read_to_string(g.join("config"))
                        .unwrap()
                        .replace("[include]\n\tpath = /elsewhere\n", "");
                    std::fs::write(g.join("config"), c).unwrap();
                }
            }),
        ),
        (
            "info/exclude",
            Box::new({
                let g = git.clone();
                move || {
                    let mut c = std::fs::read_to_string(g.join("info/exclude")).unwrap();
                    c.push_str("/src/hidden.rs\n");
                    std::fs::write(g.join("info/exclude"), c).unwrap();
                }
            }),
            Box::new({
                let g = git.clone();
                move || {
                    let c = std::fs::read_to_string(g.join("info/exclude"))
                        .unwrap()
                        .replace("/src/hidden.rs\n", "");
                    std::fs::write(g.join("info/exclude"), c).unwrap();
                }
            }),
        ),
        (
            "info/attributes",
            Box::new({
                let g = git.clone();
                move || std::fs::write(g.join("info/attributes"), "* filter=x\n").unwrap()
            }),
            Box::new({
                let g = git.clone();
                move || std::fs::remove_file(g.join("info/attributes")).unwrap()
            }),
        ),
        (
            "hooks/pre-commit",
            Box::new({
                let g = git.clone();
                move || std::fs::write(g.join("hooks/pre-commit"), "#!/bin/sh\n").unwrap()
            }),
            Box::new({
                let g = git.clone();
                move || std::fs::remove_file(g.join("hooks/pre-commit")).unwrap()
            }),
        ),
        (
            "objects/info/alternates",
            Box::new({
                let g = git.clone();
                move || std::fs::write(g.join("objects/info/alternates"), "/elsewhere\n").unwrap()
            }),
            Box::new({
                let g = git.clone();
                move || std::fs::remove_file(g.join("objects/info/alternates")).unwrap()
            }),
        ),
        (
            "packed-refs",
            Box::new({
                let g = git.clone();
                let m = main.clone();
                move || {
                    std::fs::write(g.join("packed-refs"), format!("{m} refs/heads/other\n"))
                        .unwrap()
                }
            }),
            Box::new({
                let g = git.clone();
                move || std::fs::remove_file(g.join("packed-refs")).unwrap()
            }),
        ),
        (
            "refs/heads/rogue",
            Box::new({
                let g = git.clone();
                let m = main.clone();
                move || std::fs::write(g.join("refs/heads/rogue"), format!("{m}\n")).unwrap()
            }),
            Box::new({
                let g = git.clone();
                move || std::fs::remove_file(g.join("refs/heads/rogue")).unwrap()
            }),
        ),
        (
            "refs/heads/main",
            Box::new({
                let g = git.clone();
                move || {
                    std::fs::write(
                        g.join("refs/heads/main"),
                        "0000000000000000000000000000000000000001\n",
                    )
                    .unwrap()
                }
            }),
            Box::new({
                let g = git.clone();
                let m = main.clone();
                move || std::fs::write(g.join("refs/heads/main"), format!("{m}\n")).unwrap()
            }),
        ),
        (
            "worktrees config.worktree",
            Box::new({
                let g = git.clone();
                let id = ids[0].clone();
                move || {
                    std::fs::write(
                        g.join("worktrees").join(&id).join("config.worktree"),
                        "[core]\n\thooksPath = /x\n",
                    )
                    .unwrap()
                }
            }),
            Box::new({
                let g = git.clone();
                let id = ids[0].clone();
                move || {
                    std::fs::remove_file(g.join("worktrees").join(&id).join("config.worktree"))
                        .unwrap()
                }
            }),
        ),
        (
            "worktrees gitdir",
            Box::new({
                let g = git.clone();
                let id = ids[0].clone();
                move || {
                    std::fs::write(
                        g.join("worktrees").join(&id).join("gitdir"),
                        "/elsewhere/.git\n",
                    )
                    .unwrap()
                }
            }),
            Box::new({
                let g = git.clone();
                let id = ids[0].clone();
                let p = a.path();
                move || {
                    std::fs::write(
                        g.join("worktrees").join(&id).join("gitdir"),
                        format!("{}/.git\n", p.display()),
                    )
                    .unwrap()
                }
            }),
        ),
    ];
    for (what, make, undo) in &cases {
        let marks = take();
        make();
        let seen = look(&marks);
        assert!(
            seen.escapes.iter().any(|e| e.place == "git"),
            "{what}: {seen:?}"
        );
        // Named by the file itself, not by the repository's layout alone.
        if !what.starts_with("worktrees") {
            assert!(
                seen.escapes.iter().any(|e| e.place == "git"
                    && e.names.iter().any(|name| name == what
                        || (*what == "packed-refs" && name.starts_with("packed-refs:")))),
                "{what}: {seen:?}"
            );
        }
        undo();
    }
    // The exclusion list is the START's: a turn that hides its write by
    // rewriting `info/exclude` is flagged for the rewrite itself, and the
    // hidden file does not stand in for it.
    let marks = take();
    std::fs::write(git.join("info/exclude"), "/.subrosa/\n/src/hidden.rs\n").unwrap();
    write(&b.root, "src/hidden.rs", "pub fn h() {}\n");
    let seen = look(&marks);
    assert!(
        seen.escapes
            .iter()
            .any(|e| e.place == "git" && e.names.contains(&"info/exclude".to_string())),
        "{seen:?}"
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
    let marks = watch::take(&b.data, &b.root, &a.path(), &[], "refs/heads/main").unwrap();
    // The link was made by the builder; a write through it lands in the
    // folder, and the file system is what answers.
    write(&a.path(), "up/src/d.rs", "pub fn d() -> u32 { 444 }\n");
    let seen = watch::escapes(
        &b.data,
        &b.root,
        &a.path(),
        &["src/a.rs".to_string()],
        &[],
        &marks,
    )
    .unwrap();
    assert!(
        seen.escapes
            .iter()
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
    // Outside a scope: a file no entry of it names or holds.
    use super::schedule::outside;
    assert!(outside(&s(&["src/a.rs"]), "src/b.rs"));
    assert!(!outside(&s(&["src/a.rs"]), "src/a.rs"));
    assert!(!outside(&s(&["src/"]), "src/deep/b.rs"));
    assert!(outside(&s(&["src/ab.rs"]), "src/a.rs"));
    assert!(
        !outside(&s(&[]), "anything.rs"),
        "no scope: anything is inside"
    );
    assert!(
        !outside(&s(&["src/*.rs"]), "src/b.rs"),
        "a glob may touch anything"
    );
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

// --- The limits of the watch fail closed ----------------------------------------------

fn files(dir: &Path, count: usize) {
    std::fs::create_dir_all(dir).unwrap();
    for n in 0..count {
        std::fs::write(dir.join(format!("f{n}")), "x").unwrap();
    }
}

fn small_git(base: &Path) -> std::path::PathBuf {
    let git = base.join(".git");
    std::fs::create_dir_all(git.join("refs/heads")).unwrap();
    std::fs::write(git.join("config"), "[core]\n").unwrap();
    std::fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    git
}

/// A print that cannot be made whole is refused, never a shorter list taken
/// for the whole: too many files in one folder, too many over several, a
/// folder too deep, a folder that cannot be read.
#[test]
fn a_git_print_that_cannot_be_made_whole_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let git = small_git(dir.path());
    assert!(watch::git_print(&git).is_ok());
    // One folder past the cap.
    files(&git.join("refs/tags"), watch::MAX_PRINT + 1);
    let refused = watch::git_print(&git).unwrap_err();
    assert!(refused.contains("too many files"), "{refused}");
    std::fs::remove_dir_all(git.join("refs/tags")).unwrap();
    // Many folders, none of them past the cap, all of them past it.
    for folder in 0..101 {
        files(&git.join(format!("refs/tags/d{folder}")), 500);
    }
    let refused = watch::git_print(&git).unwrap_err();
    assert!(refused.contains("too many files"), "{refused}");
    std::fs::remove_dir_all(git.join("refs/tags")).unwrap();
    // A folder deeper than the limit, with the file at its bottom.
    let mut deep = git.join("refs/deep");
    for level in 0..=watch::MAX_DEPTH + 1 {
        deep = deep.join(format!("l{level}"));
    }
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::write(deep.join("hidden"), "x").unwrap();
    let refused = watch::git_print(&git).unwrap_err();
    assert!(refused.contains("too deep"), "{refused}");
    std::fs::remove_dir_all(git.join("refs/deep")).unwrap();
    assert!(watch::git_print(&git).is_ok());
}

/// What is the app's own is not counted against the cap and is not gone
/// into: a pile of the app's own logs next to a pile of the agent's files
/// is judged by the agent's alone.
#[test]
fn the_apps_own_entries_do_not_count_against_the_cap() {
    let dir = tempfile::tempdir().unwrap();
    let git = small_git(dir.path());
    files(&git.join("logs/refs"), 60_000);
    files(&git.join("refs/tags"), watch::MAX_PRINT - 100);
    assert!(
        watch::git_print(&git).is_ok(),
        "the app's own entries are not the agent's"
    );
    files(&git.join("refs/more"), 200);
    let refused = watch::git_print(&git).unwrap_err();
    assert!(refused.contains("too many files"), "{refused}");
    // The app's own folder is not gone into: nothing deeper than the limit
    // inside it is an error.
    std::fs::remove_dir_all(git.join("refs/more")).unwrap();
    let mut deep = git.join("logs/refs");
    for level in 0..=watch::MAX_DEPTH + 2 {
        deep = deep.join(format!("l{level}"));
    }
    std::fs::create_dir_all(&deep).unwrap();
    assert!(watch::git_print(&git).is_ok());
}

#[cfg(unix)]
#[test]
fn a_folder_that_cannot_be_read_is_a_failure_to_check_never_nothing() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let git = small_git(dir.path());
    files(&git.join("refs/tags"), 3);
    std::fs::set_permissions(
        git.join("refs/tags"),
        std::fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    let refused = watch::git_print(&git);
    let readable = std::fs::read_dir(git.join("refs/tags")).is_ok();
    std::fs::set_permissions(
        git.join("refs/tags"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    // A superuser reads it all the same, and there is nothing to refuse.
    if readable {
        return;
    }
    let why = refused.unwrap_err();
    assert!(why.contains("cannot be read"), "{why}");
}

/// What the snapshot of the person's folder could not record is not
/// compared, so a new one is a failure to check: here, a file over the size
/// the store keeps.
#[tokio::test]
async fn what_the_snapshot_cannot_record_is_a_failure_to_check() {
    if skip() {
        return;
    }
    let b = bench(&two_cards(), 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let a = ensure(&b, &ids[0]).await;
    let scope = vec!["src/a.rs".to_string()];
    let marks = watch::take(&b.data, &b.root, &a.path(), &[], "refs/heads/main").unwrap();
    std::fs::write(b.root.join("big.bin"), vec![7u8; 11 * 1024 * 1024]).unwrap();
    let seen = watch::escapes(&b.data, &b.root, &a.path(), &scope, &[], &marks).unwrap();
    assert!(
        seen.escapes.iter().any(|e| e.place == "limit"
            || (e.place == "main" && e.names.contains(&"big.bin".to_string()))),
        "{seen:?}"
    );
}

/// The person's hand between the check and the write: a path they change
/// after the merge was checked clean is refused by `read-tree` itself, and
/// what they wrote is theirs still.
#[tokio::test]
async fn a_path_changed_between_the_check_and_the_write_is_never_overwritten() {
    if skip() {
        return;
    }
    let b = bench(&two_cards(), 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let a = ensure(&b, &ids[0]).await;
    write(&a.path(), "src/a.rs", "pub fn a() -> u32 { 10 }\n");
    controlled(&b, &ids[0]).await;
    let root = b.root.clone();
    HOOKS.lock().unwrap().push((
        "merge_after_begin".into(),
        b.root.to_string_lossy().into_owned(),
        std::sync::Arc::new(move || {
            std::fs::write(root.join("src/a.rs"), "pub fn a() -> u32 { 4242 }\n").unwrap();
        }),
    ));
    let sent = merge::merge(&b.pool, &b.data, &b.mandate, &ids[0])
        .await
        .unwrap();
    HOOKS.lock().unwrap().clear();
    assert!(matches!(sent, Err(Sent::Dirty(_))), "{sent:?}");
    assert_eq!(
        std::fs::read_to_string(b.root.join("src/a.rs")).unwrap(),
        "pub fn a() -> u32 { 4242 }\n"
    );
    assert_eq!(head(&b.root), sh(&b.root, &["rev-parse", "main"]));
    assert_eq!(sh(&b.root, &["rev-list", "--count", "HEAD"]), "1");
    let row = rows::of_task(&b.pool, &ids[0]).await.unwrap().unwrap();
    assert_eq!(row.phase, Phase::Ready, "the merge was given back");
}
