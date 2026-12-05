//! The pilot's decisions (pass 2 of C7.5: C1 to C5, and the guards of the
//! first pass that no test held).

use std::sync::Arc;

use sqlx::query::query;
use sqlx::row::Row as _;
use sqlx_sqlite::SqlitePool;

use super::decision;
use super::drive::{self, Decision, Drove};
use super::ledger;
use super::test_support::{
    card_id, die, file_pool, held, join, mandate_with_cards, pool, replan_with, started,
    waiting_for_the_pilot, Script, CHECKS, HANDOFF,
};
use super::{Outcome, Status};
use crate::code::team::cards::{self, Author, LogKind};

async fn count(pool: &SqlitePool, sql: &'static str) -> i64 {
    query(sql).fetch_one(pool).await.unwrap().get("n")
}

async fn log_len(pool: &SqlitePool, card: &str) -> i64 {
    query("SELECT COUNT(*) AS n FROM code_team_task_log WHERE task_id = ?")
        .bind(card)
        .fetch_one(pool)
        .await
        .unwrap()
        .get("n")
}

async fn last_question(pool: &SqlitePool, card: &str) -> i64 {
    query("SELECT MAX(seq) AS s FROM code_team_task_log WHERE task_id = ? AND kind = 'question'")
        .bind(card)
        .fetch_one(pool)
        .await
        .unwrap()
        .get("s")
}

