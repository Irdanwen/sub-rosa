//! The desk's side of a phone turn (lot C6.3, ADR-0130 addendum; pass 2).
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
//! 2. **Held from its hand-over until its intent is confirmed.** The hold
//!    ([`hold_gate`], asked by the service before the rules: every tool that
//!    changes anything is refused, the reads are not) begins when the turn
//!    is handed to a live session of the run, and falls if the hand-over
//!    fails; a turn with no live session to go to holds nothing and the
//!    phone is told it was not given (pass 2, M1). The reply of exactly that
//!    turn is its intent, published for the phone ([`state_intent`]) only
//!    when it says nothing but its `Intent:` and `Files:` lines (pass 2, É1);
//!    a confirmation hands the run back exactly the summary the phone showed
//!    and signed ([`go_text`]), a refusal lifts the hold in silence.
//! 3. **A stop ends a hold only once the turn is interrupted.** A stop names
//!    the instruction whose hold it ends; it is sent to the run's live
//!    session (`session.interrupt`), and only an interruption the runtime
//!    acknowledged lifts that hold; otherwise the hold stands and the phone
//!    is told (pass 2, É2). Silence past the hold's time asks for the same
//!    stop, again each minute until it is acknowledged.
//! 4. **Handed over as the person's turn.** The window, when it holds the
//!    run's chat, takes the turn first ([`code_phone_turn_claim`]), submits
//!    it on its own connection and says how it went
//!    ([`code_phone_turn_report`]); otherwise this process submits it through
//!    the app's gateway client after [`WINDOW_GRACE`]. Exactly one of them
//!    does. What became of each turn is published back as an outcome row.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::Duration;

use serde_json::{json, Value};
use sqlx::query::query;
use sqlx::row::Row as _;
use sqlx_sqlite::{SqliteConnection, SqlitePool};
use tauri::{AppHandle, Emitter as _, Manager as _};

use super::{
    answer, intent_hash, parse_answer_call, parse_intent, short_id, stop_target, turn_hash,
    turn_text_ok, Intent, ANSWER, INTENT_RULE, INTENT_TOOL, OUTCOMES, OUTCOME_RULE, SAY, STOP,
    TURN_RULE, TURN_TOOLS, TURN_TTL_SECONDS,
};
use crate::code::approvals::{self, Choice, Decision, Pending, Refusal};
use crate::code::guard::act::{runtime_session, Calls};
use crate::domain::types::AppError;

/// The event the window hears when a phone turn is to be handed to a run.
pub const TURN_EVENT: &str = "subrosa://code-phone-turn";
/// How long the window has to take a phone turn before this process hands
/// it to the run itself.
pub const WINDOW_GRACE: Duration = Duration::from_secs(3);
/// How long a stop the runtime did not acknowledge waits before the sweep
/// asks again.
pub const STOP_RETRY_SECONDS: i64 = 60;
/// How many stops the sweep asks of a hold before it stops asking.
pub const MAX_STOP_ATTEMPTS: u32 = 5;
/// What a tool meets while its run is held.
pub const HOLD_MESSAGE: &str = "This instruction came from the person's phone: nothing may change before they confirm your intent. Read what you need, then reply with only two lines, Intent: (one sentence) and Files: (the files you will change, or none), and end your turn.";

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

#[cfg(test)]
static TEST_SESSIONS: LazyLock<Mutex<HashMap<String, Vec<String>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Tests only: the live sessions `run_id` has, as the service would say.
#[cfg(test)]
pub(crate) fn sessions_for_tests(run_id: &str, sessions: &[&str]) {
    lock(&TEST_SESSIONS).insert(
        run_id.to_string(),
        sessions.iter().map(|s| (*s).to_string()).collect(),
    );
}

