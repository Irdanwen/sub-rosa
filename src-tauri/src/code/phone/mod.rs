//! Speaking to a supervised run from the phone (lot C6.3, ADR-0130
//! addendum).
//!
//! A **phone turn** is what the person says or types on the phone for a run
//! that works on another device: an instruction (`phone_say`) or a stop
//! (`phone_stop`). It rides the tables of C6.2 and nothing else:
//!
//! - the phone writes the turn as a row of `code_approval_requests` it
//!   authors (`device_id` the phone's, `rule` = [`TURN_RULE`], the text in
//!   `summary`, a nonce it drew, an expiry [`TURN_TTL_SECONDS`] away), and
//!   signs it at once with its approval key through
//!   [`super::approvals::decide`], the same signature as an approval: the
//!   decision's `args_sha256` is [`turn_hash`] of the tool, the run, the call
//!   id and the exact text;
//! - the desk judges the decision in [`super::approvals::desk::settle`], with
//!   [`super::approvals::verify`], against a record it builds from its OWN
//!   facts (`desk::turn_pending`): the run must be this desk's, the hash is
//!   recomputed from the text it will hand to the run, the nonce must never
//!   have served, the expiry must be in the future and at most
//!   [`TURN_TTL_SECONDS`] away by its clock, the key accepted here. Anything
//!   else is refused and the text is never given to the run.
//!
//! Before the run acts on an instruction it states its **intent**: one
//! sentence and the files it will change. The desk publishes it as an
//! ordinary approval request (`tool` = [`INTENT_TOOL`]); the phone confirms
//! it (`once`) or refuses it (`deny`) with the C6.2 decision, and only a
//! confirmation lifts the **hold** under which every tool that changes
//! anything is refused (`desk::hold_gate`).

use serde::Serialize;
use sqlx::query::query;
use sqlx::row::Row as _;
use sqlx_sqlite::SqlitePool;

use super::approvals;
use crate::domain::types::AppError;

#[cfg(desktop)]
pub mod answer;
#[cfg(desktop)]
pub mod desk;
pub mod notice;

/// An instruction said or typed on the phone.
pub const SAY: &str = "phone_say";
/// A stop said or touched on the phone: the run's turn is interrupted.
pub const STOP: &str = "phone_stop";
/// An answer to the pilot's question of a team's task card, said or typed on
/// the phone (lot C7.6, pass 2). Its `call_id` names the question
/// (`answer:<card>:<question>`, [`answer_call_id`]), its text is the answer.
pub const ANSWER: &str = "phone_answer";
/// The tools of a phone turn: a closed list.
pub const TURN_TOOLS: &[&str] = &[SAY, STOP, ANSWER];
/// The rule a phone turn's row names, and only a phone turn's.
pub const TURN_RULE: &str = "phone";
/// The word a stop carries: nothing the person said is needed to stop. A
/// stop also names the instruction whose hold it ends (`stop <turn id>`):
/// a stop signed before an instruction never ends that instruction's hold
/// (pass 2 of C6.3, É2).
pub const STOP_TEXT: &str = "stop";
/// What the desk says back of a phone turn, as a row of its own (pass 2 of
/// C6.3): the rule and the tool of that row.
pub const OUTCOME_RULE: &str = "phone_outcome";
/// What became of a phone turn, a closed list the phone translates: given to
/// the run, not given (no live session of the run on that Mac, or the
/// hand-over failed), stopped, not stopped (the interruption was not
/// confirmed: the hold stands), not accepted (the desk refused it).
pub const OUTCOMES: &[&str] = &[
    "delivered",
    "not_delivered:no_session",
    "not_delivered:failed",
    "stopped",
    "not_stopped",
    "not_stopped:session_lost",
    // The desk refused the turn before it reached the run (L114): the
    // phone says why and what to do. The key was never accepted here, the
    // turn is too old, the two clocks disagree, or it could not be
    // checked (signature, text, run).
    "not_accepted:key",
    "not_accepted:expired",
    "not_accepted:clock",
    "not_accepted:invalid",
    // An answer to the pilot (lot C7.6, pass 2): kept and the team goes on,
    // or not kept because the question is no longer open, the gesture was
    // refused, or the desk could not record it.
    "answered",
    "not_answered:closed",
    "not_answered:refused",
    "not_answered:failed",
];
/// The engines a phone turn may be given to: the ones the app hands a turn
/// to through its runtime's gateway. A run of another engine is answered at
/// the desk (M1).
pub const TURN_ENGINES: &[&str] = &["hermes"];
/// How long a phone turn may wait for the desk: a turn signed now and held
/// back by the service is refused past this.
pub const TURN_TTL_SECONDS: i64 = 10 * 60;
/// The intent a run states before it acts on a phone turn, published as an
/// approval request.
pub const INTENT_TOOL: &str = "intent";
/// The rule an intent's request names.
pub const INTENT_RULE: &str = "phone_intent";
/// The longest sentence of an intent the phone is shown.
pub const MAX_INTENT_CHARS: usize = 300;
/// The most files an intent names; more are decided at the desk.
pub const MAX_INTENT_FILES: usize = 12;

