//! Writing the journal (ADR-0131, "What enters the journal").
//!
//! The journal is fed from the seams the run already has, never in their
//! place: the run's row (`runs::create`), its sandbox mark
//! (`runs::set_sandboxed`, a `sandbox` line), each step the timeline writes
//! (`write`, with a commitment of the git object of every file it names,
//! read from the step's shadow tree), the code events a CLI emitter writes
//! (`tool.call`, `approval`, `model.usage`, `error`, `invocation`,
//! `run.status`), and the decisions of the rules, the hooks and an engine's
//! permission requests (`permission`). Each line is appended under a lock of
//! its run, after the database's last line of that run; the triggers of 086
//! refuse any other order.
//!
//! Everything here is best effort for the run, but nothing is lost in
//! silence (second pass, M3): the queue is bounded, and a line that cannot
//! be queued or written (a full queue, a fallen task, an append refused) is
//! counted for its run, and the next checkpoint carries the count (`lost`),
//! which makes the journal "not verified" (incomplete).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use sqlx::query::query;
use sqlx::row::Row as _;
use sqlx_sqlite::SqlitePool;

use super::format::{self, b64, Line, GENESIS, RECEIPT_ABSENT};
use super::key::DeviceKey;
use crate::code::event::CodeEvent;
use crate::code::mirror as filters;
use crate::domain::types::AppError;

