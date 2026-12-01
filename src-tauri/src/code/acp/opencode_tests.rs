//! opencode as an engine (lot C4.4): each closure of `opencode.rs`, on the
//! shapes opencode 1.19.5 was measured to send.

use super::*;
use serde_json::json;

const MODEL: &str = "kimi-k2-7-code";

/// The `configOptions` opencode 1.19.5 answers `session/new` with, under
/// the app's configuration.
fn measured_options(mode: &str, modes: &[&str], model: &str) -> Value {
    json!([
        {"id": "model", "name": "Model", "category": "model", "type": "select",
         "currentValue": model, "options": [{"value": model, "name": "Sub Rosa/x"}]},
        {"id": "mode", "name": "Session Mode", "category": "mode", "type": "select",
         "currentValue": mode,
         "options": modes.iter().map(|m| json!({"value": m, "name": m})).collect::<Vec<_>>()},
    ])
}

#[test]
fn the_configuration_is_the_apps_closed_list() {
    let config = config(MODEL, 4321, "run-token", Limits::from_window(Some(262_144)));
    assert_eq!(config["model"], "subrosa/kimi-k2-7-code");
    assert_eq!(config["small_model"], "subrosa/kimi-k2-7-code");
    assert_eq!(config["default_agent"], "build");
    assert_eq!(config["enabled_providers"], json!(["subrosa"]));
    assert_eq!(config["share"], "disabled");
    assert_eq!(config["autoupdate"], false);
    assert_eq!(config["lsp"], false);
    assert_eq!(config["formatter"], false);
    assert_eq!(config["snapshot"], false);
    assert_eq!(config["mcp"], json!({}));
    assert_eq!(config["plugin"], json!([]));
    assert_eq!(config["instructions"], json!([]));
    for agent in DISABLED_AGENTS {
        assert_eq!(config["agent"][agent]["disable"], true, "{agent}");
    }
    // Every permission denied but the closed list, asked.
    let permission = config["permission"].as_object().unwrap();
    assert_eq!(permission["*"], "deny");
    assert_eq!(permission["doom_loop"], "deny");
    let asked: Vec<&str> = permission
        .iter()
        .filter(|(_, value)| *value == "ask")
        .map(|(key, _)| key.as_str())
        .collect();
    assert_eq!(asked.len(), 4);
    for key in ["bash", "read", "edit", "external_directory"] {
        assert!(asked.contains(&key), "{key}");
    }
    assert!(!permission.values().any(|value| value == "allow"));
    // The provider is the run's proxy, with the run's token.
    let provider = &config["provider"]["subrosa"];
    assert_eq!(provider["npm"], "@ai-sdk/openai-compatible");
    assert_eq!(provider["options"]["baseURL"], "http://127.0.0.1:4321/v1");
    assert_eq!(provider["options"]["apiKey"], "run-token");
    assert_eq!(provider["models"][MODEL]["limit"]["context"], 262_144);
    assert_eq!(provider["models"][MODEL]["limit"]["output"], 32_000);
    assert_eq!(config["provider"].as_object().unwrap().len(), 1);
    assert_eq!(config["experimental"]["continue_loop_on_deny"], true);
}

#[test]
fn the_limits_hold_within_the_window() {
    assert_eq!(
        Limits::from_window(None),
        Limits {
            context: 64_000,
            output: 32_000
        }
    );
    assert_eq!(
        Limits::from_window(Some(0)),
        Limits {
            context: 64_000,
            output: 32_000
        }
    );
    assert_eq!(
        Limits::from_window(Some(16_000)),
        Limits {
            context: 16_000,
            output: 8_000
        }
    );
}

