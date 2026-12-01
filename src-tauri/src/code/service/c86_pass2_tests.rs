//! Lot C8.6, second pass: the oracle's caller through the REAL service, the
//! plugin's `/guard/check` and `/guard/end` over TCP with its spawn token,
//! then the MCP's folder token on the tools port (the audit's D1 and D5).

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use super::{bind_spawn_folder, ensure_started, hand_off_for, RUNTIME_COMMANDS, SPAWN_ENV};
use crate::code::auto::judge::{Failure, Reply};
use crate::code::guard::{Driver, RunGuard};
use crate::code::router::transport::{install, Boxed, Operator};
use crate::code::router::{window, Candidate, Privacy};

fn request(port: u16, head: &str, body: &str) -> (u16, serde_json::Value) {
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let text = format!(
        "{head}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(text.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let status = response
        .split(' ')
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    let body = response.split("\r\n\r\n").nth(1).unwrap_or("{}");
    (status, serde_json::from_str(body).unwrap_or_default())
}

pub(super) fn post(
    port: u16,
    path: &str,
    token: Option<&str>,
    body: &str,
) -> (u16, serde_json::Value) {
    let mut head = format!("POST {path} HTTP/1.1\r\nhost: 127.0.0.1:{port}");
    if let Some(token) = token {
        head.push_str(&format!("\r\nauthorization: Bearer {token}"));
    }
    request(port, &head, body)
}

struct Fake {
    models: Mutex<Vec<String>>,
}

impl Operator for Fake {
    fn catalog(&self) -> Boxed<'_, Option<Vec<Candidate>>> {
        let c = |id: &str, p: Privacy, r: (f64, f64)| Candidate {
            id: id.into(),
            family: crate::council::seats::model_family(id),
            privacy: p,
            tools: true,
            rates: Some(r),
        };
        Box::pin(async move {
            Some(vec![
                c("claude-opus-5-5", Privacy::Anonymized, (2.2, 11.0)),
                c("claude-haiku-5-5", Privacy::Anonymized, (0.2, 1.0)),
                c("kimi-k3", Privacy::Private, (2.0, 10.0)),
                c("e2ee-kimi-k3-1-pro-p", Privacy::Tee, (1.4, 6.9)),
            ])
        })
    }
    fn chat(&self, body: serde_json::Value) -> Boxed<'_, Result<Reply, Failure>> {
        Box::pin(async move {
            self.models
                .lock()
                .unwrap()
                .push(body["model"].as_str().unwrap_or_default().into());
            Ok(Reply {
                content: "advice".into(),
                cost_usd: 0.01,
                ..Reply::default()
            })
        })
    }
}

struct Spawned {
    id: String,
    plugin: String,
    folder_token: String,
}

fn spawn(service: &super::Coordinates, base: &Path, folder: &Path, home: &str) -> Spawned {
    std::fs::create_dir_all(base.join(home)).unwrap();
    let id = uuid::Uuid::new_v4().simple().to_string();
    let coords = hand_off_for(&base.join(home), service, &id).unwrap();
    bind_spawn_folder(&id, folder);
    let value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&coords).unwrap()).unwrap();
    let plugin = value["token"].as_str().unwrap().to_string();
    let mut cmd = Command::new("hermes");
    cmd.arg(RUNTIME_COMMANDS[0]).env(SPAWN_ENV, &id);
    crate::code::structure::apply_env(&mut cmd, Some(folder));
    let ticket = cmd
        .get_envs()
        .find(|(k, _)| *k == crate::code::structure::TICKET_ENV)
        .and_then(|(_, v)| v)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let (status, claim) = post(
        service.tools_port,
        "/structure/claim",
        None,
        &serde_json::json!({"ticket": ticket}).to_string(),
    );
    assert_eq!(status, 200, "{claim}");
    Spawned {
        id,
        plugin,
        folder_token: claim["token"].as_str().unwrap().to_string(),
    }
}

/// The plugin's check of the oracle's call, carrying the print of `question`.
fn check(
    service: &super::Coordinates,
    who: &Spawned,
    session: &str,
    call: &str,
    question: &str,
) -> serde_json::Value {
    let print = window::fingerprint(&serde_json::json!({"question": question})).unwrap();
    post(
        service.port,
        "/guard/check",
        Some(&who.plugin),
        &serde_json::json!({"session_id": session, "lineage": [], "tool_name": window::TOOL, "tool_call_id": call, "turn_id": "t", "signature": call, "args_sha256": print}).to_string(),
    )
    .1
}

