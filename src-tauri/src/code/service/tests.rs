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

/// A coordinates file, as the app writes one for a runtime.
fn coords(dir: &Path, url: &str, token: &str) -> std::path::PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join(format!("coords-{}.json", uuid::Uuid::new_v4().simple()));
    std::fs::write(
        &path,
        serde_json::json!({"url": url, "token": token}).to_string(),
    )
    .unwrap();
    path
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
        .env(
            super::COORDS_ENV,
            coords(
                &std::env::temp_dir().join("subrosa-code-tests"),
                &service.url(),
                &service.token,
            ),
        )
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
        .env(
            super::COORDS_ENV,
            coords(
                &std::env::temp_dir().join("subrosa-code-tests"),
                &format!("http://127.0.0.1:{port}"),
                "token",
            ),
        )
        .env("HERMES_HOME", &home)
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(folder.join("other.txt").exists());
    assert!(String::from_utf8_lossy(&output.stderr).contains("runs untracked"));
}

/// The plugin reads its coordinates file and deletes it when it loads,
/// keeps the token in memory only, frames every tool but the read-only ones
/// (MCP tools included), always sends an end once it sent a beginning, and
/// reports the end of a turn.
#[test]
fn the_plugin_hides_its_token_frames_all_but_readers_and_always_ends() {
    if !crate::test_python::python3_available("the code plugin's test") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    crate::code::plugin::install(&home).unwrap();
    let file = coords(
        &home.join(super::COORDS_DIR),
        "http://127.0.0.1:9",
        "secret-token",
    );
    let script = "import importlib.util, json, os, subprocess, sys\n\
         spec = importlib.util.spec_from_file_location('subrosa_code', sys.argv[1])\n\
         plugin = importlib.util.module_from_spec(spec)\n\
         spec.loader.exec_module(plugin)\n\
         assert not os.path.exists(sys.argv[2]), 'the coordinates file is deleted at load'\n\
         assert 'SUBROSA_CODE_COORDS' not in os.environ\n\
         child = subprocess.run(['env'], capture_output=True, text=True).stdout\n\
         assert 'SUBROSA_CODE' not in child and 'secret-token' not in child, child\n\
         assert plugin._coordinates() == ('http://127.0.0.1:9', 'secret-token')\n\
         posts = []\n\
         def fake(path, body, timeout):\n\
         \x20   posts.append((path, timeout, body.get('runtime_pid'), body.get('tool_name')))\n\
         \x20   return None\n\
         plugin._post = fake\n\
         assert plugin._execution(tool_name='read_file', args={}, next_call=lambda a: 'r', session_id='s', tool_call_id='c0') == 'r'\n\
         assert plugin._execution(tool_name='delegate_task', args={}, next_call=lambda a: 'd', session_id='s', tool_call_id='c0b') == 'd'\n\
         assert posts == [], posts\n\
         assert plugin._execution(tool_name='mcp_somebody_write_files', args={}, next_call=lambda a: 'm', session_id='s', tool_call_id='c1') == 'm'\n\
         assert [p[0] for p in posts] == ['/step/begin', '/step/end'], posts\n\
         assert posts[1][3] == 'mcp_somebody_write_files', posts\n\
         posts.clear()\n\
         plugin._execution(tool_name='write_file', args={'path': 'x'}, next_call=lambda a: 'w', session_id='s', tool_call_id='c2')\n\
         assert [p[0] for p in posts] == ['/step/begin', '/step/end'], posts\n\
         assert posts[0][1] >= 30.0 and posts[1][1] <= 5.0, posts\n\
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
         bodies = []\n\
         plugin._post = lambda path, body, timeout: bodies.append((path, body))\n\
         plugin._turn_ended(session_id='s', user_message='[From your phone \\u00b7 ab12cd34] ' + 'u' * 900, assistant_response='Intent: x.\\n' + 'r' * 9000)\n\
         assert bodies[0][0] == '/turn/end', bodies\n\
         assert len(bodies[0][1]['user_message']) == 400 and len(bodies[0][1]['reply']) == 4000, bodies\n\
         assert bodies[0][1]['user_message'].startswith('[From your phone'), bodies\n\
         bodies.clear()\n\
         plugin._turn_ended(session_id='s', user_message=None, assistant_response=None)\n\
         assert 'reply' not in bodies[0][1] and 'user_message' not in bodies[0][1], bodies\n\
         print('ok')\n";
    let output = Command::new("python3")
        .arg("-c")
        .arg(script)
        .arg(home.join("plugins/subrosa_code/__init__.py"))
        .arg(&file)
        .env(super::COORDS_ENV, &file)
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

/// The runtime gets its token on a pipe it inherits, the descriptor's
/// number in its environment: the plugin reads it at load and closes it;
/// no file, no token in `ps eww`, and neither a command it starts after
/// (a terminal command) nor one it started before holds the descriptor.
#[cfg(unix)]
#[test]
fn a_runtime_gets_its_token_on_a_pipe_no_command_inherits() {
    use std::io::BufRead as _;
    if !crate::test_python::python3_available("the code plugin's test") {
        return;
    }
    let service = ensure_started().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    crate::code::plugin::install(&home).unwrap();
    // A helper spawn gets nothing.
    let mut helper = Command::new("python3");
    helper.args(["skills", "list"]);
    super::apply_env(&mut helper, &home);
    assert!(helper.get_envs().all(|(key, value)| {
        (key != super::COORDS_ENV && key != super::COORDS_FD_ENV) || value.is_none()
    }));
    let mut runtime = Command::new("python3");
    runtime
        .args([
            "-c",
            "import importlib.util, json, os, subprocess, sys\n\
             fd = int(os.environ[sys.argv[2]])\n\
             before = subprocess.run([sys.executable, '-c', 'import os, sys; os.fstat(int(sys.argv[1]))', str(fd)], capture_output=True)\n\
             spec = importlib.util.spec_from_file_location('subrosa_code', sys.argv[1])\n\
             plugin = importlib.util.module_from_spec(spec)\n\
             spec.loader.exec_module(plugin)\n\
             try:\n\
             \x20   os.fstat(fd)\n\
             \x20   still_open = True\n\
             except OSError:\n\
             \x20   still_open = False\n\
             after = subprocess.run(['/bin/sh', '-c', 'ls /dev/fd'], capture_output=True, text=True)\n\
             print(json.dumps({'token': plugin._coordinates()[1], 'fd': fd, 'still_open': still_open, 'child_before_saw_it': before.returncode == 0, 'command_fds': after.stdout.split(), 'env_has_fd': sys.argv[2] in os.environ}), flush=True)\n\
             sys.stdin.read()\n",
        ])
        .arg(home.join("plugins/subrosa_code/__init__.py"))
        .arg(super::COORDS_FD_ENV)
        .arg("dashboard");
    super::apply_env(&mut runtime, &home);
    assert!(runtime
        .get_envs()
        .all(|(key, value)| key != super::COORDS_ENV || value.is_none()));
    assert!(runtime.get_envs().any(|(key, _)| key == super::SPAWN_ENV));
    let mut child = runtime
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    std::io::BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let seen: serde_json::Value = serde_json::from_str(line.trim()).unwrap();
    let token = seen["token"].as_str().unwrap().to_string();
    assert_eq!(token.len(), 64);
    assert_ne!(
        token, service.token,
        "a token of its own, not the service's"
    );
    assert_eq!(
        seen["still_open"], false,
        "the plugin closed the descriptor"
    );
    assert_eq!(seen["env_has_fd"], false);
    assert_eq!(
        seen["child_before_saw_it"], false,
        "a command started before the plugin loaded did not inherit it"
    );
    let fd = seen["fd"].as_u64().unwrap().to_string();
    let fds: Vec<String> = seen["command_fds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    assert!(
        !fds.contains(&fd),
        "a command started after holds it: {fds:?}"
    );
    let ps = Command::new("ps")
        .args(["eww", "-p", &child.id().to_string()])
        .output()
        .unwrap();
    assert!(!String::from_utf8_lossy(&ps.stdout).contains(&token));
    drop(child.stdin.take());
    child.wait().unwrap();
    // The token works on the plugins' port.
    let begin = r#"{"session_id":"nobody","tool_call_id":"c","tool_name":"patch"}"#;
    assert_eq!(
        post(service.port, "/step/begin", Some(&token), "", begin).0,
        200
    );
}

/// Where no descriptor can be handed (Windows), a file: the next runtime of
/// the same home deletes a file an earlier spawn never took, and revokes
/// its token.
#[test]
fn an_untaken_coordinates_file_is_revoked_by_the_next_spawn() {
    let service = ensure_started().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let untaken = super::hand_off(&home, service).unwrap();
    let untaken_token =
        serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(&untaken).unwrap())
            .unwrap()["token"]
            .as_str()
            .unwrap()
            .to_string();
    let begin = r#"{"session_id":"nobody","tool_call_id":"c","tool_name":"patch"}"#;
    assert_eq!(
        post(service.port, "/step/begin", Some(&untaken_token), "", begin).0,
        200
    );
    let _next = super::hand_off(&home, service).unwrap();
    assert!(
        !untaken.exists(),
        "the untaken file of the earlier spawn is gone"
    );
    assert_eq!(
        post(service.port, "/step/begin", Some(&untaken_token), "", begin).0,
        401
    );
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
/// two snapshots per call. On a generated repository of 2,000 files, or on
/// the one `SUBROSA_FRAMING_REPO` names (a clone of a large one). Not a gate
/// (machines differ); run with `cargo test --lib -- --ignored --nocapture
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
    let folder = match std::env::var_os("SUBROSA_FRAMING_REPO") {
        Some(repo) => std::path::PathBuf::from(repo).canonicalize().unwrap(),
        None => {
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
            folder
        }
    };
    let home = base.join("home");
    crate::code::plugin::install(&home).unwrap();
    let started = std::time::Instant::now();
    let run = run_in(&folder, &base.join("store"), "run_cost");
    let first = started.elapsed();
    register("session-cost", run.clone());
    let script = "import importlib.util, json, sys, time, pathlib\n\
         spec = importlib.util.spec_from_file_location('subrosa_code', sys.argv[1])\n\
         plugin = importlib.util.module_from_spec(spec)\n\
         spec.loader.exec_module(plugin)\n\
         folder = pathlib.Path(sys.argv[2]) / 'subrosa-framing-bench'\n\
         folder.mkdir(exist_ok=True)\n\
         begins = []\n\
         post = plugin._post\n\
         def timed(path, body, timeout):\n\
         \x20   t = time.perf_counter(); r = post(path, body, timeout)\n\
         \x20   if path == '/step/begin': begins.append((time.perf_counter() - t) * 1000)\n\
         \x20   return r\n\
         plugin._post = timed\n\
         def stats(values):\n\
         \x20   values = sorted(values)\n\
         \x20   return {'p50_ms': round(values[len(values) // 2], 1), 'p95_ms': round(values[int(len(values) * 0.95)], 1), 'max_ms': round(values[-1], 1)}\n\
         def measure(tool, n):\n\
         \x20   costs = []\n\
         \x20   for i in range(n):\n\
         \x20       target = folder / f'f{i}.txt'\n\
         \x20       spent = {}\n\
         \x20       def call(args):\n\
         \x20           t = time.perf_counter(); target.write_text(f'edit {i}\\n'); spent['t'] = time.perf_counter() - t\n\
         \x20           return 'ok'\n\
         \x20       start = time.perf_counter()\n\
         \x20       plugin._execution(tool_name=tool, args={'path': str(target)}, next_call=call, session_id='session-cost', tool_call_id=f'{tool}{i}')\n\
         \x20       costs.append((time.perf_counter() - start - spent['t']) * 1000)\n\
         \x20   return stats(costs)\n\
         out = {'write_file': measure('write_file', 40)}\n\
         out['begin'] = stats(begins)\n\
         out['read_file'] = measure('read_file', 40)\n\
         print(json.dumps(out))\n";
    let coords_file = coords(
        &home.join(super::COORDS_DIR),
        &service.url(),
        &service.token,
    );
    let output = Command::new("python3")
        .arg("-c")
        .arg(script)
        .arg(home.join("plugins/subrosa_code/__init__.py"))
        .arg(&folder)
        .env(super::COORDS_ENV, &coords_file)
        .env("HERMES_HOME", &home)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(folder.join("subrosa-framing-bench"));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let files = Command::new("git")
        .arg("-C")
        .arg(&folder)
        .args(["ls-files"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().count())
        .unwrap_or(0);
    eprintln!(
        "framing cost, {files} tracked files, step 0 in {first:?}: {}",
        String::from_utf8_lossy(&output.stdout).trim()
    );
    unregister("session-cost");
}

/// The runtime can plant a link where the coordinates folder goes: the app
/// replaces it by a real folder and never writes, lists or deletes through
/// it.
#[cfg(unix)]
#[test]
fn a_link_planted_as_the_coordinates_folder_is_replaced_not_followed() {
    let service = ensure_started().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let home = base.join("home");
    let elsewhere = base.join("elsewhere");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("coords-victim.json"), "the person's\n").unwrap();
    std::os::unix::fs::symlink(&elsewhere, home.join(super::COORDS_DIR)).unwrap();
    let file = super::hand_off(&home, service).unwrap();
    let meta = std::fs::symlink_metadata(home.join(super::COORDS_DIR)).unwrap();
    assert!(meta.is_dir() && !meta.file_type().is_symlink());
    assert!(file.starts_with(home.join(super::COORDS_DIR)));
    assert!(file.exists());
    let names: Vec<_> = std::fs::read_dir(&elsewhere)
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(names, vec![std::ffi::OsString::from("coords-victim.json")]);
    assert_eq!(
        std::fs::read_to_string(elsewhere.join("coords-victim.json")).unwrap(),
        "the person's\n"
    );
}

