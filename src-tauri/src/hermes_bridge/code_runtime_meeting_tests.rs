//! A chat born of a meeting reads its spec alone (lot C8.4, second pass,
//! M1): its runtime is offered no notes' server, and it never goes to the
//! runtime of its mode. Not macOS-only: the config and the servers are the
//! same everywhere, and Linux and Windows are where the refusal matters.

use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::process::Stdio;

use super::*;

/// The notes' read tools, by name (`june_context_mcp.py --scope=read-only`).
#[cfg(unix)]
const NOTES_TOOLS: &[&str] = &[
    "search_project_files",
    "search_meeting_notes",
    "get_note",
    "search_dictation_history",
    "search_user_memories",
];

/// Each server of `config`'s `mcp_servers`, launched for real as the
/// runtime launches it (its command, its arguments, its environment with
/// the runtime's placeholders filled by `values`, as the runtime's
/// environment fills them), asked `tools/list`: the tools it offers, by
/// server. Unix only: the python over the runtime's code is homed in
/// temporary folders by `test_runtime_python`, a Unix test helper (the
/// config half of the test below runs everywhere).
#[cfg(unix)]
fn launched_tools(config: &str, values: &[(&str, String)]) -> Vec<(String, Vec<String>)> {
    use std::io::{Read as _, Write as _};
    let parsed: serde_yaml::Value = serde_yaml::from_str(config).unwrap();
    let homes = crate::code::test_runtime_python::homes();
    let mut out = Vec::new();
    for (name, server) in parsed["mcp_servers"].as_mapping().unwrap() {
        let name = name.as_str().unwrap().to_string();
        let command = server["command"].as_str().unwrap();
        let mut launch = homes.python(command);
        for arg in server["args"].as_sequence().into_iter().flatten() {
            launch.arg(arg.as_str().unwrap());
        }
        for (key, value) in server["env"].as_mapping().into_iter().flatten() {
            let mut value = value.as_str().unwrap_or_default().to_string();
            for (name, filled) in values {
                value = value.replace(&format!("${{{name}}}"), filled);
            }
            launch.env(key.as_str().unwrap(), value);
        }
        let mut child = launch
            .current_dir(&homes.home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let requests = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            "\n"
        );
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(requests.as_bytes()).unwrap();
        drop(stdin);
        // Bounded: the test's own child, stopped by its exact handle.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while child.try_wait().unwrap().is_none() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        if child.try_wait().unwrap().is_none() {
            let _ = child.kill();
        }
        let mut text = String::new();
        child
            .stdout
            .take()
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        let _ = child.wait();
        let tools: Vec<String> = text
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .filter(|reply| reply["id"] == 2)
            .flat_map(|reply| {
                reply["result"]["tools"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
            })
            .filter_map(|tool| tool["name"].as_str().map(str::to_string))
            .collect();
        assert!(
            text.lines()
                .any(|line| line.contains("\"id\":2") || line.contains("\"id\": 2")),
            "{name} did not answer tools/list: {text}"
        );
        out.push((name, tools));
    }
    out
}