const TURN_DOMAIN: &str = "subrosa-code-phone-turn-v1";
const INTENT_DOMAIN: &str = "subrosa-code-phone-intent-v1";

/// What a phone turn binds: its tool, the run, its call id and its exact
/// text. The desk recomputes it from the text it will hand to the run; a
/// text the service altered no longer matches what the phone signed.
#[must_use]
pub fn turn_hash(tool: &str, run_id: &str, call_id: &str, text: &str) -> String {
    approvals::framed_sha256(TURN_DOMAIN, &[tool, run_id, call_id, text])
}

/// The call id of the gesture that answers question `question` of the task
/// card at position `card` (the number the digest shows, from 1).
#[must_use]
pub fn answer_call_id(card: i64, question: i64) -> String {
    format!("answer:{card}:{question}")
}

/// The card and the question an answer's call id names, or `None` for any
/// other text: two plain decimal numbers, no sign, no leading zero, in the
/// ranges the digest carries (`mirror::team`).
#[must_use]
pub fn parse_answer_call(call_id: &str) -> Option<(i64, i64)> {
    let rest = call_id.strip_prefix("answer:")?;
    let (card, question) = rest.split_once(':')?;
    let plain = |text: &str| {
        !text.is_empty()
            && text.len() <= 5
            && !text.starts_with('0')
            && text.bytes().all(|b| b.is_ascii_digit())
    };
    if !plain(card) || !plain(question) {
        return None;
    }
    let (card, question) = (card.parse().ok()?, question.parse().ok()?);
    (crate::code::mirror::team::CARD_RANGE.contains(&card)
        && crate::code::mirror::team::QUESTION_RANGE.contains(&question))
    .then_some((card, question))
}

/// What an intent binds: the run, its call id and the summary the phone is
/// shown, every character of it.
#[must_use]
pub fn intent_hash(run_id: &str, call_id: &str, summary: &str) -> String {
    approvals::framed_sha256(INTENT_DOMAIN, &[run_id, call_id, summary])
}

/// The characters of prose a phone turn or an intent may carry: printable
/// ASCII and the line break, the letters of the Latin script with their
/// accents (Latin-1 Supplement and Latin Extended-A, letters only, without
/// the dotless i, the long s and the kra, which pass for ASCII letters), and
/// the quotation marks and the ellipsis a French or Spanish sentence uses.
/// Nothing of another script, no combining mark, no direction control: what
/// runs (a command, a file name) stays ASCII (`approvals::displayable`).
#[must_use]
pub fn prose_char(c: char) -> bool {
    approvals::displayable(c)
        || (('\u{c0}'..='\u{17e}').contains(&c)
            && c.is_alphabetic()
            && !matches!(c, '\u{131}' | '\u{138}'))
        || matches!(
            c,
            '\u{2019}'
                | '\u{2018}'
                | '\u{201c}'
                | '\u{201d}'
                | '\u{ab}'
                | '\u{bb}'
                | '\u{bf}'
                | '\u{a1}'
                | '\u{2026}'
        )
}

/// Whether `text` is prose the phone may send or be shown: `prose_char`
/// throughout, every rule of `approvals::phone_safe` (bounded, blanks in
/// view, nothing credential-shaped), and two of its own, since prose admits
/// characters `phone_safe` never weighs (security review of C6.3):
/// - a `/` opens a path unless the character before it is an ASCII letter
///   or digit, `.`, `_` or `-` (a closed list, the other way round: a path
///   behind « », ‘ ’, “ ”, ¿, ¡ or … is refused);
/// - nothing credential-shaped once the non-ASCII letters are taken out (an
///   accent cut into a token does not hide it).
#[must_use]
pub fn prose_safe(text: &str) -> bool {
    if !approvals::safe_with(text, prose_char) {
        return false;
    }
    let mut previous = ' ';
    for c in text.chars() {
        if c == '/' && !(previous.is_ascii_alphanumeric() || matches!(previous, '.' | '_' | '-')) {
            return false;
        }
        previous = c;
    }
    let folded: String = text.chars().filter(char::is_ascii).collect();
    !(folded.lines().any(crate::code::mirror::has_secret)
        || folded
            .split_whitespace()
            .any(crate::code::mirror::has_secret))
}

