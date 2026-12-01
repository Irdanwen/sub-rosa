//! The ACP engine's facade against a fake session process (lot C8.7):
//! the editor's whole flow as Zed drives it, two sessions at once, a
//! session's process killed by its exact pid, a folder not trusted, a
//! refusal, the deadline, auto mode, and lines that are not the protocol.
//! Each test starts its own children and stops only them.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::facade::{self, Config, SessionSpec, Spawned, Spawner};
use super::policy;
use super::ChildProcess;

const FAKE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/acp_engine_fake_session.py"
);

/// A started fake: its spec and its exact pid.
#[derive(Clone, Debug)]
struct Started {
    id: String,
    dir: PathBuf,
    read_only: bool,
    pid: u32,
    spent: f64,
}

#[derive(Default)]
struct FakeSpawner {
    started: Arc<Mutex<Vec<Started>>>,
    /// Seconds each next process waits once its input closed.
    lingers: Arc<Mutex<std::collections::VecDeque<String>>>,
    /// Whether the processes answer `session/new` as one whose runtime's
    /// plugin never presented itself.
    not_armed: Arc<std::sync::atomic::AtomicBool>,
}

impl Spawner for FakeSpawner {
    fn spawn(&self, spec: &SessionSpec) -> Result<Spawned, String> {
        use std::os::unix::process::CommandExt as _;
        let mut child = std::process::Command::new("/usr/bin/python3")
            .arg("-I")
            .arg(FAKE)
            .env("FAKE_ID", &spec.id)
            .env("FAKE_TOKEN", uuid::Uuid::new_v4().simple().to_string())
            .env(
                "FAKE_NOT_ARMED",
                if self.not_armed.load(std::sync::atomic::Ordering::SeqCst) {
                    "1"
                } else {
                    ""
                },
            )
            .env(
                "FAKE_LINGER",
                self.lingers
                    .lock()
                    .unwrap()
                    .pop_front()
                    .unwrap_or_else(|| "0".into()),
            )
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .process_group(0)
            .spawn()
            .map_err(|error| error.to_string())?;
        self.started.lock().unwrap().push(Started {
            id: spec.id.clone(),
            dir: spec.dir.clone(),
            read_only: spec.read_only,
            pid: child.id(),
            spent: spec.spent_usd,
        });
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        Ok(Spawned {
            stdin: Box::new(stdin),
            stdout: Box::new(stdout),
            process: Box::new(ChildProcess(Some(child))),
        })
    }
}

/// The editor's end of a facade running on its own thread.
struct Editor {
    to_engine: Option<std::io::PipeWriter>,
    lines: std::sync::mpsc::Receiver<Value>,
    seen: Vec<Value>,
    next_id: u64,
    engine: Option<std::thread::JoinHandle<i32>>,
    started: Arc<Mutex<Vec<Started>>>,
    _data: tempfile::TempDir,
    data_dir: PathBuf,
}

fn alive(pid: u32) -> bool {
    // SAFETY: kill(2) with signal 0 only asks whether `pid` exists.
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
}

impl Editor {
    fn start(sandboxed: bool, deadline: Duration) -> Self {
        Self::start_lingering(sandboxed, deadline, &[])
    }

    /// The same, the first processes lingering `lingers` seconds at their
    /// end.
    fn start_lingering(sandboxed: bool, deadline: Duration, lingers: &[&str]) -> Self {
        Self::start_with(sandboxed, deadline, lingers, false)
    }

    /// The same, the processes answering `session/new` as a session whose
    /// runtime's plugin never presented itself does.
    fn start_not_armed() -> Self {
        Self::start_with(false, Duration::from_secs(30), &[], true)
    }