fn failed(error: impl std::fmt::Display) -> AppError {
    AppError::new("code_provenance_failed", error.to_string())
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

type RunLocks = Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>;
static LOCKS: std::sync::LazyLock<RunLocks> = std::sync::LazyLock::new(RunLocks::default);

fn run_lock(run_id: &str) -> Arc<tokio::sync::Mutex<()>> {
    LOCKS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .entry(run_id.to_string())
        .or_default()
        .clone()
}

async fn last_of(pool: &SqlitePool, run_id: &str) -> Result<Option<(u64, String)>, AppError> {
    let row =
        query("SELECT seq, hash FROM code_run_events WHERE run_id = ?1 ORDER BY seq DESC LIMIT 1")
            .bind(run_id)
            .fetch_optional(pool)
            .await
            .map_err(failed)?;
    Ok(row.map(|row| {
        let seq: i64 = row.get("seq");
        (
            u64::try_from(seq).unwrap_or(0),
            row.get::<String, _>("hash"),
        )
    }))
}

async fn insert(pool: &SqlitePool, line: &Line) -> Result<(), AppError> {
    let body = format::body_text(&line.body).map_err(|e| failed(e.0))?;
    query(
        "INSERT INTO code_run_events (run_id, seq, type, at, body, prev_hash, hash)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )
    .bind(&line.run)
    .bind(i64::try_from(line.seq).map_err(failed)?)
    .bind(&line.kind)
    .bind(&line.at)
    .bind(body)
    .bind(&line.prev)
    .bind(&line.hash)
    .execute(pool)
    .await
    .map_err(failed)?;
    Ok(())
}

/// Appends one line of `kind` to the journal of `run_id`. Another process
/// that appended meanwhile (the triggers refuse the stale link) is read
/// again, a few times.
pub async fn append(
    pool: &SqlitePool,
    run_id: &str,
    kind: &str,
    body: Value,
) -> Result<Line, AppError> {
    append_with(pool, run_id, |seq, prev| {
        format::line(run_id, seq, kind, &now(), body.clone(), prev).map_err(|e| failed(e.0))
    })
    .await
}

async fn append_with(
    pool: &SqlitePool,
    run_id: &str,
    make: impl Fn(u64, &str) -> Result<Line, AppError>,
) -> Result<Line, AppError> {
    let lock = run_lock(run_id);
    let _held = lock.lock().await;
    let mut last_error = None;
    for _ in 0..5 {
        let (seq, prev) = match last_of(pool, run_id).await? {
            Some((seq, hash)) => (seq + 1, hash),
            None => (1, GENESIS.to_string()),
        };
        let line = make(seq, &prev)?;
        match insert(pool, &line).await {
            Ok(()) => return Ok(line),
            Err(error) => {
                last_error = Some(error);
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        }
    }
    Err(last_error.unwrap_or_else(|| failed("the line was not written")))
}

/// Every line of `run_id`, in order, each rebuilt from its row and checked
/// against the hash the row holds: a row that does not rebuild to its hash
/// is an error, never a line.
pub async fn lines(pool: &SqlitePool, run_id: &str) -> Result<Vec<Line>, AppError> {
    let rows = query(
        "SELECT seq, type, at, body, prev_hash, hash FROM code_run_events
         WHERE run_id = ?1 ORDER BY seq ASC",
    )
    .bind(run_id)
    .fetch_all(pool)
    .await
    .map_err(failed)?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let seq: i64 = row.get("seq");
        let body: String = row.get("body");
        let body = super::canonical::parse(&body).map_err(|e| failed(e.0))?;
        let line = format::line(
            run_id,
            u64::try_from(seq).map_err(failed)?,
            &row.get::<String, _>("type"),
            &row.get::<String, _>("at"),
            body,
            &row.get::<String, _>("prev_hash"),
        )
        .map_err(|e| failed(e.0))?;
        if line.hash != row.get::<String, _>("hash") {
            return Err(failed(format!("line {seq} does not match its hash")));
        }
        out.push(line);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// The run's print key
// ---------------------------------------------------------------------------

/// The run's secret for keyed prints (ADR-0131, "Prints"): 32 random
/// bytes kept in `code_run_event_keys` on this device, never in a line or a
/// note. A print is `HMAC-SHA256(secret, domain || 0x00 || text)`: equal
/// texts of one run give equal prints, and a dictionary of commands or
/// names gives nothing without the secret. A verifier never recomputes one:
/// the chain covers each line as written.
#[derive(Clone)]
pub struct Keyer(zeroize::Zeroizing<[u8; 32]>);

impl Keyer {
    #[must_use]
    pub fn new(secret: [u8; 32]) -> Self {
        Self(zeroize::Zeroizing::new(secret))
    }

    /// The keyed print of `text` for `domain`.
    #[must_use]
    pub fn print(&self, domain: &str, text: &str) -> String {
        let mut message = Vec::with_capacity(domain.len() + 1 + text.len());
        message.extend_from_slice(domain.as_bytes());
        message.push(0);
        message.extend_from_slice(text.as_bytes());
        format::hmac_sha256_hex(self.0.as_slice(), &message)
    }

    /// The salt of the commitment of `path`'s object in step `step`
    /// (second pass, M6): `HMAC(secret, "object" 0x00 step 0x00 path)`, 64
    /// hex digits, one per step and file, so opening one state of a file
    /// opens no other.
    #[must_use]
    pub fn salt(&self, step: u32, path: &str) -> String {
        self.print("object", &format!("{step}\u{0}{path}"))
    }

    fn of(&self, domain: &str, text: Option<&str>) -> Value {
        text.map_or(Value::Null, |text| json!(self.print(domain, text)))
    }
}

/// The print key of `run_id`, made on first use (`INSERT OR IGNORE`, so
/// two processes agree on the first one written).
pub async fn keyer(pool: &SqlitePool, run_id: &str) -> Result<Keyer, AppError> {
    let made: [u8; 32] = rand::random();
    query("INSERT OR IGNORE INTO code_run_event_keys (run_id, secret) VALUES (?1, ?2)")
        .bind(run_id)
        .bind(made.as_slice())
        .execute(pool)
        .await
        .map_err(failed)?;
    let row = query("SELECT secret FROM code_run_event_keys WHERE run_id = ?1")
        .bind(run_id)
        .fetch_one(pool)
        .await
        .map_err(failed)?;
    let secret: Vec<u8> = row.get("secret");
    let secret: [u8; 32] = secret
        .as_slice()
        .try_into()
        .map_err(|_| failed("the run's print key is not one"))?;
    Ok(Keyer::new(secret))
}

// ---------------------------------------------------------------------------
// Bodies
// ---------------------------------------------------------------------------

fn word<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value)
        .ok()
        .filter(Value::is_string)
        .unwrap_or(Value::Null)
}

fn micro(usd: Option<f64>) -> Value {
    usd.filter(|usd| usd.is_finite() && *usd >= 0.0)
        .map(|usd| {
            #[allow(
                clippy::cast_possible_truncation,
                reason = "a run costs far below 2^53 micro-dollars"
            )]
            let micro = (usd * 1_000_000.0).round() as i64;
            json!(micro)
        })
        .unwrap_or(Value::Null)
}

