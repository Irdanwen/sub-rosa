//! A code run supervised from the phone (lot C6.1, ADR-0130), on the
//! two-device bench of `sync_devices_tests`: the Mac runs, its mirror leaves
//! sealed, the phone learns it changed from the long wait and reads it from
//! its own database. No socket to the Mac, no clock on the phone.
use super::*;
use crate::code::mirror;
use crate::code::runs::{self, NewRun, Source};

const RUN: &str = "run_0192f4a1b2c37d4e8f9a0b1c2d3e4f60";
const OBJECT: &str = "0192f4a1-b2c3-7d4e-8f9a-0b1c2d3e4f60";
/// A folder whose name and parents must never reach the service in clear,
/// nor the phone beyond its last name.
const FOLDER: &str = "/Users/someone/clients/acme-confidential/orchard-ledger";

async fn start_run(mac: &Device) {
    runs::create(
        &mac.pool,
        &NewRun {
            id: RUN,
            folder: FOLDER,
            session_id: None,
            engine: "hermes",
            mode: "build",
            model: Some("kimi-k2-7-code"),
            budget_usd: Some(2.0),
            source: Source::App,
        },
    )
    .await
    .unwrap();
}

fn step(n: u32) -> crate::code::timeline::Step {
    crate::code::timeline::Step {
        n,
        attribution: crate::code::timeline::Attribution::Tool,
        tool_call_id: Some(format!("call_{n}")),
        tool_name: Some("patch".into()),
        args_digest: None,
        strategy: None,
        tree: format!("tree{n}"),
        before_tree: None,
        files: vec![format!("src/file{n}.rs"), format!("{FOLDER}/secret{n}")],
        uncertain: Vec::new(),
        rewound_to: None,
        cost_usd: Some(0.01),
        at: "2026-11-16T10:00:00.000Z".into(),
    }
}

/// Holds one long wait for the phone, as its waiter does, and says what it
/// answered and how long it held.
fn wait_on(phone: &Device, cursor: i64) -> tokio::task::JoinHandle<(Value, Duration)> {
    let s = Session {
        base: phone.session.base.clone(),
        account: phone.session.account.clone(),
        token: Redacted::new("phone".into()),
    };
    tokio::spawn(async move {
        let started = Instant::now();
        let answer = request_within(
            &s.base,
            Some(&s.token),
            reqwest::Method::GET,
            &format!("/api/v1/sync/wait?after={cursor}"),
            None,
            Duration::from_secs(30),
        )
        .await
        .unwrap();
        (answer, started.elapsed())
    })
}

fn percentile(sorted: &[Duration], p: f64) -> Duration {
    let rank = ((p / 100.0) * sorted.len() as f64).ceil() as usize;
    sorted[rank.clamp(1, sorted.len()) - 1]
}

// The measure is printed: it is what the lot reports.
#[allow(clippy::print_stdout)]
#[tokio::test]
async fn a_run_on_the_mac_reaches_the_phone_by_the_wait_sealed_and_without_its_path() {
    let service = Service::start().await;
    let key = crypto::random_key();
    let (mac, phone) = (
        device(&service, "mac").await,
        device(&service, "phone").await,
    );
    phone.sync(&key).await.unwrap();
    let waits_before = service.journal.lock().await.waits;
    let mut latencies = Vec::new();
    // Twenty changes of state on the Mac, each seen on the phone through the
    // wait alone: the run starts, takes steps, costs, ends.
    for n in 0..20u32 {
        let waiting = wait_on(&phone, phone.cursor().await);
        tokio::time::sleep(Duration::from_millis(50)).await;
        let written = Instant::now();
        match n {
            0 => start_run(&mac).await,
            19 => runs::set_status(&mac.pool, RUN, "completed", Some(0.42))
                .await
                .unwrap(),
            n if n % 2 == 1 => runs::put_step(&mac.pool, RUN, &step(n)).await.unwrap(),
            n => runs::set_spent(&mac.pool, RUN, f64::from(n) / 100.0)
                .await
                .unwrap(),
        }
        mac.sync(&key).await.unwrap();
        let (answer, held) = waiting.await.unwrap();
        assert_eq!(answer["changed"], true, "change {n} did not wake the wait");
        assert!(held < Duration::from_secs(2), "the wait held {held:?}");
        phone.sync(&key).await.unwrap();
        let seen = mirror::list(&phone.pool).await.unwrap();
        assert_eq!(seen.len(), 1, "change {n} did not arrive");
        latencies.push(written.elapsed());
    }
    // Every change reached the phone through one held wait.
    assert_eq!(service.journal.lock().await.waits - waits_before, 20);
    latencies.sort();
    let (p50, p95) = (percentile(&latencies, 50.0), percentile(&latencies, 95.0));
    println!("run mirror, Mac to phone through the wait: p50 {p50:?}, p95 {p95:?}");
    assert!(p95 < Duration::from_secs(2), "p95 {p95:?}");

    let there = &mirror::list(&phone.pool).await.unwrap()[0];
    assert_eq!(there.id, OBJECT);
    assert_eq!(there.project, "orchard-ledger");
    assert_eq!(there.status, "completed");
    assert_eq!(there.phase, "ended");
    assert_eq!(there.step_count, 9);
    assert!(!there.here, "the phone does not run it");
    assert_eq!(there.device_id.as_deref(), Some("mac"));
    // History: the phone holds no run of its own because a mirror arrived.
    assert_eq!(
        phone
            .count("SELECT count(*) AS n FROM code_runs WHERE id<>?", "")
            .await,
        0
    );
    let shown = serde_json::to_string(there).unwrap();
    assert!(!shown.contains("acme-confidential") && !shown.contains("/Users"));
    // The service holds routing classes and ciphertext, nothing it can read.
    let revisions = service.revisions(OBJECT).await;
    assert!(!revisions.is_empty());
    for revision in &revisions {
        assert_eq!(revision.kind, "artifact");
        for clear in ["orchard-ledger", "acme-confidential", "kimi-k2", "src/file"] {
            assert!(!revision.ciphertext.contains(clear), "{clear} in clear");
        }
        let body = verify(
            &mac.session,
            &key,
            &Change {
                sequence: revision.sequence,
                resolved_revisions: revision.resolved_revisions.clone(),
                object_id: revision.object_id.clone(),
                revision: revision.revision.clone(),
                parent_revision: revision.parent_revision.clone(),
                kind: revision.kind.clone(),
                ciphertext: revision.ciphertext.clone(),
                deleted: revision.deleted,
                operation_id: Some(revision.operation_id.clone()),
            },
        )
        .unwrap();
        assert_eq!(body["table"], "code_run_mirrors");
        assert!(!body.to_string().contains("/Users"));
    }
    // Fewer revisions than changes would be fine; more would mean a revision
    // per delta.
    assert!(revisions.len() <= 20, "{} revisions", revisions.len());
}