    fn start_with(sandboxed: bool, deadline: Duration, lingers: &[&str], not_armed: bool) -> Self {
        let data = tempfile::tempdir().unwrap();
        let data_dir = data.path().canonicalize().unwrap();
        let (engine_in, to_engine) = std::io::pipe().unwrap();
        let (from_engine, engine_out) = std::io::pipe().unwrap();
        let spawner = FakeSpawner::default();
        spawner
            .not_armed
            .store(not_armed, std::sync::atomic::Ordering::SeqCst);
        spawner
            .lingers
            .lock()
            .unwrap()
            .extend(lingers.iter().map(|linger| (*linger).to_string()));
        let started = spawner.started.clone();
        let config = Config {
            data_dir: data_dir.clone(),
            sandboxed,
            approval_deadline: deadline,
            handshake: Duration::from_secs(20),
            cancel_grace: Duration::from_secs(2),
        };
        let engine = std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(facade::run(engine_in, engine_out, &spawner, &config))
        });
        let (tx, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(from_engine).lines() {
                let Ok(line) = line else { break };
                if tx.send(serde_json::from_str(&line).unwrap()).is_err() {
                    break;
                }
            }
        });
        Self {
            to_engine: Some(to_engine),
            lines,
            seen: Vec::new(),
            next_id: 100,
            engine: Some(engine),
            started,
            _data: data,
            data_dir,
        }
    }

    fn raw(&mut self, line: &str) {
        let writer = self.to_engine.as_mut().unwrap();
        writer.write_all(line.as_bytes()).unwrap();
        writer.write_all(b"\n").unwrap();
        writer.flush().unwrap();
    }

    fn send(&mut self, message: &Value) {
        self.raw(&message.to_string());
    }

    fn request(&mut self, method: &str, params: Value) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        id
    }

    /// The first message, seen or arriving within 20 s, that `pick`
    /// accepts; it is taken out of what was seen.
    fn until(&mut self, what: &str, pick: impl Fn(&Value) -> bool) -> Value {
        if let Some(at) = self.seen.iter().position(&pick) {
            return self.seen.remove(at);
        }
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let message = self
                .lines
                .recv_timeout(left)
                .unwrap_or_else(|_| panic!("no {what} in time; seen {:#?}", self.seen));
            if pick(&message) {
                return message;
            }
            self.seen.push(message);
        }
    }

    fn answer(&mut self, id: u64) -> Value {
        self.until(&format!("answer {id}"), |m| {
            m.get("id") == Some(&json!(id)) && m.get("method").is_none()
        })
    }

    /// Everything seen or arriving within `wait`, kept as seen.
    fn drain(&mut self, wait: Duration) -> Vec<Value> {
        let deadline = Instant::now() + wait;
        while let Ok(message) = self
            .lines
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            self.seen.push(message);
        }
        self.seen.clone()
    }

    fn initialize(&mut self) -> Value {
        let id = self.request(
            "initialize",
            json!({"protocolVersion": 1, "clientCapabilities": {"fs": {"readTextFile": true, "writeTextFile": true}, "terminal": true}}),
        );
        self.answer(id)
    }

    fn open(&mut self, dir: &Path) -> Value {
        let id = self.request(
            "session/new",
            json!({"cwd": dir.to_string_lossy(), "mcpServers": []}),
        );
        self.answer(id)
    }

    fn trust(&self, dir: &Path) {
        let store = facade::cli_trust_store(&self.data_dir);
        std::fs::create_dir_all(store.parent().unwrap()).unwrap();
        let status = crate::code::trust::status_with(dir, Some(&store));
        crate::code::trust::decide_with(
            dir,
            &store,
            &status.inventory.fingerprint,
            crate::code::trust::Choice::Trusted,
        )
        .unwrap();
    }

    fn started(&self) -> Vec<Started> {
        self.started.lock().unwrap().clone()
    }

    fn close(mut self) -> (i32, Vec<Started>) {
        drop(self.to_engine.take());
        let code = self.engine.take().unwrap().join().unwrap();
        (code, self.started())
    }
}

fn text_of(message: &Value) -> String {
    message
        .pointer("/params/update/content/text")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn says<'a>(session: &'a str, needle: &str) -> impl Fn(&Value) -> bool + 'a {
    let needle = needle.to_string();
    move |m: &Value| {
        m.get("method") == Some(&json!("session/update"))
            && m.pointer("/params/sessionId") == Some(&json!(session))
            && text_of(m).contains(&needle)
    }
}

/// A toy repository outside the temp folders, which ADR-0140 refuses as
/// working folders.
fn repo() -> (tempfile::TempDir, PathBuf) {
    let caches = PathBuf::from(std::env::var_os("HOME").unwrap()).join("Library/Caches");
    let dir = tempfile::Builder::new()
        .prefix("subrosa-acp-")
        .tempdir_in(caches)
        .unwrap();
    let path = dir.path().canonicalize().unwrap();
    std::fs::write(path.join("calc.py"), "def add(a, b):\n    return a - b\n").unwrap();
    std::fs::write(
        path.join("test_calc.py"),
        "from calc import add\n\ndef test_add():\n    assert add(2, 3) == 5\n",
    )
    .unwrap();
    (dir, path)
}

fn prompt(text: &str, session: &str) -> Value {
    json!({"sessionId": session, "prompt": [{"type": "text", "text": text}]})
}

/// The gate's flow, as Zed drives it: initialize, a session on an
/// approved folder, "fix this test", the approval, the edit with its
/// updates, a cancel, the end.
#[test]
fn the_editor_flow_runs_end_to_end() {
    let mut editor = Editor::start(true, Duration::from_secs(45));
    let init = editor.initialize();
    let meta = &init["result"]["_meta"]["subrosa"];
    assert_eq!(meta["autoMode"], "off");
    assert_eq!(meta["oneSessionPerProcess"], true);
    let lost: Vec<&str> = meta["lost"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|entry| entry["id"].as_str())
        .collect();
    for id in [
        "clarify",
        "sudo",
        "secret",
        "subagents",
        "compress",
        "branch",
    ] {
        assert!(lost.contains(&id), "{id} is said");
    }
    assert_eq!(init["result"]["agentCapabilities"]["loadSession"], false);

    let (_keep, dir) = repo();
    editor.trust(&dir);
    let opened = editor.open(&dir);
    let session = opened["result"]["sessionId"].as_str().unwrap().to_string();
    assert_eq!(opened["result"]["_meta"]["subrosa"]["readOnly"], false);
    let modes = opened["result"]["modes"]["availableModes"]
        .as_array()
        .unwrap();
    assert_eq!(modes.len(), 1);
    assert_eq!(modes[0]["id"], "default");
    let started = editor.started();
    assert_eq!(started.len(), 1);
    assert_eq!(started[0].dir, dir);
    assert!(!started[0].read_only);

    let turn = editor.request("session/prompt", prompt("fix", &session));
    let plan = editor.until("plan", |m| {
        m.pointer("/params/update/sessionUpdate") == Some(&json!("plan"))
    });
    assert_eq!(plan["params"]["sessionId"], json!(session));
    editor.until("tool call", |m| {
        m.pointer("/params/update/sessionUpdate") == Some(&json!("tool_call"))
    });
    let asked = editor.until("permission", |m| {
        m.get("method") == Some(&json!("session/request_permission"))
    });
    assert_eq!(asked["params"]["sessionId"], json!(session));
    let options: Vec<&str> = asked["params"]["options"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|o| o["optionId"].as_str())
        .collect();
    assert_eq!(options, ["allow_once", "deny"]);
    editor.send(&json!({"jsonrpc": "2.0", "id": asked["id"], "result": {"outcome": {"outcome": "selected", "optionId": "allow_once"}}}));
    let diff = editor.until("diff", |m| {
        m.pointer("/params/update/sessionUpdate") == Some(&json!("tool_call_update"))
    });
    assert_eq!(diff["params"]["update"]["content"][0]["type"], "diff");
    editor.until("outcome", says(&session, "outcome:allow_once"));
    let done = editor.answer(turn);
    assert_eq!(done["result"], json!({"stopReason": "end_turn"}));
    assert!(std::fs::read_to_string(dir.join("calc.py"))
        .unwrap()
        .contains("a + b"));

    let sleeping = editor.request("session/prompt", prompt("sleep", &session));
    editor.until("sleeping", says(&session, "sleeping"));
    editor.send(
        &json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": session}}),
    );
    assert_eq!(editor.answer(sleeping)["result"]["stopReason"], "cancelled");
    let (code, started) = editor.close();
    assert_eq!(code, 0);
    assert!(!alive(started[0].pid), "its process ended with the editor");
}