/// The live sessions `run_id` follows in this process.
fn sessions_for(run_id: &str) -> Vec<String> {
    #[cfg(test)]
    if let Some(sessions) = lock(&TEST_SESSIONS).get(run_id) {
        return sessions.clone();
    }
    crate::code::service::sessions_of(run_id)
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
    /// The summary that request shows and binds, as this desk published
    /// it: what a confirmation hands back to the run, word for word.
    pub intent_summary: Option<String>,
    /// Past this, the hold asks for its run's turn to be stopped.
    pub until: chrono::DateTime<chrono::Utc>,
    /// A stop asked by the sweep and not acknowledged yet: not asked again
    /// before this.
    pub stop_again_after: Option<chrono::DateTime<chrono::Utc>>,
    /// Stops the sweep asked and no runtime acknowledged.
    pub stop_attempts: u32,
    /// No runtime has the run's session any more, or [`MAX_STOP_ATTEMPTS`]
    /// went unacknowledged: nothing is asked again; the hold stays (its
    /// tools refused) as long as this process (pass 3 of C6.3, M1).
    pub stranded: bool,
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
            intent_summary: None,
            until: now + chrono::Duration::seconds(approvals::APPROVAL_WAIT_SECONDS),
            stop_again_after: None,
            stop_attempts: 0,
            stranded: false,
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
    // Another desk's run: not this one's to judge aloud. An answer to the
    // pilot is judged against the loop (below), not against a run still
    // running: a team waits for the person while its chat's run is over.
    let ours = query(
        "SELECT 1 FROM code_runs r JOIN code_run_mirrors m ON m.run_id = r.id
         WHERE r.id=?1 AND m.device_id IS ?2 AND m.device_id IS NOT NULL AND (m.status='running' OR ?3)",
    )
    .bind(&run_id)
    .bind(me)
    .bind(i64::from(tool == ANSWER))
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
        || (tool == STOP && stop_target(&text).is_none())
    {
        return Ok(Some(Err(Refusal::ArgsMismatch)));
    }
    // What the loop of this desk says the answer answers, from its own rows.
    if tool == ANSWER {
        let Some((card, question)) = parse_answer_call(&call_id) else {
            return Ok(Some(Err(Refusal::CallMismatch)));
        };
        if let Err(refusal) = answer::target(conn, &run_id, card, question).await? {
            return Ok(Some(Err(refusal)));
        }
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
    /// Hand this text to the run, as the person's turn; `holds` for an
    /// instruction (the hold begins at the hand-over), not for a go-ahead.
    Say {
        run_id: String,
        turn_id: String,
        text: String,
        shown: String,
        holds: bool,
    },
    /// Interrupt the run's turn; once acknowledged, end the hold of
    /// `target` (the instruction the stop names), and no other.
    Stop {
        run_id: String,
        turn_id: String,
        target: Option<String>,
    },
    /// Record the answer on the pilot's question and resume the loop that
    /// waits for it (lot C7.6, pass 2).
    Answer {
        run_id: String,
        turn_id: String,
        target: answer::Target,
        question: i64,
        text: String,
    },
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
        "{} {text}\n\n(Sub Rosa: this was sent from the person's phone. Before you change anything, read what you need, then reply with exactly two lines and nothing else, and end your turn:\nIntent: one sentence saying what you will do.\nFiles: the files you will change, separated by commas, or none.\nAnything that changes a file or runs a command is refused until the person confirms on the phone.)",
        marker(turn_id)
    )
}

/// The turn handed to the run once the person confirmed its intent: the
/// summary the phone showed and signed, word for word, never "what you
/// stated" (pass 2, É1).
#[must_use]
pub fn go_text(intent_id: &str, summary: &str) -> String {
    let mut lines = summary.lines();
    let sentence = lines.next().unwrap_or_default();
    let files: Vec<&str> = lines.collect();
    let files = if files.is_empty() {
        "none".to_string()
    } else {
        files.join(", ")
    };
    format!(
        "{} Confirmed on the phone. Proceed with exactly this, and nothing else:\nIntent: {sentence}\nFiles: {files}",
        marker(intent_id)
    )
}

