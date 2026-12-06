//! An engine run end to end (lot C4.3, second pass, the audit's M1, M2 and
//! M3): `subrosa-code run --engine claude-code` with its real jail, egress
//! proxy and passthrough, a fake Carpe Diem on the loopback (this file),
//! and a fake ACP agent (`fixtures/acp_fake_agent.mjs`) in place of Claude
//! Code's adapter. Free: no model, no network.
//!
//! - a mode switch in the middle of a turn stops the run, and the
//!   permission asked after it is never granted (A1, `bypassPermissions`
//!   and `acceptEdits` alike);
//! - a session the folder opened in another mode is set back, or the run
//!   does not start (M1);
//! - the engine's environment holds every switch and no credential (A4);
//! - a project's `PreToolUse` hook that refuses wins over the rules (A8);
//! - a permission asked during the handshake is refused;
//! - a model request offering a tool off the closed list stops the run (E1);
//! - the run's configuration folder is gone after the run;
//! - SIGKILL to the CLI leaves nothing alive of an engine that ignores the
//!   end of its input, children of every kind included (M3).
//! - a stop signal (SIGTERM, SIGINT) in the middle of a turn ends the run
//!   through its own stop path, which settles its provenance journal: no
//!   follow mark left, no loss counted (lot C8.2, third pass, N1).
//!
//! Ignored by default: it needs `sandbox-exec` and `node`. Run
//! `cargo test --features code-cli --test code_acp_cli -- --ignored --test-threads=1`.
//! The only signals sent: SIGKILL, SIGTERM and SIGINT to the CLI this
//! test started (its exact pid), and SIGKILL to the leftover pids the fake
//! agent reported, each checked to still run the `sleep` it started,
//! should the CLI's watch have missed one (the test then fails).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]
#![cfg(all(feature = "code-cli", target_os = "macos"))]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const MODEL: &str = "claude-haiku-5-5";

/// Model requests the fake operator received (none should: the fake agent
/// sends only requests the passthrough refuses).
static MESSAGES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A fake operator: the catalog, the prices and a balance, nothing else.
fn fake_operator() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                if reader.read_line(&mut first).is_err() {
                    return;
                }
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                }
                let path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
                if path.contains("/v1/messages") {
                    MESSAGES.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
                let (status, body) = if path.ends_with("/v1/models") {
                    (
                        200,
                        json!({"data": [
                            {"id": MODEL, "carpe_diem_type": "text", "max_completion_tokens": 64000, "context_length": 200000}
                        ]}),
                    )
                } else if path.ends_with("/pricing") {
                    (
                        200,
                        json!({"models": [
                            {"model": MODEL, "inputPrice": 0.05, "outputPrice": 0.25, "cacheInputPrice": 0.005, "cacheWritePrice": 0.0625}
                        ]}),
                    )
                } else if path.ends_with("/v1/credits") {
                    (200, json!({"availableCredits": 100000.0}))
                } else {
                    (404, json!({"error": "no"}))
                };
                let body = body.to_string();
                let mut stream = stream;
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    port
}

fn node() -> PathBuf {
    if let Some(node) = std::env::var_os("SUBROSA_NODE").filter(|n| !n.is_empty()) {
        return PathBuf::from(node);
    }
    std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|dir| dir.join("node"))
        .find(|candidate| candidate.is_file())
        .expect("node on PATH")
}

struct Case {
    base: PathBuf,
    work: PathBuf,
    data: PathBuf,
}

impl Drop for Case {
    fn drop(&mut self) {
        // Kept for a developer who asked (the session's own switch).
        if std::env::var_os("SUBROSA_ACP_KEEP_SESSION").is_none() {
            let _ = std::fs::remove_dir_all(&self.base);
        }
    }
}

/// A fresh case: its home (with the fake operator's address), its data
/// and working folders, the fake adapter, and the agent's script.
fn case(name: &str, script: &Value) -> Case {
    let base = PathBuf::from(std::env::var_os("HOME").unwrap())
        .join("Library/Caches/subrosa-e2e")
        .join(format!("acp-{name}"));
    let _ = std::fs::remove_dir_all(&base);
    let work = base.join("project");
    let data = base.join("data");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(work.join("a.txt"), "alpha\n").unwrap();
    std::fs::write(work.join(".acp-script.json"), script.to_string()).unwrap();
    let adapter = base.join("adapter");
    std::fs::create_dir_all(adapter.join("dist")).unwrap();
    std::fs::write(
        adapter.join("package.json"),
        r#"{"name":"@agentclientprotocol/claude-agent-acp","version":"0.107.0","type":"module"}"#,
    )
    .unwrap();
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/acp_fake_agent.mjs");
    std::fs::write(
        adapter.join("dist/index.js"),
        format!(
            "await import({:?});\n",
            format!("file://{}", fixture.display())
        ),
    )
    .unwrap();
    Case {
        base: base.clone(),
        work: work.canonicalize().unwrap(),
        data,
    }
}