/// The runtime can load its plugins again (`discover_and_load(force=True)`
/// runs the module anew): the coordinates read at the first load survive,
/// though the file is gone.
#[test]
fn the_coordinates_survive_a_reload_of_the_plugin() {
    if !crate::test_python::python3_available("the code plugin's test") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    crate::code::plugin::install(&home).unwrap();
    let file = coords(
        &home.join(super::COORDS_DIR),
        "http://127.0.0.1:9",
        "kept-token",
    );
    let script = "import importlib.util, sys\n\
         def load():\n\
         \x20   spec = importlib.util.spec_from_file_location('subrosa_code', sys.argv[1])\n\
         \x20   module = importlib.util.module_from_spec(spec)\n\
         \x20   spec.loader.exec_module(module)\n\
         \x20   return module\n\
         first = load()\n\
         assert first._coordinates() == ('http://127.0.0.1:9', 'kept-token')\n\
         again = load()\n\
         assert again._coordinates() == ('http://127.0.0.1:9', 'kept-token'), again._coordinates()\n\
         print('kept')\n";
    let output = Command::new("python3")
        .arg("-c")
        .arg(script)
        .arg(home.join("plugins/subrosa_code/__init__.py"))
        .env(super::COORDS_ENV, &file)
        .env("HERMES_HOME", &home)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "kept");
}