/// The plugin's report that the call ended.
fn end(service: &super::Coordinates, who: &Spawned, session: &str, call: &str) -> u16 {
    post(
        service.port,
        "/guard/end",
        Some(&who.plugin),
        &serde_json::json!({"session_id": session, "lineage": [], "tool_call_id": call})
            .to_string(),
    )
    .0
}

/// The MCP's question (`kind` written or left out as the model did).
fn ask(service: &super::Coordinates, who: &Spawned, question: &str) -> (u16, serde_json::Value) {
    post(
        service.tools_port,
        "/structure/oracle",
        Some(&who.folder_token),
        &serde_json::json!({"question": question, "kind": "plan"}).to_string(),
    )
}

fn live(run: &str, session: &str, author: &str) -> Arc<RunGuard> {
    let g = Arc::new(RunGuard::new(run, Driver::App, Some(2.0), 0.0));
    crate::code::guard::register(session, g.clone());
    crate::code::router::author::note(run, author);
    g
}

struct Setup {
    service: &'static super::Coordinates,
    base: PathBuf,
    folder: PathBuf,
    fake: Arc<Fake>,
    _held: std::sync::MutexGuard<'static, ()>,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
}

fn setup() -> Setup {
    let held = crate::code::rules::secret_sessions::TEST_FOLDER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let marks = tempfile::tempdir().unwrap();
    crate::code::rules::secret_sessions::use_dir(marks.path());
    crate::code::rules::secret_values::use_test_key();
    let service = ensure_started().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let base: PathBuf = dir.path().canonicalize().unwrap();
    let folder = base.join("p");
    std::fs::create_dir_all(&folder).unwrap();
    let fake = Arc::new(Fake {
        models: Mutex::new(Vec::new()),
    });
    install(fake.clone());
    Setup {
        service,
        base,
        folder,
        fake,
        _held: held,
        _dirs: (marks, dir),
    }
}

impl Setup {
    fn spawn(&self, home: &str) -> Spawned {
        spawn(self.service, &self.base, &self.folder, home)
    }
}

/// D1: one runtime serves two runs, and run A's call opened a window that
/// never reaches the tools. Run B (which read a secret) asks, its own check
/// lost or refused: it takes nothing of A's, and A pays nothing.
#[test]
fn a_run_never_takes_the_window_another_call_left_open() {
    let t = setup();
    let d = t.spawn("home-d1");
    let ga = live("run-c86p2-ra", "sess-c86p2-a", "claude-haiku-5-5");
    let gb = live("run-c86p2-rb", "sess-c86p2-b", "claude-haiku-5-5");
    crate::code::rules::secret_sessions::mark("sess-c86p2-b");
    // A's call began (its window is open) and then never reached the tools.
    check(
        t.service,
        &d,
        "sess-c86p2-a",
        "functions.ask_oracle:0",
        "A's question",
    );
    // B's own check was lost: its question finds no window of its own.
    let (status, body) = ask(
        t.service,
        &d,
        "B asks: why does DATABASE_URL=postgres://u:p@h/db fail?",
    );
    assert_eq!(status, 409, "{body}");
    assert!(
        t.fake.models.lock().unwrap().is_empty(),
        "nothing was asked"
    );
    assert!(ga.spent_usd().abs() < 1e-12 && gb.spent_usd().abs() < 1e-12);
    assert_eq!(window::open_count(&d.id), 1, "A's window is untouched");
    // B's check arrives with the same provider-made call id: its own window.
    check(
        t.service,
        &d,
        "sess-c86p2-b",
        "functions.ask_oracle:0",
        "B asks: why does DATABASE_URL=postgres://u:p@h/db fail?",
    );
    let (status, body) = ask(
        t.service,
        &d,
        "B asks: why does DATABASE_URL=postgres://u:p@h/db fail?",
    );
    assert_eq!(status, 200, "{body}");
    assert!(
        t.fake.models.lock().unwrap()[0].starts_with("e2ee-"),
        "B read a secret: a TEE"
    );
    assert!(
        gb.spent_usd() > 0.0 && ga.spent_usd().abs() < 1e-12,
        "B pays, A never"
    );
    // A's call ends: its window goes with it.
    assert_eq!(
        end(t.service, &d, "sess-c86p2-a", "functions.ask_oracle:0"),
        200
    );
    assert_eq!(window::open_count(&d.id), 0);
    crate::code::rules::secret_sessions::forget(&["sess-c86p2-b"]);
    crate::code::guard::unregister("sess-c86p2-a");
    crate::code::guard::unregister("sess-c86p2-b");
}