/// What an accepted decision on `request_id` does: an instruction is
/// handed over (and held from then), a stop interrupts, a confirmed intent
/// hands back its summary, a refused one lifts the hold in silence. An
/// approval of C6.2 does nothing here (the plugin's wait hands it over).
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
    let summary = || async {
        query("SELECT summary FROM code_approval_requests WHERE id=?1")
            .bind(request_id)
            .fetch_one(pool)
            .await
            .map_err(failed)
            .map(|row| row.get::<String, _>("summary"))
    };
    match (rule.as_str(), tool.as_str()) {
        (TURN_RULE, SAY) => {
            let text = summary().await?;
            Ok(Some(Action::Say {
                text: say_text(request_id, &text),
                shown: text,
                run_id,
                turn_id: request_id.to_string(),
                holds: true,
            }))
        }
        (TURN_RULE, STOP) => {
            let text = summary().await?;
            Ok(Some(Action::Stop {
                run_id,
                turn_id: request_id.to_string(),
                target: stop_target(&text).flatten(),
            }))
        }
        (TURN_RULE, ANSWER) => {
            let text = summary().await?;
            let call_id: String = query("SELECT call_id FROM code_approval_requests WHERE id=?1")
                .bind(request_id)
                .fetch_one(pool)
                .await
                .map_err(failed)?
                .get("call_id");
            // Read again from the loop at the moment it acts: it may have
            // moved since the judgment.
            let target = match parse_answer_call(&call_id) {
                Some((card, question)) => {
                    let mut conn = pool.acquire().await.map_err(failed)?;
                    answer::target(&mut conn, &run_id, card, question)
                        .await?
                        .ok()
                        .map(|target| (target, question))
                }
                None => None,
            };
            let Some((target, question)) = target else {
                publish_outcome(pool, &run_id, request_id, "not_answered:closed").await;
                return Ok(None);
            };
            Ok(Some(Action::Answer {
                run_id,
                turn_id: request_id.to_string(),
                target,
                question,
                text,
            }))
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
            // Only the intent of the hold that stands lifts it, and what
            // goes back to the run is the summary this desk published.
            let shown = held(&run_id)
                .filter(|h| h.intent.as_deref() == Some(request_id))
                .and_then(|h| h.intent_summary);
            let lifted = lift_if(&run_id, |h| h.intent.as_deref() == Some(request_id));
            if lifted && outcome.as_deref() == Some(Choice::Once.as_str()) {
                if let Some(shown) = shown {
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
                        text: go_text(request_id, &shown),
                        shown: crate::tr!("Confirmed."),
                        run_id,
                        turn_id: format!("{request_id}-go"),
                        holds: false,
                    }));
                }
            }
            // Corrected (or nothing to go on): the run waits on nothing any
            // more, and does nothing.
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

/// What the desk tells the phone of an answer to the pilot it refused at its
/// FIRST judgment (lot C7.6, pass 2): a word of [`OUTCOMES`], so the phone
/// never shows a gesture as pending for ever. A replay of a gesture already
/// judged (it has its record) says nothing, so it can never overwrite what
/// became of the first one.
pub async fn note_refusal(pool: &SqlitePool, request_id: &str, refusal: Refusal) {
    if refusal == Refusal::UnknownRequest {
        return;
    }
    let Ok(Some(row)) =
        query("SELECT run_id FROM code_approval_requests WHERE id=?1 AND rule=?2 AND tool=?3")
            .bind(request_id)
            .bind(TURN_RULE)
            .bind(ANSWER)
            .fetch_optional(pool)
            .await
    else {
        return;
    };
    let run_id: String = row.get("run_id");
    publish_outcome(pool, &run_id, request_id, answer::refused_word(refusal)).await;
}

#[cfg(test)]
pub(crate) static PERFORMED: LazyLock<Mutex<Vec<Action>>> =
    LazyLock::new(|| Mutex::new(Vec::new()));