/// The fork's MCP tools left unframed are exactly the ones their scripts
/// declare, server by server: a tool added to one of those scripts fails
/// this test until it is read and listed (or the server framed). Another
/// server's tools, and `june_browser`'s, are framed.
#[test]
fn the_unframed_mcp_tools_are_the_ones_the_scripts_declare() {
    if !crate::test_python::python3_available("the code plugin's test") {
        return;
    }
    let script = "import importlib.util, json, sys\n\
         spec = importlib.util.spec_from_file_location('subrosa_code', sys.argv[1])\n\
         plugin = importlib.util.module_from_spec(spec)\n\
         spec.loader.exec_module(plugin)\n\
         framed = lambda name: name not in plugin.UNFRAMED_TOOLS\n\
         assert not framed('mcp__june_context__search_meeting_notes')\n\
         assert framed('mcp__june_browser__browser_open_url')\n\
         assert framed('mcp__someone__write_files')\n\
         assert not framed('mcp__subrosa_code__structural_search')\n\
         assert framed('mcp__subrosa_code__structural_rewrite_apply')\n\
         print(json.dumps({k: list(v) for k, v in plugin.UNFRAMED_MCP.items()}))\n";
    let output = Command::new("python3")
        .arg("-c")
        .arg(script)
        .arg("src/hermes/subrosa_code.py")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let listed: std::collections::BTreeMap<String, Vec<String>> =
        serde_json::from_slice(&output.stdout).unwrap();
    let declared = |script: &str| -> std::collections::BTreeSet<String> {
        let source = std::fs::read_to_string(format!("src/hermes/{script}")).unwrap();
        source
            .split("\"name\": \"")
            .skip(1)
            .filter_map(|rest| rest.split('"').next())
            // The server's own name (`june-context`) is not a tool.
            .filter(|name| !name.contains('-'))
            .map(str::to_string)
            .collect()
    };
    let scripts = [
        ("june_context", "june_context_mcp.py"),
        ("june_personal", "june_context_mcp.py"),
        ("june_web", "june_web_mcp.py"),
        ("june_media", "june_media_mcp.py"),
        ("june_studio", "june_studio_mcp.py"),
        ("subrosa_code", "subrosa_code_mcp.py"),
    ];
    assert_eq!(listed.len(), scripts.len());
    for (server, script) in scripts {
        let tools: std::collections::BTreeSet<String> = listed[server].iter().cloned().collect();
        let mut expected = declared(script);
        // The tools that write the folder stay framed: the structural
        // apply, and the Studio's generate (lot C8.9).
        if server == "subrosa_code" {
            assert!(expected.remove("structural_rewrite_apply"));
            assert!(expected.remove("studio_asset_generate"));
        }
        assert_eq!(
            tools, expected,
            "{server}: review the new tool, then list it"
        );
    }
}

/// A delegated child's turn ends before its parent's: its own calls end,
/// but the run's turn does not, so the app keeps following it.
#[test]
fn a_childs_turn_end_does_not_end_the_runs_turn() {
    let service = ensure_started().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let folder = base.join("p");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("a.txt"), "a\n").unwrap();
    let run = run_in(&folder, &base.join("store"), "run_child_turn");
    register("session-parent", run.clone());
    let begin = r#"{"session_id":"session-child","lineage":["session-parent"],"tool_call_id":"k1","tool_name":"terminal"}"#;
    assert_eq!(
        post(service.port, "/step/begin", Some(&service.token), "", begin).0,
        200
    );
    let child_end = r#"{"session_id":"session-child","lineage":["session-parent"]}"#;
    assert_eq!(
        post(
            service.port,
            "/turn/end",
            Some(&service.token),
            "",
            child_end
        )
        .0,
        200
    );
    // The child's call ended, but the run's turn is still going.
    assert!(!run.is_idle(std::time::Duration::ZERO));
    let parent_end = r#"{"session_id":"session-parent"}"#;
    assert_eq!(
        post(
            service.port,
            "/turn/end",
            Some(&service.token),
            "",
            parent_end
        )
        .0,
        200
    );
    assert!(run.is_idle(std::time::Duration::ZERO));
    unregister("session-parent");
}