/// A file a line names: its folder-relative path in clear when the
/// mirror's rule admits it (`safe_relative`: relative, inside the folder,
/// no secret in it), otherwise only its keyed print, so an absolute path,
/// one that leaves the folder or one that looks like a secret is never
/// written, in clear or as a bare SHA-256. Exactly one of the two is set.
fn named(path: &str, keyer: &Keyer) -> (Value, Value) {
    match filters::safe_relative(path) {
        Some(path) => (Value::String(path), Value::Null),
        None => (Value::Null, json!(keyer.print("path", path))),
    }
}

/// The model of the run, as the mirror may carry it.
fn model_word(model: &str) -> Value {
    filters::safe_model(model).map_or(Value::Null, Value::String)
}

/// The body of `run.started`, from the run's new row.
#[must_use]
pub fn start_body(engine: &str, mode: &str, model: Option<&str>, source: &str) -> Value {
    json!({
        "engine": filters::safe_model(engine).map_or(Value::Null, Value::String),
        "mode": filters::safe_model(mode).map_or(Value::Null, Value::String),
        "model": model.map_or(Value::Null, model_word),
        "source": filters::safe_model(source).map_or(Value::Null, Value::String),
        // What a TEE attests, and what it does not (ADR-0131): said once,
        // in the journal itself.
        "attestation": format::ATTESTATION,
    })
}

/// Whether the journal keeps a line for `event` (what [`body_of`] turns
/// into one): deltas, output and the timeline's own `step.recorded`
/// (which `write` lines carry with their objects) are left out.
#[must_use]
pub fn keeps(event: &CodeEvent) -> bool {
    matches!(
        event,
        CodeEvent::RunStarted { .. }
            | CodeEvent::RunFinished { .. }
            | CodeEvent::ToolCompleted { .. }
            | CodeEvent::ApprovalRequested { .. }
            | CodeEvent::ApprovalResolved { .. }
            | CodeEvent::Usage { .. }
            | CodeEvent::Error { .. }
    )
}

/// The body of a line for a code event of the CLI's emitter, or `None`
/// for an event the journal does not keep ([`keeps`]).
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn body_of(
    event: &CodeEvent,
    model: &mut Option<String>,
    keyer: &Keyer,
) -> Option<(&'static str, Value)> {
    match event {
        CodeEvent::RunStarted {
            engine,
            model: started,
            mode,
            resumed,
            sandboxed,
            ..
        } => {
            *model = Some(started.clone());
            Some((
                "invocation",
                json!({
                    "engine": word(engine),
                    "mode": word(mode),
                    "model": model_word(started),
                    "resumed": resumed,
                    "sandboxed": sandboxed,
                }),
            ))
        }
        CodeEvent::RunFinished {
            status,
            cost_usd,
            cost_incomplete,
            turns,
            ..
        } => Some((
            "run.status",
            json!({
                "status": word(status),
                "cost_micro_usd": micro(*cost_usd),
                "cost_incomplete": cost_incomplete,
                "turns": turns,
            }),
        )),
        CodeEvent::ToolCompleted {
            call_id,
            name,
            kind,
            ok,
            detail,
            ..
        } => {
            let (path, path_key) = detail
                .path
                .as_deref()
                .map_or((Value::Null, Value::Null), |p| named(p, keyer));
            Some((
                "tool.call",
                json!({
                    "call_key": keyer.of("call", Some(call_id)),
                    "tool": filters::safe_tool(name).map_or(Value::Null, Value::String),
                    "kind": word(kind),
                    "ok": ok,
                    "path": path,
                    "path_key": path_key,
                    "command_key": keyer.of("command", detail.command.as_deref()),
                    "query_key": keyer.of("query", detail.query.as_deref()),
                }),
            ))
        }
        CodeEvent::ApprovalRequested {
            request_id,
            kind,
            command,
            rule,
            ..
        } => Some((
            "approval",
            json!({
                "phase": "requested",
                "request_key": keyer.of("request", Some(request_id)),
                "kind": word(kind),
                "command_key": keyer.of("command", command.as_deref()),
                "rule_key": keyer.of("rule", rule.as_deref()),
                "decision": null,
                "by": null,
            }),
        )),
        CodeEvent::ApprovalResolved {
            request_id,
            decision,
            by,
        } => Some((
            "approval",
            json!({
                "phase": "resolved",
                "request_key": keyer.of("request", Some(request_id)),
                "kind": null,
                "command_key": null,
                "rule_key": null,
                "decision": word(decision),
                "by": word(by),
            }),
        )),
        CodeEvent::Usage {
            input_tokens,
            output_tokens,
            cached_tokens,
            cost_usd,
            estimated,
            ..
        } => Some((
            "model.usage",
            json!({
                "model": model.as_deref().map_or(Value::Null, model_word),
                "input_tokens": input_tokens,
                "output_tokens": output_tokens,
                "cached_tokens": cached_tokens,
                "cost_micro_usd": micro(*cost_usd),
                "estimated": estimated,
                // What the operator says of its route, as it says it: a
                // declaration, never a proof. Not captured on this path.
                "route_declared": null,
                "receipt": {"status": RECEIPT_ABSENT, "reason": format::RECEIPT_REASON},
            }),
        )),
        CodeEvent::Error {
            message,
            code,
            recoverable,
        } => Some((
            "error",
            json!({
                "code": code.as_deref().and_then(filters::safe_tool).map_or(Value::Null, Value::String),
                "message_key": keyer.of("message", Some(message)),
                "recoverable": recoverable,
            }),
        )),
        _ => None,
    }
}

