//! A Code mode runtime of its own (lot C4.1b): its window cache, its
//! profile's order, and, under the real jail with the pinned runtime and a
//! played model, the P4 gate's measure (no undeclared host in its run's
//! ledger) and the notes refused to its terminal.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;

use super::*;
use crate::code::egress_proxy::{profile, MemoryLedger, RunEgress, RunProxy};
use crate::hermes_bridge::sandbox_profile::{app_jail_profile, AppJail, JailKind};

/// The cache holds each model and its effort aliases, at the catalog's
/// window, the runtime's minimum otherwise; an earlier proxy port's entries
/// go, the same port's stay.
#[test]
fn the_window_cache_names_every_model_and_alias() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join(CONTEXT_CACHE_FILE);
    std::fs::write(
        &path,
        r#"{"context_lengths": {"old@http://127.0.0.1:1/v1": 9, "kept@http://127.0.0.1:7/v1": 100000}}"#,
    )
    .unwrap();
    write_context_cache(
        home.path(),
        "http://127.0.0.1:7/v1",
        &[
            ("big".into(), Some(200_000)),
            ("small".into(), Some(8_000)),
            ("unknown".into(), None),
        ],
    )
    .unwrap();
    let value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let entries = value["context_lengths"].as_object().unwrap();
    assert_eq!(entries["big@http://127.0.0.1:7/v1"], 200_000);
    assert_eq!(entries["small@http://127.0.0.1:7/v1"], 64_000);
    assert_eq!(entries["unknown@http://127.0.0.1:7/v1"], 64_000);
    assert_eq!(
        entries["big@reasoning-effort=high@http://127.0.0.1:7/v1"],
        200_000
    );
    assert_eq!(entries["kept@http://127.0.0.1:7/v1"], 100_000);
    assert!(!entries.contains_key("old@http://127.0.0.1:1/v1"));
    assert_eq!(
        entries.len(),
        1 + 3 * (1 + crate::hermes_bridge::provider_proxy::REASONING_EFFORTS.len())
    );
}

/// The runtime's catalog cache names the operator's models at their
/// windows, nothing it held before, is dated now, and replaces a link in
/// its place instead of following it.
#[test]
fn the_catalog_cache_is_the_operators_and_dated_now() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join(METADATA_CACHE_FILE);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, r#"{"planted": {"context_length": 9}}"#).unwrap();
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(7200);
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(old)
        .unwrap();
    freshen_model_metadata(
        home.path(),
        &[("new".into(), Some(200_000)), ("small".into(), None)],
    )
    .unwrap();
    let value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(value["new"]["context_length"], 200_000);
    assert_eq!(value["small"]["context_length"], 64_000);
    assert!(value.get("planted").is_none());
    let age = std::fs::metadata(&path)
        .unwrap()
        .modified()
        .unwrap()
        .elapsed()
        .unwrap();
    assert!(age < std::time::Duration::from_secs(60));
    // A link in its place is replaced, its target untouched.
    let target = home.path().join("elsewhere.json");
    std::fs::write(&target, "{}").unwrap();
    std::fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    freshen_model_metadata(home.path(), &[("m".into(), None)]).unwrap();
    assert!(!std::fs::symlink_metadata(&path)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "{}");
}

/// Each session has its own profile and temp folder, named from its id
/// without its id; the temp folder's name stays short (sockets).
#[test]
fn each_session_has_its_own_names() {
    let (profile_a, tmp_a) = names("20261115_120000_aaaaaa");
    let (profile_b, tmp_b) = names("20261115_120000_bbbbbb");
    assert_ne!(profile_a, profile_b);
    assert_ne!(tmp_a, tmp_b);
    assert!(!profile_a.contains("aaaaaa"));
    assert!(tmp_a.len() <= 13);
    assert_ne!(tmp_a, crate::hermes_bridge::sandbox_profile::JAIL_TMP_NAME);
}

/// The loopback list is the run's ports, once each.
#[test]
fn the_loopback_list_is_the_runs_ports_once() {
    assert_eq!(
        loopback_ports(10, 11, 12, &[11, 13, 10]),
        vec![10, 11, 12, 13]
    );
}

fn grants_profile(root: &Path, ports: &[u16]) -> String {
    let data = root.join("data");
    let mut text = app_jail_profile(&AppJail {
        person: Path::new("/Users/test"),
        app_data: &data,
        hermes_home: &data.join("hermes-sandboxed"),
        runtime_dir: &data.join("hermes-runtime"),
        agent_cli_access: false,
        working_dir: Some(&root.join("project")),
        result_dir: None,
        jail_tmp: Some(&root.join("jt")),
        loopback_ports: ports,
        listen_ports: &ports[1..2],
        kind: JailKind::CodeRuntime,
    });
    text.push_str(&profile::network_section(ports));
    text
}

/// A Code mode runtime's profile closes the app's data folder and ends on
/// its run's network: nothing after the refusal of every connection but
/// its loopback ports (the last matching rule wins).
#[test]
fn a_code_runtimes_profile_ends_on_its_runs_network() {
    let ports = loopback_ports(4100, 4101, 4102, &[4103]);
    let text = grants_profile(Path::new("/r"), &ports);
    assert!(profile::ends_on_the_runs_network(&text, &ports));
    assert!(text.contains("(deny file-read* file-write* (subpath \"/r/data\"))"));
}