/// Publishes what became of the phone turn `turn_id`: a row of the desk's
/// (`OUTCOME_RULE`), answered, its summary one word of [`OUTCOMES`]. The
/// phone shows it beside the turn. Best effort: logged when it fails.
pub async fn publish_outcome(pool: &SqlitePool, run_id: &str, turn_id: &str, outcome: &str) {
    debug_assert!(OUTCOMES.contains(&outcome));
    let written = async {
        let (device, _) = approvals::me(pool).await?;
        let now = chrono::Utc::now();
        let call_id = format!("outcome-{turn_id}");
        // One row per turn (pass 3 of C6.3, M1): its id derives from the
        // turn, so a later outcome updates it in place, and the same outcome
        // again writes nothing and wakes nothing.
        let id = uuid::Uuid::new_v5(
            &uuid::Uuid::NAMESPACE_OID,
            format!("subrosa-phone-outcome:{turn_id}").as_bytes(),
        )
        .to_string();
        let same = query("SELECT 1 FROM code_approval_requests WHERE id=?1 AND summary=?2")
            .bind(&id)
            .bind(outcome)
            .fetch_optional(pool)
            .await
            .map_err(failed)?
            .is_some();
        if same {
            return Ok::<bool, AppError>(false);
        }
        query(
            "INSERT INTO code_approval_requests(id,run_id,device_id,call_id,tool,summary,rule,args_sha256,nonce,expires_at,status,outcome,created_at,updated_at)
             VALUES(?1,?2,?3,?4,?5,?6,?5,?7,?8,?9,'answered',NULL,?9,?9)
             ON CONFLICT(id) DO UPDATE SET summary=excluded.summary, args_sha256=excluded.args_sha256, updated_at=excluded.updated_at",
        )
        .bind(&id)
        .bind(run_id)
        .bind(device.as_deref())
        .bind(&call_id)
        .bind(OUTCOME_RULE)
        .bind(outcome)
        .bind(intent_hash(run_id, &call_id, outcome))
        .bind(random_hex(16))
        .bind(now.to_rfc3339())
        .execute(pool)
        .await
        .map_err(failed)?;
        Ok(true)
    }
    .await;
    match written {
        Ok(true) => crate::account::poke(),
        Ok(false) => {}
        Err(error) => {
            tracing::warn!(code = %error.code, "code phone: an outcome was not published");
        }
    }
}

/// What the phone is told of a turn the desk refused (L114): a word of
/// [`OUTCOMES`], or none for a refusal that says nothing. A decision about
/// another desk's run is not this desk's to refuse aloud (the settle pass
/// does not even ask), and a second decision on a turn already served
/// (`NotOpen`) leaves that turn's own outcome alone. A turn that reuses a
/// served turn's nonce (`NonceUsed`) is another turn, never served: the
/// phone is told it could not be checked.
#[must_use]
pub fn refusal_outcome(refusal: Refusal) -> Option<&'static str> {
    match refusal {
        Refusal::UnknownRequest | Refusal::NotOpen => None,
        Refusal::UnknownKey | Refusal::KeyNotAccepted | Refusal::KeyOfAnotherDevice => {
            Some("not_accepted:key")
        }
        Refusal::Expired => Some("not_accepted:expired"),
        Refusal::ExpiryMismatch => Some("not_accepted:clock"),
        Refusal::RunMismatch
        | Refusal::CallMismatch
        | Refusal::ArgsMismatch
        | Refusal::NonceMismatch
        | Refusal::NonceUsed
        | Refusal::ChoiceInvalid
        | Refusal::SignatureInvalid => Some("not_accepted:invalid"),
    }
}

