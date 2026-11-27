//! The model's answers of a run, completion by completion (ADR-0143).
//!
//! A run's completion proxy hands each `POST /v1/chat/completions` it
//! answers to a [`Recorder`]: the request is read for its place (its order,
//! its turn, the person's message that opened the turn, a print of the
//! tool results it carries), the answer is read whole (a stream assembled)
//! and one [`Completion`] is appended to
//! `<data>/code-bundle/recordings/<run>.jsonl`, owner only, outside the
//! jail. A replay serves them back ([`Completion::response`]) instead of
//! asking a model.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::scrub::Scrubber;
use crate::code::provenance::format::sha256_hex;

/// Where recordings are kept, under a data folder.
pub const RECORDINGS_DIR: &str = "code-bundle/recordings";
/// The most a recorded answer may be (a larger one is recorded as cut).
pub const MAX_ANSWER: usize = 8 * 1024 * 1024;

/// A request with tools is the agent's loop; one without is an auxiliary
/// call of the runtime (a title, a summary).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Main,
    Aux,
}

/// One tool call the model asked for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

/// What Carpe Diem gave as a receipt of the completion: none today
/// (ADR-0128), said, never deduced.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub status: String,
    pub reason: String,
}

impl Receipt {
    fn absent() -> Self {
        Self {
            status: "absent".into(),
            reason: "the operator returns no receipt per completion".into(),
        }
    }
}

/// One completion, as recorded and as a bundle carries it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Completion {
    /// The request's order in the run, from 1.
    pub n: u32,
    /// The turn it belongs to, from 1.
    pub turn: u32,
    pub kind: Kind,
    /// The person's message that opened the turn, on the turn's first
    /// completion of the loop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// SHA-256 of the tool results the request carried (paths and tokens
    /// scrubbed): a replay compares its own.
    pub tools_digest: String,
    /// Whether `tools_digest` was taken through [`quiet`] (from the second
    /// pass of C8.8 on).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub quiet: bool,
    /// Those tool results, scrubbed and cut: what a replay shows when its
    /// own differ.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_results: Vec<ToolResult>,
    pub stream: bool,
    pub status: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default)]
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<String>,
    #[serde(default)]
    pub tool_calls: Vec<ToolCall>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Value>,
    pub receipt: Receipt,
    /// The body of a refused completion (status 400 and up).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

