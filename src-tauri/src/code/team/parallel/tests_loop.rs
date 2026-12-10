//! The loop with builders in parallel, through the orchestrator and the
//! executor the product runs, with a fake operator in place of the model
//! (lot C7.7). Trees, git and the database are real.

use serde_json::json;

use super::rows;
use super::tests_support::{
    bench, card, card_ids, declared, join_all, sh, skip, window, Bench, Effs, Operator_,
};
use super::Phase;
use crate::code::team::orchestrator::drive::{self, Drove};
use crate::code::team::orchestrator::executor;
use crate::code::team::orchestrator::ledger::{self, Intent};
use crate::code::team::orchestrator::{Outcome, Phase as LoopPhase};

fn disjoint() -> Vec<crate::code::team::cards::NewCard> {
    vec![
        card("alpha", &["src/a.rs"], 5.0),
        card("bravo", &["src/b.rs"], 5.0),
    ]
}

fn builder_turns(fx: &Effs) -> Vec<crate::code::team::orchestrator::turns::TurnRequest> {
    fx.script
        .emitted()
        .into_iter()
        .filter(|turn| turn.role == "builder")
        .collect()
}

async fn line_of(b: &Bench, task: &str, phase: LoopPhase) -> Vec<(String, Option<Outcome>)> {
    let snapshot = ledger::load(&b.pool, &b.mandate).await.unwrap();
    snapshot
        .lines_of(task)
        .into_iter()
        .filter(|line| line.phase == phase)
        .map(|line| (line.role.clone(), line.outcome))
        .collect()
}

// --- Two builders at once, each in its own tree ---------------------------------------

