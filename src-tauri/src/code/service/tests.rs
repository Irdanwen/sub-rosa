//! The service: loopback only, a token, an `Origin` refused, and the plugin
//! driving it from a real Python the way the runtime calls its middleware.

use std::io::{Read as _, Write as _};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use super::{ensure_started, register, unregister};
use crate::code::timeline::{Attribution, RunTimeline, Store};

fn request(port: u16, head: &str, body: &str) -> (u16, serde_json::Value) {
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let text = format!(
        "{head}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(text.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let status = response
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap();
    let body = response.split("\r\n\r\n").nth(1).unwrap_or("{}");
    (status, serde_json::from_str(body).unwrap_or_default())
}

fn post(
    port: u16,
    path: &str,
    token: Option<&str>,
    extra: &str,
    body: &str,
) -> (u16, serde_json::Value) {
    let mut head = format!("POST {path} HTTP/1.1\r\nhost: 127.0.0.1:{port}");
    if let Some(token) = token {
        head.push_str(&format!("\r\nauthorization: Bearer {token}"));
    }
    head.push_str(extra);
    request(port, &head, body)
}

fn run_in(folder: &Path, root: &Path, id: &str) -> Arc<RunTimeline> {
    let store = Store::open(root, folder).unwrap();
    Arc::new(RunTimeline::start(id, store).unwrap())
}

#[test]
fn the_service_listens_on_loopback_and_wants_its_token() {
    let service = ensure_started().expect("the service starts");
    assert!(service.url().starts_with("http://127.0.0.1:"));
    assert!(service.token.len() >= 32);
    let begin = r#"{"session_id":"nobody","tool_call_id":"c","tool_name":"patch"}"#;
    assert_eq!(post(service.port, "/step/begin", None, "", begin).0, 401);
    assert_eq!(
        post(service.port, "/step/begin", Some("wrong"), "", begin).0,
        401
    );
    // A page in a browser says where it comes from: refused, token or not.
    assert_eq!(
        post(
            service.port,
            "/step/begin",
            Some(&service.token),
            "\r\norigin: https://example.org",
            begin
        )
        .0,
        403
    );
    assert_eq!(
        post(service.port, "/nowhere", Some(&service.token), "", "{}").0,
        404
    );
    assert_eq!(
        post(
            service.port,
            "/step/begin",
            Some(&service.token),
            "",
            "not json"
        )
        .0,
        400
    );
    // A session no run follows is answered, not tracked.
    let (status, body) = post(service.port, "/step/begin", Some(&service.token), "", begin);
    assert_eq!(status, 200);
    assert_eq!(body["tracked"], false);
}

#[test]
fn a_begin_and_an_end_make_a_step_through_the_service() {
    let service = ensure_started().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let folder = base.join("p");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("a.txt"), "a\n").unwrap();
    let run = run_in(&folder, &base.join("store"), "run_service");
    register("session-service", run.clone());
    let begin = r#"{"session_id":"child","lineage":["session-service"],"tool_call_id":"c1","tool_name":"write_file","paths":["a.txt"],"strategy":null}"#;
    let (status, body) = post(service.port, "/step/begin", Some(&service.token), "", begin);
    assert_eq!((status, body["tracked"].clone()), (200, true.into()));
    std::fs::write(folder.join("a.txt"), "b\n").unwrap();
    let end = r#"{"session_id":"child","lineage":["session-service"],"tool_call_id":"c1"}"#;
    let (status, body) = post(service.port, "/step/end", Some(&service.token), "", end);
    assert_eq!(status, 200);
    assert_eq!(body["step"], 1);
    let steps = run.steps();
    assert_eq!(steps[1].attribution, Attribution::Tool);
    assert_eq!(steps[1].files, vec!["a.txt"]);
    unregister("session-service");
}

/// The installed plugin, in a real Python, around a fake tool that writes a
/// file: the write is a step. With no service behind the address, the tool
/// still runs (the timeline fails open).
#[test]
fn the_plugin_frames_a_tool_call_and_fails_open() {
    if !crate::test_python::python3_available("the code plugin's test") {
        return;
    }
    let service = ensure_started().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let folder = base.join("p");
    let home = base.join("home");
    std::fs::create_dir_all(&folder).unwrap();
    crate::code::plugin::install(&home).unwrap();
    let run = run_in(&folder, &base.join("store"), "run_plugin");
    register("session-plugin", run.clone());
    let script = "import importlib.util, json, sys, pathlib\n\
         spec = importlib.util.spec_from_file_location('subrosa_code', sys.argv[1])\n\
         plugin = importlib.util.module_from_spec(spec)\n\
         spec.loader.exec_module(plugin)\n\
         target = pathlib.Path(sys.argv[2])\n\
         def tool(args):\n\
         \x20   target.write_text('written by the tool\\n')\n\
         \x20   return json.dumps({'ok': True})\n\
         result = plugin._execution(tool_name='write_file', args={'path': str(target)}, next_call=tool, session_id='session-plugin', tool_call_id='call_py')\n\
         print(result)\n\
         print(plugin._execution(tool_name='read_file', args={}, next_call=lambda a: 'read', session_id='session-plugin', tool_call_id='call_read'))\n";
    let plugin = home.join("plugins/subrosa_code/__init__.py");
    let target = folder.join("out.txt");
    let output = Command::new("python3")
        .arg("-c")
        .arg(script)
        .arg(&plugin)
        .arg(&target)
        .env(super::URL_ENV, service.url())
        .env(super::TOKEN_ENV, &service.token)
        .env("HERMES_HOME", &home)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "{\"ok\": true}\nread\n"
    );
    let steps = run.steps();
    assert_eq!(steps.len(), 2, "{steps:?}");
    assert_eq!(steps[1].tool_call_id.as_deref(), Some("call_py"));
    assert_eq!(steps[1].files, vec!["out.txt"]);
    assert!(steps[1]
        .args_digest
        .as_deref()
        .is_some_and(|d| d.len() == 16));
    unregister("session-plugin");

    // Nothing listens there: the tool runs all the same.
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = closed.local_addr().unwrap().port();
    drop(closed);
    let output = Command::new("python3")
        .arg("-c")
        .arg(script)
        .arg(&plugin)
        .arg(folder.join("other.txt"))
        .env(super::URL_ENV, format!("http://127.0.0.1:{port}"))
        .env(super::TOKEN_ENV, "token")
        .env("HERMES_HOME", &home)
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(folder.join("other.txt").exists());
    assert!(String::from_utf8_lossy(&output.stderr).contains("runs untracked"));
}