/// Lot C8.4, second pass, M1: the runtime of a chat born of a meeting is
/// offered no notes' server. Its config is the one `start` writes
/// (`offered_servers`, `reads_the_person`, `render_config`), and every
/// server in it is launched for real and asked its tools: none of the
/// notes'. An ordinary chat keeps its notes' server.
#[test]
fn a_meeting_chats_runtime_is_offered_no_notes_server() {
    assert!(!reads_the_person(true));
    assert!(reads_the_person(false));
    let dir = tempfile::tempdir().unwrap();
    let scripts = dir.path().join(SCRIPTS_DIR);
    let python = "python3";
    let code = crate::code::structure::mcp::write_script(&scripts)
        .map(|script| crate::code::structure::mcp::entry(python, &script))
        .unwrap();
    let checks = crate::code::checks::mcp::install(&scripts)
        .map(|script| crate::code::checks::mcp::entry(python, &script))
        .unwrap();
    // The relayed entry an ordinary chat gets (its port and token aside).
    let notes = format!(
        "  {}:\n    enabled: true\n    command: \"python3\"\n    args:\n      - \"relay.py\"\n",
        crate::hermes_bridge::JUNE_CONTEXT_MCP_SERVER_NAME
    );
    for meeting in [true, false] {
        let relayed = reads_the_person(meeting).then_some(notes.as_str());
        let config = render_config(
            Path::new("/d/hermes-code-run_m1"),
            "kimi-k2-7-code",
            4321,
            "run-token",
            None,
            &offered_servers(&code, &checks, relayed),
            false,
            false,
            false,
        );
        let parsed: serde_yaml::Value = serde_yaml::from_str(&config).unwrap();
        let servers = parsed["mcp_servers"].as_mapping().unwrap();
        assert_eq!(
            servers.contains_key(crate::hermes_bridge::JUNE_CONTEXT_MCP_SERVER_NAME),
            !meeting,
            "meeting: {meeting}"
        );
        if !meeting {
            continue;
        }
        #[cfg(unix)]
        {
            // Third pass, b5: the servers are launched with what a runtime gives
            // them (the app's own code service, a ticket for the folder, the
            // working folder), so each lists its tools: an empty list fails.
            let service = crate::code::service::ensure_started()
                .expect("the code service did not start, so no server lists a tool");
            let project = tempfile::tempdir().unwrap();
            let root = project.path().canonicalize().unwrap();
            let values = [
                (crate::code::structure::URL_ENV, service.tools_url()),
                (
                    crate::code::structure::TICKET_ENV,
                    crate::code::structure::issue_ticket(&root),
                ),
                (
                    crate::code::toolchain::FOLDER_ENV,
                    root.to_string_lossy().into_owned(),
                ),
            ];
            let launched = launched_tools(&config, &values);
            let names: Vec<&str> = launched.iter().map(|(name, _)| name.as_str()).collect();
            assert_eq!(
                names,
                [
                    crate::code::structure::mcp::SERVER_NAME,
                    crate::code::checks::mcp::SERVER
                ],
                "{launched:?}"
            );
            for (server, tools) in &launched {
                assert!(!tools.is_empty(), "{server} listed no tool: {launched:?}");
            }
            // The wiki's question is offered only where the app answers it
            // (the claim says so: lot C8.3), which a test process does not.
            let offered: Vec<&str> = crate::code::structure::mcp::TOOLS
                .iter()
                .copied()
                .filter(|tool| *tool != "code_wiki_ask" || crate::code::wiki::installed().is_some())
                .collect();
            assert_eq!(launched[0].1, offered);
            assert!(
                launched[1].1.iter().any(|tool| tool == "run_checks"),
                "{launched:?}"
            );
            for (server, tools) in &launched {
                for tool in tools {
                    assert!(
                        !NOTES_TOOLS.contains(&tool.as_str()),
                        "{server} offers {tool} to a meeting's run"
                    );
                }
            }
        }
    }
}

/// Lot C8.4, second pass, M1: where a chat would go to the runtime of its
/// mode (which reads the notes), a chat born of a meeting is refused; every
/// other route, and every other chat, is left as it is.
#[test]
fn a_meeting_chat_never_goes_to_the_runtime_of_its_mode() {
    let own = Route::Own {
        run_id: "run_1".into(),
        folder: PathBuf::from("/work"),
    };
    assert_eq!(
        meeting_route(Route::ModeRuntime, true),
        Route::Refuse(REFUSED_MEETING_SHARED)
    );
    assert_eq!(meeting_route(Route::ModeRuntime, false), Route::ModeRuntime);
    assert_eq!(meeting_route(own.clone(), true), own);
    assert_eq!(
        meeting_route(Route::Refuse(REFUSED_STOPPING), true),
        Route::Refuse(REFUSED_STOPPING)
    );
    assert_eq!(
        refusal(REFUSED_MEETING_SHARED).code,
        "code_meeting_shared_runtime"
    );
    // Only macOS's jail gives a runtime of its own (B6: Linux and Windows
    // are refused alike).
    if !cfg!(target_os = "macos") {
        assert!(!possible());
    }
}
