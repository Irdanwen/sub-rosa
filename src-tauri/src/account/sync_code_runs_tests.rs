//! A code run supervised from the phone (lot C6.1, ADR-0130), on the
//! two-device bench of `sync_devices_tests`: the Mac runs, its mirror leaves
//! sealed, the phone learns it changed from the long wait and reads it from
//! its own database. No socket to the Mac, no clock on the phone. The
//! audit of C6.1 (pass 2) added the hostile peer, the older app, the
//! driver's tick and the quota of a two-hour run.
#![allow(clippy::print_stdout)] // the measures are what the lot reports
use super::*;
use crate::code::mirror::{self, Phase};
use crate::code::runs::{self, NewRun, Source};

const RUN: &str = "run_0192f4a1b2c37d4e8f9a0b1c2d3e4f60";
const OBJECT: &str = "0192f4a1-b2c3-7d4e-8f9a-0b1c2d3e4f60";
/// A folder whose name and parents must never reach the service in clear,
/// nor the phone beyond its last name.
const FOLDER: &str = "/Users/someone/clients/acme-confidential/orchard-ledger";

/// A device of the bench whose apps all read mirrors (the version gate is
/// open, as `storage::refresh_gate` leaves it once every app announces
/// `MIRRORS_SINCE`).
async fn reader(service: &Service, name: &str) -> Device {
    let d = device(service, name).await;
    query("UPDATE account_storage_state SET mirrors_ready=1 WHERE id=1")
        .execute(&d.pool)
        .await
        .unwrap();
    d
}