/// Publishes that the desk refused the phone turn `turn_id`, once: a turn
/// that has an outcome keeps it (the desk never rewrites what it said of a
/// turn it served). The run is the turn row's own.
pub async fn publish_refusal(pool: &SqlitePool, turn_id: &str, refusal: Refusal) {
    let Some(outcome) = refusal_outcome(refusal) else {
        return;
    };
    let run: Result<Option<String>, _> =
        query("SELECT run_id FROM code_approval_requests WHERE id=?1 AND rule=?2")
            .bind(turn_id)
            .bind(TURN_RULE)
            .fetch_optional(pool)
            .await
            .map(|row| row.map(|row| row.get("run_id")));
    let Ok(Some(run_id)) = run else {
        return;
    };
    let said = query("SELECT 1 FROM code_approval_requests WHERE rule=?1 AND call_id=?2")
        .bind(OUTCOME_RULE)
        .bind(format!("outcome-{turn_id}"))
        .fetch_optional(pool)
        .await
        .map(|row| row.is_some());
    if matches!(said, Ok(false)) {
        publish_outcome(pool, &run_id, turn_id, outcome).await;
    }
}

/// Does what [`accepted`] (or [`sweep`]) decided. An instruction holds its
/// run only when it is handed to a live session; with none, nothing is
/// held and the phone is told it was not given. A stop goes to the run's
/// live session, and only an acknowledged interruption lifts its hold.
pub async fn perform(pool: &SqlitePool, action: Action) {
    #[cfg(test)]
    lock(&PERFORMED).push(action.clone());
    match action {
        Action::Answer {
            run_id,
            turn_id,
            target,
            question,
            text,
        } => {
            let pool = pool.clone();
            let work = async move {
                #[cfg(not(test))]
                if let Some(app) = APP.get() {
                    let fx =
                        crate::code::team::orchestrator::effects::AppEffects::priced(app.clone())
                            .await;
                    answer::give(&pool, &fx, &run_id, &turn_id, &target, question, &text).await;
                    crate::code::team::orchestrator::reader::announce(app, &target.mandate_id);
                }
                #[cfg(test)]
                {
                    let fx = crate::code::team::orchestrator::test_support::Script::default();
                    answer::give(&pool, &fx, &run_id, &turn_id, &target, question, &text).await;
                }
            };
            // Off the synchronisation's pass in the app (the loop may drive
            // a while); in a test, at once, so what it did can be read.
            #[cfg(not(test))]
            tauri::async_runtime::spawn(work);
            #[cfg(test)]
            work.await;
        }
        Action::Say {
            run_id,
            turn_id,
            text,
            shown,
            holds,
        } => {
            let sessions = sessions_for(&run_id);
            if sessions.is_empty() {
                tracing::warn!(run = %run_id, "code phone: the run has no live session; the turn was not handed over");
                publish_outcome(pool, &run_id, &turn_id, "not_delivered:no_session").await;
                return;
            }
            if holds {
                hold(&run_id, &turn_id, chrono::Utc::now());
            }
            // The person's words, from an instruction the phone signed and
            // the desk verified (pass 2, D1): what the judge reads as the
            // task. A confirmed intent's turn ("Confirmed.") is not a task.
            if holds {
                crate::code::auto::person_said(&run_id, &shown, &text);
            }
            if let Some(app) = APP.get() {
                deliver(app, pool, &run_id, &turn_id, text, shown, sessions, holds);
            }
        }
        Action::Stop {
            run_id,
            turn_id,
            target,
        } => {
            let pool = pool.clone();
            let work = async move {
                let gateways = stop_gateways(&run_id).await;
                let sessions = sessions_for(&run_id);
                stop_and_settle(
                    &pool,
                    &run_id,
                    &turn_id,
                    target.as_deref(),
                    &sessions,
                    gateways,
                )
                .await;
            };
            // Off the synchronisation's pass in the app (a gateway may be
            // slow); in a test, at once, so its outcome can be read.
            #[cfg(not(test))]
            tauri::async_runtime::spawn(work);
            #[cfg(test)]
            work.await;
        }
    }
}

/// A gateway a stop is sent through: the app's client, or a test's.
pub(crate) enum StopGateway {
    // A test sends its stops through `Test` only.
    #[cfg_attr(test, allow(dead_code))]
    App(crate::code::cli::gateway::Gateway),
    #[cfg(test)]
    Test(TestGateway),
}