fn command(case: &Case, port: u16, extra: &[&str]) -> Command {
    let home = home_of(case, port);
    let node = node();
    // A copy of the binary may be named (the shared target is rebuilt by
    // other lots between a build and a run).
    let binary = std::env::var_os("SUBROSA_CODE_BIN")
        .filter(|path| !path.is_empty())
        .map_or_else(
            || PathBuf::from(env!("CARGO_BIN_EXE_subrosa-code")),
            PathBuf::from,
        );
    let mut command = Command::new(binary);
    command
        .args(["run", "--engine", "claude-code", "--dir"])
        .arg(&case.work)
        .args(["--model", MODEL, "--budget", "0.50", "--trust-folder"])
        .arg("--data-dir")
        .arg(&case.data)
        .args(extra)
        .args(["--prompt", "Do the task."])
        .env_clear()
        .env("HOME", &home)
        .env(
            "PATH",
            format!(
                "{}:/usr/bin:/bin:/usr/sbin:/sbin",
                node.parent().unwrap().display()
            ),
        )
        .env("TMPDIR", "/tmp/srx")
        .env("USER", std::env::var_os("USER").unwrap_or_default())
        .env("SUBROSA_DEV_API_KEY", format!("cdm_{}", "0e2e".repeat(8)))
        .env("SUBROSA_CLAUDE_AGENT_ACP", case.base.join("adapter"))
        .env("SUBROSA_NODE", &node)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let _ = std::fs::create_dir_all("/tmp/srx");
    command
}

/// Waits for `child` at most `limit`, then kills it (its exact pid).
fn wait(mut child: Child, limit: Duration) -> (Option<i32>, String, String) {
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status.code();
        }
        if started.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let mut out = String::new();
    let mut err = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        let _ = stdout.read_to_string(&mut out);
    }
    if let Some(mut stderr) = child.stderr.take() {
        let _ = stderr.read_to_string(&mut err);
    }
    (status, out, err)
}