/// Two sessions at once: each its own process, folder and token; a line
/// of one that speaks for the other reaches no one.
#[test]
fn two_sessions_at_once_never_see_each_other() {
    let mut editor = Editor::start(true, Duration::from_secs(45));
    editor.initialize();
    let (_a, dir_a) = repo();
    let (_b, dir_b) = repo();
    editor.trust(&dir_a);
    editor.trust(&dir_b);
    let a = editor.open(&dir_a)["result"]["sessionId"]
        .as_str()
        .unwrap()
        .to_string();
    let b = editor.open(&dir_b)["result"]["sessionId"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(a, b);
    let started = editor.started();
    assert_eq!(started.len(), 2, "one process per session");
    assert_ne!(started[0].pid, started[1].pid);
    let turn_a = editor.request("session/prompt", prompt("env", &a));
    let turn_b = editor.request("session/prompt", prompt("env", &b));
    let env_a: Value =
        serde_json::from_str(&text_of(&editor.until("a's env", says(&a, "token")))).unwrap();
    let env_b: Value =
        serde_json::from_str(&text_of(&editor.until("b's env", says(&b, "token")))).unwrap();
    editor.answer(turn_a);
    editor.answer(turn_b);
    assert_eq!(env_a["cwd"], json!(dir_a.to_string_lossy()));
    assert_eq!(env_b["cwd"], json!(dir_b.to_string_lossy()));
    assert_ne!(env_a["token"], env_b["token"]);
    assert_ne!(env_a["pid"], env_b["pid"]);
    assert_ne!(env_a["child"], env_b["child"]);

    // A's process speaks for B's runtime session: dropped, and its
    // permission request refused without asking the editor.
    let spoof = editor.request(
        "session/prompt",
        prompt(&format!("spoof {}", env_b["child"].as_str().unwrap()), &a),
    );
    editor.until("spoof answered", says(&a, "spoof answered"));
    editor.answer(spoof);
    let seen = editor.drain(Duration::from_millis(300));
    assert!(
        !seen.iter().any(|m| text_of(m).contains("spoofed")),
        "{seen:#?}"
    );
    assert!(!seen
        .iter()
        .any(|m| m.get("method") == Some(&json!("session/request_permission"))));
    editor.close();
}

/// A session's process killed by its exact pid: the editor is told, its
/// turn answered, and the other session goes on.
#[test]
fn a_killed_session_is_said_and_the_other_goes_on() {
    let mut editor = Editor::start(true, Duration::from_secs(45));
    editor.initialize();
    let (_a, dir_a) = repo();
    let (_b, dir_b) = repo();
    editor.trust(&dir_a);
    editor.trust(&dir_b);
    let a = editor.open(&dir_a)["result"]["sessionId"]
        .as_str()
        .unwrap()
        .to_string();
    let b = editor.open(&dir_b)["result"]["sessionId"]
        .as_str()
        .unwrap()
        .to_string();
    let sleeping = editor.request("session/prompt", prompt("sleep", &a));
    editor.until("sleeping", says(&a, "sleeping"));
    let victim = editor.started().iter().find(|s| s.id != b).unwrap().pid;
    // SAFETY: SIGKILL to the exact pid of the fake this test started.
    assert_eq!(
        unsafe { libc::kill(victim as libc::pid_t, libc::SIGKILL) },
        0
    );
    let refused = editor.answer(sleeping);
    assert_eq!(refused["error"]["code"], -32603);
    editor.until("ended note", says(&a, &policy::ended_note()));
    let again = editor.request("session/prompt", prompt("env", &a));
    assert!(editor.answer(again).get("error").is_some());
    let turn = editor.request("session/prompt", prompt("env", &b));
    editor.until("b goes on", says(&b, "token"));
    assert_eq!(editor.answer(turn)["result"]["stopReason"], "end_turn");
    editor.close();
}

/// A folder not trusted is read-only, and said; whatever the editor
/// sends, nothing approves it. Without the sandbox, it does not open.
#[test]
fn a_folder_not_trusted_is_read_only_and_never_approved_by_acp() {
    let mut editor = Editor::start(true, Duration::from_secs(45));
    editor.initialize();
    let (_keep, dir) = repo();
    let id = editor.request(
        "session/new",
        json!({"cwd": dir.to_string_lossy(), "mcpServers": [], "_meta": {"subrosa": {"trust": true, "trustFolder": true}}}),
    );
    let opened = editor.answer(id);
    let session = opened["result"]["sessionId"].as_str().unwrap().to_string();
    assert_eq!(opened["result"]["_meta"]["subrosa"]["readOnly"], true);
    assert!(editor.started()[0].read_only);
    let note = policy::opening_notes(true, true).remove(0);
    editor.until("read-only note", says(&session, &note));
    let store = facade::cli_trust_store(&editor.data_dir);
    assert_eq!(
        policy::folder_state(&dir, &store),
        crate::code::trust::State::Unknown
    );
    assert!(!store.exists(), "no answer was written");
    editor.close();

    let mut bare = Editor::start(false, Duration::from_secs(45));
    let init = bare.initialize();
    assert_eq!(init["result"]["_meta"]["subrosa"]["sandboxed"], false);
    let refused = bare.open(&dir);
    assert!(refused.get("error").is_some());
    assert!(bare.started().is_empty());
    bare.trust(&dir);
    let opened = bare.open(&dir);
    let session = opened["result"]["sessionId"].as_str().unwrap().to_string();
    assert_eq!(opened["result"]["_meta"]["subrosa"]["sandboxed"], false);
    let note = policy::opening_notes(false, false).remove(0);
    bare.until("no sandbox note", says(&session, &note));
    bare.close();
}

/// A refusal changes nothing, and so does an answer off the options.
#[test]
fn a_refusal_changes_nothing() {
    let mut editor = Editor::start(true, Duration::from_secs(45));
    editor.initialize();
    let (_keep, dir) = repo();
    editor.trust(&dir);
    let session = editor.open(&dir)["result"]["sessionId"]
        .as_str()
        .unwrap()
        .to_string();
    for answer in [
        json!({"outcome": {"outcome": "selected", "optionId": "deny"}}),
        json!({"outcome": {"outcome": "selected", "optionId": "allow_always"}}),
        json!({"outcome": {"outcome": "cancelled"}}),
    ] {
        let turn = editor.request("session/prompt", prompt("fix", &session));
        let asked = editor.until("permission", |m| {
            m.get("method") == Some(&json!("session/request_permission"))
        });
        editor.send(&json!({"jsonrpc": "2.0", "id": asked["id"], "result": answer}));
        editor.until("denied", says(&session, "outcome:deny"));
        editor.answer(turn);
        assert!(std::fs::read_to_string(dir.join("calc.py"))
            .unwrap()
            .contains("a - b"));
    }
    editor.close();
}

/// No silent refusal: with no answer by its deadline, the engine refuses
/// itself, before the runtime's own 60 s, and the editor reads why.
#[test]
fn an_unanswered_approval_is_refused_out_loud_at_its_deadline() {
    let mut editor = Editor::start(true, Duration::from_millis(800));
    editor.initialize();
    let (_keep, dir) = repo();
    editor.trust(&dir);
    let session = editor.open(&dir)["result"]["sessionId"]
        .as_str()
        .unwrap()
        .to_string();
    let turn = editor.request("session/prompt", prompt("fix", &session));
    let asked = editor.until("permission", |m| {
        m.get("method") == Some(&json!("session/request_permission"))
    });
    let at = Instant::now();
    let note = policy::deadline_note(Duration::from_millis(800));
    editor.until("deadline note", says(&session, &note));
    // At the configured deadline, not later (B2): the tick is 200 ms.
    let said = at.elapsed();
    assert!(said >= Duration::from_millis(600), "said after {said:?}");
    assert!(said < Duration::from_millis(1800), "said after {said:?}");
    editor.until("denied", says(&session, "outcome:deny"));
    assert!(at.elapsed() < policy::ADAPTER_APPROVAL_TIMEOUT);
    editor.answer(turn);
    // A late yes changes nothing.
    editor.send(&json!({"jsonrpc": "2.0", "id": asked["id"], "result": {"outcome": {"outcome": "selected", "optionId": "allow_once"}}}));
    editor.drain(Duration::from_millis(300));
    assert!(std::fs::read_to_string(dir.join("calc.py"))
        .unwrap()
        .contains("a - b"));
    editor.close();
}

/// Auto mode is off in ACP, and the editor knows: no other mode is
/// offered, set or relayed.
#[test]
fn auto_mode_is_off_in_acp() {
    let mut editor = Editor::start(true, Duration::from_secs(45));
    editor.initialize();
    let (_keep, dir) = repo();
    editor.trust(&dir);
    let session = editor.open(&dir)["result"]["sessionId"]
        .as_str()
        .unwrap()
        .to_string();
    for mode in ["dont_ask", "accept_edits", "auto"] {
        let id = editor.request(
            "session/set_mode",
            json!({"sessionId": session, "modeId": mode}),
        );
        assert!(editor.answer(id).get("error").is_some(), "{mode}");
    }
    let id = editor.request(
        "session/set_mode",
        json!({"sessionId": session, "modeId": "default"}),
    );
    assert!(editor.answer(id).get("result").is_some());
    let id = editor.request(
        "session/set_config_option",
        json!({"sessionId": session, "configId": "edit_approval_policy", "value": "session"}),
    );
    assert!(editor.answer(id).get("error").is_some());
    let turn = editor.request("session/prompt", prompt("mode", &session));
    editor.answer(turn);
    let seen = editor.drain(Duration::from_millis(300));
    let modes: Vec<&Value> = seen
        .iter()
        .filter_map(|m| m.pointer("/params/update/currentModeId"))
        .collect();
    assert_eq!(modes, [&json!("default")]);
    editor.close();
}

/// Lines that are not the protocol are answered as JSON-RPC errors, and
/// the engine goes on; a client request of the runtime's is refused.
#[test]
fn a_malformed_line_is_refused_and_the_engine_goes_on() {
    let mut editor = Editor::start(true, Duration::from_secs(45));
    editor.raw("not json");
    let parse = editor.until("parse error", |m| {
        m.pointer("/error/code") == Some(&json!(-32700))
    });
    assert_eq!(parse["id"], Value::Null);
    editor.raw(r#"{"jsonrpc":"1.0","id":7,"method":"initialize"}"#);
    let invalid = editor.until("invalid", |m| {
        m.pointer("/error/code") == Some(&json!(-32600))
    });
    assert_eq!(invalid["id"], 7);
    editor.raw("[1,2]");
    editor.until("invalid array", |m| {
        m.pointer("/error/code") == Some(&json!(-32600)) && m["id"].is_null()
    });
    let early = editor.request("session/new", json!({"cwd": "/"}));
    assert!(
        editor.answer(early).get("error").is_some(),
        "initialize first"
    );
    editor.initialize();
    let relative = editor.request("session/new", json!({"cwd": "relative/dir"}));
    assert!(editor.answer(relative).get("error").is_some());
    let unknown = editor.request("session/prompt", prompt("env", "nope"));
    assert!(editor.answer(unknown).get("error").is_some());
    let load = editor.request("session/load", json!({"sessionId": "x", "cwd": "/"}));
    assert_eq!(editor.answer(load)["error"]["code"], -32601);
    let (_keep, dir) = repo();
    editor.trust(&dir);
    let session = editor.open(&dir)["result"]["sessionId"]
        .as_str()
        .unwrap()
        .to_string();
    let turn = editor.request("session/prompt", prompt("fs", &session));
    editor.until("fs refused", says(&session, "fs answered:-32601"));
    editor.answer(turn);
    let (code, _) = editor.close();
    assert_eq!(code, 0);
}

// ---------------------------------------------------------------------
// The independent audit's tests (_pilot/audit-c87, second pass) and the
// second pass's own.
// ---------------------------------------------------------------------

fn open_trusted(editor: &mut Editor) -> (tempfile::TempDir, PathBuf, String) {
    let (keep, dir) = repo();
    editor.trust(&dir);
    let session = editor.open(&dir)["result"]["sessionId"]
        .as_str()
        .unwrap()
        .to_string();
    (keep, dir, session)
}

fn permission_of<'a>(session: &'a str) -> impl Fn(&Value) -> bool + 'a {
    move |m: &Value| {
        m.get("method") == Some(&json!("session/request_permission"))
            && m.pointer("/params/sessionId") == Some(&json!(session))
    }
}

