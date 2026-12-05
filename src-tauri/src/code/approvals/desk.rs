//! The desktop's side of an approval answered from the phone (lot C6.2).
//!
//! The record, the claim and the hand-over:
//!
//! 1. **A candidate.** When the code rules answer `ask` for a call
//!    (`/rules/decide`), the service remembers what it judged, in memory:
//!    the run, the session, the call's id, the tool, the rule's key, the
//!    canonical hash of the call ([`super::Subject`]) and its summary.
//! 2. **An open request.** When the runtime then really waits on the person
//!    (its `pre_approval_request` hook, relayed by the plugin to
//!    `/approvals/open` with the call's id and the rule's key), the
//!    candidate becomes a record of `code_approvals` and a request row the
//!    phone receives, with a nonce drawn here and an expiry by this clock.
//!    Only a run that has a mirror (so not a temporary chat's, and only in
//!    the app's process) is supervised; any other call waits at the desk
//!    alone, as before.
//! 3. **A claim.** After each pass, [`settle`] judges every decision not
//!    judged yet ([`super::verify`]); one that holds claims the record by a
//!    conditional update (`open` to `claimed`), so the first valid answer
//!    wins, and wakes the plugin's wait (`/approvals/await`), which hands
//!    the choice to the runtime for exactly that call.
//! 4. **The close.** The runtime's `post_approval_response` hook (relayed to
//!    `/approvals/close`) says what it actually did: the phone's choice, the
//!    desk's, or the timeout. The record closes once, the request row says
//!    so to the phone, and a claimed decision the runtime did not apply
//!    (the desk answered first) is recorded as refused.
//!
//! Nothing here is long-lived: the record is a row (ADR-0018), the wait is
//! the runtime's own, and a record still open when the app starts again
//! belonged to a runtime that is gone ([`install`] closes it).

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::Duration;

use serde_json::{json, Value};
use sqlx::query::query;
use sqlx::row::Row as _;
use sqlx_sqlite::SqlitePool;
use tokio::sync::Notify;

use super::{verify, ApprovalKey, Decision, Pending, Subject};
use crate::domain::types::AppError;

/// The most candidates kept: the calls asked about whose approval has not
/// opened yet. An approval opens right after its question, on the same
/// thread of the runtime, so a few are enough.
const MAX_CANDIDATES: usize = 256;
/// The longest the plugin's wait is held before it asks again.
pub const AWAIT_HOLD: Duration = Duration::from_secs(20);
/// The most decisions one pass judges.
const SETTLE_BATCH: i64 = 100;

