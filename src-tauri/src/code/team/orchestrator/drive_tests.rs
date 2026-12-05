//! The loop over scripted effects: a whole mandate, the reprises, the
//! pilot, the budget, the families, the questions, the one writer.

use sqlx::query::query;
use sqlx::row::Row as _;

use super::drive::{self, Decision, Drove};
use super::ledger;
use super::test_support::{
    answer, mandate_with_cards, pool, seats, started, Script, CHECKS, HANDOFF,
};
use super::{Outcome, Phase, State, Status};

async fn lines(
    pool: &sqlx_sqlite::SqlitePool,
    mandate: &str,
) -> Vec<(Phase, i64, i64, State, Option<Outcome>)> {
    ledger::load(pool, mandate)
        .await
        .unwrap()
        .lines
        .iter()
        .map(|line| {
            (
                line.phase,
                line.attempt,
                line.turn,
                line.state,
                line.outcome,
            )
        })
        .collect()
}

/// Plays a card through: the author's turn, the builder's, then the app.
async fn pass_one_card(pool: &sqlx_sqlite::SqlitePool, fx: &Script, mandate: &str) -> Drove {
    assert!(matches!(
        drive::drive(pool, fx, mandate).await,
        Drove::Parked(_)
    ));
    assert_eq!(fx.last().role, "check_author");
    assert!(matches!(answer(pool, fx, CHECKS).await, Drove::Parked(_)));
    assert_eq!(fx.last().role, "builder");
    answer(pool, fx, HANDOFF).await
}

#[tokio::test]
async fn a_mandate_goes_through_the_seven_phases_to_its_finish() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green", "proof"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    // The first card: checks, code, control, decision.
    let drove = pass_one_card(&pool, &fx, "m1").await;
    // The second card takes no checks: its builder is next.
    assert!(matches!(drove, Drove::Parked(_)), "{drove:?}");
    assert_eq!(fx.last().role, "builder");
    assert_eq!(answer(&pool, &fx, HANDOFF).await, Drove::Finished);
    assert_eq!(*fx.finished.lock().unwrap(), 1);
    let phases: std::collections::BTreeSet<Phase> =
        lines(&pool, "m1").await.iter().map(|line| line.0).collect();
    assert_eq!(phases.len(), 7, "{phases:?}");
    let snapshot = ledger::load(&pool, "m1").await.unwrap();
    assert_eq!(snapshot.row.status, Status::Finished);
    assert!(snapshot.cards.iter().all(|card| card.status == "done"));
}

#[tokio::test]
async fn a_red_control_sends_the_builder_back_with_the_failing_output_then_goes_green() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    fx.controlled.lock().unwrap().push_back(Outcome::Red);
    let drove = pass_one_card(&pool, &fx, "m1").await;
    assert!(matches!(drove, Drove::Parked(_)));
    let reprise = fx.last();
    assert_eq!((reprise.role.as_str(), reprise.attempt), ("builder", 1));
    assert!(
        reprise.prompt.contains("assertion failed: f() == 3"),
        "{}",
        reprise.prompt
    );
    assert_eq!(answer(&pool, &fx, HANDOFF).await, Drove::Finished);
}

#[tokio::test]
async fn after_two_reprises_the_pilot_decides_and_no_third_turn_goes_out() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    for _ in 0..3 {
        fx.controlled.lock().unwrap().push_back(Outcome::Red);
    }
    pass_one_card(&pool, &fx, "m1").await;
    answer(&pool, &fx, HANDOFF).await;
    let end = answer(&pool, &fx, HANDOFF).await;
    assert!(
        matches!(&end, Drove::Waiting(why) if why.starts_with("decision:")),
        "{end:?}"
    );
    let builder_turns = fx
        .emitted()
        .iter()
        .filter(|turn| turn.role == "builder")
        .count();
    assert_eq!(
        builder_turns, 3,
        "one turn and two reprises, never a fourth"
    );
    let snapshot = ledger::load(&pool, "m1").await.unwrap();
    assert_eq!(snapshot.row.status, Status::Waiting);
    assert_eq!(snapshot.cards[0].status, "paused");
    // Driving again changes nothing while the pilot has not decided.
    assert_eq!(drive::drive(&pool, &fx, "m1").await, Drove::NotRunning);
    assert_eq!(fx.emitted().len(), 4);
}

