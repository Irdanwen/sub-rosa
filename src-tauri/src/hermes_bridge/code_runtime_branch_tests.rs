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
    let listener = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap_or_else(|error| panic!("the fake dashboard has no port: {error}"));
    let address = listener
        .local_addr()
        .unwrap_or_else(|error| panic!("the fake dashboard has no address: {error}"));
    let url = format!("http://{address}");
    let (asked, heard) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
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
