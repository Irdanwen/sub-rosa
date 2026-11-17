//! The desk's side of a phone turn (lot C6.3, ADR-0130 addendum).
//!
//! 1. **Judged like a decision.** A phone turn's decision is judged in
//!    `approvals::desk::settle`, by `approvals::verify`, against a record
//!    this desk builds from its own facts ([`turn_pending`]): the run is this
//!    desk's and still running, the hash is recomputed from the very text it
//!    will hand to the run, the expiry is in the future and at most
//!    [`TURN_TTL_SECONDS`] away. A turn that holds is recorded as closed in
//!    `code_approvals` by a conditional insert ([`record_turn`]), so it
//!    serves once; one that fails is refused, journaled and never given to
//!    the run.
//! 2. **Held until its intent is confirmed.** An instruction puts its run
//!    under a **hold** ([`hold_gate`], asked by the service before the
//!    rules): every tool that changes anything is refused; the reads are
//!    not. The turn handed to the run asks it to state its intent and end
//!    its turn. The reply of exactly that turn (its user message carries the
//!    turn's short id) is published as an intent request ([`state_intent`]);
//!    the phone confirms it (`once`, the hold lifts and the run is told to go
//!    ahead) or refuses it (`deny`, the hold lifts and nothing is said).
//!    Silence is a refusal: a hold past its time stops the run's turn.
//! 3. **Handed over as the person's turn.** The window, when it holds the
//!    run's chat, takes the turn first ([`code_phone_turn_claim`]) and submits
//!    it on its own connection, so the chat streams as usual; otherwise this
//!    process submits it through the app's gateway client after
//!    [`WINDOW_GRACE`]. Exactly one of them does. A stop interrupts the turn
//!    through the gateway, as the guard's stop does.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::Duration;

use serde_json::{json, Value};
use sqlx::query::query;
use sqlx::row::Row as _;
use sqlx_sqlite::{SqliteConnection, SqlitePool};
use tauri::{AppHandle, Emitter as _, Manager as _};

use super::{
    intent_hash, parse_intent, short_id, turn_hash, turn_text_ok, INTENT_RULE, INTENT_TOOL, SAY,
    STOP, STOP_TEXT, TURN_RULE, TURN_TOOLS, TURN_TTL_SECONDS,
};
use crate::code::approvals::{self, Choice, Decision, Pending, Refusal};
use crate::domain::types::AppError;

/// The event the window hears when a phone turn is to be handed to a run.
pub const TURN_EVENT: &str = "subrosa://code-phone-turn";
/// How long the window has to take a phone turn before this process hands
/// it to the run itself.
pub const WINDOW_GRACE: Duration = Duration::from_secs(3);
/// What a tool meets while its run is held.
pub const HOLD_MESSAGE: &str = "This instruction came from the person's phone: nothing may change before they confirm your intent. Read what you need, then reply with two lines, Intent: (one sentence) and Files: (the files you will change, or none), and end your turn.";

fn failed(error: sqlx::error::Error) -> AppError {
    AppError::new("code_phone_failed", error.to_string())
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn random_hex(bytes: usize) -> String {
    (0..bytes)
        .map(|_| format!("{:02x}", rand::random::<u8>()))
        .collect()
}

static APP: OnceLock<AppHandle> = OnceLock::new();

/// Makes this process the desk that hands phone turns to its runs: called
/// once by the app at launch, next to `approvals::desk::install`.
pub fn install(app: &AppHandle) {
    let _ = APP.set(app.clone());
}

// ---------------------------------------------------------------------------
// The hold
// ---------------------------------------------------------------------------

/// A run held by a phone instruction until its intent is confirmed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hold {
    /// The phone turn that put the run on hold.
    pub turn_id: String,
    /// Its short id, written in the turn handed to the run.
    pub short: String,
    /// The intent request, once the run stated it.
    pub intent: Option<String>,
    /// Past this, the hold stops the run's turn and lifts.
    pub until: chrono::DateTime<chrono::Utc>,
}

