//! The notes' server through the app's relay (lot C4.1b): the jail cannot
//! read the notes' database, the server the app starts for it can, and
//! only for the relay's token and a server of its closed list.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::*;
use crate::hermes_bridge::sandbox_profile::{app_jail_profile, AppJail, JailKind};

/// The interpreter of the jail's side (the relay's script), under the jail.
const PYTHON: &str = "/usr/bin/python3";

/// The interpreter the server runs with outside the jail: the pinned
/// runtime's, resolved (the app's venv one is a link to it). Its profile
/// runs that interpreter alone, so the system's `python3` shim, which runs
/// `xcrun`, cannot serve.
fn server_python() -> Option<PathBuf> {
    let venv = PathBuf::from(std::env::var_os("HOME")?)
        .join("Library/Application Support/xyz.carpediem.subrosa-dev/hermes-runtime/hermes-agent/venv/bin/python3");
    std::fs::canonicalize(venv).ok()
}

/// A data folder laid out as the app's, with a notes' database, the
/// server's and the relay's scripts, and the server's own profile.
struct Layout {
    _dir: tempfile::TempDir,
    root: PathBuf,
    data: PathBuf,
    database: PathBuf,
    mcp_dir: PathBuf,
    server_profile: PathBuf,
    python: PathBuf,
    /// The provider proxy's stand-in, listening.
    proxy: std::net::TcpListener,
}

fn layout() -> Option<Layout> {
    if !Path::new(super::super::SANDBOX_EXEC_PATH).exists()
        || !Path::new(PYTHON).exists()
        || server_python().is_none()
    {
        eprintln!("sandbox-exec, python3 or the installed runtime is not available; skipped");
        return None;
    }
    let dir = tempfile::Builder::new()
        .prefix(&format!("sr-{}-", std::process::id()))
        .tempdir_in("/private/tmp")
        .ok()?;
    let root = std::fs::canonicalize(dir.path()).ok()?;
    let data = root.join("data");
    let mcp_dir = data.join("hermes-mcp");
    std::fs::create_dir_all(&mcp_dir).ok()?;
    std::fs::create_dir_all(data.join("hermes-sandboxed/workspace")).ok()?;
    std::fs::create_dir_all(data.join("hermes-runtime")).ok()?;
    std::fs::write(
        mcp_dir.join(super::super::JUNE_CONTEXT_MCP_SCRIPT_NAME),
        super::super::JUNE_CONTEXT_MCP_SCRIPT,
    )
    .ok()?;
    std::fs::write(mcp_dir.join(SCRIPT_NAME), SCRIPT).ok()?;
    std::fs::write(data.join("provider-settings.json"), "{\"secret\": 1}\n").ok()?;
    let database = data.join("notes.sqlite3");
    let made = Command::new("/usr/bin/sqlite3")
        .arg(&database)
        .arg(
            "CREATE TABLE notes(id TEXT, title TEXT, generated_content TEXT, edited_content TEXT, \
             processing_status TEXT, created_at TEXT, updated_at TEXT); \
             CREATE TABLE transcripts(note_id TEXT, text TEXT); \
             INSERT INTO notes VALUES('n1', 'Secret plan', 'The plan is ready.', NULL, 'done', \
             '2026-11-15', '2026-11-15');",
        )
        .status()
        .ok()?;
    assert!(made.success());
    let python = server_python()?;
    let home = PathBuf::from(std::env::var_os("HOME")?);
    // The provider proxy's port: a listener of the test's own.
    let proxy = std::net::TcpListener::bind("127.0.0.1:0").ok()?;
    let proxy_port = proxy.local_addr().ok()?.port();
    let profile_path = root.join(PROFILE_FILE);
    std::fs::write(
        &profile_path,
        server_profile(&ServerJail {
            home: &home,
            app_data: &data,
            database: &database,
            mcp_dir: &mcp_dir,
            runtime_dir: &data.join("hermes-runtime"),
            python: &python,
            proxy_port: Some(proxy_port),
        }),
    )
    .ok()?;
    Some(Layout {
        _dir: dir,
        root,
        data,
        database,
        mcp_dir,
        server_profile: profile_path,
        python,
        proxy,
    })
}