/// One file entry of a `write` line of step `step`: its name (path in
/// clear or print), its state, and for a present file its mode and the
/// commitment of its object ([`format::object_key`]), never the object's
/// name itself.
#[must_use]
pub fn file_entry(
    path: &str,
    keyer: &Keyer,
    step: u32,
    state: &str,
    object: Option<&(String, String)>,
    uncertain: bool,
) -> Value {
    let (shown, path_key) = named(path, keyer);
    let (mode, object_key) = object.map_or((Value::Null, Value::Null), |(mode, oid)| {
        (
            json!(mode),
            json!(format::object_key(&keyer.salt(step, path), mode, oid)),
        )
    });
    json!({
        "path": shown,
        "path_key": path_key,
        "state": state,
        "mode": mode,
        "object_key": object_key,
        "uncertain": uncertain,
    })
}

/// One entry of a checkpoint's `before_run`: a file of the commit's diff
/// (its path, in the commit, so in clear) as the run's step 0 had it.
#[must_use]
pub fn before_entry(path: &str, then: Option<&(String, String)>) -> Value {
    let (mode, oid) = then.map_or((Value::Null, Value::Null), |(mode, oid)| {
        (json!(mode), json!(oid))
    });
    json!({
        "path": path,
        "state": if then.is_some() { "present" } else { "absent" },
        "mode": mode,
        "oid": oid,
    })
}

/// The body of a `write` line for `step`: each file it names with the
/// commitment of the git object it holds after the step (`present`), its
/// absence (`absent`), or `unknown` when the shadow tree could not be
/// read; the step's tree as a keyed print (a tree's name lists the objects
/// of every file, so a bare one would give a dictionary its contents).
#[must_use]
pub fn write_body(
    step: &crate::code::timeline::Step,
    objects: Option<&HashMap<String, (String, String)>>,
    keyer: &Keyer,
) -> Value {
    let files: Vec<Value> = step
        .files
        .iter()
        .map(|file| {
            let uncertain = step.uncertain.contains(file);
            match objects {
                None => file_entry(file, keyer, step.n, "unknown", None, uncertain),
                Some(objects) => match objects.get(file) {
                    Some(object) => {
                        file_entry(file, keyer, step.n, "present", Some(object), uncertain)
                    }
                    None => file_entry(file, keyer, step.n, "absent", None, uncertain),
                },
            }
        })
        .collect();
    json!({
        "step": step.n,
        "attribution": step.attribution.as_str(),
        "call_key": keyer.of("call", step.tool_call_id.as_deref()),
        "tool": step.tool_name.as_deref().and_then(filters::safe_tool).map_or(Value::Null, Value::String),
        "tree_key": keyer.print("tree", &step.tree),
        "files": files,
    })
}

/// Writes the `write` line of `step`: its files' objects read from the
/// step's shadow tree, off the async runtime.
async fn write_step(
    pool: &SqlitePool,
    run: &Arc<crate::code::timeline::RunTimeline>,
    step: &crate::code::timeline::Step,
    keyer: &Keyer,
) -> Result<(), AppError> {
    let objects = if step.files.is_empty() {
        Some(HashMap::new())
    } else {
        let timeline = run.clone();
        let tree = step.tree.clone();
        let files = step.files.clone();
        tokio::task::spawn_blocking(move || timeline.store().entries(&tree, &files))
            .await
            .ok()
            .and_then(Result::ok)
            .map(|found| {
                found
                    .into_iter()
                    .map(|(name, entry)| (name, (entry.mode, entry.sha)))
                    .collect::<HashMap<_, _>>()
            })
    };
    let body = write_body(step, objects.as_ref(), keyer);
    append(pool, &run.run_id, "write", body).await.map(|_| ())
}