static HOLDS: LazyLock<Mutex<HashMap<String, Hold>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// The hold on `run_id`, if any.
#[must_use]
pub fn held(run_id: &str) -> Option<Hold> {
    lock(&HOLDS).get(run_id).cloned()
}

fn hold(run_id: &str, turn_id: &str, now: chrono::DateTime<chrono::Utc>) {
    lock(&HOLDS).insert(
        run_id.to_string(),
        Hold {
            turn_id: turn_id.to_string(),
            short: short_id(turn_id),
            intent: None,
            until: now + chrono::Duration::seconds(approvals::APPROVAL_WAIT_SECONDS),
        },
    );
}

/// Lifts the hold of `run_id` when it is still the one `matches` names.
fn lift_if(run_id: &str, matches: impl Fn(&Hold) -> bool) -> bool {
    let mut holds = lock(&HOLDS);
    if holds.get(run_id).is_some_and(matches) {
        holds.remove(run_id);
        return true;
    }
    false
}

/// Tests only: holds `run_id` as a phone instruction would.
#[cfg(test)]
pub(crate) fn hold_for_tests(run_id: &str, turn_id: &str) {
    hold(run_id, turn_id, chrono::Utc::now());
}

/// Tests only: lifts the hold of `run_id`.
#[cfg(test)]
pub(crate) fn lift_for_tests(run_id: &str) {
    lift_if(run_id, |_| true);
}

/// The service's answer to a call of a held run, before the mode and the
/// rules: the reads pass, everything else is refused. `None` for a run
/// without a hold.
#[must_use]
pub fn hold_gate(run_id: &str, tool: &str) -> Option<Value> {
    if held(run_id).is_none() || crate::code::surface::modes::reads_only(tool) {
        return None;
    }
    Some(json!({
        "tracked": true,
        "action": "deny",
        "rule_key": INTENT_RULE,
        "message": HOLD_MESSAGE,
    }))
}

// ---------------------------------------------------------------------------
// Judging a phone turn: the record the desk builds from its own facts
// ---------------------------------------------------------------------------

/// The record a phone turn is judged against, and its tool.
pub(crate) struct TurnPending {
    pub pending: Pending,
    pub tool: String,
}