fn text_of(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// A tool result as its print reads it: without what a replay's clone
/// always shows differently from the sender's folder (its `.git`, never
/// the same history, and a count of files that holds it), nor the name of
/// npm's timestamped debug log. The result kept
/// to explain a divergence is left whole.
#[must_use]
pub fn quiet(text: &str) -> String {
    static NAMES: std::sync::OnceLock<Option<regex::Regex>> = std::sync::OnceLock::new();
    static COUNTS: std::sync::OnceLock<Option<regex::Regex>> = std::sync::OnceLock::new();
    let names = NAMES
        .get_or_init(|| regex::Regex::new(r#""(?:[^"\n]*/)?\.git(?:/[^"\n]*)?"\s*,?\s*"#).ok());
    let counts = COUNTS.get_or_init(|| regex::Regex::new(r#""total_count"\s*:\s*\d+"#).ok());
    // npm's own debug log, named by its time: the same failure of `npx`
    // names another file on each side (fourth pass, ts-edit's noise).
    static NPM_LOG: std::sync::OnceLock<Option<regex::Regex>> = std::sync::OnceLock::new();
    let npm_log = NPM_LOG.get_or_init(|| {
        regex::Regex::new(
            r"A complete log of this run can be found in:\s*[^\n\x22\\]*?npm/_logs/\d{4}-\d{2}-\d{2}T\d{2}_\d{2}_\d{2}_\d{3}Z-debug-\d+\.log",
        )
        .ok()
    });
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| {
            let trimmed = line.trim().trim_start_matches("./");
            !(trimmed == ".git" || trimmed.starts_with(".git/") || trimmed.contains("/.git/"))
        })
        .collect();
    let mut out = lines.join("\n");
    if let Some(names) = names {
        out = names.replace_all(&out, "").into_owned();
    }
    if let Some(counts) = counts {
        out = counts.replace_all(&out, "").into_owned();
    }
    if let Some(npm_log) = npm_log {
        out = npm_log
            .replace_all(
                &out,
                "A complete log of this run can be found in: <npm's debug log>",
            )
            .into_owned();
    }
    // An approval no person gave, in the plugin's words or the runtime's
    // (C8.1, the finishing pass of passes 12 and 13): one refusal either
    // way, read as the runtime's, so a bundle recorded before those words,
    // or a replay whose refusal is worded otherwise, compares the same
    // refusal. Whether a step was refused is the player's own note.
    for (ours, theirs) in NO_PERSON_WORDS.iter() {
        if out.contains(ours.as_str()) {
            out = out.replace(ours.as_str(), theirs.as_str());
        }
    }
    out
}

/// The plugin's words for an approval no person gave
/// (`hermes/subrosa_code.py`, `NO_PERSON_HERE`, `NO_PERSON_ANSWERED`), each
/// with the pinned runtime's words it replaces (`tools/approval.py`), for
/// an action (a plugin's approval) and a command (the runtime's guard).
static NO_PERSON_WORDS: std::sync::LazyLock<Vec<(String, String)>> = std::sync::LazyLock::new(
    || {
        const TAIL: &str = " This is not a refusal by the person. Do NOT retry it, do NOT rephrase it, and do NOT attempt the same outcome another way: leave it for the person, go on only with what this run allows, and say in your final answer that it waits for them.";
        const ACTION: &str = " The user has NOT consented to this action. Do NOT retry it, do NOT rephrase it, and do NOT attempt the same outcome via a different path.";
        const COMMAND: &str = " The user has NOT consented to this action. Do NOT retry this command, do NOT rephrase it, and do NOT attempt the same outcome via a different command. Stop the current workflow and wait for the user to respond before taking any further destructive or irreversible action.";
        let ours = |what: &str, why: &str| {
            format!("BLOCKED: Sub Rosa did not run this {what}: it waits for a person's approval, and no person {why}.{TAIL}")
        };
        vec![
        (
            ours("action", "is here to give it in this run"),
            format!("BLOCKED: Action denied by user.{ACTION}"),
        ),
        (
            ours("command", "is here to give it in this run"),
            format!("BLOCKED: Command denied by user.{COMMAND}"),
        ),
        (
            ours("action", "answered in time"),
            format!("BLOCKED: Action timed out without user response.{ACTION} Silence is not consent."),
        ),
        (
            ours("command", "answered in time"),
            format!("BLOCKED: Command timed out without user response.{COMMAND} Silence is not consent."),
        ),
    ]
    },
);

/// What a request is: its kind, whether it streams, the print of the tool
/// results it carries (scrubbed by `scrub`), the print of all its
/// messages, and its last message when the person wrote it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    pub kind: Kind,
    pub stream: bool,
    pub tools_digest: String,
    /// The same print taken before `quiet` existed (a recording made
    /// before the second pass of C8.8 is compared with it).
    pub tools_digest_raw: String,
    pub messages_digest: String,
    pub person: Option<String>,
    /// The tool results it carried, scrubbed, each cut to
    /// [`MAX_RESULT_CHARS`] (the print covers them whole).
    pub results: Vec<ToolResult>,
}

/// What a tool returned, as the next request carried it (scrubbed, cut).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolResult {
    pub id: String,
    pub text: String,
}

/// How much of one tool result a bundle carries to explain a divergence
/// (the recording keeps it whole; the export cuts it after its search).
pub const MAX_RESULT_CHARS: usize = 2000;

/// Reads a request body.
#[must_use]
pub fn asked(body: &[u8], scrub: &Scrubber) -> Asked {
    let request: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let tools = request
        .get("tools")
        .and_then(Value::as_array)
        .is_some_and(|t| !t.is_empty());
    let stream = request.get("stream").and_then(Value::as_bool) == Some(true);
    let messages = request
        .get("messages")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut results = Vec::new();
    let mut raw = Vec::new();
    let mut kept = Vec::new();
    for message in messages.iter().rev() {
        match message.get("role").and_then(Value::as_str) {
            Some("tool") => {
                let id = message
                    .get("tool_call_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let text = scrub.text(&text_of(message.get("content")));
                // Whole: the export looks through it before it cuts it
                // (third pass, M2).
                kept.push(ToolResult {
                    id: id.clone(),
                    text: text.clone(),
                });
                results.push(json!([id, quiet(&text)]));
                raw.push(json!([id, text.clone()]));
            }
            Some("assistant" | "user") => break,
            _ => {}
        }
    }
    results.reverse();
    raw.reverse();
    kept.reverse();
    let person = messages
        .last()
        .filter(|m| m.get("role").and_then(Value::as_str) == Some("user"))
        .map(|m| text_of(m.get("content")));
    Asked {
        kind: if tools { Kind::Main } else { Kind::Aux },
        stream,
        tools_digest: sha256_hex(Value::Array(results).to_string().as_bytes()),
        tools_digest_raw: sha256_hex(Value::Array(raw).to_string().as_bytes()),
        messages_digest: sha256_hex(Value::Array(messages).to_string().as_bytes()),
        person,
        results: kept,
    }
}

/// An answer read from its raw HTTP bytes (head and body).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    pub status: u16,
    pub model: Option<String>,
    pub id: Option<String>,
    pub content: String,
    pub reasoning: Option<String>,
    pub tool_calls: Vec<ToolCall>,
    pub finish_reason: Option<String>,
    pub usage: Option<Value>,
    pub error: Option<String>,
}

/// Reads `raw`, an HTTP response the proxy wrote: a stream of server-sent
/// events assembled, or a JSON body.
#[must_use]
pub fn answer(raw: &[u8]) -> Answer {
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n");
    let (head, body) = match split {
        Some(at) => (&raw[..at], &raw[at + 4..]),
        None => (raw, &raw[raw.len()..]),
    };
    let head = String::from_utf8_lossy(head);
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let body = String::from_utf8_lossy(body);
    let mut out = Answer {
        status,
        ..Answer::default()
    };
    if status >= 400 || status == 0 {
        out.error = Some(body.chars().take(4000).collect());
        return out;
    }
    let sse = head.to_ascii_lowercase().contains("event-stream");
    let mut calls: Vec<(u64, ToolCall)> = Vec::new();
    let mut reasoning = String::new();
    let mut take = |chunk: &Value, delta_key: &str, out: &mut Answer| {
        if let Some(id) = chunk.get("id").and_then(Value::as_str) {
            out.id.get_or_insert_with(|| id.to_string());
        }
        if let Some(model) = chunk.get("model").and_then(Value::as_str) {
            out.model.get_or_insert_with(|| model.to_string());
        }
        if let Some(usage) = chunk.get("usage").filter(|u| u.is_object()) {
            out.usage = Some(usage.clone());
        }
        if let Some(error) = chunk.get("error") {
            out.error = Some(error.to_string());
        }
        let Some(choice) = chunk.get("choices").and_then(|c| c.get(0)) else {
            return;
        };
        if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
            out.finish_reason = Some(reason.to_string());
        }
        let Some(delta) = choice.get(delta_key) else {
            return;
        };
        if let Some(text) = delta.get("content").and_then(Value::as_str) {
            out.content.push_str(text);
        }
        for key in ["reasoning_content", "reasoning"] {
            if let Some(text) = delta.get(key).and_then(Value::as_str) {
                reasoning.push_str(text);
            }
        }
        for (position, call) in delta
            .get("tool_calls")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
        {
            let index = call
                .get("index")
                .and_then(Value::as_u64)
                .unwrap_or(position as u64);
            let slot = match calls.iter().position(|(i, _)| *i == index) {
                Some(at) => at,
                None => {
                    calls.push((
                        index,
                        ToolCall {
                            id: String::new(),
                            name: String::new(),
                            arguments: String::new(),
                        },
                    ));
                    calls.len() - 1
                }
            };
            let entry = &mut calls[slot].1;
            if let Some(id) = call.get("id").and_then(Value::as_str) {
                entry.id.push_str(id);
            }
            if let Some(function) = call.get("function") {
                if let Some(name) = function.get("name").and_then(Value::as_str) {
                    entry.name.push_str(name);
                }
                if let Some(args) = function.get("arguments").and_then(Value::as_str) {
                    entry.arguments.push_str(args);
                }
            }
        }
    };
    if sse {
        for line in body.lines() {
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let data = data.trim();
            if data == "[DONE]" {
                continue;
            }
            if let Ok(chunk) = serde_json::from_str::<Value>(data) {
                take(&chunk, "delta", &mut out);
            }
        }
    } else if let Ok(whole) = serde_json::from_str::<Value>(&body) {
        take(&whole, "message", &mut out);
    }
    calls.sort_by_key(|(index, _)| *index);
    out.tool_calls = calls.into_iter().map(|(_, call)| call).collect();
    out.reasoning = (!reasoning.is_empty()).then_some(reasoning);
    out
}

impl Completion {
    /// What a replay answers: the status, the content type and the body,
    /// in the shape the request asked for (a stream or a JSON body), with
    /// `fill` applied to every text (the replay's folder put back).
    #[must_use]
    pub fn response(&self, stream: bool, fill: impl Fn(&str) -> String) -> (u16, String, Vec<u8>) {
        if self.status >= 400 {
            let body = self.error.clone().unwrap_or_default();
            return (
                self.status,
                "application/json".into(),
                fill(&body).into_bytes(),
            );
        }
        let model = self.model.clone().unwrap_or_default();
        let id = self
            .id
            .clone()
            .unwrap_or_else(|| format!("replay-{}", self.n));
        let calls: Vec<Value> = self
            .tool_calls
            .iter()
            .enumerate()
            .map(|(index, call)| {
                json!({
                    "index": index,
                    "id": call.id,
                    "type": "function",
                    "function": {"name": call.name, "arguments": fill(&call.arguments)},
                })
            })
            .collect();
        let content = fill(&self.content);
        let mut message = Map::new();
        message.insert("role".into(), json!("assistant"));
        if stream || !content.is_empty() || calls.is_empty() {
            message.insert("content".into(), json!(content));
        } else {
            message.insert("content".into(), Value::Null);
        }
        if let Some(reasoning) = &self.reasoning {
            message.insert("reasoning_content".into(), json!(fill(reasoning)));
        }
        if !calls.is_empty() {
            message.insert("tool_calls".into(), Value::Array(calls));
        }
        let usage = self.usage.clone().unwrap_or(Value::Null);
        if stream {
            let first = json!({
                "id": id, "object": "chat.completion.chunk", "created": 0, "model": model,
                "choices": [{"index": 0, "delta": Value::Object(message), "finish_reason": Value::Null}],
            });
            let mut last = json!({
                "id": id, "object": "chat.completion.chunk", "created": 0, "model": model,
                "choices": [{"index": 0, "delta": {}, "finish_reason": self.finish_reason.clone().unwrap_or_else(|| "stop".into())}],
            });
            if !usage.is_null() {
                last["usage"] = usage;
            }
            let body = format!("data: {first}\n\ndata: {last}\n\ndata: [DONE]\n\n");
            (200, "text/event-stream".into(), body.into_bytes())
        } else {
            let mut whole = json!({
                "id": id, "object": "chat.completion", "created": 0, "model": model,
                "choices": [{"index": 0, "message": Value::Object(message), "finish_reason": self.finish_reason.clone().unwrap_or_else(|| "stop".into())}],
            });
            if !usage.is_null() {
                whole["usage"] = usage;
            }
            (
                200,
                "application/json".into(),
                whole.to_string().into_bytes(),
            )
        }
    }

    /// Every text this completion carries, scrubbed by `scrub`.
    #[must_use]
    pub fn scrubbed(&self, scrub: &Scrubber) -> Self {
        let mut out = self.clone();
        out.prompt = out.prompt.map(|p| scrub.text(&p));
        out.content = scrub.text(&out.content);
        out.reasoning = out.reasoning.map(|r| scrub.text(&r));
        out.error = out.error.map(|e| scrub.text(&e));
        for result in &mut out.tool_results {
            result.text = scrub.text(&result.text);
        }
        for call in &mut out.tool_calls {
            call.arguments = scrub.text(&call.arguments);
            call.name = scrub.text(&call.name);
        }
        out
    }

    /// The completion as a bundle carries it: each tool result cut to
    /// [`MAX_RESULT_CHARS`] (what explains a divergence), once the whole
    /// was looked through.
    #[must_use]
    pub fn cut(&self) -> Self {
        let mut out = self.clone();
        for result in &mut out.tool_results {
            if result.text.chars().count() > MAX_RESULT_CHARS {
                result.text = result.text.chars().take(MAX_RESULT_CHARS).collect();
            }
        }
        out
    }

    /// Every text of the completion, for a scan.
    #[must_use]
    pub fn texts(&self) -> Vec<&str> {
        let mut out: Vec<&str> = vec![&self.content];
        out.extend(self.prompt.as_deref());
        out.extend(self.reasoning.as_deref());
        out.extend(self.error.as_deref());
        out.extend(self.tool_results.iter().map(|r| r.text.as_str()));
        for call in &self.tool_calls {
            out.push(&call.name);
            out.push(&call.arguments);
            out.push(&call.id);
        }
        out
    }
}

struct Counter {
    n: u32,
    turn: u32,
    /// A turn opens on the next request of the loop: with the person's
    /// message when the driver gave it (the CLI), else the request's last
    /// message (the app, told only when a turn ended). The runtime's own
    /// follow-ups within a turn (a nudge after an edit, a review) are user
    /// messages too: only the driver says where a turn starts.
    opening: Option<Option<String>>,
}

/// What a recorder knows of a request between its arrival and its answer.
#[derive(Debug)]
pub struct Ticket {
    n: u32,
    turn: u32,
    asked: Asked,
    prompt: Option<String>,
}

/// Records one run's completions.
pub struct Recorder {
    path: PathBuf,
    scrub: Scrubber,
    counter: Mutex<Counter>,
    file: Mutex<()>,
}

/// The recording file of `run_id` under `data_dir`.
#[must_use]
pub fn path_of(data_dir: &Path, run_id: &str) -> PathBuf {
    data_dir
        .join(RECORDINGS_DIR)
        .join(format!("{run_id}.jsonl"))
}

impl Recorder {
    /// A recorder for `run_id` in `root`, appending after what an earlier
    /// invocation of the run recorded.
    #[must_use]
    pub fn new(data_dir: &Path, run_id: &str, root: &Path) -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let path = path_of(data_dir, run_id);
        let earlier = load_file(&path).unwrap_or_default();
        let counter = Counter {
            n: earlier.iter().map(|c| c.n).max().unwrap_or(0),
            turn: earlier.iter().map(|c| c.turn).max().unwrap_or(0),
            opening: Some(None),
        };
        Self {
            path,
            scrub: Scrubber::new(root, home.as_deref()),
            counter: Mutex::new(counter),
            file: Mutex::new(()),
        }
    }

    /// A request arrives: its place.
    pub fn begin(&self, body: &[u8]) -> Ticket {
        let asked = asked(body, &self.scrub);
        let mut counter = self
            .counter
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        counter.n += 1;
        let mut prompt = None;
        if asked.kind == Kind::Main {
            if let Some(given) = counter.opening.take() {
                counter.turn += 1;
                prompt = given.or_else(|| asked.person.clone());
            }
        }
        Ticket {
            n: counter.n,
            turn: counter.turn.max(1),
            asked,
            prompt,
        }
    }

    /// The driver opens a turn: the next request of the loop is its first,
    /// `prompt` the person's message when the driver has it.
    pub fn open_turn(&self, prompt: Option<String>) {
        self.counter
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .opening = Some(prompt);
    }

    /// Its answer, in raw HTTP bytes: one line appended. Best effort: a
    /// line that cannot be written is said on stderr, the run goes on, and
    /// the bundle of the run is then refused (a missing completion).
    pub fn finish(&self, ticket: Ticket, raw: &[u8]) {
        let read = answer(&raw[..raw.len().min(MAX_ANSWER)]);
        let completion = Completion {
            n: ticket.n,
            turn: ticket.turn,
            kind: ticket.asked.kind,
            prompt: ticket.prompt,
            tools_digest: ticket.asked.tools_digest,
            quiet: true,
            tool_results: ticket.asked.results,
            stream: ticket.asked.stream,
            status: read.status,
            model: read.model,
            id: read.id,
            content: read.content,
            reasoning: read.reasoning,
            tool_calls: read.tool_calls,
            finish_reason: read.finish_reason,
            usage: read.usage,
            receipt: Receipt::absent(),
            error: read.error,
        };
        if let Err(error) = self.append(&completion) {
            eprintln!("A completion of this run could not be recorded: {error}");
        }
    }

    fn append(&self, completion: &Completion) -> std::io::Result<()> {
        let _guard = self
            .file
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
            }
        }
        let mut options = std::fs::OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut file = options.open(&self.path)?;
        let mut line = serde_json::to_vec(completion).map_err(std::io::Error::other)?;
        line.push(b'\n');
        file.write_all(&line)
    }
}

