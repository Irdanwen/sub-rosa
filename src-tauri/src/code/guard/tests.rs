//! The run's guards: the rules, their routes through the service, the
//! plugin half in a real Python, and the runtime's own config read by the
//! pinned runtime when it is installed.

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use super::output::{read_full_output, result_file_name};
use super::*;

fn call(session: &str, turn: &str, id: &str, tool: &str, signature: &str) -> Call {
    Call {
        session_id: session.into(),
        lineage: Vec::new(),
        turn_id: turn.into(),
        tool_call_id: id.into(),
        tool_name: tool.into(),
        signature: signature.into(),
    }
}

fn blocked(verdict: &Verdict) -> bool {
    matches!(verdict, Verdict::Block(_))
}

#[test]
fn the_third_identical_call_in_a_row_is_refused_and_said_once() {
    let guard = RunGuard::new("run_loop", Driver::Cli, Some(1.0), 0.0);
    assert_eq!(
        guard.check(&call("s", "t1", "c1", "terminal", "x")),
        Verdict::Allow
    );
    assert_eq!(
        guard.check(&call("s", "t1", "c2", "terminal", "x")),
        Verdict::Allow
    );
    let third = guard.check(&call("s", "t1", "c3", "terminal", "x"));
    let Verdict::Block(message) = &third else {
        panic!("the third identical call ran");
    };
    assert!(message.contains("call number 3 in a row to terminal"));
    assert_eq!(
        guard.drain(),
        vec![CodeEvent::LoopDetected {
            call_id: Some("c3".into()),
            tool: "terminal".into(),
            count: 3,
            rule: IDENTICAL_CALLS.into(),
            stopped: false,
        }]
    );
    assert!(!guard.take_stop());
    // Refused again, said no more, until the agent has gone on for two
    // more: then the turn is to be stopped.
    assert!(blocked(
        &guard.check(&call("s", "t1", "c4", "terminal", "x"))
    ));
    assert!(guard.drain().is_empty());
    assert!(!guard.take_stop());
    assert!(blocked(
        &guard.check(&call("s", "t1", "c5", "terminal", "x"))
    ));
    assert!(guard.take_stop());
    assert!(matches!(
        guard.drain().as_slice(),
        [CodeEvent::LoopDetected {
            count: 5,
            stopped: true,
            ..
        }]
    ));
}

#[test]
fn a_change_in_between_a_new_turn_or_another_session_starts_the_count_again() {
    let guard = RunGuard::new("run_cycle", Driver::Cli, None, 0.0);
    // Run the tests, fix, run the tests: the command is worth running again.
    for (index, (tool, signature)) in [
        ("terminal", "test"),
        ("patch", "fix-1"),
        ("terminal", "test"),
        ("patch", "fix-2"),
        ("terminal", "test"),
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("c{index}");
        assert_eq!(
            guard.check(&call("s", "t1", &id, tool, signature)),
            Verdict::Allow
        );
    }
    // Two in a row, then a new turn: the count starts over.
    assert_eq!(
        guard.check(&call("s", "t1", "a", "read_file", "r")),
        Verdict::Allow
    );
    assert_eq!(
        guard.check(&call("s", "t1", "b", "read_file", "r")),
        Verdict::Allow
    );
    assert_eq!(
        guard.check(&call("s", "t2", "c", "read_file", "r")),
        Verdict::Allow
    );
    // A delegated child counts its own calls.
    assert_eq!(
        guard.check(&call("child", "t2", "d", "read_file", "r")),
        Verdict::Allow
    );
    assert_eq!(
        guard.check(&call("s", "t2", "e", "read_file", "r")),
        Verdict::Allow
    );
    assert!(blocked(&guard.check(&call(
        "s",
        "t2",
        "f",
        "read_file",
        "r"
    ))));
}

#[test]
fn waiting_on_a_process_or_asking_the_person_is_never_a_loop() {
    let guard = RunGuard::new("run_wait", Driver::Cli, None, 0.0);
    for index in 0..6 {
        let id = format!("p{index}");
        assert_eq!(
            guard.check(&call("s", "t", &id, "process", "wait")),
            Verdict::Allow
        );
    }
    assert!(guard.drain().is_empty());
}