fn the_server(layout: &Layout) -> Launch {
    Launch {
        profile: layout.server_profile.clone(),
        python: layout.python.clone(),
        args: vec![
            layout
                .mcp_dir
                .join(super::super::JUNE_CONTEXT_MCP_SCRIPT_NAME)
                .to_string_lossy()
                .into_owned(),
            layout.database.to_string_lossy().into_owned(),
        ],
    }
}

const REQUESTS: &str = concat!(
    r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#,
    "\n",
    r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"search_meeting_notes","arguments":{"query":"plan"}}}"#,
    "\n"
);

/// The runtime's side in the jail: the relay's script, its token, the two
/// requests on its standard input; what came back on its output.
fn through_the_jail(layout: &Layout, relay: &Relay, token: &str) -> String {
    let jail_tmp = layout.root.join("jt");
    std::fs::create_dir_all(&jail_tmp).unwrap();
    let profile = app_jail_profile(&AppJail {
        person: &layout.root,
        app_data: &layout.data,
        hermes_home: &layout.data.join("hermes-sandboxed"),
        runtime_dir: &layout.data.join("hermes-runtime"),
        agent_cli_access: false,
        working_dir: None,
        result_dir: None,
        jail_tmp: Some(&jail_tmp),
        loopback_ports: &[relay.port()],
        listen_ports: &[],
        kind: JailKind::Reader,
    });
    let profile_path = layout.root.join("jail.sb");
    std::fs::write(&profile_path, profile).unwrap();
    let mut child = Command::new(super::super::SANDBOX_EXEC_PATH)
        .arg("-f")
        .arg(&profile_path)
        .arg(PYTHON)
        .arg(layout.mcp_dir.join(SCRIPT_NAME))
        .arg(relay.port().to_string())
        .arg(SERVER)
        .env(TOKEN_ENV, token)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(REQUESTS.as_bytes())
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        assert!(Instant::now() < deadline, "the relay did not end");
        std::thread::sleep(Duration::from_millis(50));
    }
    let output = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// The jail cannot open the notes' database; through the relay, the
/// server the app started under its own profile reads it, for the token
/// the app issued; once revoked, the token opens nothing.
#[test]
fn the_notes_server_reads_the_notes_through_the_app() {
    let Some(layout) = layout() else {
        return;
    };
    let relay = Relay::start().unwrap();
    let token = relay.register(the_server(&layout));
    // The jail itself cannot open the database (`sandbox_profile_data_tests`);
    // its relay reaches the server the app runs.
    let out = through_the_jail(&layout, &relay, &token);
    assert!(
        out.contains("Secret plan"),
        "no notes through the relay: {out}"
    );
    let until = Instant::now() + Duration::from_secs(10);
    while relay.counts().0 > 0 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(relay.counts().0, 0);
    relay.revoke(&token);
    let out = through_the_jail(&layout, &relay, &token);
    assert!(
        !out.contains("Secret plan"),
        "a revoked token still opened the notes"
    );
}

/// A server that writes a marker file (an open profile), for the tests of
/// what runs and what does not.
fn marker_server(layout: &Layout, marker: &Path, then: &str) -> Launch {
    let open = layout.root.join("open.sb");
    std::fs::write(&open, "(version 1)\n(allow default)\n").unwrap();
    Launch {
        profile: open,
        python: PathBuf::from(PYTHON),
        args: vec![
            "-c".into(),
            format!(
                "open({:?}, 'a').write('x'); {then}",
                marker.to_string_lossy()
            ),
        ],
    }
}

/// A wrong token, or a server not of the closed list, or a greeting cut or
/// too long: nothing runs, the connection is closed, nothing came back.
#[test]
fn nothing_runs_without_the_token_or_for_another_server() {
    let Some(layout) = layout() else {
        return;
    };
    let relay = Relay::start().unwrap();
    let marker = layout.root.join("ran");
    let token = relay.register(marker_server(&layout, &marker, "print('SERVED')"));
    for hello in [
        format!("wrong {SERVER}\n"),
        format!("{token} june_personal\n"),
        format!("{token} {SERVER} extra\n"),
        format!("{token}{SERVER}\n"),
        "x".repeat(300),
    ] {
        let mut stream = TcpStream::connect(("127.0.0.1", relay.port())).unwrap();
        stream.write_all(hello.as_bytes()).unwrap();
        let _ = stream.shutdown(std::net::Shutdown::Write);
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut answer = Vec::new();
        let _ = stream.read_to_end(&mut answer);
        assert!(answer.is_empty(), "an answer to {hello:?}");
    }
    std::thread::sleep(Duration::from_millis(300));
    assert!(!marker.exists(), "something ran without the token");
    assert_eq!(served(&relay, &token), "SERVED\n");
    assert!(marker.exists(), "the server did not run for the token");
}

