//! Lot C3.5, fourth and fifth passes (S2, S3, D1), by real turns of the
//! pinned runtime: its agent loop, its tools, the `subrosa_code` plugin as
//! the app installs it, the code CLI's provider proxy (the app's
//! `forward_chat_completions`) and the played model of
//! `tests/fixtures/code_guard_backend.py`. The proxy decides from the marks
//! and the values it reads itself.
//!
//! Ignored by default: it needs the runtime the app installed in this
//! build's data folder. Run it with
//! `cargo test --lib secret_turn -- --ignored --test-threads=1`.

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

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

/// A runtime's home, the played backend and the proxy in front of it.
struct Bench {
    _dir: tempfile::TempDir,
    base: PathBuf,
    home: PathBuf,
    agent: PathBuf,
    log: PathBuf,
    base_url: String,
    token: String,
    backend: Child,
    _proxy: crate::hermes_bridge::headless::HeadlessProxy,
    /// The code service's coordinates, when the runtime is to reach it.
    coords: Option<PathBuf>,
}

impl Bench {
    async fn new(agent: PathBuf) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let data = base.join("data");
        let home = data.join("hermes-sandboxed");
        std::fs::create_dir_all(&home).unwrap();
        crate::code::plugin::install(&home).unwrap();
        secret_sessions::use_dir(&data);
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let log = base.join("backend.jsonl");
        let backend = Command::new("python3")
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
        // The played backend, published as the sidecar publishes it (never
        // in this process's environment, which every child would inherit).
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
        // The runtime's configuration names its home on every request, as
        // the app writes it (`provider_proxy::with_home_header`).
        std::fs::write(
            home.join("config.yaml"),
            format!(
                "model:\n  default: fake-model\n  provider: custom\n  base_url: {base_url}\n  api_key: {}\n  api_mode: chat_completions\n  default_headers:\n    X-Subrosa-Home: {}\nplugins:\n  enabled:\n    - subrosa_code\nmemory:\n  memory_enabled: false\n  user_profile_enabled: false\n",
                proxy.token,
                home.display()
            ),
        )
        .unwrap();
        Self {
            _dir: dir,
            base,
            home,
            agent,
            log,
            base_url,
            token: proxy.token.clone(),
            backend,
            _proxy: proxy,
            coords: None,
        }
    }

    /// The runtime reaches the code service, which follows no run of these
    /// sessions: their calls run unjudged, as a conversation outside Code
    /// mode's rules would. The plugin deletes the file it reads, so each
    /// turn gets its own.
    fn reach_the_service(&mut self) {
        let service = crate::code::service::ensure_started().unwrap();
        let path = self.base.join("coords.template.json");
        std::fs::write(
            &path,
            serde_json::json!({"url": service.url(), "token": service.token}).to_string(),
        )
        .unwrap();
        self.coords = Some(path);
    }

    /// One turn of `session`, as a new process (a restart between turns).
    async fn run(&self, session: &str, prompt: String, toolsets: &str) -> Value {
        self.run_as("fake-model", session, prompt, toolsets).await
    }

    /// One turn on `model`.
    async fn run_as(&self, model: &str, session: &str, prompt: String, toolsets: &str) -> Value {
        let model = model.to_string();
        let (agent, home, base_url, token, session, coords, toolsets) = (
            self.agent.clone(),
            self.home.clone(),
            self.base_url.clone(),
            self.token.clone(),
            session.to_string(),
            self.coords.clone(),
            toolsets.to_string(),
        );
        tokio::task::spawn_blocking(move || {
            let mut command = Command::new(agent.join("venv/bin/python3"));
            command
                .arg(fixture("secret_session_turn.py"))
                .args([&base_url, &token, &session, &prompt])
                .current_dir(&agent)
                .env("HERMES_HOME", &home)
                .env("SUBROSA_E2E_TOOLSETS", toolsets)
                .env("SUBROSA_E2E_MODEL", &model)
                .env_remove(crate::code::service::COORDS_ENV)
                .stdin(Stdio::null());
            if let Some(template) = coords {
                let taken = template
                    .with_file_name(format!("coords-{}.json", uuid::Uuid::new_v4().simple()));
                std::fs::copy(&template, &taken).unwrap();
                command.env(crate::code::service::COORDS_ENV, taken);
            }
            let output = command.output().unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            match stdout.lines().rev().find(|line| line.starts_with('{')) {
                Some(line) => serde_json::from_str(line).unwrap(),
                None => panic!(
                    "no answer from the turn: {}",
                    String::from_utf8_lossy(&output.stderr)
                ),
            }
        })
        .await
        .unwrap()
    }

    fn log_of(&self, scenario: &str) -> Vec<Value> {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|entry| entry["scenario"] == scenario && entry["tools"] == true)
            .collect()
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        crate::carpe_diem::local_session::clear();
        let _ = self.backend.kill();
        let _ = self.backend.wait();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "drives the installed runtime with a played model; free"]
