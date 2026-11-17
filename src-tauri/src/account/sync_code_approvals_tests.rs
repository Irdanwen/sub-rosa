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
        command: Some(format!("pnpm --dir {FOLDER} test --filter orchard-{n}")),
        ..Subject::default()
    }
}

/// What the plugin does when the runtime waits on a call the rules asked
/// about: the candidate (from `/rules/decide`), then the request.
async fn ask(mac: &Device, n: u32) -> String {
    // Distinct from the desk tests' ids: one list of candidates per process.
    let call = format!("bench_{n}");
    desk::remember(desk::Candidate {
        run_id: APPROVAL_RUN.into(),
        session_id: "sess".into(),
        call_id: call.clone(),
        rule_key: "0123456789abcdef".into(),
        subject: subject(n),
        root: Some(FOLDER.into()),
    });
    match desk::open(
        &mac.pool,
        APPROVAL_RUN,
        "sess",
        &call,
        "0123456789abcdef",
        Some(approvals::APPROVAL_WAIT_SECONDS),
        None,
        chrono::Utc::now(),
    )
    .await
    .unwrap()
    {
        Some(desk::Opened::Phone(id)) => id,
        other => panic!("a supervised run opens a request for the phone: {other:?}"),
    }
}

/// The person accepts, on the Mac, the key the Mac shows: the fingerprint
/// both screens show (here read from each side's own listing).
async fn accept_on_mac(mac: &Device, phone: &Device) {
    let on_phone = approvals::list_keys(&phone.pool).await.unwrap();
    let mine = on_phone
        .iter()
        .find(|k| k.here && k.revoked_at.is_none())
        .unwrap();
    let on_mac = approvals::list_keys(&mac.pool).await.unwrap();
    let shown = on_mac.iter().find(|k| k.id == mine.id).unwrap();
    assert_eq!(
        shown.fingerprint, mine.fingerprint,
        "both screens show one fingerprint"
    );
    assert!(!shown.accepted_here);
    desk::accept(&mac.pool, &shown.id, &shown.fingerprint, chrono::Utc::now())
        .await
        .unwrap();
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
    approvals::enroll(&phone.pool, keys.clone(), "Phone", chrono::Utc::now())
        .await
        .unwrap();
    phone.sync(&key).await.unwrap();
    mac.sync(&key).await.unwrap();
    accept_on_mac(&mac, &phone).await;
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
    // The run's folder is written `.`: no absolute path reaches the phone.
    assert_eq!(seen[0].summary, "pnpm --dir . test --filter orchard-1");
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

/// E1 (audit of C6.2, B1 rejoué): a third device admitted to the vault
/// enrolls its own key (a software key that calls itself an enclave key)
/// and signs "once". Without the person's acceptance on the Mac, refused.
#[tokio::test]
async fn a_vault_peers_key_signs_nothing_on_the_mac() {
    let (service, key, mac, _phone, _keys) = bench().await;
    let laptop = reader(&service, "laptop").await;
    let rogue = Arc::new(software::Keys::default());
    approvals::enroll(&laptop.pool, rogue.clone(), "Phone", chrono::Utc::now())
        .await
        .unwrap();
    laptop.sync(&key).await.unwrap();
    mac.sync(&key).await.unwrap();
    let request = ask(&mac, 50).await;
    mac.sync(&key).await.unwrap();
    laptop.sync(&key).await.unwrap();
    let decision = approvals::decide(
        &laptop.pool,
        &request,
        "once",
        rogue.clone(),
        chrono::Utc::now(),
        || {},
    )
    .await
    .unwrap();
    laptop.sync(&key).await.unwrap();
    mac.sync(&key).await.unwrap();
    let handed =
        desk::await_decision(&mac.pool, &request, std::time::Duration::from_millis(50)).await;
    assert_eq!(handed["decision"], Value::Null, "{handed}");
    let reason: String = query("SELECT reason FROM code_approval_verdicts WHERE decision_id=?1")
        .bind(&decision)
        .fetch_one(&mac.pool)
        .await
        .unwrap()
        .get("reason");
    assert_eq!(reason, "key_not_accepted");
    // The Mac lists it as declared, not accepted.
    let listed = approvals::list_keys(&mac.pool).await.unwrap();
    let rogue_key = listed.iter().find(|k| k.device_id == "laptop").unwrap();
    assert!(!rogue_key.accepted_here);
    assert_eq!(rogue_key.declared_protection, "secure_enclave_biometry");
}

/// M6 (audit of C6.2, B2 rejoué): the person revokes the phone's key; a
/// vault peer writes the row back without its revocation. The Mac sets the
/// row aside and refuses what the revoked key signs.
#[tokio::test]
async fn a_revocation_a_peer_undoes_stays_on_the_mac() {
    let (service, key, mac, phone, keys) = bench().await;
    let laptop = reader(&service, "laptop").await;
    // The laptop's own key is accepted on the Mac too, so the Mac stays
    // supervised once the phone's is revoked.
    let laptop_keys = Arc::new(software::Keys::default());
    approvals::enroll(&laptop.pool, laptop_keys, "Laptop", chrono::Utc::now())
        .await
        .unwrap();
    laptop.sync(&key).await.unwrap();
    mac.sync(&key).await.unwrap();
    accept_on_mac(&mac, &laptop).await;
    laptop.sync(&key).await.unwrap();
    let phone_key = approvals::own_key(&phone.pool).await.unwrap().unwrap();
    approvals::revoke_key(&phone.pool, &phone_key, chrono::Utc::now())
        .await
        .unwrap();
    phone.sync(&key).await.unwrap();
    mac.sync(&key).await.unwrap();
    laptop.sync(&key).await.unwrap();
    // The peer cannot even write it back locally (the row's own trigger);
    // it deletes it and enrolls it again under its id, alive.
    assert!(
        query("UPDATE code_approval_keys SET revoked_at=NULL WHERE id=?1")
            .bind(&phone_key)
            .execute(&laptop.pool)
            .await
            .is_err()
    );
    let row = query("SELECT * FROM code_approval_keys WHERE id=?1")
        .bind(&phone_key)
        .fetch_one(&laptop.pool)
        .await
        .unwrap();
    let (device, public_key): (String, String) = (row.get("device_id"), row.get("public_key"));
    query("DELETE FROM code_approval_keys WHERE id=?1")
        .bind(&phone_key)
        .execute(&laptop.pool)
        .await
        .unwrap();
    // The deletion reaches the Mac first: the row alive that follows is a
    // fresh insert there, which only the admission's check can refuse.
    laptop.sync(&key).await.unwrap();
    mac.sync(&key).await.unwrap();
    assert_eq!(
        mac.count(
            "SELECT count(*) AS n FROM code_approval_keys WHERE id=?",
            &phone_key
        )
        .await,
        0
    );
    query("INSERT INTO code_approval_keys(id,device_id,device_name,public_key,algorithm,protection,created_at,revoked_at) VALUES(?1,?2,'Phone',?3,?4,'secure_enclave_biometry',?5,NULL)")
        .bind(&phone_key)
        .bind(&device)
        .bind(&public_key)
        .bind(approvals::ALGORITHM)
        .bind(chrono::Utc::now().to_rfc3339())
        .execute(&laptop.pool)
        .await
        .unwrap();
    laptop.sync(&key).await.unwrap();
    mac.sync(&key).await.unwrap();
    let alive = mac
        .count(
            "SELECT count(*) AS n FROM code_approval_keys WHERE id=? AND revoked_at IS NULL",
            &phone_key,
        )
        .await;
    assert_eq!(alive, 0, "the row written back alive is set aside");
    // Whatever the revoked key signs is refused.
    let request = ask(&mac, 51).await;
    mac.sync(&key).await.unwrap();
    phone.sync(&key).await.unwrap();
    use crate::code::approvals::device_key::Signer as _;
    let row = query("SELECT * FROM code_approval_requests WHERE id=?1")
        .bind(&request)
        .fetch_one(&phone.pool)
        .await
        .unwrap();
    let mut d = approvals::Decision {
        id: uuid::Uuid::new_v4().to_string(),
        request_id: request.clone(),
        run_id: row.get("run_id"),
        call_id: row.get("call_id"),
        args_sha256: row.get("args_sha256"),
        nonce: row.get("nonce"),
        expires_at: row.get("expires_at"),
        choice: "once".into(),
        device_id: "phone".into(),
        key_id: phone_key.clone(),
        signed_at: chrono::Utc::now().to_rfc3339(),
        signature: String::new(),
    };
    let der = keys
        .sign(&phone_key, &d.signed_message("account-one"))
        .unwrap();
    d.signature = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, der);
    query("INSERT INTO code_approval_decisions(id,request_id,run_id,call_id,args_sha256,nonce,expires_at,choice,device_id,key_id,signed_at,signature) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)")
        .bind(&d.id).bind(&d.request_id).bind(&d.run_id).bind(&d.call_id)
        .bind(&d.args_sha256).bind(&d.nonce).bind(&d.expires_at).bind(&d.choice)
        .bind(&d.device_id).bind(&d.key_id).bind(&d.signed_at).bind(&d.signature)
        .execute(&phone.pool)
        .await
        .unwrap();
    phone.sync(&key).await.unwrap();
    mac.sync(&key).await.unwrap();
    let handed =
        desk::await_decision(&mac.pool, &request, std::time::Duration::from_millis(50)).await;
    assert_eq!(handed["decision"], Value::Null, "{handed}");
    let reason: String = query("SELECT reason FROM code_approval_verdicts WHERE decision_id=?1")
        .bind(&d.id)
        .fetch_one(&mac.pool)
        .await
        .unwrap()
        .get("reason");
    assert_eq!(reason, "unknown_key");
}
