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

/// The runtime as the app spawns it: a coordinates file of its own (owner
/// only), only its path in the environment; once the plugin has loaded,
/// the file is gone and `ps eww` of the process shows no token.
#[cfg(unix)]
#[test]
fn a_runtime_gets_its_token_in_a_file_ps_never_shows() {
    use std::io::BufRead as _;
    use std::os::unix::fs::PermissionsExt as _;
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
    assert!(helper
        .get_envs()
        .all(|(key, value)| key != super::COORDS_ENV || value.is_none()));
    // The runtime (`dashboard` among its arguments) gets a file.
    let mut runtime = Command::new("python3");
    runtime
        .args([
            "-c",
            "import importlib.util, sys\n\
             spec = importlib.util.spec_from_file_location('subrosa_code', sys.argv[1])\n\
             plugin = importlib.util.module_from_spec(spec)\n\
             spec.loader.exec_module(plugin)\n\
             print('loaded', flush=True)\n\
             sys.stdin.read()\n",
        ])
        .arg(home.join("plugins/subrosa_code/__init__.py"))
        .arg("dashboard");
    super::apply_env(&mut runtime, &home);
    let file = runtime
        .get_envs()
        .find(|(key, _)| *key == super::COORDS_ENV)
        .and_then(|(_, value)| value.map(std::path::PathBuf::from))
        .expect("the runtime gets a coordinates file");
    let mode = std::fs::metadata(&file).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let token = serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(&file).unwrap())
        .unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(
        token, service.token,
        "a token of its own, not the service's"
    );
    let mut child = runtime
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    std::io::BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert_eq!(line.trim(), "loaded");
    assert!(!file.exists(), "the plugin deleted its file at load");
    let ps = Command::new("ps")
        .args(["eww", "-p", &child.id().to_string()])
        .output()
        .unwrap();
    let shown = String::from_utf8_lossy(&ps.stdout);
    assert!(
        shown.contains("SUBROSA_CODE_COORDS"),
        "ps does show the environment: {shown}"
    );
    assert!(
        !shown.contains(&token),
        "the token is not in the environment"
    );
    drop(child.stdin.take());
    child.wait().unwrap();
    // The issued token is accepted, a stale one is not.
    let begin = r#"{"session_id":"nobody","tool_call_id":"c","tool_name":"patch"}"#;
    assert_eq!(
        post(service.port, "/step/begin", Some(&token), "", begin).0,
        200
    );
    // The next runtime of the same home deletes a file an earlier spawn
    // never took, and revokes its token.
    let mut next = Command::new("python3");
    next.arg("dashboard");
    super::apply_env(&mut next, &home);
    let untaken = next
        .get_envs()
        .find(|(key, _)| *key == super::COORDS_ENV)
        .and_then(|(_, value)| value.map(std::path::PathBuf::from))
        .unwrap();
    let untaken_token =
        serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(&untaken).unwrap())
            .unwrap()["token"]
            .as_str()
            .unwrap()
            .to_string();
    let mut again = Command::new("python3");
    again.arg("dashboard");
    super::apply_env(&mut again, &home);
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
        // The one structural tool that writes the folder stays framed.
        if server == "subrosa_code" {
            assert!(expected.remove("structural_rewrite_apply"));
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

/// Each plugin token is tied to its spawn's folder: runtime B's plugin
/// cannot open a step in the run runtime A serves.
#[test]
fn a_plugin_opens_steps_only_in_the_run_of_its_own_runtime() {
    let service = ensure_started().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let (folder_a, folder_b) = (base.join("a"), base.join("b"));
    std::fs::create_dir_all(&folder_a).unwrap();
    std::fs::create_dir_all(&folder_b).unwrap();
    let spawn = |folder: &Path, home: &str| {
        std::fs::create_dir_all(base.join(home)).unwrap();
        let coords = super::hand_off(&base.join(home), service).unwrap();
        super::bind_spawn_folder(&coords, folder);
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&coords).unwrap()).unwrap();
        value["token"].as_str().unwrap().to_string()
    };
    let token_a = spawn(&folder_a, "home-a");
    let token_b = spawn(&folder_b, "home-b");
    let run = run_in(&folder_a, &base.join("store"), "run_spawn_a");
    register("session-spawn-a", run.clone());
    let begin = |token: &str, call: &str| {
        post(
            service.port,
            "/step/begin",
            Some(token),
            "",
            &format!(r#"{{"session_id":"session-spawn-a","tool_call_id":"{call}","tool_name":"terminal"}}"#),
        )
        .1["tracked"]
            .clone()
    };
    assert_eq!(begin(&token_b, "forged"), serde_json::json!(false));
    assert_eq!(begin(&token_a, "real"), serde_json::json!(true));
    // Nor end its calls.
    let end = |token: &str| {
        post(
            service.port,
            "/step/end",
            Some(token),
            "",
            r#"{"session_id":"session-spawn-a","tool_call_id":"real"}"#,
        )
        .1["tracked"]
            .clone()
    };
    assert_eq!(end(&token_b), serde_json::json!(false));
    assert_eq!(end(&token_a), serde_json::json!(true));
    unregister("session-spawn-a");
    run.close();
}

/// A beginning that never reached the app (a flood of the plugins' port by
/// the agent itself, a timeout): the end still does, and what the call
/// wrote is a step of that call where every file is uncertain, never a
/// change by hand.
#[test]
fn a_lost_beginning_leaves_the_calls_writes_uncertain_never_by_hand() {
    let service = ensure_started().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let folder = base.join("p");
    std::fs::create_dir_all(&folder).unwrap();
    let run = run_in(&folder, &base.join("store"), "run_lost_begin");
    register("session-lost-begin", run.clone());
    std::fs::write(folder.join("written.txt"), "by the call\n").unwrap();
    let (_, ended) = post(
        service.port,
        "/step/end",
        Some(&service.token),
        "",
        r#"{"session_id":"session-lost-begin","tool_call_id":"never-begun","tool_name":"write_file"}"#,
    );
    let n = ended["step"].as_u64().unwrap();
    let step = run
        .steps()
        .into_iter()
        .find(|s| u64::from(s.n) == n)
        .unwrap();
    assert_eq!(step.attribution, Attribution::Tool);
    assert_eq!(step.uncertain, vec!["written.txt"]);
    unregister("session-lost-begin");
    run.close();
}
