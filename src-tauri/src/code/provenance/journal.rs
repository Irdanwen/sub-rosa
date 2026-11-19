//! Writing the journal (ADR-0131, "What enters the journal").
//!
//! The journal is fed from the seams the run already has, never in their
//! place: the run's row (`runs::create`), each step the timeline writes
//! (`write`, with the git object of every file it names, read from the
//! step's shadow tree), and, for a run of the code CLI, the code events its
//! emitter writes (`tool.call`, `approval`, `model.usage`, `error`,
//! `invocation`, `run.status`). Each line is appended under a lock of its
//! run, after the database's last line of that run; the triggers of 086
//! refuse any other order. Everything here is best effort for the run: a
//! line that cannot be written is logged and the run goes on, and the
//! journal's next checkpoint then signs a chain with that gap's absence
//! visible only as missing facts, which the diff check turns into a
//! refusal when they mattered.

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
pub fn run_started(engine: &str, mode: &str, model: Option<&str>, source: &str) -> Value {
    json!({
        "engine": filters::safe_model(engine).map_or(Value::Null, Value::String),
        "mode": filters::safe_model(mode).map_or(Value::Null, Value::String),
        "model": model.map_or(Value::Null, model_word),
        "source": filters::safe_model(source).map_or(Value::Null, Value::String),
        // What a TEE attests, and what it does not (ADR-0131): said once,
        // in the journal itself.
        "attestation": "inference only, by the operator; this device's signature covers the rest",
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
                "receipt": {"status": RECEIPT_ABSENT, "reason": "the operator provides no attestation receipt per completion"},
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

/// One file entry of a `write` line or of a checkpoint's `before_run`.
#[must_use]
pub fn file_entry(
    path: &str,
    keyer: &Keyer,
    state: &str,
    object: Option<&(String, String)>,
    uncertain: bool,
) -> Value {
    let (path, path_key) = named(path, keyer);
    let (mode, oid) = object.map_or((Value::Null, Value::Null), |(mode, oid)| {
        (json!(mode), json!(oid))
    });
    json!({
        "path": path,
        "path_key": path_key,
        "state": state,
        "mode": mode,
        "oid": oid,
        "uncertain": uncertain,
    })
}

/// The body of a `write` line for `step`: each file it names with the git
/// object it holds after the step (`present`), its absence (`absent`), or
/// `unknown` when the shadow tree could not be read.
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
                None => file_entry(file, keyer, "unknown", None, uncertain),
                Some(objects) => match objects.get(file) {
                    Some(object) => file_entry(file, keyer, "present", Some(object), uncertain),
                    None => file_entry(file, keyer, "absent", None, uncertain),
                },
            }
        })
        .collect();
    json!({
        "step": step.n,
        "attribution": step.attribution.as_str(),
        "call_key": keyer.of("call", step.tool_call_id.as_deref()),
        "tool": step.tool_name.as_deref().and_then(filters::safe_tool).map_or(Value::Null, Value::String),
        "tree": step.tree,
        "files": files,
    })
}

/// Records `step` of `run`'s timeline: its files' objects are read from
/// the step's shadow tree, off the async runtime.
pub async fn record_step(
    pool: &SqlitePool,
    run: &Arc<crate::code::timeline::RunTimeline>,
    step: &crate::code::timeline::Step,
) {
    let keyer = match keyer(pool, &run.run_id).await {
        Ok(keyer) => keyer,
        Err(error) => {
            tracing::warn!(code = %error.code, "a provenance line was not written");
            return;
        }
    };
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
    let body = write_body(step, objects.as_ref(), &keyer);
    if let Err(error) = append(pool, &run.run_id, "write", body).await {
        tracing::warn!(code = %error.code, "a provenance line was not written");
    }
}

// ---------------------------------------------------------------------------
// The CLI's emitter
// ---------------------------------------------------------------------------

struct Followed {
    run_id: String,
    sink: tokio::sync::mpsc::UnboundedSender<CodeEvent>,
    writer: tokio::task::JoinHandle<()>,
}

static FOLLOWED: Mutex<Option<Followed>> = Mutex::new(None);

/// Follows the code events of this process's run (the code CLI runs one):
/// the emitter hands each to [`observe`], which queues a copy of those the
/// journal keeps; one task makes their bodies (with the run's print key)
/// and appends them in order. Following the same run again keeps the task
/// it has.
pub fn follow(pool: SqlitePool, run_id: String) {
    let mut slot = FOLLOWED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if slot.as_ref().is_some_and(|f| f.run_id == run_id) {
        return;
    }
    let (sink, mut queue) = tokio::sync::mpsc::unbounded_channel::<CodeEvent>();
    let id = run_id.clone();
    let writer = tokio::spawn(async move {
        let keyer = match keyer(&pool, &id).await {
            Ok(keyer) => keyer,
            Err(error) => {
                tracing::warn!(code = %error.code, "the run's provenance lines are not written");
                return;
            }
        };
        let mut model = None;
        while let Some(event) = queue.recv().await {
            let Some((kind, body)) = body_of(&event, &mut model, &keyer) else {
                continue;
            };
            if let Err(error) = append(&pool, &id, kind, body).await {
                tracing::warn!(code = %error.code, "a provenance line was not written");
            }
        }
    });
    *slot = Some(Followed {
        run_id,
        sink,
        writer,
    });
}

/// Hands a code event of `run_id` to the journal, if this process follows
/// that run and the journal keeps it.
pub fn observe(run_id: &str, event: &CodeEvent) {
    if !keeps(event) {
        return;
    }
    let slot = FOLLOWED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(followed) = slot.as_ref().filter(|f| f.run_id == run_id) {
        let _ = followed.sink.send(event.clone());
    }
}

/// Stops following `run_id` once every queued line is written.
pub async fn settle(run_id: &str) {
    let taken = {
        let mut slot = FOLLOWED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if slot.as_ref().is_some_and(|f| f.run_id == run_id) {
            slot.take()
        } else {
            None
        }
    };
    if let Some(Followed { sink, writer, .. }) = taken {
        drop(sink);
        let _ = writer.await;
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
}

/// Appends a checkpoint signed by `key` over the run's last line. Refused
/// for a run with no line yet: there is nothing to sign.
pub async fn seal(
    pool: &SqlitePool,
    run_id: &str,
    key: &dyn DeviceKey,
    seal: &Seal,
) -> Result<Line, AppError> {
    let public = key.public()?;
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
            "signature": "",
        });
        let message = format::signed_message(run_id, seq, &body).map_err(|e| failed(e.0))?;
        let signature = key.sign(&message)?;
        body["signature"] = json!(b64(&signature));
        format::line(run_id, seq, "checkpoint", &now(), body, prev).map_err(|e| failed(e.0))
    })
    .await
}