/// Records `step` of `run`'s timeline, now (the app's persistence task, a
/// rewind): a line that cannot be written is counted lost.
pub async fn record_step(
    pool: &SqlitePool,
    run: &Arc<crate::code::timeline::RunTimeline>,
    step: &crate::code::timeline::Step,
) {
    let written = match keyer(pool, &run.run_id).await {
        Ok(keyer) => write_step(pool, run, step, &keyer).await,
        Err(error) => Err(error),
    };
    if let Err(error) = written {
        lost_durably(pool, &run.run_id, 1).await;
        tracing::warn!(code = %error.code, "a provenance line was not written");
    }
}

/// Records `step` through the run's queue when this process follows it
/// (the CLI: the step's object reads and its append leave the run's path,
/// second pass, B2), now otherwise.
pub async fn record_step_queued(
    pool: &SqlitePool,
    run: &Arc<crate::code::timeline::RunTimeline>,
    step: &crate::code::timeline::Step,
) {
    let entry = Entry::Step(run.clone(), Box::new(step.clone()));
    match enqueue(&run.run_id, entry, true).await {
        Queued::Yes => {}
        Queued::NotFollowed => record_step(pool, run, step).await,
    }
}

/// Appends `kind` for `run_id` now, best effort: a line that cannot be
/// written is counted lost (and logged).
pub async fn append_or_count(pool: &SqlitePool, run_id: &str, kind: &str, body: Value) {
    if let Err(error) = append(pool, run_id, kind, body).await {
        lost_durably(pool, run_id, 1).await;
        tracing::warn!(code = %error.code, kind, "a provenance line was not written");
    }
}

// ---------------------------------------------------------------------------
// Decisions
// ---------------------------------------------------------------------------

/// A decision about a call (second pass, M4): the code rules' answer
/// (C3.1, with the folder's trust of C3.2), the project hooks' answer
/// (C3.4), or the answer an engine's permission request got.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Decision {
    /// `rules`, `hooks` or `engine`.
    pub judge: &'static str,
    /// `allow`, `deny` or `ask`.
    pub action: &'static str,
    /// For an engine's request: `policy` when the run's standing policy
    /// answered what was asked, `classifier` when the call was refused or
    /// let through before any rule.
    pub by: Option<&'static str>,
    pub call_id: Option<String>,
    pub rule_key: Option<String>,
    pub tool: Option<String>,
    /// The folder's trust, when the rules said it.
    pub trusted: Option<bool>,
}

/// The body of a `permission` line.
#[must_use]
pub fn permission_body(decision: &Decision, keyer: &Keyer) -> Value {
    json!({
        "judge": decision.judge,
        "action": decision.action,
        "by": decision.by,
        "call_key": keyer.of("call", decision.call_id.as_deref()),
        "rule_key": keyer.of("rule", decision.rule_key.as_deref()),
        "tool": decision.tool.as_deref().and_then(filters::safe_tool).map_or(Value::Null, Value::String),
        "trusted": decision.trusted,
    })
}

/// How many decisions of a run not followed yet wait for it.
const PENDING_MAX: usize = 256;

/// Hands a decision about a call of `run_id` to its journal. A run this
/// process does not follow yet (the app registers a run with the service
/// a moment before its persistence task follows it) keeps it waiting, at
/// most [`PENDING_MAX`]; what waits counts as lost until the run is
/// followed, so a decision is never dropped in silence.
pub fn decided(run_id: &str, decision: Decision) {
    if let Queued::NotFollowed = try_enqueue(run_id, Entry::Decision(decision.clone())) {
        let mut pending = PENDING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let waiting = pending.entry(run_id.to_string()).or_default();
        if waiting.len() < PENDING_MAX {
            waiting.push(decision);
        } else {
            lost(run_id, 1);
        }
    }
}

// ---------------------------------------------------------------------------
// The CLI's emitter
// ---------------------------------------------------------------------------

/// How many entries a run's queue holds before one is counted lost.
pub const QUEUE: usize = 4096;