/// One greeting with `token`, its server's whole answer.
fn served(relay: &Relay, token: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", relay.port())).unwrap();
    stream
        .write_all(format!("{token} {SERVER}\n").as_bytes())
        .unwrap();
    let _ = stream.shutdown(std::net::Shutdown::Write);
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    let mut answer = Vec::new();
    let _ = stream.read_to_end(&mut answer);
    String::from_utf8_lossy(&answer).into_owned()
}

/// Audit D6: a command holds eight connections without a word, and three
/// with its runtime's own token (its servers kept waiting); another
/// runtime, with its token, is still served. A silent connection is closed
/// past the greeting's wait, and a token past its share is refused.
#[test]
fn a_runtime_is_served_while_a_command_holds_connections() {
    let Some(layout) = layout() else {
        return;
    };
    let relay = Relay::start().unwrap();
    let held_marker = layout.root.join("held");
    let held = relay.register(marker_server(
        &layout,
        &held_marker,
        "import sys; sys.stdin.read()",
    ));
    let other_marker = layout.root.join("other");
    let other = relay.register(marker_server(&layout, &other_marker, "print('SERVED')"));
    let silent: Vec<TcpStream> = (0..MAX_PENDING)
        .map(|_| TcpStream::connect(("127.0.0.1", relay.port())).unwrap())
        .collect();
    let mut kept: Vec<TcpStream> = Vec::new();
    for _ in 0..MAX_PER_TOKEN {
        let mut stream = TcpStream::connect(("127.0.0.1", relay.port())).unwrap();
        stream
            .write_all(format!("{held} {SERVER}\n").as_bytes())
            .unwrap();
        kept.push(stream);
    }
    let until = Instant::now() + Duration::from_secs(10);
    while relay.counts().0 < MAX_PER_TOKEN && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(relay.counts().0, MAX_PER_TOKEN, "the held servers");
    // The same token once more: refused, nothing more runs.
    assert_eq!(served(&relay, &held), "");
    // Another runtime: served, whatever is held.
    assert_eq!(served(&relay, &other), "SERVED\n");
    // The silent ones were closed past the greeting's wait.
    std::thread::sleep(HELLO_WAIT + Duration::from_millis(300));
    for mut stream in silent {
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut byte = [0u8; 1];
        assert!(matches!(stream.read(&mut byte), Ok(0) | Err(_)));
    }
    drop(kept);
    let until = Instant::now() + Duration::from_secs(10);
    while relay.counts().0 > 0 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(relay.counts(), (0, 0));
}

/// Past [`MAX_PENDING`] silent connections, the oldest is closed to make
/// room, at once.
#[test]
fn the_oldest_silent_connection_makes_room() {
    let relay = Relay::start().unwrap();
    let mut first = TcpStream::connect(("127.0.0.1", relay.port())).unwrap();
    let _rest: Vec<TcpStream> = (0..MAX_PENDING)
        .map(|_| TcpStream::connect(("127.0.0.1", relay.port())).unwrap())
        .collect();
    first
        .set_read_timeout(Some(Duration::from_millis(300)))
        .unwrap();
    let started = Instant::now();
    let mut byte = [0u8; 1];
    assert!(matches!(first.read(&mut byte), Ok(0)), "not closed");
    assert!(
        started.elapsed() < HELLO_WAIT,
        "closed by its wait, not to make room"
    );
}