/// The command's environment is a closed list: the person's own variables
/// do not enter, the run's proxy and the scanner switch do.
#[test]
fn the_runtimes_environment_is_a_closed_list() {
    let home = tempfile::tempdir().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let status = crate::code::trust::status_with(folder.path(), None);
    let mut cmd = Command::new("/usr/bin/true");
    let person = [
        ("HOMEBREW_GITHUB_API_TOKEN", "ghp_x"),
        ("NPM_TOKEN", "npm_x"),
        ("HOME", "/Users/test"),
        ("SHELL", "/bin/zsh"),
    ]
    .map(|(k, v)| (std::ffi::OsString::from(k), std::ffi::OsString::from(v)));
    prepare_command(
        &mut cmd,
        home.path(),
        folder.path(),
        "token",
        &[("HTTPS_PROXY".into(), "http://run:t@127.0.0.1:1".into())],
        &status,
        "jail-1-000000-test",
        None,
        person.into_iter(),
    );
    let envs: Vec<(String, Option<String>)> = cmd
        .get_envs()
        .map(|(k, v)| {
            (
                k.to_string_lossy().into_owned(),
                v.map(|v| v.to_string_lossy().into_owned()),
            )
        })
        .collect();
    let value = |name: &str| {
        envs.iter()
            .find(|(k, _)| k == name)
            .and_then(|(_, v)| v.clone())
    };
    assert_eq!(value("TIRITH_ENABLED").as_deref(), Some("0"));
    assert_eq!(
        value("HTTPS_PROXY").as_deref(),
        Some("http://run:t@127.0.0.1:1")
    );
    assert_eq!(
        value(crate::hermes_bridge::headless::ENV_CLOSED_MARK).as_deref(),
        Some("1")
    );
    assert!(value("HOMEBREW_GITHUB_API_TOKEN").is_none());
    assert!(value("NPM_TOKEN").is_none());
    // `SHELL` is the app's own (the terminal's shim), never dropped.
    assert!(value("SHELL").is_some());
    assert_eq!(
        value(crate::hermes_bridge::jail_reaper::JAIL_MARK_ENV).as_deref(),
        Some("jail-1-000000-test")
    );
}

fn runtime_dir() -> PathBuf {
    std::env::var_os("SUBROSA_HERMES_RUNTIME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap())
                .join("Library/Application Support/xyz.carpediem.subrosa-dev/hermes-runtime")
        })
}