impl Calls for StopGateway {
    fn call<'a>(
        &'a mut self,
        method: &'a str,
        params: Value,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, AppError>> + Send + 'a>>
    {
        match self {
            Self::App(gateway) => gateway.call(method, params),
            #[cfg(test)]
            Self::Test(gateway) => gateway.call(method, params),
        }
    }
}

/// Tests only: a runtime's gateway, with the run's session live on it or
/// not, recording what it was sent.
#[cfg(test)]
pub(crate) struct TestGateway {
    pub live: bool,
}

#[cfg(test)]
impl Calls for TestGateway {
    fn call<'a>(
        &'a mut self,
        method: &'a str,
        params: Value,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, AppError>> + Send + 'a>>
    {
        lock(&TEST_SENT).push((method.to_string(), params));
        let live = self.live;
        Box::pin(async move {
            Ok(if method == "session.active_list" {
                if live {
                    json!({"sessions": [{"id": "rt-1", "session_key": "sess", "status": "working"}]})
                } else {
                    json!({"sessions": []})
                }
            } else {
                json!({})
            })
        })
    }
}

/// Tests only: the gateway each run's stop goes through, and what was sent.
#[cfg(test)]
pub(crate) static TEST_GATEWAYS: LazyLock<Mutex<HashMap<String, bool>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
#[cfg(test)]
pub(crate) static TEST_SENT: LazyLock<Mutex<Vec<(String, Value)>>> =
    LazyLock::new(|| Mutex::new(Vec::new()));

/// The gateways a stop of `run_id` is sent through: the app's runtimes, or
/// in a test the one it set.
async fn stop_gateways(run_id: &str) -> Vec<StopGateway> {
    #[cfg(test)]
    {
        lock(&TEST_GATEWAYS)
            .get(run_id)
            .map(|live| vec![StopGateway::Test(TestGateway { live: *live })])
            .unwrap_or_default()
    }
    #[cfg(not(test))]
    {
        let _ = run_id;
        match APP.get() {
            Some(app) => gateways_of(app)
                .await
                .into_iter()
                .map(StopGateway::App)
                .collect(),
            None => Vec::new(),
        }
    }
}

/// Interrupts the first live session of `candidates` on `gateway`: `true`
/// once the runtime acknowledged `session.interrupt`.
pub(crate) async fn stop_on(
    gateway: &mut impl Calls,
    candidates: &[String],
) -> Result<bool, AppError> {
    let list = gateway.call("session.active_list", json!({})).await?;
    let Some(session) = runtime_session(&list, candidates) else {
        return Ok(false);
    };
    gateway
        .call("session.interrupt", json!({ "session_id": session }))
        .await?;
    Ok(true)
}

/// Sends the stop of `turn_id` to the run's live sessions, gateway after
/// gateway, until one acknowledges it; only then is the hold of `target`
/// lifted (if it is still the one standing). Anything else leaves the hold
/// in place, and the phone is told the run was not stopped. Returns whether
/// the turn was interrupted.
pub(crate) async fn stop_and_settle<G: Calls>(
    pool: &SqlitePool,
    run_id: &str,
    turn_id: &str,
    target: Option<&str>,
    sessions: &[String],
    gateways: Vec<G>,
) -> bool {
    let mut interrupted = false;
    // Every gateway answered, and none has the session: it is gone, and no
    // stop will ever be acknowledged (an error leaves the doubt).
    let mut answered = 0;
    let reached = gateways.len();
    for mut gateway in gateways {
        match stop_on(&mut gateway, sessions).await {
            Ok(true) => {
                interrupted = true;
                break;
            }
            Ok(false) => answered += 1,
            Err(_) => {}
        }
    }
    let lost = !interrupted && reached > 0 && answered == reached;
    if interrupted {
        if let Some(target) = target {
            lift_if(run_id, |h| h.turn_id == target);
        }
        publish_outcome(pool, run_id, turn_id, "stopped").await;
    } else {
        // The hold stands, its tools refused; once the session is gone or
        // the stops ran out, it is stranded: never asked again (pass 3, M1).
        let stranded = {
            let mut holds = lock(&HOLDS);
            match holds
                .get_mut(run_id)
                .filter(|h| target.is_some_and(|t| h.turn_id == t))
            {
                Some(h) => {
                    h.stranded = h.stranded || lost || h.stop_attempts >= MAX_STOP_ATTEMPTS;
                    h.stranded
                }
                None => lost,
            }
        };
        tracing::warn!(run = %run_id, lost, "code phone: the stop was not acknowledged; the hold stands");
        let outcome = if stranded {
            "not_stopped:session_lost"
        } else {
            "not_stopped"
        };
        publish_outcome(pool, run_id, turn_id, outcome).await;
    }
    interrupted
}