#[tokio::test]
async fn the_pilot_replans_and_the_loop_goes_on_with_the_new_cards() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    for _ in 0..3 {
        fx.controlled.lock().unwrap().push_back(Outcome::Red);
    }
    pass_one_card(&pool, &fx, "m1").await;
    answer(&pool, &fx, HANDOFF).await;
    answer(&pool, &fx, HANDOFF).await;
    let card: String = query("SELECT id FROM code_team_tasks WHERE mandate_id = 'm1'")
        .fetch_one(&pool)
        .await
        .unwrap()
        .get("id");
    let proposal = replan_with("red_green");
    let drove = drive::decide(
        &pool,
        &fx,
        "m1",
        Decision::Replan {
            task_id: card,
            proposal,
        },
    )
    .await
    .unwrap();
    // The new card takes checks too: its author is first.
    assert!(matches!(drove, Drove::Parked(_)), "{drove:?}");
    assert_eq!(fx.last().role, "check_author");
    answer(&pool, &fx, CHECKS).await;
    assert_eq!(fx.last().role, "builder");
    assert_eq!(answer(&pool, &fx, HANDOFF).await, Drove::Finished);
    let statuses: Vec<String> = ledger::load(&pool, "m1")
        .await
        .unwrap()
        .cards
        .into_iter()
        .map(|c| c.status)
        .collect();
    assert_eq!(statuses, ["failed", "done"]);
}

#[tokio::test]
async fn a_builder_question_waits_for_the_person_and_goes_on_after() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    drive::drive(&pool, &fx, "m1").await;
    answer(&pool, &fx, CHECKS).await;
    let waiting = answer(&pool, &fx, "I stopped.\nWhich route do you want?").await;
    assert!(
        matches!(&waiting, Drove::Waiting(why) if why.starts_with("answer:")),
        "{waiting:?}"
    );
    let card: String = query("SELECT id FROM code_team_tasks")
        .fetch_one(&pool)
        .await
        .unwrap()
        .get("id");
    let seq: i64 = query("SELECT MAX(seq) AS s FROM code_team_task_log WHERE task_id = ?")
        .bind(&card)
        .fetch_one(&pool)
        .await
        .unwrap()
        .get("s");
    crate::code::team::cards::append(
        &pool,
        &card,
        crate::code::team::cards::LogKind::Answer,
        crate::code::team::cards::Author::Person,
        "/v1/messages",
        Some(seq),
    )
    .await
    .unwrap();
    let drove = drive::resume_after_answer(&pool, &fx, "m1").await.unwrap();
    assert!(matches!(drove, Drove::Parked(_)));
    let continued = fx.last();
    assert_eq!(
        (continued.role.as_str(), continued.attempt, continued.turn),
        ("builder", 0, 1)
    );
    assert!(continued.prompt.contains("/v1/messages"));
}

#[tokio::test]
async fn the_builder_reads_the_adopted_checks_and_every_prompt_starts_alike() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    pass_one_card(&pool, &fx, "m1").await;
    let turns = fx.emitted();
    let (author, builder) = (&turns[0], &turns[1]);
    assert!(
        builder.prompt.contains("assert f() == 3"),
        "the checks are read"
    );
    assert!(builder.prompt.contains("you cannot change them"));
    let head = super::turns::head("A small Rust project.");
    assert!(author.prompt.starts_with(&head) && builder.prompt.starts_with(&head));
    // The head is the brief itself, the same bytes for both roles.
    let literal = "# Repository brief\nA small Rust project.\n# End of the repository brief\n\n";
    assert!(author.prompt.starts_with(literal), "{}", author.prompt);
    assert!(builder.prompt.starts_with(literal));
}

#[tokio::test]
async fn the_loop_writes_nothing_in_the_folder() {
    let folder = tempfile::tempdir().unwrap();
    let tree = folder.path().canonicalize().unwrap();
    std::fs::write(tree.join("a.txt"), "x").unwrap();
    let before: Vec<_> = std::fs::read_dir(&tree)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", tree.to_str().unwrap()).await;
    let fx = Script::default();
    pass_one_card(&pool, &fx, "m1").await;
    let after: Vec<_> = std::fs::read_dir(&tree)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(before, after);
}