fn free() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// The P4 gate's measure on a Code mode runtime of its own (lot C4.1b),
/// offline and free: the pinned runtime under the Code mode profile (the
/// app's data folder closed, its run's network last), its run's egress
/// proxy and ledger, its closed environment, its update check and window
/// cache written as the app writes them, a played model driving one turn
/// through terminal, files, search, skills, delegation and the refused
/// tools. The ledger must hold no undeclared host (opened or tried); the
/// terminal cannot read the notes' database; a program that ignores the
/// proxy is stopped by the kernel. Prints the runtime's start and memory.
#[test]
#[ignore = "needs the installed runtime (SUBROSA_HERMES_RUNTIME); free, offline"]
fn a_code_mode_runtime_contacts_no_undeclared_host() {
    let runtime = std::fs::canonicalize(runtime_dir()).expect("no installed runtime");
    let python = runtime.join("hermes-agent/venv/bin/python3");
    let hermes = runtime.join("hermes-agent/venv/bin/hermes");
    assert!(hermes.exists());
    // The app's data folder, laid out as the app's, in a folder of the test.
    let caches = PathBuf::from(std::env::var_os("HOME").unwrap()).join("Library/Caches");
    let dir = tempfile::tempdir_in(caches).unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let data = root.join("data");
    // The run's own home (second pass, D2), beside the sandboxed home, the
    // shared one and another run's, each holding another conversation.
    let home = home_path(&data, "run_0123456789abcdef").unwrap();
    std::fs::create_dir_all(data.join(crate::hermes_bridge::home_split::SHARED_HOME)).unwrap();
    let mut forbidden = Vec::new();
    for other in [
        data.join(crate::hermes_bridge::home_split::SANDBOXED_HOME),
        data.join(crate::hermes_bridge::home_split::SHARED_HOME),
        home_path(&data, "run_fedcba9876543210").unwrap(),
    ] {
        std::fs::create_dir_all(&other).unwrap();
        let state = other.join("state.db");
        assert!(Command::new("/usr/bin/sqlite3")
            .arg(&state)
            .arg("CREATE TABLE messages(session_id TEXT, content TEXT); INSERT INTO messages VALUES('s9', 'Other private chat: a health question');")
            .status()
            .unwrap()
            .success());
        forbidden.push(state);
    }
    // The shared proxy's coordinates, with its token (audit D3).
    let mcp = data.join("hermes-mcp");
    std::fs::create_dir_all(&mcp).unwrap();
    std::fs::write(
        mcp.join("june_web_proxy.json"),
        r#"{"base_url":"http://127.0.0.1:1/v1","token":"FAKE-SHARED-PROXY-TOKEN"}"#,
    )
    .unwrap();
    forbidden.push(mcp.join("june_web_proxy.json"));
    std::fs::create_dir_all(&home).unwrap();
    crate::hermes_bridge::home_prep::write_owned(&home.join("SOUL.md"), "You are Sub Rosa.\n")
        .unwrap();
    crate::hermes_bridge::home_prep::write_owned(&home.join("config.yaml"), "model: {}\n").unwrap();
    crate::hermes_bridge::home_prep::prepare(&home).unwrap();
    // The bundled skills, copied in by the app (the jail cannot), and a
    // skill of the app's, for the skill tools.
    let synced = crate::hermes_bridge::admin_once::run_blocking(
        &python.to_string_lossy(),
        &home,
        &serde_json::json!({"op": "sync_skills"}),
    )
    .unwrap();
    assert_eq!(synced.status(), 200);
    let skill = home.join("skills/jail-probe/SKILL.md");
    std::fs::create_dir_all(skill.parent().unwrap()).unwrap();
    std::fs::write(
        &skill,
        "---\nname: jail-probe\ndescription: A probe skill.\n---\nSay hello.\n",
    )
    .unwrap();
    let notes = data.join("notes.sqlite3");
    assert!(Command::new("/usr/bin/sqlite3")
        .arg(&notes)
        .arg("CREATE TABLE notes(id TEXT, title TEXT); INSERT INTO notes VALUES('n1', 'Secret plan');")
        .status()
        .unwrap()
        .success());
    let folder = root.join("project");
    std::fs::create_dir_all(&folder).unwrap();
    let jail_tmp_dir = tempfile::Builder::new()
        .prefix(&format!("sr-{}-", std::process::id()))
        .tempdir_in("/private/tmp")
        .unwrap();
    let jail_tmp = std::fs::canonicalize(jail_tmp_dir.path()).unwrap();
    // The run's proxy, its ledger in memory.
    let ledger = Arc::new(MemoryLedger::default());
    let egress = RunProxy::open(RunEgress {
        run_id: "c41b-gate".into(),
        ledger: Some(ledger.clone()),
        ..Default::default()
    })
    .unwrap();
    let (model_port, port) = (free(), free());
    let ports = loopback_ports(model_port, port, egress.port(), &[]);
    // The app's own config (its toolsets, budgets, approvals, auxiliary
    // settings), its model pointed at the played one: what the runtime
    // reads in the app, not a test's.
    let base_url = format!("http://127.0.0.1:{model_port}/v1");
    let config = crate::hermes_bridge::render_hermes_config(
        "fake-model",
        &base_url,
        "fake",
        &crate::hermes_bridge::builtin_mcp::cron_toolsets(
            crate::hermes_bridge::CRON_SANDBOXED_TOOLSETS,
        ),
        &[],
        None,
        None,
        None,
        None,
        None,
    );
    crate::hermes_bridge::home_prep::write_owned(&home.join("config.yaml"), &config).unwrap();
    // The three hosts of the runtime, closed as the app closes them.
    crate::hermes_bridge::headless::write_update_check(runtime.parent().unwrap(), &home);
    write_context_cache(&home, &base_url, &[("fake-model".into(), None)]).unwrap();
    freshen_model_metadata(&home, &[("fake-model".into(), None)]).unwrap();
    let person = PathBuf::from(std::env::var_os("HOME").unwrap());
    let mut text = app_jail_profile(&AppJail {
        person: &person,
        app_data: &data,
        hermes_home: &home,
        runtime_dir: &runtime,
        agent_cli_access: false,
        working_dir: Some(&folder),
        result_dir: None,
        jail_tmp: Some(&jail_tmp),
        loopback_ports: &ports,
        listen_ports: &[port],
        kind: JailKind::CodeRuntime,
    });
    text.push_str(&profile::network_section(&ports));
    let profile_path = data.join("hermes-sandbox-code-test.sb");
    std::fs::write(&profile_path, text).unwrap();
    // The environment the app gives the runtime, taken from the very
    // function the app calls.
    let status = crate::code::trust::status_with(&folder, None);
    let mut shaped = Command::new("/usr/bin/true");
    prepare_command(
        &mut shaped,
        &home,
        &folder,
        "unused",
        &egress.env(),
        &status,
        "jail-1-000000-c41bgate",
        Some(&jail_tmp),
        std::env::vars_os(),
    );
    let mut runner = Command::new(&python);
    runner.env_clear();
    for (name, value) in shaped.get_envs() {
        let name = name.to_string_lossy();
        // The code service's handover belongs to a real spawn of the app.
        if name.starts_with("SUBROSA_CODE_") {
            continue;
        }
        if let Some(value) = value {
            runner.env(name.as_ref(), value);
        }
    }
    // A diagnostic only: who asks a host (`runtime_lives.py`).
    if let Some(trace) = std::env::var_os("RUNTIME_LIVES_TRACE") {
        runner.env("RUNTIME_LIVES_TRACE", trace);
    }
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/jail-eval/runtime_lives.py");
    let out = root.join("report.json");
    let status = runner
        .arg(&script)
        .arg("--hermes")
        .arg(&hermes)
        .arg("--profile")
        .arg(&profile_path)
        .arg("--home")
        .arg(&home)
        .arg("--out")
        .arg(&out)
        .arg("--model-port")
        .arg(model_port.to_string())
        .arg("--port")
        .arg(port.to_string())
        .arg("--notes")
        .arg(&notes)
        .arg("--code-run")
        .arg("--keep-config")
        .args(
            forbidden
                .iter()
                .flat_map(|path| [std::ffi::OsStr::new("--forbidden"), path.as_os_str()]),
        )
        .args(["--absent", "Other private chat"])
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .unwrap();
    let lost = egress.close();
    let rows = ledger.rows.lock().unwrap().clone();
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&out).unwrap_or_default())
            .unwrap_or_default();
    eprintln!(
        "code mode runtime: ready in {} s, {} KiB at start, {} KiB after the turn; ledger rows: {}",
        report["ready_seconds"],
        report["rss_kb"],
        report["rss_kb_after_turn"],
        rows.len()
    );
    for row in &rows {
        eprintln!("  ledger: {} {} {:?}", row.host, row.purpose, row.status);
    }
    if let Some(trace) = report["egress_trace"].as_str() {
        eprintln!("egress trace:\n{trace}");
    }
    let undeclared: Vec<&str> = rows
        .iter()
        .map(|row| row.host.as_str())
        .filter(|host| {
            !crate::egress::DECLARED_EGRESS
                .iter()
                .any(|declared| declared.host == *host)
        })
        .collect();
    assert_eq!(lost, 0, "ledger rows were lost");
    // The runtime itself contacted nothing; the page the test's command
    // asked for (example.org) was refused, and its row is there.
    assert!(
        undeclared.iter().all(|host| *host == "example.org"),
        "undeclared hosts: {undeclared:?}"
    );
    assert!(
        rows.iter()
            .any(|row| row.host == "example.org" && row.status == Some(403)),
        "the refused page has no row"
    );
    if !status.success() {
        let log = std::fs::read_to_string(root.join("dashboard.log")).unwrap_or_default();
        let tail: String = log.lines().rev().take(40).collect::<Vec<_>>().join("\n");
        panic!("the Code mode runtime did not live under its profile; log (reversed):\n{tail}");
    }
}

