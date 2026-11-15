//! The notes' server through the app's relay (lot C4.1b): the jail cannot
//! read the notes' database, the server the app starts for it can, and
//! only for the relay's token and a server of its closed list.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::*;
use crate::hermes_bridge::sandbox_profile::{app_jail_profile, AppJail};

const PYTHON: &str = "/usr/bin/python3";

/// A data folder laid out as the app's, with a notes' database, the
/// server's and the relay's scripts, and the server's own profile.
struct Layout {
    _dir: tempfile::TempDir,
    root: PathBuf,
    data: PathBuf,
    database: PathBuf,
    mcp_dir: PathBuf,
    server_profile: PathBuf,
}

fn layout() -> Option<Layout> {
    if !Path::new(super::super::SANDBOX_EXEC_PATH).exists() || !Path::new(PYTHON).exists() {
        eprintln!("sandbox-exec or python3 is not available; skipped");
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
    let profile_path = root.join(PROFILE_FILE);
    std::fs::write(
        &profile_path,
        server_profile(
            &root,
            &data,
            &database,
            &mcp_dir,
            &data.join("hermes-runtime"),
            1,
        ),
    )
    .ok()?;
    Some(Layout {
        _dir: dir,
        root,
        data,
        database,
        mcp_dir,
        server_profile: profile_path,
    })
}

fn the_server(layout: &Layout) -> Launch {
    Launch {
        profile: layout.server_profile.clone(),
        python: PathBuf::from(PYTHON),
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
        media_gallery: false,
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
/// server the app started under its own profile reads it.
#[test]
fn the_notes_server_reads_the_notes_through_the_app() {
    let Some(layout) = layout() else {
        return;
    };
    let relay = Relay::start().unwrap();
    relay.set_launch(the_server(&layout));
    // The jail itself cannot open the database (`sandbox_profile_data_tests`);
    // its relay reaches the server the app runs.
    let out = through_the_jail(&layout, &relay, relay.token());
    assert!(
        out.contains("Secret plan"),
        "no notes through the relay: {out}"
    );
    // The connection is gone once the jail's side is.
    let until = Instant::now() + Duration::from_secs(10);
    while relay.live() > 0 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(relay.live(), 0);
}

/// A wrong token, or a server not of the closed list: nothing runs, the
/// connection is closed, nothing came back.
#[test]
fn nothing_runs_without_the_token_or_for_another_server() {
    let Some(layout) = layout() else {
        return;
    };
    let relay = Relay::start().unwrap();
    let marker = layout.root.join("ran");
    let open = layout.root.join("open.sb");
    std::fs::write(&open, "(version 1)\n(allow default)\n").unwrap();
    relay.set_launch(Launch {
        profile: open,
        python: PathBuf::from(PYTHON),
        args: vec![
            "-c".into(),
            format!("open({:?}, 'w').write('x')", marker.to_string_lossy()),
        ],
    });
    for hello in [
        format!("wrong {SERVER}\n"),
        format!("{} june_personal\n", relay.token()),
        format!("{} {SERVER} extra\n", relay.token()),
        format!("{}{SERVER}\n", relay.token()),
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
    // The right greeting runs it.
    let mut stream = TcpStream::connect(("127.0.0.1", relay.port())).unwrap();
    stream
        .write_all(format!("{} {SERVER}\n", relay.token()).as_bytes())
        .unwrap();
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let mut answer = Vec::new();
    let _ = stream.read_to_end(&mut answer);
    assert!(marker.exists(), "the server did not run for the token");
}

/// Past `MAX_LIVE` connections, the next is closed at once.
#[test]
fn the_relay_serves_a_bounded_number_of_connections() {
    let relay = Relay::start().unwrap();
    let held: Vec<TcpStream> = (0..MAX_LIVE)
        .map(|_| TcpStream::connect(("127.0.0.1", relay.port())).unwrap())
        .collect();
    let until = Instant::now() + Duration::from_secs(5);
    while relay.live() < MAX_LIVE && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(relay.live(), MAX_LIVE);
    let mut extra = TcpStream::connect(("127.0.0.1", relay.port())).unwrap();
    extra
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let started = Instant::now();
    let mut byte = [0u8; 1];
    let read = extra.read(&mut byte);
    assert!(matches!(read, Ok(0) | Err(_)));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "not closed at once"
    );
    drop(held);
}

/// The server's own profile: the notes' database read, the rest of the
/// app's data refused, nothing written.
#[test]
fn the_notes_server_reads_the_notes_and_nothing_else_of_the_app() {
    let Some(layout) = layout() else {
        return;
    };
    let run = |code: &str| {
        Command::new(super::super::SANDBOX_EXEC_PATH)
            .arg("-f")
            .arg(&layout.server_profile)
            .arg(PYTHON)
            .arg("-c")
            .arg(code)
            .output()
            .unwrap()
    };
    let notes = layout.database.to_string_lossy().into_owned();
    assert!(run(&format!("open({notes:?}, 'rb').read(16)"))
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