#[tokio::test]
async fn a_run_with_no_budget_spends_nothing_and_says_so() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    query("UPDATE code_team_loops SET caps_json = '{}'")
        .execute(&pool)
        .await
        .unwrap();
    let fx = Script::default();
    let drove = drive::drive(&pool, &fx, "m1").await;
    assert!(
        matches!(&drove, Drove::Stopped(why) if why.contains("no budget")),
        "{drove:?}"
    );
    assert!(fx.emitted().is_empty());
    let snapshot = ledger::load(&pool, "m1").await.unwrap();
    assert!(snapshot.lines.iter().all(|line| line.counted_usd() == 0.0));
    assert_eq!(snapshot.row.status, Status::Failed);
}

#[tokio::test]
async fn every_paid_call_reserves_before_it_is_made() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    drive::drive(&pool, &fx, "m1").await;
    // The turn is out and its line already holds the reservation.
    let turn = fx.last();
    assert!(turn.reserved_usd > 0.0);
    let snapshot = ledger::load(&pool, "m1").await.unwrap();
    let line = snapshot
        .lines
        .iter()
        .find(|line| line.id == turn.line_id)
        .unwrap();
    assert_eq!(line.state, State::Intended);
    assert!((line.reserved_usd - turn.reserved_usd).abs() < 1e-12);
    assert!(snapshot.counted_by_role("check_author") >= turn.reserved_usd - 1e-12);
}

#[tokio::test]
async fn a_model_without_a_price_stops_the_loop_before_its_call() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    let author = seats()
        .into_iter()
        .find(|seat| seat.role == "check_author")
        .unwrap()
        .model;
    fx.unpriced.lock().unwrap().push(author);
    let drove = drive::drive(&pool, &fx, "m1").await;
    assert!(
        matches!(&drove, Drove::Stopped(why) if why.contains("no price")),
        "{drove:?}"
    );
    assert!(fx.emitted().is_empty());
}

#[tokio::test]
async fn the_verdict_never_runs_on_the_builders_family() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    // At the start: a roster whose verdict seat shares the builder's family.
    let mut bad = seats();
    let builder = bad
        .iter()
        .find(|seat| seat.role == "builder")
        .unwrap()
        .model
        .clone();
    for seat in &mut bad {
        if seat.role == "verdict" {
            seat.model = builder.clone();
        }
    }
    let refused = drive::start(
        &pool,
        &super::test_support::price_of,
        &drive::Launch {
            parallel: 0,
            mandate_id: "m1",
            composition: "power",
            seats: &bad,
            tree: "/t1",
            brief: "",
            confirmed: true,
            surface_listening: true,
        },
    )
    .await;
    assert_eq!(refused.unwrap_err().code, "code_team_family");
    // At a turn: the row altered after the start is refused all the same.
    started(&pool, "m1", "/t1").await;
    let altered = serde_json::to_string(&bad).unwrap();
    query("UPDATE code_team_loops SET roster_json = ?")
        .bind(altered)
        .execute(&pool)
        .await
        .unwrap();
    let fx = Script::default();
    let drove = drive::drive(&pool, &fx, "m1").await;
    assert!(
        matches!(&drove, Drove::Stopped(why) if why.contains("builder's family")),
        "{drove:?}"
    );
    assert!(fx.emitted().is_empty() && fx.judge_models.lock().unwrap().is_empty());
}

#[tokio::test]
async fn the_check_author_never_runs_on_the_builders_family_either() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    let mut bad = seats();
    let builder = bad
        .iter()
        .find(|seat| seat.role == "builder")
        .unwrap()
        .model
        .clone();
    for seat in &mut bad {
        if seat.role == "check_author" {
            seat.model = builder.clone();
        }
    }
    let refused = drive::start(
        &pool,
        &super::test_support::price_of,
        &drive::Launch {
            parallel: 0,
            mandate_id: "m1",
            composition: "power",
            seats: &bad,
            tree: "/t1",
            brief: "",
            confirmed: true,
            surface_listening: true,
        },
    )
    .await;
    assert_eq!(refused.unwrap_err().code, "code_team_family");
}