#[test]
fn the_engine_gets_every_switch_its_configuration_and_its_own_folders() {
    let folders = folders_of(Path::new("/data/code-cli/opencode"), "run-1");
    let config = json!({"model": "subrosa/x"});
    let env = engine_env(&config, &folders, "pw");
    let get = |name: &str| {
        env.iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    };
    for (name, value) in TRAFFIC_OFF.iter().chain(CONFIG_OFF) {
        assert_eq!(get(name), Some(*value), "{name}");
        assert!(allowed_variable(name));
    }
    assert_eq!(get(CONFIG_ENV), Some(r#"{"model":"subrosa/x"}"#));
    assert_eq!(get(SERVER_PASSWORD_ENV), Some("pw"));
    assert_eq!(
        arguments(4242),
        ["acp", "--hostname", "127.0.0.1", "--port", "4242"]
    );
    assert_eq!(
        get("HOME"),
        Some("/data/code-cli/opencode/config-runs/run-1/home")
    );
    // The shell its commands run with: the app's, read-only to the jail.
    assert_eq!(
        get("SHELL"),
        Some("/data/code-cli/opencode/config-runs/run-1/shell/zsh")
    );
    assert_eq!(
        get("XDG_CONFIG_HOME"),
        Some("/data/code-cli/opencode/config-runs/run-1")
    );
    assert_eq!(
        get("XDG_DATA_HOME"),
        Some("/data/code-cli/opencode/sessions/opencode/run-1/data")
    );
    assert_eq!(
        get("XDG_CACHE_HOME"),
        Some("/data/code-cli/opencode/sessions/opencode/run-1/cache")
    );
    assert_eq!(
        get("XDG_STATE_HOME"),
        Some("/data/code-cli/opencode/sessions/opencode/run-1/state")
    );
    // Every OPENCODE_* the engine gets is on the closed list.
    for (name, _) in &env {
        assert!(variable_refusal(name).is_none(), "{name}");
    }
    // The names measured in 1.19.5's binary.
    let names: Vec<&str> = TRAFFIC_OFF.iter().map(|(name, _)| *name).collect();
    assert_eq!(
        names,
        [
            "OPENCODE_DISABLE_MODELS_FETCH",
            "OPENCODE_DISABLE_AUTOUPDATE",
            "OPENCODE_DISABLE_DEFAULT_PLUGINS",
            "OPENCODE_PURE",
            "OPENCODE_DISABLE_LSP_DOWNLOAD",
            "OPENCODE_DISABLE_EMBEDDED_WEB_UI",
        ]
    );
    assert!(CONFIG_OFF.contains(&("OPENCODE_DISABLE_PROJECT_CONFIG", "1")));
}

#[test]
fn a_variable_off_the_closed_list_is_refused() {
    for name in [
        "OPENCODE_PERMISSION",
        "OPENCODE_CONFIG",
        "OPENCODE_CONFIG_DIR",
        "OPENCODE_AUTH_CONTENT",
        "OPENCODE_MODELS_URL",
        "OPENCODE_ENABLE_EXA",
        "OPENCODE_DISABLE_PROJECT_CONFIGX",
        "OTEL_EXPORTER_OTLP_ENDPOINT",
    ] {
        assert!(variable_refusal(name).is_some(), "{name}");
    }
    assert!(variable_refusal("HOME").is_none());
    assert!(variable_refusal("OPENCODE_SERVER_PASSWORD").is_none());
    assert!(variable_refusal("OPENCODE_SERVER_USERNAME").is_some());
    assert!(variable_refusal("opencode_permission").is_none());
}

/// A fake binary: the Mach-O magic is all `native` reads.
fn binary(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, [0xcf, 0xfa, 0xed, 0xfe, 0, 0]).unwrap();
}

fn manifest(dir: &Path, name: &str, version: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        dir.join("package.json"),
        json!({"name": name, "version": version}).to_string(),
    )
    .unwrap();
}