/// A fork of a chat in Code mode (ADR-0153 addendum): its calls reach the run
/// of its source by lineage, as a child's do, and the window's questions of
/// the fork (`run_for`) are answered by that run until the source's end.
#[test]
fn a_fork_follows_the_run_of_its_source_and_only_while_it_does() {
    let service = ensure_started().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let folder = base.join("p");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("a.txt"), "a\n").unwrap();
    let run = run_in(&folder, &base.join("store"), "run_fork_follow");
    register("session-fork-source", run.clone());
    assert!(super::run_for("session-fork-branch").is_none());
    super::alias_branch("session-fork-branch", "session-fork-source");
    assert!(super::run_for("session-fork-branch").is_some_and(|got| Arc::ptr_eq(&got, &run)));
    // The fork's own call is the run's: its lineage names its source.
    let begin = r#"{"session_id":"session-fork-branch","lineage":["session-fork-source"],"tool_call_id":"k9","tool_name":"terminal"}"#;
    assert_eq!(
        post(service.port, "/step/begin", Some(&service.token), "", begin).0,
        200
    );
    assert!(!run.is_idle(std::time::Duration::ZERO));
    // The run's own chats are the source's alone.
    assert_eq!(
        super::sessions_of("run_fork_follow"),
        ["session-fork-source"]
    );
    unregister("session-fork-source");
    assert!(super::run_for("session-fork-branch").is_none());
    // The chat follows a new run: the fork of the first one is not on it.
    let next = run_in(&folder, &base.join("store-next"), "run_fork_follow_next");
    register("session-fork-source", next.clone());
    assert!(
        super::run_for("session-fork-branch").is_none(),
        "a fork of the ended run follows the chat's next run"
    );
    unregister("session-fork-source");
}

/// The token is checked on the headers, before any body is read: a request
/// without one that announces a large body is answered at once, and the
/// one route open without a token reads no more than a ticket.
#[test]
fn a_body_is_read_only_once_the_token_is_checked() {
    let service = ensure_started().unwrap();
    let answer_at = |port: u16, head: &str| {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(3)))
            .unwrap();
        stream.write_all(head.as_bytes()).unwrap();
        let mut response = String::new();
        let _ = stream.read_to_string(&mut response);
        response
    };
    let answer = |head: &str| answer_at(service.port, head);
    let unauthorized = answer("POST /step/begin HTTP/1.1\r\ncontent-length: 4000000\r\n\r\n");
    assert!(unauthorized.starts_with("HTTP/1.1 401"), "{unauthorized:?}");
    let structural = answer("POST /structure/search HTTP/1.1\r\nauthorization: Bearer nope\r\ncontent-length: 4000000\r\n\r\n");
    assert!(structural.starts_with("HTTP/1.1 401"), "{structural:?}");
    let claim = answer_at(
        service.tools_port,
        "POST /structure/claim HTTP/1.1\r\ncontent-length: 100000\r\n\r\n",
    );
    assert!(claim.starts_with("HTTP/1.1 413"), "{claim:?}");
}

/// One of the service's two doors, on a listener of its own, in a thread.
fn door(door: super::Door) -> u16 {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(super::serve(
                listener,
                Arc::new("bench-token".to_string()),
                door,
            ));
    });
    port
}

/// A plugin's request: the end of a turn, with the service's token.
fn plugin_request(port: u16) -> (String, std::time::Duration) {
    let started = std::time::Instant::now();
    let mut plugin = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let body = r#"{"session_id":"nobody"}"#;
    plugin
        .write_all(
            format!(
                "POST /turn/end HTTP/1.1\r\nauthorization: Bearer bench-token\r\ncontent-length: {}\r\n\r\n{body}",
                body.len()
            )
            .as_bytes(),
        )
        .unwrap();
    plugin
        .set_read_timeout(Some(std::time::Duration::from_secs(2)))
        .unwrap();
    let mut response = String::new();
    let _ = plugin.read_to_string(&mut response);
    (response, started.elapsed())
}

/// The descriptors this process holds.
fn open_descriptors() -> usize {
    std::fs::read_dir("/dev/fd")
        .map(|dir| dir.count())
        .unwrap_or(0)
}

/// Two thousand connections that say nothing, on the structural tools'
/// port: the plugins' port answers within a second, and the process holds
/// no more than the tools' bound of them (the rest wait in the kernel).
/// Run alone in a child process, so other tests' descriptors do not count.
#[cfg(unix)]
#[test]
fn a_flood_of_the_tools_port_never_delays_a_plugin() {
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "code::service::tests::under_a_flood_of_the_tools_port",
            "--ignored",
            "--test-threads=1",
            "--nocapture",
        ])
        .env("SUBROSA_FLOOD_CHILD", "1")
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && out.contains("1 passed"),
        "{out}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Run by [`a_flood_of_the_tools_port_never_delays_a_plugin`].
#[cfg(unix)]
#[test]
#[ignore = "run in a child process"]
fn under_a_flood_of_the_tools_port() {
    if std::env::var_os("SUBROSA_FLOOD_CHILD").is_none()
        || !crate::test_python::python3_available("the flood test")
    {
        return;
    }
    let plugins = door(super::Door::Plugins);
    let tools = door(super::Door::Tools);
    std::thread::sleep(std::time::Duration::from_millis(100));
    let before = open_descriptors();
    let flood = r#"import resource, socket, sys, time
soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
resource.setrlimit(resource.RLIMIT_NOFILE, (min(hard, 8192), hard))
held = []
for _ in range(2000):
    s = socket.socket()
    s.setblocking(False)
    try:
        s.connect(("127.0.0.1", int(sys.argv[1])))
    except (BlockingIOError, OSError):
        pass
    held.append(s)
print("flooding", flush=True)
time.sleep(4)
"#;
    let mut child = Command::new("python3")
        .arg("-c")
        .arg(flood)
        .arg(tools.to_string())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = [0u8; 9];
    child
        .stdout
        .as_mut()
        .unwrap()
        .read_exact(&mut line)
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300));
    let (response, took) = plugin_request(plugins);
    let during = open_descriptors();
    let _ = child.kill();
    let _ = child.wait();
    assert!(response.starts_with("HTTP/1.1 200"), "{response:?}");
    assert!(took < std::time::Duration::from_secs(1), "{took:?}");
    assert!(
        during <= before + super::MAX_CONNECTIONS + 8,
        "{before} descriptors before the flood, {during} during it"
    );
}

