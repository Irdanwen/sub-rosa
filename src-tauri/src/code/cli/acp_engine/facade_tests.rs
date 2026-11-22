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
}

#[derive(Default)]
struct FakeSpawner {
    started: Arc<Mutex<Vec<Started>>>,
}

impl Spawner for FakeSpawner {
    fn spawn(&self, spec: &SessionSpec) -> Result<Spawned, String> {
        use std::os::unix::process::CommandExt as _;
        let mut child = std::process::Command::new("/usr/bin/python3")
            .arg("-I")
            .arg(FAKE)
            .env("FAKE_ID", &spec.id)
            .env("FAKE_TOKEN", uuid::Uuid::new_v4().simple().to_string())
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
        let data = tempfile::tempdir().unwrap();
        let data_dir = data.path().canonicalize().unwrap();
        let (engine_in, to_engine) = std::io::pipe().unwrap();
        let (from_engine, engine_out) = std::io::pipe().unwrap();
        let spawner = FakeSpawner::default();
        let started = spawner.started.clone();
        let config = Config {
            data_dir: data_dir.clone(),
            sandboxed,
            approval_deadline: deadline,
            handshake: Duration::from_secs(20),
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
