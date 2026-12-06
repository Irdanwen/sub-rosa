use super::*;

/// One POST of `body` to a proxy with `token`: the status.
fn post(port: u16, token: &str, body: &str) -> u16 {
    use std::io::{Read as _, Write as _};
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(20)))
        .unwrap();
    write!(
            stream,
            "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    let mut answer = String::new();
    let _ = stream.read_to_string(&mut answer);
    answer
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or(0)
}

/// An external engine's gate (lot C4.4): its tools and its model,
/// exactly; anything else is refused before anything is sent.
#[test]
fn the_engine_gate_judges_tools_and_model_exactly() {
    let gate = EngineGate::new(
        vec!["bash".into(), "read".into()],
        vec!["kimi-k2-7-code".into()],
    );
    let tool = |name: &str| serde_json::json!({"type": "function", "function": {"name": name}});
    let body = |model: &str, tools: Vec<serde_json::Value>| {
        serde_json::json!({"model": model, "messages": [], "tools": tools}).to_string()
    };
    assert!(gate
        .judge(body("kimi-k2-7-code", vec![tool("bash"), tool("read")]).as_bytes())
        .is_ok());
    assert!(gate
        .judge(br#"{"model":"kimi-k2-7-code","messages":[]}"#)
        .is_ok());
    for refused in [
        body("kimi-k2-7-code", vec![tool("bash"), tool("webfetch")]),
        body("kimi-k2-7-code", vec![tool("Bash")]),
        body("kimi-k2-7-code", vec![tool("bash ")]),
        body(
            "kimi-k2-7-code",
            vec![serde_json::json!({"type": "function", "function": {}})],
        ),
        body(
            "kimi-k2-7-code",
            vec![serde_json::json!({"type": "web_search", "function": {"name": "bash"}})],
        ),
        body("other-model", vec![tool("bash")]),
        body("Kimi-K2-7-Code", vec![]),
        r#"{"messages":[]}"#.to_string(),
        r#"{"model":"kimi-k2-7-code","tools":{}}"#.to_string(),
        "not json".to_string(),
    ] {
        assert!(gate.judge(refused.as_bytes()).is_err(), "{refused}");
    }
    assert_eq!(gate.refused(), 0);
}

/// The first refusal closes the proxy for good and wakes the run; a
/// request the lists would allow is refused after it, nothing sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_request_closes_the_proxy_and_halts_the_run() {
    let gate = EngineGate::new(vec!["bash".into()], vec!["m".into()]);
    let proxy = start_gated_completion_proxy(None, "m".into(), None, None, Some(gate.clone()))
        .await
        .unwrap();
    let (port, token) = (proxy.port, proxy.token.clone());
    let offlist = r#"{"model":"m","messages":[{"role":"user","content":"hi"}],"tools":[{"type":"function","function":{"name":"webfetch","parameters":{}}}]}"#;
    let status = tokio::task::spawn_blocking({
        let token = token.clone();
        move || post(port, &token, offlist)
    })
    .await
    .unwrap();
    assert_eq!(status, 403);
    assert_eq!(gate.refused(), 1);
    tokio::time::timeout(std::time::Duration::from_secs(2), gate.halted())
        .await
        .expect("the run is woken");
    let fine = r#"{"model":"m","messages":[{"role":"user","content":"hi"}],"tools":[{"type":"function","function":{"name":"bash","parameters":{}}}]}"#;
    let status = tokio::task::spawn_blocking(move || post(port, &token, fine))
        .await
        .unwrap();
    assert_eq!(status, 403);
    assert_eq!(gate.refused(), 2);
}

/// A run not offered the checks gives the checks server no working
/// folder, so the server lists no tool.
#[test]
fn a_run_not_offered_the_checks_hides_the_folder_from_their_server() {
    let folder = crate::code::toolchain::FOLDER_ENV;
    let value = |cmd: &Command| {
        cmd.get_envs()
            .find(|(key, _)| *key == folder)
            .map(|(_, value)| value.is_some())
    };
    let mut offered = Command::new("/usr/bin/true");
    offered.env(folder, "/work");
    offer_checks(&mut offered, true);
    assert_eq!(value(&offered), Some(true));
    let mut denied = Command::new("/usr/bin/true");
    denied.env(folder, "/work");
    offer_checks(&mut denied, false);
    assert_eq!(value(&denied), Some(false));
}

