//! The money of the verdict, and a verdict that is never asked twice (pass 2
//! of C7.5: A1, B1, B2, B3, the empty answer asked again).

use std::sync::Arc;

use super::budget::estimate;
use super::drive::{self, Drove};
use super::ledger;
use super::test_support::{
    answer, die, held, mandate_with_cards, pool, seats, started, Script, HANDOFF,
};
use super::turns::TurnReport;
use super::verdict::{self, SeatJudgement};
use super::{Outcome, Phase, State, Status};

/// The verdict lines of a mandate.
async fn verdicts(pool: &sqlx_sqlite::SqlitePool, mandate: &str) -> Vec<ledger::Line> {
    ledger::load(pool, mandate)
        .await
        .unwrap()
        .lines
        .into_iter()
        .filter(|line| line.role == "verdict")
        .collect()
}

fn verdict_models() -> Vec<String> {
    seats()
        .into_iter()
        .filter(|seat| seat.role == "verdict")
        .map(|seat| seat.model)
        .collect()
}

/// A mandate of one card with no checks, brought to the verdict, which the
/// process leaves held at `point`: returns the fixtures.
async fn cut_at(
    point: &'static str,
    judged: Option<bool>,
) -> (sqlx_sqlite::SqlitePool, Arc<Script>) {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["proof"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Arc::new(Script::default());
    fx.judged.lock().unwrap().push_back(judged);
    drive::drive(&pool, &*fx, "m1").await;
    let line = fx.last().line_id;
    let (handle, parked) = {
        let (pool, fx) = (pool.clone(), fx.clone());
        held(point, async move {
            drive::report_turn(
                &pool,
                &*fx,
                &TurnReport {
                    line_id: line,
                    reply: Some(HANDOFF.into()),
                    cost_usd: Some(0.2),
                    ..Default::default()
                },
            )
            .await
        })
    };
    die(&pool, handle, &parked).await;
    (pool, fx)
}

#[tokio::test]
async fn a_verdict_answered_before_the_restart_is_not_asked_again() {
    // The seats' answer is kept (paid, counted), and the process dies before
    // the app settles the line. Whatever the judgement was, the sweep reads
    // it: the question is never asked again, and the outcome is the one kept.
    for (said, outcome) in [(Some(true), Outcome::Held), (Some(false), Outcome::NotHeld)] {
        let (pool, fx) = cut_at("seats_between_answer_and_settle", said).await;
        let kept = verdicts(&pool, "m1").await;
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].state, State::Answered);
        let cost = kept[0].cost_usd;
        assert!(cost > 0.0);
        let fresh = Script::default();
        let swept = drive::resume_pool(&pool, &fresh).await;
        assert_eq!(
            *fresh.judge_calls.lock().unwrap(),
            0,
            "the kept verdict was asked again: {swept:?}"
        );
        let after = verdicts(&pool, "m1").await;
        assert_eq!(after.len(), 1, "a second verdict line was written");
        assert_eq!(
            (after[0].state, after[0].outcome),
            (State::Settled, Some(outcome))
        );
        assert!((after[0].cost_usd - cost).abs() < 1e-12, "counted twice");
        drop(fx);
    }
}

#[tokio::test]
async fn a_verdict_that_said_nothing_readable_stays_a_counted_silence() {
    // A seat that gave nothing readable is a silence, kept as such: the plan
    // reads it as a reprise of the control (counted), which is the one case
    // where the question is asked again.
    let (pool, _fx) = cut_at("seats_between_answer_and_settle", None).await;
    let fresh = Script::default();
    drive::resume_pool(&pool, &fresh).await;
    let all = verdicts(&pool, "m1").await;
    assert_eq!(
        (all[0].state, all[0].outcome),
        (State::Settled, Some(Outcome::Silent))
    );
    assert_eq!(all[0].attempt, 0);
    // The reprise is a line of the next attempt, never a second of the same.
    assert!(all.iter().skip(1).all(|line| line.attempt == 1), "{all:?}");
}