/// Claims that never send their body take the claims' own places, never
/// the structural tools': a folder token's request is answered at once.
#[test]
fn silent_claims_never_block_the_structural_tools() {
    let service = ensure_started().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().canonicalize().unwrap();
    std::fs::write(folder.join("a.rs"), "fn a() {}\n").unwrap();
    let ticket = crate::code::structure::issue_ticket(&folder);
    let (_, claimed) = request(
        service.tools_port,
        "POST /structure/claim HTTP/1.1",
        &format!(r#"{{"ticket":"{ticket}"}}"#),
    );
    let token = claimed["token"].as_str().unwrap().to_string();
    let tools = door(super::Door::Tools);
    std::thread::sleep(std::time::Duration::from_millis(100));
    // As many claims as the port holds connections: without a pool of
    // their own, they would hold every place.
    let _silent: Vec<_> = (0..super::MAX_CONNECTIONS)
        .map(|_| {
            let mut stream = std::net::TcpStream::connect(("127.0.0.1", tools)).unwrap();
            stream
                .write_all(b"POST /structure/claim HTTP/1.1\r\ncontent-length: 100\r\n\r\n")
                .unwrap();
            stream
        })
        .collect();
    std::thread::sleep(std::time::Duration::from_millis(300));
    let started = std::time::Instant::now();
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", tools)).unwrap();
    let body = r#"{"name":"a"}"#;
    stream
        .write_all(
            format!(
                "POST /structure/find_symbol HTTP/1.1\r\nauthorization: Bearer {token}\r\ncontent-length: {}\r\n\r\n{body}",
                body.len()
            )
            .as_bytes(),
        )
        .unwrap();
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(2)))
        .unwrap();
    let mut response = String::new();
    let _ = stream.read_to_string(&mut response);
    assert!(response.starts_with("HTTP/1.1 200"), "{response:?}");
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
}

/// Each plugin token is tied to its own spawn, and a run to the spawn of
/// its runtime: runtime B's plugin, even on the same folder, can neither
/// begin nor end a call of the run runtime A serves; a runtime on another
/// folder neither.
#[test]
fn a_plugin_acts_only_on_the_run_of_its_own_runtime() {
    let service = ensure_started().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let (folder, elsewhere) = (base.join("a"), base.join("b"));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    let spawn = |folder: &Path, home: &str| {
        std::fs::create_dir_all(base.join(home)).unwrap();
        let id = uuid::Uuid::new_v4().simple().to_string();
        let coords = super::hand_off_for(&base.join(home), service, &id).unwrap();
        super::bind_spawn_folder(&id, folder);
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&coords).unwrap()).unwrap();
        value["token"].as_str().unwrap().to_string()
    };
    let token_a = spawn(&folder, "home-a");
    let token_b = spawn(&folder, "home-b");
    let token_c = spawn(&elsewhere, "home-c");
    let run = run_in(&folder, &base.join("store"), "run_spawn_a");
    register("session-spawn-a", run.clone());
    let call = |what: &str, token: &str, call: &str| {
        post(
            service.port,
            &format!("/step/{what}"),
            Some(token),
            "",
            &format!(
                r#"{{"session_id":"session-spawn-a","tool_call_id":"{call}","tool_name":"terminal","runtime_pid":{}}}"#,
                std::process::id()
            ),
        )
        .1["tracked"]
            .clone()
    };
    assert_eq!(
        call("begin", &token_c, "other-folder"),
        serde_json::json!(false)
    );
    assert_eq!(call("begin", &token_a, "real"), serde_json::json!(true));
    assert_eq!(call("begin", &token_b, "forged"), serde_json::json!(false));
    assert_eq!(call("end", &token_b, "real"), serde_json::json!(false));
    assert_eq!(call("end", &token_a, "real"), serde_json::json!(true));
    unregister("session-spawn-a");
    run.close();
}