async fn gateways_of(app: &AppHandle) -> Vec<crate::code::cli::gateway::Gateway> {
    let bridge = app.state::<crate::hermes_bridge::HermesBridge>();
    let Ok(status) = crate::hermes_bridge::hermes_bridge_status(bridge).await else {
        return Vec::new();
    };
    let mut gateways = Vec::new();
    for connection in status.connections {
        let path = format!("/api/ws?token={}", urlencoding::encode(&connection.token));
        if let Ok(gateway) =
            crate::code::cli::gateway::Gateway::connect(connection.port, &path).await
        {
            gateways.push(gateway);
        }
    }
    gateways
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
    let intent = parse_intent(reply);
    let id = state_intent(pool, run_id, session_id, intent.as_ref(), now).await?;
    let mut holds = lock(&HOLDS);
    if let Some(current) = holds.get_mut(run_id).filter(|h| h.turn_id == hold.turn_id) {
        current.intent = Some(id.clone());
        current.intent_summary = intent.as_ref().map(Intent::summary);
        current.until = now + chrono::Duration::seconds(approvals::APPROVAL_WAIT_SECONDS);
    }
    Ok(Some(id))
}

/// Publishes `intent` as a request the phone confirms or refuses: `open`
/// with its summary, or `desk_only` with none when the reply said anything
/// else or could not be shown whole ([`parse_intent`]).
pub async fn state_intent(
    pool: &SqlitePool,
    run_id: &str,
    session_id: &str,
    intent: Option<&Intent>,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<String, AppError> {
    let (device, _) = approvals::me(pool).await?;
    let summary = intent.map(Intent::summary).unwrap_or_default();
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
/// without the phone (expired, gone), asks for its run's turn to be
/// stopped; the hold falls only once the stop is acknowledged
/// ([`stop_and_settle`]), and the stop is asked again each
/// [`STOP_RETRY_SECONDS`] until then. Returns the stops to perform.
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
        // A run that is not running has no turn to stop; its hold is NOT
        // lifted (a run interrupted can be resumed in this process, and its
        // tools must stay refused until the intent is confirmed): it lasts as
        // long as this process, which ends every runtime and session of the
        // run with it (security review of pass 3).
        let running = query("SELECT 1 FROM code_runs WHERE id=?1 AND status='running'")
            .bind(&run_id)
            .fetch_optional(pool)
            .await
            .map_or(true, |row| row.is_some());
        if !running {
            continue;
        }
        // Stranded: nothing is asked again (pass 3 of C6.3, M1).
        if hold.stranded {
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
        let due = (now >= hold.until || intent_closed)
            && hold.stop_again_after.is_none_or(|after| now >= after);
        if !due {
            continue;
        }
        let mut current = lock(&HOLDS);
        if let Some(h) = current
            .get_mut(&run_id)
            .filter(|h| h.turn_id == hold.turn_id)
        {
            h.stop_again_after = Some(now + chrono::Duration::seconds(STOP_RETRY_SECONDS));
            h.stop_attempts += 1;
            tracing::info!(run = %run_id, "code phone: a hold went unanswered; the run's turn is to be stopped");
            stops.push(Action::Stop {
                run_id: run_id.clone(),
                turn_id: hold.turn_id.clone(),
                target: Some(hold.turn_id.clone()),
            });
        }
    }
    stops
}

// ---------------------------------------------------------------------------
// The hand-over
// ---------------------------------------------------------------------------

/// A turn announced to the window: whether one side took it, its run, and
/// whether it holds.
#[derive(Clone, Debug)]
struct Offer {
    taken: bool,
    run_id: String,
    holds: bool,
}

/// Turns announced to the window.
static TURNS: LazyLock<Mutex<HashMap<String, Offer>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
const MAX_TURNS: usize = 256;

fn offer(turn_id: &str, run_id: &str, holds: bool) {
    let mut turns = lock(&TURNS);
    // Full: the turns nobody took yet go; one taken and not reported yet
    // keeps its report (pass 3 of C6.3, B2).
    if turns.len() >= MAX_TURNS {
        turns.retain(|_, offer| offer.taken);
    }
    turns.insert(
        turn_id.to_string(),
        Offer {
            taken: false,
            run_id: run_id.to_string(),
            holds,
        },
    );
}

/// Takes the turn `turn_id` for whoever asks first: the window or this
/// process. `false` for a turn already taken, or never offered.
#[must_use]
pub fn take(turn_id: &str) -> bool {
    match lock(&TURNS).get_mut(turn_id) {
        Some(offer) if !offer.taken => {
            offer.taken = true;
            true
        }
        _ => false,
    }
}

/// What the side that took `turn_id` says of its hand-over: given, or not
/// (the hold it began falls, and the phone is told). Once per turn.
pub async fn handed_over(pool: &SqlitePool, turn_id: &str, delivered: bool) {
    // Only the side that took the turn reports it, once.
    let offer = {
        let mut turns = lock(&TURNS);
        match turns.get(turn_id) {
            Some(offer) if offer.taken => turns.remove(turn_id),
            _ => None,
        }
    };
    let Some(offer) = offer else {
        return;
    };
    if delivered {
        publish_outcome(pool, &offer.run_id, turn_id, "delivered").await;
    } else {
        if offer.holds {
            lift_if(&offer.run_id, |h| h.turn_id == turn_id);
        }
        tracing::warn!(run = %offer.run_id, "code phone: the turn could not be handed over");
        publish_outcome(pool, &offer.run_id, turn_id, "not_delivered:failed").await;
    }
}

#[allow(clippy::too_many_arguments)]
fn deliver(
    app: &AppHandle,
    pool: &SqlitePool,
    run_id: &str,
    turn_id: &str,
    text: String,
    shown: String,
    sessions: Vec<String>,
    holds: bool,
) {
    offer(turn_id, run_id, holds);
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
    let pool = pool.clone();
    let turn_id = turn_id.to_string();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(WINDOW_GRACE).await;
        if !take(&turn_id) {
            return;
        }
        let delivered = submit(&app, &sessions, &text).await;
        handed_over(&pool, &turn_id, delivered).await;
    });
}

/// Submits `text` as a turn of the first live session of `candidates` on
/// `gateway`. `false` when this gateway does not have it.
pub(crate) async fn submit_on(
    gateway: &mut impl Calls,
    candidates: &[String],
    text: &str,
) -> Result<bool, AppError> {
    let list = gateway.call("session.active_list", json!({})).await?;
    let Some(session) = runtime_session(&list, candidates) else {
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
    for mut gateway in gateways_of(app).await {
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

/// The window says how its hand-over of a turn it took went.
#[tauri::command]
pub async fn code_phone_turn_report(turn_id: String, delivered: bool) -> Result<(), AppError> {
    let Some(pool) = approvals::desk::installed() else {
        return Ok(());
    };
    handed_over(&pool, &turn_id, delivered).await;
    Ok(())
}

#[cfg(test)]
#[path = "desk_tests.rs"]
mod tests;
