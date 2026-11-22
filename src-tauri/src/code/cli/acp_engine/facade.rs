//! The editor's side of `subrosa-code acp` (lot C8.7, ADR-0142): one ACP
//! connection on this process's stdio, as an AGENT, and one process per
//! session behind it.
//!
//! - `initialize` is answered here, with what the engine does not carry.
//! - `session/new` checks the folder, reads its trust (the CLI's answers,
//!   never the editor's word), and starts a process of its own for the
//!   session ([`Spawner`]); the session's id is only given once that
//!   process opened its session.
//! - Every line of a session's process is relayed to that session alone:
//!   a line that speaks for another session id is dropped.
//! - An approval the runtime asks goes to the editor, with its "once" and
//!   "no" options only; with no answer by [`policy::APPROVAL_DEADLINE`],
//!   it is refused here, and the editor is told.
//! - A session whose process ended is said so; the others go on.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::sync::mpsc;

use super::policy;
use crate::code::acp::wire::{self, Incoming, WireError, MAX_LINE};

/// JSON-RPC's codes the engine answers with.
const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const INVALID_PARAMS: i64 = -32602;
const INTERNAL_ERROR: i64 = -32603;

/// What starts a session's process.
pub(crate) struct SessionSpec {
    /// The session's hex id (its home, its temp folder, its records).
    pub id: String,
    /// The folder, validated and canonical.
    pub dir: PathBuf,
    pub read_only: bool,
}

/// A session's process, as the facade holds it.
pub(crate) trait SessionProcess: Send {
    fn pid(&self) -> Option<u32>;
    /// Ends it: its input closes first, then it is stopped if it lingers.
    fn stop(&mut self);
}

/// A started session's pipes and process.
pub(crate) struct Spawned {
    pub stdin: Box<dyn Write + Send>,
    pub stdout: Box<dyn Read + Send>,
    pub process: Box<dyn SessionProcess>,
}

/// Starts one process for one session.
pub(crate) trait Spawner {
    fn spawn(&self, spec: &SessionSpec) -> Result<Spawned, String>;
}

/// What the facade runs with.
pub(crate) struct Config {
    pub data_dir: PathBuf,
    pub sandboxed: bool,
    pub approval_deadline: Duration,
    pub handshake: Duration,
}

/// Where the CLI keeps its answers about folders.
#[must_use]
pub(crate) fn cli_trust_store(data_dir: &Path) -> PathBuf {
    data_dir
        .join(crate::hermes_bridge::headless::CODE_CLI_DIR)
        .join(crate::code::trust::store::FILE_NAME)
}

/// One line read from either side.
enum Line {
    Bytes(Vec<u8>),
    TooLong,
    End,
}

fn read_lines(input: impl Read, sink: &mpsc::UnboundedSender<Line>) {
    let mut reader = BufReader::new(input);
    loop {
        let mut line = Vec::new();
        match reader
            .by_ref()
            .take(MAX_LINE as u64 + 1)
            .read_until(b'\n', &mut line)
        {
            Ok(0) | Err(_) => {
                let _ = sink.send(Line::End);
                return;
            }
            Ok(_) => {}
        }
        if line.last() == Some(&b'\n') {
            line.pop();
        } else if line.len() > MAX_LINE {
            // The rest of a line too long is skipped up to its end.
            let _ = sink.send(Line::TooLong);
            let mut rest = Vec::new();
            if reader.read_until(b'\n', &mut rest).unwrap_or(0) == 0 {
                let _ = sink.send(Line::End);
                return;
            }
            continue;
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        if sink.send(Line::Bytes(line)).is_err() {
            return;
        }
    }
}

fn writer(output: impl Write + Send + 'static) -> std::sync::mpsc::Sender<Vec<u8>> {
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::Builder::new()
        .name("subrosa-acp-engine-writer".into())
        .spawn(move || {
            let mut output = output;
            while let Ok(bytes) = rx.recv() {
                if output.write_all(&bytes).is_err() || output.flush().is_err() {
                    break;
                }
            }
        })
        .ok();
    tx
}

/// Where a session's opening stands.
enum Phase {
    Initializing { editor_id: Value, request: u64 },
    Opening { editor_id: Value, request: u64 },
    Live,
    Ended,
}

/// One session and its process.
struct Link {
    /// The process's input: dropped first when it ends, so it reads its
    /// end and stops what it started.
    out: Option<std::sync::mpsc::Sender<Vec<u8>>>,
    process: Box<dyn SessionProcess>,
    child_session: Option<String>,
    phase: Phase,
    started: Instant,
    next_id: u64,
    /// The editor's requests in flight there, by the id the child got.
    pending: HashMap<u64, Value>,
    read_only: bool,
    /// The folder the facade checked.
    dir: PathBuf,
}

impl Link {
    fn send(&self, bytes: Vec<u8>) {
        if let Some(out) = &self.out {
            let _ = out.send(bytes);
        }
    }

    fn send_request(&mut self, method: &str, params: &Value) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.send(wire::request(id, method, params));
        id
    }

    /// Closes its input, then waits for it, then stops it by its pid.
    fn close(&mut self) {
        self.out = None;
        self.process.stop();
    }
}