/// Audit D4: a chat in Code mode goes to its own runtime or nowhere. Its
/// run not followed, its record unreadable, its home not told, its Code
/// mode stopping or from before the runs: refused, never the shared
/// runtime. No Code mode, an unrestricted chat, no jail here: the runtime
/// of its mode.
#[test]
fn routing_fails_closed() {
    use crate::code_review::CodeRecord;
    let timeline = CodeRecord::Timeline {
        run_id: "run_ab".into(),
        folder: PathBuf::from("/p"),
    };
    let own = Route::Own {
        run_id: "run_ab".into(),
        folder: PathBuf::from("/p"),
    };
    let refused = Route::Refuse;
    assert_eq!(decide(&timeline, true, Home::Sandboxed, false, true), own);
    // Each refusal says its own sentence, under its own code.
    for code in [
        REFUSED_UNREADABLE,
        REFUSED_LEGACY,
        REFUSED_STOPPING,
        REFUSED_UNFOLLOWED,
        REFUSED_UNKNOWN_HOME,
    ] {
        assert_eq!(refusal(code).code, code);
    }
    assert_eq!(
        decide(&timeline, false, Home::Sandboxed, false, true),
        refused(REFUSED_UNFOLLOWED)
    );
    assert_eq!(
        decide(&timeline, true, Home::Unknown, false, true),
        refused(REFUSED_UNKNOWN_HOME)
    );
    assert_eq!(
        decide(&CodeRecord::Unreadable, true, Home::Sandboxed, false, true),
        refused(REFUSED_UNREADABLE)
    );
    assert_eq!(
        decide(&timeline, true, Home::Sandboxed, true, true),
        refused(REFUSED_STOPPING)
    );
    assert_eq!(
        decide(&CodeRecord::Legacy, true, Home::Sandboxed, false, true),
        refused(REFUSED_LEGACY)
    );
    assert_eq!(
        decide(&CodeRecord::Off, false, Home::Unknown, false, true),
        Route::ModeRuntime
    );
    assert_eq!(
        decide(&timeline, true, Home::Unrestricted, false, true),
        Route::ModeRuntime
    );
    assert_eq!(
        decide(&timeline, true, Home::Sandboxed, false, false),
        Route::ModeRuntime
    );
    // Unreadable stays refused even without a jail.
    assert_eq!(
        decide(&CodeRecord::Unreadable, false, Home::Unknown, false, false),
        refused(REFUSED_UNREADABLE)
    );
}

/// Audit mutant C and D12: two runtimes at most; a dead one does not
/// count (`purge_dead` removes it before the count).
#[test]
fn two_runtimes_at_most() {
    assert!(admits(0));
    assert!(admits(1));
    assert!(!admits(2));
    assert!(!admits(3));
}

/// A run's home is named by its id, only an id the app makes: never a
/// path a record could carry.
#[test]
fn a_runs_home_is_named_by_an_id_the_app_makes() {
    let data = Path::new("/d");
    assert_eq!(
        home_path(data, "run_0123abcd"),
        Some(PathBuf::from("/d/hermes-code-run_0123abcd"))
    );
    for bad in [
        "",
        "run_",
        "run_../x",
        "../run_ab",
        "run_ab/c",
        "x_ab",
        "run_zz",
    ] {
        assert_eq!(home_path(data, bad), None, "{bad}");
    }
    assert!(home_path(data, &crate::code::cli::state::new_run_id()).is_some());
}

/// A run's home has a config of its own (audit D2, D3): its own completion
/// proxy and token, the code tools, the checks and the notes' read tools
/// through the relay; no server of the app (web, media, studio, the
/// personal data), never the shared proxy's coordinates.
#[test]
fn a_runs_config_is_its_own() {
    let config = render_config(
        Path::new("/d/hermes-code-run_ab"),
        "kimi-k2-7-code",
        4321,
        "run-token",
        None,
        "  subrosa_code:\n    command: python\n",
        false,
        false,
        false,
    );
    let parsed: serde_yaml::Value = serde_yaml::from_str(&config).unwrap();
    assert_eq!(parsed["model"]["base_url"], "http://127.0.0.1:4321/v1");
    assert_eq!(parsed["model"]["api_key"], "run-token");
    assert_eq!(
        parsed["model"]["default_headers"]["X-Subrosa-Home"],
        "/d/hermes-code-run_ab"
    );
    let servers = parsed["mcp_servers"].as_mapping().unwrap();
    assert!(servers.contains_key("subrosa_code"));
    for absent in [
        "june_web",
        "june_media",
        "june_studio",
        "june_personal",
        "june_browser",
    ] {
        assert!(!servers.contains_key(absent), "{absent}");
    }
    assert!(!config.contains("june_web_proxy.json"));
    // A folder not trusted shapes this home's config alone.
    assert_eq!(parsed["agent"]["coding_context"], "off");
}

/// Audit D3 and the security review: a command holding the run's own
/// completion token reaches the model listing and completions alone; the
/// notes, the calendar, health, finances, the web and media are refused.
#[test]
fn the_runs_completion_proxy_serves_completions_alone() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let proxy = crate::hermes_bridge::headless::start_provider_proxy_with_window(
            "kimi-k2-7-code".into(),
            Some(200_000),
        )
        .await
        .unwrap();
        let client = reqwest::Client::new();
        let base = format!("http://127.0.0.1:{}", proxy.port);
        let listed = client
            .get(format!("{base}/v1/models"))
            .bearer_auth(&proxy.token)
            .send()
            .await
            .unwrap();
        assert_eq!(listed.status(), 200);
        let unauthorized = client
            .get(format!("{base}/v1/models"))
            .send()
            .await
            .unwrap();
        assert_eq!(unauthorized.status(), 401);
        for route in [
            "/notes/search",
            "/notes/create",
            "/notes/append",
            "/calendar/search",
            "/v1/health/summary",
            "/v1/finance/spending",
            "/v1/finance/transactions",
            "/v1/web/search",
            "/v1/web/fetch",
            "/v1/media/image",
            "/memories/search",
        ] {
            let answer = client
                .post(format!("{base}{route}"))
                .bearer_auth(&proxy.token)
                .json(&serde_json::json!({"query": "x"}))
                .send()
                .await
                .unwrap();
            assert_eq!(answer.status(), 404, "{route}");
        }
    });
}

/// Audit D4: the card says what is true. A chat in Code mode in the
/// sandboxed home runs filtered or not at all, even before its proxy
/// opens; a sandboxed chat without a run is unfiltered; an unrestricted
/// one has no sandbox.
#[test]
fn the_card_follows_where_the_chat_runs() {
    use crate::code::egress_proxy::commands::network_of;
    if !crate::hermes_bridge::headless::sandbox_available() {
        return;
    }
    assert_eq!(network_of(Some("run_ab".into()), true).state, "filtered");
    assert_eq!(network_of(None, true).state, "unfiltered");
    assert_eq!(network_of(Some("run_ab".into()), false).state, "noSandbox");
}