/// What a run's queue carries, in order.
pub enum Entry {
    Event(Box<CodeEvent>),
    Decision(Decision),
    Step(
        Arc<crate::code::timeline::RunTimeline>,
        Box<crate::code::timeline::Step>,
    ),
    /// Answered once every entry before it is written.
    Barrier(tokio::sync::oneshot::Sender<()>),
}

struct Followed {
    pool: SqlitePool,
    sink: tokio::sync::mpsc::Sender<Entry>,
    writer: tokio::task::JoinHandle<()>,
    /// Entries queued, and entries the writer finished with (written or
    /// counted lost): what a writer that fell left unwritten is the
    /// difference.
    queued: Arc<std::sync::atomic::AtomicU64>,
    handled: Arc<std::sync::atomic::AtomicU64>,
}

static FOLLOWED: std::sync::LazyLock<Mutex<HashMap<String, Followed>>> =
    std::sync::LazyLock::new(Mutex::default);
static LOST: std::sync::LazyLock<Mutex<HashMap<String, u64>>> =
    std::sync::LazyLock::new(Mutex::default);
static PENDING: std::sync::LazyLock<Mutex<HashMap<String, Vec<Decision>>>> =
    std::sync::LazyLock::new(Mutex::default);

/// Counts `n` lines of `run_id`'s journal this process could not write.
pub fn lost(run_id: &str, n: u64) {
    *LOST
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .entry(run_id.to_string())
        .or_default() += n;
}

/// How many lines of `run_id`'s journal this process lost so far: what its
/// next checkpoint carries.
#[must_use]
pub fn lost_of(run_id: &str) -> u64 {
    let waiting = PENDING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(run_id)
        .map_or(0, Vec::len);
    LOST.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(run_id)
        .copied()
        .unwrap_or(0)
        + waiting as u64
}

