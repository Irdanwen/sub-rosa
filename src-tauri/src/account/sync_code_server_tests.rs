//! A server of the code CLI on the two-device bench (lot C6.4, ADR-0130
//! addendum of 2026-11-18): it pulls the class `artifact` only, and an
//! approval of one of its runs goes out, is signed on the phone and comes
//! back through the sealed rows alone.
//!
//! The ignored test at the end is the machine trial's phone: the fake
//! journal service on this Mac's loopback (a NUC reaches it through an
//! SSH tunnel it opens itself, so the NUC listens on nothing new but the
//! tunnel's loopback end), the pairing approved as an unlocked device does,
//! and each approval request answered `once`, timed.
use std::sync::Arc;

use super::*;
use crate::code::approvals::{self, desk, device_key::software};

#[tokio::test]
async fn a_server_receives_only_the_artifact_class() {
    let service = Service::start().await;
    let key = crypto::random_key();
    let (phone, server) = (
        reader(&service, "phone").await,
        reader(&service, "server").await,
    );
    // The phone holds a note (class `note`) and enrolls an approval key
    // (class `artifact`).
    phone
        .create_note("note-of-the-person", "Private plans")
        .await;
    approvals::enroll(
        &phone.pool,
        Arc::new(software::Keys::default()),
        "Phone",
        chrono::Utc::now(),
    )
    .await
    .unwrap();
    phone.sync(&key).await.unwrap();
    // The server's own pass (`headless::pass` without its keyring reads).
    let summary = crate::account::headless::pass_with(&server.pool, &server.session, &key)
        .await
        .unwrap();
    assert!(summary.applied > 0);
    // The key arrived; the note never reached the server's library, not
    // even as ciphertext in its inbox.
    assert_eq!(approvals::list_keys(&server.pool).await.unwrap().len(), 1);
    assert_eq!(server.title("note-of-the-person").await, None);
    let kinds: Vec<String> = query("SELECT DISTINCT kind FROM account_sync_inbox")
        .fetch_all(&server.pool)
        .await
        .unwrap()
        .iter()
        .map(|row| row.get("kind"))
        .collect();
    assert_eq!(kinds, ["artifact"]);
    // A class off the closed list is refused before any request.
    let posts_before = service.journal.lock().await.gets;
    assert!(
        sync::synchronize_kind(&server.pool, &server.session, &key, Some("note&heads=1"))
            .await
            .is_err()
    );
    assert_eq!(service.journal.lock().await.gets, posts_before);
}