/// An approval the editor was asked.
struct Asked {
    session: String,
    child_id: Value,
    allowed: Vec<String>,
    at: Instant,
}

struct Facade<'a, S: Spawner> {
    config: &'a Config,
    spawner: &'a S,
    editor: std::sync::mpsc::Sender<Vec<u8>>,
    children: mpsc::UnboundedSender<(String, Line)>,
    sessions: HashMap<String, Link>,
    asked: HashMap<u64, Asked>,
    next_editor_id: u64,
    initialized: bool,
}

/// Runs the facade until the editor closes its side, then ends every
/// session. Returns the exit code.
pub(crate) async fn run<S: Spawner>(
    input: impl Read + Send + 'static,
    output: impl Write + Send + 'static,
    spawner: &S,
    config: &Config,
) -> i32 {
    let (editor_tx, mut editor_rx) = mpsc::unbounded_channel::<Line>();
    std::thread::Builder::new()
        .name("subrosa-acp-engine-editor".into())
        .spawn(move || read_lines(input, &editor_tx))
        .ok();
    let (children_tx, mut children_rx) = mpsc::unbounded_channel::<(String, Line)>();
    let mut facade = Facade {
        config,
        spawner,
        editor: writer(output),
        children: children_tx,
        sessions: HashMap::new(),
        asked: HashMap::new(),
        next_editor_id: 1,
        initialized: false,
    };
    let mut tick = tokio::time::interval(Duration::from_millis(200));
    loop {
        tokio::select! {
            line = editor_rx.recv() => match line {
                Some(Line::Bytes(bytes)) => facade.on_editor_line(&bytes),
                Some(Line::TooLong) => facade.say(&wire::respond_error(&Value::Null, INVALID_REQUEST, "This line is longer than Sub Rosa reads.")),
                Some(Line::End) | None => break,
            },
            Some((session, line)) = children_rx.recv() => facade.on_child_line(&session, line),
            _ = tick.tick() => facade.on_tick(),
        }
    }
    // Every session's input closes first, so they stop together; then
    // each is waited for.
    for link in facade.sessions.values_mut() {
        link.out = None;
    }
    for link in facade.sessions.values_mut() {
        link.close();
    }
    super::super::run::EXIT_COMPLETED
}