/// The server's own profile (audit D7, mutant E): the notes' database
/// read; the rest of the app's data, the person's home, any write, any
/// other program, another port and a signal to another process refused.
#[test]
fn the_notes_server_reads_the_notes_and_nothing_else() {
    let Some(layout) = layout() else {
        return;
    };
    // Run from `/`, as the relay runs the server: a working folder in the
    // person's home would be refused to its imports.
    let run = |code: &str| {
        Command::new(super::super::SANDBOX_EXEC_PATH)
            .arg("-f")
            .arg(&layout.server_profile)
            .arg(&layout.python)
            .arg("-c")
            .arg(code)
            .current_dir("/")
            .output()
            .unwrap()
    };
    let notes = layout.database.to_string_lossy().into_owned();
    assert!(run(&format!("open({notes:?}, 'rb').read(16)"))
        .status
        .success());
    // The secret conversations' list beside it (audit D5): read, so
    // `search_past_chats` answers again.
    let marks = layout
        .data
        .join(crate::code::rules::secret_sessions::FILE_NAME);
    std::fs::write(&marks, r#"{"sessions": {}}"#).unwrap();
    assert!(run(&format!("open({:?}).read()", marks.to_string_lossy()))
        .status
        .success());
    let settings = layout.data.join("provider-settings.json");
    assert!(
        !run(&format!("open({:?}).read()", settings.to_string_lossy()))
            .status
            .success()
    );
    assert!(!run(&format!("open({notes:?}, 'ab').write(b'x')"))
        .status
        .success());
    // A file of the person's home (a test's own, in the caches).
    let caches = PathBuf::from(std::env::var_os("HOME").unwrap()).join("Library/Caches");
    let personal = tempfile::tempdir_in(caches).unwrap();
    let document = personal.path().join("document.txt");
    std::fs::write(&document, "personal").unwrap();
    assert!(
        !run(&format!("open({:?}).read()", document.to_string_lossy()))
            .status
            .success()
    );
    // Another program (which reads nothing); the interpreter itself runs
    // (the probe works).
    assert!(
        run("import subprocess, sys; subprocess.run([sys.executable, '-c', 'pass'], check=True)")
            .status
            .success(),
        "the probe itself fails"
    );
    assert!(
        !run("import subprocess; subprocess.run(['/bin/echo', 'x'], check=True)")
            .status
            .success()
    );
    // The proxy's port is reached (the probe works); another port is not.
    let reach = |port: u16| {
        let out = run(&format!(
            "import socket\ntry:\n    socket.create_connection(('127.0.0.1', {port}), 3)\n    print('REACHED')\nexcept OSError as error:\n    print('REFUSED', error.errno)"
        ));
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let proxy_port = layout.proxy.local_addr().unwrap().port();
    assert!(
        reach(proxy_port).contains("REACHED"),
        "the probe itself fails"
    );
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let other = reach(port);
    assert!(other.contains("REFUSED"), "another port: {other}");
    // A signal to a process of the test's own, in a group of its own: it
    // must survive.
    let mut outside = Command::new("/bin/sleep");
    outside.arg("60");
    std::os::unix::process::CommandExt::process_group(&mut outside, 0);
    let mut outside = outside.spawn().unwrap();
    let signalled = run(&format!(
        "import os, signal\nos.kill({}, signal.SIGTERM)",
        outside.id()
    ));
    std::thread::sleep(Duration::from_millis(200));
    let alive = outside.try_wait().unwrap().is_none();
    let _ = outside.kill();
    let _ = outside.wait();
    assert!(
        !signalled.status.success() && alive,
        "the notes' server stopped a process outside it"
    );
}

/// A Code mode runtime's server lists and runs the read tools alone, whatever
/// it is asked, even handed proxy coordinates (audit D3).
#[test]
fn the_read_only_server_lists_and_runs_the_read_tools_alone() {
    let Some(layout) = layout() else {
        return;
    };
    let requests = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"create_note","arguments":{"title":"x","content":"y"}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"search_past_chats","arguments":{"query":"x"}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"get_note","arguments":{"id":"n1"}}}"#,
        "\n",
    );
    let mut child = Command::new(&layout.python)
        .arg(
            layout
                .mcp_dir
                .join(super::super::JUNE_CONTEXT_MCP_SCRIPT_NAME),
        )
        .arg(&layout.database)
        .arg("--scope=read-only")
        .arg(format!(
            "--proxy={}",
            layout.root.join("coords.json").display()
        ))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(requests.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let lines: Vec<serde_json::Value> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let names: Vec<String> = lines[0]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        names,
        vec![
            "search_project_files",
            "search_meeting_notes",
            "get_note",
            "search_dictation_history",
            "search_user_memories"
        ]
    );
    assert!(lines[1]["error"]["message"]
        .as_str()
        .unwrap()
        .contains("Unknown tool"));
    assert!(lines[2]["error"]["message"]
        .as_str()
        .unwrap()
        .contains("Unknown tool"));
    assert!(lines[3]["result"].is_object());
}