#[tokio::test]
async fn a_decision_about_a_run_the_server_does_not_supervise_is_never_applied() {
    let service = Service::start().await;
    let key = crypto::random_key();
    let (phone, server) = (
        reader(&service, "phone").await,
        reader(&service, "server").await,
    );
    let run = "run_0192f4a1b2c37d4e8f9a0b1c2d3e4f77";
    start_run(&server, run).await;
    let keys = Arc::new(software::Keys::default());
    approvals::enroll(&phone.pool, keys.clone(), "Phone", chrono::Utc::now())
        .await
        .unwrap();
    phone.sync(&key).await.unwrap();
    sync::synchronize_kind(&server.pool, &server.session, &key, Some("artifact"))
        .await
        .unwrap();
    let listed = approvals::list_keys(&server.pool).await.unwrap();
    desk::accept(
        &server.pool,
        &listed[0].id,
        &listed[0].fingerprint,
        chrono::Utc::now(),
    )
    .await
    .unwrap();
    // Which runtime request is the phone's is read from the request itself
    // (its id is the desk record's): two requests open in the same run,
    // each is only its own record; a request id that names no record, a
    // record of another run, or a `desk_only` one is never the phone's.
    let other = "run_0192f4a1b2c37d4e8f9a0b1c2d3e4f7a";
    for (id, run_id, status, opened) in [
        ("rec-first", run, "open", "2026-11-18T10:00:00Z"),
        ("rec-second", run, "claimed", "2026-11-18T10:00:05Z"),
        ("rec-other", other, "open", "2026-11-18T10:00:09Z"),
        ("rec-desk", run, "desk_only", "2026-11-18T10:00:10Z"),
    ] {
        query("INSERT INTO code_approvals(id,run_id,session_id,call_id,tool,rule_key,args_sha256,nonce,opened_at,expires_at,status) VALUES(?1,?2,'s',?1,'terminal','k','h',?1,?3,?3,?4)")
            .bind(id)
            .bind(run_id)
            .bind(opened)
            .bind(status)
            .execute(&server.pool)
            .await
            .unwrap();
    }
    assert!(desk::phone_record(&server.pool, run, "rec-first").await);
    assert!(desk::phone_record(&server.pool, run, "rec-second").await);
    // Not the run's latest open record in place of the request's own.
    assert!(!desk::phone_record(&server.pool, run, "runtime-own-id").await);
    assert!(!desk::phone_record(&server.pool, run, "rec-other").await);
    assert!(!desk::phone_record(&server.pool, run, "rec-desk").await);
    assert!(desk::phone_record(&server.pool, other, "rec-other").await);
    query("DELETE FROM code_approvals")
        .execute(&server.pool)
        .await
        .unwrap();
    // A request row written by a peer (any holder of the vault key) for
    // that run reaches the phone, which signs a decision on it.
    let forged = uuid::Uuid::new_v4().to_string();
    let expires = (chrono::Utc::now() + chrono::Duration::minutes(30)).to_rfc3339();
    query("INSERT INTO code_approval_requests(id,run_id,device_id,call_id,tool,summary,rule,args_sha256,nonce,expires_at,status,outcome,created_at,updated_at) VALUES(?1,?2,'server','call_x','terminal','rm -rf .','0123456789abcdef',?3,?4,?5,'open',NULL,?6,?6)")
        .bind(&forged)
        .bind(run)
        .bind(format!("{:064x}", 7))
        .bind(format!("{:032x}", 9))
        .bind(&expires)
        .bind(chrono::Utc::now().to_rfc3339())
        .execute(&phone.pool)
        .await
        .unwrap();
    let decision = approvals::decide(
        &phone.pool,
        &forged,
        "once",
        keys.clone(),
        chrono::Utc::now(),
        || {},
    )
    .await
    .unwrap();
    phone.sync(&key).await.unwrap();
    // The server judges it at the end of its pass, against its own record:
    // there is none, so nothing is claimed and the run is not touched.
    sync::synchronize_kind(&server.pool, &server.session, &key, Some("artifact"))
        .await
        .unwrap();
    let verdict: Option<String> =
        query("SELECT verdict FROM code_approval_verdicts WHERE decision_id=?1")
            .bind(&decision)
            .fetch_optional(&server.pool)
            .await
            .unwrap()
            .map(|row| row.get("verdict"));
    assert_ne!(verdict.as_deref(), Some("accepted"));
    let claimed: i64 = query("SELECT count(*) AS n FROM code_approvals WHERE status<>'closed'")
        .fetch_one(&server.pool)
        .await
        .unwrap()
        .get("n");
    assert_eq!(claimed, 0);
    assert!(!desk::phone_record(&server.pool, run, &forged).await);
}

#[tokio::test]
async fn a_run_without_a_sandbox_says_so_to_the_phone() {
    let service = Service::start().await;
    let key = crypto::random_key();
    let (server, phone) = (
        reader(&service, "server").await,
        reader(&service, "phone").await,
    );
    let run = "run_0192f4a1b2c37d4e8f9a0b1c2d3e4f78";
    start_run(&server, run).await;
    crate::code::runs::set_sandboxed(&server.pool, run, false)
        .await
        .unwrap();
    crate::code::mirror::flush(&server.pool, run).await.unwrap();
    server.sync(&key).await.unwrap();
    phone.sync(&key).await.unwrap();
    let seen = crate::code::mirror::list(&phone.pool).await.unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].sandboxed, Some(false), "the phone shows no sandbox");
    // A jailed run says it as well, and a run that said nothing stays
    // unknown, never "sandboxed".
    crate::code::runs::set_sandboxed(&server.pool, run, true)
        .await
        .unwrap();
    crate::code::mirror::flush(&server.pool, run).await.unwrap();
    server.sync(&key).await.unwrap();
    phone.sync(&key).await.unwrap();
    assert_eq!(
        crate::code::mirror::list(&phone.pool).await.unwrap()[0].sandboxed,
        Some(true)
    );
    let other = "run_0192f4a1b2c37d4e8f9a0b1c2d3e4f79";
    start_run(&server, other).await;
    crate::code::mirror::flush(&server.pool, other)
        .await
        .unwrap();
    server.sync(&key).await.unwrap();
    phone.sync(&key).await.unwrap();
    let unknown = crate::code::mirror::list(&phone.pool)
        .await
        .unwrap()
        .into_iter()
        .find(|m| m.run_id == other)
        .unwrap();
    assert_eq!(unknown.sandboxed, None);
}