#[test]
fn once_the_budget_is_reached_every_call_is_refused_with_the_order_to_conclude() {
    let guard = RunGuard::new("run_budget", Driver::Cli, Some(0.5), 0.0);
    assert_eq!(
        guard.check(&call("s", "t", "c1", "terminal", "a")),
        Verdict::Allow
    );
    guard.reach_budget(0.5021);
    guard.reach_budget(0.6);
    assert_eq!(
        guard.drain(),
        vec![CodeEvent::BudgetReached {
            cost_usd: 0.5021,
            budget_usd: 0.5
        }]
    );
    for index in 1..WRAP_UP_REFUSALS {
        let id = format!("w{index}");
        assert_eq!(
            guard.check(&call("s", "t", &id, "read_file", &id)),
            Verdict::Block(WRAP_UP_MESSAGE.to_string())
        );
        assert!(!guard.take_stop());
    }
    // The agent was told and went on calling tools: the turn is stopped.
    assert!(blocked(&guard.check(&call(
        "child",
        "t",
        "w9",
        "write_file",
        "z"
    ))));
    assert!(guard.take_stop());
    // A new turn on a run past its budget still runs no tool.
    guard.new_turn();
    assert!(blocked(&guard.check(&call(
        "s",
        "t2",
        "n1",
        "read_file",
        "y"
    ))));
    assert!(!guard.take_stop());
}

#[test]
fn a_run_already_past_its_budget_refuses_from_the_start() {
    let guard = RunGuard::new("run_over", Driver::App, Some(1.0), 1.2);
    assert!(guard.wrapping_up());
    assert!(blocked(&guard.check(&call(
        "s",
        "t",
        "c",
        "read_file",
        "a"
    ))));
}

fn kimi() -> Price {
    Price {
        input: 0.6,
        output: 2.5,
        cached_input: Some(0.15),
    }
}

#[test]
fn a_completion_is_priced_with_its_cached_tokens_at_the_cache_rate() {
    let tokens = Tokens {
        prompt: 1_000_000,
        completion: 100_000,
        cached: 800_000,
    };
    // 200k fresh at 0.6, 800k cached at 0.15, 100k out at 2.5.
    let cost = kimi().cost_usd(tokens);
    assert!((cost - (0.12 + 0.12 + 0.25)).abs() < 1e-12, "{cost}");
    let no_cache = Price {
        cached_input: None,
        ..kimi()
    };
    assert!((no_cache.cost_usd(tokens) - (0.6 + 0.25)).abs() < 1e-12);
    // More cached tokens than prompt tokens are not believed.
    let odd = Tokens {
        prompt: 10,
        completion: 0,
        cached: 50,
    };
    assert!((kimi().cost_usd(odd) - 10.0 * 0.15 / 1e6).abs() < 1e-15);
    assert_eq!(
        priced_model("kimi-k2-7-code@reasoning-effort=high"),
        "kimi-k2-7-code"
    );
    assert_eq!(priced_model("glm-5-2"), "glm-5-2");
}

#[test]
fn an_app_run_counts_its_completions_and_stops_tools_at_its_budget() {
    let guard = RunGuard::new("run_app", Driver::App, Some(0.3), 0.1);
    let tokens = Tokens {
        prompt: 100_000,
        completion: 20_000,
        cached: 0,
    };
    // 0.06 + 0.05 = 0.11 a completion.
    guard.record_usage(tokens, Some(&kimi()));
    assert!(!guard.wrapping_up());
    assert!((guard.spent_usd() - 0.21).abs() < 1e-9);
    guard.record_usage(tokens, Some(&kimi()));
    assert!(guard.wrapping_up());
    let events = guard.drain();
    assert!(
        matches!(
            events.as_slice(),
            [
                CodeEvent::Usage { .. },
                CodeEvent::Usage {
                    budget_usd: Some(_),
                    ..
                },
                CodeEvent::BudgetReached { .. }
            ]
        ),
        "{events:?}"
    );
    // Raised: tools run again; lowered under what was spent: refused at once.
    guard.set_budget(1.0);
    assert!(!guard.wrapping_up());
    assert_eq!(
        guard.check(&call("s", "t", "c", "read_file", "a")),
        Verdict::Allow
    );
    guard.set_budget(0.2);
    assert!(guard.wrapping_up());
    assert!(matches!(
        guard.drain().as_slice(),
        [CodeEvent::BudgetReached { .. }]
    ));
}