async fn start_run(mac: &Device, id: &str) {
    runs::create(
        &mac.pool,
        &NewRun {
            id,
            folder: FOLDER,
            session_id: None,
            engine: "hermes",
            mode: "build",
            model: Some("kimi-k2-7-code"),
            budget_usd: Some(20.0),
            source: Source::Cli,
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
        files: vec![
            format!("src/components/settings/file{n}.tsx"),
            format!("{FOLDER}/secret{n}"),
        ],
        uncertain: Vec::new(),
        rewound_to: None,
        cost_usd: Some(0.0123),
        at: chrono::Utc::now().to_rfc3339(),
    }
}

fn session_of(d: &Device, name: &str) -> Session {
    Session {
        base: d.session.base.clone(),
        account: d.session.account.clone(),
        token: Redacted::new(name.into()),
    }
}

fn copy(s: &Session) -> Session {
    Session {
        base: s.base.clone(),
        account: s.account.clone(),
        token: Redacted::new(s.token.expose().clone()),
    }
}

fn percentile(sorted: &[Duration], p: f64) -> Duration {
    let rank = ((p / 100.0) * sorted.len() as f64).ceil() as usize;
    sorted[rank.clamp(1, sorted.len()) - 1]
}

fn ms_ago(hours: i64) -> i64 {
    chrono::Utc::now().timestamp_millis() - hours * 3600 * 1000
}

fn advance(seconds: i64) {
    crate::code::mirror::TEST_NOW.with(|c| c.set(c.get() + seconds * 1000));
}

#[tokio::test]
async fn a_run_on_the_mac_reaches_the_phone_sealed_and_without_its_path() {
    let service = Service::start().await;
    let key = crypto::random_key();
    let (mac, phone) = (
        reader(&service, "mac").await,
        reader(&service, "phone").await,
    );
    crate::code::mirror::TEST_NOW
        .scope(std::cell::Cell::new(ms_ago(2)), async {
            start_run(&mac, RUN).await;
            for n in 1..=9u32 {
                advance(31);
                runs::put_step(&mac.pool, RUN, &step(n)).await.unwrap();
                mac.sync(&key).await.unwrap();
            }
            runs::set_status(&mac.pool, RUN, "completed", Some(0.42))
                .await
                .unwrap();
            mac.sync(&key).await.unwrap();
        })
        .await;
    phone.sync(&key).await.unwrap();
    let there = &mirror::list(&phone.pool).await.unwrap()[0];
    assert_eq!(there.id, OBJECT);
    assert_eq!(there.project, "orchard-ledger");
    assert_eq!(there.status, "completed");
    assert_eq!(there.phase, "ended");
    assert_eq!(there.step_count, 9);
    assert!(!there.here, "the phone does not run it");
    assert_eq!(there.device_id.as_deref(), Some("mac"));
    assert_eq!(
        phone
            .count("SELECT count(*) AS n FROM code_runs WHERE id<>?", "")
            .await,
        0,
        "history: no run of its own because a mirror arrived"
    );
    let shown = serde_json::to_string(there).unwrap();
    assert!(!shown.contains("acme-confidential") && !shown.contains("/Users"));
    let revisions = service.revisions(OBJECT).await;
    // The start and the first step leave in one pass; then one per state
    // written, never one per delta.
    assert_eq!(revisions.len(), 10);
    for revision in &revisions {
        assert_eq!(revision.kind, "artifact");
        for clear in [
            "orchard-ledger",
            "acme-confidential",
            "kimi-k2",
            "src/components",
        ] {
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
}

/// The product's own driver on each side: the tick looks at the outbox
/// every `TICK` and wakes the pass; a write that moves a phase or a status
/// wakes it at once (`account::poke`); the phone's waiter holds
/// `/sync/wait` and wakes its pass on `changed`, then rests a second as
/// `account::waiter` does.
struct Drivers {
    tasks: Vec<tokio::task::JoinHandle<()>>,
    /// The phone's own wake: what `account::poke` is on a phone, where the
    /// Mac's driver holds the global one in this bench (lot C6.2).
    phone_wake: std::sync::Arc<tokio::sync::Notify>,
}

impl Drop for Drivers {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

fn drive(
    mac: SqlitePool,
    mac_session: Session,
    phone: SqlitePool,
    phone_session: Session,
    key: [u8; 32],
    seen: std::sync::Arc<tokio::sync::Notify>,
) -> Drivers {
    let phone_wake = std::sync::Arc::new(tokio::sync::Notify::new());
    let woken = phone_wake.clone();
    let mut tasks = Vec::new();
    // The Mac's driver: woken by `account::poke` (the global wake the
    // mirror's writer uses) and by its tick.
    {
        let (pool, s) = (mac.clone(), copy(&mac_session));
        tasks.push(tokio::spawn(async move {
            loop {
                tokio::select! {
                    () = crate::account::WAKE.notified() => {}
                    () = tokio::time::sleep(crate::account::QUIET_PASS) => {}
                }
                let _ = synchronize(&pool, &s, &key).await;
            }
        }));
        let pool = mac.clone();
        tasks.push(tokio::spawn(async move {
            loop {
                tokio::time::sleep(crate::account::TICK).await;
                if has_local_work(&pool).await.unwrap_or(false) {
                    crate::account::poke();
                }
            }
        }));
        let (pool, s) = (mac, mac_session);
        tasks.push(tokio::spawn(async move {
            waiter(&pool, &s, crate::account::poke).await;
        }));
    }
    // The phone's driver, its tick and its waiter, on a wake of their own.
    {
        let (pool, s, wake, seen) = (
            phone.clone(),
            copy(&phone_session),
            phone_wake.clone(),
            seen.clone(),
        );
        tasks.push(tokio::spawn(async move {
            loop {
                wake.notified().await;
                if synchronize(&pool, &s, &key).await.is_ok() {
                    seen.notify_waiters();
                }
            }
        }));
        let (pool, wake) = (phone.clone(), phone_wake.clone());
        tasks.push(tokio::spawn(async move {
            loop {
                tokio::time::sleep(crate::account::TICK).await;
                if has_local_work(&pool).await.unwrap_or(false) {
                    wake.notify_one();
                }
            }
        }));
        let (pool, s, wake) = (phone, phone_session, phone_wake);
        tasks.push(tokio::spawn(async move {
            waiter(&pool, &s, move || wake.notify_one()).await;
        }));
    }
    Drivers {
        tasks,
        phone_wake: woken,
    }
}

/// `account::waiter`'s loop: hold the wait, wake the pass on `changed`, rest
/// a second after a quick answer.
async fn waiter(pool: &SqlitePool, s: &Session, wake: impl Fn()) {
    loop {
        let cursor: i64 = query("SELECT cursor FROM account_sync_control WHERE id=1")
            .fetch_one(pool)
            .await
            .map_or(0, |r| r.get("cursor"));
        let started = Instant::now();
        if let Ok(answer) = request_within(
            &s.base,
            Some(&s.token),
            reqwest::Method::GET,
            &format!("/api/v1/sync/wait?after={cursor}"),
            None,
            Duration::from_secs(30),
        )
        .await
        {
            if answer["changed"] == true {
                wake();
            }
        }
        if started.elapsed() < Duration::from_secs(1) {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }
}

async fn until_seen<F: AsyncFn() -> bool>(seen: &tokio::sync::Notify, check: F) {
    for _ in 0..200 {
        let notified = seen.notified();
        if check().await {
            return;
        }
        let _ = tokio::time::timeout(Duration::from_millis(50), notified).await;
    }
    panic!("the change never arrived");
}

/// Latency as the product has it, with the tick of each driver: a change of
/// the Mac's steps (waits for the tick), a change to `waiting` (wakes the
/// pass at once), and a row written on the phone reaching the Mac (the
/// phone's tick, which C6.2's decision row will pay unless it wakes its pass
/// too).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn latency_through_the_products_drivers() {
    let service = Service::start().await;
    let key = crypto::random_key();
    let (mac, phone) = (
        reader(&service, "mac").await,
        reader(&service, "phone").await,
    );
    let seen = std::sync::Arc::new(tokio::sync::Notify::new());
    crate::code::mirror::TEST_NOW
        .scope(std::cell::Cell::new(ms_ago(2)), start_run(&mac, RUN))
        .await;
    mac.sync(&key).await.unwrap();
    phone.sync(&key).await.unwrap();
    let _drivers = drive(
        mac.pool.clone(),
        session_of(&mac, "mac"),
        phone.pool.clone(),
        session_of(&phone, "phone"),
        *key,
        seen.clone(),
    );
    let mut steps = Vec::new();
    let mut waiting = Vec::new();
    let mut back = Vec::new();
    let clock = std::cell::Cell::new(ms_ago(2));
    crate::code::mirror::TEST_NOW
        .scope(clock, async {
            for n in 1..=8u32 {
                // A change at a time unrelated to either tick.
                tokio::time::sleep(Duration::from_millis(u64::from(n) * 317 % 1900)).await;
                advance(31);
                let written = Instant::now();
                runs::put_step(&mac.pool, RUN, &step(n)).await.unwrap();
                let count = i64::from(n);
                until_seen(&seen, async || {
                    mirror::list(&phone.pool)
                        .await
                        .unwrap()
                        .first()
                        .is_some_and(|m| m.step_count == count)
                })
                .await;
                steps.push(written.elapsed());

                tokio::time::sleep(Duration::from_millis(u64::from(n) * 211 % 1900)).await;
                let written = Instant::now();
                let phase = if n % 2 == 1 {
                    Phase::Waiting
                } else {
                    Phase::Idle
                };
                mirror::set_phase(&mac.pool, RUN, phase).await.unwrap();
                until_seen(&seen, async || {
                    mirror::list(&phone.pool)
                        .await
                        .unwrap()
                        .first()
                        .is_some_and(|m| m.phase == phase.as_str())
                })
                .await;
                waiting.push(written.elapsed());

                tokio::time::sleep(Duration::from_millis(u64::from(n) * 173 % 1900)).await;
                let id = note();
                let written = Instant::now();
                phone.create_note(&id, "From the phone").await;
                for _ in 0..400 {
                    if mac.title(&id).await.is_some() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                assert!(
                    mac.title(&id).await.is_some(),
                    "the phone's row never arrived"
                );
                back.push(written.elapsed());
            }
        })
        .await;
    for (label, list) in [
        ("a step, Mac to phone (the Mac's tick)", &mut steps),
        ("a phase, Mac to phone (woken at once)", &mut waiting),
        ("a row, phone to Mac (the phone's tick)", &mut back),
    ] {
        list.sort();
        println!(
            "run mirror latency, {label}: p50 {:?}, p95 {:?}, max {:?}",
            percentile(list, 50.0),
            percentile(list, 95.0),
            list.last().unwrap()
        );
    }
    // The phone's waiter rests a second after a quick answer (as
    // `account::waiter` does), so a phase can wait up to that second.
    assert!(percentile(&waiting, 95.0) < Duration::from_millis(1500));
    assert!(percentile(&steps, 95.0) < Duration::from_millis(3000));
}

#[tokio::test]
async fn a_run_deleted_on_the_mac_leaves_a_tombstone_and_goes_from_the_phone() {
    let service = Service::start().await;
    let key = crypto::random_key();
    let (mac, phone) = (
        reader(&service, "mac").await,
        reader(&service, "phone").await,
    );
    start_run(&mac, RUN).await;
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

/// Audit of C6.1, B7: a mirror deleted before it ever left leaves nothing.
#[tokio::test]
async fn a_mirror_never_sent_leaves_no_tombstone() {
    let service = Service::start().await;
    let key = crypto::random_key();
    let mac = reader(&service, "mac").await;
    start_run(&mac, RUN).await;
    assert_eq!(mac.outbox(OBJECT).await, 1);
    query("DELETE FROM code_runs WHERE id=?")
        .bind(RUN)
        .execute(&mac.pool)
        .await
        .unwrap();
    assert_eq!(mac.outbox(OBJECT).await, 0);
    mac.sync(&key).await.unwrap();
    assert!(service.revisions(OBJECT).await.is_empty());
}

/// Audit of C6.1: enabling the account again sends nothing twice.
#[tokio::test]
async fn enabling_again_resends_nothing() {
    let service = Service::start().await;
    let key = crypto::random_key();
    let mac = reader(&service, "mac").await;
    start_run(&mac, RUN).await;
    mac.sync(&key).await.unwrap();
    set_enabled(&mac.pool, false).await.unwrap();
    set_enabled(&mac.pool, true).await.unwrap();
    mac.sync(&key).await.unwrap();
    assert_eq!(service.revisions(OBJECT).await.len(), 1);
    assert_eq!(mac.cards(OBJECT).await, 0);
}

/// Audit of C6.1, MA3: a library bound before migration 088 sends the
/// mirrors it holds at its next enable.
#[tokio::test]
async fn a_library_bound_before_the_mirrors_sends_them_at_its_next_enable() {
    let service = Service::start().await;
    let key = crypto::random_key();
    let mac = reader(&service, "mac").await;
    mac.create_note(&note(), "History").await;
    mac.sync(&key).await.unwrap();
    start_run(&mac, RUN).await;
    // As before 088: the row exists, nothing about it was ever queued.
    query("DELETE FROM account_sync_outbox WHERE object_id=?")
        .bind(OBJECT)
        .execute(&mac.pool)
        .await
        .unwrap();
    set_enabled(&mac.pool, true).await.unwrap();
    assert_eq!(mac.outbox(OBJECT).await, 1);
}

/// Audit of C6.1, M3: while one app of the account predates the mirrors,
/// none leaves; when it updates, each leaves once, as it stands, and the
/// phone sets nothing aside.
#[tokio::test]
async fn mirrors_wait_for_every_app_to_read_them() {
    let service = Service::start().await;
    let key = crypto::random_key();
    let (mac, phone) = (
        device(&service, "mac").await,
        device(&service, "phone").await,
    );
    let devices = |phone_version: &str| {
        vec![
            json!({"name":"Mac","kind":"native","revoked_at":null,"app_version":"1.98.0"}),
            json!({"name":"Phone","kind":"native","revoked_at":null,"app_version":phone_version}),
            json!({"name":"Site","kind":"browser","revoked_at":null,"app_version":null}),
            json!({"name":"Old laptop","kind":"native","revoked_at":"2026-01-01","app_version":"1.0.0"}),
        ]
    };
    assert_eq!(
        super::super::code_runs::mirror_blockers(&devices("1.97.1")),
        vec!["Phone".to_string()]
    );
    assert!(super::super::code_runs::mirror_blockers(&devices("1.98.0")).is_empty());
    super::super::code_runs::set_gate(&mac.pool, false)
        .await
        .unwrap();
    crate::code::mirror::TEST_NOW
        .scope(std::cell::Cell::new(ms_ago(2)), async {
            start_run(&mac, RUN).await;
            for n in 1..=5 {
                advance(31);
                runs::put_step(&mac.pool, RUN, &step(n)).await.unwrap();
                mac.sync(&key).await.unwrap();
            }
        })
        .await;
    assert!(
        service.revisions(OBJECT).await.is_empty(),
        "nothing left early"
    );
    super::super::code_runs::set_gate(&mac.pool, true)
        .await
        .unwrap();
    super::super::code_runs::set_gate(&mac.pool, true)
        .await
        .unwrap();
    mac.sync(&key).await.unwrap();
    assert_eq!(
        service.revisions(OBJECT).await.len(),
        1,
        "once, as it stands"
    );
    query("UPDATE account_storage_state SET mirrors_ready=1 WHERE id=1")
        .execute(&phone.pool)
        .await
        .unwrap();
    phone.sync(&key).await.unwrap();
    assert_eq!(mirror::list(&phone.pool).await.unwrap()[0].step_count, 5);
    assert_eq!(
        phone
            .count(
                "SELECT count(*) AS n FROM account_sync_issues WHERE item_id<>?",
                ""
            )
            .await,
        0
    );
}

/// Seals a revision as a peer holding the vault key would.
async fn push_as_peer(mac: &Device, key: &[u8; 32], kind: &str, table: &str, row: Value) {
    let op = uuid::Uuid::new_v4().to_string();
    let object = row["id"].as_str().unwrap().to_string();
    let body = json!({"v":1,"operation_id":op,"parent_revision":null,"deleted":false,"table":table,"row":row});
    let sealed = crypto::seal(
        key,
        &aad(&mac.session, kind, &object),
        &serde_json::to_vec(&body).unwrap(),
    )
    .unwrap();
    call(
        &mac.session,
        reqwest::Method::POST,
        "/api/v1/sync",
        Some(json!({"operations":[{"operation_id":op,"object_id":object,"parent_revision":null,"kind":kind,"ciphertext":sealed,"deleted":false}]})),
    )
    .await
    .unwrap();
}

fn hostile_mirror() -> Value {
    json!({"id":OBJECT,"run_id":RUN,"device_id":"mac","title":"t","project":"app","engine":"hermes","mode":"build","model":null,"budget_usd":null,"spent_usd":0.0,"status":"running","phase":"working","step_count":0,"steps":"[]","created_at":"2026-11-16T10:00:00Z","updated_at":"2026-11-16T10:00:00Z","ended_at":null})
}

async fn issues(d: &Device) -> i64 {
    d.count(
        "SELECT count(*) AS n FROM account_sync_issues WHERE lane='inbox' AND item_id<>?",
        "",
    )
    .await
}

/// Audit of C6.1, E1: a malformed mirror is set aside, the stream goes on in
/// both directions, and a note sent afterwards arrives.
#[tokio::test]
async fn a_malformed_mirror_is_set_aside_and_the_account_keeps_synchronising() {
    let service = Service::start().await;
    let key = crypto::random_key();
    let (mac, phone) = (
        reader(&service, "mac").await,
        reader(&service, "phone").await,
    );
    let malformed = [
        ("title", Value::Null),
        ("project", Value::Null),
        ("step_count", json!(u64::MAX)),
        ("spent_usd", json!(1e300)),
        ("created_at", json!("<script>alert(1)</script>")),
        ("updated_at", json!("9999-12-31T00:00:00Z")),
        ("device_id", json!("phone")),
        ("title", json!("see </Users/me/.ssh/id_rsa>")),
        (
            "steps",
            json!(
                r#"[{"n":"<b>","by":"<script>","tool":"patch","files":"many","names":[],"cost":"free","at":"/Users/me","leak":"/Users/me/.ssh/id_rsa"}]"#
            ),
        ),
    ];
    for (n, (field, value)) in malformed.iter().enumerate() {
        let run = format!("run_0192f4a1b2c37d4e8f9a0b1c2d3e4f{:02x}", 0x70 + n);
        let mut row = hostile_mirror();
        row["id"] = json!(mirror::object_id(&run).unwrap());
        row["run_id"] = json!(run);
        row[*field] = value.clone();
        push_as_peer(&mac, &key, "artifact", "code_run_mirrors", row).await;
    }
    let id = note();
    mac.create_note(&id, "After the poison").await;
    for _ in 0..2 {
        mac.sync(&key).await.unwrap();
        phone.sync(&key).await.unwrap();
    }
    assert_eq!(phone.title(&id).await.as_deref(), Some("After the poison"));
    assert!(
        !service.revisions(&id).await.is_empty(),
        "the Mac still sends"
    );
    assert!(mirror::list(&phone.pool).await.unwrap().is_empty());
    assert_eq!(issues(&phone).await, malformed.len() as i64);
    assert_eq!(phone.applying().await, 0);
}

/// Audit of C6.1, E1, the cause beneath: a received row the schema refuses
/// (here a null in a NOT NULL column), whatever its class, is set aside and
/// the page goes on.
#[tokio::test]
async fn a_row_the_schema_refuses_is_set_aside_in_every_class() {
    let service = Service::start().await;
    let key = crypto::random_key();
    let (mac, phone) = (
        reader(&service, "mac").await,
        reader(&service, "phone").await,
    );
    let now = "2026-11-16T10:00:00Z";
    let cases = [
        (
            "note",
            "notes",
            json!({"id":note(),"title":null,"created_at":now,"updated_at":now}),
        ),
        (
            "memory",
            "memories",
            json!({"id":note(),"text":null,"created_at":now,"updated_at":now}),
        ),
        (
            "conversation",
            "agent_tasks",
            json!({"id":note(),"title":null,"prompt":"p","status":"completed","safety_profile":"default","created_at":now,"updated_at":now}),
        ),
        (
            "settings",
            "assistants",
            json!({"id":note(),"name":null,"created_at":now,"updated_at":now}),
        ),
        (
            "artifact",
            "daily_brief_cards",
            json!({"id":note(),"day":"2026-11-16","device_id":"mac","card":null,"status":"ready","created_at":now,"updated_at":now}),
        ),
    ];
    for (kind, table, row) in &cases {
        push_as_peer(&mac, &key, kind, table, row.clone()).await;
    }
    let id = note();
    mac.create_note(&id, "Still moving").await;
    mac.sync(&key).await.unwrap();
    phone.sync(&key).await.unwrap();
    assert_eq!(phone.title(&id).await.as_deref(), Some("Still moving"));
    assert_eq!(issues(&phone).await, cases.len() as i64);
    assert!(phone.cursor().await > 0);
    assert_eq!(phone.applying().await, 0);
    // A failure that is not the row's is not set aside.
    let busy = AppError::new(
        "storage_unavailable",
        "error returned from database: (code: 5) database is locked",
    );
    assert!(!super::super::sync_issues::refused_by_schema(&busy));
}

/// Audit of C6.1, M5: what a two-hour run costs the account's journal. An
/// agent at work: a step every six seconds, a completion's cost every other
/// step, a turn every two minutes (working, then idle) and an approval every
/// twelve minutes (waiting, then working); one pass per change.
#[tokio::test]
async fn a_two_hour_run_costs_the_journal_a_bounded_number_of_bytes() {
    let service = Service::start().await;
    let key = crypto::random_key();
    let mac = reader(&service, "mac").await;
    let mut spent = 0.0;
    crate::code::mirror::TEST_NOW
        .scope(std::cell::Cell::new(ms_ago(3)), async {
            start_run(&mac, RUN).await;
            for second in (6..=7200u32).step_by(6) {
                advance(6);
                let n = second / 6;
                runs::put_step(&mac.pool, RUN, &step(n)).await.unwrap();
                if n % 2 == 0 {
                    spent += 0.0123;
                    runs::set_spent(&mac.pool, RUN, spent).await.unwrap();
                }
                if second % 120 == 0 {
                    mirror::set_phase(&mac.pool, RUN, Phase::Idle)
                        .await
                        .unwrap();
                    mirror::set_phase(&mac.pool, RUN, Phase::Working)
                        .await
                        .unwrap();
                }
                if second % 720 == 0 {
                    mirror::set_phase(&mac.pool, RUN, Phase::Waiting)
                        .await
                        .unwrap();
                    mac.sync(&key).await.unwrap();
                    mirror::set_phase(&mac.pool, RUN, Phase::Working)
                        .await
                        .unwrap();
                }
                mac.sync(&key).await.unwrap();
            }
            runs::set_status(&mac.pool, RUN, "completed", Some(spent))
                .await
                .unwrap();
            mac.sync(&key).await.unwrap();
        })
        .await;
    let revisions = service.revisions(OBJECT).await;
    let bytes: usize = revisions.iter().map(|r| r.ciphertext.len() + 256).sum();
    let largest = revisions
        .iter()
        .map(|r| r.ciphertext.len())
        .max()
        .unwrap_or(0);
    println!(
        "run mirror quota, two simulated hours (1200 steps, 600 costs, 60 turns, 10 approvals): {} revisions, {bytes} bytes, {} B per revision, largest ciphertext {largest} B",
        revisions.len(),
        bytes / revisions.len().max(1)
    );
    assert!(bytes < 2 * 1024 * 1024, "{bytes} bytes");
}

/// Audit of C6.1, pass 2 (MB1): real failures of SQLite, produced for real,
/// are never the row's problem: a full disk, a read-only database and a lock
/// stop the pass, a constraint sets the row aside.
#[tokio::test]
async fn a_storage_failure_is_never_taken_for_a_refused_row() {
    use std::str::FromStr as _;
    let dir = tempfile::tempdir().unwrap();
    let options = sqlx_sqlite::SqliteConnectOptions::from_str(&format!(
        "sqlite://{}",
        dir.path().join("f.db").display()
    ))
    .unwrap()
    .create_if_missing(true)
    .busy_timeout(Duration::from_millis(0));
    let pool = sqlx_sqlite::SqlitePoolOptions::new()
        .max_connections(2)
        .connect_with(options)
        .await
        .unwrap();
    let refused = |e: sqlx::error::Error| super::super::sync_issues::refused_by_schema(&e.into());
    query(
        "CREATE TABLE t(id TEXT PRIMARY KEY, v TEXT NOT NULL, k TEXT UNIQUE, c INTEGER CHECK(c>0))",
    )
    .execute(&pool)
    .await
    .unwrap();
    let not_null = query("INSERT INTO t(id,v) VALUES('a',NULL)")
        .execute(&pool)
        .await
        .unwrap_err();
    assert!(refused(not_null), "NOT NULL");
    query("INSERT INTO t(id,v,k) VALUES('b','x','u')")
        .execute(&pool)
        .await
        .unwrap();
    let unique = query("INSERT INTO t(id,v,k) VALUES('c','x','u')")
        .execute(&pool)
        .await
        .unwrap_err();
    assert!(refused(unique), "UNIQUE");
    let check = query("INSERT INTO t(id,v,c) VALUES('d','x',-1)")
        .execute(&pool)
        .await
        .unwrap_err();
    assert!(refused(check), "CHECK");
    let mut holder = pool.acquire().await.unwrap();
    query("BEGIN IMMEDIATE")
        .execute(&mut *holder)
        .await
        .unwrap();
    let busy = query("INSERT INTO t(id,v) VALUES('f','x')")
        .execute(&pool)
        .await
        .unwrap_err();
    assert!(!refused(busy), "a lock");
    query("ROLLBACK").execute(&mut *holder).await.unwrap();
    drop(holder);
    let mut conn = pool.acquire().await.unwrap();
    let pages: i64 = query("PRAGMA page_count")
        .fetch_one(&mut *conn)
        .await
        .unwrap()
        .get(0);
    query(sqlx::sql_str::AssertSqlSafe(format!(
        "PRAGMA max_page_count={pages}"
    )))
    .execute(&mut *conn)
    .await
    .unwrap();
    let full = query("INSERT INTO t(id,v) VALUES('g',?)")
        .bind("x".repeat(200_000))
        .execute(&mut *conn)
        .await
        .unwrap_err();
    assert!(!refused(full), "a full disk");
    query("PRAGMA query_only=1")
        .execute(&mut *conn)
        .await
        .unwrap();
    let read_only = query("INSERT INTO t(id,v) VALUES('h','x')")
        .execute(&mut *conn)
        .await
        .unwrap_err();
    assert!(!refused(read_only), "a read-only database");
}

/// Audit of C6.1, pass 2 (MB3): when the gate opens, a device sends only the
/// mirrors of the runs it runs, never the ones it received as its own.
#[tokio::test]
async fn the_open_gate_sends_only_this_devices_own_mirrors() {
    let service = Service::start().await;
    let key = crypto::random_key();
    let (mac, phone) = (
        reader(&service, "mac").await,
        device(&service, "phone").await,
    );
    start_run(&mac, RUN).await;
    mac.sync(&key).await.unwrap();
    phone.sync(&key).await.unwrap();
    assert_eq!(
        mirror::list(&phone.pool).await.unwrap().len(),
        1,
        "received"
    );
    super::super::code_runs::set_gate(&phone.pool, true)
        .await
        .unwrap();
    assert_eq!(
        phone.outbox(OBJECT).await,
        0,
        "a received mirror is not sent back"
    );
    phone.sync(&key).await.unwrap();
    assert_eq!(service.revisions(OBJECT).await.len(), 1);
}

/// Audit of C6.1, pass 2 (MB7): the gate as the pass refreshes it from
/// `/api/v1/devices` (`storage::room`): closed while one app predates the
/// mirrors, open when every app reads them, closed when the list is empty.
#[tokio::test]
async fn the_gate_follows_the_services_device_list() {
    let service = Service::start().await;
    let key = crypto::random_key();
    let mac = device(&service, "mac").await;
    let gate = async |d: &Device| -> i64 {
        query("SELECT mirrors_ready FROM account_storage_state WHERE id=1")
            .fetch_one(&d.pool)
            .await
            .unwrap()
            .get("mirrors_ready")
    };
    let regate = async |list: Vec<Value>| {
        service.journal.lock().await.devices = list;
        query("UPDATE account_storage_state SET gate_checked_at=0 WHERE id=1")
            .execute(&mac.pool)
            .await
            .unwrap();
        super::super::storage::room(
            &mac.pool,
            &mac.session,
            &key,
            Instant::now() + Duration::from_secs(20),
            false,
            true,
        )
        .await
        .unwrap();
    };
    let app = |version: Option<&str>| json!({"name":"App","kind":"native","revoked_at":null,"app_version":version});
    regate(vec![app(Some("1.98.0")), app(None)]).await;
    assert_eq!(
        gate(&mac).await,
        0,
        "an app that announces no version holds it"
    );
    regate(vec![app(Some("1.98.0")), app(Some("1.98.3"))]).await;
    assert_eq!(gate(&mac).await, 1);
    regate(Vec::new()).await;
    assert_eq!(gate(&mac).await, 0, "an empty list says nothing");
}

/// Audit of C6.1, pass 2 (B-b): a run of the app takes four steps in twelve
/// seconds, inside the interval, then its turn ends and it falls silent. The
/// end of the turn writes the mirror: the phone sees four steps of four.
#[tokio::test]
async fn the_end_of_a_turn_sends_what_the_interval_held_back() {
    let service = Service::start().await;
    let key = crypto::random_key();
    let (mac, phone) = (
        reader(&service, "mac").await,
        reader(&service, "phone").await,
    );
    crate::code::mirror::TEST_NOW
        .scope(std::cell::Cell::new(ms_ago(2)), async {
            start_run(&mac, RUN).await;
            mac.sync(&key).await.unwrap();
            for n in 1..=4 {
                advance(3);
                runs::put_step(&mac.pool, RUN, &step(n)).await.unwrap();
                mac.sync(&key).await.unwrap();
            }
            phone.sync(&key).await.unwrap();
            assert_eq!(mirror::list(&phone.pool).await.unwrap()[0].step_count, 0);
            mirror::flush(&mac.pool, RUN).await.unwrap();
            mac.sync(&key).await.unwrap();
        })
        .await;
    phone.sync(&key).await.unwrap();
    assert_eq!(mirror::list(&phone.pool).await.unwrap()[0].step_count, 4);
}

#[path = "sync_code_approvals_tests.rs"]
mod approvals;

#[path = "sync_code_phone_tests.rs"]
mod phone;
#[path = "sync_code_server_tests.rs"]
mod server;
