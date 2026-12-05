//! A confidential team asks no seat of the verdict that the operator does not
//! declare private (C7.7 pass 4, audit of 2026-12-04, M1): the barrier of the
//! loop before anything is reserved, and the barrier of the call itself.

use super::drive::{self, Drove};
use super::effects::AppEffects;
use super::test_support::{answer, mandate_with_cards, pool, price_of, Script, HANDOFF};
use super::verdict::{self, Case};
use super::{ledger, Status};
use crate::code::team::roles::{Catalog, Roles, CONFIDENTIAL};

/// A confidential roster over a catalog that serves and declares private
/// every model the composition names.
fn confidential_seats() -> (Vec<ledger::SeatRow>, Vec<String>) {
    let roles = Roles::shipped().unwrap();
    let found = roles.composition(CONFIDENTIAL).unwrap();
    let every: Vec<String> = found
        .models
        .values()
        .flatten()
        .cloned()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let catalog = Catalog::new(
        every
            .iter()
            .map(|id| (id.clone(), Some("private".to_string()))),
    );
    let roster = roles
        .roster(CONFIDENTIAL, &Default::default(), &catalog)
        .unwrap();
    let seats = roster
        .seats
        .iter()
        .map(|seat| ledger::SeatRow {
            role: seat.role.clone(),
            model: seat.model.clone(),
        })
        .collect();
    (seats, every)
}

async fn started_confidential(pool: &sqlx_sqlite::SqlitePool, seats: &[ledger::SeatRow]) {
    drive::start(
        pool,
        &price_of,
        &drive::Launch {
            parallel: 0,
            mandate_id: "m1",
            composition: CONFIDENTIAL,
            seats,
            tree: "/t1",
            brief: "A small Rust project.",
            confirmed: true,
            surface_listening: true,
        },
    )
    .await
    .unwrap();
}

/// Plays a card of kind proof to the verdict: the builder's turn, then the app's.
async fn to_the_verdict(pool: &sqlx_sqlite::SqlitePool, fx: &Script) -> Drove {
    drive::drive(pool, fx, "m1").await;
    answer(pool, fx, HANDOFF).await
}

#[tokio::test]
async fn a_confidential_loop_asks_no_seat_the_operator_does_not_declare_private() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["proof"]).await;
    let (seats, _) = confidential_seats();
    started_confidential(&pool, &seats).await;
    // The operator declares the verdict seats' models, but one of them is anonymized now.
    let fx = Script::default();
    let verdict_models: Vec<String> = seats
        .iter()
        .filter(|seat| seat.role == "verdict")
        .map(|seat| seat.model.clone())
        .collect();
    for model in &verdict_models {
        fx.declared
            .lock()
            .unwrap()
            .insert(model.clone(), "private".into());
    }
    fx.declared
        .lock()
        .unwrap()
        .insert(verdict_models[1].clone(), "anonymized".into());
    let drove = to_the_verdict(&pool, &fx).await;
    let Drove::Stopped(why) = drove else {
        panic!("not stopped: {drove:?}");
    };
    assert!(
        why.contains(&verdict_models[1]) && why.contains("confidential"),
        "{why}"
    );
    // Nothing was asked, and nothing was reserved for a question never sent.
    assert_eq!(*fx.judge_calls.lock().unwrap(), 0);
    let snapshot = ledger::load(&pool, "m1").await.unwrap();
    assert_eq!(snapshot.row.status, Status::Failed);
    assert!(
        snapshot.lines.iter().all(|line| line.role != "verdict"),
        "a verdict line was reserved"
    );
}

#[tokio::test]
async fn a_confidential_loop_that_declares_nothing_asks_no_seat() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["proof"]).await;
    let (seats, _) = confidential_seats();
    started_confidential(&pool, &seats).await;
    // An effect that says nothing of privacy: it fails closed.
    let fx = Script::default();
    let drove = to_the_verdict(&pool, &fx).await;
    assert!(matches!(drove, Drove::Stopped(_)), "{drove:?}");
    assert_eq!(*fx.judge_calls.lock().unwrap(), 0);
}