#[test]
fn the_code_config_keeps_the_app_config_and_narrows_the_toolsets() {
    let checks = crate::code::checks::mcp::entry(
        "/runtime/venv/bin/python3",
        Path::new("/data/code-cli/mcp/subrosa_checks_mcp.py"),
    );
    let entry = crate::code::structure::mcp::entry(
        "/venv/bin/python3",
        Path::new("/data/code-cli/mcp/subrosa_code_mcp.py"),
    );
    let config = render_code_config(
        "kimi-k2-7-code",
        None,
        4321,
        "tok",
        &entry,
        &checks,
        false,
        false,
    );
    let parsed: serde_yaml::Value = serde_yaml::from_str(&config).unwrap();
    assert_eq!(parsed["model"]["default"], "kimi-k2-7-code");
    assert_eq!(parsed["model"]["base_url"], "http://127.0.0.1:4321/v1");
    assert_eq!(parsed["agent"]["coding_context"], "focus");
    assert_eq!(parsed["agent"]["max_turns"], 200);
    let disabled = parsed["agent"]["disabled_toolsets"].as_sequence().unwrap();
    assert!(disabled.iter().any(|t| t == "clarify"));
    assert!(disabled.iter().any(|t| t == "delegation"));
    assert!(disabled.iter().any(|t| t == "browser"));
    assert_eq!(parsed["approvals"]["mode"], "manual");
    assert_eq!(parsed["display"]["busy_input_mode"], "queue");
    let plugins = parsed["plugins"]["enabled"].as_sequence().unwrap();
    assert!(plugins.iter().any(|p| p == "subrosa_guard"));
    // The code timeline's plugin, and the runtime's own checkpoints
    // held off so the timeline is the one record (ADR-0124).
    assert!(plugins.iter().any(|p| p == "subrosa_code"));
    assert_eq!(parsed["checkpoints"]["enabled"], false);
    // No MCP server of the app (they read the app's database): only the
    // code tools' (lot C1.5) and the checks server, which passes the
    // toolchain environment through.
    let servers = parsed["mcp_servers"].as_mapping().unwrap();
    assert_eq!(servers.len(), 2);
    assert_eq!(
        parsed["mcp_servers"]["subrosa_code"]["command"],
        "/venv/bin/python3"
    );
    let checks = &parsed["mcp_servers"]["subrosa_checks"];
    assert_eq!(checks["command"], "/runtime/venv/bin/python3");
    assert_eq!(
        checks["args"][0],
        "/data/code-cli/mcp/subrosa_checks_mcp.py"
    );
    assert_eq!(checks["env"]["CARGO_TARGET_DIR"], "${CARGO_TARGET_DIR}");
    assert_eq!(checks["env"]["npm_config_cache"], "${npm_config_cache}");
    assert!(!config.contains("june_context"));
}

/// Pass 7 of C8.1: under the jail, `execute_code` (whose sandbox binds
/// its socket in `/tmp`, closed by the jail) is withdrawn from the
/// run's toolsets; without the jail it stays.
#[test]
fn under_the_jail_execute_code_is_withdrawn() {
    let toolsets = |jailed: bool| -> Vec<String> {
        let checks = crate::code::checks::mcp::entry(
            "/runtime/venv/bin/python3",
            Path::new("/data/code-cli/mcp/subrosa_checks_mcp.py"),
        );
        let entry = crate::code::structure::mcp::entry(
            "/venv/bin/python3",
            Path::new("/data/code-cli/mcp/subrosa_code_mcp.py"),
        );
        let config = render_code_config(
            "kimi-k2-7-code",
            None,
            1,
            "t",
            &entry,
            &checks,
            false,
            jailed,
        );
        let parsed: serde_yaml::Value = serde_yaml::from_str(&config).unwrap();
        parsed["agent"]["disabled_toolsets"]
            .as_sequence()
            .unwrap()
            .iter()
            .map(|t| t.as_str().unwrap().to_string())
            .collect()
    };
    assert!(toolsets(true).iter().any(|t| t == "code_execution"));
    assert!(toolsets(true).iter().any(|t| t == "x_search"));
    assert!(!toolsets(false).iter().any(|t| t == "code_execution"));
    assert!(NO_EXECUTE_CODE_HINT.contains("execute_code"));
    assert!(NO_EXECUTE_CODE_HINT.contains("terminal"));
}

