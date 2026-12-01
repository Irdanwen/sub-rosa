//! The handshake, and the deadline of a turn (pass 2 of C7.5: E2, E5).

use std::time::{Duration, Instant};

use sqlx::query::query;
use sqlx::row::Row as _;

use super::drive::{self, Drove};
use super::ledger;
use super::surface;
use super::test_support::{mandate_with_cards, pool, price_of, seats, started, Script, CHECKS};
use super::turns::TurnReport;
use super::{State, Status};

#[test]
fn a_surface_listens_for_its_lease_and_not_a_moment_after() {
    let now = Instant::now();
    surface::bye();
    assert!(!surface::listening_at(now));
    surface::hello_at(now);
    assert!(surface::listening_at(now));
    assert!(surface::listening_at(
        now + surface::LEASE - Duration::from_millis(1)
    ));
    assert!(!surface::listening_at(now + surface::LEASE));
    surface::bye();
    assert!(!surface::listening_at(now));
}

#[tokio::test]
async fn a_loop_does_not_start_without_a_surface() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    let refused = drive::start(
        &pool,
        &price_of,
        &drive::Launch {
            mandate_id: "m1",
            composition: "power",
            seats: &seats(),
            tree: "/t1",
            brief: "b",
            confirmed: true,
            surface_listening: false,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(refused.code, "code_team_no_surface");
    assert!(
        ledger::load(&pool, "m1").await.is_err(),
        "a loop was written"
    );
}

#[tokio::test]
async fn with_no_surface_no_turn_is_reserved_at_any_launch() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let silent = Script::default();
    *silent.no_surface.lock().unwrap() = true;
    for launch in 0..4 {
        drive::forget_process_of(&pool).await;
        let swept = drive::resume_pool(&pool, &silent).await;
        assert!(
            matches!(swept[0].1, Drove::Later(_)),
            "launch {launch}: {swept:?}"
        );
        let snapshot = ledger::load(&pool, "m1").await.unwrap();
        assert_eq!(
            snapshot.row.status,
            Status::Running,
            "the loop is not failed"
        );
        assert_eq!(
            snapshot.lines.len(),
            2,
            "only the two phases before the cards"
        );
        assert!(snapshot.cards[0].spent_usd.abs() < 1e-12);
        assert!(silent.emitted().is_empty());
    }
    // A surface comes: the loop goes on from where it was.
    let listening = Script::default();
    let swept = drive::resume_pool(&pool, &listening).await;
    assert!(matches!(swept[0].1, Drove::Parked(_)), "{swept:?}");
    assert_eq!(listening.emitted().len(), 1);
}

#[tokio::test]
async fn a_turn_out_too_long_is_lost_and_counted_and_its_late_report_is_not_taken() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    drive::drive(&pool, &fx, "m1").await;
    let first = fx.last();
    // The window was reloaded: nobody will report. The turn's deadline passes.
    drive::mark_live_for(&first.line_id, Duration::from_millis(20));
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(!drive::live(&first.line_id));
    let fresh = Script::default();
    let swept = drive::resume_pool(&pool, &fresh).await;
    assert!(matches!(swept[0].1, Drove::Parked(_)), "{swept:?}");
    let lost = ledger::line(&pool, &first.line_id).await.unwrap().unwrap();
    assert_eq!(lost.state, State::Lost);
    let again = fresh.last();
    assert_eq!((again.role.as_str(), again.attempt), ("check_author", 1));
    // The late report of the first turn changes nothing.
    let late = drive::report_turn(
        &pool,
        &fresh,
        &TurnReport {
            line_id: first.line_id.clone(),
            reply: Some(CHECKS.into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(late, Drove::Parked(first.line_id));
    let spent: f64 = query("SELECT spent_usd FROM code_team_tasks")
        .fetch_one(&pool)
        .await
        .unwrap()
        .get("spent_usd");
    assert!(
        (spent - lost.reserved_usd).abs() < 1e-9,
        "counted once, as lost"
    );
}

#[tokio::test]
async fn a_turn_inside_its_deadline_stays_alive() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    drive::drive(&pool, &fx, "m1").await;
    let line = fx.last().line_id;
    assert!(drive::live(&line));
    let swept = drive::resume_pool(&pool, &Script::default()).await;
    assert_eq!(swept[0].1, Drove::Parked(line));
}

/// A turn that has no runtime place is not reserved: the chat in Code mode
/// keeps its place, the loop waits, and nothing is spent (lot C7.6, pass 2).
#[tokio::test]
async fn with_no_runtime_place_no_turn_is_reserved_and_the_loop_says_why() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let crowded = Script::default();
    *crowded.no_runtime_place.lock().unwrap() = true;
    let drove = drive::drive(&pool, &crowded, "m1").await;
    assert_eq!(drove, Drove::Later(drive::NO_RUNTIME_PLACE.into()));
    assert!(crowded.emitted().is_empty(), "no turn was asked");
    let snapshot = ledger::load(&pool, "m1").await.unwrap();
    assert!(
        snapshot.lines.iter().all(|line| !line.paid),
        "no paid line was written, nothing was reserved"
    );
    // The place frees: the same loop goes on.
    *crowded.no_runtime_place.lock().unwrap() = false;
    assert!(matches!(
        drive::drive(&pool, &crowded, "m1").await,
        Drove::Parked(_)
    ));
}