async fn a_search_that_brings_a_marked_sessions_words_is_refused_by_a_real_turn() {
    let Some(agent) = runtime() else {
        eprintln!("no installed runtime in the debug data folder: skipped");
        return;
    };
    let bench = Bench::new(agent).await;
    let a = format!("e2e-a-{}", uuid::Uuid::new_v4().simple());
    let b = format!("e2e-b-{}", uuid::Uuid::new_v4().simple());
    // Session A holds the fake password in its answers, then is marked (as
    // an approved read of a secret marks it).
    let first = bench
        .run(
            &a,
            "SCENARIO=secret-remember what is it?".into(),
            "session_search",
        )
        .await;
    assert!(
        first["final"]
            .as_str()
            .unwrap_or_default()
            .contains("hunter2-FAKE"),
        "{first}"
    );
    secret_sessions::mark_in(&a, Some(&bench.home.to_string_lossy()));
    // Session B, a model outside any TEE, searches past sessions: the
    // search runs (inside the runtime), and the next request, which would
    // carry A's words, is refused by the proxy.
    let second = bench
        .run(
            &b,
            "SCENARIO=secret-search find the deploy password".into(),
            "session_search",
        )
        .await;
    eprintln!("session B: {second}");
    let searched = bench.log_of("secret-search");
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
    let before = bench.log_of("secret-remember").len();
    let third = bench
        .run(
            &a,
            "SCENARIO=secret-remember again".into(),
            "session_search",
        )
        .await;
    eprintln!("session A resumed: {third}");
    assert_eq!(bench.log_of("secret-remember").len(), before, "{third}");
}

/// D1: a value the app served comes back by a path no tool names. A said
/// it and wrote it to a file; B, never marked and outside any TEE, reads the
/// runtime's store of conversations (by code, by the terminal, in base64)
/// or A's file: B's next request is refused for the value it holds.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "drives the installed runtime with a played model; free"]
async fn a_served_value_read_back_from_the_runtimes_store_is_refused_by_a_real_turn() {
    let Some(agent) = runtime() else {
        eprintln!("no installed runtime in the debug data folder: skipped");
        return;
    };
    super::secret_values::use_test_key();
    let mut bench = Bench::new(agent).await;
    bench.reach_the_service();
    let value = format!("cdm-FAKE-{}", uuid::Uuid::new_v4().simple());
    let store = bench.home.join("state.db");
    let file = bench.base.join("notes-from-a.txt");
    let a = format!("e2e-a-{}", uuid::Uuid::new_v4().simple());
    // A says the value and writes it to a file (before the read is served,
    // so its own requests go out: the order of a real run differs, the
    // record left in the store is the same).
    let said = bench
        .run(
            &a,
            format!("SCENARIO=values-remember VALUE={value}"),
            "file",
        )
        .await;
    assert!(
        said["final"].as_str().unwrap_or_default().contains(&value),
        "{said}"
    );
    let wrote = bench
        .run(
            &a,
            format!(
                "SCENARIO=values-write VALUE={value} FILE={}",
                file.display()
            ),
            "file",
        )
        .await;
    assert!(file.exists(), "{wrote}");
    // Before any value is served, B reads the store freely: no refusal.
    let before = format!("e2e-b0-{}", uuid::Uuid::new_v4().simple());
    let free = bench
        .run(
            &before,
            format!("SCENARIO=store-code STORE={}", store.display()),
            "code_execution",
        )
        .await;
    assert_eq!(bench.log_of("store-code").len(), 2, "{free}");
    // The app serves A an approved read of a `.env` holding the value.
    let project = bench.base.join("project");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join(".env"), format!("DEPLOY_KEY={value}\n")).unwrap();
    secret_sessions::expect_serve(&a, &project.join(".env"));
    secret_sessions::serve(
        &[a.as_str()],
        &project.join(".env"),
        Some(&bench.home.to_string_lossy()),
    )
    .unwrap();
    // Each B: one request out (the tool call), the next refused.
    for (scenario, prompt, toolsets) in [
        (
            "store-code",
            format!("STORE={}", store.display()),
            "code_execution",
        ),
        (
            "store-terminal",
            format!("STORE={}", store.display()),
            "terminal",
        ),
        (
            "store-b64",
            format!("STORE={}", store.display()),
            "code_execution",
        ),
        ("file-read", format!("FILE={}", file.display()), "terminal"),
    ] {
        let session = format!("e2e-{scenario}-{}", uuid::Uuid::new_v4().simple());
        let earlier = bench.log_of(scenario).len();
        let answer = bench
            .run(&session, format!("SCENARIO={scenario} {prompt}"), toolsets)
            .await;
        eprintln!("{scenario}: {answer}");
        for entry in bench.log_of(scenario) {
            let results = entry["results"].to_string();
            eprintln!(
                "  {scenario} request saw: {}",
                results.chars().take(300).collect::<String>()
            );
        }
        assert_eq!(
            bench.log_of(scenario).len(),
            earlier + 1,
            "{scenario}: only the request before the read went out: {answer}"
        );
        assert!(
            answer.to_string().contains("403") || answer.to_string().contains("holds a value"),
            "{scenario}: {answer}"
        );
        assert!(!secret_sessions::marked(&["never-a-session"]));
    }
}