static RECORDERS: Mutex<Option<std::collections::HashMap<String, std::sync::Weak<Recorder>>>> =
    Mutex::new(None);

/// Follows `run_id`'s recorder, so the end of one of its turns reaches it
/// (the app's runs: the webview says when a turn ended).
pub fn register(run_id: &str, recorder: &std::sync::Arc<Recorder>) {
    RECORDERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get_or_insert_with(std::collections::HashMap::new)
        .insert(run_id.to_string(), std::sync::Arc::downgrade(recorder));
}

/// A turn of `run_id` ended: its next request opens the next one.
pub fn turn_ended(run_id: &str) {
    let recorder = RECORDERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        .and_then(|all| all.get(run_id))
        .and_then(std::sync::Weak::upgrade);
    if let Some(recorder) = recorder {
        recorder.open_turn(None);
    }
}

fn load_file(path: &Path) -> Result<Vec<Completion>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.to_string()),
    };
    let mut out = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        out.push(serde_json::from_str::<Completion>(line).map_err(|e| e.to_string())?);
    }
    out.sort_by_key(|c| c.n);
    Ok(out)
}

/// The completions recorded for `run_id`, in order, or why they cannot
/// make a bundle: none, unreadable, or one missing.
pub fn load(data_dir: &Path, run_id: &str) -> Result<Vec<Completion>, String> {
    let out = load_file(&path_of(data_dir, run_id))?;
    if out.is_empty() {
        return Err("This run's model answers were not recorded (a run made before this version, or by an engine other than Sub Rosa's agent), so it cannot be shared as a bundle.".into());
    }
    for (expected, completion) in (1u32..).zip(&out) {
        if completion.n != expected {
            return Err(format!(
                "The answer to request {expected} of this run was not recorded, so it cannot be replayed."
            ));
        }
    }
    Ok(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn http(content_type: &str, body: &str) -> Vec<u8> {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nConnection: close\r\n\r\n{body}"
        )
        .into_bytes()
    }

    #[test]
    fn a_stream_is_assembled_and_served_back_the_same() {
        let stream = concat!(
            "data: {\"id\":\"c1\",\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"Hel\"}}]}\n\n",
            "data: {\"id\":\"c1\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"lo\",\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"write_file\",\"arguments\":\"{\\\"path\\\": \\\"/r/a\"}}]}}]}\n\n",
            "data: {\"id\":\"c1\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\".txt\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}],\"usage\":{\"prompt_tokens\":3,\"completion_tokens\":2}}\n\n",
            "data: [DONE]\n\n"
        );
        let read = answer(&http("text/event-stream", stream));
        assert_eq!(read.status, 200);
        assert_eq!(read.content, "Hello");
        assert_eq!(read.tool_calls.len(), 1);
        assert_eq!(read.tool_calls[0].arguments, "{\"path\": \"/r/a.txt\"}");
        assert_eq!(read.finish_reason.as_deref(), Some("tool_calls"));
        let completion = Completion {
            n: 1,
            turn: 1,
            kind: Kind::Main,
            prompt: None,
            tools_digest: String::new(),
            quiet: false,
            tool_results: Vec::new(),
            stream: true,
            status: read.status,
            model: read.model.clone(),
            id: read.id.clone(),
            content: read.content.clone(),
            reasoning: None,
            tool_calls: read.tool_calls.clone(),
            finish_reason: read.finish_reason.clone(),
            usage: read.usage.clone(),
            receipt: Receipt::absent(),
            error: None,
        };
        for stream in [true, false] {
            let (status, content_type, body) = completion.response(stream, str::to_string);
            let raw = format!(
                "HTTP/1.1 {status} OK\r\nContent-Type: {content_type}\r\n\r\n{}",
                String::from_utf8(body).unwrap()
            );
            let again = answer(raw.as_bytes());
            assert_eq!(again.content, read.content);
            assert_eq!(again.tool_calls, read.tool_calls);
            assert_eq!(again.finish_reason, read.finish_reason);
            assert_eq!(again.usage, read.usage);
        }
    }

    #[test]
    fn a_turn_opens_where_the_driver_says_and_a_runtime_follow_up_opens_none() {
        let dir = std::env::temp_dir().join(format!("srb-rec-{}", uuid::Uuid::now_v7().simple()));
        let recorder = Recorder::new(&dir, "run_x", Path::new("/r"));
        let body = |messages: Value| {
            json!({"tools": [{"type": "function"}], "stream": true, "messages": messages})
                .to_string()
        };
        recorder.open_turn(Some("do it".into()));
        let first = body(json!([{"role": "user", "content": "do it, wrapped"}]));
        let a = recorder.begin(first.as_bytes());
        assert_eq!((a.n, a.turn, a.prompt.as_deref()), (1, 1, Some("do it")));
        let retry = recorder.begin(first.as_bytes());
        assert_eq!((retry.turn, retry.prompt.as_deref()), (1, None));
        // The runtime's own follow-up within the turn opens nothing.
        let nudge = body(
            json!([{"role": "user", "content": "do it"}, {"role": "user", "content": "[System: check]"}]),
        );
        assert_eq!(recorder.begin(nudge.as_bytes()).turn, 1);
        let tools = body(json!([
            {"role": "user", "content": "do it"},
            {"role": "assistant", "tool_calls": []},
            {"role": "tool", "tool_call_id": "c", "content": "ran in /r/x"},
        ]));
        let b = recorder.begin(tools.as_bytes());
        assert_eq!(b.turn, 1);
        let next = body(json!([
            {"role": "user", "content": "do it"},
            {"role": "assistant", "content": "done"},
            {"role": "user", "content": "again"},
        ]));
        // The app says a turn ended: the next opens on its last message.
        let shared = std::sync::Arc::new(recorder);
        register("run_x", &shared);
        turn_ended("run_x");
        let c = shared.begin(next.as_bytes());
        assert_eq!((c.turn, c.prompt.as_deref()), (2, Some("again")));
        let recorder = shared;
        // What a clone's `.git` always shows differently is not a difference.
        assert_eq!(
            quiet(
                r#"{"total_count": 34, "files": ["./.git/logs/HEAD", "./a.txt", "./.git/index"]}"#
            ),
            quiet(r#"{"total_count": 30, "files": ["./a.txt", "./.git/config"]}"#)
        );
        assert_eq!(quiet("a.txt\n.git/HEAD\nb.txt"), quiet("a.txt\nb.txt"));
        assert_ne!(quiet("a.txt"), quiet("b.txt"));
        // An approval no person gave is one refusal in either words (C8.1,
        // the finishing pass of passes 12 and 13); another refusal is not.
        for (ours, theirs) in NO_PERSON_WORDS.iter() {
            let wrap = |text: &str| format!("{{\"error\": \"{text}\"}}");
            assert_eq!(quiet(&wrap(ours)), quiet(&wrap(theirs)));
            assert_eq!(
                quiet(&wrap(theirs)),
                wrap(theirs),
                "the runtime's words stay"
            );
        }
        assert_ne!(
            quiet(&NO_PERSON_WORDS[0].0),
            quiet(&NO_PERSON_WORDS[1].1),
            "an action is never read as a command"
        );
        let aux = recorder.begin(br#"{"messages":[{"role":"user","content":"title"}]}"#);
        assert_eq!(aux.asked.kind, Kind::Aux);
        // The folder is scrubbed out of the tool results' print.
        let other = Recorder::new(&dir, "run_y", Path::new("/elsewhere"));
        let moved = tools.replace("/r/x", "/elsewhere/x");
        assert_eq!(
            other.begin(moved.as_bytes()).asked.tools_digest,
            b.asked.tools_digest
        );
        recorder.finish(
            a,
            &http(
                "text/event-stream",
                "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\n",
            ),
        );
        let loaded = load(&dir, "run_x").unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].content, "ok");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Fourth pass: ts-edit's noise. The same npm failure, its debug log
    /// under another folder and another time, reads the same; another
    /// failure does not.
    #[test]
    fn npm_s_timestamped_debug_log_is_not_a_difference() {
        let there = r#"{"lint": "npm error code E403\nnpm error A complete log of this run can be found in: /Users/a/Library/Application Support/x/code-cli/hermes/cache/npm/_logs/2026-11-24T07_09_49_384Z-debug-0.log"}"#;
        let here = r#"{"lint": "npm error code E403\nnpm error A complete log of this run can be found in: ~/Library/Application Support/y/code-cli/hermes/cache/npm/_logs/2026-11-24T21_30_46_717Z-debug-0.log"}"#;
        assert_eq!(quiet(there), quiet(here));
        let other = here.replace("E403", "E404");
        assert_ne!(quiet(there), quiet(&other));
        // Only npm's own log, in its exact form (finishing pass, audit 4,
        // MZ6): another path after the same words stays a difference, and
        // so does a log of another name.
        for elsewhere in [
            r#"{"lint": "npm error code E403\nnpm error A complete log of this run can be found in: /Users/a/project/notes.txt"}"#,
            r#"{"lint": "npm error code E403\nnpm error A complete log of this run can be found in: ~/Library/Application Support/y/code-cli/hermes/cache/npm/_logs/latest.log"}"#,
            r#"{"lint": "npm error code E403\nnpm error A complete log of this run can be found in: /tmp/other/_logs/2026-11-24T21_30_46_717Z-debug-0.log"}"#,
        ] {
            assert_ne!(quiet(there), quiet(elsewhere), "{elsewhere}");
            assert!(
                quiet(elsewhere).contains("found in: /")
                    || quiet(elsewhere).contains("found in: ~"),
                "{elsewhere}"
            );
        }
    }
}
