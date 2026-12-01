//! The branch of a chat in Code mode (lot X2, the defect of C4.1b named in
//! ADR-0146, fourth pass): the runtime makes the branch in its run's own
//! home, and the window must find it there, so that it reaches Rust
//! (`code_meeting_branched`) instead of failing before.

use std::io::{Read, Write};
use std::os::unix::process::CommandExt as _;
use std::process::Command;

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

#[allow(clippy::unwrap_used)]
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

/// The parts of the fork's path that need an `AppHandle` (the app's commands)
/// cannot run in a test; this alarm holds their text, as the list's does
/// (`home_split`): each names the fork's source before it reads a record, a
/// run or a conversation, and moves the forks with the conversation.
#[test]
fn the_commands_that_need_the_app_resolve_a_fork_before_they_read_anything() {
    let runtime = include_str!("code_runtime.rs");
    let body = |from: &str, to: &str| {
        let start = runtime.find(from).unwrap();
        let rest = &runtime[start..];
        &rest[..rest.find(to).unwrap()]
    };
    let connect = body("async fn connect(", "\n/// Whose conversation it is");
    let named = connect
        .find("branch::root_of(&data_dir, session_id)")
        .unwrap();
    let read = connect.find("record_in(&data_dir, session_id)").unwrap();
    assert!(
        named < read,
        "connect reads a record before naming the fork's source"
    );
    let route = body("pub(crate) fn route_for(", "\n/// A short, stable name");
    let named = route.find("branch::root_of(data_dir, session_id)").unwrap();
    assert!(named < route.find("record_in(data_dir, session_id)").unwrap());
    // The conversation moves with its forks, both ways.
    assert!(body(
        "async fn take_in(",
        "\n/// The conversation, out of the run's home"
    )
    .contains("branch::of_run(data_dir, session_id, run_id)"));
    assert!(body(
        "async fn give_back(",
        "\n/// Gives a run's conversation back"
    )
    .contains("branch::of_run(data_dir, session_id, run_id)"));
    assert!(
        runtime.contains("take_in_with_branches(") && runtime.contains("give_back_with_branches(")
    );
    // A stop forgets the forks only once the home is gone.
    let finish = body(
        "pub(crate) async fn finish(",
        "\n/// The chat's runtime removed and stopped",
    );
    assert!(finish.contains("if !home.exists()") && finish.contains("branch::forget_run("));

    let review = include_str!("../code_review/mod.rs");
    let start = review.find("pub async fn code_review_start(").unwrap();
    let start = &review[start..review[start..].find("\nasync fn stop_record").unwrap() + start];
    assert!(start.contains("fork_root(&app, request.session_id.trim())"));
    assert!(start.contains("code_branch_folder"));
    let stop = review.find("pub async fn code_review_stop(").unwrap();
    assert!(review[stop..].contains("fork_root(&app, request.session_id.trim())"));
    // The list adds the forks, the service follows them again after a restart.
    let split = include_str!("home_split.rs");
    assert!(split.contains("Ok(with_followed_branches(connections, path, page).await)"));
    assert!(review.contains("crate::code::service::alias_branch(&fork, &review.session_id)"));
    let command = include_str!("../code/meeting/commands.rs");
    let branched = command.find("pub async fn code_meeting_branched(").unwrap();
    assert!(command[branched..].contains("if crate::code_review::branch::adopt("));
    assert!(command[branched..].contains("alias_branch("));
}