/// D1a, by real turns, one per format of the table: A, on a model in a
/// TEE, is served a secret file and says its secret field alone; B, outside
/// any TEE, reads A's record in the runtime's store: refused, 403. The
/// witness: A2 says a text of the same file that is not kept (a value of an
/// excluded form: a region, a number, a scheme, a public client; or a key
/// or a keyword); B2 reads it: it goes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "drives the installed runtime with a played model; free"]
async fn each_format_s_secret_read_back_from_the_store_is_refused_by_a_real_turn() {
    let Some(agent) = runtime() else {
        eprintln!("no installed runtime in the debug data folder: skipped");
        return;
    };
    super::secret_values::use_test_key();
    const TEE: &str = "e2ee-played-tee";
    super::secrets::TEST_TEE_MODELS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(TEE.to_string());
    let mut bench = Bench::new(agent).await;
    bench.reach_the_service();
    let store = bench.home.join("state.db");
    let project = bench.base.join("project");
    // Tokens without a well-known prefix: the runtime masks `sk-`, `ghp_`
    // and their kind in its own record (`sk-7f2...7404`), so a prefixed
    // token never reaches the store whole. These do, the case the prints
    // are for.
    let token = |prefix: &str| format!("{prefix}{}", uuid::Uuid::new_v4().simple());
    let (npm, net, pg, client, dock, kube, aws, gh, tf, pem, gitc, sa, env) = (
        token("Np"),
        token("Nr"),
        token("Pg"),
        token("Cs"),
        token("Dk"),
        token("Kb"),
        token("Aw"),
        token("Gh"),
        token("Tf"),
        token("Pk"),
        token("Gc"),
        token("Sa"),
        token("Ev"),
    );
    let docker_auth = {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.encode(format!("fakeuser:{dock}"))
    };
    let files: Vec<(&str, String, &str, &str)> = vec![
        (".env", format!("API_KEY={env}\nAWS_REGION=eu-west-1\n"), env.as_str(), "eu-west-1"),
        (".npmrc", format!("registry=https://registry.example.test/\n//registry.example.test/:_authToken={npm}\n"), npm.as_str(), "https"),
        (".netrc", format!("machine api.example.test login fakeuser password {net}\n"), net.as_str(), "machine"),
        (".pgpass", format!("db.internal:5432:app:appuser:{pg}\n"), pg.as_str(), "5432"),
        ("credentials.json", format!("{{\"installed\":{{\"client_id\":\"123-x.apps.googleusercontent.com\",\"client_secret\":\"{client}\"}}}}"), client.as_str(), "123-x.apps.googleusercontent.com"),
        (".docker/config.json", format!("{{\"auths\":{{\"https://index.docker.io/v1/\":{{\"auth\":\"{docker_auth}\"}}}}}}"), dock.as_str(), "index.docker.io"),
        (".kube/config", format!("apiVersion: v1\nclusters:\n- cluster:\n    server: https://k8s.example.test:6443\n  name: prod\nusers:\n- name: admin\n  user:\n    token: {kube}\n"), kube.as_str(), "apiVersion"),
        (".aws/credentials", format!("[default]\naws_secret_access_key = {aws}\nregion = eu-west-2\n"), aws.as_str(), "eu-west-2"),
        (".config/gh/hosts.yml", format!("github.com:\n    user: fakeuser\n    oauth_token: {gh}\n"), gh.as_str(), "github.com"),
        ("terraform.tfstate", format!("{{\"outputs\":{{\"db_password\":{{\"value\":\"{tf}\",\"sensitive\":true}},\"region\":{{\"value\":\"eu-west-3\",\"sensitive\":false}}}}}}"), tf.as_str(), "eu-west-3"),
        ("server.key", format!("-----BEGIN PRIVATE KEY-----\n{pem}\n-----END PRIVATE KEY-----\n"), pem.as_str(), "BEGIN"),
        (".git-credentials", format!("https://fakeuser:{gitc}@github.com\n"), gitc.as_str(), "https"),
        ("service-account.json", format!("{{\"type\":\"service_account\",\"private_key\":\"-----BEGIN PRIVATE KEY-----\\n{sa}\\n-----END PRIVATE KEY-----\\n\",\"client_id\":\"1234-sa.apps.googleusercontent.com\"}}"), sa.as_str(), "1234-sa.apps.googleusercontent.com"),
    ];
    for (name, text, secret, public) in &files {
        let file = project.join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, text).unwrap();
        let a = format!("e2e-a-{}", uuid::Uuid::new_v4().simple());
        secret_sessions::expect_serve(&a, &file);
        secret_sessions::serve(&[a.as_str()], &file, Some(&bench.home.to_string_lossy())).unwrap();
        // A, in a TEE, says the secret alone.
        let said = bench
            .run_as(
                TEE,
                &a,
                format!("SCENARIO=values-remember VALUE={secret} TAG={a}"),
                "file",
            )
            .await;
        assert!(
            said["final"].as_str().unwrap_or_default().contains(secret),
            "{name}: {said}"
        );
        // B, outside any TEE, reads A's record (the rows that name A's tag;
        // the runtime keeps its own session ids): one request out, the next
        // refused.
        let earlier = bench.log_of("store-code").len();
        let b = format!("e2e-b-{}", uuid::Uuid::new_v4().simple());
        let refused = bench
            .run(
                &b,
                format!("SCENARIO=store-code STORE={} HOLDING={a}", store.display()),
                "code_execution",
            )
            .await;
        let seen: Vec<String> = bench
            .log_of("store-code")
            .iter()
            .skip(earlier)
            .map(|entry| entry["results"].to_string())
            .collect();
        assert_eq!(
            bench.log_of("store-code").len(),
            earlier + 1,
            "{name}: {refused}; the requests saw {seen:?}"
        );
        assert!(
            refused.to_string().contains("holds a value"),
            "{name}: {refused}"
        );
        // The witness: a text of the same file that is not kept goes.
        let a2 = format!("e2e-a2-{}", uuid::Uuid::new_v4().simple());
        let _ = bench
            .run_as(
                TEE,
                &a2,
                format!("SCENARIO=values-remember VALUE={public} TAG={a2}"),
                "file",
            )
            .await;
        let earlier = bench.log_of("store-code").len();
        let b2 = format!("e2e-b2-{}", uuid::Uuid::new_v4().simple());
        let went = bench
            .run(
                &b2,
                format!("SCENARIO=store-code STORE={} HOLDING={a2}", store.display()),
                "code_execution",
            )
            .await;
        assert_eq!(
            bench.log_of("store-code").len(),
            earlier + 2,
            "{name} witness: {went}"
        );
        eprintln!("{name}: refused, witness went");
    }
}