/// The rules whose requests carry prose: a phone turn's, an intent's.
#[must_use]
pub fn is_prose_rule(rule: &str) -> bool {
    rule == TURN_RULE || rule == INTENT_RULE
}

/// What a stop's text says it ends: `Some(None)` for a bare `stop` (the turn
/// under way, no hold), `Some(Some(id))` for `stop <turn id>`, `None` for
/// any other text.
#[must_use]
pub fn stop_target(text: &str) -> Option<Option<String>> {
    if text == STOP_TEXT {
        return Some(None);
    }
    let id = text.strip_prefix("stop ")?;
    (id.len() == 36 && uuid::Uuid::parse_str(id).is_ok()).then(|| Some(id.to_string()))
}

/// Prose as it is sent and bound: the spaces typography puts before a
/// colon (no-break, narrow, thin) and the typographic dashes written plain,
/// the ends trimmed. What is left either passes `prose_safe` or not.
#[must_use]
pub fn normalize_prose(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\u{a0}' | '\u{202f}' | '\u{2009}' => ' ',
            '\u{2013}' | '\u{2014}' => '-',
            other => other,
        })
        .collect::<String>()
        .trim()
        .to_string()
}

/// Whether `text` may be a phone turn's: prose the phone may show
/// ([`prose_safe`]), already normalized, and not blank. The desk checks it
/// again.
#[must_use]
pub fn turn_text_ok(text: &str) -> bool {
    !text.trim().is_empty() && text == normalize_prose(text) && prose_safe(text)
}

/// The short id the desk writes in the turn it hands to the run, so the
/// reply of exactly that turn is read as its intent.
#[must_use]
pub fn short_id(turn_id: &str) -> String {
    turn_id
        .chars()
        .filter(char::is_ascii_hexdigit)
        .take(8)
        .collect()
}

/// An intent as the phone is shown it: one sentence, then each file on its
/// own line. `None` when the reply says nothing the phone may be shown: the
/// intent is then decided at the desk (`desk_only`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Intent {
    pub sentence: String,
    pub files: Vec<String>,
}