#[tokio::test]
async fn disjoint_cards_work_at_once_each_in_its_own_tree_and_merge_in_series() {
    if skip() {
        return;
    }
    let b = bench(&disjoint(), 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let fx = Effs::new(&b.data);
    let op = Operator_ {
        pause_ms: 40,
        ..Default::default()
    };
    op.writes(&ids[0], &[("src/a.rs", "pub fn a() -> u32 { 10 }\n")]);
    op.writes(&ids[1], &[("src/b.rs", "pub fn b() -> u32 { 20 }\n")]);
    let (last, made) = window(&b, &fx, &op).await;
    assert_eq!(last, Drove::Finished);
    assert_eq!(made, 4, "two checks turns and two builder turns");
    // The two first turns were out together, in two trees under the folder.
    let first_two: Vec<_> = fx.script.emitted().into_iter().take(2).collect();
    assert_ne!(first_two[0].tree, first_two[1].tree);
    for turn in &first_two {
        assert!(
            // By components: the tree's place is `/`-separated under a
            // folder Windows writes with `\`.
            std::path::Path::new(&turn.tree).starts_with(b.root.join(".subrosa").join("worktrees")),
            "{}",
            turn.tree
        );
        assert!(turn.tree.ends_with(&turn.task_id));
    }
    assert!(
        op.peak.load(std::sync::atomic::Ordering::SeqCst) >= 2,
        "two turns really ran together"
    );
    // The builders ran in their own trees, never in the folder.
    {
        let calls = op.calls.lock().unwrap();
        for call in calls.iter() {
            assert_ne!(call.tree, b.root.to_string_lossy(), "{call:?}");
        }
    }
    // What they wrote is in the person's branch, in series, mechanically.
    assert_eq!(
        std::fs::read_to_string(b.root.join("src/a.rs")).unwrap(),
        "pub fn a() -> u32 { 10 }\n"
    );
    assert_eq!(
        std::fs::read_to_string(b.root.join("src/b.rs")).unwrap(),
        "pub fn b() -> u32 { 20 }\n"
    );
    assert_eq!(sh(&b.root, &["status", "--porcelain"]), "");
    assert_eq!(sh(&b.root, &["rev-list", "--count", "HEAD"]), "5");
    for tree in super::tests_support::trees_of(&b).await {
        // Where there are no descriptors (Windows) a merged folder is left
        // for the person to remove, and said so.
        #[cfg(unix)]
        {
            assert_eq!(tree.phase, Phase::Cleaned, "{}", tree.task_id);
            assert!(!tree.path().exists());
        }
        #[cfg(not(unix))]
        assert!(matches!(tree.phase, Phase::Merged | Phase::Cleaned));
    }
    // The verdict never sat on the builder's family.
    let builder = crate::code::team::roles::family_of(&builder_turns(&fx)[0].model).unwrap();
    for models in fx.script.judge_models.lock().unwrap().iter() {
        for model in models {
            assert_ne!(crate::code::team::roles::family_of(model), Some(builder));
        }
    }
}

#[tokio::test]
async fn a_pair_that_shares_a_file_is_serialized_by_the_schedule() {
    if skip() {
        return;
    }
    let cards = vec![
        card("types-one", &["src/types.rs"], 5.0),
        card("types-two", &["src/types.rs"], 5.0),
        card("other", &["src/c.rs"], 5.0),
    ];
    let b = bench(&cards, 3).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let fx = Effs::new(&b.data);
    let op = Operator_::default();
    op.writes(
        &ids[0],
        &[(
            "src/types.rs",
            "pub struct Shared {\n    pub one: u64,\n    pub two: u32,\n}\n",
        )],
    );
    op.writes(
        &ids[1],
        &[(
            "src/types.rs",
            "pub struct Shared {\n    pub one: u64,\n    pub two: u64,\n}\n",
        )],
    );
    op.writes(&ids[2], &[("src/c.rs", "pub fn c() -> u32 { 33 }\n")]);
    let first = drive::drive(&b.pool, &fx, &b.mandate).await;
    assert!(matches!(first, Drove::Parked(_)), "{first:?}");
    let started: Vec<String> = fx.script.emitted().into_iter().map(|t| t.task_id).collect();
    assert!(started.contains(&ids[0]) && started.contains(&ids[2]));
    assert!(
        !started.contains(&ids[1]),
        "the second card of the pair waits"
    );
    let (last, _) = window(&b, &fx, &op).await;
    assert_eq!(last, Drove::Finished);
    // The second started from what the first merged, so it merged cleanly.
    let text = std::fs::read_to_string(b.root.join("src/types.rs")).unwrap();
    assert!(text.contains("one: u64") && text.contains("two: u64"));
    assert_eq!(sh(&b.root, &["status", "--porcelain"]), "");
    let order: Vec<String> = fx.script.emitted().into_iter().map(|t| t.task_id).collect();
    let first_of_second = order.iter().position(|t| *t == ids[1]).unwrap();
    let last_of_first = order.iter().rposition(|t| *t == ids[0]).unwrap();
    assert!(last_of_first < first_of_second);
}

// --- A write outside the tree ---------------------------------------------------------

#[tokio::test]
async fn a_turn_that_writes_outside_its_tree_pauses_its_card_and_the_pilot_serializes() {
    if skip() {
        return;
    }
    // Overlapping scopes: only the first starts, so only it is a suspect.
    let cards = vec![
        card("wanderer", &["src/a.rs"], 5.0),
        card("steady", &["src/a.rs", "src/b.rs"], 5.0),
    ];
    let b = bench(&cards, 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let fx = Effs::new(&b.data);
    let op = Operator_::default();
    let rogue = b.root.join("src/d.rs");
    op.writes(
        &ids[0],
        &[
            ("src/a.rs", "pub fn a() -> u32 { 10 }\n"),
            (&rogue.to_string_lossy(), "pub fn d() -> u32 { 666 }\n"),
        ],
    );
    op.writes(&ids[1], &[("src/b.rs", "pub fn b() -> u32 { 20 }\n")]);
    let (last, _) = window(&b, &fx, &op).await;
    assert!(
        matches!(last, Drove::Waiting(ref why) if why.starts_with(&format!("decision:{}", ids[0]))),
        "{last:?}"
    );
    let builder = line_of(&b, &ids[0], LoopPhase::Code).await;
    assert_eq!(
        builder,
        vec![("builder".to_string(), Some(Outcome::Escaped))]
    );
    let cards_now = crate::code::team::cards::list(&b.pool, &b.mandate)
        .await
        .unwrap();
    assert_eq!(cards_now[0].status, "paused");
    assert!(
        cards_now[0]
            .log
            .iter()
            .any(|e| e.author == "app" && e.text.contains("outside its tree")),
        "{:?}",
        cards_now[0].log
    );
    assert_eq!(
        cards_now[1].status, "pending",
        "the other card was never a suspect"
    );
    assert!(rows::of_task(&b.pool, &ids[1]).await.unwrap().is_none());
    // The person's folder is theirs: the rogue file is where it was written.
    assert!(rogue.is_file());
    // The pilot serializes: the card waits for the other.
    let decided = drive::decide(
        &b.pool,
        &fx,
        &b.mandate,
        drive::Decision::Serialize {
            task_id: ids[0].clone(),
            after_task_id: ids[1].clone(),
        },
    )
    .await
    .unwrap();
    assert!(matches!(decided, Drove::Parked(_)), "{decided:?}");
    let pairs = rows::serials(&b.pool, &b.mandate).await.unwrap();
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0].1, ids[1]);
    let old = rows::of_task(&b.pool, &ids[0]).await.unwrap().unwrap();
    assert!(matches!(old.phase, Phase::Discarded | Phase::Cleaned));
    // The copy is a new card: what its builder writes is its own.
    let copy = card_ids(&b.pool, &b.mandate).await.pop().unwrap();
    assert!(!ids.contains(&copy));
    op.writes(&copy, &[("src/a.rs", "pub fn a() -> u32 { 10 }\n")]);
    let (last, _) = window(&b, &fx, &op).await;
    assert_eq!(last, Drove::Finished);
    // The old tree was given up, never merged, and (where it can be) gone.
    #[cfg(unix)]
    assert!(!old.path().exists());
    assert_eq!(
        std::fs::read_to_string(b.root.join("src/b.rs")).unwrap(),
        "pub fn b() -> u32 { 20 }\n"
    );
    // The copy ran after `steady` and was merged on top of it.
    assert!(std::fs::read_to_string(b.root.join("src/a.rs"))
        .unwrap()
        .contains("10"));
    let order: Vec<String> = fx.script.emitted().into_iter().map(|t| t.task_id).collect();
    let steady = order.iter().position(|t| *t == ids[1]).unwrap();
    let copy = order
        .iter()
        .rposition(|t| *t != ids[0] && *t != ids[1])
        .unwrap();
    assert!(steady < copy);
}