fn run(case: &Case, extra: &[&str]) -> (Option<i32>, Vec<Value>, Value, String) {
    let port = fake_operator();
    let child = command(case, port, extra).spawn().unwrap();
    let (code, out, err) = wait(child, Duration::from_secs(120));
    let events = out
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let seen = std::fs::read_to_string(case.work.join(".acp-seen.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null);
    (code, events, seen, err)
}

fn run_id(events: &[Value]) -> String {
    events[0]["run_id"].as_str().unwrap().to_string()
}

fn granted(seen: &Value, command: &str) -> Option<String> {
    seen.pointer(&format!("/asks/{command}/outcome/optionId"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// A1: a switch to `bypassPermissions` (or any other mode) in the middle
/// of a turn stops the run, and the permission asked after it is never
/// granted.
#[test]
#[ignore = "needs sandbox-exec and node"]
fn a_mode_switch_mid_turn_stops_the_run_before_any_grant() {
    for mode in ["bypassPermissions", "acceptEdits"] {
        let case = case(
            &format!("switch-{mode}"),
            &json!({"before_ask_mode": mode, "ask": "ls"}),
        );
        let (code, _, seen, err) = run(&case, &["--approvals", "once"]);
        assert_eq!(code, Some(1), "{mode}: {err}");
        assert!(err.contains("which Sub Rosa"), "{mode}: {err}");
        assert_eq!(granted(&seen, "ls").as_deref(), None, "{mode}: {seen}");
    }
}

/// M1: a session the folder opened in another mode is set back to the
/// default, checked; refused, the run does not start.
#[test]
#[ignore = "needs sandbox-exec and node"]
fn a_session_opened_in_another_mode_is_set_back_or_refused() {
    let case_ok = case(
        "mode-set-back",
        &json!({"open_mode": "acceptEdits", "set_mode": "accept", "ask": "ls"}),
    );
    let (code, _, seen, err) = run(&case_ok, &["--approvals", "deny"]);
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(seen["set_mode"]["modeId"], "default");
    assert_eq!(granted(&seen, "ls").as_deref(), Some("once"));

    // P2-B3 (B1): a session that says no mode does not start a turn.
    let case_none = case("mode-none", &json!({"open_mode": "none", "ask": "ls"}));
    let (code, _, seen, err) = run(&case_none, &["--approvals", "once"]);
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("did not say which mode"), "{err}");
    assert!(seen.get("env").is_none(), "no prompt was sent: {seen}");

    let case_no = case(
        "mode-refused",
        &json!({"open_mode": "plan", "set_mode": "refuse", "ask": "ls"}),
    );
    let (code, _, seen, err) = run(&case_no, &["--approvals", "once"]);
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("default mode"), "{err}");
    assert!(seen.get("env").is_none(), "no prompt was sent: {seen}");
}

/// A4 and the closed environment: every switch, the run's token, no
/// credential of the person's, no key; the configuration folder gone.
#[test]
#[ignore = "needs sandbox-exec and node"]
fn the_engine_runs_with_its_switches_and_no_credential() {
    let case = case("env", &json!({}));
    let (code, events, seen, err) = run(&case, &["--approvals", "deny"]);
    assert_eq!(code, Some(0), "{err}");
    let env = seen["env"].as_object().unwrap();
    for name in [
        "DISABLE_TELEMETRY",
        "DISABLE_ERROR_REPORTING",
        "DISABLE_AUTOUPDATER",
        "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC",
        "CLAUDE_CODE_DISABLE_CRON",
        "CLAUDE_CODE_DISABLE_WORKFLOWS",
    ] {
        assert_eq!(env.get(name).and_then(Value::as_str), Some("1"), "{name}");
    }
    for name in [
        "ANTHROPIC_API_KEY",
        "CLAUDE_CODE_OAUTH_TOKEN",
        "SUBROSA_DEV_API_KEY",
        "CARPE_DIEM_API_KEY",
    ] {
        assert!(!env.contains_key(name), "{name}");
    }
    assert!(!env.values().any(|value| value == "HOLDS_A_CDM_KEY"));
    assert!(env.contains_key("ANTHROPIC_AUTH_TOKEN"));
    // The session's options: the closed list of tools, no settings read.
    let options = &seen["meta"]["claudeCode"]["options"];
    assert_eq!(
        options["tools"],
        json!(["Bash", "Read", "Edit", "Write", "NotebookEdit", "Agent"])
    );
    assert_eq!(options["settingSources"], json!([]));
    let config = case
        .data
        .join("code-cli/claude-code/sessions/claude")
        .join(run_id(&events));
    assert!(!config.exists(), "the run's configuration folder is gone");
}

/// A8: a project's hook that refuses wins over rules that allow; without
/// it, the same command is allowed.
#[test]
#[ignore = "needs sandbox-exec and node"]
fn a_project_hook_that_refuses_wins() {
    let case = case("hook", &json!({"ask": "ls"}));
    std::fs::create_dir_all(case.work.join(".claude")).unwrap();
    std::fs::write(
        case.work.join(".claude/settings.json"),
        json!({"hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "exit 2"}]}]}})
            .to_string(),
    )
    .unwrap();
    let (code, _, seen, err) = run(&case, &["--approvals", "once"]);
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(granted(&seen, "ls").as_deref(), Some("no"), "{seen}");
    // The provenance journal holds the rules', the hooks' and the engine's
    // decisions (lot C8.2, second pass, M4): the hook refused, the engine
    // was answered no.
    let decided = permissions(&case);
    assert!(
        decided
            .iter()
            .any(|b| b["judge"] == "hooks" && b["action"] == "deny"),
        "{decided:?}"
    );
    assert!(
        decided
            .iter()
            .any(|b| b["judge"] == "engine" && b["action"] == "deny"),
        "{decided:?}"
    );

    let plain = self::case("no-hook", &json!({"ask": "ls"}));
    let (_, _, seen, _) = run(&plain, &["--approvals", "deny"]);
    assert_eq!(granted(&seen, "ls").as_deref(), Some("once"), "{seen}");
    // One permission asked, one `engine` line, and the rules' decision.
    let decided = permissions(&plain);
    assert_eq!(
        decided.iter().filter(|b| b["judge"] == "engine").count(),
        1,
        "{decided:?}"
    );
    assert!(decided
        .iter()
        .any(|b| b["judge"] == "engine" && b["action"] == "allow"));
    assert!(decided.iter().any(|b| b["judge"] == "rules"));
}

/// The bodies of the `permission` lines of the case's runs' journals.
fn permissions(case: &Case) -> Vec<Value> {
    let out = Command::new("/usr/bin/sqlite3")
        .arg(case.data.join("notes.sqlite3"))
        .arg("SELECT body FROM code_run_events WHERE type = 'permission' ORDER BY run_id, seq")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

/// E1: a model request that offers a tool off the run's closed list is
/// refused by the passthrough, and the run stops on it before the
/// permission that follows is granted.
#[test]
#[ignore = "needs sandbox-exec and node"]
fn a_tool_off_the_list_stops_the_run() {
    let case = case(
        "offer-tool",
        &json!({"offer_tool": "CronCreate", "ask": "ls"}),
    );
    let (code, _, seen, err) = run(&case, &["--approvals", "once"]);
    // The fake agent records the passthrough's 400 once its answer is
    // back; the run may stop the agent before (the refusal closes the run,
    // which cancels the session: the full gate of the merge of C8.1 saw it
    // once). Then only the cancel is recorded, and the refusal is read on
    // the run's own account below.
    assert!(
        seen["offer_status"] == 400
            || (seen["offer_status"].is_null() && seen["cancelled"] == true),
        "{seen}"
    );
    // P2-B1: the token is closed at the first refusal; the next request,
    // sent at once, is refused (401) or finds the run already stopped,
    // and never reaches the operator; the run ends failed.
    assert!(
        seen["after_status"].is_null() || seen["after_status"] == 401,
        "{seen}"
    );
    assert_eq!(
        MESSAGES.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "no model request reached the operator"
    );
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("tool this run does not allow"), "{err}");
    assert_eq!(granted(&seen, "ls").as_deref(), None, "{seen}");
}

/// A permission asked before the session opened is refused.
#[test]
#[ignore = "needs sandbox-exec and node"]
fn a_permission_asked_during_the_handshake_is_refused() {
    let case = case("handshake", &json!({"ask_during_handshake": true}));
    let (code, _, seen, err) = run(&case, &["--approvals", "once"]);
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(seen["handshake"]["outcome"]["outcome"], "cancelled");
}

fn command_of(pid: u32) -> Option<String> {
    let out = Command::new("/bin/ps")
        .args(["-o", "command=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// M3: SIGKILL to the CLI, an engine that ignores the end of its input
/// and leaves a child, a detached child, a double fork and a nohup: none
/// of them is alive a few seconds later.
#[test]
#[ignore = "needs sandbox-exec and node"]
fn nothing_of_the_engine_survives_the_cli() {
    let case = case("survive", &json!({"survive": true}));
    let port = fake_operator();
    let mut cli = command(&case, port, &["--approvals", "deny"])
        .spawn()
        .unwrap();
    let seen_path = case.work.join(".acp-seen.json");
    let started = Instant::now();
    let children: Vec<u32> = loop {
        let seen: Option<Value> = std::fs::read_to_string(&seen_path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok());
        if let Some(seen) = seen.as_ref().filter(|seen| seen["children"].is_array()) {
            break seen["children"]
                .as_array()
                .unwrap()
                .iter()
                .chain(std::iter::once(&seen["agent"]))
                .filter_map(Value::as_u64)
                .map(|pid| pid as u32)
                .collect();
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the fake agent never started its children"
        );
        std::thread::sleep(Duration::from_millis(200));
    };
    std::thread::sleep(Duration::from_millis(500));
    let mut tracked: Vec<(u32, String)> = Vec::new();
    for pid in children.iter().copied().chain(
        std::fs::read_to_string(case.work.join(".acp-double.pid"))
            .ok()
            .and_then(|text| text.trim().parse::<u32>().ok()),
    ) {
        if let Some(command) = command_of(pid) {
            tracked.push((pid, command));
        }
    }
    assert!(
        tracked
            .iter()
            .filter(|(_, command)| command.contains("sleep 30"))
            .count()
            >= 4,
        "{tracked:?}"
    );
    // The CLI this test started, by its exact pid.
    cli.kill().unwrap();
    let _ = cli.wait();
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut alive: Vec<(u32, String)> = tracked.clone();
    while !alive.is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(250));
        alive.retain(|(pid, command)| command_of(*pid).as_deref() == Some(command.as_str()));
    }
    // A survivor is the test's own: stopped by its exact pid (a `sleep`
    // or the fake agent's `node` it reported), and the test fails.
    for (pid, command) in &alive {
        let ours = command.contains("sleep 30") || command.contains("node");
        if ours && command_of(*pid).as_deref() == Some(command.as_str()) {
            let _ = Command::new("/bin/kill")
                .args(["-KILL", &pid.to_string()])
                .status();
        }
    }
    assert!(alive.is_empty(), "alive after the CLI died: {alive:?}");
}

/// The answer `sqlite3` gives to `sql` on the case's database. It waits
/// for a write of the CLI in flight (`.timeout`), and a failure is said,
/// never read as an empty answer (the full gate of the merge of C8.1 read
/// "" once, the database locked by the run's own journal).
fn sql(case: &Case, sql: &str) -> String {
    let out = Command::new("/usr/bin/sqlite3")
        .args(["-cmd", ".timeout 10000"])
        .arg(case.data.join("notes.sqlite3"))
        .arg(sql)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "sqlite3 failed on {sql}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// N1 (lot C8.2, third pass): SIGTERM, then SIGINT, to the CLI in the
/// middle of a turn that never ends on its own. The run stops through its
/// own stop path, which settles its journal: no follow mark is left and
/// no loss is counted, so the run is not taken for one whose follower
/// died.
#[test]
#[ignore = "needs sandbox-exec and node"]
fn a_run_stopped_by_a_signal_settles_its_journal() {
    for (name, signal) in [("stop-term", "-TERM"), ("stop-int", "-INT")] {
        let case = case(name, &json!({"hang": true}));
        let port = fake_operator();
        let cli = command(&case, port, &["--approvals", "deny"])
            .spawn()
            .unwrap();
        let seen_path = case.work.join(".acp-seen.json");
        let started = Instant::now();
        loop {
            let seen: Option<Value> = std::fs::read_to_string(&seen_path)
                .ok()
                .and_then(|text| serde_json::from_str(&text).ok());
            if seen.is_some_and(|seen| seen["hanging"] == true) {
                break;
            }
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "the turn never started"
            );
            std::thread::sleep(Duration::from_millis(200));
        }
        let follows = sql(&case, "SELECT COUNT(*) FROM code_run_event_follows");
        assert_eq!(follows, "1", "{name}: the run is followed while it works");
        // The signal, to the CLI this test started, by its exact pid.
        let sent = Command::new("/bin/kill")
            .args([signal, &cli.id().to_string()])
            .status()
            .unwrap();
        assert!(sent.success());
        let (code, _, err) = wait(cli, Duration::from_secs(90));
        assert_eq!(code, Some(130), "{name}: {err}");
        assert_eq!(
            sql(&case, "SELECT COUNT(*) FROM code_run_event_follows"),
            "0",
            "{name}: no follow mark left: {err}"
        );
        assert_eq!(
            sql(
                &case,
                "SELECT COALESCE(SUM(lost), 0) FROM code_run_event_losses"
            ),
            "0",
            "{name}: nothing lost"
        );
    }
}

/// Lot C8.2 merged with C8.7: an editor session writes its run's
/// provenance journal as a CLI run does. `subrosa-code acp` (the facade
/// and a real session process, jail, egress proxy and code service) with
/// this file's fake operator, the played backend
/// (`fixtures/code_guard_backend.py`) and, in place of the runtime's ACP
/// server (`JUNE_HERMES_COMMAND`), the fake that speaks its lines
/// (`fixtures/acp_engine_fake_session.py`, prompt `fix`: Python, as the
/// runtime is, because the runtime's jail does not run node). One
/// session, one approval the person (this test, as the editor) gives once,
/// one write. The session's process settles its journal; its key came from
/// the environment, so it signs nothing (ADR-0123): the `run_end`
/// checkpoint is then made here with a test key, as the CLI's key would,
/// the note exported by the binary and verified by the third party's
/// verifier (`scripts/provenance_verify.py`). The journal holds the
/// approval as the person's (`approval` resolved `by: user`) and its
/// `permission` line (judge `engine`, `allow`, `by: null`).
#[test]
#[ignore = "needs sandbox-exec and node"]
fn an_editor_sessions_approval_and_write_enter_its_verified_journal() {
    use os_june_lib::code::provenance::{self, format, key::Held};

    let case = case("editor-journal", &json!({}));
    std::fs::write(
        case.work.join("calc.py"),
        "def add(a, b):\n    return a - b\n",
    )
    .unwrap();
    let port = fake_operator();
    let home = home_of(&case, port);
    let node = node();
    // The runtime's ACP server, played, with the app's real plugin beside
    // it: it presents itself to the code service as the real one does.
    let runtime = played_runtime(&case, true);
    let backend =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/code_guard_backend.py");
    let binary = std::env::var_os("SUBROSA_CODE_BIN")
        .filter(|path| !path.is_empty())
        .map_or_else(
            || PathBuf::from(env!("CARGO_BIN_EXE_subrosa-code")),
            PathBuf::from,
        );
    let env = |command: &mut Command| {
        command
            .env_clear()
            .env("HOME", &home)
            .env(
                "PATH",
                format!(
                    "{}:/usr/bin:/bin:/usr/sbin:/sbin",
                    node.parent().unwrap().display()
                ),
            )
            .env("TMPDIR", "/tmp/srx")
            .env("USER", std::env::var_os("USER").unwrap_or_default())
            .env("SUBROSA_DEV_API_KEY", format!("cdm_{}", "0e2e".repeat(8)))
            .env("JUNE_HERMES_COMMAND", &runtime)
            // The played runtime is a script with no interpreter beside it: since
            // 1.97.4 the CLI names none rather than the PATH's, so a debug build
            // is told the one the played servers run on.
            .env("JUNE_HERMES_PYTHON", "/usr/bin/python3")
            .env("SUBROSA_JUNE_API_BIN", &backend)
            .stdin(Stdio::null());
        if let Some(keep) = std::env::var_os("SUBROSA_ACP_KEEP_SESSION") {
            command.env("SUBROSA_ACP_KEEP_SESSION", keep);
        }
    };
    let _ = std::fs::create_dir_all("/tmp/srx");
    // The folder trusted from a terminal, as the person does it.
    let trust = |extra: &[&str]| -> Value {
        let mut command = Command::new(&binary);
        command
            .arg("trust")
            .arg(&case.work)
            .arg("--data-dir")
            .arg(&case.data)
            .args(extra);
        env(&mut command);
        let output = command.output().unwrap();
        assert!(output.status.success(), "trust: {output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let fingerprint = trust(&[])["fingerprint"].as_str().unwrap().to_string();
    assert_eq!(trust(&["--fingerprint", &fingerprint])["state"], "trusted");

    // The editor.
    let mut command = Command::new(&binary);
    command
        .args(["acp", "--model", MODEL, "--budget", "0.50", "--data-dir"])
        .arg(&case.data);
    env(&mut command);
    let mut facade = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut to_facade = facade.stdin.take().unwrap();
    let (lines_tx, lines) = std::sync::mpsc::channel::<Value>();
    let stdout = facade.stdout.take().unwrap();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Ok(value) = serde_json::from_str(&line) {
                if lines_tx.send(value).is_err() {
                    break;
                }
            }
        }
    });
    // It owns the facade's input: dropping it is the editor closing.
    let mut send = move |value: &Value| {
        to_facade
            .write_all(format!("{value}\n").as_bytes())
            .unwrap();
        to_facade.flush().unwrap();
    };
    let until = |what: &str, wanted: &dyn Fn(&Value) -> bool| -> Value {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match lines.recv_timeout(left) {
                Ok(value) if wanted(&value) => return value,
                Ok(_) => {}
                Err(_) => panic!("never came: {what}\n{}", session_logs(&case)),
            }
        }
    };
    send(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": 1, "clientCapabilities": {}}}));
    until("initialize", &|v| v["id"] == 1);
    send(&json!({"jsonrpc": "2.0", "id": 2, "method": "session/new",
        "params": {"cwd": case.work, "mcpServers": []}}));
    let opened = until("session/new", &|v| v["id"] == 2);
    let session = opened["result"]["sessionId"]
        .as_str()
        .unwrap_or_else(|| panic!("no session: {opened}\n{}", session_logs(&case)))
        .to_string();
    send(
        &json!({"jsonrpc": "2.0", "id": 3, "method": "session/prompt",
        "params": {"sessionId": session, "prompt": [{"type": "text", "text": "fix"}]}}),
    );
    let asked = until("the approval", &|v| {
        v["method"] == "session/request_permission"
    });
    send(&json!({"jsonrpc": "2.0", "id": asked["id"],
        "result": {"outcome": {"outcome": "selected", "optionId": "allow_once"}}}));
    let answered = until("the turn's end", &|v| v["id"] == 3);
    assert_eq!(answered["result"]["stopReason"], "end_turn", "{answered}");
    drop(send);
    let (code, _, err) = wait(facade, Duration::from_secs(120));
    assert_eq!(code, Some(0), "{err}\n{}", session_logs(&case));
    assert_eq!(
        std::fs::read_to_string(case.work.join("calc.py")).unwrap(),
        "def add(a, b):\n    return a + b\n",
        "the approved edit was written"
    );

    // The session's process settled its journal and, its key handed to it,
    // signed nothing.
    let run_id = sql(&case, "SELECT DISTINCT run_id FROM code_run_events");
    assert!(format::is_run_id(&run_id), "one run: {run_id:?}");
    assert_eq!(
        sql(&case, "SELECT COUNT(*) FROM code_run_event_follows"),
        "0"
    );
    assert_eq!(
        sql(
            &case,
            "SELECT COALESCE(SUM(lost), 0) FROM code_run_event_losses"
        ),
        "0"
    );
    assert_eq!(
        sql(
            &case,
            "SELECT COUNT(*) FROM code_run_events WHERE type = 'checkpoint'"
        ),
        "0"
    );
    // The checkpoint a key from the keychain would have made.
    let key: &'static Held = Box::leak(Box::new(Held::from_seed([0x5a; 32])));
    tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(provenance::close_cli_run_with(
            &case.data, &run_id, true, key, "cli",
        ));
    let mut export = Command::new(&binary);
    export
        .args(["provenance", "export", &run_id, "--data-dir"])
        .arg(&case.data);
    env(&mut export);
    let exported = export.output().unwrap();
    assert!(exported.status.success(), "export: {exported:?}");
    let note = case.base.join("journal.note");
    std::fs::write(&note, &exported.stdout).unwrap();
    let verifier =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../scripts/provenance_verify.py");
    let verified = Command::new("/usr/bin/python3")
        .arg("-I")
        .arg(&verifier)
        .arg(&note)
        .arg("--trusted")
        .arg(case.data.join("code-provenance/keys.json"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let verdict: Value = serde_json::from_slice(&verified.stdout).unwrap_or(Value::Null);
    assert_eq!(verified.status.code(), Some(0), "{verdict} {verified:?}");
    assert_eq!(verdict["verdict"], "verified");

    // What it says of the session.
    let text = String::from_utf8(exported.stdout).unwrap();
    let journal: Vec<Value> = text
        .lines()
        .skip(1)
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let of = |kind: &str| -> Vec<&Value> {
        journal
            .iter()
            .filter(|line| line["type"] == kind)
            .map(|line| &line["body"])
            .collect()
    };
    let permissions = of("permission");
    assert!(
        permissions.iter().any(|body| body["judge"] == "engine"
            && body["action"] == "allow"
            && body["by"].is_null()
            && body["call_key"].is_string()),
        "the person's approval as its permission line: {permissions:?}"
    );
    let approvals = of("approval");
    assert!(
        approvals.iter().any(|body| body["phase"] == "resolved"
            && body["decision"] == "once"
            && body["by"] == "user"),
        "{approvals:?}"
    );
    let writes = of("write");
    assert!(
        writes.iter().any(|body| body["files"]
            .as_array()
            .is_some_and(|files| files.iter().any(|file| file["path"] == "calc.py"))),
        "the approved write: {writes:?}"
    );
    assert!(of("sandbox").iter().all(|body| body["sandboxed"] == true));
}

/// L248: a session whose runtime never presents its plugin to the code
/// service (here a played runtime with no plugin: it did not load) is not
/// opened. Before, the editor was told the session was open and every
/// prompt ran with no rule and no step. Now `session/new` is answered with
/// the reason, and nothing of the session runs. The sibling test above
/// (`an_editor_sessions_approval_and_write_enter_its_verified_journal`) is
/// the control: the same session with the real plugin loaded opens.
#[test]
#[ignore = "needs sandbox-exec and node"]
fn an_editor_session_whose_plugin_never_presented_itself_is_refused() {
    let case = case("editor-unarmed", &json!({}));
    let port = fake_operator();
    let home = home_of(&case, port);
    let node = node();
    let runtime = played_runtime(&case, false);
    let backend =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/code_guard_backend.py");
    let binary = std::env::var_os("SUBROSA_CODE_BIN")
        .filter(|path| !path.is_empty())
        .map_or_else(
            || PathBuf::from(env!("CARGO_BIN_EXE_subrosa-code")),
            PathBuf::from,
        );
    let env = |command: &mut Command| {
        command
            .env_clear()
            .env("HOME", &home)
            .env(
                "PATH",
                format!(
                    "{}:/usr/bin:/bin:/usr/sbin:/sbin",
                    node.parent().unwrap().display()
                ),
            )
            .env("TMPDIR", "/tmp/srx")
            .env("USER", std::env::var_os("USER").unwrap_or_default())
            .env("SUBROSA_DEV_API_KEY", format!("cdm_{}", "0e2e".repeat(8)))
            .env("JUNE_HERMES_COMMAND", &runtime)
            // The played runtime is a script with no interpreter beside it: since
            // 1.97.4 the CLI names none rather than the PATH's, so a debug build
            // is told the one the played servers run on.
            .env("JUNE_HERMES_PYTHON", "/usr/bin/python3")
            .env("SUBROSA_JUNE_API_BIN", &backend)
            .stdin(Stdio::null());
    };
    let _ = std::fs::create_dir_all("/tmp/srx");
    let trust = |extra: &[&str]| -> Value {
        let mut command = Command::new(&binary);
        command
            .arg("trust")
            .arg(&case.work)
            .arg("--data-dir")
            .arg(&case.data)
            .args(extra);
        env(&mut command);
        let output = command.output().unwrap();
        assert!(output.status.success(), "trust: {output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let fingerprint = trust(&[])["fingerprint"].as_str().unwrap().to_string();
    assert_eq!(trust(&["--fingerprint", &fingerprint])["state"], "trusted");

    let mut command = Command::new(&binary);
    command
        .args(["acp", "--model", MODEL, "--budget", "0.50", "--data-dir"])
        .arg(&case.data);
    env(&mut command);
    let mut facade = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut to_facade = facade.stdin.take().unwrap();
    let (lines_tx, lines) = std::sync::mpsc::channel::<Value>();
    let stdout = facade.stdout.take().unwrap();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Ok(value) = serde_json::from_str(&line) {
                if lines_tx.send(value).is_err() {
                    break;
                }
            }
        }
    });
    let mut send = move |value: &Value| {
        to_facade
            .write_all(format!("{value}\n").as_bytes())
            .unwrap();
        to_facade.flush().unwrap();
    };
    let until = |what: &str, wanted: &dyn Fn(&Value) -> bool| -> Value {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match lines.recv_timeout(left) {
                Ok(value) if wanted(&value) => return value,
                Ok(_) => {}
                Err(_) => panic!("never came: {what}\n{}", session_logs(&case)),
            }
        }
    };
    send(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": 1, "clientCapabilities": {}}}));
    until("initialize", &|v| v["id"] == 1);
    send(&json!({"jsonrpc": "2.0", "id": 2, "method": "session/new",
        "params": {"cwd": case.work, "mcpServers": []}}));
    let refused = until("session/new", &|v| v["id"] == 2);
    assert!(
        refused["result"]["sessionId"].is_null(),
        "a runtime whose plugin never presented itself opened a session: {refused}"
    );
    // The facade's own sentence, in the person's language (the machine's
    // locale: not read here), and not the generic "could not open it".
    let message = refused["error"]["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("Sub Rosa")
            && message.chars().count() > 100
            && !message.contains("its log is in the CLI's folder"),
        "the editor is told why: {refused}\n{}",
        session_logs(&case)
    );
    // The session's process ended: the editor can open nothing on it.
    drop(send);
    let (code, _, _) = wait(facade, Duration::from_secs(120));
    assert!(code.is_some(), "the facade ended by itself");
}

/// The runtime's ACP server, played (`fixtures/acp_engine_fake_session.py`),
/// as the script the app starts in place of Hermes. With `plugin`, the
/// app's real code plugin sits beside it and is loaded as Hermes loads it
/// (it presents itself to the code service); without, the played runtime's
/// plugin never loads (L248).
fn played_runtime(case: &Case, plugin: bool) -> PathBuf {
    let runtime = case.base.join("runtime/hermes");
    std::fs::create_dir_all(runtime.parent().unwrap()).unwrap();
    // Copied beside the case: the jail reads the case's folders, wherever
    // the repository is (a mutation copy under /tmp).
    let fixture = case.base.join("runtime/acp_engine_fake_session.py");
    std::fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/acp_engine_fake_session.py"),
        &fixture,
    )
    .unwrap();
    if plugin {
        std::fs::copy(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/hermes/subrosa_code.py"),
            case.base.join("runtime/subrosa_code.py"),
        )
        .unwrap();
    }
    std::fs::write(
        &runtime,
        format!(
            "#!/bin/sh\nexec /usr/bin/python3 -I {:?}\n",
            fixture.display().to_string()
        ),
    )
    .unwrap();
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    runtime
}

/// L248, the other way a code run starts: `subrosa-code run` on the
/// runtime's dashboard. Hermes logs a plugin that fails to load and goes on,
/// so a dashboard that answers its probe is not a ruled runtime. A played
/// dashboard whose plugin never loaded ends the run before the CLI so much
/// as asks for its gateway. (The same start with the real plugin loaded is
/// proved by the editor session's control test above, and by the real
/// runtime on Windows, `code_windows_cli`.)
#[test]
#[ignore = "needs sandbox-exec and node"]
fn a_run_whose_plugin_never_presented_itself_does_not_start() {
    let (code, out, err, seen) = run_on_played_dashboard("run-unarmed");
    assert!(
        code.is_some_and(|code| code != 0),
        "the run must fail: {code:?}\n{out}\n{err}"
    );
    assert!(
        seen.contains("/api/status"),
        "the played runtime answered its probe: {seen:?}\n{out}\n{err}"
    );
    assert!(
        !seen.contains("/api/ws"),
        "a run whose plugin never presented itself reached for its gateway: {seen:?}\n{out}\n{err}"
    );
    // The CLI's own sentence, in the person's language (not read here).
    let said = format!("{out}\n{err}");
    assert!(
        said.contains("Sub Rosa") && !said.contains("gateway could not be reached"),
        "the person is told why: {said}"
    );
}

/// `subrosa-code run` (the runtime's own agent, no engine) on a played
/// dashboard, with or without the app's real plugin beside it. Returns the
/// CLI's exit code, its output and the paths the dashboard was asked.
fn run_on_played_dashboard(name: &str) -> (Option<i32>, String, String, String) {
    let case = case(name, &json!({}));
    let port = fake_operator();
    let home = home_of(&case, port);
    let node = node();
    let runtime = case.base.join("runtime/hermes");
    std::fs::create_dir_all(runtime.parent().unwrap()).unwrap();
    let fixture = case.base.join("runtime/dashboard_played_runtime.pl");
    std::fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/dashboard_played_runtime.pl"),
        &fixture,
    )
    .unwrap();
    std::fs::write(
        &runtime,
        format!(
            "#!/bin/sh\nexec /usr/bin/perl {:?} \"$@\"\n",
            fixture.display().to_string()
        ),
    )
    .unwrap();
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let backend =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/code_guard_backend.py");
    let binary = std::env::var_os("SUBROSA_CODE_BIN")
        .filter(|path| !path.is_empty())
        .map_or_else(
            || PathBuf::from(env!("CARGO_BIN_EXE_subrosa-code")),
            PathBuf::from,
        );
    let _ = std::fs::create_dir_all("/tmp/srx");
    let mut command = Command::new(binary);
    command
        .args(["run", "--dir"])
        .arg(&case.work)
        .args(["--model", MODEL, "--budget", "0.50", "--trust-folder"])
        .arg("--data-dir")
        .arg(&case.data)
        .args(["--prompt", "Do the task."])
        .env_clear()
        .env("HOME", &home)
        .env(
            "PATH",
            format!(
                "{}:/usr/bin:/bin:/usr/sbin:/sbin",
                node.parent().unwrap().display()
            ),
        )
        .env("TMPDIR", "/tmp/srx")
        .env("USER", std::env::var_os("USER").unwrap_or_default())
        .env("SUBROSA_DEV_API_KEY", format!("cdm_{}", "0e2e".repeat(8)))
        .env("JUNE_HERMES_COMMAND", &runtime)
        // The played runtime is a script with no interpreter beside it: since
        // 1.97.4 the CLI names none rather than the PATH's, so a debug build
        // is told the one the played servers run on.
        .env("JUNE_HERMES_PYTHON", "/usr/bin/python3")
        .env("SUBROSA_JUNE_API_BIN", &backend)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = command.spawn().unwrap();
    let (code, out, err) = wait(child, Duration::from_secs(120));
    let mut seen = String::new();
    let mut err = err;
    let mut stack = vec![case.data.clone()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|ext| ext == "log") {
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                // The paths the played dashboard was asked, from its log.
                for line in text.lines() {
                    if let Some(asked) = line.strip_prefix("played dashboard: GET ") {
                        seen.push_str(asked);
                        seen.push('\n');
                    }
                }
                // For a failure's message: what the played runtime said.
                err.push_str(&format!("\n--- {}\n{text}", path.display()));
            }
        }
    }
    (code, out, err, seen)
}

/// What the case's session processes logged (their log beside the CLI's
/// records), for a failure's message.
fn session_logs(case: &Case) -> String {
    let mut out = String::new();
    for entry in std::fs::read_dir(case.data.join("code-cli"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "log") {
            out.push_str(&format!(
                "--- {}\n{}\n",
                path.display(),
                std::fs::read_to_string(&path).unwrap_or_default()
            ));
        }
    }
    out
}

/// The case's home, with the fake operator's address in its settings.
fn home_of(case: &Case, port: u16) -> PathBuf {
    let home = case.base.join("home");
    let config = home.join("Library/Application Support/xyz.carpediem.subrosa");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("carpe-diem.json"),
        json!({"base_url": format!("http://127.0.0.1:{port}/api/operator/v1")}).to_string(),
    )
    .unwrap();
    home
}
