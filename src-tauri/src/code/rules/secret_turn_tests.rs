//! Lot C3.5, fourth pass (S2, S3), by real turns of the pinned runtime: its
//! agent loop, its `session_search`, the `subrosa_code` plugin as the app
//! installs it, the code CLI's provider proxy (the app's
//! `forward_chat_completions`) and the played model of
//! `tests/fixtures/code_guard_backend.py`. No code service runs: the proxy
//! decides from the marks it reads itself.
//!
//! Ignored by default: it needs the runtime the app installed in this
//! build's data folder. Run it with
//! `cargo test --lib secret_turn -- --ignored --test-threads=1`.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

use super::secret_sessions;

fn runtime() -> Option<PathBuf> {
    let agent = PathBuf::from(std::env::var_os("HOME")?)
        .join("Library/Application Support/xyz.carpediem.subrosa-dev/hermes-runtime/hermes-agent");
    agent.join("venv/bin/python3").exists().then_some(agent)
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// One turn of `session`, as a new process (a restart between turns).
fn turn(agent: &Path, home: &Path, proxy: &str, token: &str, session: &str, prompt: &str) -> Value {
    let output = Command::new(agent.join("venv/bin/python3"))
        .arg(fixture("secret_session_turn.py"))
        .args([proxy, token, session, prompt])
        .current_dir(agent)
        .env("HERMES_HOME", home)
        .env_remove("SUBROSA_CODE_COORDS")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let line = stdout.lines().rev().find(|line| line.starts_with('{'));
    match line {
        Some(line) => serde_json::from_str(line).unwrap(),
        None => panic!(
            "no answer from the turn: {}",
            String::from_utf8_lossy(&output.stderr)
        ),
    }
}

fn log_of(path: &Path, scenario: &str) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|entry| entry["scenario"] == scenario && entry["tools"] == true)
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "drives the installed runtime with a played model; free"]
async fn a_search_that_brings_a_marked_sessions_words_is_refused_by_a_real_turn() {
    let Some(agent) = runtime() else {
        eprintln!("no installed runtime in the debug data folder: skipped");
        return;
    };
    let base = tempfile::tempdir().unwrap();
    let base = base.path().canonicalize().unwrap();
    let data = base.join("data");
    let home = data.join("hermes-sandboxed");
    std::fs::create_dir_all(&home).unwrap();
    crate::code::plugin::install(&home).unwrap();
    secret_sessions::use_dir(&data);
    // The played model, as the CLI's backend.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let log = base.join("backend.jsonl");
    let mut backend = Command::new("python3")
        .arg(fixture("code_guard_backend.py"))
        .arg("serve")
        .env("JUNE__SERVER__PORT", port.to_string())
        .env("GUARD_BACKEND_LOG", &log)
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    for _ in 0..100 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    // The played backend, published as the sidecar publishes it (never in
    // this process's environment, which every child would inherit).
    crate::carpe_diem::local_session::publish(crate::carpe_diem::local_session::LocalSession {
        api_url: format!("http://127.0.0.1:{port}"),
        bearer_token: crate::redacted::Redacted::new(
            crate::carpe_diem::local_session::new_bearer_token(),
        ),
        user_id: "e2e".into(),
    });
    let proxy = crate::hermes_bridge::headless::start_provider_proxy("fake-model".into())
        .await
        .unwrap();
    let base_url = format!("http://127.0.0.1:{}/v1", proxy.port);
    // The runtime's configuration names its home on every request, as the
    // app writes it (`provider_proxy::with_home_header`).
    std::fs::write(
        home.join("config.yaml"),
        format!(
            "model:\n  default: fake-model\n  provider: custom\n  base_url: {base_url}\n  api_key: {}\n  api_mode: chat_completions\n  default_headers:\n    X-Subrosa-Home: {}\nplugins:\n  enabled:\n    - subrosa_code\nmemory:\n  memory_enabled: false\n  user_profile_enabled: false\n",
            proxy.token,
            home.display()
        ),
    )
    .unwrap();
    let a = format!("e2e-a-{}", uuid::Uuid::new_v4().simple());
    let b = format!("e2e-b-{}", uuid::Uuid::new_v4().simple());
    let run = |session: String, prompt: &'static str| {
        let (agent, home, base_url, token) = (
            agent.clone(),
            home.clone(),
            base_url.clone(),
            proxy.token.clone(),
        );
        tokio::task::spawn_blocking(move || {
            turn(&agent, &home, &base_url, &token, &session, prompt)
        })
    };
    // Session A holds the fake password in its answers, then is marked (as
    // an approved read of a secret marks it).
    let first = run(a.clone(), "SCENARIO=secret-remember what is it?")
        .await
        .unwrap();
    assert!(
        first["final"]
            .as_str()
            .unwrap_or_default()
            .contains("hunter2-FAKE"),
        "{first}"
    );
    secret_sessions::mark_in(&a, Some(&home.to_string_lossy()));
    // Session B, a model outside any TEE, searches past sessions: the
    // search runs (inside the runtime), and the next request, which would
    // carry A's words, is refused by the proxy.
    let second = run(b.clone(), "SCENARIO=secret-search find the deploy password")
        .await
        .unwrap();
    eprintln!("session B: {second}");
    let searched = log_of(&log, "secret-search");
    assert_eq!(
        searched.len(),
        1,
        "only the request before the search went out: {searched:#?}"
    );
    assert!(
        !second["final"]
            .as_str()
            .unwrap_or_default()
            .contains("Found it"),
        "{second}"
    );
    assert!(secret_sessions::marked(&[b.as_str()]), "the proxy marked B");
    // A resumed in a new process, on the same model: refused at its first
    // request, from the marks on disk.
    let before = log_of(&log, "secret-remember").len();
    let third = run(a.clone(), "SCENARIO=secret-remember again")
        .await
        .unwrap();
    eprintln!("session A resumed: {third}");
    assert_eq!(log_of(&log, "secret-remember").len(), before, "{third}");
    crate::carpe_diem::local_session::clear();
    let _ = backend.kill();
    let _ = backend.wait();
}