/// Appends one timed line to the trial's log, and says it.
fn note(dir: &std::path::Path, started: Instant, line: &str) {
    use std::io::Write as _;
    let stamp = format!(
        "{} +{:.2}s {line}\n",
        chrono::Utc::now().format("%H:%M:%S%.3f"),
        started.elapsed().as_secs_f64()
    );
    print!("{stamp}");
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(dir.join("phone.log"))
    {
        let _ = file.write_all(stamp.as_bytes());
    }
}

/// Approves the pairing of `code` as an unlocked device does
/// (`account_pairing_approve`): the vault key sealed under the code's
/// one-use secret, bound to the account and the request.
async fn approve_pairing(base: &str, code: &str, vault: &[u8; 32]) -> Result<(), AppError> {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
    let encoded = code
        .trim()
        .strip_prefix("srpair1.")
        .ok_or_else(|| error("pairing_invalid"))?;
    let wire: Value = serde_json::from_slice(
        &URL_SAFE_NO_PAD
            .decode(encoded)
            .map_err(|_| error("pairing_invalid"))?,
    )
    .map_err(|_| error("pairing_invalid"))?;
    let request = wire["request_id"].as_str().unwrap_or_default();
    let account = wire["account_id"].as_str().unwrap_or_default();
    let secret = crypto::decode_key(wire["secret"].as_str().unwrap_or_default())?;
    let body = serde_json::to_vec(&json!({"v":1,"key":crypto::encode(vault)}))
        .map_err(|_| error("pairing_invalid"))?;
    let envelope = crypto::seal(
        &secret,
        &format!("subrosa:pairing:v1:{account}:{request}"),
        &body,
    )?;
    request_within(
        base,
        Some(&Redacted::new("phone".into())),
        reqwest::Method::POST,
        &format!("/api/v1/pairing/{request}/approve"),
        Some(json!({"envelope":envelope})),
        Duration::from_secs(10),
    )
    .await
    .map(|_| ())
}