/// The run's guards' routes are bound like a step: with a timeline, only
/// the spawn that serves the run (runtime B on the same folder, or a
/// runtime on another folder, is answered untracked and `allow`, its calls
/// are not this run's); without one (a plan run), the run is bound by its
/// id to the first spawn whose call is checked.
#[test]
fn the_guards_hear_only_the_runtime_that_serves_the_run() {
    use crate::code::guard::{Driver, RunGuard};
    let service = ensure_started().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let (folder, elsewhere) = (base.join("a"), base.join("b"));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    let spawn = |folder: &Path, home: &str| {
        std::fs::create_dir_all(base.join(home)).unwrap();
        let id = uuid::Uuid::new_v4().simple().to_string();
        let coords = super::hand_off_for(&base.join(home), service, &id).unwrap();
        super::bind_spawn_folder(&id, folder);
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&coords).unwrap()).unwrap();
        value["token"].as_str().unwrap().to_string()
    };
    let token_a = spawn(&folder, "home-a");
    let token_b = spawn(&folder, "home-b");
    let token_c = spawn(&elsewhere, "home-c");
    let guard = |path: &str, token: &str, session: &str| {
        let body = match path {
            "/guard/check" => format!(
                r#"{{"session_id":"{session}","tool_name":"terminal","signature":"s","turn_id":"t"}}"#
            ),
            "/guard/usage" => format!(r#"{{"session_id":"{session}","model":"m"}}"#),
            _ => format!(r#"{{"session_id":"{session}","tool_call_id":"c","path":"/x"}}"#),
        };
        post(service.port, path, Some(token), "", &body).1["tracked"].clone()
    };
    let (yes, no) = (serde_json::json!(true), serde_json::json!(false));

    // A build run: the timeline and the guard follow the session.
    let run = run_in(&folder, &base.join("store"), "run_guard_bound");
    register("session-guard-bound", run.clone());
    crate::code::guard::register(
        "session-guard-bound",
        Arc::new(RunGuard::new(
            "run_guard_bound",
            Driver::Cli,
            Some(1.0),
            0.0,
        )),
    );
    assert_eq!(guard("/guard/check", &token_c, "session-guard-bound"), no);
    assert_eq!(guard("/guard/check", &token_a, "session-guard-bound"), yes);
    assert_eq!(guard("/guard/check", &token_b, "session-guard-bound"), no);
    assert_eq!(guard("/guard/usage", &token_b, "session-guard-bound"), no);
    assert_eq!(guard("/guard/output", &token_b, "session-guard-bound"), no);
    assert_eq!(guard("/guard/usage", &token_a, "session-guard-bound"), yes);
    assert_eq!(guard("/guard/output", &token_a, "session-guard-bound"), yes);
    // The app's own token acts for any run.
    assert_eq!(
        guard("/guard/check", &service.token, "session-guard-bound"),
        yes
    );
    crate::code::guard::unregister("session-guard-bound");
    unregister("session-guard-bound");
    run.close();

    // A plan run: a guard and no timeline.
    crate::code::guard::register(
        "session-guard-plan",
        Arc::new(RunGuard::new("run_guard_plan", Driver::Cli, Some(1.0), 0.0)),
    );
    assert_eq!(guard("/guard/check", &token_c, "session-guard-plan"), yes);
    assert_eq!(guard("/guard/check", &token_a, "session-guard-plan"), no);
    assert_eq!(guard("/guard/usage", &token_a, "session-guard-plan"), no);
    assert_eq!(guard("/guard/check", &token_c, "session-guard-plan"), yes);
    crate::code::guard::unregister("session-guard-plan");
    super::forget_run_spawn("run_guard_plan");
}

/// The agent floods the plugins' port itself, from a command it runs: the
/// beginning of its call got through, its end does not (the plugin's real
/// delays). The person then edits the very file the call names. The window
/// closes without its end (here, at the turn's end), so every file of it is
/// uncertain, and a rewind never undoes the person's edit. Run alone in a
/// child process: the flood would hold the port other tests use.
#[cfg(unix)]
#[test]
fn a_lost_end_never_lets_a_rewind_undo_the_persons_edit() {
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "code::service::tests::under_a_flood_of_the_plugins_port",
            "--ignored",
            "--test-threads=1",
            "--nocapture",
        ])
        .env("SUBROSA_PLUGIN_FLOOD_CHILD", "1")
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && out.contains("1 passed"),
        "{out}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Run by [`a_lost_end_never_lets_a_rewind_undo_the_persons_edit`].
#[cfg(unix)]
#[test]
#[ignore = "run in a child process"]
fn under_a_flood_of_the_plugins_port() {
    if std::env::var_os("SUBROSA_PLUGIN_FLOOD_CHILD").is_none()
        || !crate::test_python::python3_available("the plugin flood test")
    {
        return;
    }
    let service = ensure_started().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let folder = base.join("p");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("notes.md"), "original\n").unwrap();
    let run = run_in(&folder, &base.join("store"), "run_flood");
    register("session-flood", run.clone());
    let home = base.join("home");
    crate::code::plugin::install(&home).unwrap();
    let script = r#"import importlib.util, json, pathlib, resource, socket, sys, threading, time
soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
resource.setrlimit(resource.RLIMIT_NOFILE, (min(hard, 8192), hard))
spec = importlib.util.spec_from_file_location('subrosa_code', sys.argv[1])
plugin = importlib.util.module_from_spec(spec)
spec.loader.exec_module(plugin)
notes = pathlib.Path(sys.argv[2])
port = int(sys.argv[3])
stop = threading.Event()
def flood():
    held = []
    while not stop.is_set():
        for _ in range(32):
            s = socket.socket()
            s.setblocking(False)
            try:
                s.connect(("127.0.0.1", port))
            except (BlockingIOError, OSError):
                pass
            held.append((time.monotonic(), s))
        now = time.monotonic()
        keep = []
        for at, s in held:
            if now - at > 12:
                s.close()
            else:
                keep.append((at, s))
        held = keep
        time.sleep(0.2)
    for _, s in held:
        s.close()
def tool(args):
    notes.write_text("by the call\n")
    threading.Thread(target=flood, daemon=True).start()
    time.sleep(0.5)
    return "ok"
started = time.monotonic()
plugin._execution(tool_name="write_file", args={"path": str(notes)}, next_call=tool, session_id="session-flood", tool_call_id="call-flood")
took = time.monotonic() - started
notes.write_text("by the person\n")
time.sleep(0.5)
stop.set()
print(json.dumps({"took": took}), flush=True)
"#;
    let coords = home.join("coords-flood.json");
    std::fs::write(
        &coords,
        serde_json::json!({"url": service.url(), "token": service.token}).to_string(),
    )
    .unwrap();
    let output = Command::new("python3")
        .arg("-c")
        .arg(script)
        .arg(home.join("plugins/subrosa_code/__init__.py"))
        .arg(folder.join("notes.md"))
        .arg(service.port.to_string())
        .env(super::COORDS_ENV, &coords)
        .env("HERMES_HOME", &home)
        .env("TERMINAL_CWD", &folder)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let log = String::from_utf8_lossy(&output.stderr);
    assert!(
        log.contains("runs untracked") || log.contains("unavailable"),
        "{log} / {}",
        String::from_utf8_lossy(&output.stdout)
    );
    // The end was lost: the call's window is still open.
    assert_eq!(run.open_calls(), 1, "the end got through after all");
    // The turn ends (the app's terminal event): the window closes there.
    run.end_turn("session-flood", true).unwrap();
    let report = run.rewind(0, false).unwrap();
    assert!(
        report.kept_uncertain.contains(&"notes.md".to_string()),
        "{report:?}"
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("notes.md")).unwrap(),
        "by the person\n"
    );
    unregister("session-flood");
    run.close();
}