#[tokio::test]
async fn the_seats_judge_on_their_own_models_and_a_not_held_is_a_red() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["proof"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    fx.judged.lock().unwrap().push_back(Some(false));
    drive::drive(&pool, &fx, "m1").await;
    assert_eq!(fx.last().role, "builder");
    let drove = answer(&pool, &fx, HANDOFF).await;
    assert!(matches!(drove, Drove::Parked(_)), "{drove:?}");
    assert_eq!(fx.last().attempt, 1, "not held: back to the builder");
    let judged = fx.judge_models.lock().unwrap().clone();
    let verdict: Vec<String> = seats()
        .into_iter()
        .filter(|s| s.role == "verdict")
        .map(|s| s.model)
        .collect();
    assert_eq!(judged[0], verdict);
}

#[tokio::test]
async fn the_builders_session_is_kept_between_tasks_and_made_new_after_a_failed_reprise() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["proof", "proof"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    drive::drive(&pool, &fx, "m1").await;
    assert_eq!(fx.last().session, None);
    answer(&pool, &fx, HANDOFF).await;
    // The second task's builder gets the session the first one reported.
    assert_eq!(fx.last().session.as_deref(), Some("session-1"));
    // Its control is red twice: the session is made new for the reprise
    // that follows a failed reprise.
    fx.judged.lock().unwrap().extend([Some(false), Some(false)]);
    answer(&pool, &fx, HANDOFF).await;
    assert_eq!(fx.last().attempt, 1);
    answer(&pool, &fx, HANDOFF).await;
    assert_eq!(fx.last().attempt, 2);
    assert_eq!(
        fx.last().session,
        None,
        "made new after a reprise that failed"
    );
}

#[tokio::test]
async fn a_report_for_a_call_not_made_here_or_made_twice_changes_nothing() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    drive::drive(&pool, &fx, "m1").await;
    answer(&pool, &fx, CHECKS).await;
    let calls = *fx.adopt_calls.lock().unwrap();
    // The same author's line reported again.
    let stale = super::turns::TurnReport {
        line_id: ledger::load(&pool, "m1")
            .await
            .unwrap()
            .lines
            .iter()
            .find(|l| l.phase == Phase::Checks && l.role == "check_author")
            .unwrap()
            .id
            .clone(),
        reply: Some(CHECKS.into()),
        ..Default::default()
    };
    drive::report_turn(&pool, &fx, &stale).await.unwrap();
    assert_eq!(*fx.adopt_calls.lock().unwrap(), calls);
    assert_eq!(fx.emitted().len(), 2);
}