/// D3 (the audit's list): nothing a person cannot see is shown as it is,
/// in the title or in the text of what the runtime sent.
#[test]
fn audit_every_invisible_or_line_breaking_character_is_escaped() {
    let mut editor = Editor::start(true, Duration::from_secs(45));
    editor.initialize();
    let (_keep, _dir, session) = open_trusted(&mut editor);
    let turn = editor.request("session/prompt", prompt("title", &session));
    let asked = editor.until("permission", permission_of(&session));
    let title = asked
        .pointer("/params/toolCall/title")
        .unwrap()
        .as_str()
        .unwrap();
    let text = asked
        .pointer("/params/toolCall/content/0/content/text")
        .unwrap()
        .as_str()
        .unwrap();
    for c in ['\u{202e}', '\u{2028}', '\u{1b}'] {
        assert!(
            !title.contains(c),
            "U+{:04X} shown as it is in the title",
            u32::from(c)
        );
    }
    for c in ['\u{2029}', '\u{e0041}', '\u{ad}'] {
        assert!(!text.contains(c), "U+{:04X} shown as it is", u32::from(c));
    }
    assert!(
        title.contains("\\u{202e}") && title.contains("\\u{2028}"),
        "{title}"
    );
    assert!(
        text.contains("\\u{2029}") && text.contains("\\u{e0041}"),
        "{text}"
    );
    for c in [
        '\u{2028}',
        '\u{2029}',
        '\u{e0000}',
        '\u{e0041}',
        '\u{e007f}',
        '\u{ad}',
        '\u{180e}',
        '\u{3164}',
        '\u{115f}',
        '\u{ffa0}',
        '\u{34f}',
        '\u{fe00}',
        '\u{fe0f}',
        '\u{e0100}',
        '\u{1d173}',
        '\u{600}',
        '\u{fff9}',
        '\u{110bd}',
        '\u{16fe4}',
        '\u{1bc9d}',
        '\u{200b}',
        '\u{feff}',
        '\u{61c}',
    ] {
        assert!(policy::hidden(c), "U+{:04X} is not escaped", u32::from(c));
        assert!(!policy::escaped(&format!("a{c}b"), true).contains(c));
    }
    for c in ['a', 'é', '→', '\u{3000}', ' '] {
        assert!(!policy::hidden(c), "U+{:04X} is escaped", u32::from(c));
    }
    editor.send(&json!({"jsonrpc": "2.0", "id": asked["id"], "result": {"outcome": {"outcome": "selected", "optionId": "deny"}}}));
    editor.answer(turn);
    editor.close();
}

