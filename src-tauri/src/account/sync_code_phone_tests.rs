//! A turn spoken on the phone (lot C6.3, ADR-0130 addendum), on the
//! two-device bench: the phone signs an instruction, the Mac's pass judges
//! it like a decision and hands it to the run, the run's intent travels
//! back, the phone confirms it, and the run is told to go ahead. The P6
//! gate's round trip is measured with the product's drivers on both sides.
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::*;
use crate::code::approvals::{self, desk, device_key::software};
use crate::code::phone::{self, desk as phone_desk};

const SEALED_RUN: &str = "run_0192f4a1b2c37d4e8f9a0b1c2d3e4f62";
const TIMED_RUN: &str = "run_0192f4a1b2c37d4e8f9a0b1c2d3e4f63";

async fn bench(
    run: &str,
) -> (
    Service,
    Zeroizing<[u8; 32]>,
    Device,
    Device,
    Arc<software::Keys>,
) {
    let service = Service::start().await;
    let key = crypto::random_key();
    let (mac, phone) = (
        reader(&service, "mac").await,
        reader(&service, "phone").await,
    );
    start_run(&mac, run).await;
    // The run's live session on the Mac: where its turns are handed.
    phone_desk::sessions_for_tests(run, &["sess"]);
    let keys = Arc::new(software::Keys::default());
    approvals::enroll(&phone.pool, keys.clone(), "Phone", chrono::Utc::now())
        .await
        .unwrap();
    phone.sync(&key).await.unwrap();
    mac.sync(&key).await.unwrap();
    let mine = approvals::list_keys(&phone.pool)
        .await
        .unwrap()
        .into_iter()
        .find(|k| k.here)
        .unwrap();
    desk::accept(&mac.pool, &mine.id, &mine.fingerprint, chrono::Utc::now())
        .await
        .unwrap();
    mac.sync(&key).await.unwrap();
    phone.sync(&key).await.unwrap();
    (service, key, mac, phone, keys)
}

fn handed(turn: &str) -> Option<String> {
    phone_desk::PERFORMED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .find_map(|a| match a {
            phone_desk::Action::Say { turn_id, text, .. } if turn_id == turn => Some(text.clone()),
            _ => None,
        })
}

async fn until(check: impl Fn() -> bool) {
    let started = Instant::now();
    while !check() {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "never handed over"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn a_spoken_instruction_travels_sealed_and_reaches_the_run_once() {
    let (service, key, mac, phone, keys) = bench(SEALED_RUN).await;
    let said = "Rename the orchard ledger helper";
    let turn = phone::send(
        &phone.pool,
        SEALED_RUN,
        phone::SAY,
        said,
        keys.clone(),
        chrono::Utc::now(),
        || {},
    )
    .await
    .unwrap();
    phone.sync(&key).await.unwrap();
    // Sealed: the service sees neither the words nor the run.
    for revision in service.revisions(&turn).await {
        assert_eq!(revision.kind, "artifact");
        for clear in ["orchard", "ledger", SEALED_RUN] {
            assert!(!revision.ciphertext.contains(clear), "{clear} in clear");
        }
    }
    // The Mac's pass judges it (settle) and hands it over.
    mac.sync(&key).await.unwrap();
    let text = handed(&turn).expect("handed to the run");
    assert!(text.contains(said));
    assert!(phone_desk::held(SEALED_RUN).is_some());
    // A pass more changes nothing: one hand-over.
    mac.sync(&key).await.unwrap();
    let count = phone_desk::PERFORMED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .filter(|a| matches!(a, phone_desk::Action::Say { turn_id, .. } if *turn_id == turn))
        .count();
    assert_eq!(count, 1);
}

/// The P6 gate for a spoken turn, with the product's drivers on both sides:
/// the instruction, phone to the run's hand-over; the intent, Mac to phone;
/// the confirmation, phone to the go-ahead. Thirty samples each.
#[tokio::test]
async fn a_spoken_turn_round_trip_through_the_products_drivers() {
    let (_service, key, mac, phone, keys) = bench(TIMED_RUN).await;
    let seen = std::sync::Arc::new(tokio::sync::Notify::new());
    let drivers = drive(
        mac.pool.clone(),
        session_of(&mac, "mac"),
        phone.pool.clone(),
        session_of(&phone, "phone"),
        *key,
        seen.clone(),
    );
    let (mut said, mut stated, mut confirmed, mut round) = (vec![], vec![], vec![], vec![]);
    for n in 0..30u32 {
        tokio::time::sleep(Duration::from_millis(u64::from(n) * 313 % 1900)).await;
        let started = Instant::now();
        let wake = drivers.phone_wake.clone();
        let turn = phone::send(
            &phone.pool,
            TIMED_RUN,
            phone::SAY,
            &format!("Add test number {n} for the ledger"),
            keys.clone(),
            chrono::Utc::now(),
            move || wake.notify_one(),
        )
        .await
        .unwrap();
        until(|| handed(&turn).is_some()).await;
        said.push(started.elapsed());
        // The run's turn ends with its intent.
        let intent = phone_desk::turn_ended(
            &mac.pool,
            TIMED_RUN,
            "sess",
            &phone_desk::say_text(&turn, "x"),
            &format!("Intent: Add test {n}.\nFiles: tests/ledger_{n}.rs"),
            chrono::Utc::now(),
        )
        .await
        .unwrap()
        .expect("the held turn states its intent");
        let shown = Instant::now();
        until_seen(&seen, async || {
            approvals::list_requests(&phone.pool)
                .await
                .unwrap()
                .iter()
                .any(|r| r.id == intent && r.status == "open")
        })
        .await;
        stated.push(shown.elapsed());
        let answered = Instant::now();
        let wake = drivers.phone_wake.clone();
        approvals::decide(
            &phone.pool,
            &intent,
            "once",
            keys.clone(),
            chrono::Utc::now(),
            move || wake.notify_one(),
        )
        .await
        .unwrap();
        let go = format!("{intent}-go");
        until(|| handed(&go).is_some()).await;
        confirmed.push(answered.elapsed());
        round.push(started.elapsed());
        assert!(phone_desk::held(TIMED_RUN).is_none());
    }
    for (label, list) in [
        ("instruction, phone to the run", &mut said),
        ("intent, Mac to phone", &mut stated),
        ("confirmation, phone to the go-ahead", &mut confirmed),
        ("whole turn (three legs, the person instant)", &mut round),
    ] {
        list.sort();
        println!(
            "spoken turn latency, {label}: p50 {:?}, p95 {:?}, max {:?} ({} samples)",
            percentile(list, 50.0),
            percentile(list, 95.0),
            list.last().unwrap(),
            list.len()
        );
    }
    assert!(percentile(&said, 95.0) < Duration::from_secs(5));
    assert!(percentile(&confirmed, 95.0) < Duration::from_secs(5));
    drop(drivers);
}