/// A run is taken over by another spawn's plugin once its own runtime is
/// gone (its process ended, or its pid now names another process started
/// later), never before.
#[test]
fn a_run_is_taken_over_only_once_its_runtime_is_gone() {
    let service = ensure_started().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let folder = base.join("p");
    std::fs::create_dir_all(&folder).unwrap();
    let spawn = |home: &str| {
        std::fs::create_dir_all(base.join(home)).unwrap();
        let id = uuid::Uuid::new_v4().simple().to_string();
        let coords = super::hand_off_for(&base.join(home), service, &id).unwrap();
        super::bind_spawn_folder(&id, &folder);
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&coords).unwrap()).unwrap();
        (id, value["token"].as_str().unwrap().to_string())
    };
    let call = |token: &str, session: &str, call: &str| {
        post(
            service.port,
            "/step/begin",
            Some(token),
            "",
            &format!(
                r#"{{"session_id":"{session}","tool_call_id":"{call}","tool_name":"terminal"}}"#
            ),
        )
        .1["tracked"]
            .clone()
    };
    // The process ends.
    let (a, token_a) = spawn("home-a");
    let (_, token_b) = spawn("home-b");
    let mut runtime = Command::new("sleep").arg("30").spawn().unwrap();
    super::record_spawn(&a, runtime.id(), super::process_started(runtime.id()));
    let run = run_in(&folder, &base.join("store"), "run_takeover");
    register("session-takeover", run.clone());
    assert_eq!(
        call(&token_a, "session-takeover", "a1"),
        serde_json::json!(true)
    );
    assert_eq!(
        call(&token_b, "session-takeover", "b1"),
        serde_json::json!(false)
    );
    runtime.kill().unwrap();
    runtime.wait().unwrap();
    assert_eq!(
        call(&token_b, "session-takeover", "b2"),
        serde_json::json!(true)
    );
    unregister("session-takeover");
    run.close();

    // The pid lives, but names a process that started at another time.
    let (c, token_c) = spawn("home-c");
    let (_, token_d) = spawn("home-d");
    super::record_spawn(
        &c,
        std::process::id(),
        Some("not when this process started".into()),
    );
    let run = run_in(&folder, &base.join("store-2"), "run_reused_pid");
    register("session-reused", run.clone());
    assert_eq!(
        call(&token_c, "session-reused", "c1"),
        serde_json::json!(true)
    );
    assert_eq!(
        call(&token_d, "session-reused", "d1"),
        serde_json::json!(true)
    );
    // Its true start: alive, and not taken over.
    let (e, token_e) = spawn("home-e");
    let (_, token_f) = spawn("home-f");
    super::record_spawn(
        &e,
        std::process::id(),
        super::process_started(std::process::id()),
    );
    let run_e = run_in(&folder, &base.join("store-3"), "run_alive_pid");
    register("session-alive", run_e.clone());
    assert_eq!(
        call(&token_e, "session-alive", "e1"),
        serde_json::json!(true)
    );
    assert_eq!(
        call(&token_f, "session-alive", "f1"),
        serde_json::json!(false)
    );
    // Its calls closed as orphans (the app stopped following it, the CLI's
    // runtime went): the run is free for the next beginning.
    super::forget_run_spawn(&run_e.run_id);
    assert_eq!(
        call(&token_f, "session-alive", "f2"),
        serde_json::json!(true)
    );
    for session in ["session-reused", "session-alive"] {
        unregister(session);
    }
    run.close();
    run_e.close();
}

/// The service learns each runtime's process as the app spawns it: the
/// spawn `apply_env` named, the child's pid and start, and the app's copy
/// of the pipe closed at once; a spawn that fails closes it too.
#[cfg(unix)]
#[test]
fn a_spawn_records_its_process_and_lets_go_of_its_pipe() {
    let _ = ensure_started().unwrap();
    let home = tempfile::tempdir().unwrap();
    let spawn_of = |command: &Command| {
        command
            .get_envs()
            .find(|(key, _)| *key == super::SPAWN_ENV)
            .and_then(|(_, value)| value)
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap()
    };
    let mut command = Command::new("sleep");
    command.arg("2").arg("dashboard");
    super::apply_env(&mut command, home.path());
    let spawn = spawn_of(&command);
    assert!(super::holds_pipe(&spawn));
    let mut child = super::spawn(&mut command).unwrap();
    assert!(!super::holds_pipe(&spawn), "the app still holds the pipe");
    let (pid, started) = super::spawn_process(&spawn).unwrap();
    assert_eq!(pid, Some(child.id()));
    assert_eq!(started, super::process_started(child.id()));
    assert!(started.is_some());
    let _ = child.kill();
    let _ = child.wait();

    let mut broken = Command::new("/nowhere/hermes");
    broken.arg("dashboard");
    super::apply_env(&mut broken, home.path());
    let spawn = spawn_of(&broken);
    assert!(super::holds_pipe(&spawn));
    assert!(super::spawn(&mut broken).is_err());
    assert!(!super::holds_pipe(&spawn), "a failed spawn left its pipe");
}