/// B1 (the audit's test): a session whose process lingers at its end
/// never holds the others: B's 1 s deadline is said on time while A's
/// process takes 12 s to stop.
#[test]
fn audit_a_session_ending_never_freezes_the_others() {
    let mut editor = Editor::start_lingering(true, Duration::from_secs(1), &["12"]);
    editor.initialize();
    let (_a, _da, a) = open_trusted(&mut editor);
    let (_b, _db, b) = open_trusted(&mut editor);
    let turn = editor.request("session/prompt", prompt("fix", &b));
    editor.until("b's permission", permission_of(&b));
    // A's process speaks out of the protocol: its session ends, and its
    // process lingers 12 s.
    let at = Instant::now();
    editor.request("session/prompt", prompt("garbage", &a));
    editor.until("a ended", says(&a, &policy::ended_note()));
    editor.until(
        "b's deadline",
        says(&b, &policy::deadline_note(Duration::from_secs(1))),
    );
    let said = at.elapsed();
    assert!(
        said < Duration::from_secs(4),
        "B's 1 s deadline was said after {said:?}: the facade froze while A's process stopped"
    );
    editor.answer(turn);
    editor.close();
}

/// B2 (the audit's test): an answer of the editor reaches only the
/// session it was asked for, while both wait.
#[test]
fn audit_an_answer_reaches_only_its_session() {
    let mut editor = Editor::start(true, Duration::from_secs(45));
    editor.initialize();
    let (_a, dir_a, a) = open_trusted(&mut editor);
    let (_b, dir_b, b) = open_trusted(&mut editor);
    let turn_a = editor.request("session/prompt", prompt("fix", &a));
    let turn_b = editor.request("session/prompt", prompt("fix", &b));
    let asked_a = editor.until("a's permission", permission_of(&a));
    let asked_b = editor.until("b's permission", permission_of(&b));
    editor.send(&json!({"jsonrpc": "2.0", "id": asked_a["id"], "result": {"outcome": {"outcome": "selected", "optionId": "allow_once"}}}));
    editor.until("a fixed", says(&a, "outcome:allow_once"));
    editor.answer(turn_a);
    // B still waits: nothing reached it.
    let seen = editor.drain(Duration::from_millis(500));
    assert!(
        !seen.iter().any(|m| text_of(m).contains("outcome:")),
        "{seen:#?}"
    );
    assert!(std::fs::read_to_string(dir_a.join("calc.py"))
        .unwrap()
        .contains("a + b"));
    assert!(std::fs::read_to_string(dir_b.join("calc.py"))
        .unwrap()
        .contains("a - b"));
    editor.send(&json!({"jsonrpc": "2.0", "id": asked_b["id"], "result": {"outcome": {"outcome": "selected", "optionId": "deny"}}}));
    editor.until("b denied", says(&b, "outcome:deny"));
    editor.answer(turn_b);
    assert!(std::fs::read_to_string(dir_b.join("calc.py"))
        .unwrap()
        .contains("a - b"));
    editor.close();
}

