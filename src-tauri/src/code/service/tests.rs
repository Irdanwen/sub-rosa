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

/// The plugin takes the service's coordinates out of the runtime's
/// environment when it loads (the agent's commands inherit it), frames only
/// the tools that write, always sends an end once it sent a beginning, and
/// reports the end of a turn.
#[test]
fn the_plugin_hides_its_token_frames_writers_only_and_always_ends() {
    if !crate::test_python::python3_available("the code plugin's test") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    crate::code::plugin::install(&home).unwrap();
    let script = "import importlib.util, json, os, subprocess, sys\n\
         spec = importlib.util.spec_from_file_location('subrosa_code', sys.argv[1])\n\
         plugin = importlib.util.module_from_spec(spec)\n\
         spec.loader.exec_module(plugin)\n\
         assert 'SUBROSA_CODE_TOKEN' not in os.environ and 'SUBROSA_CODE_URL' not in os.environ\n\
         child = subprocess.run(['env'], capture_output=True, text=True).stdout\n\
         assert 'SUBROSA_CODE' not in child, child\n\
         assert plugin._coordinates() == ('http://127.0.0.1:9', 'secret-token')\n\
         posts = []\n\
         def fake(path, body, timeout):\n\
         \x20   posts.append((path, timeout, body.get('runtime_pid')))\n\
         \x20   return None\n\
         plugin._post = fake\n\
         assert plugin._execution(tool_name='read_file', args={}, next_call=lambda a: 'r', session_id='s', tool_call_id='c0') == 'r'\n\
         assert plugin._execution(tool_name='mcp_june_media_generate_image', args={}, next_call=lambda a: 'm', session_id='s', tool_call_id='c1') == 'm'\n\
         assert posts == [], posts\n\
         plugin._execution(tool_name='write_file', args={'path': 'x'}, next_call=lambda a: 'w', session_id='s', tool_call_id='c2')\n\
         assert [p[0] for p in posts] == ['/step/begin', '/step/end'], posts\n\
         assert posts[0][1] <= 2.0 and posts[1][1] <= 5.0, posts\n\
         assert posts[0][2] == os.getpid(), posts\n\
         posts.clear()\n\
         try:\n\
         \x20   plugin._execution(tool_name='terminal', args={}, next_call=lambda a: 1 / 0, session_id='s', tool_call_id='c3')\n\
         except ZeroDivisionError:\n\
         \x20   pass\n\
         assert [p[0] for p in posts] == ['/step/begin', '/step/end'], posts\n\
         posts.clear()\n\
         plugin._turn_ended(session_id='s')\n\
         assert [p[0] for p in posts] == ['/turn/end'], posts\n\
         print('ok')\n";
    let output = Command::new("python3")
        .arg("-c")
        .arg(script)
        .arg(home.join("plugins/subrosa_code/__init__.py"))
        .env(super::URL_ENV, "http://127.0.0.1:9")
        .env(super::TOKEN_ENV, "secret-token")
        .env("HERMES_HOME", &home)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "ok");
}

#[test]
fn the_end_of_a_turn_closes_the_calls_it_left_open() {
    let service = ensure_started().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let folder = base.join("p");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("a.txt"), "a\n").unwrap();
    let run = run_in(&folder, &base.join("store"), "run_turn");
    register("session-turn", run.clone());
    let begin = format!(
        r#"{{"session_id":"session-turn","tool_call_id":"t1","tool_name":"terminal","runtime_pid":{}}}"#,
        std::process::id()
    );
    let (status, body) = post(
        service.port,
        "/step/begin",
        Some(&service.token),
        "",
        &begin,
    );
    assert_eq!((status, body["tracked"].clone()), (200, true.into()));
    std::fs::write(folder.join("a.txt"), "b\n").unwrap();
    // The end never comes; the turn's does.
    let (status, _) = post(
        service.port,
        "/turn/end",
        Some(&service.token),
        "",
        r#"{"session_id":"session-turn"}"#,
    );
    assert_eq!(status, 200);
    let steps = run.steps();
    assert_eq!(steps.len(), 2, "{steps:?}");
    assert_eq!(steps[1].tool_call_id.as_deref(), Some("t1"));
    assert!(run.rewind(0, false).is_ok());
    unregister("session-turn");
}

/// What framing costs a tool call: the plugin in a real Python, the service,
/// two snapshots of a repository of 2,000 files. Not a gate (machines
/// differ); run with `cargo test --lib -- --ignored --nocapture
/// the_cost_of_framing_a_call` and read the line it prints.
#[test]
#[ignore = "a measurement, not a check"]
fn the_cost_of_framing_a_call() {
    if !crate::test_python::python3_available("the framing measurement") {
        return;
    }
    let service = ensure_started().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let folder = base.join("p");
    for n in 0..2000 {
        let path = folder.join(format!("src/m{}/f{n}.rs", n % 40));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, format!("pub fn f{n}() -> u32 {{ {n} }}\n")).unwrap();
    }
    let git = |args: &[&str]| {
        Command::new("git")
            .arg("-C")
            .arg(&folder)
            .args([
                "-c",
                "user.email=t@example.org",
                "-c",
                "user.name=T",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap()
    };
    if !git(&["init", "-q"]).status.success() {
        return;
    }
    assert!(git(&["add", "."]).status.success());
    assert!(git(&["commit", "-qm", "start"]).status.success());
    let home = base.join("home");
    crate::code::plugin::install(&home).unwrap();
    let run = run_in(&folder, &base.join("store"), "run_cost");
    register("session-cost", run.clone());
    let script = "import importlib.util, json, sys, time, pathlib\n\
         spec = importlib.util.spec_from_file_location('subrosa_code', sys.argv[1])\n\
         plugin = importlib.util.module_from_spec(spec)\n\
         spec.loader.exec_module(plugin)\n\
         folder = pathlib.Path(sys.argv[2])\n\
         def measure(tool, n):\n\
         \x20   costs = []\n\
         \x20   for i in range(n):\n\
         \x20       target = folder / f'src/m{i % 40}/f{i}.rs'\n\
         \x20       spent = {}\n\
         \x20       def call(args):\n\
         \x20           t = time.perf_counter(); target.write_text(f'// edit {i}\\n'); spent['t'] = time.perf_counter() - t\n\
         \x20           return 'ok'\n\
         \x20       start = time.perf_counter()\n\
         \x20       plugin._execution(tool_name=tool, args={'path': str(target)}, next_call=call, session_id='session-cost', tool_call_id=f'{tool}{i}')\n\
         \x20       costs.append((time.perf_counter() - start - spent['t']) * 1000)\n\
         \x20   costs.sort()\n\
         \x20   return {'p50_ms': round(costs[len(costs) // 2], 2), 'p95_ms': round(costs[int(len(costs) * 0.95)], 2), 'max_ms': round(costs[-1], 2)}\n\
         print(json.dumps({'write_file': measure('write_file', 60), 'read_file': measure('read_file', 60)}))\n";
    let output = Command::new("python3")
        .arg("-c")
        .arg(script)
        .arg(home.join("plugins/subrosa_code/__init__.py"))
        .arg(&folder)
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
    eprintln!(
        "framing cost, 2,000-file repository: {}",
        String::from_utf8_lossy(&output.stdout).trim()
    );
    assert!(run.steps().len() > 50);
    unregister("session-cost");
}