impl<S: Spawner> Facade<'_, S> {
    fn say(&self, bytes: &[u8]) {
        let _ = self.editor.send(bytes.to_vec());
    }

    fn respond(&self, id: &Value, result: &Value) {
        self.say(&wire::respond(id, result));
    }

    fn refuse(&self, id: &Value, code: i64, message: &str) {
        self.say(&wire::respond_error(id, code, message));
    }

    fn note(&self, session: &str, text: &str) {
        self.say(&wire::notification(
            "session/update",
            &policy::message_update(session, text),
        ));
    }

    fn on_editor_line(&mut self, bytes: &[u8]) {
        match wire::parse_line(bytes) {
            Ok(Incoming::Request { id, method, params }) => {
                self.editor_request(&id, &method, &params)
            }
            Ok(Incoming::Notification { method, params }) => {
                if method == "session/cancel" {
                    self.cancel(&params);
                }
            }
            Ok(Incoming::Response { id, outcome }) => self.editor_answer(id, outcome.ok()),
            Err(WireError::NotJson) => {
                self.refuse(&Value::Null, PARSE_ERROR, "This line is not JSON.");
            }
            Err(_) => {
                // An object's id is answered when it has one.
                let id = serde_json::from_slice::<Value>(bytes)
                    .ok()
                    .and_then(|value| value.get("id").cloned())
                    .filter(|id| id.is_string() || id.is_number())
                    .unwrap_or(Value::Null);
                self.refuse(
                    &id,
                    INVALID_REQUEST,
                    "This line is not a JSON-RPC 2.0 message.",
                );
            }
        }
    }

    fn editor_request(&mut self, id: &Value, method: &str, params: &Value) {
        if method == "initialize" {
            self.initialized = true;
            self.respond(id, &policy::initialize_result(self.config.sandboxed));
            return;
        }
        if !self.initialized {
            self.refuse(id, INVALID_REQUEST, "Call initialize first.");
            return;
        }
        if let Some(refused) = policy::setting_refusal(method, params) {
            self.refuse(id, INVALID_PARAMS, &refused);
            return;
        }
        match method {
            "authenticate" => self.respond(id, &json!({})),
            "session/new" => self.new_session(id, params),
            "session/prompt" => self.prompt(id, params),
            // The one mode, set again: nothing to do.
            "session/set_mode" => self.respond(id, &json!({})),
            m if policy::UNSERVED.contains(&m) => self.refuse(
                id,
                wire::METHOD_NOT_FOUND,
                &crate::tr!("A session ends with its editor tab: it cannot be loaded, resumed, listed or forked."),
            ),
            _ => self.refuse(id, wire::METHOD_NOT_FOUND, "Sub Rosa does not serve this method."),
        }
    }

    fn new_session(&mut self, id: &Value, params: &Value) {
        let Some(cwd) = params.get("cwd").and_then(Value::as_str) else {
            self.refuse(id, INVALID_PARAMS, "session/new names its folder in cwd.");
            return;
        };
        if !Path::new(cwd).is_absolute() {
            self.refuse(
                id,
                INVALID_PARAMS,
                "The session's folder must be an absolute path.",
            );
            return;
        }
        let dir = match crate::hermes_working_dir::validate_working_dir_at(
            cwd,
            Some(&self.config.data_dir),
        ) {
            Ok(valid) => valid.path,
            Err(error) => {
                self.refuse(id, INVALID_PARAMS, &error.message);
                return;
            }
        };
        // The folder's trust, from the CLI's answers alone: nothing in the
        // request is read for it (ADR-0142).
        let read_only = policy::read_only(policy::folder_state(
            &dir,
            &cli_trust_store(&self.config.data_dir),
        ));
        if let Some(refused) = policy::refusal_without_sandbox(read_only, self.config.sandboxed) {
            self.refuse(id, INVALID_PARAMS, &refused);
            return;
        }
        let spec = SessionSpec {
            id: new_session_id(),
            dir: dir.clone(),
            read_only,
        };
        let spawned = match self.spawner.spawn(&spec) {
            Ok(spawned) => spawned,
            Err(message) => {
                self.refuse(id, INTERNAL_ERROR, &message);
                return;
            }
        };
        let sink = self.children.clone();
        let session = spec.id.clone();
        let stdout = spawned.stdout;
        std::thread::Builder::new()
            .name("subrosa-acp-engine-session".into())
            .spawn(move || {
                let (tx, mut rx) = mpsc::unbounded_channel::<Line>();
                let reader = std::thread::spawn(move || read_lines(stdout, &tx));
                while let Some(line) = rx.blocking_recv() {
                    let end = matches!(line, Line::End);
                    if sink.send((session.clone(), line)).is_err() || end {
                        break;
                    }
                }
                let _ = reader.join();
            })
            .ok();
        let mut link = Link {
            out: Some(writer(spawned.stdin)),
            process: spawned.process,
            child_session: None,
            phase: Phase::Ended,
            started: Instant::now(),
            next_id: 1,
            pending: HashMap::new(),
            read_only,
            dir,
        };
        let request = link.send_request(
            "initialize",
            &json!({
                "protocolVersion": crate::code::acp::PROTOCOL_VERSION,
                "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false},
                "clientInfo": {"name": "subrosa-code", "version": env!("CARGO_PKG_VERSION")},
            }),
        );
        link.phase = Phase::Initializing {
            editor_id: id.clone(),
            request,
        };
        self.sessions.insert(spec.id, link);
    }

    fn prompt(&mut self, id: &Value, params: &Value) {
        let Some(session) = params.get("sessionId").and_then(Value::as_str) else {
            self.refuse(id, INVALID_PARAMS, "session/prompt names its session.");
            return;
        };
        let Some(link) = self.sessions.get_mut(session) else {
            self.refuse(id, INVALID_PARAMS, "No such session.");
            return;
        };
        let (Phase::Live, Some(child)) = (&link.phase, link.child_session.clone()) else {
            let ended = policy::ended_note();
            self.refuse(id, INTERNAL_ERROR, &ended);
            return;
        };
        let Some(forwarded) = policy::child_prompt(&child, params) else {
            self.refuse(
                id,
                INVALID_PARAMS,
                "session/prompt carries its prompt as a list.",
            );
            return;
        };
        let request = link.send_request("session/prompt", &forwarded);
        link.pending.insert(request, id.clone());
    }

    fn cancel(&mut self, params: &Value) {
        let Some(session) = params.get("sessionId").and_then(Value::as_str) else {
            return;
        };
        if let Some(link) = self.sessions.get(session) {
            if let (Phase::Live, Some(child)) = (&link.phase, &link.child_session) {
                link.send(wire::notification(
                    "session/cancel",
                    &json!({"sessionId": child}),
                ));
            }
        }
    }

    fn editor_answer(&mut self, id: u64, result: Option<Value>) {
        let Some(asked) = self.asked.remove(&id) else {
            // A late answer, after the deadline refused it: nothing to do.
            return;
        };
        let answer = policy::child_answer(result.as_ref(), &asked.allowed);
        if let Some(link) = self.sessions.get(&asked.session) {
            link.send(wire::respond(&asked.child_id, &answer));
        }
    }

    fn on_child_line(&mut self, session: &str, line: Line) {
        let bytes = match line {
            Line::Bytes(bytes) => bytes,
            // A process that sends what is not a line of the protocol is
            // not to be guessed at: its session ends.
            Line::TooLong => return self.end(session),
            Line::End => return self.end(session),
        };
        match wire::parse_line(&bytes) {
            Ok(Incoming::Response { id, outcome }) => self.child_response(session, id, outcome),
            Ok(Incoming::Notification { method, params }) => {
                self.child_notification(session, &method, &params);
            }
            Ok(Incoming::Request { id, method, params }) => {
                self.child_request(session, &id, &method, &params);
            }
            Err(_) => self.end(session),
        }
    }

    fn child_response(&mut self, session: &str, id: u64, outcome: Result<Value, wire::RpcError>) {
        let Some(link) = self.sessions.get_mut(session) else {
            return;
        };
        match std::mem::replace(&mut link.phase, Phase::Ended) {
            Phase::Initializing { editor_id, request } if request == id => {
                if outcome.is_err() {
                    return self.fail_opening(session, &editor_id);
                }
                let dir = link.dir.clone();
                let request = link.send_request("session/new", &policy::child_new_session(&dir));
                link.phase = Phase::Opening { editor_id, request };
            }
            Phase::Opening { editor_id, request } if request == id => {
                let child = outcome
                    .ok()
                    .and_then(|result| result.get("sessionId")?.as_str().map(str::to_string))
                    .filter(|child| !child.is_empty());
                let Some(child) = child else {
                    return self.fail_opening(session, &editor_id);
                };
                link.child_session = Some(child);
                link.phase = Phase::Live;
                let read_only = link.read_only;
                let sandboxed = self.config.sandboxed;
                self.respond(
                    &editor_id,
                    &policy::new_session_result(session, read_only, sandboxed),
                );
                for note in policy::opening_notes(read_only, sandboxed) {
                    self.note(session, &note);
                }
            }
            phase => {
                link.phase = phase;
                let Some(editor_id) = link.pending.remove(&id) else {
                    return;
                };
                match outcome {
                    Ok(result) => {
                        let stop = result
                            .get("stopReason")
                            .cloned()
                            .unwrap_or(json!("end_turn"));
                        self.respond(&editor_id, &json!({"stopReason": stop}));
                    }
                    Err(error) => self.refuse(&editor_id, error.code, &error.message),
                }
            }
        }
    }

    fn child_notification(&self, session: &str, method: &str, params: &Value) {
        if method != "session/update" {
            return;
        }
        let Some(target) = self.route(session, params) else {
            return;
        };
        if policy::update_relayed(params) {
            self.say(&wire::notification(
                "session/update",
                &policy::as_editor_session(params, &target),
            ));
        }
    }

    /// The editor session a line of `from`'s process is for: `from`, when
    /// the line speaks for `from`'s own runtime session, else none.
    fn route(&self, from: &str, params: &Value) -> Option<String> {
        let claimed = params.get("sessionId").and_then(Value::as_str)?;
        let (owner, _) = self.sessions.iter().find(|(_, link)| {
            link.child_session.as_deref() == Some(claimed) && matches!(link.phase, Phase::Live)
        })?;
        (owner == from && policy::speaks_for(params, claimed)).then(|| owner.clone())
    }

    fn child_request(&mut self, session: &str, id: &Value, method: &str, params: &Value) {
        let reply = |facade: &Self, bytes: Vec<u8>| {
            if let Some(link) = facade.sessions.get(session) {
                link.send(bytes);
            }
        };
        if method != "session/request_permission" {
            // No `fs/*`, no `terminal/*`: the runtime does its own file work.
            return reply(
                self,
                wire::respond_error(id, wire::METHOD_NOT_FOUND, "Not served by this client."),
            );
        }
        let Some(target) = self.route(session, params) else {
            return reply(self, wire::respond(id, &policy::child_refusal()));
        };
        let Some((mut asked, allowed)) = policy::editor_permission(params, &target) else {
            return reply(self, wire::respond(id, &policy::child_refusal()));
        };
        // The card the code service issued, which only the session's
        // process attaches (never one read from the runtime's text), and
        // nothing of it for the editor but what `show_card` shows.
        let card = policy::issued_card(params);
        if let Some(meta) = asked.get_mut("_meta").and_then(Value::as_object_mut) {
            meta.remove("subrosa");
        }
        if let Some(card) = &card {
            if let Some(refused) = policy::card_refusal(card) {
                reply(self, wire::respond(id, &policy::child_refusal()));
                return self.note(&target, &refused);
            }
            policy::show_card(&mut asked, card);
        }
        let editor_id = self.next_editor_id;
        self.next_editor_id += 1;
        self.asked.insert(
            editor_id,
            Asked {
                session: target,
                child_id: id.clone(),
                allowed,
                at: Instant::now(),
            },
        );
        self.say(&wire::request(
            editor_id,
            "session/request_permission",
            &asked,
        ));
    }

    fn fail_opening(&mut self, session: &str, editor_id: &Value) {
        if let Some(mut link) = self.sessions.remove(session) {
            link.close();
        }
        self.refuse(
            editor_id,
            INTERNAL_ERROR,
            "The session's Sub Rosa process could not open it; its log is in the CLI's folder.",
        );
    }

    /// A session's process ended, or spoke out of the protocol.
    fn end(&mut self, session: &str) {
        let Some(link) = self.sessions.get_mut(session) else {
            return;
        };
        let was = std::mem::replace(&mut link.phase, Phase::Ended);
        if let Some(pid) = link.process.pid() {
            eprintln!("The process {pid} of session {session} ended.");
        }
        link.close();
        let pending: Vec<Value> = link.pending.drain().map(|(_, id)| id).collect();
        self.asked.retain(|_, asked| asked.session != session);
        match was {
            Phase::Initializing { editor_id, .. } | Phase::Opening { editor_id, .. } => {
                self.sessions.remove(session);
                self.refuse(
                    &editor_id,
                    INTERNAL_ERROR,
                    "The session's Sub Rosa process ended before the session opened.",
                );
            }
            Phase::Live => {
                let ended = policy::ended_note();
                self.note(session, &ended);
                for id in pending {
                    self.refuse(&id, INTERNAL_ERROR, &ended);
                }
            }
            Phase::Ended => {}
        }
    }

    fn on_tick(&mut self) {
        let deadline = self.config.approval_deadline;
        let late: Vec<u64> = self
            .asked
            .iter()
            .filter(|(_, asked)| asked.at.elapsed() >= deadline)
            .map(|(id, _)| *id)
            .collect();
        for id in late {
            let Some(asked) = self.asked.remove(&id) else {
                continue;
            };
            if let Some(link) = self.sessions.get(&asked.session) {
                link.send(wire::respond(&asked.child_id, &policy::child_refusal()));
            }
            self.note(&asked.session, &policy::deadline_note(deadline));
        }
        let handshake = self.config.handshake;
        let stuck: Vec<(String, Value)> = self
            .sessions
            .iter()
            .filter(|(_, link)| link.started.elapsed() >= handshake)
            .filter_map(|(session, link)| match &link.phase {
                Phase::Initializing { editor_id, .. } | Phase::Opening { editor_id, .. } => {
                    Some((session.clone(), editor_id.clone()))
                }
                _ => None,
            })
            .collect();
        for (session, editor_id) in stuck {
            self.fail_opening(&session, &editor_id);
        }
    }
}

/// A new session's id: 16 random bytes, in hex.
#[must_use]
pub(crate) fn new_session_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}