/// Whether `decision` answers a phone turn, and if so the record it is
/// judged against, built here: the turn's row must be this phone turn's
/// (rule, tool, author), its run this desk's and still running, its text
/// one the desk would hand over, its expiry at most [`TURN_TTL_SECONDS`]
/// (and the clock margin) away. The hash is recomputed from the text; the
/// row's own hash is never read. `Ok(None)`: not a phone turn (another
/// path judges it); `Some(Err)`: a refusal.
pub(crate) async fn turn_pending(
    conn: &mut SqliteConnection,
    decision: &Decision,
    me: Option<&str>,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<Option<Result<TurnPending, Refusal>>, AppError> {
    let Some(row) =
        query("SELECT run_id, device_id, call_id, tool, summary, nonce, expires_at FROM code_approval_requests WHERE id=?1 AND rule=?2")
            .bind(&decision.request_id)
            .bind(TURN_RULE)
            .fetch_optional(&mut *conn)
            .await
            .map_err(failed)?
    else {
        return Ok(None);
    };
    let author: Option<String> = row.get("device_id");
    let run_id: String = row.get("run_id");
    let tool: String = row.get("tool");
    let text: String = row.get("summary");
    let call_id: String = row.get("call_id");
    // Another desk's run: not this one's to judge aloud.
    let ours = query(
        "SELECT 1 FROM code_runs r JOIN code_run_mirrors m ON m.run_id = r.id
         WHERE r.id=?1 AND m.device_id IS ?2 AND m.device_id IS NOT NULL AND m.status='running'",
    )
    .bind(&run_id)
    .bind(me)
    .fetch_optional(&mut *conn)
    .await
    .map_err(failed)?
    .is_some();
    if !ours {
        return Ok(Some(Err(Refusal::UnknownRequest)));
    }
    if author.as_deref() != Some(decision.device_id.as_str()) {
        return Ok(Some(Err(Refusal::KeyOfAnotherDevice)));
    }
    if !TURN_TOOLS.contains(&tool.as_str())
        || !turn_text_ok(&text)
        || (tool == STOP && text != STOP_TEXT)
    {
        return Ok(Some(Err(Refusal::ArgsMismatch)));
    }
    let Ok(expires) = chrono::DateTime::parse_from_rfc3339(&row.get::<String, _>("expires_at"))
    else {
        return Ok(Some(Err(Refusal::ExpiryMismatch)));
    };
    let expires = expires.with_timezone(&chrono::Utc);
    let latest = now
        + chrono::Duration::seconds(TURN_TTL_SECONDS)
        + chrono::Duration::minutes(crate::code::mirror::MAX_AHEAD_MINUTES);
    if expires > latest {
        return Ok(Some(Err(Refusal::ExpiryMismatch)));
    }
    Ok(Some(Ok(TurnPending {
        pending: Pending {
            id: decision.request_id.clone(),
            args_sha256: turn_hash(&tool, &run_id, &call_id, &text),
            run_id,
            call_id,
            nonce: row.get("nonce"),
            expires_at: expires,
            status: "open".into(),
        },
        tool,
    })))
}

/// Records a phone turn that held, closed at once: a conditional insert, so
/// a turn serves once (a second decision finds the record, or its nonce, and
/// is refused). Returns how many records were written (0 or 1).
pub(crate) async fn record_turn(
    conn: &mut SqliteConnection,
    turn: &TurnPending,
    choice: Choice,
    decision_id: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<u64, AppError> {
    let p = &turn.pending;
    let at = now.to_rfc3339();
    Ok(query(
        "INSERT OR IGNORE INTO code_approvals(id,run_id,session_id,call_id,tool,rule_key,args_sha256,nonce,opened_at,expires_at,status,outcome,answered_by,decision_id,closed_at)
         VALUES(?1,?2,'',?3,?4,?5,?6,?7,?8,?9,'closed',?10,'phone',?11,?8)",
    )
    .bind(&p.id)
    .bind(&p.run_id)
    .bind(&p.call_id)
    .bind(&turn.tool)
    .bind(TURN_RULE)
    .bind(&p.args_sha256)
    .bind(&p.nonce)
    .bind(&at)
    .bind(p.expires_at.to_rfc3339())
    .bind(choice.as_str())
    .bind(decision_id)
    .execute(&mut *conn)
    .await
    .map_err(failed)?
    .rows_affected())
}

// ---------------------------------------------------------------------------
// What an accepted decision does
// ---------------------------------------------------------------------------

/// What the desk does once a phone turn or an intent is accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Hand this text to the run, as the person's turn.
    Say {
        run_id: String,
        turn_id: String,
        text: String,
        shown: String,
    },
    /// Interrupt the run's turn.
    Stop { run_id: String },
}

/// The marker a turn from the phone carries in the run's conversation:
/// what the desk's chat shows, and what tells the intent's turn apart.
#[must_use]
pub fn marker(turn_id: &str) -> String {
    format!(
        "[{} · {}]",
        crate::tr!("From your phone"),
        short_id(turn_id)
    )
}

/// The turn handed to the run for an instruction from the phone.
#[must_use]
pub fn say_text(turn_id: &str, text: &str) -> String {
    format!(
        "{} {text}\n\n(Sub Rosa: this was sent from the person's phone. Before you change anything, read what you need, then reply with exactly two lines and end your turn:\nIntent: one sentence saying what you will do.\nFiles: the files you will change, separated by commas, or none.\nAnything that changes a file or runs a command is refused until the person confirms on the phone.)",
        marker(turn_id)
    )
}

/// The turn handed to the run once the person confirmed its intent.
#[must_use]
pub fn go_text(intent_id: &str) -> String {
    format!(
        "{} {}",
        marker(intent_id),
        "Confirmed on the phone. Go ahead with what you stated, and only that."
    )
}

/// What an accepted decision on `request_id` does: a phone turn holds its
/// run and is handed over, a stop stops it, a confirmed intent lifts the
/// hold and tells the run to go ahead, a refused one lifts it in silence.
/// An approval of C6.2 does nothing here (the plugin's wait hands it over).
pub async fn accepted(
    pool: &SqlitePool,
    request_id: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<Option<Action>, AppError> {
    let Some(row) =
        query("SELECT run_id, tool, rule_key, status, outcome FROM code_approvals WHERE id=?1")
            .bind(request_id)
            .fetch_optional(pool)
            .await
            .map_err(failed)?
    else {
        return Ok(None);
    };
    let run_id: String = row.get("run_id");
    let tool: String = row.get("tool");
    let rule: String = row.get("rule_key");
    let outcome: Option<String> = row.get("outcome");
    match (rule.as_str(), tool.as_str()) {
        (TURN_RULE, SAY) => {
            let text: String = query("SELECT summary FROM code_approval_requests WHERE id=?1")
                .bind(request_id)
                .fetch_one(pool)
                .await
                .map_err(failed)?
                .get("summary");
            hold(&run_id, request_id, now);
            Ok(Some(Action::Say {
                text: say_text(request_id, &text),
                shown: text,
                run_id,
                turn_id: request_id.to_string(),
            }))
        }
        (TURN_RULE, STOP) => {
            lift_if(&run_id, |_| true);
            Ok(Some(Action::Stop { run_id }))
        }
        (INTENT_RULE, INTENT_TOOL) => {
            let status: String = row.get("status");
            if status != "claimed" {
                return Ok(None);
            }
            let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.map_err(failed)?;
            query("UPDATE code_approvals SET status='closed', answered_by='phone', closed_at=?2 WHERE id=?1 AND status='claimed'")
                .bind(request_id)
                .bind(now.to_rfc3339())
                .execute(&mut *tx)
                .await
                .map_err(failed)?;
            query("UPDATE code_approval_requests SET status='answered', outcome=?2, updated_at=?3 WHERE id=?1")
                .bind(request_id)
                .bind(outcome.as_deref())
                .bind(now.to_rfc3339())
                .execute(&mut *tx)
                .await
                .map_err(failed)?;
            tx.commit().await.map_err(failed)?;
            crate::account::poke();
            // Only the intent of the hold that stands lifts it.
            let lifted = lift_if(&run_id, |h| h.intent.as_deref() == Some(request_id));
            if lifted && outcome.as_deref() == Some(Choice::Once.as_str()) {
                if let Err(error) = crate::code::mirror::set_phase(
                    pool,
                    &run_id,
                    crate::code::mirror::Phase::Working,
                )
                .await
                {
                    tracing::debug!(code = %error.code, "code phone: the mirror did not say working");
                }
                return Ok(Some(Action::Say {
                    text: go_text(request_id),
                    shown: crate::tr!("Confirmed."),
                    run_id,
                    turn_id: format!("{request_id}-go"),
                }));
            }
            // Corrected: the run waits on nothing any more, and does nothing.
            if lifted {
                if let Err(error) =
                    crate::code::mirror::set_phase(pool, &run_id, crate::code::mirror::Phase::Idle)
                        .await
                {
                    tracing::debug!(code = %error.code, "code phone: the mirror did not say idle");
                }
            }
            Ok(None)
        }
        _ => Ok(None),
    }
}

#[cfg(test)]
pub(crate) static PERFORMED: LazyLock<Mutex<Vec<Action>>> =
    LazyLock::new(|| Mutex::new(Vec::new()));

/// Does what [`accepted`] decided, on the app this process installed.
pub fn perform(action: Action) {
    #[cfg(test)]
    lock(&PERFORMED).push(action.clone());
    let Some(app) = APP.get() else {
        return;
    };
    match action {
        Action::Say {
            run_id,
            turn_id,
            text,
            shown,
        } => deliver(app, &run_id, &turn_id, text, shown),
        Action::Stop { run_id } => {
            let sessions = crate::code::service::sessions_of(&run_id);
            crate::code::guard::act::act(app, sessions, None, true);
        }
    }
}

// ---------------------------------------------------------------------------
// The intent
// ---------------------------------------------------------------------------

/// A turn of `run_id` ended with `reply`: when the run is held and the turn
/// is the held one (its user message carries the hold's short id), its
/// reply is the intent, published for the phone. Returns the request's id.
pub async fn turn_ended(
    pool: &SqlitePool,
    run_id: &str,
    session_id: &str,
    user_message: &str,
    reply: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<Option<String>, AppError> {
    let Some(hold) = held(run_id) else {
        return Ok(None);
    };
    if hold.intent.is_some() || !user_message.contains(&format!("· {}]", hold.short)) {
        return Ok(None);
    }
    let id = state_intent(pool, run_id, session_id, reply, now).await?;
    let mut holds = lock(&HOLDS);
    if let Some(current) = holds.get_mut(run_id).filter(|h| h.turn_id == hold.turn_id) {
        current.intent = Some(id.clone());
        current.until = now + chrono::Duration::seconds(approvals::APPROVAL_WAIT_SECONDS);
    }
    Ok(Some(id))
}

/// Publishes the intent `reply` states as a request the phone confirms or
/// refuses: `open` with its summary when [`parse_intent`] reads one the
/// phone may be shown, `desk_only` with none otherwise.
pub async fn state_intent(
    pool: &SqlitePool,
    run_id: &str,
    session_id: &str,
    reply: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<String, AppError> {
    let (device, _) = approvals::me(pool).await?;
    let summary = parse_intent(reply).map(|i| i.summary()).unwrap_or_default();
    let status = if summary.is_empty() {
        "desk_only"
    } else {
        "open"
    };
    let id = uuid::Uuid::new_v4().to_string();
    let call_id = format!("intent-{}", random_hex(16));
    let nonce = random_hex(16);
    let expires = now
        + chrono::Duration::seconds(
            approvals::APPROVAL_WAIT_SECONDS - approvals::EXPIRY_MARGIN_SECONDS,
        );
    let args = intent_hash(run_id, &call_id, &summary);
    let at = now.to_rfc3339();
    let mut tx = pool.begin().await.map_err(failed)?;
    query(
        "INSERT INTO code_approvals(id,run_id,session_id,call_id,tool,rule_key,args_sha256,nonce,opened_at,expires_at,status)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
    )
    .bind(&id)
    .bind(run_id)
    .bind(session_id)
    .bind(&call_id)
    .bind(INTENT_TOOL)
    .bind(INTENT_RULE)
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
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,NULL,?12,?12)",
    )
    .bind(&id)
    .bind(run_id)
    .bind(device.as_deref())
    .bind(&call_id)
    .bind(INTENT_TOOL)
    .bind(&summary)
    .bind(INTENT_RULE)
    .bind(&args)
    .bind(&nonce)
    .bind(expires.to_rfc3339())
    .bind(status)
    .bind(&at)
    .execute(&mut *tx)
    .await
    .map_err(failed)?;
    tx.commit().await.map_err(failed)?;
    if let Err(error) =
        crate::code::mirror::set_phase(pool, run_id, crate::code::mirror::Phase::Waiting).await
    {
        tracing::warn!(code = %error.code, "code phone: the mirror did not say waiting");
    }
    crate::account::poke();
    Ok(id)
}

/// Silence is a refusal: a hold past its time, or whose intent closed
/// without the phone (expired, gone), stops the run's turn and lifts.
/// Returns the stops to perform.
pub async fn sweep(pool: &SqlitePool, now: chrono::DateTime<chrono::Utc>) -> Vec<Action> {
    let holds: Vec<(String, Hold)> = lock(&HOLDS)
        .iter()
        .map(|(run, hold)| (run.clone(), hold.clone()))
        .collect();
    let mut stops = Vec::new();
    for (run_id, hold) in holds {
        // Only this desk's runs (its database holds their rows).
        let ours = query("SELECT 1 FROM code_runs WHERE id=?1")
            .bind(&run_id)
            .fetch_optional(pool)
            .await
            .is_ok_and(|row| row.is_some());
        if !ours {
            continue;
        }
        let intent_closed = match &hold.intent {
            Some(id) => query("SELECT 1 FROM code_approvals WHERE id=?1 AND status='closed' AND answered_by IS NOT 'phone'")
                .bind(id)
                .fetch_optional(pool)
                .await
                .map_or(true, |row| row.is_some()),
            None => false,
        };
        if (now >= hold.until || intent_closed) && lift_if(&run_id, |h| h.turn_id == hold.turn_id) {
            tracing::info!(run = %run_id, "code phone: a hold went unanswered; the run's turn is stopped");
            stops.push(Action::Stop { run_id });
        }
    }
    stops
}

// ---------------------------------------------------------------------------
// The hand-over
// ---------------------------------------------------------------------------

/// Turns announced to the window, and whether one side took each.
static TURNS: LazyLock<Mutex<HashMap<String, bool>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
const MAX_TURNS: usize = 256;

fn offer(turn_id: &str) {
    let mut turns = lock(&TURNS);
    if turns.len() >= MAX_TURNS {
        turns.retain(|_, taken| !*taken);
    }
    turns.insert(turn_id.to_string(), false);
}

/// Takes the turn `turn_id` for whoever asks first: the window or this
/// process. `false` for a turn already taken, or never offered.
#[must_use]
pub fn take(turn_id: &str) -> bool {
    match lock(&TURNS).get_mut(turn_id) {
        Some(taken) if !*taken => {
            *taken = true;
            true
        }
        _ => false,
    }
}

fn deliver(app: &AppHandle, run_id: &str, turn_id: &str, text: String, shown: String) {
    let sessions = crate::code::service::sessions_of(run_id);
    if sessions.is_empty() {
        tracing::warn!(run = %run_id, "code phone: the run has no live session; the turn was not handed over");
        return;
    }
    offer(turn_id);
    let _ = app.emit(
        TURN_EVENT,
        json!({
            "turnId": turn_id,
            "runId": run_id,
            "sessions": sessions,
            "text": text,
            "shown": shown,
        }),
    );
    let app = app.clone();
    let turn_id = turn_id.to_string();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(WINDOW_GRACE).await;
        if !take(&turn_id) {
            return;
        }
        if !submit(&app, &sessions, &text).await {
            tracing::warn!(
                "code phone: no runtime had the run's session; the turn was not handed over"
            );
        }
    });
}