/// D5: two parallel calls are each served for themselves, two identical
/// ones are refused together and the retry one at a time is served now.
#[test]
fn parallel_calls_are_each_served_or_refused_for_themselves() {
    let t = setup();
    let c = t.spawn("home-d5");
    let g = live("run-c86p2-r5", "sess-c86p2-5", "claude-haiku-5-5");
    check(t.service, &c, "sess-c86p2-5", "p1", "first of two");
    check(t.service, &c, "sess-c86p2-5", "p2", "second of two");
    assert_eq!(ask(t.service, &c, "second of two").0, 200);
    assert_eq!(ask(t.service, &c, "first of two").0, 200);
    assert!((g.spent_usd() - 0.02).abs() < 1e-9);
    // Two calls of the very same question: which is asking cannot be told.
    check(t.service, &c, "sess-c86p2-5", "q1", "the same");
    check(t.service, &c, "sess-c86p2-5", "q2", "the same");
    assert_eq!(ask(t.service, &c, "the same").0, 409);
    assert_eq!(ask(t.service, &c, "the same").0, 409);
    assert_eq!(window::open_count(&c.id), 0, "the refusal freed both");
    // "One at a time", as the message says: served at once.
    check(t.service, &c, "sess-c86p2-5", "q3", "the same");
    let (status, body) = ask(t.service, &c, "the same");
    assert_eq!(status, 200, "{body}");
    assert!((g.spent_usd() - 0.03).abs() < 1e-9);
    crate::code::guard::unregister("sess-c86p2-5");
}

/// Arguments changed between the check and the call are refused.
#[test]
fn a_question_changed_after_its_check_is_refused() {
    let t = setup();
    let c = t.spawn("home-chg");
    let g = live("run-c86p2-rc", "sess-c86p2-c", "claude-haiku-5-5");
    check(
        t.service,
        &c,
        "sess-c86p2-c",
        "k1",
        "the question the check saw",
    );
    let (status, body) = ask(t.service, &c, "another question");
    assert_eq!(status, 409, "{body}");
    assert!(
        body["error"].as_str().unwrap().contains("not the one"),
        "{body}"
    );
    assert!(g.spent_usd().abs() < 1e-12 && t.fake.models.lock().unwrap().is_empty());
    assert_eq!(ask(t.service, &c, "the question the check saw").0, 200);
    crate::code::guard::unregister("sess-c86p2-c");
}

/// A call that ends without reaching the tools (refused, errored, cancelled)
/// leaves no window; and a spawn that ends closes what is left.
#[test]
fn a_window_does_not_outlive_its_call_or_its_runtime() {
    let t = setup();
    let c = t.spawn("home-end");
    let g = live("run-c86p2-re", "sess-c86p2-e", "claude-haiku-5-5");
    check(t.service, &c, "sess-c86p2-e", "e1", "refused before it ran");
    assert_eq!(end(t.service, &c, "sess-c86p2-e", "e1"), 200);
    assert_eq!(ask(t.service, &c, "refused before it ran").0, 409);
    // The folder token closes nothing, the plugin's of another spawn neither.
    check(t.service, &c, "sess-c86p2-e", "e2", "still open");
    let other = t.spawn("home-end-other");
    assert_eq!(end(t.service, &other, "sess-c86p2-e", "e2"), 200);
    assert_eq!(window::open_count(&c.id), 1);
    // The runtime is gone (said by another run it served): what is left of
    // the spawn goes, whichever run it was for.
    let gf = live("run-c86p2-rf", "sess-c86p2-f", "claude-haiku-5-5");
    check(t.service, &c, "sess-c86p2-f", "f1", "of the other run");
    assert_eq!(window::open_count(&c.id), 2);
    super::forget_run_spawn("run-c86p2-rf");
    assert_eq!(window::open_count(&c.id), 0);
    assert!(g.spent_usd().abs() < 1e-12 && gf.spent_usd().abs() < 1e-12);
    crate::code::guard::unregister("sess-c86p2-e");
    crate::code::guard::unregister("sess-c86p2-f");
}