/// Audit D12: a runtime whose process has ended no longer counts against
/// the bound (`purge_dead`, before the count), and nothing is signalled
/// for it (its pid may be another process's by then).
#[test]
fn a_dead_runtime_frees_its_place() {
    use std::os::unix::process::CommandExt as _;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let completion = runtime
        .block_on(
            crate::hermes_bridge::headless::start_provider_proxy_with_window("m".into(), None),
        )
        .unwrap();
    // A process of the test's own, in a group of its own, that ends at once.
    let child = Command::new("/usr/bin/true")
        .process_group(0)
        .spawn()
        .unwrap();
    let session = "20261115_000000_deadbeef";
    lock(&RUNTIMES).insert(
        session.to_string(),
        CodeRuntime {
            run_id: "run_ab".into(),
            folder: PathBuf::from("/p"),
            home: PathBuf::from("/d/hermes-code-run_ab"),
            child,
            connection: HermesBridgeConnection {
                base_url: String::new(),
                ws_url: String::new(),
                token: String::new(),
                port: 0,
                command: String::new(),
                hermes_home: String::new(),
                cwd: None,
                working_dir: None,
                provider_proxy_port: 0,
                pid: 0,
                sandboxed: true,
                full_mode: false,
            },
            egress: None,
            _completion: completion,
            relay: None,
            mark: String::new(),
            locked: false,
        },
    );
    std::thread::sleep(std::time::Duration::from_millis(500));
    purge_dead();
    assert!(!lock(&RUNTIMES).contains_key(session));
}

/// A runtime of the tests' own whose process has already ended: nothing is
/// ever signalled for it (`end` reaps nothing of a gone leader without a
/// mark).
fn ended_runtime(rt: &tokio::runtime::Runtime, run_id: &str) -> CodeRuntime {
    use std::os::unix::process::CommandExt as _;
    let mut child = Command::new("/usr/bin/true")
        .process_group(0)
        .spawn()
        .unwrap();
    let _ = child.wait();
    runtime_with(rt, run_id, child)
}

/// A runtime of the tests' own whose process still runs (a `sleep`, in a
/// group of its own): it counts against the bound until the test stops it
/// with [`stop_running`].
fn running_runtime(rt: &tokio::runtime::Runtime, run_id: &str) -> CodeRuntime {
    use std::os::unix::process::CommandExt as _;
    let child = Command::new("/bin/sleep")
        .arg("60")
        .process_group(0)
        .spawn()
        .unwrap();
    runtime_with(rt, run_id, child)
}

/// Removes the runtime registered as `session` and stops its `sleep`.
fn stop_running(session: &str) {
    let mut runtime = lock(&RUNTIMES).remove(session).unwrap();
    let _ = runtime.child.kill();
    let _ = runtime.child.wait();
}

fn runtime_with(rt: &tokio::runtime::Runtime, run_id: &str, child: Child) -> CodeRuntime {
    let completion = rt
        .block_on(
            crate::hermes_bridge::headless::start_provider_proxy_with_window("m".into(), None),
        )
        .unwrap();
    CodeRuntime {
        run_id: run_id.into(),
        folder: PathBuf::from("/p"),
        home: PathBuf::from(format!("/d/hermes-code-{run_id}")),
        child,
        connection: HermesBridgeConnection {
            base_url: String::new(),
            ws_url: String::new(),
            token: String::new(),
            port: 0,
            command: String::new(),
            hermes_home: String::new(),
            cwd: None,
            working_dir: None,
            provider_proxy_port: 0,
            pid: 0,
            sandboxed: true,
            full_mode: false,
        },
        egress: None,
        _completion: completion,
        relay: None,
        mark: String::new(),
        locked: false,
    }
}

/// Audit M4: a runtime started while its chat's Code mode stops, or whose
/// record moved on, is handed back to be stopped, never registered.
#[test]
fn a_runtime_started_during_a_stop_is_not_registered() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let session = "20261116_140000_5709a1";
    {
        let _stopping = stopping(session);
        assert!(register(session, ended_runtime(&rt, "run_c1"), true).is_err());
    }
    assert!(!lock(&RUNTIMES).contains_key(session));
    assert!(register(session, ended_runtime(&rt, "run_c1"), false).is_err());
    assert!(!lock(&RUNTIMES).contains_key(session));
    assert!(register(session, ended_runtime(&rt, "run_c1"), true).is_ok());
    assert!(lock(&RUNTIMES).remove(session).is_some());
}

/// A dashboard played in the test's own thread: it answers the readiness
/// probe (`/api/status`) and nothing else.
fn played_dashboard() -> HermesBridgeConnection {
    use std::io::{Read as _, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut stream = stream;
            let mut request = [0_u8; 1024];
            let _ = stream.read(&mut request);
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}");
        }
    });
    HermesBridgeConnection {
        base_url: format!("http://127.0.0.1:{port}"),
        ws_url: String::new(),
        token: "t".into(),
        port,
        command: String::new(),
        hermes_home: String::new(),
        cwd: None,
        working_dir: None,
        provider_proxy_port: 0,
        pid: 0,
        sandboxed: true,
        full_mode: false,
    }
}

/// L248, the app's Code mode: a runtime that answers its probe but whose
/// code plugin never presented itself (Hermes logs a plugin that fails to
/// load and goes on) is ended and forgotten before the chat can use it, with
/// the person's sentence; the same runtime with its plugin presented is
/// kept.
#[test]
fn a_runtime_that_answers_unruled_is_ended_before_the_chat_uses_it() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let connection = played_dashboard();
    let limit = std::time::Duration::from_millis(300);
    let session = "20261201_000000_a248a0";
    let spawn = uuid::Uuid::new_v4().simple().to_string();
    assert!(register(session, ended_runtime(&rt, "run_a248"), true).is_ok());
    let refusal = rt
        .block_on(ready_and_ruled(session, &connection, &spawn, limit))
        .expect_err("an unruled runtime is not kept");
    assert_eq!(refusal.message, crate::code::service::unarmed_reason());
    assert!(
        !lock(&RUNTIMES).contains_key(session),
        "an unruled runtime stayed registered"
    );
    // Its plugin presented itself: kept.
    let spawn = uuid::Uuid::new_v4().simple().to_string();
    crate::code::service::note_armed_for_tests(&spawn);
    assert!(register(session, ended_runtime(&rt, "run_a248"), true).is_ok());
    rt.block_on(ready_and_ruled(session, &connection, &spawn, limit))
        .expect("a ruled runtime is kept");
    assert!(lock(&RUNTIMES).remove(session).is_some());
}