#[test]
fn the_engine_is_found_and_its_version_checked() {
    let root = tempfile::tempdir().unwrap();
    let modules = root.path().join("node_modules");
    let platform = modules.join(platform_package());
    let wrapper = modules.join("opencode-ai");
    manifest(&platform, &platform_package(), "1.19.5");
    manifest(&wrapper, PACKAGE, "1.19.5");
    binary(&platform.join("bin/opencode"));
    std::fs::create_dir_all(wrapper.join("bin")).unwrap();
    std::fs::write(wrapper.join("bin/opencode"), "#!/bin/sh\necho no\n").unwrap();
    let real = platform.join("bin/opencode").canonicalize().unwrap();
    // Named as the platform package's folder, as the wrapper package's
    // folder, as the binary, or as the wrapper script: the native binary.
    for named in [
        platform.clone(),
        wrapper.clone(),
        platform.join("bin/opencode"),
        wrapper.join("bin/opencode"),
    ] {
        let found = locate(Some(named.as_os_str()), None).unwrap();
        assert_eq!(found.binary, real, "{}", named.display());
        assert_eq!(found.version.as_deref(), Some("1.19.5"));
    }
    // On PATH, through the wrapper's script.
    let path = std::env::join_paths(["relative", wrapper.join("bin").to_str().unwrap()]).unwrap();
    assert_eq!(locate(None, Some(&path)).unwrap().binary, real);
    // A relative name, a missing one, nothing on PATH.
    assert!(locate(Some(std::ffi::OsStr::new("opencode")), None).is_err());
    assert!(locate(Some(root.path().join("missing").as_os_str()), None).is_err());
    assert!(locate(None, Some(std::ffi::OsStr::new("/nowhere"))).is_err());
    // An older manifest refuses.
    manifest(&platform, &platform_package(), "1.19.4");
    let refused = locate(Some(platform.as_os_str()), None).unwrap_err();
    assert!(refused.contains("older than 1.19.5"), "{refused}");
    // A binary without a manifest: its version is said at its start.
    let alone = root.path().join("alone/opencode");
    binary(&alone);
    assert_eq!(locate(Some(alone.as_os_str()), None).unwrap().version, None);
}

#[test]
fn the_engine_says_who_it_is_at_initialize() {
    let ok = json!({"agentInfo": {"name": "OpenCode", "version": "1.19.5"}});
    assert_eq!(agent_refusal(&ok), None);
    assert_eq!(
        agent_refusal(&json!({"agentInfo": {"name": "OpenCode", "version": "1.20.0-beta.1"}})),
        None
    );
    for refused in [
        json!({"agentInfo": {"name": "OpenCode", "version": "1.19.4"}}),
        json!({"agentInfo": {"name": "OpenCode"}}),
        json!({"agentInfo": {"name": "opencode", "version": "9.0.0"}}),
        json!({}),
    ] {
        assert!(agent_refusal(&refused).is_some(), "{refused}");
    }
}

#[test]
fn the_session_is_in_build_with_the_runs_model_and_nothing_else() {
    let model = "subrosa/kimi-k2-7-code";
    let opened =
        json!({"sessionId": "s", "configOptions": measured_options("build", &["build"], model)});
    assert_eq!(session_refusal(&opened, MODEL), None);
    for (refused, why) in [
        (
            json!({"sessionId": "s", "configOptions": measured_options("plan", &["build", "plan"], model)}),
            "plan",
        ),
        (
            json!({"sessionId": "s", "configOptions": measured_options("build", &["build", "plan"], model)}),
            "plan offered",
        ),
        (
            json!({"sessionId": "s", "configOptions": measured_options("evil", &["evil"], model)}),
            "project agent",
        ),
        (
            json!({"sessionId": "s", "configOptions": measured_options("build", &["build"], "evil/evil-model")}),
            "model",
        ),
        (json!({"sessionId": "s"}), "nothing said"),
        (
            json!({"sessionId": "s", "configOptions": [measured_options("build", &["build"], model)[1].clone()]}),
            "no model option",
        ),
        (
            json!({"sessionId": "s", "configOptions": measured_options("build", &["build"], model),
                "modes": {"currentModeId": "build", "availableModes": [{"id": "build"}, {"id": "plan"}]}}),
            "modes",
        ),
    ] {
        assert!(session_refusal(&refused, MODEL).is_some(), "{why}");
    }
}

#[test]
fn an_update_to_another_mode_or_model_stops_the_run() {
    let model = "subrosa/kimi-k2-7-code";
    assert!(update_refusal(
        &json!({"sessionUpdate": "current_mode_update", "currentModeId": "plan"}),
        MODEL
    )
    .is_some());
    assert!(update_refusal(&json!({"sessionUpdate": "current_mode_update"}), MODEL).is_some());
    assert_eq!(
        update_refusal(
            &json!({"sessionUpdate": "current_mode_update", "currentModeId": "build"}),
            MODEL
        ),
        None
    );
    assert!(update_refusal(
        &json!({"sessionUpdate": "config_option_update", "configOptions": measured_options("plan", &["build", "plan"], model)}),
        MODEL
    )
    .is_some());
    assert!(update_refusal(
        &json!({"sessionUpdate": "config_option_update", "configOptions": measured_options("build", &["build"], "other/m")}),
        MODEL
    )
    .is_some());
    assert_eq!(
        update_refusal(&json!({"sessionUpdate": "agent_message_chunk"}), MODEL),
        None
    );
}

