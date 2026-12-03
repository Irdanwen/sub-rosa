//! The branch of a chat in Code mode (lot X2, the defect of C4.1b named in
//! ADR-0146, fourth pass): the runtime makes the branch in its run's own
//! home, and the window must find it there, so that it reaches Rust
//! (`code_meeting_branched`) instead of failing before.

// The helpers of these tests (a fake environment, a fake admin, a runtime
// block_on) unwrap what a failing test should stop on.
#![allow(clippy::unwrap_used)]

use std::io::{Read, Write};
use std::os::unix::process::CommandExt as _;
use std::process::Command;

use super::seam::ReaderTable;
use super::*;
use crate::hermes_bridge::home_split;

fn connection(base_url: String, home: &Path) -> HermesBridgeConnection {
    HermesBridgeConnection {
        base_url,
        ws_url: String::new(),
        token: "token".into(),
        port: 0,
        command: String::new(),
        hermes_home: home.to_string_lossy().into_owned(),
        cwd: None,
        working_dir: None,
        provider_proxy_port: 0,
        pid: 0,
        sandboxed: true,
        full_mode: false,
    }
}

/// A dashboard of the tests' own, standing for the runtime of the run: it
/// answers the session list of its home and says what it was asked.
fn fake_dashboard(
    body: serde_json::Value,
) -> (
    String,
    std::sync::mpsc::Receiver<String>,
    std::thread::JoinHandle<()>,
) {
    fake_dashboard_n(body, 1)
}

/// The same dashboard, answering `answers` requests (a test that must see a
/// second request made, and not only a first).
fn fake_dashboard_n(
    body: serde_json::Value,
    answers: usize,
) -> (
    String,
    std::sync::mpsc::Receiver<String>,
    std::thread::JoinHandle<()>,
) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap_or_else(|error| panic!("the fake dashboard has no port: {error}"));
    let address = listener
        .local_addr()
        .unwrap_or_else(|error| panic!("the fake dashboard has no address: {error}"));
    let url = format!("http://{address}");
    let (asked, heard) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || {
        for _ in 0..answers {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let mut buffer = [0u8; 4096];
            let read = stream.read(&mut buffer).unwrap_or(0);
            let request = String::from_utf8_lossy(&buffer[..read]).to_string();
            let _ = asked.send(request.lines().next().unwrap_or("").to_string());
            let text = body.to_string();
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
                text.len()
            );
        }
    });
    (url, heard, thread)
}

#[test]
fn a_branch_of_a_chat_in_code_mode_is_found_in_its_runs_home() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let data = tempfile::tempdir().unwrap();
    // The two homes, as the app lays them out: the list of chats reads these.
    let sandboxed = home_split::sandboxed_home(&data.path().join("hermes"));
    std::fs::create_dir_all(&sandboxed).unwrap();
    std::fs::create_dir_all(home_split::shared_home(&sandboxed)).unwrap();

    let session = "20261201_090000_c0de01";
    let (url, heard, thread) = fake_dashboard(serde_json::json!({
        "sessions": [
            {"id": session, "parent_session_id": null},
            {"id": "20261201_090500_fork01", "parent_session_id": session},
            {"id": "20261201_080000_other1", "parent_session_id": "somewhere_else"},
        ],
        "total": 3,
    }));
    let completion = rt
        .block_on(
            crate::hermes_bridge::headless::start_provider_proxy_with_window("m".into(), None),
        )
        .unwrap();
    // A live process, in a group of its own, that the test ends itself.
    let child = Command::new("/bin/sleep")
        .arg("60")
        .process_group(0)
        .spawn()
        .unwrap();
    lock(&RUNTIMES).insert(
        session.to_string(),
        CodeRuntime {
            run_id: "run_x2".into(),
            folder: PathBuf::from("/p"),
            home: data.path().join("hermes-code-run_x2"),
            child,
            connection: connection(url, &data.path().join("hermes-code-run_x2")),
            egress: None,
            _completion: completion,
            relay: None,
            mark: String::new(),
            locked: false,
        },
    );

    // The mode runtimes' connection: its home is where the data folder is
    // read from. It knows nothing of the branch.
    let connections = [connection("http://127.0.0.1:9".into(), &sandboxed)];
    let path = format!(
        "/api/sessions?limit=100&offset=0&{}={session}&order=recent",
        home_split::BRANCHES_OF
    );
    let page = rt
        .block_on(home_split::api_json(
            &connections,
            reqwest::Method::GET,
            &path,
            None,
        ))
        .unwrap();

    let removed = lock(&RUNTIMES).remove(session);
    if let Some(mut runtime) = removed {
        let _ = runtime.child.kill();
        let _ = runtime.child.wait();
    }
    let _ = thread.join();

    // Only the branch of the source comes back, with its parent named: what
    // the window's lookup (`findBranchStoredId`) needs.
    let ids: Vec<&str> = page["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|session| session["id"].as_str())
        .collect();
    assert_eq!(ids, ["20261201_090500_fork01"]);
    // And the run's runtime was asked, without the word that is the app's.
    let asked = heard.recv().unwrap();
    assert!(
        asked.starts_with("GET /api/sessions?limit=100&offset=0&order=recent"),
        "{asked}"
    );
    assert!(!asked.contains(home_split::BRANCHES_OF), "{asked}");
}

#[test]
fn a_chat_with_no_runtime_of_its_own_has_no_route() {
    let data = tempfile::tempdir().unwrap();
    assert!(route_for(data.path(), "20261201_090000_c0de02").is_none());
}

const FORK_ID: &str = "20261201_090500_fork01";