#[test]
fn the_code_soul_says_sub_rosa_and_mentions_the_jail_only_when_on() {
    let jailed = render_code_soul(true, "kimi-k2-7-code", false, None);
    assert!(jailed.starts_with("You are Sub Rosa"));
    assert!(jailed.contains("code run started from the command line"));
    assert!(jailed.contains("Seatbelt"));
    assert!(!render_code_soul(false, "kimi-k2-7-code", false, None).contains("Seatbelt"));
}

/// A folder not trusted: the CLI's run is told so, before the stop rule,
/// with the way the CLI trusts a folder (third audit, C3).
#[test]
fn the_code_soul_carries_the_note_on_a_folder_not_trusted() {
    let note = cli_note(&[]);
    assert!(note.contains("git is not available in it"));
    assert!(note.contains("--trust-folder"));
    assert!(!note.contains("Code mode bar"));
    let soul = render_code_soul(true, "kimi-k2-7-code", false, Some(&note));
    let at = soul.find("Instruction files not approved").unwrap();
    assert!(at < soul.find("## When you are done").unwrap());
    assert!(!render_code_soul(true, "kimi-k2-7-code", false, None)
        .contains("Instruction files not approved"));
}

#[test]
fn the_code_soul_carries_the_model_familys_notes_and_ends_on_the_stop_rule() {
    let kimi = render_code_soul(true, "kimi-k2-7-code", false, None);
    assert!(kimi.contains(crate::code::prompts::CODE_PROMPT_VERSION));
    assert!(kimi.contains("family kimi, edits replace"));
    let done = kimi.find("## When you are done").unwrap();
    assert!(kimi.find("Seatbelt").unwrap() < done);
    // Not a chat: no review panel, and none of the app's long-task note.
    assert!(!kimi.contains("Code mode is on"));
    assert!(!kimi.contains("notify_on_complete"));
    let gpt = render_code_soul(true, "openai-gpt-55", false, None);
    assert!(gpt.contains("family gpt, edits v4a"));
    assert!(gpt.contains("*** Begin Patch"));
    let plan = render_code_soul(true, "kimi-k2-7-code", true, None);
    assert!(plan.contains("This is a plan run"));
    assert!(!plan.contains("## Editing files"));
}

#[test]
fn a_plan_run_is_told_its_folder_is_read_only() {
    let dir = Path::new("/work/repo");
    let plan = environment_hint(true, false, dir).unwrap();
    assert!(plan.contains("/work/repo"));
    assert!(plan.contains("read-only"));
    let build = environment_hint(true, true, dir).unwrap();
    assert!(build.contains("allows writes inside it"));
}

#[test]
fn a_runtime_is_current_only_with_the_pinned_commit_and_patches() {
    let dir = tempfile::tempdir().unwrap();
    assert!(!runtime_current(dir.path()));
    std::fs::write(
        dir.path().join("runtime.json"),
        format!(
            r#"{{"commit":"{}","patches":"{}"}}"#,
            super::super::HERMES_AGENT_INSTALL_COMMIT,
            super::super::HERMES_MANAGED_PATCHES
        ),
    )
    .unwrap();
    assert!(runtime_current(dir.path()));
    std::fs::write(
        dir.path().join("runtime.json"),
        r#"{"commit":"0000","patches":"cron-shadow"}"#,
    )
    .unwrap();
    assert!(!runtime_current(dir.path()));
}

#[test]
fn a_missing_runtime_says_how_to_get_one() {
    let dir = tempfile::tempdir().unwrap();
    if std::env::var_os(super::super::JUNE_HERMES_COMMAND_ENV).is_some() {
        return;
    }
    let error = runtime_command(dir.path()).unwrap_err();
    assert_eq!(error.code, "hermes_runtime_missing");
    assert!(error.message.contains("Open Sub Rosa once"));
}

