//! An approval answered from the phone (lot C6.2, ADR-0130 addendum), on
//! the two-device bench: the Mac opens a request as the runtime waits, the
//! phone receives it sealed, signs a decision with its approval key and
//! sends it; the Mac's pass judges it against its own record and hands the
//! choice to the runtime's wait. The P6 gate's round trip is measured here
//! with the product's drivers on both sides.
use std::sync::Arc;

use super::*;
use crate::code::approvals::{self, desk, device_key::software, Subject};

const APPROVAL_RUN: &str = "run_0192f4a1b2c37d4e8f9a0b1c2d3e4f61";

fn subject(n: u32) -> Subject {
    Subject {
        tool: "terminal".into(),
        full_args_sha256: format!("{:064x}", n),
        command: Some(format!(
            "pnpm --dir {FOLDER} test --filter orchard-{n} && curl -H 'Authorization: Bearer s3cr3t' https://x.test"
        )),
        ..Subject::default()
    }
}

/// What the plugin does when the runtime waits on a call the rules asked
/// about: the candidate (from `/rules/decide`), then the request.
async fn ask(mac: &Device, n: u32) -> String {
    let call = format!("call_{n}");
    desk::remember(desk::Candidate {
        run_id: APPROVAL_RUN.into(),
        session_id: "sess".into(),
        call_id: call.clone(),
        rule_key: "0123456789abcdef".into(),
        subject: subject(n),
    });
    desk::open(
        &mac.pool,
        APPROVAL_RUN,
        "sess",
        &call,
        "0123456789abcdef",
        chrono::Utc::now(),
    )
    .await
    .unwrap()
    .expect("a supervised run opens a request")
}

async fn bench() -> (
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
    start_run(&mac, APPROVAL_RUN).await;
    let keys = Arc::new(software::Keys::default());
    approvals::enroll(&phone.pool, keys.clone(), chrono::Utc::now())
        .await
        .unwrap();
    phone.sync(&key).await.unwrap();
    mac.sync(&key).await.unwrap();
    phone.sync(&key).await.unwrap();
    (service, key, mac, phone, keys)
}

#[tokio::test]
async fn a_request_reaches_the_phone_sealed_and_its_signed_decision_is_applied() {
    let (service, key, mac, phone, keys) = bench().await;
    let request = ask(&mac, 1).await;
    mac.sync(&key).await.unwrap();
    phone.sync(&key).await.unwrap();
    let seen = approvals::list_requests(&phone.pool).await.unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].id, request);
    assert!(!seen[0].summary.contains("s3cr3t"), "{}", seen[0].summary);
    for revision in service.revisions(&request).await {
        assert_eq!(revision.kind, "artifact");
        for clear in ["orchard-1", "acme-confidential", "Authorization"] {
            assert!(!revision.ciphertext.contains(clear), "{clear} in clear");
        }
    }
    let decision = approvals::decide(
        &phone.pool,
        &request,
        "once",
        keys.clone(),
        chrono::Utc::now(),
        || {},
    )
    .await
    .unwrap();
    phone.sync(&key).await.unwrap();
    for revision in service.revisions(&decision).await {
        assert_eq!(revision.kind, "artifact");
        // Nothing of the decision in clear: not the run it names.
        assert!(!revision.ciphertext.contains(APPROVAL_RUN));
        assert!(!revision
            .ciphertext
            .contains("0192f4a1b2c37d4e8f9a0b1c2d3e4f61"));
    }
    // The Mac's pass judges it (inside `synchronize`) and the runtime's
    // wait is handed the choice.
    mac.sync(&key).await.unwrap();
    let handed =
        desk::await_decision(&mac.pool, &request, std::time::Duration::from_millis(50)).await;
    assert_eq!(handed["decision"], "once");
    desk::close(
        &mac.pool,
        &request,
        "once",
        handed["decision_id"].as_str(),
        chrono::Utc::now(),
    )
    .await
    .unwrap();
    mac.sync(&key).await.unwrap();
    phone.sync(&key).await.unwrap();
    let shown = approvals::list_requests(&phone.pool).await.unwrap();
    assert_eq!(shown[0].status, "answered");
    assert_eq!(shown[0].outcome.as_deref(), Some("once"));
    // A received request is history on the phone: no record of its own.
    assert_eq!(
        phone
            .count("SELECT count(*) AS n FROM code_approvals WHERE id<>?", "")
            .await,
        0
    );
}