/// A chat in Code mode with a live runtime of its own, a fork of it made in
/// the run's home, and a dashboard standing for that runtime. Returns what a
/// test needs and ends the runtime when dropped.
struct Forked {
    data: tempfile::TempDir,
    sandboxed: PathBuf,
    url: String,
    heard: std::sync::mpsc::Receiver<String>,
    thread: Option<std::thread::JoinHandle<()>>,
    session: String,
    answers: usize,
}

impl Drop for Forked {
    fn drop(&mut self) {
        let removed = lock(&RUNTIMES).remove(&self.session);
        if let Some(mut runtime) = removed {
            let _ = runtime.child.kill();
            let _ = runtime.child.wait();
        }
        if let Some(thread) = self.thread.take() {
            // The dashboard answers a number of requests: end it if nobody came.
            for _ in 0..self.answers {
                let _ = std::net::TcpStream::connect(self.url.trim_start_matches("http://"));
            }
            let _ = thread.join();
        }
    }
}

fn forked(session: &str, reply: serde_json::Value) -> Forked {
    forked_with(session, reply, 1)
}

fn forked_with(session: &str, reply: serde_json::Value, answers: usize) -> Forked {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let data = tempfile::tempdir().unwrap();
    let sandboxed = home_split::sandboxed_home(&data.path().join("hermes"));
    std::fs::create_dir_all(&sandboxed).unwrap();
    std::fs::create_dir_all(home_split::shared_home(&sandboxed)).unwrap();
    crate::code_review::write_timeline_record_for_tests(
        data.path(),
        session,
        "run_x2",
        Path::new("/p"),
    );
    // The window tells Rust of the fork before it opens it.
    assert!(crate::code_review::branch::adopt(data.path(), session, FORK_ID).unwrap());
    let (url, heard, thread) = fake_dashboard_n(reply, answers);
    let completion = rt
        .block_on(
            crate::hermes_bridge::headless::start_provider_proxy_with_window("m".into(), None),
        )
        .unwrap();
    let child = Command::new("/bin/sleep")
        .arg("60")
        .process_group(0)
        .spawn()
        .unwrap();
    let home = data.path().join("hermes-code-run_x2");
    lock(&RUNTIMES).insert(
        session.to_string(),
        CodeRuntime {
            run_id: "run_x2".into(),
            folder: PathBuf::from("/p"),
            home: home.clone(),
            child,
            connection: connection(url.clone(), &home),
            egress: None,
            _completion: completion,
            relay: None,
            mark: String::new(),
            locked: false,
        },
    );
    Forked {
        data,
        sandboxed,
        url,
        heard,
        thread: Some(thread),
        session: session.to_string(),
        answers,
    }
}

/// Bifurcate, send, and the answer returns to the fork: a message of the fork
/// read through the app's own door (`api_json`, what the window's calls use)
/// reaches the runtime of its source, which holds the fork in the run's home.
#[test]
fn a_fork_is_served_by_its_sources_runtime_and_its_answer_comes_back_to_it() {
    let session = "20261201_090000_e2e001";
    let setup = forked(
        session,
        serde_json::json!({"messages": [{"role": "assistant", "content": "the fork's answer"}]}),
    );
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let connections = [connection("http://127.0.0.1:9".into(), &setup.sandboxed)];
    let path = format!("/api/sessions/{FORK_ID}/messages");
    let answer = rt
        .block_on(home_split::api_json(
            &connections,
            reqwest::Method::GET,
            &path,
            None,
        ))
        .unwrap();
    assert_eq!(answer["messages"][0]["content"], "the fork's answer");
    // The runtime of the SOURCE was asked, for the FORK's session.
    let asked = setup.heard.recv().unwrap();
    assert!(
        asked.starts_with(&format!("GET /api/sessions/{FORK_ID}/messages")),
        "{asked}"
    );
}

/// Without the record of the fork, the same read goes to the two homes and
/// never to the run's runtime: this is the defect the record mends.
#[test]
fn a_chat_that_is_not_a_fork_is_not_served_by_that_runtime() {
    let session = "20261201_090000_e2e002";
    let setup = forked(session, serde_json::json!({"messages": []}));
    assert_eq!(
        route_kind(setup.data.path(), "20261201_090900_plain1"),
        "none"
    );
    assert_eq!(route_kind(setup.data.path(), FORK_ID), "live");
    assert_eq!(route_kind(setup.data.path(), session), "live");
}

fn route_kind(data: &Path, session: &str) -> &'static str {
    match route_for(data, session) {
        Some(CodeRoute::Live(_)) => "live",
        Some(CodeRoute::Home { .. }) => "home",
        None => "none",
    }
}

/// The fork is in its source's run: the same record (folder and run), the
/// same connection (the same home, so the same trust file, the same rules
/// plugin and the same jail), and the same secret hold.
#[test]
fn a_fork_keeps_the_trust_the_rules_and_the_jail_of_its_source() {
    let session = "20261201_090000_e2e003";
    let setup = forked(session, serde_json::json!({}));
    let data = setup.data.path();
    // Trust and folder: one record.
    assert_eq!(
        crate::code_review::record_in(data, FORK_ID),
        crate::code_review::record_in(data, session)
    );
    // The jail and the home: one connection.
    let (Some(CodeRoute::Live(of_fork)), Some(CodeRoute::Live(of_source))) =
        (route_for(data, FORK_ID), route_for(data, session))
    else {
        panic!("a fork and its source are both read through the runtime")
    };
    assert_eq!(of_fork.hermes_home, of_source.hermes_home);
    assert_eq!(of_fork.base_url, of_source.base_url);
    assert_eq!(of_fork.token, of_source.token);
    assert!(of_fork.sandboxed);
    // The rules' secret hold is the home's: a source that received a secret
    // holds the fork's requests to a model in a TEE, through the run's proxy.
    use crate::code::rules::secret_sessions;
    let _held = secret_sessions::TEST_FOLDER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let marks = tempfile::tempdir().unwrap();
    secret_sessions::use_dir(marks.path());
    let home = of_source.hermes_home.clone();
    secret_sessions::mark_in(session, Some(&home));
    let body = br#"{"model":"m","messages":[{"role":"user","content":"hi"}]}"#;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let refused = rt.block_on(secret_sessions::run_refusal(
        body,
        &home,
        &[session.to_string()],
        |model| async move { crate::code::rules::secrets::ModelFacts::unknown(&model) },
    ));
    secret_sessions::forget(&[session]);
    assert!(
        refused.is_some(),
        "the fork's requests go to a model that is not in a TEE"
    );
}