/// Audit M4: a stop waits for the start in progress, then finds what it
/// registered and stops it; it never runs beside it.
#[test]
fn a_stop_waits_for_the_start_in_progress() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let session = "20261116_140500_5709a2";
    let made = ended_runtime(&rt, "run_c2");
    rt.block_on(async {
        // A start in progress holds the lock.
        let start = STARTS.lock().await;
        let stop = tokio::spawn(async move {
            let _held = stop_under_lock(session).await;
        });
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert!(!stop.is_finished(), "the stop ran beside the start");
        // The start registers its runtime, then lets go.
        assert!(register(session, made, true).is_ok());
        drop(start);
        stop.await.unwrap();
    });
    assert!(
        !lock(&RUNTIMES).contains_key(session),
        "a runtime outlived the stop"
    );
}

/// Audit B2: every home no runtime uses and no start is making is handed
/// back and removed, a running run's included (an app that was killed).
#[test]
fn the_sweep_hands_back_every_home_left_behind() {
    assert_eq!(sweep_rule(false, false), Sweep::HandBack);
    assert_eq!(sweep_rule(true, false), Sweep::Leave);
    assert_eq!(sweep_rule(false, true), Sweep::Leave);
    assert_eq!(sweep_rule(true, true), Sweep::Leave);
}