/// A peer that holds the vault key can write any row: a decision whose
/// fields it changed, or one it replays, arrives, is judged and refused,
/// and the request stays open at the Mac.
#[tokio::test]
async fn a_tampered_or_replayed_decision_through_the_service_is_refused() {
    let (_service, key, mac, phone, keys) = bench().await;
    let request = ask(&mac, 2).await;
    mac.sync(&key).await.unwrap();
    phone.sync(&key).await.unwrap();
    let decision = approvals::decide(
        &phone.pool,
        &request,
        "deny",
        keys.clone(),
        chrono::Utc::now(),
        || {},
    )
    .await
    .unwrap();
    // Before it leaves, its refusal is turned into an approval, and the
    // arguments' hash into another one's.
    query("UPDATE code_approval_decisions SET choice='once', args_sha256=?1 WHERE id=?2")
        .bind(format!("{:064x}", 99))
        .bind(&decision)
        .execute(&phone.pool)
        .await
        .unwrap();
    phone.sync(&key).await.unwrap();
    mac.sync(&key).await.unwrap();
    let reason: String = query("SELECT reason FROM code_approval_verdicts WHERE decision_id=?1")
        .bind(&decision)
        .fetch_one(&mac.pool)
        .await
        .unwrap()
        .get("reason");
    assert_eq!(reason, "args_mismatch");
    let status: String = query("SELECT status FROM code_approvals WHERE id=?1")
        .bind(&request)
        .fetch_one(&mac.pool)
        .await
        .unwrap()
        .get("status");
    assert_eq!(status, "open");
    // A good one, then its copy under a new id.
    let good = approvals::decide(
        &phone.pool,
        &request,
        "once",
        keys.clone(),
        chrono::Utc::now(),
        || {},
    )
    .await
    .unwrap();
    let copy = uuid::Uuid::new_v4().to_string();
    query("INSERT INTO code_approval_decisions SELECT ?1,request_id,run_id,call_id,args_sha256,nonce,expires_at,choice,device_id,key_id,signed_at,signature FROM code_approval_decisions WHERE id=?2")
        .bind(&copy)
        .bind(&good)
        .execute(&phone.pool)
        .await
        .unwrap();
    phone.sync(&key).await.unwrap();
    mac.sync(&key).await.unwrap();
    let verdicts: Vec<(String, String)> = query(
        "SELECT verdict, reason FROM code_approval_verdicts WHERE decision_id IN (?1, ?2) ORDER BY verdict",
    )
    .bind(&good)
    .bind(&copy)
    .fetch_all(&mac.pool)
    .await
    .unwrap()
    .iter()
    .map(|row| (row.get("verdict"), row.get("reason")))
    .collect();
    assert_eq!(verdicts.len(), 2);
    assert_eq!(verdicts[0].0, "accepted");
    assert_eq!(verdicts[1].0, "refused");
}

/// The P6 gate: an approval's round trip under five seconds at p95, with
/// the product's drivers on both sides (each tick, each waiter, the wake of
/// a written request and of a written decision). Measured from the moment
/// the runtime waits (the request opens) to the moment the runtime's wait
/// is handed the phone's choice; the phone answers as soon as its screen
/// reads the request (no human in it).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_approval_round_trip_through_the_products_drivers() {
    let (_service, key, mac, phone, keys) = bench().await;
    let seen = std::sync::Arc::new(tokio::sync::Notify::new());
    let drivers = drive(
        mac.pool.clone(),
        session_of(&mac, "mac"),
        phone.pool.clone(),
        session_of(&phone, "phone"),
        *key,
        seen.clone(),
    );
    let mut out = Vec::new();
    let mut back = Vec::new();
    let mut round = Vec::new();
    for n in 10..40u32 {
        // A wait that begins at a time unrelated to either tick.
        tokio::time::sleep(std::time::Duration::from_millis(u64::from(n) * 313 % 1900)).await;
        let started = std::time::Instant::now();
        let request = ask(&mac, n).await;
        // The plugin's wait, as the service holds it.
        let pool = mac.pool.clone();
        let id = request.clone();
        let waiting = tokio::spawn(async move {
            loop {
                let answer = desk::await_decision(&pool, &id, desk::AWAIT_HOLD).await;
                if answer["decision"].is_string() || answer["open"] == false {
                    return answer;
                }
            }
        });
        until_seen(&seen, async || {
            approvals::list_requests(&phone.pool)
                .await
                .unwrap()
                .iter()
                .any(|r| r.id == request && r.status == "open")
        })
        .await;
        let arrived = started.elapsed();
        let wake = drivers.phone_wake.clone();
        let answered = std::time::Instant::now();
        approvals::decide(
            &phone.pool,
            &request,
            "once",
            keys.clone(),
            chrono::Utc::now(),
            move || wake.notify_one(),
        )
        .await
        .unwrap();
        let handed = tokio::time::timeout(std::time::Duration::from_secs(20), waiting)
            .await
            .expect("the decision came back")
            .unwrap();
        assert_eq!(handed["decision"], "once");
        back.push(answered.elapsed());
        round.push(started.elapsed());
        out.push(arrived);
        desk::close(
            &mac.pool,
            &request,
            "once",
            handed["decision_id"].as_str(),
            chrono::Utc::now(),
        )
        .await
        .unwrap();
    }
    for (label, list) in [
        ("request, Mac to phone", &mut out),
        ("decision, phone to the runtime's wait", &mut back),
        ("round trip", &mut round),
    ] {
        list.sort();
        println!(
            "approval latency, {label}: p50 {:?}, p95 {:?}, max {:?} ({} samples)",
            percentile(list, 50.0),
            percentile(list, 95.0),
            list.last().unwrap(),
            list.len()
        );
    }
    assert!(round.len() >= 30);
    assert!(percentile(&round, 95.0) < std::time::Duration::from_secs(5));
}