/// Follows `run_id`'s journal in this process: one task makes the bodies
/// of what is queued (code events, decisions, steps) with the run's print
/// key and appends them in order. Following the same run again keeps the
/// task it has. A task whose print key cannot be read counts every entry
/// it receives lost rather than ending.
pub async fn follow(pool: SqlitePool, run_id: String) {
    if FOLLOWED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .contains_key(&run_id)
    {
        return;
    }
    // This process follows the run from now: said in the database first,
    // where a process that seals the run later reads it (second pass, M3).
    // A mark that cannot be written is a loss of its own.
    let marked = query(
        "INSERT OR IGNORE INTO code_run_event_follows (run_id, follower, since) VALUES (?1, ?2, ?3)",
    )
    .bind(&run_id)
    .bind(process_mark())
    .bind(now())
    .execute(&pool)
    .await;
    if marked.is_err() {
        lost(&run_id, 1);
    }
    let mut followed = FOLLOWED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if followed.contains_key(&run_id) {
        return;
    }
    let (sink, mut queue) = tokio::sync::mpsc::channel::<Entry>(QUEUE);
    let id = run_id.clone();
    let handled = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let done = handled.clone();
    let task_pool = pool.clone();
    let writer = tokio::spawn(async move {
        let pool = task_pool;
        let keyer = match keyer(&pool, &id).await {
            Ok(keyer) => Some(keyer),
            Err(error) => {
                tracing::warn!(code = %error.code, "the run's provenance lines cannot be written: they are counted lost");
                None
            }
        };
        let mut model = None;
        while let Some(entry) = queue.recv().await {
            let written = match (entry, &keyer) {
                (Entry::Barrier(answer), _) => {
                    let _ = answer.send(());
                    Ok(())
                }
                (_, None) => Err(failed("no print key")),
                (Entry::Event(event), Some(keyer)) => match body_of(&event, &mut model, keyer) {
                    Some((kind, body)) => append(&pool, &id, kind, body).await.map(|_| ()),
                    None => Ok(()),
                },
                (Entry::Decision(decision), Some(keyer)) => {
                    append(&pool, &id, "permission", permission_body(&decision, keyer))
                        .await
                        .map(|_| ())
                }
                (Entry::Step(run, step), Some(keyer)) => {
                    write_step(&pool, &run, &step, keyer).await
                }
            };
            if let Err(error) = written {
                lost_durably(&pool, &id, 1).await;
                tracing::warn!(code = %error.code, "a provenance line was not written");
            }
            done.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    });
    // The decisions that waited for the run go first, in order.
    let waiting = PENDING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(&run_id)
        .unwrap_or_default();
    let queued = Arc::new(std::sync::atomic::AtomicU64::new(0));
    for decision in waiting {
        if sink.try_send(Entry::Decision(decision)).is_ok() {
            queued.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        } else {
            lost(&run_id, 1);
        }
    }
    followed.insert(
        run_id,
        Followed {
            pool,
            sink,
            writer,
            queued,
            handled,
        },
    );
}

enum Queued {
    Yes,
    NotFollowed,
}

/// Queues `entry` without waiting: a full or closed queue counts it lost.
fn try_enqueue(run_id: &str, entry: Entry) -> Queued {
    let followed = FOLLOWED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(run) = followed.get(run_id) else {
        return Queued::NotFollowed;
    };
    if run.sink.try_send(entry).is_ok() {
        run.queued.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    } else {
        lost(run_id, 1);
    }
    Queued::Yes
}

/// Queues `entry`, waiting for room when `wait` (a step: the run's own
/// pace, never a loss), else as [`try_enqueue`].
async fn enqueue(run_id: &str, entry: Entry, wait: bool) -> Queued {
    let found = FOLLOWED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(run_id)
        .map(|run| (run.sink.clone(), run.queued.clone()));
    let Some((sink, queued)) = found else {
        return Queued::NotFollowed;
    };
    let sent = if wait {
        sink.send(entry).await.is_ok()
    } else {
        sink.try_send(entry).is_ok()
    };
    if sent {
        queued.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    } else {
        lost(run_id, 1);
    }
    Queued::Yes
}

/// Hands a code event of `run_id` to the journal, if this process follows
/// that run and the journal keeps it. Never waits: a full queue counts the
/// line lost.
pub fn observe(run_id: &str, event: &CodeEvent) {
    if !keeps(event) {
        return;
    }
    let _ = try_enqueue(run_id, Entry::Event(Box::new(event.clone())));
}

/// Waits (at most `patience`) until every entry queued for `run_id` before
/// now is written: a checkpoint sealed next covers them.
pub async fn drained(run_id: &str, patience: std::time::Duration) {
    let (answer, answered) = tokio::sync::oneshot::channel();
    if let Queued::Yes = enqueue(run_id, Entry::Barrier(answer), true).await {
        let _ = tokio::time::timeout(patience, answered).await;
    }
}

/// Stops following `run_id` once every queued line is written. A writer
/// that fell (it panicked, or was stopped) leaves what it did not handle
/// counted lost.
pub async fn settle(run_id: &str) {
    let taken = FOLLOWED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(run_id);
    if let Some(Followed {
        pool,
        sink,
        writer,
        queued,
        handled,
    }) = taken
    {
        drop(sink);
        if writer.await.is_err() {
            let queued = queued.load(std::sync::atomic::Ordering::SeqCst);
            let handled = handled.load(std::sync::atomic::Ordering::SeqCst);
            lost(run_id, queued.saturating_sub(handled).max(1));
        }
        // What this process lost goes to the database, then its mark goes:
        // in that order, so no moment holds neither.
        let counted = LOST
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(run_id)
            .unwrap_or(0);
        if counted > 0 && !add_lost(&pool, run_id, counted).await {
            lost(run_id, counted);
            return;
        }
        let _ = query("DELETE FROM code_run_event_follows WHERE run_id = ?1 AND follower = ?2")
            .bind(run_id)
            .bind(process_mark())
            .execute(&pool)
            .await;
    }
}

/// This process's mark in `code_run_event_follows`: random, made once.
fn process_mark() -> &'static str {
    static MARK: std::sync::LazyLock<String> =
        std::sync::LazyLock::new(|| format::hex(&rand::random::<[u8; 16]>()));
    MARK.as_str()
}

/// Adds `n` to the run's losses in the database; `false` when it could not.
async fn add_lost(pool: &SqlitePool, run_id: &str, n: u64) -> bool {
    let Ok(n) = i64::try_from(n) else {
        return false;
    };
    query(
        "INSERT INTO code_run_event_losses (run_id, lost) VALUES (?1, ?2)
         ON CONFLICT(run_id) DO UPDATE SET lost = lost + excluded.lost",
    )
    .bind(run_id)
    .bind(n)
    .execute(pool)
    .await
    .is_ok()
}

/// Counts `n` lines of `run_id` lost, in the database (where any process
/// that seals the run reads them), or in this process when the database
/// cannot take it.
pub async fn lost_durably(pool: &SqlitePool, run_id: &str, n: u64) {
    if !add_lost(pool, run_id, n).await {
        lost(run_id, n);
    }
}