#[tokio::test]
async fn a_turn_that_gives_nothing_counts_its_whole_reservation_and_is_a_reprise() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    drive::drive(&pool, &fx, "m1").await;
    let turn = fx.last();
    let drove = drive::report_turn(
        &pool,
        &fx,
        &super::turns::TurnReport {
            line_id: turn.line_id.clone(),
            error: Some("the model did not answer".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(matches!(drove, Drove::Parked(_)), "{drove:?}");
    let snapshot = ledger::load(&pool, "m1").await.unwrap();
    let line = snapshot
        .lines
        .iter()
        .find(|line| line.id == turn.line_id)
        .unwrap();
    assert_eq!(line.outcome, Some(Outcome::Silent));
    assert!(
        (line.cost_usd - turn.reserved_usd).abs() < 1e-9,
        "may have been billed: all of it counts"
    );
    assert_eq!(
        (fx.last().role.as_str(), fx.last().attempt),
        ("check_author", 1)
    );
}

#[tokio::test]
async fn a_model_without_a_price_is_never_called_at_zero() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["proof"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    let builder = seats()
        .into_iter()
        .find(|seat| seat.role == "builder")
        .unwrap()
        .model;
    fx.unpriced.lock().unwrap().push(builder);
    let drove = drive::drive(&pool, &fx, "m1").await;
    assert!(
        matches!(&drove, Drove::Stopped(why) if why.contains("no price")),
        "{drove:?}"
    );
    assert!(fx.emitted().is_empty());
}

fn replan_with(kind: &str) -> String {
    format!(
        "```subrosa-cards\n{{\"cards\": [{{\"title\": \"Smaller\", \"objective\": \"Half of it.\", \"checkKind\": \"{kind}\", \"budgetUsd\": 1.0}}]}}\n```"
    )
}

/// A red_green card that used its reprises: the loop waits for the pilot.
async fn waiting_for_the_pilot(pool: &sqlx_sqlite::SqlitePool, fx: &Script) -> String {
    mandate_with_cards(pool, "m1", &["red_green"]).await;
    started(pool, "m1", "/t1").await;
    for _ in 0..3 {
        fx.controlled.lock().unwrap().push_back(Outcome::Red);
    }
    pass_one_card(pool, fx, "m1").await;
    answer(pool, fx, HANDOFF).await;
    answer(pool, fx, HANDOFF).await;
    query("SELECT id FROM code_team_tasks WHERE mandate_id = 'm1'")
        .fetch_one(pool)
        .await
        .unwrap()
        .get("id")
}

#[tokio::test]
async fn a_replan_never_weakens_the_check_of_the_card_it_replaces() {
    let pool = pool().await;
    let fx = Script::default();
    let card = waiting_for_the_pilot(&pool, &fx).await;
    for weaker in ["none", "proof", "green_green"] {
        let refused = drive::decide(
            &pool,
            &fx,
            "m1",
            Decision::Replan {
                task_id: card.clone(),
                proposal: replan_with(weaker),
            },
        )
        .await;
        assert_eq!(
            refused.unwrap_err().code,
            "code_team_replan_weaker",
            "{weaker}"
        );
    }
    // Nothing was written: one card, still paused, the loop still waiting.
    let snapshot = ledger::load(&pool, "m1").await.unwrap();
    assert_eq!(snapshot.cards.len(), 1);
    assert_eq!(
        (snapshot.cards[0].status.as_str(), snapshot.row.status),
        ("paused", Status::Waiting)
    );
    // As strict is allowed.
    let same = drive::decide(
        &pool,
        &fx,
        "m1",
        Decision::Replan {
            task_id: card,
            proposal: replan_with("red_green"),
        },
    )
    .await;
    assert!(same.is_ok());
}

#[tokio::test]
async fn a_replan_cannot_go_under_the_weakest_the_mandate_held() {
    // A proof card replaced by none: weaker than itself, refused. The floor
    // is the weakest card's, so it never goes below it.
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["proof"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    fx.judged
        .lock()
        .unwrap()
        .extend([Some(false), Some(false), Some(false)]);
    drive::drive(&pool, &fx, "m1").await;
    answer(&pool, &fx, HANDOFF).await;
    answer(&pool, &fx, HANDOFF).await;
    answer(&pool, &fx, HANDOFF).await;
    let card: String = query("SELECT id FROM code_team_tasks")
        .fetch_one(&pool)
        .await
        .unwrap()
        .get("id");
    let refused = drive::decide(
        &pool,
        &fx,
        "m1",
        Decision::Replan {
            task_id: card,
            proposal: replan_with("none"),
        },
    )
    .await;
    assert_eq!(refused.unwrap_err().code, "code_team_replan_weaker");
}

async fn waiting_for_an_answer(pool: &sqlx_sqlite::SqlitePool, fx: &Script) -> (String, i64) {
    mandate_with_cards(pool, "m1", &["red_green"]).await;
    started(pool, "m1", "/t1").await;
    drive::drive(pool, fx, "m1").await;
    answer(pool, fx, CHECKS).await;
    answer(pool, fx, "I stopped.\nWhich route do you want?").await;
    let card: String = query("SELECT id FROM code_team_tasks")
        .fetch_one(pool)
        .await
        .unwrap()
        .get("id");
    let seq: i64 = query("SELECT MAX(seq) AS s FROM code_team_task_log WHERE task_id = ?")
        .bind(&card)
        .fetch_one(pool)
        .await
        .unwrap()
        .get("s");
    (card, seq)
}

async fn record_answer(pool: &sqlx_sqlite::SqlitePool, card: &str, seq: i64) {
    crate::code::team::cards::append(
        pool,
        card,
        crate::code::team::cards::LogKind::Answer,
        crate::code::team::cards::Author::Person,
        "/v1/messages",
        Some(seq),
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn a_resume_only_goes_on_for_a_loop_waiting_on_a_recorded_answer() {
    let pool = pool().await;
    let fx = Script::default();
    let (card, seq) = waiting_for_an_answer(&pool, &fx).await;
    // Waiting, but nobody answered: refused, nothing changes.
    let none = drive::resume_after_answer(&pool, &fx, "m1").await;
    assert_eq!(
        none.unwrap_err().code,
        "code_team_not_waiting_for_an_answer"
    );
    let waiting = ledger::load(&pool, "m1").await.unwrap().row;
    assert_eq!(
        (waiting.status, waiting.waiting.starts_with("answer:")),
        (Status::Waiting, true)
    );
    // Running: refused.
    ledger::set_status(&pool, "m1", Status::Running, "")
        .await
        .unwrap();
    assert!(drive::resume_after_answer(&pool, &fx, "m1").await.is_err());
    // Finished: refused, and stays finished.
    ledger::set_status(&pool, "m1", Status::Finished, "")
        .await
        .unwrap();
    assert!(drive::resume_after_answer(&pool, &fx, "m1").await.is_err());
    assert_eq!(
        ledger::load(&pool, "m1").await.unwrap().row.status,
        Status::Finished
    );
    // A loop waiting for the pilot is not waiting for an answer either.
    ledger::set_status(&pool, "m1", Status::Waiting, &format!("decision:{card}"))
        .await
        .unwrap();
    record_answer(&pool, &card, seq).await;
    assert!(drive::resume_after_answer(&pool, &fx, "m1").await.is_err());
    assert_eq!(
        fx.emitted().len(),
        2,
        "no turn went out from a refused resume"
    );
}

#[tokio::test]
async fn two_resumes_made_together_drive_once() {
    let pool = pool().await;
    let fx = Script::default();
    let (card, seq) = waiting_for_an_answer(&pool, &fx).await;
    record_answer(&pool, &card, seq).await;
    let before = fx.emitted().len();
    let (a, b) = tokio::join!(
        drive::resume_after_answer(&pool, &fx, "m1"),
        drive::resume_after_answer(&pool, &fx, "m1")
    );
    assert_eq!([a.is_ok(), b.is_ok()].iter().filter(|ok| **ok).count(), 1);
    assert_eq!(fx.emitted().len(), before + 1, "one turn, not two");
}

#[tokio::test]
async fn a_seat_on_weights_nobody_knows_is_refused_never_allowed() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    let mut unknown = seats();
    for seat in &mut unknown {
        if seat.role == "verdict" {
            seat.model = "a-model-this-build-has-never-heard-of".into();
        }
    }
    let refused = drive::start(
        &pool,
        &super::test_support::price_of,
        &drive::Launch {
            parallel: 0,
            mandate_id: "m1",
            composition: "power",
            seats: &unknown,
            tree: "/t1",
            brief: "",
            confirmed: true,
            surface_listening: true,
        },
    )
    .await;
    let error = refused.unwrap_err();
    assert_eq!(error.code, "code_team_family");
    assert!(
        error.message.contains("no known family"),
        "{}",
        error.message
    );
}

#[tokio::test]
async fn checks_owed_and_not_held_are_never_a_green() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    *fx.no_batch.lock().unwrap() = true;
    drive::drive(&pool, &fx, "m1").await;
    answer(&pool, &fx, CHECKS).await;
    let end = answer(&pool, &fx, HANDOFF).await;
    assert!(
        matches!(&end, Drove::Waiting(why) if why.ends_with("not_verifiable")),
        "{end:?}"
    );
    assert_eq!(
        *fx.control_calls.lock().unwrap(),
        0,
        "nothing was run in place of the checks"
    );
    assert!(fx.judge_models.lock().unwrap().is_empty());
}