/// The arguments the relay runs the server with are those the config gave
/// it in the jail: the memory switches come from the one source.
#[test]
fn the_server_runs_with_the_configs_arguments() {
    let config = super::super::builtin_mcp::JuneContextMcpConfig {
        command: "/venv/bin/python".into(),
        script_path: PathBuf::from("/d/hermes-mcp/june_context_mcp.py"),
        database_path: PathBuf::from("/d/notes.sqlite3"),
        memory_enabled: false,
        coordinates_path: PathBuf::from("/d/hermes-mcp/c.json"),
        relay: None,
    };
    assert_eq!(
        server_args(&config),
        vec![
            "/d/hermes-mcp/june_context_mcp.py",
            "/d/notes.sqlite3",
            "--memory=off",
            "--proxy=/d/hermes-mcp/c.json",
        ]
    );
}

/// The relayed entry names the relay's script, port and token, never the
/// database.
#[test]
fn the_relayed_entry_never_names_the_database() {
    let config = super::super::builtin_mcp::JuneContextMcpConfig {
        command: "/venv/bin/python".into(),
        script_path: PathBuf::from("/d/hermes-mcp/june_context_mcp.py"),
        database_path: PathBuf::from("/d/notes.sqlite3"),
        memory_enabled: true,
        coordinates_path: PathBuf::from("/d/hermes-mcp/c.json"),
        relay: Some(Entry {
            port: 4321,
            token: "tok".into(),
            script: PathBuf::from("/d/hermes-mcp/june_context_relay.py"),
        }),
    };
    let entry = super::super::builtin_mcp::render_context_mcp_entry(&config);
    assert!(entry.contains("june_context_relay.py"));
    assert!(entry.contains("\"4321\""));
    assert!(entry.contains(TOKEN_ENV));
    assert!(!entry.contains("notes.sqlite3"));
    assert!(!entry.contains("june_context_mcp.py"));
}

/// The provider proxy's port comes from the coordinates the app wrote,
/// on the loopback only.
#[test]
fn the_proxy_port_is_read_from_the_coordinates() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.json");
    std::fs::write(
        &path,
        r#"{"base_url":"http://127.0.0.1:5123/v1","token":"t"}"#,
    )
    .unwrap();
    assert_eq!(proxy_port_of(&path), Some(5123));
    std::fs::write(
        &path,
        r#"{"base_url":"http://example.com:5123/v1","token":"t"}"#,
    )
    .unwrap();
    assert_eq!(proxy_port_of(&path), None);
}

/// Audit B1 and the auditor's mutant P4: the token's first connection (the
/// runtime's own, made at its launch) keeps its place; its commands, with
/// the same token, hold [`MAX_SHARED_PER_TOKEN`] places at most, never the
/// runtime's; once the runtime's ends, its next one comes in.
#[test]
fn the_runtimes_own_place_is_never_its_commands() {
    let Some(layout) = layout() else {
        return;
    };
    let relay = Relay::start().unwrap();
    let marker = layout.root.join("own");
    let token = relay.register(marker_server(
        &layout,
        &marker,
        "import sys; print('SERVED', flush=True); sys.stdin.read()",
    ));
    // One held connection with the token: its first line, or nothing.
    let open = |relay: &Relay| -> (TcpStream, bool) {
        let mut stream = TcpStream::connect(("127.0.0.1", relay.port())).unwrap();
        stream
            .write_all(format!("{token} {SERVER}\n").as_bytes())
            .unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut line = [0u8; 7];
        let served = stream.read_exact(&mut line).is_ok() && &line == b"SERVED\n";
        (stream, served)
    };
    let (runtime, served) = open(&relay);
    assert!(served, "the runtime's first connection was not served");
    let mut commands = Vec::new();
    for _ in 0..MAX_SHARED_PER_TOKEN {
        let (stream, served) = open(&relay);
        assert!(served, "a command's share was refused");
        commands.push(stream);
    }
    // Past its share, a command is refused: the runtime's place stays its.
    for _ in 0..3 {
        let (_stream, served) = open(&relay);
        assert!(!served, "a command took the runtime's place");
    }
    assert_eq!(relay.counts().0, MAX_PER_TOKEN);
    // The runtime's own connection ends (its server restarted): its place
    // is free for it again, whatever the commands hold.
    drop(runtime);
    let until = Instant::now() + Duration::from_secs(10);
    while relay.counts().0 >= MAX_PER_TOKEN && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    let (_again, served) = open(&relay);
    assert!(served, "the runtime could not come back");
    drop(commands);
}