#[tokio::test]
async fn a_confidential_loop_asks_its_seats_when_every_one_is_private_and_marks_the_case() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["proof"]).await;
    let (seats, every) = confidential_seats();
    started_confidential(&pool, &seats).await;
    let fx = Script::default();
    for model in &every {
        fx.declared
            .lock()
            .unwrap()
            .insert(model.clone(), "e2ee".into());
    }
    let drove = to_the_verdict(&pool, &fx).await;
    assert!(!matches!(drove, Drove::Stopped(_)), "{drove:?}");
    assert_eq!(*fx.judge_calls.lock().unwrap(), 1);
    assert_eq!(*fx.private_cases.lock().unwrap(), vec![true]);
}

#[tokio::test]
async fn the_other_team_is_not_held_to_it() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["proof"]).await;
    super::test_support::started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    // The script declares nothing, and a power team asks its seats all the same.
    let drove = to_the_verdict(&pool, &fx).await;
    assert!(!matches!(drove, Drove::Stopped(_)), "{drove:?}");
    assert_eq!(*fx.judge_calls.lock().unwrap(), 1);
    assert_eq!(*fx.private_cases.lock().unwrap(), vec![false]);
}

/// The call itself: the effects the app runs refuse before every call, whatever the loop said.
#[tokio::test]
async fn the_apps_judge_sends_nothing_to_a_model_not_declared_private_in_a_confidential_case() {
    let fx = AppEffects::without_app();
    let models = vec!["deepseek-v4-pro".to_string(), "grok-4-7".to_string()];
    let case = Case::new("You judge.", "Evidence.", true);
    let judged = super::drive::Effects::judge(&fx, &models, &case).await;
    assert_eq!(judged.seats.len(), 2);
    assert!(
        judged
            .seats
            .iter()
            .all(|seat| seat.calls == 0 && seat.held.is_none()),
        "{judged:?}"
    );
    assert!(
        judged.why.contains("deepseek-v4-pro") && judged.why.contains("confidential"),
        "{}",
        judged.why
    );
}

#[test]
fn the_barrier_is_asked_before_each_call_and_only_of_a_confidential_case() {
    let case = |private_only| Case::new("", "", private_only);
    let declares = |model: &str| match model {
        "a" => Some("private".to_string()),
        "b" => Some("e2ee".to_string()),
        "c" => Some("anonymized".to_string()),
        _ => None,
    };
    for model in ["a", "b"] {
        assert!(
            verdict::held_private(&case(true), model, &declares).is_ok(),
            "{model}"
        );
    }
    for model in ["c", "d"] {
        let sentence = verdict::held_private(&case(true), model, &declares).unwrap_err();
        assert!(
            sentence.contains(model) && sentence.contains("confidential"),
            "{sentence}"
        );
        assert!(
            verdict::held_private(&case(false), model, &declares).is_ok(),
            "{model}"
        );
    }
}

/// Every step the loop hands to the app carries the team's flag, not only the case (audit of
/// 2026-12-04, X7): the adoption of the checks is handed the work of a confidential team marked
/// so, and the work of a power team marked not.
#[tokio::test]
async fn the_work_handed_to_the_adoption_carries_the_flag_of_its_team() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    let (seats, every) = confidential_seats();
    started_confidential(&pool, &seats).await;
    let fx = Script::default();
    for model in &every {
        fx.declared
            .lock()
            .unwrap()
            .insert(model.clone(), "e2ee".into());
    }
    drive::drive(&pool, &fx, "m1").await;
    answer(&pool, &fx, super::test_support::CHECKS).await;
    assert_eq!(*fx.adopt_private.lock().unwrap(), vec![true]);

    let other = super::test_support::pool().await;
    mandate_with_cards(&other, "m1", &["red_green"]).await;
    super::test_support::started(&other, "m1", "/t1").await;
    let fx = Script::default();
    drive::drive(&other, &fx, "m1").await;
    answer(&other, &fx, super::test_support::CHECKS).await;
    assert_eq!(*fx.adopt_private.lock().unwrap(), vec![false]);
}