#[test]
fn a_model_without_a_price_is_said_once_and_never_stops_the_run() {
    let guard = RunGuard::new("run_free", Driver::App, Some(0.01), 0.0);
    let tokens = Tokens {
        prompt: 10_000_000,
        completion: 10_000_000,
        cached: 0,
    };
    guard.record_usage(tokens, None);
    guard.record_usage(tokens, None);
    assert!(guard.unpriced());
    assert!(!guard.wrapping_up());
    assert!(matches!(
        guard.drain().as_slice(),
        [CodeEvent::Error { code: Some(code), recoverable: true, .. }] if code == "budget_unenforceable"
    ));
}

#[test]
fn a_kept_output_and_an_engine_refusal_become_events_once() {
    let guard = RunGuard::new("run_out", Driver::Cli, None, 0.0);
    guard.output_saved("call_1", "/t/hermes-results/call_1.txt", Some(184_220));
    guard.output_saved("call_1", "/t/hermes-results/call_1.txt", Some(184_220));
    guard.output_saved("", "/t/x", None);
    guard.engine_refused("call_2", "read_file", "idempotent_no_progress_block", 2);
    assert_eq!(
        guard.drain(),
        vec![
            CodeEvent::ToolOutputSaved {
                call_id: "call_1".into(),
                path: "/t/hermes-results/call_1.txt".into(),
                chars: Some(184_220),
            },
            CodeEvent::LoopDetected {
                call_id: Some("call_2".into()),
                tool: "read_file".into(),
                count: 2,
                rule: "idempotent_no_progress_block".into(),
                stopped: true,
            }
        ]
    );
}

/// The names the pinned runtime gives (computed with its
/// `_safe_result_filename`, commit 3ef6bbd2).
#[test]
fn the_kept_output_has_the_name_the_runtime_gives_it() {
    for (id, name) in [
        ("call_abc123", "call_abc123.txt"),
        ("toolu_01ABC-def.x", "toolu_01ABC-def.x.txt"),
        ("write_file:0", "write_file_0_503e261e589e.txt"),
        ("../../etc/passwd", "etc_passwd_3754d6cb3a38.txt"),
        ("", "tool_result.txt"),
        (" ", "tool_result_36a9e7f1c95b.txt"),
        ("é", "tool_result_4a99557e4033.txt"),
        ("__x__", "x_a917b03b1e3e.txt"),
        ("call 1/2", "call_1_2_257101a75c7d.txt"),
    ] {
        assert_eq!(result_file_name(id), name, "{id:?}");
    }
    let long = "a".repeat(130);
    assert_eq!(
        result_file_name(&long),
        format!("{}_1e3c4f4750c8.txt", "a".repeat(120))
    );
}

#[cfg(unix)]
#[test]
fn a_kept_output_is_read_confined_and_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let temp = dir.path().canonicalize().unwrap();
    let results = temp.join(super::output::RESULTS_DIR);
    std::fs::create_dir_all(&results).unwrap();
    std::fs::write(results.join("call_1.txt"), "x".repeat(50)).unwrap();
    let whole = read_full_output(&temp, "call_1", 1024).unwrap();
    assert_eq!(whole.text.len(), 50);
    assert!(!whole.truncated);
    let cut = read_full_output(&temp, "call_1", 10).unwrap();
    assert_eq!(cut.text, "x".repeat(10));
    assert!(cut.truncated);
    assert_eq!(read_full_output(&temp, "call_missing", 10), None);
    // A link put in the file's place is not followed.
    let secret = temp.join("secret.txt");
    std::fs::write(&secret, "secret").unwrap();
    std::os::unix::fs::symlink(&secret, results.join("call_2.txt")).unwrap();
    assert_eq!(read_full_output(&temp, "call_2", 1024), None);
    // Nor a link put in the folder's place.
    let elsewhere = tempfile::tempdir().unwrap();
    let other = elsewhere.path().canonicalize().unwrap();
    std::fs::create_dir_all(other.join("real")).unwrap();
    std::fs::write(other.join("real/call_3.txt"), "elsewhere").unwrap();
    std::os::unix::fs::symlink(other.join("real"), other.join(super::output::RESULTS_DIR)).unwrap();
    assert_eq!(read_full_output(&other, "call_3", 1024), None);
    // The name comes from the id, so an id cannot walk out of the folder.
    std::fs::write(temp.join("passwd"), "root").unwrap();
    assert_eq!(read_full_output(&temp, "../passwd", 1024), None);
}