impl Intent {
    /// The summary the request carries: the sentence, then the files, one
    /// per line. What the phone shows and what the hash binds.
    #[must_use]
    pub fn summary(&self) -> String {
        std::iter::once(self.sentence.as_str())
            .chain(self.files.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn unmark(text: &str) -> &str {
    text.trim()
        .trim_start_matches(['-', '*', '>', '#', ' '])
        .trim_matches(['*', '_', ' '])
}

fn label_of(line: &str) -> Option<(&'static str, &str)> {
    let line = unmark(line);
    let (head, rest) = line.split_once(':')?;
    let head = head.trim().trim_matches(['*', '_']).trim().to_lowercase();
    let label = match head.as_str() {
        "intent" | "intention" | "intención" | "intenção" | "intenzione" | "absicht" => "intent",
        "files" | "fichiers" | "archivos" | "arquivos" | "file" | "dateien" => "files",
        _ => return None,
    };
    Some((label, rest.trim().trim_matches(['*', '_']).trim()))
}

fn file_word(text: &str) -> Option<String> {
    let name = text
        .trim()
        .trim_matches(['`', '"', '\'', '*', ',', '.', ';']);
    if name.is_empty() {
        return None;
    }
    Some(name.to_string())
}

const NO_FILES: &[&str] = &[
    "none", "aucun", "aucune", "rien", "ninguno", "nenhum", "nessuno", "keine", "-",
];

/// The intent a reply states: its `Intent:` line, and the files of its
/// `Files:` line and of the list right under it. The reply must hold
/// nothing else (pass 2 of C6.3, É1): any other line, prose, an order, some
/// code, makes it `None`, so the intent is decided at the desk and the
/// phone never confirms less than the run said. `None` too when what it
/// says may not be shown whole: a sentence too long, a file that is not a
/// plain relative ASCII path, more than [`MAX_INTENT_FILES`] files,
/// anything [`prose_safe`] refuses.
#[must_use]
pub fn parse_intent(reply: &str) -> Option<Intent> {
    let reply = reply
        .lines()
        .map(normalize_prose)
        .collect::<Vec<_>>()
        .join("\n");
    let mut sentence: Option<String> = None;
    let mut files: Vec<String> = Vec::new();
    let mut files_seen = false;
    let mut in_files = false;
    for line in reply.lines() {
        if line.trim().is_empty() {
            in_files = false;
            continue;
        }
        match label_of(line) {
            Some(("intent", rest)) if sentence.is_none() && !rest.is_empty() => {
                in_files = false;
                sentence = Some(rest.to_string());
            }
            Some(("files", rest)) if !files_seen => {
                files_seen = true;
                in_files = true;
                if !NO_FILES.contains(&rest.to_lowercase().as_str()) {
                    files.extend(rest.split(',').filter_map(file_word));
                }
            }
            None if in_files && line.trim_start().starts_with(['-', '*']) => {
                files.extend(file_word(unmark(line)));
            }
            // Anything else: a second intent, a second list, a sentence.
            _ => return None,
        }
    }
    let sentence = sentence?.trim().to_string();
    if sentence.is_empty() || sentence.chars().count() > MAX_INTENT_CHARS {
        return None;
    }
    let mut seen = std::collections::BTreeSet::new();
    files.retain(|f| seen.insert(f.clone()));
    if files.len() > MAX_INTENT_FILES {
        return None;
    }
    // A file is what runs: plain relative ASCII, or the intent stays at
    // the desk.
    let files: Option<Vec<String>> = files
        .iter()
        .map(|f| crate::code::mirror::safe_relative(f).filter(|f| f.is_ascii()))
        .collect();
    let intent = Intent {
        sentence,
        files: files?,
    };
    prose_safe(&intent.summary()).then_some(intent)
}

/// A phone turn this device sent, as its run's screen lists it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneTurn {
    pub id: String,
    pub run_id: String,
    pub kind: String,
    pub text: String,
    pub created_at: String,
    /// What the desk said became of it ([`OUTCOMES`]), once it said: only
    /// a row written by the device the run's mirror names (pass 3 of C6.3,
    /// M2); a row of any other device is ignored.
    pub outcome: Option<String>,
}

fn failed(error: sqlx::error::Error) -> AppError {
    AppError::new("code_phone_failed", error.to_string())
}

fn random_hex(bytes: usize) -> String {
    (0..bytes)
        .map(|_| format!("{:02x}", rand::random::<u8>()))
        .collect()
}

/// Signs and writes a phone turn for `run_id`: an instruction (`SAY`, its
/// text) or a stop (`STOP`). The run must be another device's, known here
/// by its mirror and still running; the text a phone may show. The turn's
/// row and its signed decision leave with the pass `wake` starts at once. A
/// turn whose signature fails (Face ID refused) is removed, never sent
/// unsigned.
pub async fn send(
    pool: &SqlitePool,
    run_id: &str,
    tool: &str,
    text: &str,
    signer: std::sync::Arc<dyn approvals::device_key::Signer>,
    now: chrono::DateTime<chrono::Utc>,
    wake: impl Fn(),
) -> Result<String, AppError> {
    if ![SAY, STOP].contains(&tool) {
        return Err(AppError::new(
            "code_phone_kind_invalid",
            "A phone turn is an instruction or a stop.",
        ));
    }
    let text = if tool == STOP {
        // The stop names the newest instruction this phone sent the run:
        // the hold it may end, and no later one.
        match list_turns(pool, run_id)
            .await?
            .iter()
            .find(|t| t.kind == SAY)
        {
            Some(turn) => format!("{STOP_TEXT} {}", turn.id),
            None => STOP_TEXT.to_string(),
        }
    } else {
        normalize_prose(text)
    };
    let text = text.as_str();
    if !turn_text_ok(text) {
        return Err(AppError::new(
            "code_phone_text_invalid",
            "Say it in a few lines, without a full path or a secret.",
        ));
    }
    let (Some(me), Some(_)) = approvals::me(pool).await? else {
        return Err(AppError::new(
            "account_not_connected",
            "Connect your account to answer from this device.",
        ));
    };
    let mirror = query("SELECT device_id, status, engine FROM code_run_mirrors WHERE run_id=?1")
        .bind(run_id)
        .fetch_optional(pool)
        .await
        .map_err(failed)?;
    let runs_elsewhere = mirror.as_ref().is_some_and(|row| {
        row.get::<Option<String>, _>("device_id")
            .is_some_and(|device| device != me)
            && row.get::<String, _>("status") == "running"
    });
    if !runs_elsewhere {
        return Err(AppError::new(
            "code_phone_run_not_running",
            "This run is not running on another device.",
        ));
    }
    let engine: String = mirror
        .as_ref()
        .map(|row| row.get("engine"))
        .unwrap_or_default();
    if !TURN_ENGINES.contains(&engine.as_str()) {
        return Err(AppError::new(
            "code_phone_engine_unsupported",
            "This run's engine takes instructions only on your Mac.",
        ));
    }
    let id = uuid::Uuid::new_v4().to_string();
    let call_id = format!("phone-{}", random_hex(16));
    let expires = now + chrono::Duration::seconds(TURN_TTL_SECONDS);
    query(
        "INSERT INTO code_approval_requests(id,run_id,device_id,call_id,tool,summary,rule,args_sha256,nonce,expires_at,status,outcome,created_at,updated_at)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,'open',NULL,?11,?11)",
    )
    .bind(&id)
    .bind(run_id)
    .bind(&me)
    .bind(&call_id)
    .bind(tool)
    .bind(text)
    .bind(TURN_RULE)
    .bind(turn_hash(tool, run_id, &call_id, text))
    .bind(random_hex(16))
    .bind(expires.to_rfc3339())
    .bind(now.to_rfc3339())
    .execute(pool)
    .await
    .map_err(failed)?;
    match approvals::decide(pool, &id, "once", signer, now, wake).await {
        Ok(_) => Ok(id),
        Err(error) => {
            // Never left to leave unsigned: it would be refused, and its
            // text would travel for nothing.
            let _ = query("DELETE FROM code_approval_requests WHERE id=?1")
                .bind(&id)
                .execute(pool)
                .await;
            Err(error)
        }
    }
}

/// Signs and writes the answer to the pilot's open question of a team that
/// works on another device (lot C7.6, pass 2): the same row and the same
/// signature as a phone turn, its `call_id` naming the question
/// ([`answer_call_id`]). The phone sends it only for the question its
/// mirror's digest shows open, and the desk judges it against its own loop
/// (`answer::target`), so a stale or invented question is refused there too.
pub async fn send_answer(
    pool: &SqlitePool,
    run_id: &str,
    card: i64,
    question: i64,
    text: &str,
    signer: std::sync::Arc<dyn approvals::device_key::Signer>,
    now: chrono::DateTime<chrono::Utc>,
    wake: impl Fn(),
) -> Result<String, AppError> {
    let text = normalize_prose(text);
    if !turn_text_ok(&text) {
        return Err(AppError::new(
            "code_phone_text_invalid",
            "Say it in a few lines, without a full path or a secret.",
        ));
    }
    let (Some(me), Some(_)) = approvals::me(pool).await? else {
        return Err(AppError::new(
            "account_not_connected",
            "Connect your account to answer from this device.",
        ));
    };
    let mirror = query("SELECT device_id, team FROM code_run_mirrors WHERE run_id=?1")
        .bind(run_id)
        .fetch_optional(pool)
        .await
        .map_err(failed)?;
    let elsewhere = mirror.as_ref().is_some_and(|row| {
        row.get::<Option<String>, _>("device_id")
            .is_some_and(|device| device != me)
    });
    let team: Option<serde_json::Value> = mirror
        .as_ref()
        .and_then(|row| row.get::<Option<String>, _>("team"))
        .and_then(|text| serde_json::from_str(&text).ok());
    let open = team.as_ref().is_some_and(|team| {
        team["waiting"] == "answer" && team["ask"]["n"] == card && team["ask"]["q"] == question
    });
    if !elsewhere || !open {
        return Err(AppError::new(
            "code_phone_question_closed",
            "The pilot is not waiting for this answer any more.",
        ));
    }
    let id = uuid::Uuid::new_v4().to_string();
    let call_id = answer_call_id(card, question);
    let expires = now + chrono::Duration::seconds(TURN_TTL_SECONDS);
    query(
        "INSERT INTO code_approval_requests(id,run_id,device_id,call_id,tool,summary,rule,args_sha256,nonce,expires_at,status,outcome,created_at,updated_at)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,'open',NULL,?11,?11)",
    )
    .bind(&id)
    .bind(run_id)
    .bind(&me)
    .bind(&call_id)
    .bind(ANSWER)
    .bind(&text)
    .bind(TURN_RULE)
    .bind(turn_hash(ANSWER, run_id, &call_id, &text))
    .bind(random_hex(16))
    .bind(expires.to_rfc3339())
    .bind(now.to_rfc3339())
    .execute(pool)
    .await
    .map_err(failed)?;
    match approvals::decide(pool, &id, "once", signer, now, wake).await {
        Ok(_) => Ok(id),
        Err(error) => {
            let _ = query("DELETE FROM code_approval_requests WHERE id=?1")
                .bind(&id)
                .execute(pool)
                .await;
            Err(error)
        }
    }
}

/// The phone turns this device sent for `run_id`, the newest first, at
/// most 50: what the run's screen shows as sent from here.
pub async fn list_turns(pool: &SqlitePool, run_id: &str) -> Result<Vec<PhoneTurn>, AppError> {
    let (me, _) = approvals::me(pool).await?;
    let rows = query(
        "SELECT r.id, r.run_id, r.tool, r.summary, r.created_at,
                (SELECT o.summary FROM code_approval_requests o
                  WHERE o.rule=?6 AND o.run_id=r.run_id AND o.call_id='outcome-' || r.id
                    AND o.device_id IS NOT NULL
                    AND o.device_id = (SELECT m.device_id FROM code_run_mirrors m WHERE m.run_id = r.run_id)
                  ORDER BY o.updated_at DESC, o.id LIMIT 1) AS outcome
         FROM code_approval_requests r
         WHERE r.run_id=?1 AND r.device_id IS ?2 AND r.rule=?3 AND r.tool IN (?4, ?5, ?7)
         ORDER BY r.created_at DESC, r.id LIMIT 50",
    )
    .bind(run_id)
    .bind(me.as_deref())
    .bind(TURN_RULE)
    .bind(SAY)
    .bind(STOP)
    .bind(OUTCOME_RULE)
    .bind(ANSWER)
    .fetch_all(pool)
    .await
    .map_err(failed)?;
    Ok(rows
        .iter()
        .filter_map(|row| {
            Some(PhoneTurn {
                id: row.try_get("id").ok()?,
                run_id: row.try_get("run_id").ok()?,
                kind: row.try_get("tool").ok()?,
                text: row.try_get("summary").ok()?,
                created_at: row.try_get("created_at").ok()?,
                outcome: row
                    .try_get::<Option<String>, _>("outcome")
                    .ok()?
                    .filter(|o| OUTCOMES.contains(&o.as_str())),
            })
        })
        .collect())
}

async fn pool_of(app: &tauri::AppHandle) -> Result<SqlitePool, AppError> {
    Ok(crate::commands::repositories(app).await?.pool.clone())
}

/// Sends a phone turn to a run that works on another device: an
/// instruction (`kind` = `say`, its text) or a stop (`stop`), signed by this
/// device's approval key (Face ID on a phone), sent with a pass started at
/// once.
#[tauri::command]
pub async fn code_phone_send(
    app: tauri::AppHandle,
    run_id: String,
    kind: String,
    text: String,
    card: Option<i64>,
    question: Option<i64>,
) -> Result<String, AppError> {
    if kind == "answer" {
        let (Some(card), Some(question)) = (card, question) else {
            return Err(AppError::new(
                "code_phone_kind_invalid",
                "An answer names its question.",
            ));
        };
        return send_answer(
            &pool_of(&app).await?,
            &run_id,
            card,
            question,
            &text,
            std::sync::Arc::new(approvals::device_key::Platform),
            chrono::Utc::now(),
            crate::account::poke,
        )
        .await;
    }
    let tool = match kind.as_str() {
        "say" => SAY,
        "stop" => STOP,
        _ => "",
    };
    send(
        &pool_of(&app).await?,
        &run_id,
        tool,
        &text,
        std::sync::Arc::new(approvals::device_key::Platform),
        chrono::Utc::now(),
        crate::account::poke,
    )
    .await
}

/// The phone turns this device sent for a run. Read again on
/// `subrosa://sync-updated`, never on a clock.
#[tauri::command]
pub async fn code_phone_turns_list(
    app: tauri::AppHandle,
    run_id: String,
) -> Result<Vec<PhoneTurn>, AppError> {
    list_turns(&pool_of(&app).await?, &run_id).await
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