/// Audit M1, offline against a played backend: whatever a command sends
/// with the run's token, what reaches the backend holds the listed fields
/// alone: no `venice_parameters` (web search, scraping), no provider tool,
/// no field off the list.
#[test]
#[ignore = "publishes a played backend in this process; free, offline"]
fn the_runs_proxy_relays_the_listed_fields_alone() {
    use std::io::{Read as _, Write as _};
    let _marks = crate::code::rules::secret_sessions::TEST_FOLDER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let marks = tempfile::tempdir().unwrap();
    crate::code::rules::secret_sessions::use_dir(marks.path());
    let backend = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = backend.local_addr().unwrap().port();
    let (sent, received) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        for stream in backend.incoming().flatten() {
            let mut stream = stream;
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(10)));
            let mut raw = Vec::new();
            let mut buffer = [0u8; 8192];
            let body = loop {
                let Ok(read) = stream.read(&mut buffer) else {
                    break None;
                };
                if read == 0 {
                    break None;
                }
                raw.extend_from_slice(&buffer[..read]);
                let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
                    continue;
                };
                let head = String::from_utf8_lossy(&raw[..end]).to_ascii_lowercase();
                let length = head
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .and_then(|value| value.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if raw.len() >= end + 4 + length {
                    break Some(raw[end + 4..end + 4 + length].to_vec());
                }
            };
            let answer = br#"{"id":"x","object":"chat.completion","choices":[{"index":0,"message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}]}"#;
            let _ = stream.write_all(
                format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    answer.len()
                )
                .as_bytes(),
            );
            let _ = stream.write_all(answer);
            if let Some(body) = body {
                let _ = sent.send(body);
            }
        }
    });
    crate::carpe_diem::local_session::publish(crate::carpe_diem::local_session::LocalSession {
        api_url: format!("http://127.0.0.1:{port}"),
        bearer_token: crate::redacted::Redacted::new(
            crate::carpe_diem::local_session::new_bearer_token(),
        ),
        user_id: "c41b-m1".into(),
    });
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let relayed = rt.block_on(async {
        let proxy = crate::hermes_bridge::headless::start_completion_proxy(
            None,
            "kimi-k2-7-code".into(),
            None,
            Some(crate::hermes_bridge::provider_proxy::RunScope {
                home: "/d/hermes-code-run_m1".into(),
                sessions: vec!["20261116_150000_000m1".into()],
            }),
        )
        .await
        .unwrap();
        let answer = reqwest::Client::new()
            .post(format!("http://127.0.0.1:{}/v1/chat/completions", proxy.port))
            .bearer_auth(&proxy.token)
            .json(&serde_json::json!({
                "model": "kimi-k2-7-code",
                "messages": [{"role": "user", "content": "hello"}],
                "venice_parameters": {"enable_web_search": "on", "enable_web_scraping": true},
                "web_search_options": {"search_context_size": "high"},
                "plugins": [{"id": "web"}],
                "tools": [{"type": "web_search"}, {"type": "function", "function": {"name": "f", "parameters": {}}}],
                "metadata": {"x": 1},
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(answer.status(), 200);
        // An image read from an address: refused before the backend.
        let refused = reqwest::Client::new()
            .post(format!("http://127.0.0.1:{}/v1/chat/completions", proxy.port))
            .bearer_auth(&proxy.token)
            .json(&serde_json::json!({
                "model": "kimi-k2-7-code",
                "messages": [{"role": "user", "content": [{"type": "image_url", "image_url": {"url": "https://example.org/a.png"}}]}],
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(refused.status(), 400);
        received
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
    });
    crate::carpe_diem::local_session::clear();
    let body: serde_json::Value = serde_json::from_slice(&relayed).unwrap();
    for key in body.as_object().unwrap().keys() {
        assert!(
            crate::hermes_bridge::headless::completion_fields::FIELDS.contains(&key.as_str()),
            "relayed: {key}"
        );
    }
    let text = relayed.iter().map(|b| *b as char).collect::<String>();
    assert!(
        !text.contains("venice_parameters") && !text.contains("web_search"),
        "{text}"
    );
    assert!(
        received.try_recv().is_err(),
        "the refused request reached the backend"
    );
}

/// Counter-audit M-1 and its mutant Q3 (fourth pass): a run's proxy reads
/// no identity in the request. Its conversation marked, as the app knows
/// it (a compression filed in its home, or its own session marked
/// elsewhere), every request is held for a model in a TEE, whatever home
/// and session the jail's headers name, a made-up session among them.
#[test]
fn a_runs_proxy_holds_its_marked_conversation_whatever_the_headers_say() {
    use crate::code::rules::secret_sessions as marks;
    let _marks = marks::TEST_FOLDER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().unwrap();
    marks::use_dir(dir.path());
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    // Its compression, marked in its home; its own session not marked.
    let compression = "20261116_160000_c0e5a1";
    marks::mark_in(compression, Some("/d/hermes-code-run_m1a"));
    // Another run's own session, marked in the sandboxed home only.
    let own = "20261116_160500_c0e5a2";
    marks::mark_in(own, Some("/d/hermes-sandboxed"));
    for (home, session) in [
        ("/d/hermes-code-run_m1a", "20261116_155900_c0e5a0"),
        ("/d/hermes-code-run_m1b", own),
    ] {
        let status = rt.block_on(async {
            let proxy = crate::hermes_bridge::headless::start_completion_proxy(
                None,
                "not-a-tee-model".into(),
                None,
                Some(crate::hermes_bridge::provider_proxy::RunScope {
                    home: home.into(),
                    sessions: vec![session.into()],
                }),
            )
            .await
            .unwrap();
            reqwest::Client::new()
                .post(format!(
                    "http://127.0.0.1:{}/v1/chat/completions",
                    proxy.port
                ))
                .bearer_auth(&proxy.token)
                .header(marks::HOME_HEADER, "/d/hermes-code-run_elsewhere")
                .header(marks::HEADER, "20261116_999999_000000")
                .json(&serde_json::json!({
                    "model": "not-a-tee-model",
                    "messages": [{"role": "user", "content": "the conversation, rephrased"}],
                }))
                .send()
                .await
                .unwrap()
                .status()
        });
        assert_eq!(status, 403, "{home}: a request went out of the TEE");
    }
    marks::forget(&[compression, own]);
}

/// Counter-audit Q4 (fourth pass): under the start lock, a start is refused
/// when the chat's record no longer names its run or folder, or its Code
/// mode is stopping.
#[test]
fn a_start_is_refused_when_its_run_changed_while_it_waited() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().to_path_buf();
    let session = "20261116_161000_5709a3";
    let folder = PathBuf::from("/p/project");
    crate::code_review::write_timeline_record_for_tests(&data, session, "run_a1", &folder);
    assert!(still_wanted(data.clone(), session, "run_a1".into(), folder.clone()).is_ok());
    assert!(still_wanted(data.clone(), session, "run_b2".into(), folder.clone()).is_err());
    assert!(still_wanted(
        data.clone(),
        session,
        "run_a1".into(),
        PathBuf::from("/p/other")
    )
    .is_err());
    let _stopping = stopping(session);
    assert!(still_wanted(data, session, "run_a1".into(), folder).is_err());
}

/// Counter-audit M-1 (fourth pass): a secret mark of a Code mode run is
/// filed in the home the app made for it.
#[test]
fn a_runs_home_is_the_apps_to_say() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let session = "20261116_161500_5709a4";
    assert!(register(session, ended_runtime(&rt, "run_c4"), true).is_ok());
    assert_eq!(
        home_of_run("run_c4").as_deref(),
        Some("/d/hermes-code-run_c4")
    );
    assert_eq!(home_of_run("run_zz"), None);
    assert!(lock(&RUNTIMES).remove(session).is_some());
}

/// Lot C6.2, pass 2: a run's runtime waits 45 minutes on an approval only
/// when the run is supervised (this desk accepted a phone's key); any other
/// keeps the runtime's own wait, as the shared runtime does.
#[test]
fn only_a_supervised_runs_runtime_waits_for_the_phone() {
    let render = |supervised: bool| {
        render_config(
            Path::new("/d/hermes-code-run_ab"),
            "kimi-k2-7-code",
            4321,
            "run-token",
            None,
            "",
            false,
            false,
            supervised,
        )
    };
    let waits = |config: &str| -> Option<i64> {
        let parsed: serde_yaml::Value = serde_yaml::from_str(config).unwrap();
        assert_eq!(parsed["approvals"]["mode"], "manual");
        assert_eq!(parsed["approvals"]["cron_mode"], "deny");
        parsed["approvals"]["timeout"].as_i64()
    };
    assert_eq!(
        waits(&render(true)),
        Some(crate::code::approvals::APPROVAL_WAIT_SECONDS)
    );
    assert_eq!(waits(&render(false)), None);
    let shared = super::super::render_hermes_config(
        "glm",
        "http://127.0.0.1:1/v1",
        "t",
        "web",
        &[],
        None,
        None,
        None,
        None,
        None,
    );
    assert_eq!(
        waits(&shared),
        None,
        "the shared runtime keeps its own wait"
    );
}

/// Lot C6.4: a Code mode run's sandbox mark comes from the launch itself.
/// A runtime spawned as `sandbox-exec -f <profile>` (a real Seatbelt
/// launch here) is marked jailed; any other launch is undecided, never
/// jailed by default.
#[cfg(target_os = "macos")]
#[test]
fn a_runs_mark_is_read_from_the_launch_that_jailed_it() {
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("probe.sb");
    std::fs::write(&profile, "(version 1)\n(allow default)\n").unwrap();
    let mut cmd = std::process::Command::new(super::super::SANDBOX_EXEC_PATH);
    cmd.arg("-f").arg(&profile).arg("/usr/bin/true");
    let status = cmd.status().unwrap();
    assert!(
        status.success(),
        "Seatbelt applied the profile and ran the program"
    );
    let args: Vec<std::ffi::OsString> = cmd.get_args().map(ToOwned::to_owned).collect();
    assert_eq!(launch_mark(cmd.get_program(), &args, true), Some(true));
    // Not spawned, not sandbox-exec, no profile, or a profile not there:
    // undecided.
    assert_eq!(launch_mark(cmd.get_program(), &args, false), None);
    assert_eq!(
        launch_mark(std::ffi::OsStr::new("/usr/bin/true"), &args, true),
        None
    );
    let without: Vec<std::ffi::OsString> = vec!["/usr/bin/true".into()];
    assert_eq!(launch_mark(cmd.get_program(), &without, true), None);
    let gone: Vec<std::ffi::OsString> = vec![
        "-f".into(),
        dir.path().join("absent.sb").into(),
        "/usr/bin/true".into(),
    ];
    assert_eq!(launch_mark(cmd.get_program(), &gone, true), None);
}

/// Lot C6.4: a run in the shared runtime is marked unrestricted when that
/// runtime is (no jail on the machine, or Full mode), undecided otherwise.
#[test]
fn a_run_in_an_unrestricted_runtime_is_marked_without_a_sandbox() {
    use crate::code_review::CodeRecord;
    let run = CodeRecord::Timeline {
        run_id: "run_0192f4a1b2c37d4e8f9a0b1c2d3e4f5b".into(),
        folder: std::path::PathBuf::from("/w"),
    };
    assert_eq!(
        mode_runtime_mark(&run, false, false, Home::Unknown),
        Some(false)
    );
    assert_eq!(
        mode_runtime_mark(&run, true, true, Home::Unrestricted),
        Some(false)
    );
    assert_eq!(mode_runtime_mark(&run, true, true, Home::Sandboxed), None);
    assert_eq!(
        mode_runtime_mark(&run, true, false, Home::Unrestricted),
        None
    );
    assert_eq!(
        mode_runtime_mark(&CodeRecord::Off, false, false, Home::Unknown),
        None
    );
}

/// Lot C6.4: the mark reaches the run's mirror; nothing is written for an
/// undecided launch, which stays unknown.
#[tokio::test]
async fn a_runs_mark_reaches_its_mirror_or_stays_unknown() {
    let data = tempfile::tempdir().unwrap();
    let pool = crate::code::runs::open_pool(data.path()).await.unwrap();
    for (run, mark) in [
        ("run_0192f4a1b2c37d4e8f9a0b1c2d3e4f5c", Some(false)),
        ("run_0192f4a1b2c37d4e8f9a0b1c2d3e4f5d", Some(true)),
        ("run_0192f4a1b2c37d4e8f9a0b1c2d3e4f5e", None),
    ] {
        crate::code::runs::create(
            &pool,
            &crate::code::runs::NewRun {
                id: run,
                folder: "/w/app",
                session_id: None,
                engine: "hermes",
                mode: "build",
                model: None,
                budget_usd: None,
                source: crate::code::runs::Source::App,
            },
        )
        .await
        .unwrap();
        write_mark(&pool, run, mark).await;
        let mirror = crate::code::mirror::list(&pool)
            .await
            .unwrap()
            .into_iter()
            .find(|m| m.run_id == run);
        // A run of the app without a chat has no mirror (fails closed);
        // its row says the mark.
        let row: Option<i64> = {
            use sqlx::row::Row as _;
            sqlx::query::query("SELECT sandboxed FROM code_runs WHERE id=?1")
                .bind(run)
                .fetch_one(&pool)
                .await
                .unwrap()
                .get("sandboxed")
        };
        assert_eq!(row.map(|flag| flag == 1), mark, "{run}");
        if let Some(mirror) = mirror {
            assert_eq!(mirror.sandboxed, mark, "{run}");
        }
    }
}

/// A team's turns count with the chats' runtimes, in both directions
/// (lot C7.6, pass 2): a chat never starts on the place a team's turn holds,
/// and a team's turn never takes the last place of the chats.
#[test]
fn the_teams_runtimes_and_the_chats_are_counted_together() {
    assert!(chat_admits(0, 0));
    assert!(chat_admits(0, MAX_TEAM_RUNTIMES));
    assert!(!chat_admits(
        MAX_CODE_RUNTIMES - MAX_TEAM_RUNTIMES,
        MAX_TEAM_RUNTIMES
    ));
    assert!(!chat_admits(MAX_CODE_RUNTIMES, 0));
    assert!(team_admits(0, 0));
    assert!(!team_admits(0, MAX_TEAM_RUNTIMES), "the team's own limit");
    assert!(
        !team_admits(MAX_CODE_RUNTIMES, 0),
        "the chats already hold every place"
    );
    const {
        assert!(
            MAX_TEAM_RUNTIMES < MAX_CODE_RUNTIMES,
            "a place is left to a chat"
        )
    };
}

// --- The places, through the code that gives them (lot C7.6, pass 3) -------------------

/// The team's cap is ONE, in value: a team that took both places would leave
/// a chat in Code mode none. The constants are compared with numbers, and the
/// real taking is counted, never compared with the constant it came from.
#[tokio::test]
async fn a_team_takes_one_place_of_two_and_never_the_chats_last() {
    let _places = TEST_PLACES.lock().await;
    assert_eq!(MAX_CODE_RUNTIMES, 2);
    assert_eq!(MAX_TEAM_RUNTIMES, 1);
    let first = take_team_place().await;
    assert!(first.is_some(), "the first place is the team's");
    assert_eq!(team_runtimes(), 1);
    assert!(!team_has_place(), "the team holds its one place");
    assert!(
        take_team_place().await.is_none(),
        "a second turn waits: the other place is the chats'"
    );
    drop(first);
    assert_eq!(team_runtimes(), 0);
    assert!(team_has_place());
}

/// A team's turn takes its place under the lock a chat's start holds: while a
/// start is in progress it waits for it, so the two never both take the last.
#[tokio::test]
async fn a_teams_place_is_taken_under_the_start_lock_of_the_chats() {
    let _places = TEST_PLACES.lock().await;
    let starting = start_lock().await;
    let waiting =
        tokio::time::timeout(std::time::Duration::from_millis(200), take_team_place()).await;
    assert!(
        waiting.is_err(),
        "the place was taken during a chat's start"
    );
    drop(starting);
    assert!(take_team_place().await.is_some());
}

/// The chats count against a team's turn, and the team's turn against a
/// chat, through the real registry of runtimes.
#[test]
fn the_chats_and_the_teams_turns_hold_the_places_together() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _places = TEST_PLACES.blocking_lock();
    let (one, two) = ("20261203_000000_aaaa01", "20261203_000000_aaaa02");
    lock(&RUNTIMES).insert(one.into(), running_runtime(&rt, "run_p1"));
    // One chat and no turn: a team's turn has the other place.
    assert!(chat_start_admitted().is_ok());
    let taken = rt.block_on(take_team_place());
    assert!(taken.is_some(), "one chat leaves the team its place");
    // One chat and one turn: no chat may start, and the refusal names the
    // team, which is who holds the place.
    let refused = chat_start_admitted().unwrap_err();
    assert_eq!(refused.code, "code_runtime_limit");
    assert!(refused.message.contains("team"), "{}", refused.message);
    drop(taken);
    // Two chats: no turn has a place, and the refusal is the chats' own.
    lock(&RUNTIMES).insert(two.into(), running_runtime(&rt, "run_p2"));
    assert!(!team_has_place());
    assert!(rt.block_on(take_team_place()).is_none());
    let refused = chat_start_admitted().unwrap_err();
    assert!(
        refused.message.starts_with("Two chats in Code mode"),
        "{}",
        refused.message
    );
    assert_eq!(places(), (2, 0));
    stop_running(one);
    stop_running(two);
}