#[cfg(target_os = "macos")]
#[test]
fn the_cli_profile_grants_the_folder_only_to_a_build_run_and_never_the_apps_runtime() {
    let data = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let home = code_hermes_home(data.path());
    let runtime = data.path().join("hermes-runtime");
    std::fs::create_dir_all(&runtime).unwrap();
    let work_dir = work.path().canonicalize().unwrap();
    for write_grant in [true, false] {
        let options = HeadlessOptions {
            data_dir: data.path(),
            working_dir: &work_dir,
            write_grant,
            model: "m",
            proxy_port: 1,
            proxy_token: "t",
            offer_checks: true,
            trust_folder: false,
            egress: None,
            lock_checks: false,
            context_length: None,
            supervised: false,
            acp: None,
            team: false,
            runtime: None,
        };
        let path = write_sandbox_profile_for_cli(&options, &home, 4242).unwrap();
        assert!(
            !path.starts_with(&home),
            "the profile must sit outside the jail"
        );
        let profile = std::fs::read_to_string(path).unwrap();
        // The whole data folder is closed (the app's venv and homes, the
        // timeline's stores), after every grant: ADR-0140's closure.
        let data = data.path().canonicalize().unwrap();
        let closure = profile
            .find(";; The runtime's home and installation: closed as a whole")
            .expect("the closure");
        assert!(profile[closure..].contains(&format!("  (subpath \"{}\")\n", data.display())));
        assert!(profile[closure..].contains(&format!(
            "  (subpath \"{}\")\n",
            data.join("hermes-runtime").display()
        )));
        // Its own temp folder, never the app's jail's (D7).
        // One per run (lot C8.1, pass 5), never the shared `sr-jcli`.
        assert!(
            profile.contains(&format!(
                "/{}\")",
                crate::hermes_bridge::sandbox_profile::cli_jail_tmp_name()
            )),
            "the CLI's jail has no temp folder of its own"
        );
        assert!(
            !profile.contains("/sr-jcli\")"),
            "a temp folder shared between runs"
        );
        assert!(
            !profile.contains("/sr-jail\")"),
            "the CLI's jail shares the app's temp folder"
        );
        // It listens on its own dashboard's port only.
        assert!(profile.contains("(allow network-bind (local ip \"localhost:4242\"))"));
        let denied = profile.contains(&format!(
            "(deny file-write* (subpath \"{}\"))",
            work_dir.display()
        ));
        assert_eq!(denied, !write_grant);
    }
}

/// The write jail, run for real: a plan run cannot write its folder even
/// when the folder sits under `$TMPDIR` (a write root of the base
/// profile), a build run can, and neither can write the app's venv.
#[cfg(target_os = "macos")]
#[test]
fn a_plan_run_really_cannot_write_its_folder_even_under_the_temp_dir() {
    if !Path::new(super::super::SANDBOX_EXEC_PATH).exists() {
        eprintln!("sandbox-exec is not available; skipped");
        return;
    }
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    let data = tempfile::tempdir().unwrap();
    // tempdir() is under $TMPDIR, the case the audit found writable.
    let work = tempfile::tempdir().unwrap();
    let work_dir = work.path().canonicalize().unwrap();
    let hermes_home = code_hermes_home(data.path());
    std::fs::create_dir_all(&hermes_home).unwrap();
    let runtime = data.path().join("hermes-runtime");
    std::fs::create_dir_all(&runtime).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let jail_tmp = temp.path().canonicalize().unwrap().join("sr-jail");
    std::fs::create_dir_all(&jail_tmp).unwrap();
    let try_write = |write_grant: bool, target: &Path| -> bool {
        let profile = cli_sandbox_profile(
            &CliJail {
                home: &home,
                data_dir: data.path(),
                hermes_home: &hermes_home,
                working_dir: &work_dir,
                write_grant,
                jail_tmp: &jail_tmp,
                runtime_root: None,
            },
            &[],
            &[],
        );
        let profile_path = data.path().join(format!("p-{write_grant}.sb"));
        std::fs::write(&profile_path, profile).unwrap();
        let _ = std::fs::remove_file(target);
        let status = std::process::Command::new(super::super::SANDBOX_EXEC_PATH)
            .arg("-f")
            .arg(&profile_path)
            .arg("/bin/sh")
            .arg("-c")
            .arg(format!("echo x > '{}'", target.display()))
            .stderr(Stdio::null())
            .status()
            .unwrap();
        status.success() && target.exists()
    };
    let in_folder = work_dir.join("f");
    assert!(!try_write(false, &in_folder), "plan run wrote its folder");
    assert!(
        try_write(true, &in_folder),
        "build run could not write its folder"
    );
    let in_runtime = runtime.canonicalize().unwrap().join("injected.py");
    assert!(
        !try_write(true, &in_runtime),
        "a code run wrote the app's venv"
    );
    // The run's own scratch stays writable in plan mode: its workspace
    // and its temp folder, never what configures the runtime.
    let scratch = hermes_home.canonicalize().unwrap().join("workspace");
    std::fs::create_dir_all(&scratch).unwrap();
    assert!(
        try_write(false, &scratch.join("scratch")),
        "plan run could not write its workspace"
    );
    assert!(
        try_write(false, &jail_tmp.join("scratch")),
        "plan run could not write its temp folder"
    );
    for name in ["config.yaml", "SOUL.md", ".env", "subrosa-guard.json"] {
        let target = hermes_home.canonicalize().unwrap().join(name);
        assert!(!try_write(true, &target), "a code run wrote {name}");
    }
    // The timeline's stores and git's views, even under $TMPDIR, never.
    for name in ["code-timeline", "code-git-views"] {
        let dir = data.path().canonicalize().unwrap().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(
            !try_write(true, &dir.join("config")),
            "a code run wrote {name}"
        );
    }
}