// ---------------------------------------------------------------------------
// Through the service, and the plugin half in a real Python
// ---------------------------------------------------------------------------

fn post(port: u16, token: &str, path: &str, body: &str) -> (u16, serde_json::Value) {
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let text = format!(
        "POST {path} HTTP/1.1\r\nhost: 127.0.0.1\r\nauthorization: Bearer {token}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(text.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let status = response.split(' ').nth(1).unwrap().parse().unwrap();
    let body = response.split("\r\n\r\n").nth(1).unwrap_or("{}");
    (status, serde_json::from_str(body).unwrap_or_default())
}

#[test]
fn the_service_routes_checks_to_the_guard_of_the_session_or_its_parents() {
    let service = crate::code::service::ensure_started().unwrap();
    let guard = Arc::new(RunGuard::new("run_route", Driver::Cli, Some(1.0), 0.0));
    register("session-guard-route", guard.clone());
    let body = |id: &str| {
        format!(
            r#"{{"session_id":"child-route","lineage":["session-guard-route"],"turn_id":"t","tool_call_id":"{id}","tool_name":"terminal","signature":"same"}}"#
        )
    };
    for id in ["c1", "c2"] {
        let (status, answer) = post(service.port, &service.token, "/guard/check", &body(id));
        assert_eq!(status, 200);
        assert_eq!(answer["action"], "allow");
        assert_eq!(answer["tracked"], true);
    }
    let (_, answer) = post(service.port, &service.token, "/guard/check", &body("c3"));
    assert_eq!(answer["action"], "block");
    assert!(answer["message"].as_str().unwrap().contains("in a row"));
    // A session no run follows is let through at once.
    let free = r#"{"session_id":"nobody","turn_id":"t","tool_call_id":"x","tool_name":"terminal","signature":"same"}"#;
    let (_, answer) = post(service.port, &service.token, "/guard/check", free);
    assert_eq!(
        answer,
        serde_json::json!({"tracked": false, "action": "allow"})
    );
    // A CLI run's usage is the CLI's to meter.
    let usage = r#"{"session_id":"session-guard-route","model":"m","prompt_tokens":5000000,"output_tokens":5000000}"#;
    let (_, answer) = post(service.port, &service.token, "/guard/usage", usage);
    assert_eq!(answer["wrap_up"], false);
    let output = r#"{"session_id":"session-guard-route","tool_call_id":"c9","path":"/t/hermes-results/c9.txt","chars":120000}"#;
    post(service.port, &service.token, "/guard/output", output);
    let (status, _) = post(service.port, &service.token, "/guard/nothing", "{}");
    assert_eq!(status, 404);
    // Without the token, nothing.
    let (status, _) = post(service.port, "wrong", "/guard/check", &body("c4"));
    assert_eq!(status, 401);
    let events = guard.drain();
    assert!(
        matches!(
            events.as_slice(),
            [
                CodeEvent::LoopDetected { count: 3, .. },
                CodeEvent::ToolOutputSaved { .. }
            ]
        ),
        "{events:?}"
    );
    unregister("session-guard-route");
}

#[test]
fn an_app_run_is_priced_from_the_table_and_wraps_up_through_the_service() {
    let service = crate::code::service::ensure_started().unwrap();
    set_price_table(HashMap::from([("kimi-k2-7-code".to_string(), kimi())]));
    let guard = Arc::new(RunGuard::new("run_app_route", Driver::App, Some(0.1), 0.0));
    register("session-guard-app", guard.clone());
    let usage = r#"{"session_id":"session-guard-app","model":"kimi-k2-7-code@reasoning-effort=low","prompt_tokens":100000,"output_tokens":20000,"cache_read_tokens":0}"#;
    let (_, answer) = post(service.port, &service.token, "/guard/usage", usage);
    assert_eq!(answer["wrap_up"], true);
    let check = r#"{"session_id":"session-guard-app","turn_id":"t","tool_call_id":"c","tool_name":"read_file","signature":"a"}"#;
    let (_, answer) = post(service.port, &service.token, "/guard/check", check);
    assert_eq!(answer["action"], "block");
    assert_eq!(answer["message"], WRAP_UP_MESSAGE);
    unregister("session-guard-app");
}

fn plugin_home() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    crate::code::plugin::install(&home).unwrap();
    (dir, home)
}

