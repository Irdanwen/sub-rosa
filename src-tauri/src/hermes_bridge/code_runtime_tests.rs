//! A Code mode runtime of its own (lot C4.1b): its window cache, its
//! profile's order, and, under the real jail with the pinned runtime and a
//! played model, the P4 gate's measure (no undeclared host in its run's
//! ledger) and the notes refused to its terminal.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use super::*;
use crate::code::egress_proxy::{profile, MemoryLedger, RunEgress, RunProxy};
use crate::hermes_bridge::sandbox_profile::{app_jail_profile, AppJail};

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
        media_gallery: false,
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
    let home = data.join(crate::hermes_bridge::home_split::SANDBOXED_HOME);
    std::fs::create_dir_all(data.join(crate::hermes_bridge::home_split::SHARED_HOME)).unwrap();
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
        media_gallery: false,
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
    assert!(undeclared.is_empty(), "undeclared hosts: {undeclared:?}");
    if !status.success() {
        let log = std::fs::read_to_string(root.join("dashboard.log")).unwrap_or_default();
        let tail: String = log.lines().rev().take(40).collect::<Vec<_>>().join("\n");
        panic!("the Code mode runtime did not live under its profile; log (reversed):\n{tail}");
    }
}

/// The home's config is shaped as trusted only when every runtime it
/// serves is on a trusted folder: a Code mode runtime on a folder not
/// trusted holds back the shared one (its terminal's guarded `PATH`, no
/// language server), and stops holding it back once it is gone.
#[test]
fn a_folder_not_trusted_holds_back_every_runtime_of_the_home() {
    use crate::code::trust::runtime::{
        also_serving, home_trusted, no_longer_serving, others_trusted,
    };
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    assert!(home_trusted(home));
    also_serving(home, "trusted-chat", true);
    assert!(home_trusted(home));
    also_serving(home, "untrusted-chat", false);
    assert!(!others_trusted(home));
    assert!(!home_trusted(home));
    let shaped =
        crate::code::trust::runtime::shape_config(home, "agent:\n  coding_context: focus\n");
    assert!(shaped.contains("coding_context: off"));
    no_longer_serving(home, "untrusted-chat");
    assert!(home_trusted(home));
    no_longer_serving(home, "trusted-chat");
}