/// A data folder under a write root of the jail (`/tmp`, `$TMPDIR`) is
/// refused by the CLI; one elsewhere is not.
#[cfg(target_os = "macos")]
#[test]
fn a_data_folder_under_a_jail_root_is_named() {
    let under = tempfile::tempdir().unwrap();
    assert!(data_dir_jail_root(under.path()).is_some());
    // Not made yet, and named through the `/tmp` link: still under the
    // jail's `/private/tmp`.
    assert!(data_dir_jail_root(Path::new("/tmp/subrosa-not-made-yet/data")).is_some());
    let not_made = under.path().join("not").join("made");
    assert!(data_dir_jail_root(&not_made).is_some());
    let elsewhere = tempfile::Builder::new()
        .prefix("data-")
        .tempdir_in(env!("CARGO_MANIFEST_DIR"))
        .unwrap();
    assert_eq!(data_dir_jail_root(elsewhere.path()), None);
}

#[test]
fn a_path_is_resolved_as_far_as_it_exists() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    assert_eq!(
        resolve_as_far_as_it_exists(&dir.path().join("a/b")),
        Some(base.join("a/b"))
    );
    assert_eq!(
        resolve_as_far_as_it_exists(Path::new("relative-data")),
        Some(
            std::env::current_dir()
                .unwrap()
                .canonicalize()
                .unwrap()
                .join("relative-data")
        )
    );
    // A `..` over a folder that is not there means nothing to check on
    // Unix. Windows reads `gone/..` lexically before it looks (measured on
    // the PC), so the name is `x` beside it.
    assert_eq!(
        resolve_as_far_as_it_exists(&dir.path().join("gone/../x")),
        cfg!(windows).then(|| base.join("x"))
    );
}