fn coords(dir: &Path, url: &str, token: &str) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join(format!("coords-{}.json", uuid::Uuid::new_v4().simple()));
    std::fs::write(
        &path,
        serde_json::json!({"url": url, "token": token}).to_string(),
    )
    .unwrap();
    path
}

/// The installed plugin, in a real Python, as the runtime calls its hooks:
/// the third identical call is refused with the guard's message, a session
/// no run follows is not, a kept output is reported once, and the plugin
/// fails open when the service is gone.
#[test]
fn the_plugin_asks_before_each_call_and_obeys() {
    if !crate::test_python::python3_available("the guards plugin's test") {
        return;
    }
    let service = crate::code::service::ensure_started().unwrap();
    let guard = Arc::new(RunGuard::new(
        "run_plugin_guard",
        Driver::Cli,
        Some(1.0),
        0.0,
    ));
    register("session-plugin-guard", guard.clone());
    let (dir, home) = plugin_home();
    let script = r#"
import importlib.util, json, sys
spec = importlib.util.spec_from_file_location('subrosa_code', sys.argv[1])
plugin = importlib.util.module_from_spec(spec)
spec.loader.exec_module(plugin)
hooks = {}
class Ctx:
    def register_hook(self, name, fn): hooks.setdefault(name, []).append(fn)
    def register_middleware(self, kind, fn): pass
plugin.register(Ctx())
pre = hooks['pre_tool_call'][0]
out = []
for i in range(3):
    # The same arguments, in another key order: the same call.
    args = {'command': 'npm test', 'timeout': 60} if i % 2 else {'timeout': 60, 'command': 'npm test'}
    out.append(pre(tool_name='terminal', args=args, session_id='session-plugin-guard', tool_call_id=f'c{i}', turn_id='t1'))
out.append(pre(tool_name='terminal', args={'command': 'npm test'}, session_id='someone-else', tool_call_id='x', turn_id='t1'))
persisted = '<persisted-output>\nThis tool result was too large (184,220 characters, 179.9 KB).\nFull output saved to: /tmp/x/hermes-results/call_9.txt\nUse the read_file tool.\n</persisted-output>'
history = [{'role': 'tool', 'tool_call_id': 'call_9', 'content': persisted}, {'role': 'tool', 'tool_call_id': 'call_8', 'content': 'short'}]
for fn in hooks['pre_api_request']: fn(session_id='session-plugin-guard', conversation_history=history)
for fn in hooks['post_llm_call']: fn(session_id='session-plugin-guard', conversation_history=history)
print(json.dumps(out))
"#;
    let plugin = home.join("plugins/subrosa_code/__init__.py");
    let output = Command::new("python3")
        .arg("-c")
        .arg(script)
        .arg(&plugin)
        .env(
            crate::code::service::COORDS_ENV,
            coords(&dir.path().join("coords"), &service.url(), &service.token),
        )
        .env("HERMES_HOME", &home)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let answers: serde_json::Value = serde_json::from_slice(output.stdout.trim_ascii()).unwrap();
    assert_eq!(answers[0], serde_json::Value::Null);
    assert_eq!(answers[1], serde_json::Value::Null);
    assert_eq!(answers[2]["action"], "block");
    assert!(answers[2]["message"]
        .as_str()
        .unwrap()
        .contains("in a row to terminal"));
    assert_eq!(answers[3], serde_json::Value::Null);
    let events = guard.drain();
    assert!(
        matches!(
            events.as_slice(),
            [
                CodeEvent::LoopDetected { count: 3, call_id: Some(id), .. },
                CodeEvent::ToolOutputSaved { call_id: saved, chars: Some(184_220), .. },
            ] if id == "c2" && saved == "call_9"
        ),
        "{events:?}"
    );
    unregister("session-plugin-guard");

    // The service gone: every call runs.
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = closed.local_addr().unwrap().port();
    drop(closed);
    let output = Command::new("python3")
        .arg("-c")
        .arg(script)
        .arg(&plugin)
        .env(
            crate::code::service::COORDS_ENV,
            coords(
                &dir.path().join("coords"),
                &format!("http://127.0.0.1:{port}"),
                "t",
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
        String::from_utf8_lossy(output.stdout.trim_ascii()),
        "[null, null, null, null]"
    );
}

/// The pinned runtime, when it is installed here (not on CI): its Python.
fn pinned_runtime_python() -> Option<PathBuf> {
    let runtime = std::env::var_os("SUBROSA_HERMES_RUNTIME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| {
                PathBuf::from(home)
                    .join("Library/Application Support/xyz.carpediem.subrosa-dev/hermes-runtime")
            })
        })?;
    let python = runtime.join("hermes-agent/venv/bin/python3");
    if python.exists() {
        Some(python)
    } else {
        eprintln!("no pinned runtime at {}: skipped", runtime.display());
        None
    }
}