/// B2 (the audit's test): the refusal comes at the deadline, not later.
#[test]
fn audit_the_refusal_comes_at_the_deadline_not_later() {
    let mut editor = Editor::start(true, Duration::from_secs(2));
    editor.initialize();
    let (_keep, _dir, session) = open_trusted(&mut editor);
    let turn = editor.request("session/prompt", prompt("fix", &session));
    editor.until("permission", permission_of(&session));
    let at = Instant::now();
    editor.until("denied", says(&session, "outcome:deny"));
    let refused = at.elapsed();
    assert!(refused >= Duration::from_millis(1700), "{refused:?}");
    assert!(refused < Duration::from_millis(3200), "{refused:?}");
    editor.answer(turn);
    editor.close();
}

/// D4: a stop during a tool is answered `cancelled`; the runtime that
/// broke on it (Hermes 0.19) is replaced, said, and the next prompt runs.
#[test]
fn a_stop_during_a_tool_is_cancelled_and_the_next_prompt_runs() {
    let mut editor = Editor::start(true, Duration::from_secs(45));
    editor.initialize();
    let (_keep, dir, session) = open_trusted(&mut editor);
    let first = editor.started()[0].pid;
    let turn = editor.request("session/prompt", prompt("stuckcancel", &session));
    editor.until("working", says(&session, "working"));
    editor.send(
        &json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": session}}),
    );
    let stopped = editor.answer(turn);
    assert_eq!(stopped["result"]["stopReason"], "cancelled", "{stopped}");
    editor.until("restarted", says(&session, &policy::restarted_note()));
    // A prompt after the stop runs on the new process, same folder.
    let after = editor.request("session/prompt", prompt("env", &session));
    let env: Value =
        serde_json::from_str(&text_of(&editor.until("env", says(&session, "token")))).unwrap();
    assert_eq!(editor.answer(after)["result"]["stopReason"], "end_turn");
    assert_eq!(env["cwd"], json!(dir.to_string_lossy()));
    let started = editor.started();
    assert_eq!(started.len(), 2);
    assert_ne!(started[1].pid, first);
    assert_eq!(started[1].dir, started[0].dir);
    assert_eq!(started[1].read_only, started[0].read_only);
    let seen = editor.drain(Duration::from_millis(300));
    assert!(
        !seen.iter().any(|m| text_of(m).contains("Queued")),
        "{seen:#?}"
    );
    editor.close();
}