#[tokio::test]
async fn a_kept_judgement_that_cannot_be_read_stops_the_loop_and_asks_nothing() {
    let (pool, _fx) = cut_at("seats_between_answer_and_settle", Some(true)).await;
    sqlx::query::query(
        "UPDATE code_team_lines SET detail_json = '{\"models\": []}' WHERE role = 'verdict'",
    )
    .execute(&pool)
    .await
    .unwrap();
    let fresh = Script::default();
    let swept = drive::resume_pool(&pool, &fresh).await;
    assert!(
        matches!(&swept[0].1, Drove::Stopped(why) if why.contains("judgement")),
        "{swept:?}"
    );
    assert_eq!(*fresh.judge_calls.lock().unwrap(), 0);
    let row = ledger::load(&pool, "m1").await.unwrap().row;
    assert_eq!(row.status, Status::Failed);
}

#[tokio::test]
async fn a_verdict_cut_before_its_answer_is_lost_counted_and_a_reprise() {
    let (pool, _fx) = cut_at("seats_after_judge", Some(true)).await;
    let lost = verdicts(&pool, "m1").await;
    assert_eq!(lost[0].state, State::Intended);
    let fresh = Script::default();
    drive::resume_pool(&pool, &fresh).await;
    let all = verdicts(&pool, "m1").await;
    assert_eq!(all[0].state, State::Lost);
    assert!(all[0].counted_usd() >= all[0].reserved_usd - 1e-12);
    assert_eq!(all[1].attempt, 1, "asked again only as a counted reprise");
}

/// A script whose first verdict call goes out and does not come back.
fn cut_after_the_send(fx: &Script) {
    *fx.seat_calls.lock().unwrap() = vec![1];
    fx.judged.lock().unwrap().push_back(None);
}

#[tokio::test]
async fn a_seat_cut_after_the_send_counts_its_whole_reservation() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["proof"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    cut_after_the_send(&fx);
    *fx.evidence_chars.lock().unwrap() = 40_000;
    drive::drive(&pool, &fx, "m1").await;
    answer(&pool, &fx, HANDOFF).await;
    let line = verdicts(&pool, "m1").await.remove(0);
    let detail = &line.detail;
    let first = detail["estimates"][0].as_f64().unwrap();
    assert!(first > 0.0);
    assert!(
        line.cost_usd >= first - 1e-9,
        "the cut seat counts {} of the {first} it reserved",
        line.cost_usd
    );
    assert_eq!(line.outcome, Some(Outcome::Silent));
}

#[tokio::test]
async fn a_seat_asked_twice_for_an_empty_answer_counts_both_calls() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["proof"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    *fx.seat_calls.lock().unwrap() = vec![2, 1];
    drive::drive(&pool, &fx, "m1").await;
    answer(&pool, &fx, HANDOFF).await;
    let line = verdicts(&pool, "m1").await.remove(0);
    let estimates: Vec<f64> = serde_json::from_value(line.detail["estimates"].clone()).unwrap();
    let expected = estimates[0] * 2.0 + estimates[1..].iter().sum::<f64>();
    assert!(
        (line.cost_usd - expected).abs() < 1e-6,
        "{} counted, {expected} expected",
        line.cost_usd
    );
    assert!(line.cost_usd <= line.reserved_usd + 1e-9);
}

#[tokio::test]
async fn no_seat_of_the_verdict_is_asked_without_its_price() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["proof"]).await;
    started(&pool, "m1", "/t1").await;
    let models = verdict_models();
    assert!(models.len() >= 2, "{models:?}");
    let fx = Script::default();
    fx.unpriced
        .lock()
        .unwrap()
        .push(models[models.len() - 1].clone());
    drive::drive(&pool, &fx, "m1").await;
    let drove = answer(&pool, &fx, HANDOFF).await;
    assert!(
        matches!(&drove, Drove::Stopped(why) if why.contains("no price")),
        "{drove:?}"
    );
    assert_eq!(*fx.judge_calls.lock().unwrap(), 0);
    assert!(
        verdicts(&pool, "m1").await.is_empty(),
        "a line was reserved"
    );
}

#[tokio::test]
async fn the_verdict_reserves_each_seat_at_its_price_for_the_real_length_of_the_call() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["proof"]).await;
    started(&pool, "m1", "/t1").await;
    let models = verdict_models();
    let fx = Script::default();
    // The first seat is cheap, the others a hundred times dearer.
    for model in &models[1..] {
        fx.dear.lock().unwrap().push((model.clone(), (2.0, 8.0)));
    }
    *fx.evidence_chars.lock().unwrap() = 10_000;
    drive::drive(&pool, &fx, "m1").await;
    answer(&pool, &fx, HANDOFF).await;
    let line = verdicts(&pool, "m1").await.remove(0);
    let chars = usize::try_from(line.detail["promptChars"].as_u64().unwrap()).unwrap();
    assert!(chars > 10_000, "the evidence is part of the call's length");
    let mut expected = 0.0;
    for (n, model) in models.iter().enumerate() {
        let price = if n == 0 { (1.0, 4.0) } else { (2.0, 8.0) };
        let _ = model;
        expected += estimate(price, chars, 4_000) * 2.0;
    }
    assert!(
        (line.reserved_usd - expected).abs() < 1e-5,
        "reserved {} against {expected}",
        line.reserved_usd
    );
    assert!(line.cost_usd <= line.reserved_usd + 1e-9);
}