fn failed(error: sqlx::error::Error) -> AppError {
    AppError::new("code_approval_failed", error.to_string())
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

static POOL: OnceLock<SqlitePool> = OnceLock::new();

/// The app's database, once the app installed the desk, or the code
/// service's (`subrosa-code serve`, lot C6.4). A plain `subrosa-code run`
/// never installs it: its runs keep their standing policy (`--approvals`).
#[must_use]
pub fn installed() -> Option<SqlitePool> {
    POOL.get().cloned()
}

/// Makes this process the desk: called once by the app at launch. Every
/// record still open belonged to a runtime of an earlier launch, which is
/// gone: closed as `gone`, and the phone is told.
pub async fn install(pool: SqlitePool) {
    if POOL.set(pool.clone()).is_err() {
        return;
    }
    startup(&pool, chrono::Utc::now()).await;
}

/// What the desk does once at launch: every record an earlier launch left
/// open belonged to a runtime that is gone, and is closed as `gone` (a
/// refusal), its request published closed to the phone.
pub async fn startup(pool: &SqlitePool, now: chrono::DateTime<chrono::Utc>) {
    if let Err(error) = sweep_gone(pool, now).await {
        tracing::warn!(code = %error.code, "code approvals: stale requests not closed");
    }
}

/// The call ids a runtime makes up when the provider gave none
/// (`call_` and twelve hex digits of a hash of the tool and its arguments):
/// two sessions running the same call carry the same one. Such a call is
/// never answered from the phone. A closed, exact shape; a provider that
/// happens to use it is decided at the desk too.
#[must_use]
pub fn made_up_call_id(call_id: &str) -> bool {
    call_id.len() == 17
        && call_id.starts_with("call_")
        && call_id[5..]
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Whether this desk can be answered from a phone at all: the account
/// synchronises and the person accepted, here, an approval key that is
/// neither revoked in its row nor ever seen revoked here.
pub async fn supervisable(pool: &SqlitePool) -> bool {
    query(
        "SELECT 1 FROM code_approval_key_trust t JOIN code_approval_keys k ON k.id = t.key_id
         WHERE t.accepted_at IS NOT NULL AND t.revoked_at IS NULL AND k.revoked_at IS NULL
           AND k.public_key = t.public_key AND k.device_id = t.device_id
           AND (SELECT enabled FROM account_sync_control WHERE id=1) = 1
         LIMIT 1",
    )
    .fetch_optional(pool)
    .await
    .ok()
    .flatten()
    .is_some()
}

/// A call the rules asked about, until its approval opens.
#[derive(Clone, Debug)]
pub struct Candidate {
    pub run_id: String,
    pub session_id: String,
    pub call_id: String,
    pub rule_key: String,
    pub subject: Subject,
    /// The run's folder, written `.` in what the phone is shown.
    pub root: Option<String>,
}

static CANDIDATES: LazyLock<Mutex<VecDeque<Candidate>>> =
    LazyLock::new(|| Mutex::new(VecDeque::new()));

/// Remembers what the rules judged of a call they ask about.
pub fn remember(candidate: Candidate) {
    let mut list = lock(&CANDIDATES);
    // The same call asked again in the same session replaces its earlier
    // question; another session's question of the same id is kept beside
    // it, so that `take` sees the two and refuses both.
    list.retain(|c| {
        !(c.run_id == candidate.run_id
            && c.session_id == candidate.session_id
            && c.call_id == candidate.call_id)
    });
    if list.len() >= MAX_CANDIDATES {
        list.pop_front();
    }
    list.push_back(candidate);
}

/// The candidate of `call_id` in `run_id`, judged under `rule_key`, taken.
/// Two candidates under one call id (two sessions asked about the same
/// call): which one waits cannot be told, so neither is taken.
fn take(run_id: &str, session_id: &str, call_id: &str, rule_key: &str) -> Option<Candidate> {
    let mut list = lock(&CANDIDATES);
    let sharing = list.iter().filter(|c| c.call_id == call_id).count();
    if sharing != 1 {
        list.retain(|c| c.call_id != call_id);
        return None;
    }
    let at = list.iter().position(|c| {
        c.run_id == run_id
            && c.session_id == session_id
            && c.call_id == call_id
            && c.rule_key == rule_key
    })?;
    list.remove(at)
}

/// What `open` made of a call the runtime waits on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Opened {
    /// The phone may answer it.
    Phone(String),
    /// The phone is told, and decides nothing: its summary would not show
    /// all that runs (`Subject::phone_summary`).
    DeskOnly(String),
}

static WAITERS: LazyLock<Mutex<HashMap<String, Arc<Notify>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn waiter(request_id: &str) -> Arc<Notify> {
    lock(&WAITERS)
        .entry(request_id.to_string())
        .or_insert_with(|| Arc::new(Notify::new()))
        .clone()
}

fn wake(request_id: &str) {
    if let Some(notify) = lock(&WAITERS).get(request_id) {
        notify.notify_one();
    }
}

async fn me(pool: &SqlitePool) -> Result<(Option<String>, Option<String>), AppError> {
    let row = query("SELECT device_id, account_id FROM account_sync_control WHERE id=1")
        .fetch_optional(pool)
        .await
        .map_err(failed)?;
    Ok(row.map_or((None, None), |row| {
        (
            row.try_get("device_id").ok().flatten(),
            row.try_get("account_id").ok().flatten(),
        )
    }))
}

fn random_hex(bytes: usize) -> String {
    (0..bytes)
        .map(|_| format!("{:02x}", rand::random::<u8>()))
        .collect()
}

/// Opens the request of a call the runtime now waits on, when the rules
/// asked about it and its run is supervised. `Ok(None)`: the desk alone
/// answers (no candidate under that key, a run without a mirror).
#[allow(clippy::too_many_arguments)]
pub async fn open(
    pool: &SqlitePool,
    run_id: &str,
    session_id: &str,
    call_id: &str,
    rule_key: &str,
    runtime_timeout: Option<i64>,
    home: Option<&str>,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<Option<Opened>, AppError> {
    let Some(candidate) = take(run_id, session_id, call_id, rule_key) else {
        return Ok(None);
    };
    // A runtime that would give up before the request expires (a runtime
    // not rendered for supervision) is answered at the desk.
    if runtime_timeout.is_none_or(|t| t < super::APPROVAL_WAIT_SECONDS) {
        return Ok(None);
    }
    if made_up_call_id(call_id) || !supervisable(pool).await {
        return Ok(None);
    }
    // Another approval of the same call id still waits: neither is the
    // phone's to answer.
    let shared = query("SELECT 1 FROM code_approvals WHERE call_id=?1 AND status<>'closed'")
        .bind(call_id)
        .fetch_optional(pool)
        .await
        .map_err(failed)?
        .is_some();
    if shared {
        return Ok(None);
    }
    let mirrored = query("SELECT 1 FROM code_run_mirrors WHERE run_id=?1")
        .bind(run_id)
        .fetch_optional(pool)
        .await
        .map_err(failed)?
        .is_some();
    if !mirrored {
        return Ok(None);
    }
    let (device, _) = me(pool).await?;
    let id = uuid::Uuid::new_v4().to_string();
    let nonce = random_hex(16);
    let expires = now
        + chrono::Duration::seconds(super::APPROVAL_WAIT_SECONDS - super::EXPIRY_MARGIN_SECONDS);
    let args = candidate.subject.args_sha256();
    let summary = candidate
        .subject
        .phone_summary(candidate.root.as_deref(), home);
    let status = if summary.is_some() {
        "open"
    } else {
        "desk_only"
    };
    let summary = summary.unwrap_or_default();
    let at = now.to_rfc3339();
    let mut tx = pool.begin().await.map_err(failed)?;
    query(
        "INSERT INTO code_approvals(id,run_id,session_id,call_id,tool,rule_key,args_sha256,nonce,opened_at,expires_at,status)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
    )
    .bind(&id)
    .bind(run_id)
    .bind(session_id)
    .bind(call_id)
    .bind(&candidate.subject.tool)
    .bind(rule_key)
    .bind(&args)
    .bind(&nonce)
    .bind(&at)
    .bind(expires.to_rfc3339())
    .bind(status)
    .execute(&mut *tx)
    .await
    .map_err(failed)?;
    query(
        "INSERT INTO code_approval_requests(id,run_id,device_id,call_id,tool,summary,rule,args_sha256,nonce,expires_at,status,outcome,created_at,updated_at)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?12,NULL,?11,?11)",
    )
    .bind(&id)
    .bind(run_id)
    .bind(device.as_deref())
    .bind(call_id)
    .bind(&candidate.subject.tool)
    .bind(&summary)
    .bind(rule_key)
    .bind(&args)
    .bind(&nonce)
    .bind(expires.to_rfc3339())
    .bind(&at)
    .bind(status)
    .execute(&mut *tx)
    .await
    .map_err(failed)?;
    tx.commit().await.map_err(failed)?;
    if let Err(error) =
        crate::code::mirror::set_phase(pool, run_id, crate::code::mirror::Phase::Waiting).await
    {
        tracing::warn!(code = %error.code, "code approvals: the mirror did not say waiting");
    }
    crate::account::poke();
    Ok(Some(if status == "open" {
        Opened::Phone(id)
    } else {
        Opened::DeskOnly(id)
    }))
}

/// Whether the runtime's approval request `request_id` of `run_id` is a
/// record the phone may answer (lot C6.4). The plugin gives the runtime's
/// waiting entry the desk record's id when it opens one, so the
/// `approval.request` the code CLI sees carries that id: the record must
/// be exactly that one, of that run, `open` or `claimed`. Anything else
/// (another call's record, the run's latest, a `desk_only` one, none) is
/// not the phone's: the run's `--approvals` policy answers, never an
/// authorization taken from another call.
pub async fn phone_record(pool: &SqlitePool, run_id: &str, request_id: &str) -> bool {
    query("SELECT 1 FROM code_approvals WHERE id=?1 AND run_id=?2 AND status IN ('open','claimed')")
        .bind(request_id)
        .bind(run_id)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
        .is_some()
}

/// How the record `request_id` closed, once it has: its outcome (`once`,
/// `deny`, `timeout`, `gone`…) and who answered (`phone`, `desk`,
/// `expiry`, `gone`). `None` while it is still open.
pub async fn closed_as(pool: &SqlitePool, request_id: &str) -> Option<(String, String)> {
    let row = query("SELECT status, outcome, answered_by FROM code_approvals WHERE id=?1")
        .bind(request_id)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()?;
    let status: String = row.get("status");
    (status == "closed").then(|| {
        (
            row.get::<Option<String>, _>("outcome")
                .unwrap_or_else(|| "deny".into()),
            row.get::<Option<String>, _>("answered_by")
                .unwrap_or_else(|| "desk".into()),
        )
    })
}

/// The record's run, for the service's check that the asking runtime may
/// act on it.
pub async fn run_of(pool: &SqlitePool, request_id: &str) -> Result<Option<String>, AppError> {
    Ok(query("SELECT run_id FROM code_approvals WHERE id=?1")
        .bind(request_id)
        .fetch_optional(pool)
        .await
        .map_err(failed)?
        .map(|row| row.get("run_id")))
}

/// What the plugin's wait is answered: a claimed decision to hand to the
/// runtime, nothing yet (`open`), or the end (`open: false`). Holds at most
/// `hold` for a claim.
pub async fn await_decision(pool: &SqlitePool, request_id: &str, hold: Duration) -> Value {
    let notify = waiter(request_id);
    let deadline = tokio::time::Instant::now() + hold;
    loop {
        // Armed before the read: a claim between the two still wakes it.
        let notified = notify.notified();
        let row = query("SELECT status, outcome, decision_id FROM code_approvals WHERE id=?1")
            .bind(request_id)
            .fetch_optional(pool)
            .await;
        match row {
            Ok(Some(row)) => {
                let status: String = row.get("status");
                match status.as_str() {
                    "claimed" => {
                        let outcome: Option<String> = row.get("outcome");
                        let decision: Option<String> = row.get("decision_id");
                        return json!({"open": true, "decision": outcome, "decision_id": decision});
                    }
                    "open" => {}
                    _ => return json!({"open": false}),
                }
            }
            // A record that cannot be read is no decision.
            _ => return json!({"open": false}),
        }
        if tokio::time::timeout_at(deadline, notified).await.is_err() {
            return json!({"open": true, "decision": null});
        }
    }
}

/// What the runtime did with the approval `request_id`, as its
/// `post_approval_response` hook says: `choice` is the runtime's own word
/// (`once`, `session`, `always`, `deny`, `timeout`), and `phone_decision`
/// the decision the plugin handed it, if it did. The record closes once:
/// by the phone when the runtime applied the claimed decision, else by the
/// desk (or the expiry), and a claimed decision it did not apply is
/// recorded as refused, the desk having answered first.
pub async fn close(
    pool: &SqlitePool,
    request_id: &str,
    choice: &str,
    phone_decision: Option<&str>,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<(), AppError> {
    let outcome = if super::OUTCOMES.contains(&choice) {
        choice
    } else {
        // Anything the runtime calls otherwise refused the call.
        "deny"
    };
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.map_err(failed)?;
    let Some(row) =
        query("SELECT run_id, status, outcome, decision_id FROM code_approvals WHERE id=?1")
            .bind(request_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(failed)?
    else {
        return Ok(());
    };
    let status: String = row.get("status");
    if status == "closed" {
        return Ok(());
    }
    let run_id: String = row.get("run_id");
    let claimed: Option<String> = row.get("decision_id");
    let claimed_outcome: Option<String> = row.get("outcome");
    let by_phone = status == "claimed"
        && claimed.is_some()
        && phone_decision == claimed.as_deref()
        && claimed_outcome.as_deref() == Some(outcome);
    let by = if by_phone {
        "phone"
    } else if outcome == "timeout" {
        "expiry"
    } else {
        "desk"
    };
    if status == "claimed" && !by_phone {
        if let Some(decision) = &claimed {
            let reason = if outcome == "timeout" {
                "not_applied"
            } else {
                "desk_first"
            };
            query("UPDATE code_approval_verdicts SET verdict='refused', reason=?2 WHERE decision_id=?1")
                .bind(decision)
                .bind(reason)
                .execute(&mut *tx)
                .await
                .map_err(failed)?;
            tracing::warn!(request = %request_id, decision = %decision, "code approvals: a phone decision came second and was not applied");
        }
    }
    query("UPDATE code_approvals SET status='closed', outcome=?2, answered_by=?3, closed_at=?4 WHERE id=?1 AND status<>'closed'")
        .bind(request_id)
        .bind(outcome)
        .bind(by)
        .bind(now.to_rfc3339())
        .execute(&mut *tx)
        .await
        .map_err(failed)?;
    let shown = if outcome == "timeout" {
        "expired"
    } else {
        "answered"
    };
    query("UPDATE code_approval_requests SET status=?2, outcome=?3, updated_at=?4 WHERE id=?1")
        .bind(request_id)
        .bind(shown)
        .bind(outcome)
        .bind(now.to_rfc3339())
        .execute(&mut *tx)
        .await
        .map_err(failed)?;
    tx.commit().await.map_err(failed)?;
    wake(request_id);
    lock(&WAITERS).remove(request_id);
    if let Err(error) =
        crate::code::mirror::set_phase(pool, &run_id, crate::code::mirror::Phase::Working).await
    {
        tracing::debug!(code = %error.code, "code approvals: the mirror did not say working");
    }
    crate::account::poke();
    Ok(())
}

/// Closes, as expired (a refusal), every record whose runtime should have
/// given up by now: the request's expiry and the margin past. A runtime
/// that died without its `post_approval_response` leaves nothing open on
/// the phone for long.
pub async fn close_expired(
    pool: &SqlitePool,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<(), AppError> {
    let limit = now - chrono::Duration::seconds(super::EXPIRY_MARGIN_SECONDS);
    let expired: Vec<(String, Option<String>)> =
        query("SELECT id, decision_id, expires_at FROM code_approvals WHERE status<>'closed'")
            .fetch_all(pool)
            .await
            .map_err(failed)?
            .iter()
            .filter(|row| {
                let at: String = row.get("expires_at");
                // A time that cannot be read has expired.
                chrono::DateTime::parse_from_rfc3339(&at)
                    .map_or(true, |at| at.with_timezone(&chrono::Utc) <= limit)
            })
            .map(|row| (row.get("id"), row.get("decision_id")))
            .collect();
    for (id, decision) in expired {
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.map_err(failed)?;
        query("UPDATE code_approvals SET status='closed', outcome='timeout', answered_by='expiry', closed_at=?2 WHERE id=?1 AND status<>'closed'")
            .bind(&id)
            .bind(now.to_rfc3339())
            .execute(&mut *tx)
            .await
            .map_err(failed)?;
        query("UPDATE code_approval_requests SET status='expired', outcome='timeout', updated_at=?2 WHERE id=?1")
            .bind(&id)
            .bind(now.to_rfc3339())
            .execute(&mut *tx)
            .await
            .map_err(failed)?;
        if let Some(decision) = decision {
            query("UPDATE code_approval_verdicts SET verdict='refused', reason='not_applied' WHERE decision_id=?1")
                .bind(&decision)
                .execute(&mut *tx)
                .await
                .map_err(failed)?;
        }
        tx.commit().await.map_err(failed)?;
        wake(&id);
    }
    Ok(())
}

/// The key the person accepts on this device, by the fingerprint the desk
/// showed them, compared with the phone's: the one gesture that makes a key
/// sign anything here. Refused when the key's row is gone, revoked in its
/// row or ever seen revoked here, when the fingerprint is not that of the
/// key's public half now, or when a key under this id was accepted with
/// another public half. Kept in `code_approval_key_trust`, which never
/// travels.
pub async fn accept(
    pool: &SqlitePool,
    key_id: &str,
    shown_fingerprint: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<(), AppError> {
    let changed = || {
        AppError::new(
            "code_approval_key_changed",
            "This key is not the one shown. Compare the fingerprint again on both devices.",
        )
    };
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.map_err(failed)?;
    let row = query("SELECT device_id, public_key, revoked_at FROM code_approval_keys WHERE id=?1")
        .bind(key_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(failed)?
        .ok_or_else(changed)?;
    let device: String = row.get("device_id");
    let public_key: String = row.get("public_key");
    let trust = query("SELECT public_key, revoked_at FROM code_approval_key_trust WHERE key_id=?1")
        .bind(key_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(failed)?;
    let revoked = row.get::<Option<String>, _>("revoked_at").is_some()
        || trust
            .as_ref()
            .is_some_and(|t| t.get::<Option<String>, _>("revoked_at").is_some());
    if revoked {
        return Err(AppError::new(
            "code_approval_key_revoked",
            "This key was revoked. Set up approvals on the phone again.",
        ));
    }
    let pinned_elsewhere = trust
        .as_ref()
        .and_then(|t| t.get::<Option<String>, _>("public_key"))
        .is_some_and(|pinned| pinned != public_key);
    if pinned_elsewhere || super::fingerprint(&public_key).as_deref() != Some(shown_fingerprint) {
        return Err(changed());
    }
    // Two keys the person could not tell apart by what both screens show:
    // neither is accepted on that showing.
    let lookalike = query("SELECT public_key FROM code_approval_keys WHERE id<>?1")
        .bind(key_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(failed)?
        .iter()
        .any(|other| {
            super::fingerprint(&other.get::<String, _>("public_key")).as_deref()
                == Some(shown_fingerprint)
        });
    if lookalike {
        return Err(AppError::new(
            "code_approval_key_ambiguous",
            "Another key shows this fingerprint. Set up approvals on the phone again.",
        ));
    }
    query("INSERT INTO code_approval_key_trust(key_id, device_id, public_key, fingerprint, accepted_at) VALUES(?1,?2,?3,?4,?5)
           ON CONFLICT(key_id) DO UPDATE SET device_id=excluded.device_id, public_key=excluded.public_key, fingerprint=excluded.fingerprint, accepted_at=excluded.accepted_at")
        .bind(key_id)
        .bind(&device)
        .bind(&public_key)
        .bind(shown_fingerprint)
        .bind(now.to_rfc3339())
        .execute(&mut *tx)
        .await
        .map_err(failed)?;
    tx.commit().await.map_err(failed)?;
    Ok(())
}

/// Accepts, on this desk, the approval key whose fingerprint it showed the
/// person (desktop only: a phone accepts nothing; the runtime reaches no
/// Tauri command, and the code service has no route for it).
#[tauri::command]
pub async fn code_approval_key_accept(
    app: tauri::AppHandle,
    key_id: String,
    fingerprint: String,
) -> Result<(), AppError> {
    let pool = crate::commands::repositories(&app).await?.pool.clone();
    accept(&pool, &key_id, &fingerprint, chrono::Utc::now()).await
}

/// Closes every record still open: its runtime is gone.
pub async fn sweep_gone(
    pool: &SqlitePool,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<(), AppError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.map_err(failed)?;
    query("UPDATE code_approval_requests SET status='gone', outcome='gone', updated_at=?1 WHERE id IN (SELECT id FROM code_approvals WHERE status<>'closed')")
        .bind(now.to_rfc3339())
        .execute(&mut *tx)
        .await
        .map_err(failed)?;
    query("UPDATE code_approvals SET status='closed', outcome='gone', answered_by='gone', closed_at=?1 WHERE status<>'closed'")
        .bind(now.to_rfc3339())
        .execute(&mut *tx)
        .await
        .map_err(failed)?;
    tx.commit().await.map_err(failed)?;
    Ok(())
}

fn pending_of(row: &sqlx_sqlite::SqliteRow) -> Option<Pending> {
    let expires: String = row.try_get("expires_at").ok()?;
    Some(Pending {
        id: row.try_get("id").ok()?,
        run_id: row.try_get("run_id").ok()?,
        call_id: row.try_get("call_id").ok()?,
        args_sha256: row.try_get("args_sha256").ok()?,
        nonce: row.try_get("nonce").ok()?,
        expires_at: chrono::DateTime::parse_from_rfc3339(&expires)
            .ok()?
            .with_timezone(&chrono::Utc),
        status: row.try_get("status").ok()?,
    })
}

fn decision_of(row: &sqlx_sqlite::SqliteRow) -> Option<Decision> {
    Some(Decision {
        id: row.try_get("id").ok()?,
        request_id: row.try_get("request_id").ok()?,
        run_id: row.try_get("run_id").ok()?,
        call_id: row.try_get("call_id").ok()?,
        args_sha256: row.try_get("args_sha256").ok()?,
        nonce: row.try_get("nonce").ok()?,
        expires_at: row.try_get("expires_at").ok()?,
        choice: row.try_get("choice").ok()?,
        device_id: row.try_get("device_id").ok()?,
        key_id: row.try_get("key_id").ok()?,
        signed_at: row.try_get("signed_at").ok()?,
        signature: row.try_get("signature").ok()?,
    })
}

/// Claims the record `request_id` for a verified decision: the first valid
/// answer wins, and the record moves only from `open`, whoever calls this.
/// Returns how many records moved (0 or 1). A caller that skipped
/// [`super::verify`] still cannot claim a record already claimed or closed.
pub(crate) async fn claim(
    conn: &mut sqlx_sqlite::SqliteConnection,
    request_id: &str,
    choice: super::Choice,
    decision_id: &str,
) -> Result<u64, AppError> {
    Ok(query("UPDATE code_approvals SET status='claimed', outcome=?2, decision_id=?3 WHERE id=?1 AND status='open'")
        .bind(request_id)
        .bind(choice.as_str())
        .bind(decision_id)
        .execute(&mut *conn)
        .await
        .map_err(failed)?
        .rows_affected())
}

/// Judges every decision this device has not judged yet, once each, in the
/// order they arrived. A decision that holds claims its record and wakes
/// the plugin's wait; one that does not is refused, recorded and logged,
/// and its request stays open at the desk. Returns how many were accepted.
pub async fn settle(
    pool: &SqlitePool,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<usize, AppError> {
    close_expired(pool, now).await?;
    // A phone instruction left unanswered stops its run's turn (lot C6.3).
    for stop in crate::code::phone::desk::sweep(pool, now).await {
        crate::code::phone::desk::perform(pool, stop).await;
    }
    let (me, account) = me(pool).await?;
    let Some(account) = account else {
        return Ok(0);
    };
    let ids: Vec<String> = query(
        "SELECT id FROM code_approval_decisions WHERE id NOT IN (SELECT decision_id FROM code_approval_verdicts) AND device_id IS NOT ?1 ORDER BY rowid LIMIT ?2",
    )
    .bind(me.as_deref())
    .bind(SETTLE_BATCH)
    .fetch_all(pool)
    .await
    .map_err(failed)?
    .iter()
    .map(|row| row.get("id"))
    .collect();
    let mut accepted = 0;
    for id in ids {
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.map_err(failed)?;
        let Some(decision) = query("SELECT * FROM code_approval_decisions WHERE id=?1")
            .bind(&id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(failed)?
            .as_ref()
            .and_then(decision_of)
        else {
            continue;
        };
        let mut pending = query("SELECT * FROM code_approvals WHERE id=?1")
            .bind(&decision.request_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(failed)?
            .as_ref()
            .and_then(pending_of);
        // A phone turn (lot C6.3) has no record until it holds: the desk
        // builds the one it is judged against from its own facts, and
        // nothing the turn's row says of itself but its text.
        let mut turn = None;
        let mut early = None;
        let first_judgment = pending.is_none();
        if pending.is_none() {
            match crate::code::phone::desk::turn_pending(&mut tx, &decision, me.as_deref(), now)
                .await?
            {
                Some(Ok(found)) => {
                    pending = Some(found.pending.clone());
                    turn = Some(found);
                }
                Some(Err(refusal)) => early = Some(refusal),
                None => {}
            }
        }
        let nonce_used = query("SELECT 1 FROM code_approval_nonces WHERE nonce=?1")
            .bind(&decision.nonce)
            .fetch_optional(&mut *tx)
            .await
            .map_err(failed)?
            .is_some();
        // The key as the person accepted it HERE (pass 2 of C6.2): its
        // public half and its device pinned at the acceptance, revoked if
        // it was ever seen revoked here, or its row is revoked or gone. A
        // received row is a transport; it never makes a key count.
        let key = query(
            "SELECT t.key_id, t.device_id, t.public_key,
                    (t.revoked_at IS NOT NULL OR k.id IS NULL OR k.revoked_at IS NOT NULL) AS revoked
             FROM code_approval_key_trust t LEFT JOIN code_approval_keys k ON k.id = t.key_id
             WHERE t.key_id=?1 AND t.accepted_at IS NOT NULL",
        )
        .bind(&decision.key_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(failed)?
        .map(|row| ApprovalKey {
            id: row.get("key_id"),
            device_id: row.get("device_id"),
            public_key: row.get("public_key"),
            revoked: row.get::<i64, _>("revoked") == 1,
        });
        let enrolled_only = key.is_none()
            && query("SELECT 1 FROM code_approval_keys WHERE id=?1")
                .bind(&decision.key_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(failed)?
                .is_some();
        // A refusal of a phone turn is said to the phone (L114): whatever
        // judged it, a turn's row was asked about.
        let was_turn = turn.is_some() || early.is_some();
        let mut verdict = match early {
            Some(refusal) => Err(refusal),
            None => verify(
                &decision,
                pending.as_ref(),
                nonce_used,
                key.as_ref(),
                &account,
                now,
            ),
        };
        if verdict == Err(super::Refusal::UnknownKey) && enrolled_only {
            verdict = Err(super::Refusal::KeyNotAccepted);
        }
        if let Ok(choice) = verdict {
            let claimed = match &turn {
                Some(turn) => {
                    crate::code::phone::desk::record_turn(&mut tx, turn, choice, &decision.id, now)
                        .await?
                }
                None => claim(&mut tx, &decision.request_id, choice, &decision.id).await?,
            };
            if claimed == 1 {
                query("INSERT INTO code_approval_nonces(nonce, used_at) VALUES(?1, ?2)")
                    .bind(&decision.nonce)
                    .bind(now.to_rfc3339())
                    .execute(&mut *tx)
                    .await
                    .map_err(failed)?;
            } else {
                verdict = Err(super::Refusal::NotOpen);
            }
        }
        let (word, reason) = match verdict {
            Ok(choice) => ("accepted", choice.as_str()),
            Err(refusal) => ("refused", refusal.as_str()),
        };
        query("INSERT INTO code_approval_verdicts(decision_id, request_id, verdict, reason, at) VALUES(?1,?2,?3,?4,?5)")
            .bind(&decision.id)
            .bind(&decision.request_id)
            .bind(word)
            .bind(reason)
            .bind(now.to_rfc3339())
            .execute(&mut *tx)
            .await
            .map_err(failed)?;
        tx.commit().await.map_err(failed)?;
        match verdict {
            Ok(_) => {
                accepted += 1;
                tracing::info!(request = %decision.request_id, "code approvals: a phone decision was accepted");
                wake(&decision.request_id);
                // A phone turn or an intent (lot C6.3): what it does.
                match crate::code::phone::desk::accepted(pool, &decision.request_id, now).await {
                    Ok(Some(action)) => crate::code::phone::desk::perform(pool, action).await,
                    Ok(None) => {}
                    Err(error) => {
                        tracing::warn!(code = %error.code, "code phone: an accepted turn was not acted on");
                    }
                }
            }
            // A decision about another desk's request is not this one's to
            // refuse aloud.
            Err(super::Refusal::UnknownRequest) => {}
            Err(refusal) => {
                tracing::warn!(request = %decision.request_id, decision = %decision.id, reason = refusal.as_str(), "code approvals: a phone decision was refused");
                if was_turn {
                    crate::code::phone::desk::publish_refusal(pool, &decision.request_id, refusal)
                        .await;
                }
                // An answer to the pilot refused at its first judgment: the
                // phone is told (a replay, which has its record, is not).
                if first_judgment {
                    crate::code::phone::desk::note_refusal(pool, &decision.request_id, refusal)
                        .await;
                }
            }
        }
    }
    Ok(accepted)
}

/// The service's three routes, behind its token and `may_act`.
pub mod routes {
    use serde::Deserialize;

    /// `/approvals/open`: the runtime waits on this call.
    #[derive(Deserialize)]
    pub struct Open {
        pub session_id: String,
        #[serde(default)]
        pub lineage: Vec<String>,
        pub tool_call_id: String,
        pub rule_key: String,
        /// The runtime's own approval wait, in seconds, as it reads it:
        /// a runtime that gives up sooner is answered at the desk.
        #[serde(default)]
        pub runtime_timeout: Option<i64>,
    }

    /// `/approvals/await`: the plugin's wait.
    #[derive(Deserialize)]
    pub struct Await {
        pub request_id: String,
    }

    /// `/approvals/close`: what the runtime did.
    #[derive(Deserialize)]
    pub struct Close {
        pub request_id: String,
        pub choice: String,
        #[serde(default)]
        pub phone_decision: Option<String>,
    }

    /// What `/rules/decide` carries for a candidate, next to its question.
    #[derive(Deserialize)]
    pub struct Binding {
        #[serde(default)]
        pub tool_call_id: Option<String>,
        #[serde(default)]
        pub args_sha256: Option<String>,
    }
}