/// When Code mode leaves the run, the fork is an ordinary chat again.
#[test]
fn a_fork_is_an_ordinary_chat_again_once_its_source_leaves_the_run() {
    let session = "20261201_090000_e2e004";
    let setup = forked(session, serde_json::json!({}));
    assert_eq!(route_kind(setup.data.path(), FORK_ID), "live");
    crate::code_review::write_timeline_record_for_tests(
        setup.data.path(),
        session,
        "run_other",
        Path::new("/p"),
    );
    assert_eq!(route_kind(setup.data.path(), FORK_ID), "none");
}

/// The list of chats shows a fork of a chat in Code mode (it lives in the
/// run's home, which the two homes' list never reads), asked of the run's
/// runtime for the ids the app recorded, and no other session of that home.
#[test]
fn the_list_shows_the_fork_and_no_other_session_of_the_runs_home() {
    let session = "20261201_090000_e2e005";
    let setup = forked_with(
        session,
        serde_json::json!({"sessions": [
            {"id": FORK_ID, "parent_session_id": session, "started_at": 5.0, "last_active": 9.0},
            {"id": "20261201_070000_stray1", "parent_session_id": session, "started_at": 6.0},
            {"id": "20261201_070100_stray2", "parent_session_id": null, "started_at": 7.0},
        ], "total": 3}),
        2,
    );
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let connections = [connection("http://127.0.0.1:9".into(), &setup.sandboxed)];
    let page = serde_json::json!({
        "sessions": [{"id": "20261201_060000_plain1", "started_at": 1.0, "last_active": 2.0}],
        "total": 1,
    });
    let listed = rt.block_on(home_split::with_followed_branches(
        &connections,
        "/api/sessions?limit=20&offset=0&order=recent",
        page.clone(),
    ));
    let ids: Vec<&str> = listed["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["id"].as_str())
        .collect();
    // Newest first; the stray sessions of the run's home are not the app's.
    assert_eq!(ids, [FORK_ID, "20261201_060000_plain1"]);
    assert_eq!(listed["total"], 2);
    // A later page adds nothing: the fork is on the first (the runtime would
    // answer a second ask, so a page that asked it would show the fork again).
    let later = rt.block_on(home_split::with_followed_branches(
        &connections,
        "/api/sessions?limit=20&offset=20&order=recent",
        page.clone(),
    ));
    assert_eq!(later, page);
}

/// With no fork recorded, the list is the two homes' alone.
#[test]
fn the_list_is_untouched_when_no_fork_follows_a_run() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let data = tempfile::tempdir().unwrap();
    let sandboxed = home_split::sandboxed_home(&data.path().join("hermes"));
    std::fs::create_dir_all(&sandboxed).unwrap();
    let connections = [connection("http://127.0.0.1:9".into(), &sandboxed)];
    let page = serde_json::json!({"sessions": [{"id": "x"}], "total": 1});
    let listed = rt.block_on(home_split::with_followed_branches(
        &connections,
        "/api/sessions?limit=20&offset=0",
        page.clone(),
    ));
    assert_eq!(listed, page);
}

/// What stays a reading of the text, because it needs the running app (the
/// window's handle and its database): the sweep's wiring, the list's, the
/// service's, the commands'. What `connect`, the hand over and the stop do
/// with a fork is tested by behaviour above.
#[test]
fn the_wiring_that_needs_the_app_names_the_fork_where_it_must() {
    let runtime = include_str!("code_runtime.rs");
    let body = |from: &str, to: &str| {
        let start = runtime.find(from).unwrap();
        let rest = &runtime[start..];
        &rest[..rest.find(to).unwrap()]
    };
    // The read of the conversation names the fork's source first.
    let route = body("pub(crate) fn route_for(", "\n/// A short, stable name");
    let named = route.find("branch::root_of(data_dir, session_id)").unwrap();
    assert!(named < route.find("record_in(data_dir, session_id)").unwrap());
    // Both ways a home goes (the stop and the sweep) come through the settle.
    assert!(body(
        "async fn hand_back(",
        "\n/// What follows a give back"
    )
    .contains(
        "let outcome = give_back(app, data_dir, home, run, session).await;\n    settle_hand_back(data_dir, home, run, outcome);"
    ));
    // The stop hands the run's home back with the run's own ids.
    assert!(body(
        "pub(crate) async fn finish(",
        "\n/// The chat's runtime removed and stopped"
    )
    .contains("hand_back(app, &data_dir, &home, RunId(run_id), SessionId(session_id)).await;"));
    let sweep = body("async fn sweep_homes(", "\n/// The sweep at launch");
    assert!(sweep.contains("hand_back(app, data_dir, &path, RunId(&run_id), SessionId(&session))"));
    assert!(sweep.contains("forget_forks_of_gone_home(data_dir, &path, &run_id)"));

    let review = include_str!("../code_review/mod.rs");
    let start = review.find("pub async fn code_review_start(").unwrap();
    let start = &review[start..review[start..].find("\nasync fn stop_record").unwrap() + start];
    assert!(start.contains("fork_root(&app, request.session_id.trim())"));
    assert!(start.contains("StartOnRecord::RefuseFork => return Err(fork_folder_refusal())"));
    // The asker is a fork when the chat that serves it is not the chat asked.
    assert!(start.contains("session_id != request.session_id.trim(),"));
    // The list adds the forks, the service follows them again after a restart.
    let split = include_str!("home_split.rs");
    assert!(split.contains("Ok(with_followed_branches(connections, path, page).await)"));
    assert!(review.contains("crate::code::service::alias_branch(&fork, &review.session_id)"));
    let command = include_str!("../code/meeting/commands.rs");
    let branched = command.find("pub async fn code_meeting_branched(").unwrap();
    assert!(command[branched..].contains("if crate::code_review::branch::adopt("));
    assert!(command[branched..].contains("alias_branch("));
}