#[tokio::test]
async fn a_verdict_the_role_cannot_hold_whole_is_not_asked_at_all() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["proof"]).await;
    started(&pool, "m1", "/t1").await;
    let cap = ledger::load(&pool, "m1").await.unwrap().row.caps["verdict"];
    let models = verdict_models();
    // Priced so that the whole sum is half as much again as the role's cap,
    // and half of it would fit: all the seats or none, never a part.
    let per_token = 1.5 * cap / (2.0 * models.len() as f64 * 0.004);
    let fx = Script::default();
    for model in models {
        fx.dear.lock().unwrap().push((model, (0.0, per_token)));
    }
    drive::drive(&pool, &fx, "m1").await;
    let drove = answer(&pool, &fx, HANDOFF).await;
    assert!(
        matches!(&drove, Drove::Stopped(why) if why.contains("no budget")),
        "{drove:?}"
    );
    assert_eq!(*fx.judge_calls.lock().unwrap(), 0);
    assert!(verdicts(&pool, "m1").await.is_empty());
}

#[test]
fn the_seats_together_hold_only_when_every_seat_does() {
    let seat = |held: Option<bool>, calls: u32| SeatJudgement { held, calls };
    assert_eq!(verdict::outcome_of(&[]), Outcome::Silent);
    assert_eq!(
        verdict::outcome_of(&[seat(Some(true), 1), seat(Some(true), 1)]),
        Outcome::Held
    );
    assert_eq!(
        verdict::outcome_of(&[seat(Some(true), 1), seat(Some(false), 1)]),
        Outcome::NotHeld
    );
    assert_eq!(
        verdict::outcome_of(&[seat(Some(false), 1), seat(None, 1)]),
        Outcome::Silent,
        "a seat with nothing readable makes the round a silence"
    );
}

#[test]
fn a_judgement_is_written_whole_and_read_back_or_not_at_all() {
    let models = vec!["a".to_string(), "b".to_string()];
    let judged = verdict::Judged {
        why: "no".into(),
        seats: vec![
            SeatJudgement {
                held: Some(false),
                calls: 2,
            },
            SeatJudgement {
                held: None,
                calls: 0,
            },
        ],
    };
    let detail = verdict::detail(&models, &[0.1, 0.2], 100, &judged);
    assert_eq!(verdict::read(&detail), Some(judged.seats.clone()));
    // A seat missing, a word that is not a judgement, a count that is not one.
    let mut short = detail.clone();
    short["seats"].as_array_mut().unwrap().pop();
    assert_eq!(verdict::read(&short), None);
    let mut word = detail.clone();
    word["seats"][0]["held"] = serde_json::json!("yes");
    assert_eq!(verdict::read(&word), None);
    let mut count = detail.clone();
    count["seats"][0]["calls"] = serde_json::json!(-1);
    assert_eq!(verdict::read(&count), None);
    assert_eq!(verdict::read(&serde_json::json!({})), None);
}

#[test]
fn the_calls_sent_are_counted_at_each_seats_estimate() {
    let seats = [
        SeatJudgement {
            held: Some(true),
            calls: 2,
        },
        SeatJudgement {
            held: None,
            calls: 1,
        },
        SeatJudgement {
            held: None,
            calls: 0,
        },
    ];
    let estimates = [0.5, 0.25, 4.0];
    assert!((verdict::counted(&estimates, &seats, 99.0) - 1.25).abs() < 1e-9);
    // Nothing known of the seats: the whole reservation.
    assert!((verdict::counted(&estimates, &[], 99.0) - 99.0).abs() < 1e-9);
    assert!((verdict::counted(&estimates, &seats[..2], 99.0) - 99.0).abs() < 1e-9);
    assert!((verdict::reservation(&estimates) - 9.5).abs() < 1e-9);
    let _ = Phase::Control;
}