#[tokio::test]
async fn a_run_deleted_on_the_mac_leaves_a_tombstone_and_goes_from_the_phone() {
    let service = Service::start().await;
    let key = crypto::random_key();
    let (mac, phone) = (
        device(&service, "mac").await,
        device(&service, "phone").await,
    );
    start_run(&mac).await;
    mac.sync(&key).await.unwrap();
    phone.sync(&key).await.unwrap();
    assert_eq!(mirror::list(&phone.pool).await.unwrap().len(), 1);
    query("DELETE FROM code_runs WHERE id=?")
        .bind(RUN)
        .execute(&mac.pool)
        .await
        .unwrap();
    mac.sync(&key).await.unwrap();
    let heads = service.heads(OBJECT).await;
    assert_eq!(heads.len(), 1);
    assert!(heads[0].deleted, "the head is not a tombstone");
    phone.sync(&key).await.unwrap();
    assert!(mirror::list(&phone.pool).await.unwrap().is_empty());
    assert_eq!(phone.cards(OBJECT).await + mac.cards(OBJECT).await, 0);
    assert_eq!(phone.head(OBJECT).await, mac.head(OBJECT).await);
}

#[tokio::test]
async fn a_mirror_naming_a_path_is_parked_on_arrival() {
    let service = Service::start().await;
    let key = crypto::random_key();
    let (mac, phone) = (
        device(&service, "mac").await,
        device(&service, "phone").await,
    );
    // A peer that seals a mirror its writer would never make.
    let op = uuid::Uuid::new_v4().to_string();
    let row = json!({"id":OBJECT,"run_id":RUN,"device_id":"mac","title":"","project":FOLDER,"engine":"hermes","mode":"build","model":null,"budget_usd":null,"spent_usd":0.0,"status":"running","phase":"working","step_count":0,"steps":"[]","created_at":"now","updated_at":"now","ended_at":null});
    let body = json!({"v":1,"operation_id":op,"parent_revision":null,"deleted":false,"table":"code_run_mirrors","row":row});
    let sealed = crypto::seal(
        &key,
        &aad(&mac.session, "artifact", OBJECT),
        &serde_json::to_vec(&body).unwrap(),
    )
    .unwrap();
    call(
        &mac.session,
        reqwest::Method::POST,
        "/api/v1/sync",
        Some(json!({"operations":[{"operation_id":op,"object_id":OBJECT,"parent_revision":null,"kind":"artifact","ciphertext":sealed,"deleted":false}]})),
    )
    .await
    .unwrap();
    phone.sync(&key).await.unwrap();
    assert!(mirror::list(&phone.pool).await.unwrap().is_empty());
    assert_eq!(
        phone
            .count(
                "SELECT count(*) AS n FROM account_sync_issues WHERE lane='inbox' AND item_id<>?",
                ""
            )
            .await,
        1
    );
    assert_eq!(phone.applying().await, 0);
}