/// Submits `text` as a turn of the first live session of `candidates` on
/// `gateway`. `false` when this gateway does not have it.
pub(crate) async fn submit_on(
    gateway: &mut impl crate::code::guard::act::Calls,
    candidates: &[String],
    text: &str,
) -> Result<bool, AppError> {
    let list = gateway.call("session.active_list", json!({})).await?;
    let Some(session) = crate::code::guard::act::runtime_session(&list, candidates) else {
        return Ok(false);
    };
    gateway
        .call(
            "prompt.submit",
            json!({ "session_id": session, "text": text }),
        )
        .await?;
    Ok(true)
}

async fn submit(app: &AppHandle, candidates: &[String], text: &str) -> bool {
    let bridge = app.state::<crate::hermes_bridge::HermesBridge>();
    let Ok(status) = crate::hermes_bridge::hermes_bridge_status(bridge).await else {
        return false;
    };
    for connection in status.connections {
        let path = format!("/api/ws?token={}", urlencoding::encode(&connection.token));
        let Ok(mut gateway) =
            crate::code::cli::gateway::Gateway::connect(connection.port, &path).await
        else {
            continue;
        };
        let done = submit_on(&mut gateway, candidates, text).await;
        let _ = tokio::time::timeout(Duration::from_secs(2), gateway.close()).await;
        if matches!(done, Ok(true)) {
            return true;
        }
    }
    false
}

/// The window takes a phone turn to submit it on its own connection; `true`
/// when it is the one that hands it over (desktop only: the phone hands
/// nothing to a run).
#[tauri::command]
pub fn code_phone_turn_claim(turn_id: String) -> bool {
    take(&turn_id)
}

#[cfg(test)]
#[path = "desk_tests.rs"]
mod tests;