/// The runtime reads the block the app renders as hard stops at the third
/// identical call; its own config parser, not ours, says so.
#[test]
fn the_runtime_reads_its_loop_guardrails_as_switched_on() {
    let Some(python) = pinned_runtime_python() else {
        return;
    };
    let source = python.parent().unwrap().parent().unwrap().parent().unwrap();
    let script = r#"
import json, sys, yaml
from agent.tool_guardrails import ToolCallGuardrailConfig, ToolCallGuardrailController
data = yaml.safe_load(sys.argv[1])
config = ToolCallGuardrailConfig.from_mapping(data['tool_loop_guardrails'])
c = ToolCallGuardrailController(config)
fails = []
for i in range(3):
    d = c.before_call('terminal', {'command': 'false'})
    fails.append(d.action)
    if d.action == 'allow':
        c.after_call('terminal', {'command': 'false'}, '{"exit_code": 1}', failed=True)
print(json.dumps({'hard': config.hard_stop_enabled, 'exact': config.exact_failure_block_after,
  'same': config.same_tool_failure_halt_after, 'idem': config.no_progress_block_after, 'actions': fails}))
"#;
    let output = Command::new(&python)
        .arg("-c")
        .arg(script)
        .arg(CONFIG_BLOCK)
        .current_dir(source)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let read: serde_json::Value = serde_json::from_slice(output.stdout.trim_ascii()).unwrap();
    assert_eq!(
        read,
        serde_json::json!({"hard": true, "exact": 2, "same": 8, "idem": 2, "actions": ["allow", "allow", "block"]})
    );
}

/// The stand-in the runtime writes for a kept result, made by its own code,
/// is what the plugin finds: the call, the path and the length.
#[test]
fn the_plugin_reads_the_runtimes_own_stand_in() {
    let Some(python) = pinned_runtime_python() else {
        return;
    };
    let source = python.parent().unwrap().parent().unwrap().parent().unwrap();
    let (_dir, home) = plugin_home();
    let guards = home.join("plugins/subrosa_code/guards.py");
    let script = r#"
import importlib.util, json, sys
from tools.tool_result_storage import _build_persisted_message, generate_preview
spec = importlib.util.spec_from_file_location('g', sys.argv[1])
g = importlib.util.module_from_spec(spec)
spec.loader.exec_module(g)
content = 'x' * 184220
preview, more = generate_preview(content)
stub = _build_persisted_message(preview, more, len(content), '/var/folders/a b/T/hermes-results/call_7.txt')
found = g.kept_outputs([{'role': 'tool', 'tool_call_id': 'call_7', 'content': stub},
                        {'role': 'tool', 'tool_call_id': 'call_8', 'content': content[:10]},
                        {'role': 'assistant', 'content': stub}])
print(json.dumps(found))
"#;
    let output = Command::new(&python)
        .arg("-c")
        .arg(script)
        .arg(&guards)
        .current_dir(source)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let found: serde_json::Value = serde_json::from_slice(output.stdout.trim_ascii()).unwrap();
    assert_eq!(
        found,
        serde_json::json!([[
            "call_7",
            "/var/folders/a b/T/hermes-results/call_7.txt",
            184_220
        ]])
    );
}
