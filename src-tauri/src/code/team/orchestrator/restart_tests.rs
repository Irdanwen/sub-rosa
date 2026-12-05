//! The restart, through the sweep a launch makes ([`drive::resume_pool`],
//! which `crate::background::sweep` calls): nothing is live after a
//! restart, so every line the dead process left open is read as it stands.
//! A settled paid call is never made again, a lost one is counted and made
//! again only as a reprise, an answered one has its free step made again.

use sqlx::query::query;
use sqlx::row::Row as _;

use super::drive::{self, Drove};
use super::ledger;
use super::test_support::{answer, mandate_with_cards, pool, started, Script, CHECKS, HANDOFF};
use super::{Outcome, Phase, State};

/// The process dies: the live set is gone, the rows stay.
async fn restart(pool: &sqlx_sqlite::SqlitePool) {
    drive::forget_process_of(pool).await;
}

#[tokio::test]
async fn a_restart_between_the_intent_and_the_answer_counts_the_call_and_reprises_it() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    drive::drive(&pool, &fx, "m1").await;
    answer(&pool, &fx, CHECKS).await;
    let lost_turn = fx.last();
    assert_eq!(lost_turn.role, "builder");
    restart(&pool).await;
    let fresh = Script::default();
    let swept = drive::resume_pool(&pool, &fresh).await;
    assert!(matches!(swept[0].1, Drove::Parked(_)), "{swept:?}");
    // The call that may have been billed is lost and counted, never replayed.
    let snapshot = ledger::load(&pool, "m1").await.unwrap();
    let lost = snapshot
        .lines
        .iter()
        .find(|line| line.id == lost_turn.line_id)
        .unwrap();
    assert_eq!(
        (lost.state, lost.outcome),
        (State::Lost, Some(Outcome::Lost))
    );
    assert!(lost.counted_usd() > 0.0);
    // The turn goes out again as the card's first reprise, on a new line.
    let again = fresh.last();
    assert_eq!((again.role.as_str(), again.attempt), ("builder", 1));
    assert_ne!(again.line_id, lost_turn.line_id);
    assert_eq!(fresh.emitted().len(), 1);
}

#[tokio::test]
async fn a_restart_that_keeps_happening_never_gives_a_third_reprise() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    drive::drive(&pool, &fx, "m1").await;
    answer(&pool, &fx, CHECKS).await;
    for expected in [1, 2] {
        restart(&pool).await;
        let fresh = Script::default();
        drive::resume_pool(&pool, &fresh).await;
        assert_eq!(fresh.last().attempt, expected);
    }
    restart(&pool).await;
    let last = Script::default();
    let swept = drive::resume_pool(&pool, &last).await;
    assert!(
        matches!(&swept[0].1, Drove::Waiting(why) if why.starts_with("decision:")),
        "{swept:?}"
    );
    assert!(last.emitted().is_empty(), "no third reprise goes out");
}

#[tokio::test]
async fn a_restart_after_the_reply_is_kept_makes_the_free_step_again_and_no_call() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    drive::drive(&pool, &fx, "m1").await;
    // The reply of the author is kept, and the process dies before the app
    // adopts it.
    let line = fx.last().line_id;
    assert!(ledger::answer(
        &pool,
        &line,
        CHECKS,
        0.05,
        &serde_json::json!({"baseTree": "tree0"})
    )
    .await
    .unwrap());
    restart(&pool).await;
    let fresh = Script::default();
    let swept = drive::resume_pool(&pool, &fresh).await;
    assert_eq!(
        *fresh.adopt_calls.lock().unwrap(),
        1,
        "the checks are adopted once"
    );
    // The loop goes on to the builder: no second author turn.
    assert!(matches!(swept[0].1, Drove::Parked(_)));
    assert_eq!(fresh.emitted().len(), 1);
    assert_eq!(fresh.last().role, "builder");
    let checks: Vec<_> = ledger::load(&pool, "m1")
        .await
        .unwrap()
        .lines
        .into_iter()
        .filter(|l| l.phase == Phase::Checks)
        .collect();
    assert_eq!(checks.len(), 1);
    assert_eq!(checks[0].outcome, Some(Outcome::Adopted));
}