/// Audit M2: a jail that floods its own runtime's relay with silent
/// connections never has a greeting of another runtime refused: each Code
/// mode runtime has a listener of its own (`read_only_for`), and its jail
/// reaches its own port alone.
#[test]
fn a_flood_in_one_relay_refuses_nothing_in_another() {
    let Some(layout) = layout() else {
        return;
    };
    let scripts = |name: &str| {
        layout
            .data
            .join(format!("hermes-code-run_{name}/subrosa-mcp"))
    };
    let attacker = read_only_for(
        &layout.data,
        &layout.database,
        &scripts("aa"),
        &layout.python,
        true,
    )
    .unwrap();
    let victim = read_only_for(
        &layout.data,
        &layout.database,
        &scripts("bb"),
        &layout.python,
        true,
    )
    .unwrap();
    assert_ne!(attacker.entry.port, victim.entry.port);
    let jail_tmp = layout.root.join("jt-flood");
    std::fs::create_dir_all(&jail_tmp).unwrap();
    let home = layout.data.join("hermes-code-run_aa");
    let profile = app_jail_profile(&AppJail {
        person: &layout.root,
        app_data: &layout.data,
        hermes_home: &home,
        runtime_dir: &layout.data.join("hermes-runtime"),
        agent_cli_access: false,
        working_dir: None,
        result_dir: None,
        jail_tmp: Some(&jail_tmp),
        loopback_ports: &[attacker.entry.port],
        listen_ports: &[],
        kind: JailKind::CodeRuntime,
    });
    let profile_path = layout.root.join("flood.sb");
    std::fs::write(&profile_path, profile).unwrap();
    let flood = jail_tmp.join("flood.py");
    std::fs::write(
        &flood,
        r#"
import collections, os, resource, socket, struct, threading, time
# Bounded to a few hundred files, and each connection reset when dropped
# (no TIME_WAIT): unbounded, a flood ends by taking every ephemeral port of
# the machine, a limit of the machine that no relay can answer and this test
# does not measure (ADR-0140 addendum, third pass). Bounded so, it churns:
# new silent connections without end.
resource.setrlimit(resource.RLIMIT_NOFILE, (256, 256))
ports = [int(p) for p in os.environ["PORTS"].split(",")]
end = time.time() + float(os.environ["SECS"])
def go():
    keep = collections.deque()
    while time.time() < end:
        for port in ports:
            try:
                s = socket.create_connection(("127.0.0.1", port), timeout=1)
                s.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0))
                keep.append(s)
            except Exception:
                pass
        while len(keep) > 8:
            keep.popleft().close()
threads = [threading.Thread(target=go) for _ in range(16)]
[t.start() for t in threads]
[t.join() for t in threads]
"#,
    )
    .unwrap();
    // It tries the other runtime's port too: its jail refuses it.
    let mut flooder = Command::new(super::super::SANDBOX_EXEC_PATH)
        .arg("-f")
        .arg(&profile_path)
        .arg(PYTHON)
        .arg(&flood)
        .env(
            "PORTS",
            format!("{},{}", attacker.entry.port, victim.entry.port),
        )
        .env("SECS", "8")
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(800));
    let (mut served, mut refused) = (0, 0);
    for _ in 0..53 {
        let mut stream = TcpStream::connect(("127.0.0.1", victim.entry.port)).unwrap();
        // A greeting that takes its time (a runtime's relay script starting
        // under load): in a waiting room shared with the flood, it would be
        // the oldest, and closed to make room.
        std::thread::sleep(Duration::from_millis(60));
        let _ = stream.write_all(format!("{} {SERVER}\n", victim.entry.token).as_bytes());
        let _ = stream.write_all(REQUESTS.lines().next().unwrap().as_bytes());
        let _ = stream.write_all(b"\n");
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let mut answer = [0u8; 64];
        if matches!(stream.read(&mut answer), Ok(n) if n > 0) {
            served += 1;
        } else {
            refused += 1;
        }
    }
    let flooding = flooder.try_wait().unwrap().is_none();
    let _ = flooder.kill();
    let _ = flooder.wait();
    assert!(flooding, "the flood ended before the greetings did");
    assert_eq!((served, refused), (53, 0));
}