// ---- the behaviour of `connect` for a fork, with the app's answers faked ----

/// What `connect` asked the app, for a fork and for any chat: the fake env
/// answers as a followed, sandboxed, jailed run and writes each question down.
struct FakeEnv {
    data: PathBuf,
    jail: bool,
    asked: Mutex<Vec<String>>,
    meeting: bool,
    followed_run: Option<(String, PathBuf)>,
}

impl FakeEnv {
    fn new(data: &Path) -> Self {
        Self {
            data: data.to_path_buf(),
            jail: true,
            asked: Mutex::new(Vec::new()),
            meeting: false,
            followed_run: Some(("run_x2".into(), PathBuf::from("/p"))),
        }
    }

    fn note(&self, what: &str, session: &str) {
        self.asked.lock().unwrap().push(format!("{what} {session}"));
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

impl ConnectEnv for FakeEnv {
    fn data_dir(&self) -> Result<PathBuf, AppError> {
        Ok(self.data.clone())
    }

    fn jail(&self) -> bool {
        self.jail
    }

    async fn followed_run(
        &self,
        session: SessionId<'_>,
    ) -> Result<Option<(String, PathBuf)>, AppError> {
        self.note("followed", session.0);
        Ok(self.followed_run.clone())
    }

    async fn home_of(&self, _data_dir: &Path, session: SessionId<'_>) -> Home {
        self.note("home", session.0);
        Home::Sandboxed
    }

    async fn is_meeting_chat(&self, session: SessionId<'_>) -> Result<bool, AppError> {
        self.note("meeting", session.0);
        Ok(self.meeting)
    }

    async fn record_mark(&self, run: RunId<'_>, mark: Option<bool>) {
        self.note(&format!("mark {mark:?}"), run.0);
    }

    async fn start(
        &self,
        session: SessionId<'_>,
        run: RunId<'_>,
        _folder: &Path,
    ) -> Result<Option<HermesBridgeConnection>, AppError> {
        self.note(&format!("start {}", run.0), session.0);
        Ok(Some(connection(
            "http://127.0.0.1:1".into(),
            &self.data.join("hermes-code-run_x2"),
        )))
    }
}

fn block_on<T>(future: impl std::future::Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(future)
}

/// A fork connects to the runtime of its source, and everything `connect`
/// asks the app is about the SOURCE: its run followed, its home, its meeting
/// (kills the mutant that resolves the source and then reads the fork).
#[test]
fn a_fork_connects_to_its_sources_runtime_and_asks_about_the_source() {
    let session = "20261201_090000_cn0001";
    let setup = forked(session, serde_json::json!({}));
    let env = FakeEnv::new(setup.data.path());
    let connected = block_on(connect_with(&env, FORK_ID)).unwrap();
    assert_eq!(connected.run_id.as_deref(), Some("run_x2"));
    assert_eq!(connected.connection.unwrap().base_url, setup.url);
    let asked = env.asked();
    assert!(!asked.is_empty());
    assert!(
        asked.iter().all(|line| line.ends_with(session)),
        "asked about something else than the source: {asked:?}"
    );
    assert!(
        asked.iter().any(|line| line.starts_with("followed ")),
        "{asked:?}"
    );
    // The source itself is answered the same way.
    let own = block_on(connect_with(&env, session)).unwrap();
    assert_eq!(own.run_id, connected.run_id);
}

/// A fork whose source's Code mode ended, or moved to another run, is an
/// ordinary chat: nothing of the source's is asked, and no runtime is meant.
#[test]
fn a_fork_of_a_source_that_left_the_run_connects_as_an_ordinary_chat() {
    let session = "20261201_090000_cn0002";
    let setup = forked(session, serde_json::json!({}));
    // Another run on the source: the fork was made in the first.
    crate::code_review::write_timeline_record_for_tests(
        setup.data.path(),
        session,
        "run_other",
        Path::new("/p"),
    );
    let env = FakeEnv::new(setup.data.path());
    let connected = block_on(connect_with(&env, FORK_ID)).unwrap();
    assert!(connected.connection.is_none() && connected.run_id.is_none());
    assert!(
        env.asked().iter().all(|line| line.ends_with(FORK_ID)),
        "{:?}",
        env.asked()
    );
    assert!(!env.asked().iter().any(|line| line.starts_with("followed ")));
}

/// A fork whose source is not followed is refused like its source would be:
/// a message to a run nobody follows is never sent.
#[test]
fn a_fork_is_refused_as_its_source_would_be() {
    let session = "20261201_090000_cn0003";
    let setup = forked(session, serde_json::json!({}));
    let mut env = FakeEnv::new(setup.data.path());
    env.followed_run = None;
    let error = block_on(connect_with(&env, FORK_ID)).unwrap_err();
    assert_eq!(error.code, REFUSED_UNFOLLOWED);
    // Nothing started, nothing asked about the fork.
    assert!(!env.asked().iter().any(|line| line.starts_with("start ")));
    assert!(env.asked().iter().all(|line| line.ends_with(session)));
}

/// A stop in progress for the SOURCE refuses the fork's message too.
#[test]
fn a_fork_waits_for_its_sources_stop() {
    let session = "20261201_090000_cn0004";
    let setup = forked(session, serde_json::json!({}));
    let _stopping = stopping(session);
    let env = FakeEnv::new(setup.data.path());
    let error = block_on(connect_with(&env, FORK_ID)).unwrap_err();
    assert_eq!(error.code, REFUSED_STOPPING);
}

// ---- the hand over of a run's home, with the runtime's admin script faked ----

struct Held {
    held: Mutex<std::collections::BTreeMap<(String, String), serde_json::Value>>,
    asked: Mutex<Vec<(String, serde_json::Value)>>,
}

impl Held {
    fn new(held: &[(&Path, serde_json::Value)]) -> Arc<Self> {
        Arc::new(Self {
            held: Mutex::new(
                held.iter()
                    .map(|(home, session)| {
                        (
                            (
                                home.to_string_lossy().into_owned(),
                                session["id"].as_str().unwrap_or("").to_string(),
                            ),
                            session.clone(),
                        )
                    })
                    .collect(),
            ),
            asked: Mutex::new(Vec::new()),
        })
    }

    fn admin(self: &Arc<Self>) -> Admin {
        let homes = self.clone();
        Arc::new(move |home, request| {
            let home = home.to_string_lossy().into_owned();
            homes
                .asked
                .lock()
                .unwrap()
                .push((home.clone(), request.clone()));
            let id = request["session_id"].as_str().unwrap_or("").to_string();
            if request["op"] == "export_session" {
                return Ok(match homes.held.lock().unwrap().get(&(home, id)) {
                    Some(session) => (200, serde_json::json!([session])),
                    None => (404, serde_json::json!("no such session")),
                });
            }
            for session in request["sessions"].as_array().cloned().unwrap_or_default() {
                let id = session["id"].as_str().unwrap_or("").to_string();
                homes
                    .held
                    .lock()
                    .unwrap()
                    .insert((home.clone(), id), session);
            }
            Ok((200, serde_json::json!({"ok": true})))
        })
    }

    fn holds(&self, home: &Path, id: &str) -> bool {
        self.held
            .lock()
            .unwrap()
            .contains_key(&(home.to_string_lossy().into_owned(), id.to_string()))
    }
}

fn chat(id: &str, parent: Option<&str>, text: &str) -> serde_json::Value {
    serde_json::json!({"id": id, "parent_session_id": parent, "messages": [
        {"role": "user", "content": text, "timestamp": 1.0, "session_id": id}
    ]})
}

const SRC: &str = "20261201_090000_ho0001";
const RUN_ID: &str = "run_ab";

struct Moved {
    data: tempfile::TempDir,
    sandboxed: PathBuf,
    home: PathBuf,
    reader: PathBuf,
}

impl Moved {
    fn homes(&self) -> Homes<'_> {
        Homes {
            sandboxed: &self.sandboxed,
            home: &self.home,
            reader: &self.reader,
        }
    }
}

fn moved() -> Moved {
    let data = tempfile::tempdir().unwrap();
    let sandboxed = data.path().join("hermes-sandboxed");
    let home = home_path(data.path(), RUN_ID).unwrap();
    std::fs::create_dir_all(&sandboxed).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    crate::code_review::write_timeline_record_for_tests(data.path(), SRC, RUN_ID, Path::new("/p"));
    assert!(crate::code_review::branch::adopt(data.path(), SRC, FORK_ID).unwrap());
    let reader = data.path().join("reader.sb");
    Moved {
        data,
        sandboxed,
        home,
        reader,
    }
}

/// The app's take in carries the forks recorded for the run, and records them
/// as given: a fork made before Code mode's run is in the run's home with its
/// chat (kills the mutants that carry none, or another run's).
#[test]
fn the_take_in_carries_the_forks_recorded_for_the_run() {
    let moved = moved();
    let homes = Held::new(&[
        (&moved.sandboxed, chat(SRC, None, "hello")),
        (&moved.sandboxed, chat(FORK_ID, Some(SRC), "a fork")),
    ]);
    block_on(take_in_core(
        homes.admin(),
        moved.data.path(),
        &moved.homes(),
        RunId(RUN_ID),
        SessionId(SRC),
    ))
    .unwrap();
    assert!(homes.holds(&moved.home, SRC));
    assert!(homes.holds(&moved.home, FORK_ID), "the fork stayed behind");
    let recorded = code_handoff::load(moved.data.path(), RUN_ID).unwrap();
    assert!(recorded.given.contains_key(FORK_ID));
    assert!(moved.home.join(IMPORTED_MARK).is_file());
    // A fork recorded for another run is not carried.
    let other = tempfile::tempdir().unwrap();
    let elsewhere = home_path(other.path(), "run_cd").unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    crate::code_review::write_timeline_record_for_tests(
        other.path(),
        SRC,
        "run_cd",
        Path::new("/p"),
    );
    let homes = Held::new(&[
        (&moved.sandboxed, chat(SRC, None, "hello")),
        (&moved.sandboxed, chat(FORK_ID, Some(SRC), "a fork")),
    ]);
    block_on(take_in_core(
        homes.admin(),
        other.path(),
        &Homes {
            sandboxed: &moved.sandboxed,
            home: &elsewhere,
            reader: &moved.reader,
        },
        RunId("run_cd"),
        SessionId(SRC),
    ))
    .unwrap();
    assert!(!homes.holds(&elsewhere, FORK_ID));
}

/// And the give back brings back the fork made in the run's home, next to its
/// chat.
#[test]
fn the_give_back_brings_back_the_forks_made_in_the_run() {
    let moved = moved();
    let homes = Held::new(&[(&moved.sandboxed, chat(SRC, None, "hello"))]);
    block_on(take_in_core(
        homes.admin(),
        moved.data.path(),
        &moved.homes(),
        RunId(RUN_ID),
        SessionId(SRC),
    ))
    .unwrap();
    // The runtime forks inside the run's home.
    homes.held.lock().unwrap().insert(
        (
            moved.home.to_string_lossy().into_owned(),
            FORK_ID.to_string(),
        ),
        chat(FORK_ID, Some(SRC), "made in the run"),
    );
    let returned = block_on(give_back_core(
        homes.admin(),
        moved.data.path(),
        &moved.homes(),
        RunId(RUN_ID),
        SessionId(SRC),
    ))
    .unwrap();
    assert!(
        matches!(returned, code_handoff::Returned::Imported { ref ids } if ids.contains(&FORK_ID.to_string())),
        "{returned:?}"
    );
    assert!(homes.holds(&moved.sandboxed, FORK_ID));
}

/// A home given back is removed and the forks recorded for its run are
/// forgotten with it: they are ordinary chats now. The stop and the sweep
/// both settle a home this way (kills: no forgetting, the wrong run, the
/// forgetting while the home stays).
#[test]
fn a_home_given_back_takes_the_forks_records_with_it() {
    let moved = moved();
    settle_hand_back(moved.data.path(), &moved.home, RunId(RUN_ID), Ok(None));
    assert!(!moved.home.exists());
    assert!(crate::code_review::branch::of_run(moved.data.path(), SRC, RUN_ID).is_empty());
    assert!(!crate::code_review::branch::followed_all(moved.data.path())
        .iter()
        .any(|(branch, _)| branch == FORK_ID));
}

#[test]
fn a_home_the_conversation_cannot_leave_keeps_the_forks_records() {
    let moved = moved();
    let failed = Err(AppError::new("code_runtime_conversation_failed", "no"));
    settle_hand_back(moved.data.path(), &moved.home, RunId(RUN_ID), failed);
    assert!(moved.home.exists());
    assert_eq!(
        crate::code_review::branch::of_run(moved.data.path(), SRC, RUN_ID),
        [FORK_ID.to_string()]
    );
}

#[test]
fn another_runs_forks_survive_a_home_going_away() {
    let moved = moved();
    crate::code_review::write_timeline_record_for_tests(
        moved.data.path(),
        "20261201_090000_ho0002",
        "run_cd",
        Path::new("/p"),
    );
    assert!(crate::code_review::branch::adopt(
        moved.data.path(),
        "20261201_090000_ho0002",
        "20261201_090500_fork02"
    )
    .unwrap());
    settle_hand_back(moved.data.path(), &moved.home, RunId(RUN_ID), Ok(None));
    assert_eq!(
        crate::code_review::branch::of_run(moved.data.path(), "20261201_090000_ho0002", "run_cd"),
        ["20261201_090500_fork02".to_string()]
    );
}

/// A run's conversation kept by the sandboxed home is archived, and the home
/// goes: the forks' records go too. One that cannot be archived keeps both.
#[test]
fn a_conversation_that_is_archived_lets_the_home_and_the_records_go() {
    let moved = moved();
    let kept = Ok(Some(code_handoff::Returned::Kept {
        reason: "the chat moved".into(),
        export: serde_json::json!([chat(SRC, None, "hello")]),
    }));
    settle_hand_back(moved.data.path(), &moved.home, RunId(RUN_ID), kept);
    assert!(!moved.home.exists());
    assert!(crate::code_review::branch::of_run(moved.data.path(), SRC, RUN_ID).is_empty());
}

#[test]
fn a_home_that_cannot_be_removed_keeps_the_forks_records() {
    // The conversation went back, but the home could not be removed (a folder
    // inside it refuses): the home is still there, so the records stay for
    // the sweep. They are forgotten with the home, not before.
    use std::os::unix::fs::PermissionsExt as _;
    let moved = moved();
    let stuck = moved.home.join("stuck");
    std::fs::create_dir_all(&stuck).unwrap();
    std::fs::write(stuck.join("file"), b"x").unwrap();
    std::fs::set_permissions(&stuck, std::fs::Permissions::from_mode(0o500)).unwrap();
    settle_hand_back(moved.data.path(), &moved.home, RunId(RUN_ID), Ok(None));
    let still_there = moved.home.exists();
    let kept = crate::code_review::branch::of_run(moved.data.path(), SRC, RUN_ID).len();
    std::fs::set_permissions(&stuck, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(still_there, "the home was removed after all");
    assert_eq!(kept, 1);
}

/// The run the code service follows must be the run the chat's record names:
/// another run followed is no run followed, for a fork as for its source
/// (kills the answer that only asks whether some run is followed).
#[test]
fn a_run_followed_that_is_not_the_recorded_one_is_not_followed() {
    let session = "20261201_090000_cn0005";
    let setup = forked(session, serde_json::json!({}));
    let mut env = FakeEnv::new(setup.data.path());
    env.followed_run = Some(("run_other".into(), PathBuf::from("/p")));
    for chat in [FORK_ID, session] {
        let error = block_on(connect_with(&env, chat)).unwrap_err();
        assert_eq!(error.code, REFUSED_UNFOLLOWED, "{chat}");
    }
    assert!(!env.asked().iter().any(|line| line.starts_with("start ")));
}

/// The secret mark follows the conversation back into the sandboxed home
/// (kills the give back that forgets to carry it).
#[test]
fn the_give_back_carries_the_secret_mark_into_the_sandboxed_home() {
    use crate::code::rules::secret_sessions as marks;
    let _guard = marks::TEST_FOLDER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let moved = moved();
    marks::use_dir(moved.data.path());
    let homes = Held::new(&[(&moved.sandboxed, chat(SRC, None, "hello"))]);
    block_on(take_in_core(
        homes.admin(),
        moved.data.path(),
        &moved.homes(),
        RunId(RUN_ID),
        SessionId(SRC),
    ))
    .unwrap();
    // The secret was read in the run's home.
    marks::mark_in(SRC, Some(&moved.home.to_string_lossy()));
    let lives = || -> Option<String> {
        let text = std::fs::read_to_string(moved.data.path().join(marks::FILE_NAME)).ok()?;
        let file: serde_json::Value = serde_json::from_str(&text).ok()?;
        file["session_homes"][SRC].as_str().map(str::to_string)
    };
    assert_eq!(lives().as_deref(), Some(&*moved.home.to_string_lossy()));
    block_on(give_back_core(
        homes.admin(),
        moved.data.path(),
        &moved.homes(),
        RunId(RUN_ID),
        SessionId(SRC),
    ))
    .unwrap();
    // Marked where it was and in the sandboxed home too: every home.
    assert_eq!(lives().as_deref(), Some("?"));
    marks::forget(&[SRC]);
}

// ---- what a hand over takes from the running app, given to it (X2, final, B-f) ----

/// What the fake [`Seam`] was asked: the homes the readers were asked for,
/// and the Python and table the admin script was made over.
#[derive(Default)]
struct SeamAsked {
    readers_for: Mutex<Vec<(PathBuf, PathBuf, PathBuf)>>,
    admin_over: Mutex<Vec<(PathBuf, ReaderTable)>>,
}

const PYTHON: &str = "/py/python";
const SANDBOXED_READER: &str = "/sb-reader";

fn seam_of<'a>(held: &'a Arc<Held>, asked: &'a Arc<SeamAsked>, readers_fail: bool) -> Seam<'a> {
    let for_readers = asked.clone();
    let for_admin = asked.clone();
    Seam {
        readers: Box::new(move |homes| {
            for_readers.readers_for.lock().unwrap().push((
                homes.sandboxed.to_path_buf(),
                homes.home.to_path_buf(),
                homes.reader.to_path_buf(),
            ));
            if readers_fail {
                return Err(AppError::new("hermes_sandboxed_reader_unavailable", "no"));
            }
            Ok(readers_of(homes, PathBuf::from(SANDBOXED_READER)))
        }),
        admin: Box::new(move |python, table| {
            for_admin
                .admin_over
                .lock()
                .unwrap()
                .push((python.to_path_buf(), table));
            held.admin()
        }),
    }
}

/// A hand over asks for the readers of the homes it moves between, makes its
/// admin script over the Python it was given and over THAT table (the two
/// homes, each under its reader), and then moves the conversation. Kills the
/// hand over that makes its admin script over no readers (M9), over another
/// home's, or never asks.
#[test]
fn a_hand_over_makes_its_admin_script_over_the_readers_of_its_homes() {
    let moved = moved();
    let held = Held::new(&[(&moved.sandboxed, chat(SRC, None, "hello"))]);
    let asked = Arc::new(SeamAsked::default());
    block_on(take_in_via(
        &seam_of(&held, &asked, false),
        moved.data.path(),
        &moved.homes(),
        Path::new(PYTHON),
        RunId(RUN_ID),
        SessionId(SRC),
    ))
    .unwrap();
    assert_eq!(
        *asked.readers_for.lock().unwrap(),
        [(
            moved.sandboxed.clone(),
            moved.home.clone(),
            moved.reader.clone()
        )]
    );
    assert_eq!(
        *asked.admin_over.lock().unwrap(),
        [(
            PathBuf::from(PYTHON),
            readers_of(&moved.homes(), PathBuf::from(SANDBOXED_READER))
        )]
    );
    assert!(held.holds(&moved.home, SRC));
    assert!(moved.home.join(IMPORTED_MARK).is_file());
}

/// Readers that cannot be made end the hand over before anything moves: no
/// admin script is made, nothing is asked of a home, no mark is written.
#[test]
fn a_hand_over_whose_readers_cannot_be_made_moves_nothing() {
    let moved = moved();
    let held = Held::new(&[(&moved.sandboxed, chat(SRC, None, "hello"))]);
    let asked = Arc::new(SeamAsked::default());
    let error = block_on(take_in_via(
        &seam_of(&held, &asked, true),
        moved.data.path(),
        &moved.homes(),
        Path::new(PYTHON),
        RunId(RUN_ID),
        SessionId(SRC),
    ))
    .unwrap_err();
    assert_eq!(error.code, "hermes_sandboxed_reader_unavailable");
    assert!(asked.admin_over.lock().unwrap().is_empty());
    assert!(held.asked.lock().unwrap().is_empty());
    assert!(!moved.home.join(IMPORTED_MARK).exists());
    assert!(code_handoff::load(moved.data.path(), RUN_ID).is_none());
}

fn parts_of(moved: &Moved) -> GiveBackParts {
    GiveBackParts {
        sandboxed: moved.sandboxed.clone(),
        python: PathBuf::from(PYTHON),
        reader: moved.reader.clone(),
    }
}

/// A give back for a home the app took no conversation into does nothing:
/// nothing is prepared, no reader is asked for, no admin script is made, and
/// the answer is `None`. With the mark of the take in it prepares, asks for
/// the readers of the homes, makes the admin script over that table, and
/// brings the conversation back. Kills the guard inverted (M7), dropped, or
/// the one that looks at another file.
#[test]
fn a_give_back_prepares_nothing_for_a_home_that_took_nothing_in() {
    let moved = moved();
    let held = Held::new(&[(&moved.sandboxed, chat(SRC, None, "hello"))]);
    let asked = Arc::new(SeamAsked::default());
    let prepared = std::sync::atomic::AtomicBool::new(false);
    let prepare = || async {
        prepared.store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(parts_of(&moved))
    };
    // No mark: nothing is done.
    let nothing = block_on(give_back_via(
        &seam_of(&held, &asked, false),
        prepare,
        moved.data.path(),
        &moved.home,
        RunId(RUN_ID),
        SessionId(SRC),
    ))
    .unwrap();
    assert!(nothing.is_none());
    assert!(!prepared.load(std::sync::atomic::Ordering::SeqCst));
    assert!(asked.readers_for.lock().unwrap().is_empty());
    assert!(asked.admin_over.lock().unwrap().is_empty());
    assert!(held.asked.lock().unwrap().is_empty());
    // A file of the same name that is no file is no mark either.
    std::fs::create_dir(moved.home.join(IMPORTED_MARK)).unwrap();
    let still = block_on(give_back_via(
        &seam_of(&held, &asked, false),
        || async { Ok(parts_of(&moved)) },
        moved.data.path(),
        &moved.home,
        RunId(RUN_ID),
        SessionId(SRC),
    ))
    .unwrap();
    assert!(still.is_none());
    std::fs::remove_dir(moved.home.join(IMPORTED_MARK)).unwrap();
    // Taken in, then given back.
    block_on(take_in_core(
        held.admin(),
        moved.data.path(),
        &moved.homes(),
        RunId(RUN_ID),
        SessionId(SRC),
    ))
    .unwrap();
    let before = held.asked.lock().unwrap().len();
    let returned = block_on(give_back_via(
        &seam_of(&held, &asked, false),
        || async {
            prepared.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(parts_of(&moved))
        },
        moved.data.path(),
        &moved.home,
        RunId(RUN_ID),
        SessionId(SRC),
    ))
    .unwrap();
    assert!(returned.is_some());
    assert!(prepared.load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!(
        *asked.readers_for.lock().unwrap(),
        [(
            moved.sandboxed.clone(),
            moved.home.clone(),
            moved.reader.clone()
        )]
    );
    assert_eq!(
        *asked.admin_over.lock().unwrap(),
        [(
            PathBuf::from(PYTHON),
            readers_of(&moved.homes(), PathBuf::from(SANDBOXED_READER))
        )]
    );
    assert!(held.asked.lock().unwrap().len() > before);
}

/// A give back that cannot prepare, or whose readers cannot be made, says so
/// and moves nothing.
#[test]
fn a_give_back_that_cannot_be_prepared_moves_nothing() {
    let moved = moved();
    let held = Held::new(&[(&moved.sandboxed, chat(SRC, None, "hello"))]);
    block_on(take_in_core(
        held.admin(),
        moved.data.path(),
        &moved.homes(),
        RunId(RUN_ID),
        SessionId(SRC),
    ))
    .unwrap();
    let before = held.asked.lock().unwrap().len();
    let asked = Arc::new(SeamAsked::default());
    let unprepared = block_on(give_back_via(
        &seam_of(&held, &asked, false),
        || async {
            Err::<GiveBackParts, _>(AppError::new("hermes_bridge_sandbox_required", "no jail"))
        },
        moved.data.path(),
        &moved.home,
        RunId(RUN_ID),
        SessionId(SRC),
    ))
    .unwrap_err();
    assert_eq!(unprepared.code, "hermes_bridge_sandbox_required");
    let unread = block_on(give_back_via(
        &seam_of(&held, &asked, true),
        || async { Ok(parts_of(&moved)) },
        moved.data.path(),
        &moved.home,
        RunId(RUN_ID),
        SessionId(SRC),
    ))
    .unwrap_err();
    assert_eq!(unread.code, "hermes_sandboxed_reader_unavailable");
    assert!(asked.admin_over.lock().unwrap().is_empty());
    assert_eq!(held.asked.lock().unwrap().len(), before);
    assert!(moved.home.join(IMPORTED_MARK).is_file());
}

/// L248 after the merge of the branch seam: a fork of a chat in Code mode is
/// served by its source's runtime, and that runtime is only ever started by
/// `start`, which hands its connection back after `ready_and_ruled`. The
/// fork's way in (`served_by`, then `env.start`) must not skip that guard.
#[test]
fn a_forks_runtime_is_started_under_the_armed_guard() {
    let runtime = include_str!("code_runtime.rs");
    let body = |from: &str, to: &str| {
        let start = runtime.find(from).unwrap();
        let rest = &runtime[start..];
        &rest[..rest.find(to).unwrap()]
    };
    // The fork is mapped to its source before anything is started.
    let connect = body(
        "async fn connect_with<E: ConnectEnv>(",
        "\n/// Whose conversation it is",
    );
    assert!(
        connect.find("served_by(&data_dir, session_id)").unwrap()
            < connect.find(".start(SessionId(session_id)").unwrap()
    );
    // The only way `connect_with` makes a runtime is the env's `start`, and
    // the app's `start` is the function that waits for the plugin.
    assert_eq!(connect.matches(".start(SessionId(session_id)").count(), 1);
    assert_eq!(runtime.matches("\n    ready_and_ruled(\n").count(), 1);
    let start = body("async fn start(\n    app: &AppHandle,", "\n}\n");
    let ruled = start.find("ready_and_ruled(").unwrap();
    assert!(start.find("register(session_id, runtime, wanted)").unwrap() < ruled);
    assert!(start[ruled..].contains("crate::code::service::ARMED_WAIT"));
    assert!(start[ruled..].find("Ok(connection)").unwrap() > 0);
    assert!(!start[..ruled].contains("Ok(connection)"));
    // The app's `start_runtime` calls that `start`, nothing else.
    let parts = body("    async fn start_runtime(\n        &self,\n        session: SessionId<'_>,\n        run: RunId<'_>,\n        folder: &Path,\n    ) -> Result<Option<HermesBridgeConnection>, AppError> {\n        #[cfg(target_os = \"macos\")]", "#[cfg(not(target_os");
    assert!(parts.contains("start(self.app, self.bridge, session, run, folder)"));
}