#[tokio::test]
async fn a_paid_call_that_was_settled_is_never_made_again_by_a_sweep() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green", "proof"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    drive::drive(&pool, &fx, "m1").await;
    answer(&pool, &fx, CHECKS).await;
    // The first card is done (its author, its builder, its seats are paid
    // and settled): the second card's builder is out.
    answer(&pool, &fx, HANDOFF).await;
    let second = fx.last();
    assert_eq!(second.role, "builder");
    let first_card = ledger::load(&pool, "m1").await.unwrap().cards[0].id.clone();
    assert_ne!(second.task_id, first_card);
    for round in 1..=2 {
        restart(&pool).await;
        let fresh = Script::default();
        drive::resume_pool(&pool, &fresh).await;
        // Only the lost builder's reprise goes out, and nothing of the
        // first card, once or twice.
        let sent = fresh.emitted();
        assert_eq!(sent.len(), 1, "round {round}");
        assert_eq!(sent[0].task_id, second.task_id);
        assert_eq!(sent[0].attempt, round);
        assert!(fresh.judge_models.lock().unwrap().is_empty());
        assert_eq!(*fresh.adopt_calls.lock().unwrap(), 0);
    }
}

#[tokio::test]
async fn a_sweep_while_the_call_is_made_in_this_process_leaves_it_alone() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    drive::drive(&pool, &fx, "m1").await;
    // A warm resume: the process is the same, the line is live.
    let swept = drive::resume_pool(&pool, &fx).await;
    assert!(matches!(swept[0].1, Drove::Parked(_)));
    assert_eq!(fx.emitted().len(), 1, "never run twice");
    let snapshot = ledger::load(&pool, "m1").await.unwrap();
    assert!(snapshot.lines.iter().all(|line| line.state != State::Lost));
}

#[tokio::test]
async fn a_cut_loop_resumes_at_every_phase_of_its_life() {
    // Kill at each point of a whole card and sweep: the loop always ends
    // finished, the calls paid once or counted as lost.
    for kill_after in 0..6 {
        let pool = pool().await;
        mandate_with_cards(&pool, "m1", &["red_green"]).await;
        started(&pool, "m1", "/t1").await;
        let fx = Script::default();
        drive::drive(&pool, &fx, "m1").await;
        let replies = [CHECKS, HANDOFF];
        for reply in replies.into_iter().take(kill_after) {
            answer(&pool, &fx, reply).await;
        }
        restart(&pool).await;
        let fresh = Script::default();
        let swept = drive::resume_pool(&pool, &fresh).await;
        // A mandate already finished has nothing to resume.
        if let Some((_, mut drove)) = swept.into_iter().next() {
            let mut guard = 0;
            while matches!(drove, Drove::Parked(_)) {
                guard += 1;
                assert!(guard < 12, "kill {kill_after} did not settle");
                let reply = if fresh.last().role == "check_author" {
                    CHECKS
                } else {
                    HANDOFF
                };
                drove = answer(&pool, &fresh, reply).await;
            }
            assert_eq!(drove, Drove::Finished, "kill {kill_after}");
        }
        let paid_settled: i64 = query("SELECT COUNT(*) AS n FROM code_team_lines WHERE paid = 1 AND state IN ('intended', 'answered')")
            .fetch_one(&pool)
            .await
            .unwrap()
            .get("n");
        assert_eq!(paid_settled, 0, "kill {kill_after}: no call left open");
    }
}

#[test]
fn the_launch_sweep_drives_the_loop() {
    // The sweep itself is `crate::background::sweep`: it must reach the loop.
    let source = include_str!("../../../background.rs");
    let sweep = source
        .split("pub async fn sweep")
        .nth(1)
        .unwrap()
        .split("pub fn sweep_detached")
        .next()
        .unwrap();
    assert!(
        sweep.contains("crate::code::team::orchestrator::resume_unfinished(app)"),
        "the launch sweep does not drive the team's loop"
    );
    let at = sweep
        .find("crate::code::team::orchestrator::resume_unfinished")
        .unwrap();
    assert!(
        sweep[..at]
            .trim_end()
            .ends_with("sweep_left_homes(app).await;")
            || sweep[..at].contains("#[cfg(desktop)]")
    );
}

#[tokio::test]
async fn a_late_report_after_a_restart_is_not_taken_for_a_call_made_here() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    drive::drive(&pool, &fx, "m1").await;
    let line = fx.last().line_id;
    restart(&pool).await;
    // The old window answers after the app came back: this process did not
    // ask for it, and the sweep will count the call as lost.
    let late = super::turns::TurnReport {
        line_id: line.clone(),
        reply: Some(CHECKS.into()),
        cost_usd: Some(0.01),
        ..Default::default()
    };
    drive::report_turn(&pool, &fx, &late).await.unwrap();
    let snapshot = ledger::load(&pool, "m1").await.unwrap();
    let kept = snapshot.lines.iter().find(|l| l.id == line).unwrap();
    assert_eq!(kept.state, State::Intended);
    assert_eq!(*fx.adopt_calls.lock().unwrap(), 0);
}