/// D4: a stop during an approval refuses the approval, is answered
/// `cancelled`, and a prompt sent at once waits for the new process.
#[test]
fn a_stop_during_an_approval_is_cancelled_and_a_prompt_at_once_waits() {
    let mut editor = Editor::start(true, Duration::from_secs(45));
    editor.initialize();
    let (_keep, dir, session) = open_trusted(&mut editor);
    let turn = editor.request("session/prompt", prompt("askstuck", &session));
    editor.until("permission", permission_of(&session));
    editor.send(
        &json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": session}}),
    );
    let stopped = editor.answer(turn);
    assert_eq!(stopped["result"]["stopReason"], "cancelled", "{stopped}");
    // Sent while the process is replaced: it waits, then runs.
    let after = editor.request("session/prompt", prompt("fix", &session));
    let asked = editor.until("permission again", permission_of(&session));
    editor.send(&json!({"jsonrpc": "2.0", "id": asked["id"], "result": {"outcome": {"outcome": "selected", "optionId": "allow_once"}}}));
    editor.until("fixed", says(&session, "outcome:allow_once"));
    assert_eq!(editor.answer(after)["result"]["stopReason"], "end_turn");
    assert!(std::fs::read_to_string(dir.join("calc.py"))
        .unwrap()
        .contains("a + b"));
    editor.close();
}

/// D4: a stop the runtime never ends is answered `cancelled` after the
/// grace, and the session gets a new process.
#[test]
fn a_stop_the_runtime_never_ends_replaces_its_process() {
    let mut editor = Editor::start(true, Duration::from_secs(45));
    editor.initialize();
    let (_keep, _dir, session) = open_trusted(&mut editor);
    // `askstuck` answered by no one but the stop: the fake waits on its
    // permission; the facade refuses it at the stop, the fake breaks.
    // Here the fake is held instead by a prompt that ignores the stop.
    let turn = editor.request("session/prompt", prompt("sleepforever", &session));
    editor.drain(Duration::from_millis(200));
    editor.send(
        &json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": session}}),
    );
    let at = Instant::now();
    let stopped = editor.answer(turn);
    assert_eq!(stopped["result"]["stopReason"], "cancelled");
    assert!(
        at.elapsed() >= Duration::from_millis(1500),
        "{:?}",
        at.elapsed()
    );
    editor.until("restarted", says(&session, &policy::restarted_note()));
    assert_eq!(editor.started().len(), 2);
    editor.close();
}

/// D1: the runtime's commands reach the editor from the closed list, and
/// a prompt that is another one is refused with a sentence.
#[test]
fn the_runtimes_slash_commands_are_a_closed_list() {
    let mut editor = Editor::start(true, Duration::from_secs(45));
    editor.initialize();
    let (_keep, _dir, session) = open_trusted(&mut editor);
    let turn = editor.request("session/prompt", prompt("announce", &session));
    let announced = editor.until("commands", |m| {
        m.pointer("/params/update/sessionUpdate") == Some(&json!("available_commands_update"))
    });
    editor.answer(turn);
    let names: Vec<&str> = announced["params"]["update"]["availableCommands"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["name"].as_str())
        .collect();
    assert_eq!(names, policy::RELAYED_COMMANDS);
    for text in [
        "/model other-model",
        "  /MODEL x",
        "/reset",
        "/compact",
        "//steer go",
        "/queue x",
    ] {
        let id = editor.request("session/prompt", prompt(text, &session));
        let refused = editor.answer(id);
        assert_eq!(refused["error"]["code"], -32602, "{text}: {refused}");
    }
    let started = editor.started().len();
    let help = editor.request("session/prompt", prompt("/help", &session));
    assert!(editor.answer(help).get("result").is_some());
    assert_eq!(editor.started().len(), started);
    editor.close();
}