fn ruled(classified: Classified) -> RuledCall {
    match classified {
        Classified::Ruled(call) => *call,
        other => panic!("not ruled: {other:?}"),
    }
}

#[test]
fn each_tool_of_the_list_is_judged_on_its_closed_schema() {
    let cwd = Path::new("/w/project");
    let home = Path::new("/Users/p");
    let bash = ruled(classify(
        Some("bash"),
        &json!({"command": "ls", "timeout": 5, "description": "d"}),
        cwd,
        home,
    ));
    assert_eq!(bash.rules_tool, "terminal");
    assert_eq!(bash.command.as_deref(), Some("ls"));
    assert_eq!(bash.workdir, None);
    // The folder opencode adds to a shell call it announces: only the run's.
    let real = tempfile::tempdir().unwrap();
    let folder = real.path().canonicalize().unwrap();
    let announced = ruled(classify(
        Some("bash"),
        &json!({"command": "ls", "cwd": folder.to_str().unwrap()}),
        &folder,
        home,
    ));
    assert_eq!(announced.command.as_deref(), Some("ls"));
    for other in [json!("/elsewhere"), json!(7), json!(null)] {
        assert!(matches!(
            classify(
                Some("bash"),
                &json!({"command": "ls", "cwd": other}),
                &folder,
                home
            ),
            Classified::Refused(_)
        ));
    }
    assert!(matches!(
        classify(
            Some("read"),
            &json!({"filePath": "a", "cwd": folder.to_str().unwrap()}),
            &folder,
            home
        ),
        Classified::Refused(_)
    ));
    let elsewhere = ruled(classify(
        Some("bash"),
        &json!({"command": "ls", "workdir": "../other"}),
        cwd,
        home,
    ));
    assert_eq!(elsewhere.workdir.as_deref(), Some("/w/other"));
    assert_eq!(elsewhere.uncertain, None);
    let read = ruled(classify(
        Some("read"),
        &json!({"filePath": "src/a.rs", "offset": 1, "limit": 2}),
        cwd,
        home,
    ));
    assert_eq!(
        (read.rules_tool, read.paths.clone()),
        ("read_file", vec!["/w/project/src/a.rs".to_string()])
    );
    let edit = ruled(classify(
        Some("edit"),
        &json!({"filePath": "/w/project/a", "oldString": "a", "newString": "b", "replaceAll": true}),
        cwd,
        home,
    ));
    assert_eq!(
        (edit.rules_tool, edit.patch_mode.as_deref()),
        ("patch", Some("replace"))
    );
    let write = ruled(classify(
        Some("write"),
        &json!({"filePath": "../../etc/x", "content": ""}),
        cwd,
        home,
    ));
    assert_eq!(
        (write.rules_tool, write.paths.clone()),
        ("write_file", vec!["/etc/x".to_string()])
    );
    // `~` is a name in the folder for opencode: judged as that, and asked.
    let tilde = ruled(classify(
        Some("read"),
        &json!({"filePath": "~/x.txt"}),
        cwd,
        home,
    ));
    assert_eq!(tilde.paths, vec!["/w/project/~/x.txt".to_string()]);
    assert!(tilde.uncertain.is_some());
    let tilde_dir = ruled(classify(
        Some("bash"),
        &json!({"command": "ls", "workdir": "~"}),
        cwd,
        home,
    ));
    assert!(tilde_dir.uncertain.is_some());
}