/// The working folder is the agent's to write: a data folder in it, or
/// equal to it, is refused, made yet or not, named relatively or not.
#[test]
fn a_data_folder_in_the_working_folder_is_refused() {
    let outside = tempfile::Builder::new()
        .prefix("data-")
        .tempdir_in(env!("CARGO_MANIFEST_DIR"))
        .unwrap();
    let working = outside.path().join("work");
    std::fs::create_dir_all(&working).unwrap();
    for data in [
        working.clone(),
        working.join("data"),
        working.join("not/made/yet"),
        working.join("./data"),
    ] {
        assert!(
            checked_data_dir(&data, Some(&working)).is_err(),
            "{} was accepted",
            data.display()
        );
    }
    let beside = outside.path().join("data");
    // The data folder is named plainly (no `\\?\` under Windows): git is
    // given paths under it as `GIT_DIR`, and refuses a verbatim one.
    let checked = checked_data_dir(&beside, Some(&working)).unwrap();
    assert_eq!(
        checked,
        crate::code::repo_git::canonical(outside.path())
            .unwrap()
            .join("data")
    );
    assert!(!checked.to_string_lossy().starts_with(r"\\?\"));
    let dotted = checked_data_dir(&outside.path().join("gone/../x"), Some(&working));
    if cfg!(windows) {
        // Windows reads `gone/..` lexically before it looks (measured on the
        // PC: the folder that is not there is not a hole in the path), so the
        // name is `x` beside `work`, and it is taken as written.
        assert_eq!(
            dotted.unwrap(),
            crate::code::repo_git::canonical(outside.path())
                .unwrap()
                .join("x")
        );
    } else {
        assert!(dotted.is_err());
    }
}

#[test]
fn a_read_only_run_is_never_started_without_the_jail() {
    assert!(require_jail_for_read_only(true, false).is_ok());
    assert!(require_jail_for_read_only(true, true).is_ok());
    assert!(require_jail_for_read_only(false, true).is_ok());
    let refused = require_jail_for_read_only(false, false).unwrap_err();
    assert_eq!(refused.code, "hermes_bridge_sandbox_required");
}

/// L248: a code runtime whose command carries no coordinates does not
/// start, and says why; one prepared by the code service does.
#[test]
fn a_code_runtime_without_coordinates_is_not_started() {
    let home = tempfile::tempdir().unwrap();
    let mut unknown = Command::new("hermes");
    unknown.arg("not-a-runtime-command");
    crate::code::service::apply_env(&mut unknown, home.path());
    let refused = followed_spawn(&unknown).unwrap_err();
    assert_eq!(refused.code, "code_rules_not_armed");
    assert!(
        refused.message.contains("code rules"),
        "{}",
        refused.message
    );
    let mut runtime = Command::new("hermes");
    runtime.arg("acp");
    crate::code::service::apply_env(&mut runtime, home.path());
    assert!(followed_spawn(&runtime).is_ok());
}

/// L307: a jailed runtime that ends copies what its run kept in files out of
/// the run's folder BEFORE the folder is removed with the run; one that was
/// not jailed copies nothing. A stand-in child (`sleep`) is the runtime.
#[cfg(unix)]
#[test]
fn a_jailed_runtime_that_ends_copies_its_kept_outputs_before_its_folder_goes() {
    let runtime_over = |sandboxed: bool, data_dir: &Path| {
        let child = Command::new("sleep").arg("60").spawn().unwrap();
        HeadlessRuntime {
            child: Some(child),
            pipes: None,
            port: 0,
            token: String::new(),
            sandboxed,
            mark: None,
            spawn: String::new(),
            data_dir: data_dir.to_path_buf(),
            team: false,
        }
    };
    let name = crate::hermes_bridge::sandbox_profile::cli_jail_tmp_name();
    let tmp = crate::hermes_bridge::sandbox_profile::runs_root_real().join(&name);
    let results = tmp.join(crate::code::guard::output::RESULTS_DIR);
    for sandboxed in [false, true] {
        std::fs::create_dir_all(&results).unwrap();
        std::fs::write(results.join("call_1.txt"), b"the whole output\n").unwrap();
        let data = tempfile::tempdir().unwrap();
        let mut runtime = runtime_over(sandboxed, data.path());
        runtime.shutdown();
        let copy = data
            .path()
            .join(CODE_CLI_DIR)
            .join(crate::code::guard::output_keep::KEPT_DIR)
            .join(&name)
            .join("call_1.txt");
        if sandboxed {
            assert_eq!(std::fs::read(&copy).unwrap(), b"the whole output\n");
            assert!(!tmp.exists(), "the run's folder goes with the run");
        } else {
            // Not jailed: no folder of the run to copy from or to remove.
            assert!(!copy.exists());
            crate::hermes_bridge::sandbox_profile::remove_run_folders(&name);
        }
    }
}

/// A team's runtime the guard cannot know does not start (lot C7.6, pass 3):
/// the refusal is the function's own, so it is a test and not a reading.
#[test]
fn a_teams_command_is_marked_and_one_the_service_did_not_prepare_is_refused() {
    let mut plain = std::process::Command::new("/bin/true");
    assert_eq!(team_mark(false, &mut plain).unwrap(), None);
    assert!(plain
        .get_envs()
        .all(|(name, _)| name != crate::code::team::guard::TEAM_ENV));
    let refused = team_mark(true, &mut plain).unwrap_err();
    assert_eq!(refused.code, "code_team_guard_unbound");
    let mut prepared = std::process::Command::new("/bin/true");
    prepared.env(crate::code::service::SPAWN_ENV, "spawn-tm1");
    assert_eq!(
        team_mark(true, &mut prepared).unwrap().as_deref(),
        Some("spawn-tm1")
    );
}

/// A backend that answers every completion with the same metered reply, and
/// counts what it was sent.
async fn metered_backend(sent: Arc<std::sync::atomic::AtomicU64>) -> u16 {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let sent = sent.clone();
            tokio::spawn(async move {
                let mut seen = Vec::new();
                let mut chunk = [0_u8; 4096];
                loop {
                    let Ok(read) = stream.read(&mut chunk).await else {
                        return;
                    };
                    if read == 0 {
                        return;
                    }
                    seen.extend_from_slice(&chunk[..read]);
                    let text = String::from_utf8_lossy(&seen).to_string();
                    let Some((head, body)) = text.split_once("\r\n\r\n") else {
                        continue;
                    };
                    let wanted: usize = head
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse().unwrap_or(0))
                        })
                        .unwrap_or(0);
                    if body.len() < wanted {
                        continue;
                    }
                    break;
                }
                sent.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let reply = r#"{"choices":[{"message":{"role":"assistant","content":"hi"}}]}"#;
                let answer = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nx-june-prompt-tokens: 10\r\nx-june-completion-tokens: 5\r\nx-june-cost-usdc-micro: 2500\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                    reply.len()
                );
                let _ = stream.write_all(answer.as_bytes()).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    port
}