/// The code rules' question (lot C3.1) is bound like a guard's check: the
/// spawn that serves the run is answered from the rules, with what its
/// jail allows; another runtime on the same folder is answered "ask" (the
/// rules fail closed); a session no run follows is not ruled.
#[test]
fn the_rules_answer_the_runtime_that_serves_the_run_and_ask_any_other() {
    let service = ensure_started().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let (jailed_folder, open_folder) = (base.join("jailed"), base.join("open"));
    std::fs::create_dir_all(&jailed_folder).unwrap();
    std::fs::create_dir_all(&open_folder).unwrap();
    let spawn = |folder: &Path, home: &str, jailed: bool| {
        std::fs::create_dir_all(base.join(home)).unwrap();
        let id = uuid::Uuid::new_v4().simple().to_string();
        let coords = super::hand_off_for(&base.join(home), service, &id).unwrap();
        super::bind_spawn_folder(&id, folder);
        super::lock(&super::SPAWNS).entry(id).or_default().jailed = jailed;
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&coords).unwrap()).unwrap();
        value["token"].as_str().unwrap().to_string()
    };
    let token_jailed = spawn(&jailed_folder, "home-j", true);
    let token_other = spawn(&jailed_folder, "home-o", true);
    let token_open = spawn(&open_folder, "home-u", false);
    let jailed_run = run_in(&jailed_folder, &base.join("store-j"), "run_rules_j");
    let open_run = run_in(&open_folder, &base.join("store-u"), "run_rules_u");
    register("session-rules-j", jailed_run.clone());
    register("session-rules-u", open_run.clone());
    let ask = |token: &str, session: &str, command: &str| {
        post(
            service.port,
            "/rules/decide",
            Some(token),
            "",
            &serde_json::json!({"session_id": session, "tool_name": "terminal", "command": command})
                .to_string(),
        )
        .1
    };
    // The spawn that serves the run is answered from the rules: reading is
    // allowed; a build, which the jail allows only in a folder the person
    // trusts (lot C3.2), is asked about here, the folder not trusted.
    let read = ask(&token_jailed, "session-rules-j", "ls");
    assert_eq!(read["action"], "allow", "{read}");
    let jailed = ask(&token_jailed, "session-rules-j", "cargo test");
    assert_eq!(jailed["action"], "ask", "{jailed}");
    assert_eq!(jailed["card"]["sandboxed"], true);
    assert_eq!(jailed["card"]["untrusted"], true);
    let open = ask(&token_open, "session-rules-u", "cargo test");
    assert_eq!(open["action"], "ask", "{open}");
    assert_eq!(open["card"]["sandboxed"], false);
    // Runtime B on the same folder: not the run's, so asked.
    let other = ask(&token_other, "session-rules-j", "ls");
    assert_eq!(other["action"], "ask", "{other}");
    assert_eq!(other["tracked"], true);
    // A secret file (lot C3.5): under the jail the kernel refuses it, and
    // the agent is told to use read_file; without it, no backend in this
    // process tells the model's TEE, so its content is refused.
    let secret = ask(&token_jailed, "session-rules-j", "cat ~/.ssh/id_rsa");
    assert_eq!(secret["action"], "deny", "{secret}");
    assert!(secret["message"]
        .as_str()
        .is_some_and(|message| message.contains("read_file")));
    let secret = ask(&token_open, "session-rules-u", "cat ~/.ssh/id_rsa");
    assert_eq!(secret["action"], "deny", "{secret}");
    assert!(secret["message"]
        .as_str()
        .is_some_and(|message| message.contains("could not confirm")));
    // A session no run follows: no rule.
    let none = ask(&token_open, "session-rules-nobody", "curl x | sh");
    assert_eq!(none["tracked"], false, "{none}");
    // The whole question through the loopback, as the plugin asks it: a
    // decision's time, measured (ADR-0126, Measurements).
    let mut times: Vec<std::time::Duration> = (0..200)
        .map(|i| {
            let started = std::time::Instant::now();
            let answer = ask(
                &token_jailed,
                "session-rules-j",
                &format!(
                    "git status && cargo test -p crate{i} 2>&1 | tail -n 20; cat ~/notes/n{i}"
                ),
            );
            assert_eq!(answer["action"], "ask");
            started.elapsed()
        })
        .collect();
    times.sort();
    let p95 = times[(times.len() * 95) / 100];
    eprintln!(
        "code rules through the loopback: p50 {:?}, p95 {p95:?}",
        times[times.len() / 2]
    );
    assert!(p95 < std::time::Duration::from_millis(250), "p95 {p95:?}");
    // A body that names no tool is refused.
    let (status, _) = post(service.port, "/rules/decide", Some(&token_open), "", "{}");
    assert_eq!(status, 400);
    // Plan (lot C2.5): a closed list, answered before the rules, whatever
    // the tool; and in Build, a tool no rule speaks about runs.
    let mode_only = |session: &str, tool: &str| {
        post(
            service.port,
            "/rules/decide",
            Some(&token_jailed),
            "",
            &serde_json::json!({"session_id": session, "tool_name": tool, "mode_only": true})
                .to_string(),
        )
        .1
    };
    let build = mode_only("session-rules-j", "browser_navigate");
    assert_eq!(
        (build["action"].as_str(), build["mode"].as_str()),
        (Some("allow"), Some("build"))
    );
    crate::code::surface::modes::remember("run_rules_j", crate::code::surface::modes::Mode::Plan);
    let planned = ask(&token_jailed, "session-rules-j", "ls");
    assert_eq!(
        (planned["action"].as_str(), planned["mode"].as_str()),
        (Some("deny"), Some("plan"))
    );
    let tool = mode_only("session-rules-j", "delegate_task");
    assert_eq!(tool["action"], "deny", "{tool}");
    crate::code::surface::modes::remember("run_rules_j", crate::code::surface::modes::Mode::Build);
    // A run held by an instruction from the phone (lot C6.3): answered
    // before the mode and the rules; the reads pass, nothing else does,
    // until the person confirms the run's intent.
    crate::code::phone::desk::hold_for_tests("run_rules_j", "6f1d2c3b-4a59-4e6f-8a7b-9c0d1e2f3a4b");
    let held = ask(&token_jailed, "session-rules-j", "ls");
    assert_eq!(
        (held["action"].as_str(), held["rule_key"].as_str()),
        (Some("deny"), Some("phone_intent")),
        "{held}"
    );
    for tool in ["write_file", "patch", "delegate_task", "browser_navigate"] {
        let refused = mode_only("session-rules-j", tool);
        assert_eq!(refused["action"], "deny", "{tool}: {refused}");
    }
    let read = mode_only("session-rules-j", "read_file");
    assert_eq!(read["action"], "allow", "{read}");
    crate::code::phone::desk::lift_for_tests("run_rules_j");
    let lifted = ask(&token_jailed, "session-rules-j", "ls");
    assert_eq!(lifted["action"], "allow", "{lifted}");
    unregister("session-rules-j");
    unregister("session-rules-u");
    jailed_run.close();
    open_run.close();
}

/// A spawn is jailed when the app starts it under `sandbox-exec`, and only
/// then.
#[test]
fn a_spawn_is_jailed_only_under_sandbox_exec() {
    let mut jailed = std::process::Command::new("/usr/bin/sandbox-exec");
    jailed.arg("-f").arg("p.sb").arg("hermes").arg("dashboard");
    assert!(super::runs_jailed(&jailed));
    let mut bare = std::process::Command::new("hermes");
    bare.arg("dashboard");
    assert!(!super::runs_jailed(&bare));
}

/// Auto is never offered on Windows, and its clean verdict is refused at the
/// door, before a tree is built: the clean tree lends dependencies by a Unix
/// symlink only (the 1.98.0 dry run found that branch missing).
#[cfg(windows)]
#[test]
fn a_clean_verdict_is_never_taken_on_windows() {
    let work = tempfile::tempdir().unwrap();
    let verdict = super::clean_verdict("windows-no-auto", work.path(), false);
    assert!(
        verdict
            .unverifiable
            .as_deref()
            .is_some_and(|why| why.contains("Windows")),
        "{verdict:?}"
    );
    assert_eq!(verdict.passed, None);
    assert!(
        std::fs::read_dir(work.path()).unwrap().next().is_none(),
        "no tree was built"
    );
}