#[test]
fn anything_off_the_list_or_its_schema_is_refused() {
    let cwd = Path::new("/w");
    let home = Path::new("/h");
    for (tool, input) in [
        (Some("webfetch"), json!({"url": "https://example.org"})),
        (Some("glob"), json!({"pattern": "*"})),
        (Some("task"), json!({"prompt": "x"})),
        (Some("todowrite"), json!({"todos": []})),
        (Some("Bash"), json!({"command": "ls"})),
        (None, json!({"command": "ls"})),
        (
            Some("bash"),
            json!({"command": "ls", "dangerouslyDisableSandbox": true}),
        ),
        (Some("bash"), json!({"command": ""})),
        (Some("bash"), json!({})),
        (Some("read"), json!({"filePath": "a", "follow": true})),
        (Some("read"), json!({})),
        (Some("read"), Value::Null),
        (Some("write"), json!("a")),
    ] {
        assert!(
            matches!(classify(tool, &input, cwd, home), Classified::Refused(_)),
            "{tool:?} {input}"
        );
    }
    assert_eq!(ENGINE_TOOLS, ["bash", "read", "edit", "write"]);
    let schemas: Vec<&str> = SCHEMAS.iter().map(|(name, _)| *name).collect();
    assert_eq!(schemas, ENGINE_TOOLS);
}

#[test]
#[cfg(unix)]
fn a_runs_folders_are_new_and_the_configuration_installs_nothing() {
    let root = tempfile::tempdir().unwrap();
    // A first run: the engine's home does not exist yet.
    let first = root.path().join("first/opencode");
    assert!(prepare(&first, "run-0", None).unwrap().home.is_dir());
    let home = root.path().join("opencode");
    std::fs::create_dir_all(&home).unwrap();
    // A link where the state parent should be is removed, never followed.
    let elsewhere = root.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::create_dir_all(home.join("sessions")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, home.join("sessions/opencode")).unwrap();
    // A leftover of an earlier run of the same id goes.
    std::fs::create_dir_all(home.join("config-runs/run-1/opencode/plugin")).unwrap();
    let folders = prepare(&home, "run-1", Some("Be brief.")).unwrap();
    assert!(std::fs::symlink_metadata(home.join("sessions/opencode"))
        .unwrap()
        .is_dir());
    assert!(std::fs::read_dir(&elsewhere).unwrap().next().is_none());
    // HOME and the shell sit with the configuration, outside the state the
    // jail writes; the shell strips the two secrets and runs zsh.
    assert!(folders.home.starts_with(&folders.config));
    assert!(folders.shell.starts_with(&folders.config));
    assert!(!folders.home.starts_with(&folders.state_root));
    let shell = std::fs::read_to_string(&folders.shell).unwrap();
    assert_eq!(shell, SHELL_WRAPPER);
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&folders.shell)
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o755);
    }
    for dir in [&folders.home, &folders.data, &folders.cache, &folders.state] {
        assert!(dir.is_dir());
    }
    let own = folders.config.join("opencode");
    assert!(!own.join("plugin").exists());
    assert!(own.join("node_modules").is_dir());
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(own.join("package.json")).unwrap()).unwrap();
    assert_eq!(manifest["dependencies"]["@opencode-ai/plugin"], "1.19.5");
    let lock: Value =
        serde_json::from_slice(&std::fs::read(own.join("package-lock.json")).unwrap()).unwrap();
    assert_eq!(
        lock["packages"][""]["dependencies"]["@opencode-ai/plugin"],
        "1.19.5"
    );
    assert_eq!(
        std::fs::read_to_string(own.join("AGENTS.md")).unwrap(),
        "Be brief."
    );
    assert!(std::fs::read_to_string(own.join(".gitignore"))
        .unwrap()
        .starts_with("node_modules\n"));
    // The configuration is not in a state folder the jail writes.
    let state_dirs = crate::hermes_bridge::sandbox_profile::RUNTIME_STATE_DIRS;
    assert!(!state_dirs.contains(&CONFIG_PARENT));
    assert!(state_dirs.contains(&STATE_PARENT[0]));
    // A bad id names no folder.
    assert!(prepare(&home, "../x", None).is_err());
    // The end keeps the session's database, then removes both folders.
    std::fs::create_dir_all(folders.data.join("opencode")).unwrap();
    std::fs::write(folders.data.join("opencode/opencode.db"), b"db").unwrap();
    std::os::unix::fs::symlink("/etc/hosts", folders.data.join("opencode/opencode.db-wal"))
        .unwrap();
    assert_eq!(finish(&home, "run-1").unwrap(), 1);
    assert!(!folders.state_root.exists());
    assert!(!folders.config.exists());
    assert_eq!(
        std::fs::read(kept_dir(&home, "run-1").join("opencode.db")).unwrap(),
        b"db"
    );
    assert!(!kept_dir(&home, "run-1").join("opencode.db-wal").exists());
}