/// A run in the app counts what ITS proxy forwarded, and nothing else (lot
/// C7.6, pass 3, D3): another completion of the app, metered while the run
/// works, is in the process's ledger and not in the run's, so the run's cost
/// is still known.
#[tokio::test]
async fn a_runs_proxy_counts_its_own_completions_apart_from_the_rest_of_the_app() {
    use crate::carpe_diem::cache_stats::{self, TurnUsage};
    use crate::code::cli::budget::BudgetMeter;
    let sent = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let backend = metered_backend(sent.clone()).await;
    let session = crate::carpe_diem::local_session::LocalSession {
        api_url: format!("http://127.0.0.1:{backend}"),
        bearer_token: crate::redacted::Redacted::new("run-token".into()),
        user_id: "local".into(),
    };
    let ledger = cache_stats::new_run_ledger();
    let proxy = start_backed_completion_proxy(
        "m".into(),
        None,
        None,
        None,
        Some(session),
        Some(ledger.clone()),
    )
    .await
    .unwrap();
    let meter = BudgetMeter::new(1.0, 0.0, cache_stats::CacheStats::default());
    let (port, token) = (proxy.port, proxy.token.clone());
    // The proxy fails closed when it cannot read the marks of the secret
    // sessions: their folder is the test's own, as the app's data folder is
    // in the app (without it the NUC refused with a 403).
    let marks = tempfile::tempdir().unwrap();
    crate::code::rules::secret_sessions::use_dir(marks.path());
    // And no mark left by a test that ran before: a marked conversation is held back (403).
    crate::code::rules::secret_sessions::forget_all();
    let body = format!(
        r#"{{"model":"c76-run-model","messages":[{{"role":"user","content":"proof {}"}}]}}"#,
        uuid::Uuid::new_v4()
    );
    // The app meters a chat's completion of its own, outside the run.
    cache_stats::record(TurnUsage {
        prompt_tokens: 100,
        completion_tokens: 50,
        cost_usdc_micro: 90_000,
        cost_reported: true,
        ..Default::default()
    });
    let status = tokio::task::spawn_blocking({
        let token = token.clone();
        move || post(port, &token, &body)
    })
    .await
    .unwrap();
    assert_eq!(status, 200);
    cache_stats::record(TurnUsage {
        prompt_tokens: 7,
        completion_tokens: 7,
        cost_usdc_micro: 70_000,
        cost_reported: true,
        ..Default::default()
    });
    assert_eq!(sent.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(
        proxy.completions.load(std::sync::atomic::Ordering::SeqCst),
        1
    );
    let own = cache_stats::run_snapshot(&ledger);
    assert_eq!(own.turns, 1, "only the run's own completion: {own:?}");
    assert_eq!(own.cost_usdc_micro, 2_500);
    assert!((meter.spent_usd(own) - 0.0025).abs() < 1e-9);
    assert!(
        !meter.cost_unknown(own, Some(1)),
        "the run's cost is known although the app metered others"
    );
    // The process's ledger saw all three, which is what made the cost
    // unknown before the run had a ledger of its own.
    let all = cache_stats::snapshot();
    assert!(all.turns >= 3 && all.cost_usdc_micro >= 162_500, "{all:?}");
    drop(proxy);
}

/// `JUNE_HERMES_COMMAND` reaches the app in a debug build only (ADR-0006,
/// addendum 2026-12-06): a release ignores it, the command line keeps it.
#[test]
fn the_app_honours_the_runtime_override_in_a_debug_build_only() {
    let named = Some("/opt/runtime/bin/hermes".to_string());
    assert_eq!(honoured_by_the_app(named.clone(), true), named);
    assert_eq!(honoured_by_the_app(named, false), None);
    assert_eq!(honoured_by_the_app(None, true), None);
}

/// The other half, read from the source since no test builds a release:
/// the one read of `JUNE_HERMES_COMMAND` in the whole crate is the command
/// line's, and every path of the app goes through `app_runtime_override`,
/// which lets the build decide.
#[test]
fn the_runtime_override_is_read_once_and_the_app_lets_the_build_decide() {
    let squeeze = |text: &str| text.split_whitespace().collect::<String>();
    fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("source folder").flatten() {
            let path = entry.path();
            if path.is_dir() {
                if path.file_name().is_some_and(|name| name != "tests") {
                    rust_files(&path, out);
                }
            } else if path.extension().is_some_and(|ext| ext == "rs")
                && !path.to_string_lossy().ends_with("tests.rs")
            {
                out.push(path);
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&root, &mut files);
    assert!(files.len() > 100, "{} files", files.len());
    let mut reads = Vec::new();
    for file in &files {
        let source = squeeze(&std::fs::read_to_string(file).expect("source"));
        let production = source.split("#[cfg(test)]modtests{").next().unwrap_or("");
        for (at, _) in production.match_indices("JUNE_HERMES_COMMAND") {
            let before = &production[..at];
            let statement = &before[before.rfind([';', '{', '}']).map_or(0, |p| p + 1)..];
            if statement.contains("var(") || statement.contains("var_os(") {
                reads.push(file.strip_prefix(&root).unwrap_or(file).to_path_buf());
            }
        }
    }
    assert_eq!(
        reads,
        [Path::new("hermes_bridge").join("headless.rs")],
        "one read of JUNE_HERMES_COMMAND"
    );
    let headless = squeeze(include_str!("../headless.rs"));
    for expected in [
        // The read: the command line's.
        "fncli_runtime_override()->Option<String>{std::env::var(super::JUNE_HERMES_COMMAND_ENV).ok()}",
        // The app's: the build decides.
        "fnapp_runtime_override()->Option<String>{honoured_by_the_app(cli_runtime_override(),cfg!(debug_assertions))}",
        // What the app launches and what the learned rules ask.
        "letcommand=app_runtime_override();letresources=app.path().resource_dir().ok();",
        // The app's Code mode update check.
        "write_update_check_of(data_dir,None,app_runtime_override(),hermes_home);",
        // A runtime the app chose never reads the variable.
        ".runtime.is_none().then(cli_runtime_override).flatten(),",
    ] {
        assert_eq!(headless.matches(expected).count(), 1, "{expected}");
    }
    assert_eq!(headless.matches("cfg!(debug_assertions)").count(), 1);
}