/// The machine trial's phone (lot C6.4). Run on the Mac with
/// `SUBROSA_C64_TRIAL_DIR=<folder> cargo test --features code-cli --lib
/// nuc_trial_phone -- --ignored --nocapture`; it serves the fake journal
/// on `127.0.0.1:47310` (`SUBROSA_C64_TRIAL_PORT`), approves the pairing
/// whose code the operator drops in `<folder>/pair-code`, writes its key's
/// fingerprint to `<folder>/fingerprint`, answers each approval request
/// `once`, logs every mirror it sees, and stops at `<folder>/stop` or after
/// 40 minutes. The service holds the vault key in memory only and the
/// fake account is named `account-one`: no real key, no real account.
#[tokio::test]
#[ignore = "the machine trial's phone, run by hand"]
async fn nuc_trial_phone() {
    let dir = std::path::PathBuf::from(
        std::env::var("SUBROSA_C64_TRIAL_DIR").expect("SUBROSA_C64_TRIAL_DIR names the folder"),
    );
    std::fs::create_dir_all(&dir).unwrap();
    let port = std::env::var("SUBROSA_C64_TRIAL_PORT").unwrap_or_else(|_| "47310".into());
    let service = Service::start_at(&format!("127.0.0.1:{port}")).await;
    {
        let mut journal = service.journal.lock().await;
        journal.wait_for = Duration::from_secs(20);
        journal.devices = vec![
            json!({"id":"phone","name":"phone","kind":"native","app_version":"1.98.0","revoked_at":null}),
            json!({"id":"nuc","name":"nuc","kind":"native","app_version":"1.98.0","revoked_at":null}),
        ];
    }
    let started = Instant::now();
    let vault = crypto::random_key();
    let phone = reader(&service, "phone").await;
    let keys = Arc::new(software::Keys::default());
    let key_id = approvals::enroll(&phone.pool, keys.clone(), "Trial phone", chrono::Utc::now())
        .await
        .unwrap();
    phone.sync(&vault).await.unwrap();
    let mine = approvals::list_keys(&phone.pool)
        .await
        .unwrap()
        .into_iter()
        .find(|k| k.id == key_id)
        .unwrap();
    std::fs::write(
        dir.join("fingerprint"),
        format!("{}\n{}\n", mine.id, mine.fingerprint),
    )
    .unwrap();
    note(
        &dir,
        started,
        &format!(
            "service on 127.0.0.1:{port}; phone key {} {}",
            mine.id, mine.fingerprint
        ),
    );
    let deadline = Instant::now() + Duration::from_secs(40 * 60);
    let mut paired = false;
    let mut answered = std::collections::BTreeSet::new();
    let mut seen_mirrors = std::collections::BTreeMap::new();
    let mut seen_requests = std::collections::BTreeMap::new();
    while Instant::now() < deadline && !dir.join("stop").exists() {
        if !paired {
            if let Ok(code) = std::fs::read_to_string(dir.join("pair-code")) {
                match approve_pairing(&service.base, &code, &vault).await {
                    Ok(()) => note(
                        &dir,
                        started,
                        "pairing approved (vault key sealed under the code's secret)",
                    ),
                    Err(error) => note(
                        &dir,
                        started,
                        &format!("pairing NOT approved: {}", error.code),
                    ),
                }
                paired = true;
            }
        }
        if let Err(error) = phone.sync(&vault).await {
            note(&dir, started, &format!("phone pass failed: {}", error.code));
        }
        for mirror in crate::code::mirror::list(&phone.pool)
            .await
            .unwrap_or_default()
        {
            let state = format!(
                "{} {} steps={} spent={} sandboxed={:?} device={:?} project={:?}",
                mirror.status,
                mirror.phase,
                mirror.step_count,
                mirror.spent_usd,
                mirror.sandboxed,
                mirror.device_id,
                mirror.project
            );
            if seen_mirrors.get(&mirror.run_id) != Some(&state) {
                note(&dir, started, &format!("mirror {}: {state}", mirror.run_id));
                seen_mirrors.insert(mirror.run_id.clone(), state);
            }
        }
        for request in approvals::list_requests(&phone.pool)
            .await
            .unwrap_or_default()
        {
            let state = format!(
                "{} {:?} {:?}",
                request.status, request.outcome, request.summary
            );
            if seen_requests.get(&request.id) != Some(&state) {
                note(&dir, started, &format!("request {}: {state}", request.id));
                seen_requests.insert(request.id.clone(), state);
            }
            if request.status == "open" && answered.insert(request.id.clone()) {
                match approvals::decide(
                    &phone.pool,
                    &request.id,
                    "once",
                    keys.clone(),
                    chrono::Utc::now(),
                    || {},
                )
                .await
                {
                    Ok(decision) => {
                        let _ = phone.sync(&vault).await;
                        note(
                            &dir,
                            started,
                            &format!("decided once on {} (decision {decision}), sent", request.id),
                        );
                    }
                    Err(error) => note(
                        &dir,
                        started,
                        &format!("decision refused here: {}", error.code),
                    ),
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    // What the service saw: classes and devices, never a clear path.
    let journal = service.journal.lock().await;
    let mut kinds = std::collections::BTreeMap::new();
    for revision in &journal.revisions {
        *kinds
            .entry(format!(
                "{}/{}",
                revision.device_id.clone().unwrap_or_default(),
                revision.kind
            ))
            .or_insert(0) += 1;
        for clear in ["/srv/", "/var/lib/", "rules-canary", "cdm_"] {
            assert!(!revision.ciphertext.contains(clear), "{clear} in clear");
        }
    }
    note(&dir, started, &format!("journal: {kinds:?}"));
}

/// A mirror of a writer that did not say (the C6.1 shape, without
/// `sandboxed`) is admitted and read as unknown, never as jailed; one that
/// says is read as it says (lot C6.4, M1 of its audit).
#[tokio::test]
async fn a_mirror_without_the_sandbox_mark_is_unknown_and_never_jailed() {
    let service = Service::start().await;
    let key = crypto::random_key();
    let (mac, phone) = (
        reader(&service, "mac").await,
        reader(&service, "phone").await,
    );
    push_as_peer(&mac, &key, "artifact", "code_run_mirrors", hostile_mirror()).await;
    phone.sync(&key).await.unwrap();
    assert_eq!(issues(&phone).await, 0, "admitted, not set aside");
    let seen = crate::code::mirror::list(&phone.pool).await.unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].sandboxed, None);
    let mut said = hostile_mirror();
    said["id"] = json!("0192f4a1-b2c3-7d4e-8f9a-0b1c2d3e4f6a");
    said["run_id"] = json!("run_0192f4a1b2c37d4e8f9a0b1c2d3e4f6a");
    said["sandboxed"] = json!(0);
    push_as_peer(&mac, &key, "artifact", "code_run_mirrors", said).await;
    phone.sync(&key).await.unwrap();
    let listed = crate::code::mirror::list(&phone.pool).await.unwrap();
    let said = listed
        .iter()
        .find(|m| m.run_id == "run_0192f4a1b2c37d4e8f9a0b1c2d3e4f6a")
        .unwrap();
    assert_eq!(said.sandboxed, Some(false));
}