/// What a checkpoint sealed by the process `me` must say was lost: the
/// losses the database holds, those this process holds, and one for each
/// other process that follows the run and has not settled (it died, or it
/// still writes: its lines are not accounted for). A count that cannot be
/// read is one loss: never zero by default.
pub async fn lost_for_seal(pool: &SqlitePool, run_id: &str, me: &str) -> u64 {
    let stored = query("SELECT lost FROM code_run_event_losses WHERE run_id = ?1")
        .bind(run_id)
        .fetch_optional(pool)
        .await
        .map(|row| row.map_or(0, |row| row.get::<i64, _>("lost")));
    let others = query(
        "SELECT COUNT(*) AS n FROM code_run_event_follows WHERE run_id = ?1 AND follower != ?2",
    )
    .bind(run_id)
    .bind(me)
    .fetch_one(pool)
    .await
    .map(|row| row.get::<i64, _>("n"));
    let durable = match (stored, others) {
        (Ok(stored), Ok(others)) => {
            u64::try_from(stored).unwrap_or(1) + u64::try_from(others).unwrap_or(1)
        }
        _ => 1,
    };
    durable + lost_of(run_id)
}

/// Forgets what this process holds of `run_id` without settling it: a
/// process that died, for a test.
#[cfg(test)]
pub fn die_for_tests(run_id: &str) {
    if let Some(run) = FOLLOWED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(run_id)
    {
        run.writer.abort();
    }
    LOST.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(run_id);
    PENDING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(run_id);
}

/// Stops `run_id`'s writer where it stands, for a test of a fallen task.
#[cfg(test)]
pub fn abort_writer_for_tests(run_id: &str) {
    if let Some(run) = FOLLOWED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(run_id)
    {
        run.writer.abort();
    }
}

// ---------------------------------------------------------------------------
// Checkpoints
// ---------------------------------------------------------------------------

/// What a checkpoint closes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seal {
    /// `run_end` or `commit`.
    pub kind: &'static str,
    /// For a commit: the commit, the commit its diff is taken from, and the
    /// run's folder relative to the repository's top (`""` at the top).
    pub commit: Option<String>,
    pub base: Option<String>,
    pub prefix: Option<String>,
    /// For a commit: the files the diff changes whose state there is the
    /// one they had when the run started (a change made before it), as the
    /// device read them from step 0 ([`file_entry`]).
    pub before_run: Vec<Value>,
    /// For a commit: the openings of the journal's last state of each file
    /// the diff changes (see the checkpoint's `opened`).
    pub opened: Vec<Value>,
}

/// Appends a checkpoint signed by `key` over the run's last line. Refused
/// for a run with no line yet: there is nothing to sign.
pub async fn seal(
    pool: &SqlitePool,
    run_id: &str,
    key: &dyn DeviceKey,
    seal: &Seal,
) -> Result<Line, AppError> {
    seal_as(pool, run_id, key, seal, process_mark()).await
}

/// [`seal`] by the process `me` (a test plays another process with it).
pub async fn seal_as(
    pool: &SqlitePool,
    run_id: &str,
    key: &dyn DeviceKey,
    seal: &Seal,
    me: &str,
) -> Result<Line, AppError> {
    let public = key.public()?;
    // What was lost, read where every process wrote it (second pass, M3).
    let lost = lost_for_seal(pool, run_id, me).await;
    append_with(pool, run_id, |seq, prev| {
        if seq == 1 {
            return Err(AppError::new(
                "code_provenance_empty",
                "This run's journal has no line to sign yet.",
            ));
        }
        let mut body = json!({
            "alg": "ed25519",
            "kind": seal.kind,
            "signed_seq": seq - 1,
            "head": prev,
            "key": b64(&public),
            "commit": seal.commit,
            "base": seal.base,
            "prefix": seal.prefix,
            "before_run": seal.before_run,
            "opened": seal.opened,
            // What the run's journal lost, by any process: a count that
            // is not zero makes it incomplete (second pass, M3).
            "lost": lost,
            "signature": "",
        });
        let message = format::signed_message(run_id, seq, &body).map_err(|e| failed(e.0))?;
        let signature = key.sign(&message)?;
        body["signature"] = json!(b64(&signature));
        format::line(run_id, seq, "checkpoint", &now(), body, prev).map_err(|e| failed(e.0))
    })
    .await
}