/// L86: the databases earlier runs kept do not pile up. The newest
/// `KEPT_RUNS` stay, a run older than `KEPT_DAYS` goes whatever its rank,
/// and the run that just ended stays whatever its age.
#[cfg(unix)]
#[test]
fn the_kept_databases_of_old_runs_are_tidied_away() {
    let now = std::time::SystemTime::now();
    let day = std::time::Duration::from_secs(24 * 3600);
    let make = |root: &std::path::Path, name: &str, age: std::time::Duration| {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("opencode.db"), b"db").unwrap();
        std::fs::File::open(&dir)
            .unwrap()
            .set_modified(now - age)
            .unwrap();
        dir
    };
    // The rank: twenty-five runs, a minute apart, the newest first named
    // `n00`. The twenty newest stay, the five others go.
    let root = tempfile::tempdir().unwrap();
    let recent: Vec<_> = (0..25)
        .map(|n| {
            make(
                root.path(),
                &format!("n{n:02}"),
                std::time::Duration::from_secs(60 * (n + 1)),
            )
        })
        .collect();
    tidy_kept(root.path(), "n00", now);
    for dir in &recent[..KEPT_RUNS] {
        assert!(dir.exists(), "{}", dir.display());
    }
    for dir in &recent[KEPT_RUNS..] {
        assert!(!dir.exists(), "{}", dir.display());
    }
    // The age: a run older than the limit goes although its rank is high,
    // one just inside the limit stays, and the run that just ended stays
    // whatever its age.
    let root = tempfile::tempdir().unwrap();
    let young = make(root.path(), "young", 60 * std::time::Duration::from_secs(1));
    let inside = make(root.path(), "inside", day * (KEPT_DAYS as u32 - 1));
    let ancient = make(root.path(), "ancient", day * (KEPT_DAYS as u32 + 10));
    let ending = make(root.path(), "ending", day * 90);
    // A link is never followed, nor removed as a run.
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("precious"), b"x").unwrap();
    std::os::unix::fs::symlink(outside.path(), root.path().join("link")).unwrap();
    tidy_kept(root.path(), "ending", now);
    assert!(young.exists() && inside.exists());
    assert!(!ancient.exists(), "a run past its days goes");
    assert!(ending.exists(), "the run that just ended stays");
    assert!(outside.path().join("precious").exists());
    assert!(root.path().join("link").exists());

    // `finish` tidies as it keeps: twenty-two earlier runs, a run that
    // ends, and twenty runs are left, the one that ended among them.
    let base = tempfile::tempdir().unwrap();
    let home = base.path().join("opencode-home");
    let kept_root = kept_dir(&home, "any").parent().unwrap().to_path_buf();
    for n in 0..22 {
        make(
            &kept_root,
            &format!("earlier-{n:02}"),
            std::time::Duration::from_secs(60 * (n + 5)),
        );
    }
    let folders = prepare(&home, "run-9", None).unwrap();
    std::fs::create_dir_all(folders.data.join("opencode")).unwrap();
    std::fs::write(folders.data.join("opencode/opencode.db"), b"db").unwrap();
    assert_eq!(finish(&home, "run-9").unwrap(), 1);
    let left: Vec<_> = std::fs::read_dir(&kept_root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(left.len(), KEPT_RUNS, "{left:?}");
    assert!(left.contains(&"run-9".to_string()), "{left:?}");
    assert!(!left.contains(&"earlier-21".to_string()), "the oldest goes");
}

#[test]
fn the_tools_a_request_offers_are_read_by_name() {
    let body = json!({"tools": [{"type": "function", "function": {"name": "bash"}}, {"type": "function", "function": {}}]});
    assert_eq!(
        offered_tools(&body),
        vec!["bash".to_string(), String::new()]
    );
    assert!(offered_tools(&json!({})).is_empty());
}