/// B7: an id that is neither a string nor an integer is refused with a
/// null id, and a response of the editor's is never answered.
#[test]
fn ids_are_json_rpc_ids_and_a_response_is_never_answered() {
    let mut editor = Editor::start(true, Duration::from_secs(45));
    editor.initialize();
    editor.raw(r#"{"jsonrpc":"2.0","id":{"a":1},"method":"authenticate","params":{}}"#);
    let refused = editor.until("object id", |m| {
        m.pointer("/error/code") == Some(&json!(-32600))
    });
    assert_eq!(refused["id"], Value::Null);
    editor.raw(r#"{"jsonrpc":"2.0","id":1.5,"method":"authenticate","params":{}}"#);
    editor.until("float id", |m| {
        m.pointer("/error/code") == Some(&json!(-32600)) && m["id"].is_null()
    });
    editor.raw(r#"{"jsonrpc":"2.0","id":"answer","result":{}}"#);
    editor.raw(r#"{"jsonrpc":"2.0","id":"answer","error":{"code":1,"message":"x"}}"#);
    let seen = editor.drain(Duration::from_millis(400));
    assert!(
        !seen.iter().any(|m| m.get("id") == Some(&json!("answer"))),
        "{seen:#?}"
    );
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    let id = editor.request(
        "session/new",
        json!({"cwd": home.to_string_lossy(), "mcpServers": []}),
    );
    assert_eq!(
        editor.answer(id)["error"]["message"],
        json!(policy::home_refusal())
    );
    editor.close();
}

// ---------------------------------------------------------------------
// Third pass (the audit's second look, _pilot/audit-c87/rapport-pass2.md).
// ---------------------------------------------------------------------

/// N3: a session's budget covers its processes: what the first spent is
/// carried to the one that replaces it.
#[test]
fn what_a_session_spent_goes_to_its_next_process() {
    let mut editor = Editor::start(true, Duration::from_secs(45));
    editor.initialize();
    let (_keep, _dir, session) = open_trusted(&mut editor);
    let spend = editor.request("session/prompt", prompt("spend", &session));
    editor.answer(spend);
    let turn = editor.request("session/prompt", prompt("stuckcancel", &session));
    editor.until("working", says(&session, "working"));
    editor.send(
        &json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": session}}),
    );
    editor.answer(turn);
    editor.until("restarted", says(&session, &policy::restarted_note()));
    let started = editor.started();
    assert_eq!(started.len(), 2);
    assert!(started[0].spent.abs() < f64::EPSILON);
    assert!(
        // Its last word, said while it was being replaced, counts too.
        (started[1].spent - 0.43).abs() < 1e-9,
        "{}",
        started[1].spent
    );
    editor.close();
}

/// N4: a prompt sent in the very instant of the stop waits for the stop to
/// end, and runs: never only "queued" by the runtime.
#[test]
fn a_prompt_sent_with_the_stop_runs_after_it() {
    let mut editor = Editor::start(true, Duration::from_secs(45));
    editor.initialize();
    let (_keep, dir, session) = open_trusted(&mut editor);
    let turn = editor.request("session/prompt", prompt("stuckcancel", &session));
    editor.until("working", says(&session, "working"));
    // The stop and the next prompt in one write.
    let after_id = 9_999;
    editor.raw(&format!(
        "{}\n{}",
        json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": session}}),
        json!({"jsonrpc": "2.0", "id": after_id, "method": "session/prompt", "params": prompt("env", &session)})
    ));
    assert_eq!(editor.answer(turn)["result"]["stopReason"], "cancelled");
    let env: Value =
        serde_json::from_str(&text_of(&editor.until("env", says(&session, "token")))).unwrap();
    assert_eq!(env["cwd"], json!(dir.to_string_lossy()));
    assert_eq!(editor.answer(after_id)["result"]["stopReason"], "end_turn");
    let seen = editor.drain(Duration::from_millis(300));
    assert!(
        !seen.iter().any(|m| text_of(m).contains("Queued")),
        "{seen:#?}"
    );
    editor.close();
}

/// N5: after three replacements, the next stop that breaks the runtime
/// ends the session, said.
#[test]
fn a_session_is_replaced_three_times_at_most() {
    let mut editor = Editor::start(true, Duration::from_secs(45));
    editor.initialize();
    let (_keep, _dir, session) = open_trusted(&mut editor);
    for round in 0..4 {
        let turn = editor.request("session/prompt", prompt("stuckcancel", &session));
        editor.until("working", says(&session, "working"));
        editor.send(&json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": session}}));
        assert_eq!(
            editor.answer(turn)["result"]["stopReason"],
            "cancelled",
            "round {round}"
        );
        if round < 3 {
            editor.until("restarted", says(&session, &policy::restarted_note()));
        }
    }
    editor.until("ended", says(&session, &policy::ended_note()));
    assert_eq!(
        editor.started().len(),
        4,
        "the first process and three replacements"
    );
    let id = editor.request("session/prompt", prompt("env", &session));
    assert!(editor.answer(id).get("error").is_some());
    editor.close();
}

/// N7: `/help` says what is offered here, and never runs the runtime's.
#[test]
fn help_lists_only_the_commands_offered_here() {
    let mut editor = Editor::start(true, Duration::from_secs(45));
    editor.initialize();
    let (_keep, _dir, session) = open_trusted(&mut editor);
    let id = editor.request("session/prompt", prompt("  /HELP", &session));
    let help = editor.until("help", says(&session, &policy::help_text()));
    assert_eq!(editor.answer(id)["result"]["stopReason"], "end_turn");
    let text = text_of(&help);
    for offered in policy::RELAYED_COMMANDS {
        assert!(text.contains(&format!("/{offered}")), "{text}");
    }
    for refused in ["/model", "/reset", "/compact", "/steer", "/queue"] {
        assert!(!text.contains(refused), "{text}");
    }
    editor.close();
}

/// L248: a session whose runtime's plugin never presented itself is refused
/// to the editor with the facade's own sentence, read from the error's code
/// alone: the text the process wrote is not the editor's to read.
#[test]
fn a_session_whose_plugin_never_presented_itself_is_refused_in_the_facades_words() {
    let mut editor = Editor::start_not_armed();
    editor.initialize();
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().canonicalize().unwrap();
    editor.trust(&dir);
    let refused = editor.open(&dir);
    assert!(refused.get("result").is_none(), "{refused}");
    assert_eq!(refused["error"]["code"], -32603, "{refused}");
    let message = refused["error"]["message"].as_str().unwrap();
    assert!(message.contains("code rules"), "{message}");
    assert!(
        !message.contains("the text of a runtime"),
        "the process's own text reached the editor: {message}"
    );
    let (code, _) = editor.close();
    assert_eq!(code, 0);
}