#[tokio::test]
async fn a_question_of_the_pilot_waits_for_the_person_and_hands_the_card_back_to_the_pilot() {
    let pool = pool().await;
    let fx = Script::default();
    let card = waiting_for_the_pilot(&pool, &fx, "m1", "/t1").await;
    let drove = drive::decide(
        &pool,
        &fx,
        "m1",
        Decision::Ask {
            task_id: card.clone(),
            question: "Which route do you want?".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(drove, Drove::Waiting(format!("answer:{card}")));
    // The loop's own row says it: it is the loop that waits on the person.
    let row = ledger::load(&pool, "m1").await.unwrap().row;
    assert_eq!(
        (row.status, row.waiting),
        (Status::Waiting, format!("answer:{card}"))
    );
    // No answer yet: refused, and nothing moved.
    let early = drive::resume_after_answer(&pool, &fx, "m1")
        .await
        .unwrap_err();
    assert_eq!(early.code, "code_team_not_waiting_for_an_answer");
    let seq = last_question(&pool, &card).await;
    cards::append(
        &pool,
        &card,
        LogKind::Answer,
        Author::Person,
        "/v1/messages",
        Some(seq),
    )
    .await
    .unwrap();
    // The answer comes back to the pilot, with the card still paused: it
    // decides again, knowing what the person said.
    let resumed = drive::resume_after_answer(&pool, &fx, "m1").await.unwrap();
    assert!(
        matches!(&resumed, Drove::Waiting(why) if why.starts_with(&format!("decision:{card}"))),
        "{resumed:?}"
    );
    let replan = drive::decide(
        &pool,
        &fx,
        "m1",
        Decision::Replan {
            task_id: card,
            proposal: replan_with("red_green", 1.0),
        },
    )
    .await
    .unwrap();
    assert!(matches!(replan, Drove::Parked(_)), "{replan:?}");
}

#[tokio::test]
async fn a_decision_touches_only_a_paused_card_of_its_own_mandate() {
    let pool = pool().await;
    let fx = Script::default();
    let card = waiting_for_the_pilot(&pool, &fx, "m1", "/t1").await;
    mandate_with_cards(&pool, "m2", &["proof"]).await;
    let other = card_id(&pool, "m2").await;
    let before = log_len(&pool, &other).await;
    for decision in [
        Decision::Ask {
            task_id: other.clone(),
            question: "Injected?".into(),
        },
        Decision::Replan {
            task_id: other.clone(),
            proposal: replan_with("red_green", 1.0),
        },
    ] {
        let refused = drive::decide(&pool, &fx, "m1", decision).await.unwrap_err();
        assert_eq!(refused.code, "code_team_task_unknown");
    }
    assert_eq!(
        log_len(&pool, &other).await,
        before,
        "a question was written in another mandate"
    );
    // The loop is where it was.
    let row = ledger::load(&pool, "m1").await.unwrap().row;
    assert_eq!(row.status, Status::Waiting);
    assert!(row.waiting.starts_with(&format!("decision:{card}")));
}

#[tokio::test]
async fn a_decision_on_a_card_that_is_not_paused_changes_nothing() {
    let pool = pool().await;
    let fx = Script::default();
    mandate_with_cards(&pool, "m1", &["proof", "proof"]).await;
    started(&pool, "m1", "/t1").await;
    drive::drive(&pool, &fx, "m1").await;
    super::test_support::answer(&pool, &fx, HANDOFF).await;
    let cards = ledger::load(&pool, "m1").await.unwrap().cards;
    ledger::set_status(&pool, "m1", Status::Waiting, "decision:x")
        .await
        .unwrap();
    let before = count(&pool, "SELECT COUNT(*) AS n FROM code_team_tasks").await;
    for card in &cards {
        for decision in [
            Decision::Replan {
                task_id: card.id.clone(),
                proposal: replan_with("proof", 1.0),
            },
            Decision::Ask {
                task_id: card.id.clone(),
                question: "Why?".into(),
            },
        ] {
            let refused = drive::decide(&pool, &fx, "m1", decision).await.unwrap_err();
            assert_eq!(
                refused.code, "code_team_not_paused",
                "a {} card",
                card.status
            );
        }
    }
    assert_eq!(
        count(&pool, "SELECT COUNT(*) AS n FROM code_team_tasks").await,
        before
    );
    assert_eq!(
        ledger::load(&pool, "m1").await.unwrap().row.waiting,
        "decision:x"
    );
}

#[tokio::test]
async fn a_replan_is_held_to_what_the_run_has_left_after_its_spend() {
    let pool = pool().await;
    let fx = Script::default();
    let card = waiting_for_the_pilot(&pool, &fx, "m1", "/t1").await;
    let snapshot = ledger::load(&pool, "m1").await.unwrap();
    let counted: f64 = snapshot.lines.iter().map(ledger::Line::counted_usd).sum();
    let caps: f64 = snapshot.row.caps.values().sum();
    assert!(counted > 0.0, "the run has spent something");
    let left = caps - counted;
    let over = format!("{:.2}", left + 0.3);
    let refused = drive::decide(
        &pool,
        &fx,
        "m1",
        Decision::Replan {
            task_id: card.clone(),
            proposal: replan_with("red_green", over.parse().unwrap()),
        },
    )
    .await
    .unwrap_err();
    assert_eq!(refused.code, "code_team_budget_exceeded");
    // Refused whole: the loop still waits and the card is still paused.
    let row = ledger::load(&pool, "m1").await.unwrap().row;
    assert_eq!(row.status, Status::Waiting);
    let fits = format!("{:.2}", (left - 0.3).max(0.1));
    assert!(drive::decide(
        &pool,
        &fx,
        "m1",
        Decision::Replan {
            task_id: card,
            proposal: replan_with("red_green", fits.parse().unwrap()),
        },
    )
    .await
    .is_ok());
}

#[tokio::test]
async fn a_resume_goes_on_only_for_the_wait_it_names() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    ledger::set_status(&pool, "m1", Status::Waiting, "answer:A")
        .await
        .unwrap();
    // Another reason than the one the caller read: nothing moves.
    assert!(!ledger::resume_waiting(&pool, "m1", "answer:B")
        .await
        .unwrap());
    let row = ledger::load(&pool, "m1").await.unwrap().row;
    assert_eq!(
        (row.status, row.waiting.as_str()),
        (Status::Waiting, "answer:A")
    );
    assert!(ledger::resume_waiting(&pool, "m1", "answer:A")
        .await
        .unwrap());
    assert_eq!(
        ledger::load(&pool, "m1").await.unwrap().row.status,
        Status::Running
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stop_is_never_undone_by_a_replan_made_with_it() {
    let dir = tempfile::tempdir().unwrap();
    for round in 0..12 {
        let sub = dir.path().join(format!("r{round}"));
        std::fs::create_dir_all(&sub).unwrap();
        let pool = file_pool(&sub).await;
        let fx = Arc::new(Script::default());
        let card = waiting_for_the_pilot(&pool, &fx, "m1", "/t1").await;
        let (p1, c1) = (pool.clone(), card.clone());
        let p2 = pool.clone();
        // `apply` directly: `decide` holds the mandate in this process, which
        // would hide the race the transaction's own claim answers.
        let replan = tokio::spawn(async move {
            decision::apply(
                &p1,
                "m1",
                &Decision::Replan {
                    task_id: c1,
                    proposal: replan_with("red_green", 1.0),
                },
            )
            .await
            .map(|_| ())
        });
        let stop = tokio::spawn(async move {
            decision::apply(&p2, "m1", &Decision::Stop)
                .await
                .map(|_| ())
        });
        let (replanned, stopped) = (replan.await.unwrap(), stop.await.unwrap());
        // One decision answers one wait: exactly one is taken.
        assert!(
            replanned.is_ok() != stopped.is_ok(),
            "round {round}: {replanned:?} {stopped:?}"
        );
        let status = ledger::load(&pool, "m1").await.unwrap().row.status;
        if let Err(refused) = &stopped {
            assert_eq!(replanned.as_ref().err().map(|e| e.code.as_str()), None);
            assert_eq!(refused.code, "code_team_not_waiting");
        } else {
            assert_eq!(status, Status::Stopped, "round {round}: a stop was undone");
            assert_eq!(
                count(
                    &pool,
                    "SELECT COUNT(*) AS n FROM code_team_tasks WHERE status <> 'failed'"
                )
                .await,
                1
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_replans_made_together_make_the_cards_once() {
    let dir = tempfile::tempdir().unwrap();
    for round in 0..12 {
        let sub = dir.path().join(format!("r{round}"));
        std::fs::create_dir_all(&sub).unwrap();
        let pool = file_pool(&sub).await;
        let fx = Arc::new(Script::default());
        let card = waiting_for_the_pilot(&pool, &fx, "m1", "/t1").await;
        let mut handles = Vec::new();
        for _ in 0..2 {
            let (pool, fx, card) = (pool.clone(), fx.clone(), card.clone());
            let _ = fx;
            handles.push(tokio::spawn(async move {
                decision::apply(
                    &pool,
                    "m1",
                    &Decision::Replan {
                        task_id: card,
                        proposal: replan_with("red_green", 1.0),
                    },
                )
                .await
                .map(|_| ())
            }));
        }
        let results = join(handles).await;
        assert_eq!(
            results.iter().filter(|r| r.is_ok()).count(),
            1,
            "round {round}: {results:?}"
        );
        let live = count(
            &pool,
            "SELECT COUNT(*) AS n FROM code_team_tasks WHERE status <> 'failed'",
        )
        .await;
        assert_eq!(live, 1, "round {round}: the replacement was made twice");
    }
}

/// A replan cut inside its one transaction leaves the loop as it was: still
/// waiting for the pilot, its card paused, no card made, nothing orphaned.
#[tokio::test]
async fn a_replan_cut_part_way_leaves_all_of_it_undone_and_can_be_made_again() {
    for point in ["replan_after_create", "replan_after_fail"] {
        let dir = tempfile::tempdir().unwrap();
        let pool = file_pool(dir.path()).await;
        let fx = Arc::new(Script::default());
        let card = waiting_for_the_pilot(&pool, &fx, "m1", "/t1").await;
        let (handle, parked) = {
            let (pool, fx, card) = (pool.clone(), fx.clone(), card.clone());
            held(point, async move {
                drive::decide(
                    &pool,
                    &*fx,
                    "m1",
                    Decision::Replan {
                        task_id: card,
                        proposal: replan_with("red_green", 1.0),
                    },
                )
                .await
                .map(|_| ())
            })
        };
        die(&pool, handle, &parked).await;
        let snapshot = ledger::load(&pool, "m1").await.unwrap();
        assert_eq!(snapshot.row.status, Status::Waiting, "{point}");
        assert!(
            snapshot
                .row
                .waiting
                .starts_with(&format!("decision:{card}")),
            "{point}"
        );
        assert_eq!(snapshot.cards.len(), 1, "{point}: a card was made");
        assert_eq!(snapshot.cards[0].status, "paused", "{point}");
        // And the pilot can still decide.
        let again = drive::decide(
            &pool,
            &Script::default(),
            "m1",
            Decision::Replan {
                task_id: card,
                proposal: replan_with("red_green", 1.0),
            },
        )
        .await;
        assert!(again.is_ok(), "{point}: {again:?}");
    }
}

#[tokio::test]
async fn a_loop_that_ends_leaves_no_line_open_and_no_folder_held() {
    // A stop, or a failure, with a builder's turn open: the line is lost and
    // counted, never left holding the folder for a loop nobody drives.
    for end in [Status::Stopped, Status::Failed] {
        let pool = pool().await;
        mandate_with_cards(&pool, "m1", &["red_green"]).await;
        started(&pool, "m1", "/t1").await;
        let fx = Script::default();
        drive::drive(&pool, &fx, "m1").await;
        super::test_support::answer(&pool, &fx, CHECKS).await;
        assert_eq!(fx.last().role, "builder");
        ledger::set_status(&pool, "m1", end, "ended").await.unwrap();
        let snapshot = ledger::load(&pool, "m1").await.unwrap();
        assert!(
            snapshot.lines.iter().all(|line| !line.state.is_open()),
            "{end:?}"
        );
        let builder = snapshot.lines.iter().find(|l| l.role == "builder").unwrap();
        assert_eq!(builder.outcome, Some(Outcome::Lost));
        assert!(
            snapshot.cards[0].spent_usd >= builder.reserved_usd,
            "{end:?}: not counted"
        );
        // Another mandate on the same folder can code.
        mandate_with_cards(&pool, "m2", &["red_green"]).await;
        started(&pool, "m2", "/t1").await;
        let second = Script::default();
        drive::drive(&pool, &second, "m2").await;
        super::test_support::answer(&pool, &second, CHECKS).await;
        assert!(
            second.emitted().iter().any(|t| t.role == "builder"),
            "{end:?}"
        );
    }
}

#[tokio::test]
async fn a_replan_never_weakens_a_check_for_any_pair_of_kinds() {
    let order = ["none", "proof", "green_green", "red_green"];
    let mut wrong = Vec::new();
    for (i, old) in order.iter().enumerate() {
        for (j, new) in order.iter().enumerate() {
            let pool = pool().await;
            let fx = Script::default();
            mandate_with_cards(&pool, "m1", &[old]).await;
            started(&pool, "m1", "/t1").await;
            let card = card_id(&pool, "m1").await;
            ledger::set_card_status(&pool, &card, "paused")
                .await
                .unwrap();
            ledger::set_status(&pool, "m1", Status::Waiting, &format!("decision:{card}"))
                .await
                .unwrap();
            let done = drive::decide(
                &pool,
                &fx,
                "m1",
                Decision::Replan {
                    task_id: card,
                    proposal: replan_with(new, 1.0),
                },
            )
            .await;
            if done.is_ok() != (j >= i) {
                wrong.push(format!("{old} -> {new}: {done:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[tokio::test]
async fn a_stop_made_with_a_line_open_loses_it_in_the_same_commit() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    drive::drive(&pool, &fx, "m1").await;
    super::test_support::answer(&pool, &fx, CHECKS).await;
    assert_eq!(fx.last().role, "builder");
    // The loop is made to wait while the builder's turn is open.
    query("UPDATE code_team_loops SET status = 'waiting', waiting = 'decision:x' WHERE mandate_id = 'm1'")
        .execute(&pool)
        .await
        .unwrap();
    drive::decide(&pool, &fx, "m1", Decision::Stop)
        .await
        .unwrap();
    let snapshot = ledger::load(&pool, "m1").await.unwrap();
    assert_eq!(snapshot.row.status, Status::Stopped);
    assert!(snapshot.lines.iter().all(|line| !line.state.is_open()));
}
