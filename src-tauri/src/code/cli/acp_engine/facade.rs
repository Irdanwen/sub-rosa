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
//! - A session whose process ended is said so; the others go on. One whose
//!   runtime broke on a stop (Hermes 0.19, docs/hermes-code-surface.md, 8)
//!   gets a new process on the same folder with the same trust, said so.
//! - The runtime's slash commands reach the editor from a closed list, and
//!   a prompt that is one of the others is refused with a sentence.
//! - A session's process is stopped off the loop: one that lingers never
//!   holds the others.

use std::collections::{HashMap, HashSet};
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

/// How long a stopped turn has to end before the session's process is
/// taken for stuck and replaced.
pub(crate) const CANCEL_GRACE: Duration = Duration::from_secs(10);

/// How many times a session's process is replaced before the session is
/// declared ended.
const MAX_RESTARTS: u32 = 3;

/// What starts a session's process.
pub(crate) struct SessionSpec {
    /// The session's hex id (its home, its temp folder, its records).
    pub id: String,
    /// The folder, validated and canonical.
    pub dir: PathBuf,
    pub read_only: bool,
    /// What the editor's session already spent in its earlier processes:
    /// its budget covers every process it has (lot C8.7, third pass).
    pub spent_usd: f64,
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
    /// [`CANCEL_GRACE`] (shorter in tests).
    pub cancel_grace: Duration,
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
    /// A session's process being replaced has stopped (never read).
    Stopped,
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

/// Where a session's opening stands: `editor_id` is the editor's
/// `session/new`, or none when the session's process is replaced.
enum Phase {
    Initializing {
        editor_id: Option<Value>,
        request: u64,
    },
    Opening {
        editor_id: Option<Value>,
        request: u64,
    },
    /// Its process is being replaced: the old one stops first (it holds
    /// the folder's step timeline), then the new one starts.
    Replacing,
    Live,
    Ended,
}

impl Phase {
    fn opening(&self) -> bool {
        matches!(
            self,
            Self::Initializing { .. } | Self::Opening { .. } | Self::Replacing
        )
    }
}

/// A prompt of the editor's in flight in the runtime.
struct Turn {
    editor_id: Value,
    /// When the editor stopped it, if it did.
    cancelled: Option<Instant>,
}

/// One session and its process.
struct Link {
    /// The process's input: dropped first when it ends, so it reads its
    /// end and stops what it started.
    out: Option<std::sync::mpsc::Sender<Vec<u8>>>,
    process: Option<Box<dyn SessionProcess>>,
    /// Which process this is: lines of an earlier one are not this
    /// session's any more.
    generation: u64,
    restarts: u32,
    child_session: Option<String>,
    phase: Phase,
    started: Instant,
    next_id: u64,
    /// The editor's prompts in flight there, by the id the child got.
    pending: HashMap<u64, Turn>,
    /// Prompts that arrived while its process was replaced.
    queued: Vec<(Value, Value)>,
    /// The runtime's slash commands it announced.
    announced: HashSet<String>,
    read_only: bool,
    /// What the session's processes spent, as the last one said
    /// (`_subrosa/spent`), carried to a replacement.
    spent_usd: f64,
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
    children: mpsc::UnboundedSender<(String, u64, Line)>,
    sessions: HashMap<String, Link>,
    asked: HashMap<u64, Asked>,
    next_editor_id: u64,
    next_generation: u64,
    initialized: bool,
    /// The processes being stopped, each on a thread of its own.
    stopping: Vec<std::thread::JoinHandle<()>>,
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
    let (children_tx, mut children_rx) = mpsc::unbounded_channel::<(String, u64, Line)>();
    let mut facade = Facade {
        config,
        spawner,
        editor: writer(output),
        children: children_tx,
        sessions: HashMap::new(),
        asked: HashMap::new(),
        next_editor_id: 1,
        next_generation: 1,
        initialized: false,
        stopping: Vec::new(),
    };
    let mut tick = tokio::time::interval(Duration::from_millis(200));
    loop {
        tokio::select! {
            line = editor_rx.recv() => match line {
                Some(Line::Bytes(bytes)) => facade.on_editor_line(&bytes),
                Some(Line::TooLong) => facade.say(&wire::respond_error(&Value::Null, INVALID_REQUEST, "This line is longer than Sub Rosa reads.")),
                Some(Line::End | Line::Stopped) | None => break,
            },
            Some((session, generation, line)) = children_rx.recv() => facade.on_child_line(&session, generation, line),
            _ = tick.tick() => facade.on_tick(),
        }
    }
    // Every session's input closes at once, so they stop together; each
    // is waited for on its own thread.
    let sessions: Vec<String> = facade.sessions.keys().cloned().collect();
    for session in sessions {
        facade.close(&session);
    }
    let stopping = std::mem::take(&mut facade.stopping);
    tokio::task::spawn_blocking(move || {
        for handle in stopping {
            let _ = handle.join();
        }
    })
    .await
    .ok();
    super::super::run::EXIT_COMPLETED
}

/// Whether a JSON-RPC id is one an editor may use: a string or an integer.
fn admissible_id(id: &Value) -> bool {
    id.is_string() || id.is_i64() || id.is_u64()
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

    /// Stops a session's process off the loop: its input closes now, and
    /// a thread of its own waits for it.
    fn close(&mut self, session: &str) {
        let Some(link) = self.sessions.get_mut(session) else {
            return;
        };
        link.out = None;
        if let Some(mut process) = link.process.take() {
            if let Ok(handle) = std::thread::Builder::new()
                .name("subrosa-acp-engine-stop".into())
                .spawn(move || process.stop())
            {
                self.stopping.push(handle);
            }
        }
        self.stopping.retain(|handle| !handle.is_finished());
    }

    fn on_editor_line(&mut self, bytes: &[u8]) {
        match wire::parse_line(bytes) {
            Ok(Incoming::Request { id, method, params }) => {
                if !admissible_id(&id) {
                    return self.refuse(
                        &Value::Null,
                        INVALID_REQUEST,
                        "A request's id is a string or an integer.",
                    );
                }
                self.editor_request(&id, &method, &params);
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
                let value = serde_json::from_slice::<Value>(bytes).ok();
                // A response is never answered, whatever its id.
                let response = value.as_ref().is_some_and(|value| {
                    value.get("method").is_none()
                        && (value.get("result").is_some() || value.get("error").is_some())
                });
                if response {
                    return;
                }
                let id = value
                    .and_then(|value| value.get("id").cloned())
                    .filter(admissible_id)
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
        if policy::is_home(Path::new(cwd)) {
            self.refuse(id, INVALID_PARAMS, &policy::home_refusal());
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
        if policy::is_home(&dir) {
            self.refuse(id, INVALID_PARAMS, &policy::home_refusal());
            return;
        }
        // The folder's trust, from the person's answers alone (the CLI's
        // and the app's): nothing in the request is read for it (ADR-0142).
        let read_only = policy::read_only(policy::folder_state(
            &dir,
            &cli_trust_store(&self.config.data_dir),
        ));
        if let Some(refused) = policy::refusal_without_sandbox(read_only, self.config.sandboxed) {
            self.refuse(id, INVALID_PARAMS, &refused);
            return;
        }
        let session = new_session_id();
        let link = Link {
            out: None,
            process: None,
            generation: 0,
            restarts: 0,
            child_session: None,
            phase: Phase::Ended,
            started: Instant::now(),
            next_id: 1,
            pending: HashMap::new(),
            queued: Vec::new(),
            announced: HashSet::new(),
            read_only,
            spent_usd: 0.0,
            dir,
        };
        self.sessions.insert(session.clone(), link);
        if let Err(message) = self.start_process(&session, Some(id.clone())) {
            self.sessions.remove(&session);
            self.refuse(id, INTERNAL_ERROR, &message);
        }
    }

    /// Starts a process for `session` on its folder, with its trust, and
    /// opens it (`editor_id`: the editor's `session/new`, or none when the
    /// session's process is replaced).
    fn start_process(&mut self, session: &str, editor_id: Option<Value>) -> Result<(), String> {
        let generation = self.next_generation;
        self.next_generation += 1;
        let Some(link) = self.sessions.get_mut(session) else {
            return Err("No such session.".into());
        };
        // The first process carries the session's id (its home, its log);
        // a replacement, a new one (the old one's folders may still go).
        let id = if link.restarts == 0 {
            session.to_string()
        } else {
            new_session_id()
        };
        let spec = SessionSpec {
            id,
            dir: link.dir.clone(),
            read_only: link.read_only,
            spent_usd: link.spent_usd,
        };
        let spawned = self.spawner.spawn(&spec)?;
        let sink = self.children.clone();
        let owner = session.to_string();
        let stdout = spawned.stdout;
        std::thread::Builder::new()
            .name("subrosa-acp-engine-session".into())
            .spawn(move || {
                let (tx, mut rx) = mpsc::unbounded_channel::<Line>();
                let reader = std::thread::spawn(move || read_lines(stdout, &tx));
                while let Some(line) = rx.blocking_recv() {
                    let end = matches!(line, Line::End);
                    if sink.send((owner.clone(), generation, line)).is_err() || end {
                        break;
                    }
                }
                let _ = reader.join();
            })
            .ok();
        link.out = Some(writer(spawned.stdin));
        link.process = Some(spawned.process);
        link.generation = generation;
        link.child_session = None;
        link.started = Instant::now();
        link.next_id = 1;
        link.announced.clear();
        let request = link.send_request(
            "initialize",
            &json!({
                "protocolVersion": crate::code::acp::PROTOCOL_VERSION,
                "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false},
                "clientInfo": {"name": "subrosa-code", "version": env!("CARGO_PKG_VERSION")},
            }),
        );
        link.phase = Phase::Initializing { editor_id, request };
        Ok(())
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
        if let Some(refused) = policy::slash_refusal(params, &link.announced) {
            self.refuse(id, INVALID_PARAMS, &refused);
            return;
        }
        // `/help` says what is offered here, never the runtime's full list.
        if policy::slash_command(params).as_deref() == Some("help") {
            let help = policy::help_text();
            self.note(session, &help);
            return self.respond(id, &json!({"stopReason": "end_turn"}));
        }
        // Its process is being replaced, or a stopped turn has not ended
        // yet (the runtime would only queue it): the prompt waits here.
        let stopping = link.pending.values().any(|turn| turn.cancelled.is_some());
        if link.phase.opening() || stopping {
            link.queued.push((id.clone(), params.clone()));
            return;
        }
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
        link.pending.insert(
            request,
            Turn {
                editor_id: id.clone(),
                cancelled: None,
            },
        );
    }

    fn cancel(&mut self, params: &Value) {
        let Some(session) = params.get("sessionId").and_then(Value::as_str) else {
            return;
        };
        let Some(link) = self.sessions.get_mut(session) else {
            return;
        };
        // A prompt that waited for a new process is stopped before it ran.
        for (editor_id, _) in std::mem::take(&mut link.queued) {
            self.say(&wire::respond(
                &editor_id,
                &json!({"stopReason": "cancelled"}),
            ));
        }
        let Some(link) = self.sessions.get_mut(session) else {
            return;
        };
        if let (Phase::Live, Some(child)) = (&link.phase, &link.child_session) {
            link.send(wire::notification(
                "session/cancel",
                &json!({"sessionId": child}),
            ));
            let now = Instant::now();
            for turn in link.pending.values_mut() {
                turn.cancelled.get_or_insert(now);
            }
        }
        // An approval the stopped turn waits on is refused now.
        let waiting: Vec<u64> = self
            .asked
            .iter()
            .filter(|(_, asked)| asked.session == session)
            .map(|(id, _)| *id)
            .collect();
        for id in waiting {
            if let Some(asked) = self.asked.remove(&id) {
                if let Some(link) = self.sessions.get(&asked.session) {
                    link.send(wire::respond(
                        &asked.child_id,
                        &policy::answered(policy::child_refusal(), policy::AnsweredBy::Policy),
                    ));
                }
            }
        }
    }

    fn editor_answer(&mut self, id: u64, result: Option<Value>) {
        let Some(asked) = self.asked.remove(&id) else {
            // A late answer, after the deadline refused it: nothing to do.
            return;
        };
        let answer = policy::answered(
            policy::child_answer(result.as_ref(), &asked.allowed),
            policy::AnsweredBy::Person,
        );
        if let Some(link) = self.sessions.get(&asked.session) {
            link.send(wire::respond(&asked.child_id, &answer));
        }
    }

    fn on_child_line(&mut self, session: &str, generation: u64, line: Line) {
        // A line of a process the session no longer has is no one's.
        let Some(link) = self.sessions.get(session) else {
            return;
        };
        if link.generation != generation {
            return;
        }
        // Being replaced: the old process's lines are no one's but what it
        // spent (its last word, for the next one's budget), and its stop
        // starts the new one.
        if matches!(link.phase, Phase::Replacing) {
            if let Line::Bytes(bytes) = &line {
                if let Ok(Incoming::Notification { method, params }) = wire::parse_line(bytes) {
                    if method == policy::SPENT_METHOD {
                        self.child_notification(session, &method, &params);
                    }
                }
            }
            if matches!(line, Line::Stopped) {
                if let Err(message) = self.start_process(session, None) {
                    eprintln!("The session {session} could not get a new process: {message}");
                    self.end(session);
                }
            }
            return;
        }
        let bytes = match line {
            Line::Bytes(bytes) => bytes,
            // A process that sends what is not a line of the protocol is
            // not to be guessed at: its session ends.
            Line::TooLong => return self.end(session),
            Line::End => return self.end(session),
            Line::Stopped => return,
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
                    return self.fail_opening(session, editor_id);
                }
                let dir = link.dir.clone();
                let request = link.send_request("session/new", &policy::child_new_session(&dir));
                link.phase = Phase::Opening { editor_id, request };
            }
            Phase::Opening { editor_id, request } if request == id => {
                // A runtime whose plugin never presented itself (L248): said
                // to the editor in the facade's own words, by the code alone.
                let not_armed =
                    matches!(&outcome, Err(error) if error.code == policy::NOT_ARMED_CODE);
                let child = outcome
                    .ok()
                    .and_then(|result| result.get("sessionId")?.as_str().map(str::to_string))
                    .filter(|child| !child.is_empty());
                let Some(child) = child else {
                    return if not_armed {
                        self.fail_opening_saying(
                            session,
                            editor_id,
                            &crate::code::service::unarmed_reason(),
                        )
                    } else {
                        self.fail_opening(session, editor_id)
                    };
                };
                link.child_session = Some(child);
                link.phase = Phase::Live;
                let read_only = link.read_only;
                let sandboxed = self.config.sandboxed;
                let queued = std::mem::take(&mut link.queued);
                match editor_id {
                    Some(editor_id) => {
                        self.respond(
                            &editor_id,
                            &policy::new_session_result(session, read_only, sandboxed),
                        );
                        for note in policy::opening_notes(read_only, sandboxed) {
                            self.note(session, &note);
                        }
                    }
                    None => self.note(session, &policy::restarted_note()),
                }
                for (editor_id, params) in queued {
                    self.prompt(&editor_id, &params);
                }
            }
            phase => {
                link.phase = phase;
                let Some(turn) = link.pending.remove(&id) else {
                    return;
                };
                if turn.cancelled.is_some() {
                    // A stopped turn is said stopped, whatever the runtime
                    // answered; one it answered with an error left the
                    // runtime unable to go on (Hermes 0.19): replaced.
                    self.respond(&turn.editor_id, &json!({"stopReason": "cancelled"}));
                    if outcome.is_err() {
                        self.restart(session);
                        return;
                    }
                    // The stop ended in order: what waited for it runs.
                    let queued = self
                        .sessions
                        .get_mut(session)
                        .filter(|link| !link.pending.values().any(|turn| turn.cancelled.is_some()))
                        .map(|link| std::mem::take(&mut link.queued))
                        .unwrap_or_default();
                    for (editor_id, params) in queued {
                        self.prompt(&editor_id, &params);
                    }
                    return;
                }
                match outcome {
                    Ok(result) => {
                        let stop = result
                            .get("stopReason")
                            .cloned()
                            .unwrap_or(json!("end_turn"));
                        self.respond(&turn.editor_id, &json!({"stopReason": stop}));
                    }
                    Err(error) => self.refuse(&turn.editor_id, error.code, &error.message),
                }
            }
        }
    }

    /// Gives `session` a new process on its folder, with its trust, once
    /// its runtime cannot go on; past [`MAX_RESTARTS`], the session ends.
    fn restart(&mut self, session: &str) {
        let restarts = self
            .sessions
            .get(session)
            .map_or(u32::MAX, |link| link.restarts);
        if restarts >= MAX_RESTARTS {
            return self.end(session);
        }
        let sink = self.children.clone();
        let Some(link) = self.sessions.get_mut(session) else {
            return;
        };
        link.restarts += 1;
        link.phase = Phase::Replacing;
        link.out = None;
        let unanswered: Vec<Value> = link
            .pending
            .drain()
            .map(|(_, turn)| turn.editor_id)
            .collect();
        let generation = link.generation;
        let owner = session.to_string();
        let process = link.process.take();
        // The old process stops on a thread of its own, then says so: the
        // new one starts once the folder is free (its step timeline).
        if let Ok(handle) = std::thread::Builder::new()
            .name("subrosa-acp-engine-replace".into())
            .spawn(move || {
                if let Some(mut process) = process {
                    process.stop();
                }
                let _ = sink.send((owner, generation, Line::Stopped));
            })
        {
            self.stopping.push(handle);
        }
        for editor_id in unanswered {
            self.respond(&editor_id, &json!({"stopReason": "cancelled"}));
        }
        self.asked.retain(|_, asked| asked.session != session);
    }

    fn child_notification(&mut self, session: &str, method: &str, params: &Value) {
        // What the session's process spent so far (only it writes this:
        // it drops any such line of the runtime's).
        if method == policy::SPENT_METHOD {
            if let (Some(link), Some(usd)) = (
                self.sessions.get_mut(session),
                params.get("usd").and_then(Value::as_f64),
            ) {
                if usd.is_finite() && usd > link.spent_usd {
                    link.spent_usd = usd;
                }
            }
            return;
        }
        if method != "session/update" {
            return;
        }
        let Some(target) = self.route(session, params) else {
            return;
        };
        if let Some(link) = self.sessions.get_mut(&target) {
            link.announced.extend(policy::announced_commands(params));
        }
        if let Some(relayed) = policy::relayed_update(params) {
            self.say(&wire::notification(
                "session/update",
                &policy::as_editor_session(&relayed, &target),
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
            return reply(
                self,
                wire::respond(
                    id,
                    &policy::answered(policy::child_refusal(), policy::AnsweredBy::Classifier),
                ),
            );
        };
        let Some((mut asked, allowed)) = policy::editor_permission(params, &target) else {
            return reply(
                self,
                wire::respond(
                    id,
                    &policy::answered(policy::child_refusal(), policy::AnsweredBy::Classifier),
                ),
            );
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
                reply(
                    self,
                    wire::respond(
                        id,
                        &policy::answered(policy::child_refusal(), policy::AnsweredBy::Classifier),
                    ),
                );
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

    fn fail_opening(&mut self, session: &str, editor_id: Option<Value>) {
        self.fail_opening_saying(
            session,
            editor_id,
            "The session's Sub Rosa process could not open it; its log is in the CLI's folder.",
        );
    }

    /// [`Self::fail_opening`] with the sentence the editor is told.
    fn fail_opening_saying(&mut self, session: &str, editor_id: Option<Value>, said: &str) {
        match editor_id {
            Some(editor_id) => {
                self.close(session);
                self.sessions.remove(session);
                self.refuse(&editor_id, INTERNAL_ERROR, said);
            }
            // A replacement that could not open: the session ends.
            None => self.end(session),
        }
    }

    /// A session's process ended, or spoke out of the protocol.
    fn end(&mut self, session: &str) {
        let Some(link) = self.sessions.get_mut(session) else {
            return;
        };
        let was = std::mem::replace(&mut link.phase, Phase::Ended);
        if let Some(pid) = link.process.as_ref().and_then(|process| process.pid()) {
            eprintln!("The process {pid} of session {session} ended.");
        }
        let pending: Vec<Value> = link
            .pending
            .drain()
            .map(|(_, turn)| turn.editor_id)
            .chain(link.queued.drain(..).map(|(id, _)| id))
            .collect();
        self.close(session);
        self.asked.retain(|_, asked| asked.session != session);
        match was {
            Phase::Initializing {
                editor_id: Some(editor_id),
                ..
            }
            | Phase::Opening {
                editor_id: Some(editor_id),
                ..
            } => {
                self.sessions.remove(session);
                self.refuse(
                    &editor_id,
                    INTERNAL_ERROR,
                    "The session's Sub Rosa process ended before the session opened.",
                );
            }
            Phase::Ended => {}
            _ => {
                let ended = policy::ended_note();
                self.note(session, &ended);
                for id in pending {
                    self.refuse(&id, INTERNAL_ERROR, &ended);
                }
            }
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
                link.send(wire::respond(
                    &asked.child_id,
                    &policy::answered(policy::child_refusal(), policy::AnsweredBy::Policy),
                ));
            }
            self.note(&asked.session, &policy::deadline_note(deadline));
        }
        // A stopped turn the runtime never ended: its process is replaced.
        let stuck: Vec<String> = self
            .sessions
            .iter()
            .filter(|(_, link)| {
                link.pending.values().any(|turn| {
                    turn.cancelled
                        .is_some_and(|at| at.elapsed() >= self.config.cancel_grace)
                })
            })
            .map(|(session, _)| session.clone())
            .collect();
        for session in stuck {
            self.restart(&session);
        }
        let handshake = self.config.handshake;
        let stuck: Vec<(String, Option<Value>)> = self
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
            self.fail_opening(&session, editor_id);
        }
    }
}

/// A new session's id: 16 random bytes, in hex.
#[must_use]
pub(crate) fn new_session_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}