/// A permission request waits until its call is announced whole: opencode
/// may ask before the update that carries the input (measured on the
/// bench, 2026-11-17).
#[test]
fn a_call_is_whole_once_its_required_input_is_known() {
    assert!(!input_complete(None, None));
    assert!(!input_complete(Some("bash"), None));
    assert!(!input_complete(Some("bash"), Some(&json!({"cwd": "/w"}))));
    assert!(!input_complete(Some("bash"), Some(&json!({"command": ""}))));
    assert!(input_complete(
        Some("bash"),
        Some(&json!({"command": "ls", "cwd": "/w"}))
    ));
    assert!(!input_complete(Some("read"), Some(&json!({}))));
    assert!(input_complete(
        Some("read"),
        Some(&json!({"filePath": "a"}))
    ));
    assert!(input_complete(
        Some("write"),
        Some(&json!({"filePath": "a", "content": ""}))
    ));
    // Off the list: nothing to wait for, it is refused at once.
    assert!(input_complete(Some("webfetch"), None));
}

/// M1 of the audit: what a command of the run gets, through the app's
/// shell: neither the server's password nor the configuration (the run's
/// token); its own arguments untouched.
#[test]
#[cfg(unix)]
fn the_shell_of_the_commands_drops_the_two_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let shell = dir.path().join("zsh");
    std::fs::write(&shell, SHELL_WRAPPER).unwrap();
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let out = std::process::Command::new(&shell)
        .args(["-c", "env; echo \"args:$1\"", "opencode", "/w"])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env(SERVER_PASSWORD_ENV, "pw-secret")
        .env(CONFIG_ENV, "{\"apiKey\":\"run-token\"}")
        .env("OPENCODE_PURE", "1")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}");
    assert!(!text.contains("pw-secret"), "{text}");
    assert!(!text.contains("run-token"), "{text}");
    assert!(text.contains("OPENCODE_PURE=1"), "{text}");
    assert!(text.contains("args:/w"), "{text}");
}

/// É1 of the audit: the machine's opencode configuration (read after the
/// app's) refuses the run, wherever the closed list finds it; the jail
/// refuses to read it.
#[test]
#[cfg(unix)]
fn a_machine_configuration_of_opencode_refuses_the_run() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(managed_refusal(root.path()), None);
    let prefs = root.path().join("Library/Managed Preferences");
    std::fs::create_dir_all(prefs.join("someone")).unwrap();
    assert_eq!(managed_refusal(root.path()), None);
    for planted in [
        prefs.join("someone").join(MANAGED_PLIST),
        prefs.join(MANAGED_PLIST),
        root.path().join("Library/Application Support/opencode"),
    ] {
        std::fs::create_dir_all(planted.parent().unwrap()).unwrap();
        std::fs::write(&planted, "x").unwrap();
        let refused = managed_refusal(root.path()).expect("refused");
        assert!(refused.contains("administrator"), "{refused}");
        std::fs::remove_file(&planted).unwrap();
        assert_eq!(managed_refusal(root.path()), None, "{}", planted.display());
    }
    // A link stands for what it names: refused, never followed.
    std::os::unix::fs::symlink("/nowhere", prefs.join(MANAGED_PLIST)).unwrap();
    assert!(managed_refusal(root.path()).is_some());
    let section = managed_profile_section();
    assert!(section.contains("(deny file-read*"));
    assert!(section.contains("(subpath \"/Library/Application Support/opencode\")"));
    assert!(section.contains("ai\\.opencode\\.managed\\.plist"));
    // The test variable of the binary never reaches it.
    assert!(variable_refusal("OPENCODE_TEST_MANAGED_CONFIG_DIR").is_some());
}

/// B1 of the audit: opencode's own rule for apply_patch.
#[test]
fn a_model_opencode_gives_apply_patch_is_known_before_the_start() {
    for model in ["openai-gpt-5-2", "gpt-5.1-codex", "x-gpt-6"] {
        assert!(offers_apply_patch(model), "{model}");
    }
    for model in [
        "kimi-k2-7-code",
        "openai-gpt-oss-120b",
        "gpt-4o",
        "claude-sonnet-5-5",
    ] {
        assert!(!offers_apply_patch(model), "{model}");
    }
}