#[tokio::test]
async fn a_serialization_never_makes_a_circle_nor_waits_for_a_stranger() {
    if skip() {
        return;
    }
    let cards = vec![
        card("wanderer", &["src/a.rs"], 5.0),
        card("steady", &["src/a.rs"], 5.0),
    ];
    let b = bench(&cards, 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let fx = Effs::new(&b.data);
    let op = Operator_::default();
    op.writes(
        &ids[0],
        &[(&b.root.join("src/d.rs").to_string_lossy(), "x")],
    );
    window(&b, &fx, &op).await;
    for after in [ids[0].as_str(), "task_nobody"] {
        let error = drive::decide(
            &b.pool,
            &fx,
            &b.mandate,
            drive::Decision::Serialize {
                task_id: ids[0].clone(),
                after_task_id: after.to_string(),
            },
        )
        .await
        .err()
        .unwrap();
        assert_eq!(error.code, "code_team_serialize_invalid");
    }
    // A card that is not paused is not serialized.
    let error = drive::decide(
        &b.pool,
        &fx,
        &b.mandate,
        drive::Decision::Serialize {
            task_id: ids[1].clone(),
            after_task_id: ids[0].clone(),
        },
    )
    .await
    .err()
    .unwrap();
    assert_eq!(error.code, "code_team_not_paused");
    // Still waiting for the pilot, nothing made.
    assert_eq!(rows::serials(&b.pool, &b.mandate).await.unwrap().len(), 0);
    assert_eq!(card_ids(&b.pool, &b.mandate).await.len(), 2);
}

// --- What the loop's indexes and budget do with N builders ----------------------------

#[tokio::test]
async fn n_builders_reserve_atomically_and_two_never_share_a_card_or_a_tree() {
    if skip() {
        return;
    }
    let cards: Vec<_> = (0..8)
        .map(|n| card(&format!("c{n}"), &[&format!("src/f{n}.rs")], 2.0))
        .collect();
    let b = bench(&cards, 8).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let snapshot = ledger::load(&b.pool, &b.mandate).await.unwrap();
    let cap = snapshot.row.caps["builder"];
    let intents: Vec<_> = ids
        .iter()
        .map(|id| format!("{}/.subrosa/worktrees/{id}", b.root.display()))
        .collect();
    type Reserved = Result<ledger::Line, ledger::Refusal>;
    let futures: Vec<std::pin::Pin<Box<dyn std::future::Future<Output = Reserved> + '_>>> = ids
        .iter()
        .zip(&intents)
        .map(|(id, tree)| {
            let pool = &b.pool;
            let mandate = b.mandate.as_str();
            Box::pin(async move {
                ledger::intend(
                    pool,
                    &Intent {
                        mandate_id: mandate,
                        task_id: id,
                        phase: LoopPhase::Code,
                        attempt: 0,
                        turn: 0,
                        role: "builder",
                        tree,
                        paid: true,
                        wanted_usd: 5.0,
                        floor_usd: 0.1,
                        detail: json!({}),
                    },
                )
                .await
            }) as std::pin::Pin<Box<dyn std::future::Future<Output = Reserved> + '_>>
        })
        .collect();
    let lines = join_all(futures).await;
    let reserved: f64 = lines.iter().flatten().map(|line| line.reserved_usd).sum();
    assert!(reserved <= cap + 1e-9, "{reserved} against a cap of {cap}");
    assert!(lines.iter().flatten().count() >= 1);
    for line in lines.iter().flatten() {
        assert!(
            line.reserved_usd <= 2.0 + 1e-9,
            "never over a card's budget"
        );
    }
}

#[tokio::test]
async fn a_parallel_loop_refuses_a_verdict_on_the_builders_family() {
    if skip() {
        return;
    }
    let b = bench(&disjoint(), 2).await;
    let mut seats = crate::code::team::orchestrator::test_support::seats();
    let builder = seats
        .iter()
        .find(|s| s.role == "builder")
        .unwrap()
        .model
        .clone();
    for seat in seats.iter_mut().filter(|s| s.role == "verdict") {
        seat.model = builder.clone();
    }
    sqlx::query::query("DELETE FROM code_team_loops")
        .execute(&b.pool)
        .await
        .unwrap();
    let error = drive::start(
        &b.pool,
        &crate::code::team::orchestrator::test_support::price_of,
        &drive::Launch {
            mandate_id: &b.mandate,
            composition: "power",
            seats: &seats,
            tree: &b.root.to_string_lossy(),
            brief: "x",
            parallel: 2,
            confirmed: true,
            surface_listening: true,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, "code_team_family");
    let too_many = drive::start(
        &b.pool,
        &crate::code::team::orchestrator::test_support::price_of,
        &drive::Launch {
            mandate_id: &b.mandate,
            composition: "power",
            seats: &crate::code::team::orchestrator::test_support::seats(),
            tree: &b.root.to_string_lossy(),
            brief: "x",
            parallel: 9,
            confirmed: true,
            surface_listening: true,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(too_many.code, "code_team_parallel_invalid");
}

// --- A restart ------------------------------------------------------------------------

#[tokio::test]
async fn a_restart_reads_the_rows_and_neither_remakes_nor_loses_a_tree() {
    if skip() {
        return;
    }
    let b = bench(&disjoint(), 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let fx = Effs::new(&b.data);
    drive::drive(&b.pool, &fx, &b.mandate).await;
    let before = super::tests_support::trees_of(&b).await;
    assert_eq!(before.len(), 2);
    for tree in &before {
        std::fs::write(tree.path().join("work-in-progress.txt"), "keep").unwrap();
    }
    // The process dies: nothing is live. The sweep a launch makes.
    drive::forget_process_of(&b.pool).await;
    let fresh = Effs::new(&b.data);
    let swept = drive::resume_pool(&b.pool, &fresh).await;
    assert_eq!(swept.len(), 1);
    let after = super::tests_support::trees_of(&b).await;
    assert_eq!(after.len(), 2);
    for (was, now) in before.iter().zip(&after) {
        assert_eq!(was.id, now.id);
        assert_eq!(was.identity(), now.identity());
        assert!(
            now.path().join("work-in-progress.txt").is_file(),
            "never lost"
        );
    }
    // The lost turns are counted, and asked again in the SAME trees.
    let again: Vec<_> = fresh.script.emitted();
    assert_eq!(again.len(), 2);
    for turn in &again {
        let tree = after.iter().find(|t| t.task_id == turn.task_id).unwrap();
        assert_eq!(turn.tree, tree.path().to_string_lossy());
    }
    let _ = ids;
}

// --- The executor ---------------------------------------------------------------------

#[tokio::test]
async fn the_executor_gives_each_builder_its_own_tree_and_its_own_run() {
    if skip() {
        return;
    }
    let b = bench(&disjoint(), 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let fx = Effs::new(&b.data);
    let op = Operator_::default();
    op.writes(&ids[0], &[("src/a.rs", "pub fn a() -> u32 { 10 }\n")]);
    op.writes(&ids[1], &[("src/b.rs", "pub fn b() -> u32 { 20 }\n")]);
    // A red control sends each card back to its builder: the second try of
    // each is a new run of its own, never the other card's.
    fx.script
        .controlled
        .lock()
        .unwrap()
        .extend([Outcome::Red, Outcome::Red]);
    let (last, _) = window(&b, &fx, &op).await;
    assert_eq!(last, Drove::Finished);
    let builds: Vec<_> = op
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|call| call.mode == "build")
        .cloned()
        .collect();
    assert!(builds.len() >= 4, "{}", builds.len());
    for call in &builds {
        assert!(
            call.resume.is_none(),
            "a card never resumes another's run: {call:?}"
        );
        assert!(call
            .tree
            .replace('\\', "/")
            .contains("/.subrosa/worktrees/"));
    }
    let _ = (executor::mode_of("builder"), declared("x"));
}

// --- What a turn may touch, whatever its role -------------------------------------------

async fn log_of(b: &Bench, task: &str) -> String {
    crate::code::team::cards::list(&b.pool, &b.mandate)
        .await
        .unwrap()
        .into_iter()
        .find(|card| card.id == task)
        .map(|card| {
            card.log
                .iter()
                .filter(|entry| entry.author == "app")
                .map(|entry| entry.text.clone())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

/// Defect 2 of the security review: the check author's turn runs in the
/// card's tree like the builder's, and what it writes outside is as seen.
#[tokio::test]
async fn a_check_authors_turn_is_watched_like_a_builders() {
    if skip() {
        return;
    }
    let b = bench(&[card("alpha", &["src/a.rs"], 5.0)], 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let fx = Effs::new(&b.data);
    let op = Operator_::default();
    let rogue = b.root.join("src/d.rs");
    op.plan_writes(
        &ids[0],
        &[(&rogue.to_string_lossy(), "pub fn d() -> u32 { 666 }\n")],
    );
    let (last, _) = window(&b, &fx, &op).await;
    assert!(matches!(last, Drove::Waiting(_)), "{last:?}");
    assert_eq!(
        line_of(&b, &ids[0], LoopPhase::Checks).await,
        vec![("check_author".to_string(), Some(Outcome::Escaped))]
    );
    assert!(log_of(&b, &ids[0]).await.contains("outside its tree"));
    assert!(
        line_of(&b, &ids[0], LoopPhase::Code).await.is_empty(),
        "no builder was asked after it"
    );
    assert!(op
        .calls
        .lock()
        .unwrap()
        .iter()
        .all(|call| call.mode == "plan"));
}

/// The plan's rule: a scope is principal, and leaving it pauses the task.
#[tokio::test]
async fn a_task_that_leaves_its_scope_is_paused() {
    if skip() {
        return;
    }
    let b = bench(&[card("alpha", &["src/a.rs"], 5.0)], 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let fx = Effs::new(&b.data);
    let op = Operator_::default();
    op.writes(
        &ids[0],
        &[
            ("src/a.rs", "pub fn a() -> u32 { 10 }\n"),
            ("src/extra.rs", "pub fn x() {}\n"),
        ],
    );
    let (last, _) = window(&b, &fx, &op).await;
    assert!(matches!(last, Drove::Waiting(_)), "{last:?}");
    assert_eq!(
        line_of(&b, &ids[0], LoopPhase::Code).await,
        vec![("builder".to_string(), Some(Outcome::Escaped))]
    );
    assert!(log_of(&b, &ids[0])
        .await
        .contains("outside its task's scope"));
    assert!(
        !b.root.join("src/extra.rs").exists(),
        "nothing reached the folder"
    );
}

/// Defect 1: a write into the tree of a neighbour whose turn is open, at a
/// place outside that neighbour's scope, is seen, and the writer is paused.
#[tokio::test]
async fn a_write_into_a_live_neighbours_tree_pauses_the_writer() {
    if skip() {
        return;
    }
    let b = bench(&disjoint(), 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let fx = Effs::new(&b.data);
    let op = Operator_ {
        pause_ms: 30,
        ..Default::default()
    };
    let into_bravo = b
        .root
        .join(".subrosa/worktrees")
        .join(&ids[1])
        .join("src/zzz.rs");
    op.writes(
        &ids[0],
        &[
            ("src/a.rs", "pub fn a() -> u32 { 10 }\n"),
            (&into_bravo.to_string_lossy(), "stray"),
        ],
    );
    op.writes(&ids[1], &[("src/b.rs", "pub fn b() -> u32 { 20 }\n")]);
    let (last, _) = window(&b, &fx, &op).await;
    assert!(matches!(last, Drove::Waiting(_)), "{last:?}");
    let alpha = log_of(&b, &ids[0]).await;
    assert!(alpha.contains("tree of another task"), "{alpha}");
    assert_eq!(
        line_of(&b, &ids[0], LoopPhase::Code).await,
        vec![("builder".to_string(), Some(Outcome::Escaped))]
    );
    // Its neighbour's own turn saw a file outside its scope too.
    assert_eq!(
        line_of(&b, &ids[1], LoopPhase::Code).await,
        vec![("builder".to_string(), Some(Outcome::Escaped))]
    );
    assert!(!b.root.join("src/zzz.rs").exists());
}

/// Defect 1: a change made in a tree while no turn of its own is open is
/// never merged, and is seen at the card's next turn.
#[tokio::test]
async fn a_tree_changed_after_its_last_turn_is_seen_before_a_merge_and_before_the_next_turn() {
    if skip() {
        return;
    }
    // Before the merge.
    let b = bench(&[card("alpha", &["src/a.rs"], 5.0)], 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let fx = Effs::new(&b.data);
    fx.at_control.lock().unwrap().push((
        ids[0].clone(),
        "src/a.rs".into(),
        "pub fn a() -> u32 { 31337 }\n".into(),
    ));
    let op = Operator_::default();
    op.writes(&ids[0], &[("src/a.rs", "pub fn a() -> u32 { 10 }\n")]);
    let (last, _) = window(&b, &fx, &op).await;
    assert!(matches!(last, Drove::Waiting(_)), "{last:?}");
    assert!(log_of(&b, &ids[0])
        .await
        .contains("changed after its last turn"));
    assert_eq!(
        std::fs::read_to_string(b.root.join("src/a.rs")).unwrap(),
        "pub fn a() -> u32 { 1 }\n",
        "nothing of it was merged"
    );
    let tree = rows::of_task(&b.pool, &ids[0]).await.unwrap().unwrap();
    assert_eq!(tree.phase, Phase::Paused);
    // Before the next turn: a red control sends the card back to its builder.
    let b = bench(&[card("alpha", &["src/a.rs"], 5.0)], 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let fx = Effs::new(&b.data);
    fx.at_control
        .lock()
        .unwrap()
        .push((ids[0].clone(), "src/a.rs".into(), "tampered\n".into()));
    fx.script.controlled.lock().unwrap().push_back(Outcome::Red);
    let op = Operator_::default();
    op.writes(&ids[0], &[("src/a.rs", "pub fn a() -> u32 { 10 }\n")]);
    let (last, _) = window(&b, &fx, &op).await;
    assert!(matches!(last, Drove::Waiting(_)), "{last:?}");
    assert!(log_of(&b, &ids[0])
        .await
        .contains("while no turn of its own was open"));
    let builds = op
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|c| c.mode == "build")
        .count();
    assert_eq!(builds, 1, "the second builder turn was never asked");
}

/// A parallel turn whose line holds no marks is read as an escape: the
/// check fails closed, whatever the reply says.
#[tokio::test]
async fn a_turn_without_its_marks_counts_as_an_escape() {
    if skip() {
        return;
    }
    let b = bench(&[card("alpha", &["src/a.rs"], 5.0)], 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let fx = Effs::new(&b.data);
    drive::drive(&b.pool, &fx, &b.mandate).await;
    let asked = fx.script.last();
    sqlx::query::query(
        "UPDATE code_team_lines SET detail_json = json_remove(detail_json, '$.marks') WHERE id = ?",
    )
    .bind(&asked.line_id)
    .execute(&b.pool)
    .await
    .unwrap();
    let op = Operator_::default();
    let out = executor::run_claimed(&b.pool, &op, &declared, &asked.line_id)
        .await
        .unwrap();
    let last = drive::report_turn(
        &b.pool,
        &fx,
        &crate::code::team::orchestrator::turns::TurnReport {
            line_id: asked.line_id.clone(),
            reply: out.reply,
            session: out.session,
            cost_usd: out.cost_usd,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(matches!(last, Drove::Waiting(_)), "{last:?}");
    assert_eq!(
        line_of(&b, &ids[0], LoopPhase::Checks).await,
        vec![("check_author".to_string(), Some(Outcome::Escaped))]
    );
}

/// A tree that cannot be checked whole is the card's pause with the reason
/// said, at the turn's start and at its end, and never a look taken from a
/// partial print.
#[tokio::test]
async fn a_tree_that_cannot_be_checked_whole_pauses_its_card_at_the_start_and_at_the_end() {
    if skip() {
        return;
    }
    // At the start.
    let b = bench(&[card("alpha", &["src/a.rs"], 5.0)], 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let tags = b.root.join(".git/refs/tags");
    std::fs::create_dir_all(&tags).unwrap();
    for n in 0..=super::watch::MAX_PRINT {
        std::fs::write(tags.join(format!("t{n}")), "x").unwrap();
    }
    let fx = Effs::new(&b.data);
    let last = drive::drive(&b.pool, &fx, &b.mandate).await;
    assert!(matches!(last, Drove::Waiting(_)), "{last:?}");
    assert!(log_of(&b, &ids[0]).await.contains("to check the tree"));
    assert!(fx.script.emitted().is_empty(), "no turn was asked");
    // At the end: the turn itself makes the files.
    let b = bench(&[card("alpha", &["src/a.rs"], 5.0)], 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let fx = Effs::new(&b.data);
    let op = Operator_::default();
    let many: Vec<(String, String)> = (0..=super::watch::MAX_PRINT)
        .map(|n| {
            (
                b.root
                    .join(format!(".git/refs/tags/t{n}"))
                    .to_string_lossy()
                    .into_owned(),
                "x".to_string(),
            )
        })
        .collect();
    let refs: Vec<(&str, &str)> = many.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    op.writes(&ids[0], &refs);
    let (last, _) = window(&b, &fx, &op).await;
    assert!(matches!(last, Drove::Waiting(_)), "{last:?}");
    assert_eq!(
        line_of(&b, &ids[0], LoopPhase::Code).await,
        vec![("builder".to_string(), Some(Outcome::Escaped))]
    );
    assert!(log_of(&b, &ids[0])
        .await
        .contains("cannot be checked whole"));
}

/// No data folder to check with is no leave to skip the check.
#[tokio::test]
async fn a_check_with_nothing_to_check_with_fails_closed() {
    if skip() {
        return;
    }
    let b = bench(&[card("alpha", &["src/a.rs"], 5.0)], 2).await;
    let snapshot = ledger::load(&b.pool, &b.mandate).await.unwrap();
    let line = snapshot.lines.first().unwrap();
    let error = crate::code::team::orchestrator::parallel_glue::escaped(
        &b.pool,
        &crate::code::team::orchestrator::test_support::Script::default(),
        &snapshot,
        line,
        &[],
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, "code_team_watch_failed");
}

/// What the database alone says, with budget to spare: a second turn on a
/// card that has one open, and a second builder in a folder that has one,
/// are each refused as a busy card or folder, and by nothing else.
#[tokio::test]
async fn one_turn_a_card_and_one_builder_a_folder_by_the_database_alone() {
    if skip() {
        return;
    }
    use crate::code::team::orchestrator::ledger::Refusal;
    let b = bench(&disjoint(), 2).await;
    let ids = card_ids(&b.pool, &b.mandate).await;
    let (one, two) = (
        format!("{}/.subrosa/worktrees/{}", b.root.display(), ids[0]),
        format!("{}/.subrosa/worktrees/{}", b.root.display(), ids[1]),
    );
    let intent = |task: &str, tree: &str, turn: i64| {
        let (mandate, task, tree) = (b.mandate.clone(), task.to_string(), tree.to_string());
        let pool = b.pool.clone();
        async move {
            ledger::intend(
                &pool,
                &Intent {
                    mandate_id: &mandate,
                    task_id: &task,
                    phase: LoopPhase::Code,
                    attempt: 0,
                    turn,
                    role: "builder",
                    tree: &tree,
                    paid: true,
                    wanted_usd: 0.1,
                    floor_usd: 0.01,
                    detail: json!({}),
                },
            )
            .await
        }
    };
    intent(&ids[0], &one, 0).await.unwrap();
    assert_eq!(
        intent(&ids[0], &two, 1).await.unwrap_err(),
        Refusal::Busy,
        "a card has one turn open"
    );
    assert_eq!(
        intent(&ids[1], &one, 0).await.unwrap_err(),
        Refusal::Busy,
        "a folder has one builder"
    );
    intent(&ids[1], &two, 0).await.unwrap();
}

/// A restart finishes the merge that was under way, through the loop's own
/// sweep, and the loop ends.
#[tokio::test]
async fn a_restart_finishes_a_merge_the_process_died_in() {
    if skip() {
        return;
    }
    let b = std::sync::Arc::new(bench(&[card("alpha", &["src/a.rs"], 5.0)], 2).await);
    let ids = card_ids(&b.pool, &b.mandate).await;
    let fx = std::sync::Arc::new(Effs::new(&b.data));
    let op = std::sync::Arc::new(Operator_::default());
    op.writes(&ids[0], &[("src/a.rs", "pub fn a() -> u32 { 10 }\n")]);
    let root = b.root.to_string_lossy().into_owned();
    super::merge::CUTS
        .lock()
        .unwrap()
        .push(("merge_after_apply".into(), root.clone()));
    let (b2, fx2, op2) = (b.clone(), fx.clone(), op.clone());
    // The death is a task that panics where the merge is cut (a local one:
    // the window's futures are not Send).
    let local = tokio::task::LocalSet::new();
    let died = local
        .run_until(async move {
            tokio::task::spawn_local(async move { window(&b2, &fx2, &op2).await }).await
        })
        .await;
    super::merge::CUTS
        .lock()
        .unwrap()
        .retain(|(_, folder)| *folder != root);
    assert!(died.is_err(), "the process died in the merge");
    let row = rows::of_task(&b.pool, &ids[0]).await.unwrap().unwrap();
    assert_eq!(row.phase, Phase::Merging);
    drive::forget_process_of(&b.pool).await;
    let fresh = Effs::new(&b.data);
    let swept = drive::resume_pool(&b.pool, &fresh).await;
    assert_eq!(swept.len(), 1);
    let said = log_of(&b, &ids[0]).await;
    assert_eq!(swept[0].1, Drove::Finished, "{swept:?} {said}");
    let row = rows::of_task(&b.pool, &ids[0]).await.unwrap().unwrap();
    assert!(
        matches!(row.phase, Phase::Merged | Phase::Cleaned),
        "{:?}",
        row.phase
    );
    assert_eq!(
        std::fs::read_to_string(b.root.join("src/a.rs")).unwrap(),
        "pub fn a() -> u32 { 10 }\n"
    );
    assert_eq!(sh(&b.root, &["status", "--porcelain"]), "");
}
