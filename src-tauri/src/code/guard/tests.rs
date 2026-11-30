//! The run's guards: the rules, their routes through the service, the
//! plugin half in a real Python, and the runtime's own config read by the
//! pinned runtime when it is installed.

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use super::output::{read_full_output, result_file_name};
use super::*;

/// A call that is the only one of its completion.
fn call(session: &str, turn: &str, id: &str, tool: &str, signature: &str) -> Call {
    call_of(&format!("req-{id}"), session, turn, id, tool, signature)
}

/// A call of the completion `request` (a parallel batch shares it).
fn call_of(
    request: &str,
    session: &str,
    turn: &str,
    id: &str,
    tool: &str,
    signature: &str,
) -> Call {
    Call {
        session_id: session.into(),
        lineage: Vec::new(),
        turn_id: turn.into(),
        tool_call_id: id.into(),
        tool_name: tool.into(),
        signature: signature.into(),
        api_request_id: request.into(),
        subagent: false,
        queued: false,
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
    assert!(message.contains("this exact call to terminal came 3 times in a row"));
    // An agent polling for a change is told to space its checks out.
    assert!(message.contains("space the checks out"));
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
    // The completion that crossed the budget asked for three reads at once:
    // all refused, one refusal. The agent can still conclude.
    for id in ["r1", "r2", "r3"] {
        assert_eq!(
            guard.check(&call_of("req-a", "s", "t", id, "read_file", id)),
            Verdict::Block(WRAP_UP_MESSAGE.to_string())
        );
    }
    assert!(!guard.take_stop());
    assert!(blocked(&guard.check(&call_of(
        "req-b",
        "s",
        "t",
        "w2",
        "read_file",
        "x"
    ))));
    assert!(!guard.take_stop());
    // A third completion that calls tools anyway (a child's counts too):
    // the turn is stopped.
    assert!(blocked(&guard.check(&call_of(
        "req-c",
        "child",
        "t",
        "w9",
        "write_file",
        "z"
    ))));
    assert!(guard.take_stop());
    // A new turn on a run past its budget still runs no tool, and starts
    // counting its refusals again.
    guard.note_turn("t2");
    assert!(guard.wrapping_up());
    for request in ["req-d", "req-e"] {
        assert!(blocked(&guard.check(&call_of(
            request,
            "s",
            "t2",
            request,
            "read_file",
            "y"
        ))));
        assert!(!guard.take_stop());
    }
}

/// What a new turn resets, in production at the first call of each turn of
/// the run's own session: the counts toward stopping the last turn, not the
/// budget.
#[test]
fn a_new_turn_resets_its_counts_and_keeps_the_budget() {
    let guard = RunGuard::new("run_turns", Driver::App, Some(0.01), 0.0);
    guard.note_turn("t1");
    guard.reach_budget(0.02);
    let _ = guard.drain();
    for request in ["a", "b"] {
        let _ = guard.check(&call_of(request, "s", "t1", request, "read_file", request));
    }
    guard.note_turn("t1");
    let _ = guard.check(&call_of("c", "s", "t1", "c", "read_file", "c"));
    assert!(guard.take_stop(), "the same turn kept its count");
    for request in ["d", "e"] {
        let _ = guard.check(&call_of(request, "s", "t1", request, "read_file", request));
    }
    guard.note_turn("t2");
    let _ = guard.check(&call_of("f", "s", "t2", "f", "read_file", "f"));
    assert!(!guard.take_stop(), "a new turn starts its count over");
    assert!(guard.wrapping_up());
    assert_eq!(guard.budget_usd(), Some(0.01));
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
    let table = kimi_table();
    guard.record_completion(completion("kimi-k2-7-code", tokens, false), Some(&table));
    assert!(!guard.wrapping_up());
    assert!((guard.spent_usd() - 0.21).abs() < 1e-9);
    guard.record_completion(completion("kimi-k2-7-code", tokens, false), Some(&table));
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

fn kimi_table() -> Table {
    HashMap::from([("kimi-k2-7-code".to_string(), kimi())])
}

fn completion(model: &str, tokens: Tokens, estimated: bool) -> Completion {
    Completion {
        model: model.into(),
        tokens,
        estimated,
    }
}

#[test]
fn a_model_without_a_price_is_said_once_and_never_stops_the_run() {
    let guard = RunGuard::new("run_free", Driver::App, Some(0.01), 0.0);
    let tokens = Tokens {
        prompt: 10_000_000,
        completion: 10_000_000,
        cached: 0,
    };
    let table = kimi_table();
    guard.record_completion(completion("free-model", tokens, false), Some(&table));
    guard.record_completion(completion("free-model", tokens, false), Some(&table));
    assert!(guard.unpriced());
    assert_eq!(guard.metering(), Metering::Unpriced);
    assert!(!guard.wrapping_up());
    assert!(matches!(
        guard.drain().as_slice(),
        [CodeEvent::Error { code: Some(code), recoverable: true, .. }] if code == "budget_unenforceable"
    ));
}

/// The price table could not be read: that is not a model without a price.
/// The completion waits, is said once, and is counted when the table is
/// back, with what came after.
#[test]
fn completions_wait_for_prices_that_cannot_be_read_and_count_when_they_are_back() {
    let guard = RunGuard::new("run_wait_prices", Driver::App, Some(0.2), 0.0);
    let tokens = Tokens {
        prompt: 100_000,
        completion: 20_000,
        cached: 0,
    };
    guard.record_completion(completion("kimi-k2-7-code", tokens, false), None);
    guard.record_completion(completion("kimi-k2-7-code", tokens, false), None);
    assert_eq!(guard.metering(), Metering::PricesUnavailable);
    assert!(!guard.unpriced());
    assert_eq!(guard.spent_usd(), 0.0);
    assert!(matches!(
        guard.drain().as_slice(),
        [CodeEvent::Error { code: Some(code), .. }] if code == "prices_unavailable"
    ));
    // Back: the two that waited and this one, 0.11 each.
    guard.record_completion(
        completion("kimi-k2-7-code", tokens, false),
        Some(&kimi_table()),
    );
    assert!((guard.spent_usd() - 0.33).abs() < 1e-9);
    assert_eq!(guard.metering(), Metering::Measured);
    assert!(guard.wrapping_up());
    // A failed read is retried, but not at once.
    let now = std::time::Instant::now();
    assert!(super::may_retry(None, now));
    assert!(!super::may_retry(Some(now), now));
    assert!(super::may_retry(Some(now), now + TABLE_RETRY));
}

/// The `/router` rail streams no usage: a completion is estimated from its
/// characters, said once and marked, and the budget holds on the estimate;
/// with no estimate at all, the run says the budget is not held.
#[test]
fn a_rail_without_usage_is_estimated_or_said_unmetered_never_shown_as_billed() {
    let guard = RunGuard::new("run_estimate", Driver::App, Some(0.1), 0.0);
    let tokens = Tokens {
        prompt: 100_000,
        completion: 20_000,
        cached: 0,
    };
    guard.record_completion(
        completion("kimi-k2-7-code", tokens, true),
        Some(&kimi_table()),
    );
    assert_eq!(guard.metering(), Metering::Estimated);
    assert!(guard.wrapping_up());
    let events = guard.drain();
    assert!(
        matches!(
            events.as_slice(),
            [
                CodeEvent::Error { code: Some(code), .. },
                CodeEvent::Usage { estimated: true, .. },
                CodeEvent::BudgetReached { .. },
            ] if code == "budget_estimated"
        ),
        "{events:?}"
    );
    let none = RunGuard::new("run_unmetered", Driver::App, Some(0.1), 0.0);
    none.record_unmetered();
    none.record_unmetered();
    assert_eq!(none.metering(), Metering::Unmetered);
    assert!(!none.wrapping_up());
    assert!(matches!(
        none.drain().as_slice(),
        [CodeEvent::Error { code: Some(code), .. }] if code == "budget_unmetered"
    ));
}

/// Told to conclude, the agent goes on answering with completions: the
/// third one asks the driver to stop the turn, as the CLI does.
#[test]
fn completions_after_the_wrap_up_stop_the_turn() {
    let guard = RunGuard::new("run_wrap", Driver::App, Some(0.01), 0.0);
    guard.reach_budget(0.011);
    let tokens = Tokens {
        prompt: 10,
        completion: 1,
        cached: 0,
    };
    // The completions before the one that stops the turn: none since C1.6's
    // fix (one completion at most past the budget).
    for () in std::iter::repeat_n((), WRAP_UP_COMPLETIONS as usize - 1) {
        guard.record_completion(
            completion("kimi-k2-7-code", tokens, false),
            Some(&kimi_table()),
        );
        assert!(!guard.take_stop());
    }
    guard.record_unmetered();
    assert!(guard.take_stop());
}

/// What the window hears: the stop, and the steer when the budget was just
/// reached, besides the events.
#[test]
fn the_window_is_told_to_stop_or_steer_the_turn() {
    let guard = RunGuard::new("run_notice", Driver::App, Some(0.01), 0.0);
    assert!(super::commands::notice_of("s", &guard).is_none());
    guard.reach_budget(0.02);
    let notice = super::commands::notice_of("s", &guard).unwrap();
    assert_eq!(notice.steer.as_deref(), Some(WRAP_UP_STEER));
    assert!(!notice.stop);
    for index in 0..WRAP_UP_REFUSALS {
        let id = format!("c{index}");
        let _ = guard.check(&call("s", "t", &id, "terminal", &id));
    }
    let notice = super::commands::notice_of("s", &guard).unwrap();
    assert!(notice.stop);
    assert!(notice.steer.is_none());
    assert!(notice.notice.events.is_empty());
    // The cards stay for a window that opens the chat later.
    assert!(matches!(
        notice.notice.status.recent.as_slice(),
        [super::commands::RecentEvent {
            event: CodeEvent::BudgetReached { .. },
            ..
        }]
    ));
}

/// A gateway that answers as the runtime's does, and remembers the calls.
struct FakeGateway {
    sessions: serde_json::Value,
    calls: Vec<(String, serde_json::Value)>,
}

impl super::act::Calls for FakeGateway {
    fn call<'a>(
        &'a mut self,
        method: &'a str,
        params: serde_json::Value,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<
                    Output = Result<serde_json::Value, crate::domain::types::AppError>,
                > + Send
                + 'a,
        >,
    > {
        self.calls.push((method.to_string(), params));
        let answer = if method == "session.active_list" {
            self.sessions.clone()
        } else {
            serde_json::json!({})
        };
        Box::pin(async move { Ok(answer) })
    }
}

/// A run whose chat no window shows: the guard's decision to steer and stop
/// the turn goes to the runtime from Rust, on the live session whose stored
/// id is the run's, and to no other.
#[test]
fn a_run_no_window_shows_is_steered_and_stopped_from_the_app() {
    let guard = RunGuard::new("run_hidden", Driver::App, Some(0.01), 0.0);
    guard.reach_budget(0.02);
    for request in ["a", "b", "c"] {
        let _ = guard.check(&call_of(
            request, "stored-1", "t", request, "terminal", request,
        ));
    }
    let notice = super::commands::notice_of("stored-1", &guard).unwrap();
    assert!(notice.stop);
    let mut gateway = FakeGateway {
        sessions: serde_json::json!({"sessions": [
            {"id": "rt-other", "session_key": "stored-2"},
            {"id": "rt-1", "session_key": "stored-1"}
        ]}),
        calls: Vec::new(),
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let found = runtime
        .block_on(super::act::act_on(
            &mut gateway,
            &["stored-1".to_string()],
            notice.steer.as_deref(),
            notice.stop,
        ))
        .unwrap();
    assert!(found);
    let methods: Vec<(&str, serde_json::Value)> = gateway
        .calls
        .iter()
        .map(|(method, params)| (method.as_str(), params["session_id"].clone()))
        .collect();
    assert_eq!(
        methods,
        vec![
            ("session.active_list", serde_json::Value::Null),
            ("session.steer", "rt-1".into()),
            ("session.interrupt", "rt-1".into()),
        ]
    );
    // A gateway that does not have the session is left alone.
    let mut other = FakeGateway {
        sessions: serde_json::json!({"sessions": [{"id": "rt-x", "session_key": "stored-9"}]}),
        calls: Vec::new(),
    };
    assert!(!runtime
        .block_on(super::act::act_on(
            &mut other,
            &["stored-1".to_string()],
            None,
            true
        ))
        .unwrap());
    assert_eq!(other.calls.len(), 1);
}

#[test]
fn a_kept_output_becomes_an_event_once() {
    let guard = RunGuard::new("run_out", Driver::Cli, None, 0.0);
    guard.output_saved("call_1", "/t/hermes-results/call_1.txt", Some(184_220));
    guard.output_saved("call_1", "/t/hermes-results/call_1.txt", Some(184_220));
    guard.output_saved("", "/t/x", None);
    assert_eq!(
        guard.drain(),
        vec![CodeEvent::ToolOutputSaved {
            call_id: "call_1".into(),
            path: "/t/hermes-results/call_1.txt".into(),
            chars: Some(184_220),
        },]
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
# The guards alone: the code rules, the last gate, have their own tests
# (code::rules), and this run names no folder for them to judge paths in.
plugin._rules_gate = lambda **_: None
# Nor the project's hooks (lot C3.4), which come after the rules.
plugin._hooks_gate = lambda *_, **__: None
# Nor a delegated child's profile (lot C3.3): these sessions are no child.
plugin._profile_refusal = lambda *_, **__: None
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
        .contains("came 3 times in a row"));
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

/// The plugin's one `pre_tool_call` asks the run's guards first: a run past
/// its budget has a run of a check refused with the guards' wrap-up, not
/// sent to the person's approval or refused by the checks' gate, and a
/// `write_file` refused the same way, before the veto parses it. Guards
/// that raise fail open and never silence the gates after them: the
/// checks' gate still refuses an unresolved run of a check.
#[test]
fn the_guards_are_the_first_gate_of_the_one_pre_tool_call() {
    if !crate::test_python::python3_available("the guards' order test") {
        return;
    }
    let service = crate::code::service::ensure_started().unwrap();
    // Spent as much as the budget: every call is refused from the start.
    register(
        "session-guard-first",
        Arc::new(RunGuard::new(
            "run_guard_first",
            Driver::Cli,
            Some(0.5),
            0.5,
        )),
    );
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
assert len(hooks['pre_tool_call']) == 1, hooks['pre_tool_call']
# The code rules, the last gate, are tested apart (code::rules).
plugin._rules_gate = lambda **_: None
# Nor the project's hooks (lot C3.4), which come after the rules.
plugin._hooks_gate = lambda *_, **__: None
# Nor a delegated child's profile (lot C3.3): these sessions are no child.
plugin._profile_refusal = lambda *_, **__: None
pre = hooks['pre_tool_call'][0]
check = {'command': 'test', '_subrosa_checks': {'selected': {'argv': ['make', 'test'], 'fingerprint': '0'}}}
out = [
    pre(tool_name='mcp__subrosa_checks__run_checks', args=check, session_id='session-guard-first', tool_call_id='a', turn_id='t'),
    pre(tool_name='write_file', args={'path': 'x.rs', 'content': 'fn x( {'}, session_id='session-guard-first', tool_call_id='b', turn_id='t'),
]
class Broken:
    def check_call(self, **_): raise RuntimeError('boom')
plugin._guards = Broken()
out.append(pre(tool_name='mcp__subrosa_checks__run_checks', args=check, session_id='session-guard-first', tool_call_id='c', turn_id='t'))
out.append(pre(tool_name='terminal', args={'command': 'true'}, session_id='session-guard-first', tool_call_id='d', turn_id='t'))
print(json.dumps(out))
"#;
    let output = Command::new("python3")
        .arg("-c")
        .arg(script)
        .arg(home.join("plugins/subrosa_code/__init__.py"))
        .env(
            crate::code::service::COORDS_ENV,
            coords(&dir.path().join("coords"), &service.url(), &service.token),
        )
        .env("HERMES_HOME", &home)
        .output()
        .unwrap();
    unregister("session-guard-first");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let answers: serde_json::Value = serde_json::from_slice(output.stdout.trim_ascii()).unwrap();
    for refused in &answers.as_array().unwrap()[..2] {
        assert_eq!(refused["action"], "block", "{answers}");
        assert_eq!(refused["message"], WRAP_UP_MESSAGE, "{answers}");
    }
    // Broken guards: the checks' gate still answers (it never lets an
    // unresolved run of a check through), and any other call runs.
    assert_eq!(answers[2]["action"], "block", "{answers}");
    assert_ne!(answers[2]["message"], WRAP_UP_MESSAGE, "{answers}");
    assert_eq!(answers[3], serde_json::Value::Null, "{answers}");
}

/// The pinned runtime's guard files copied unchanged (MIT, see its LICENSE
/// and MANIFEST), so these tests run where the runtime is not installed.
const VENDORED: &str = "tests/fixtures/hermes-guards";

/// The installed pinned runtime, if there is one here: its source folder.
fn installed_runtime() -> Option<PathBuf> {
    let runtime = std::env::var_os("SUBROSA_HERMES_RUNTIME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| {
                PathBuf::from(home)
                    .join("Library/Application Support/xyz.carpediem.subrosa-dev/hermes-runtime")
            })
        })?;
    let source = runtime.join("hermes-agent");
    source.join("venv/bin/python3").exists().then_some(source)
}

/// Where the runtime's files come from, with the Python to run them: the
/// installed runtime and the vendored copy with its own Python when it is
/// here, else the vendored copy with `python3`, which CI must have (a
/// missing one fails there, never skips).
fn runtime_sources() -> Vec<(PathBuf, PathBuf)> {
    let vendored = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(VENDORED);
    if let Some(installed) = installed_runtime() {
        let python = installed.join("venv/bin/python3");
        return vec![(installed, python.clone()), (vendored, python)];
    }
    if crate::test_python::python3_available("the run guards' runtime tests") {
        return vec![(vendored, PathBuf::from("python3"))];
    }
    Vec::new()
}

/// Runs `script` with the runtime's files importable; `utils` (which pulls
/// in YAML) is stood in by its one function the guardrails use when the
/// source is the vendored copy.
#[cfg(unix)]
fn run_in_runtime(source: &Path, python: &Path, script: &str, args: &[&str]) -> serde_json::Value {
    let prelude = r#"
import json, sys, types
try:
    import utils
except Exception:
    def safe_json_loads(text, default=None):
        try:
            return json.loads(text)
        except (json.JSONDecodeError, TypeError, ValueError):
            return default
    utils = types.ModuleType('utils')
    utils.safe_json_loads = safe_json_loads
    sys.modules['utils'] = utils
"#;
    // H1 of the second audit of C8.3: the runtime's code runs in homes of
    // its own, in a temporary folder, writing no bytecode into the runtime.
    let homes = crate::code::test_runtime_python::homes();
    let output = homes
        .python(python)
        .arg("-I")
        .arg("-c")
        .arg(format!(
            "import sys; sys.path.insert(0, '.')\n{prelude}\n{script}"
        ))
        .args(args)
        .current_dir(source)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}: {}",
        source.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(output.stdout.trim_ascii()).unwrap()
}

/// The vendored files are the pinned runtime's, byte for byte: their
/// manifest says so, and an installed runtime agrees.
#[test]
fn the_vendored_runtime_files_are_the_pinned_ones() {
    use sha2::Digest as _;
    let vendored = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(VENDORED);
    let manifest = std::fs::read_to_string(vendored.join("MANIFEST.txt")).unwrap();
    let mut files = 0;
    for line in manifest.lines().filter(|line| !line.starts_with('#')) {
        let (hash, path) = line.split_once("  ").unwrap();
        let bytes = std::fs::read(vendored.join(path)).unwrap();
        let hex: String = sha2::Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(hex, hash, "{path}");
        if let Some(installed) = installed_runtime() {
            assert_eq!(
                std::fs::read(installed.join(path)).unwrap(),
                bytes,
                "{path}"
            );
        }
        files += 1;
    }
    assert_eq!(files, 4);
}

/// The runtime's loop guardrails as the app renders them: its own values,
/// hard stops off. Read by its own parser, they let "run the tests, fix,
/// run the tests" go on past a third failing run (its counts run over the
/// turn and are reset only by a success of the same call), and an ordinary
/// chat read the same page three times; the app's own rule, which counts
/// identical calls in a row, lets them through too.
#[test]
#[cfg(unix)]
fn the_runtime_keeps_its_hard_stops_off_and_test_fix_test_runs() {
    let config: serde_json::Value = serde_yaml::from_str(CONFIG_BLOCK).unwrap();
    let config = config["tool_loop_guardrails"].to_string();
    let script = r#"
from agent.tool_guardrails import ToolCallGuardrailConfig, ToolCallGuardrailController
config = ToolCallGuardrailConfig.from_mapping(json.loads(sys.argv[1]))
def play(calls):
    c = ToolCallGuardrailController(config)
    actions = []
    for name, args, result in calls:
        d = c.before_call(name, args)
        actions.append(d.action)
        if not d.allows_execution:
            break
        c.after_call(name, args, result)
    return actions, c.halt_decision is not None
fail = json.dumps({"output": "1 failed", "exit_code": 1})
ok = json.dumps({"success": True})
tdd = [("terminal", {"command": "pytest"}, fail), ("patch", {"path": "a.py", "old": "x", "new": "y"}, ok),
       ("terminal", {"command": "pytest"}, fail), ("patch", {"path": "a.py", "old": "y", "new": "z"}, ok),
       ("terminal", {"command": "pytest"}, fail), ("patch", {"path": "a.py", "old": "z", "new": "w"}, ok),
       ("terminal", {"command": "pytest"}, ok)]
search = [("web_search", {"query": "météo Lausanne"}, json.dumps({"results": ["a"]}))] * 3
extract = [("web_extract", {"urls": ["https://x"]}, json.dumps({"error": "timeout"}))] * 3
print(json.dumps({"hard": config.hard_stop_enabled, "exact": config.exact_failure_block_after,
  "same": config.same_tool_failure_halt_after, "idem": config.no_progress_block_after,
  "tdd": play(tdd), "search": play(search), "extract": play(extract)}))
"#;
    let sources = runtime_sources();
    for (source, python) in &sources {
        let read = run_in_runtime(source, python, script, &[&config]);
        let allowed = |n: usize| serde_json::json!([vec!["allow"; n], false]);
        assert_eq!(read["hard"], false, "{}", source.display());
        assert_eq!(
            (
                read["exact"].clone(),
                read["same"].clone(),
                read["idem"].clone()
            ),
            (5.into(), 8.into(), 5.into())
        );
        assert_eq!(read["tdd"], allowed(7), "{}", source.display());
        assert_eq!(read["search"], allowed(3));
        assert_eq!(read["extract"], allowed(3));
    }
    // The app's rule on the same test, fix, test cycle: nothing in a row.
    let guard = RunGuard::new("run_tdd", Driver::Cli, None, 0.0);
    for (index, (tool, signature)) in [
        "pytest", "patch-1", "pytest", "patch-2", "pytest", "patch-3", "pytest",
    ]
    .iter()
    .map(|s| {
        if s.starts_with("patch") {
            ("patch", *s)
        } else {
            ("terminal", *s)
        }
    })
    .enumerate()
    {
        let id = format!("c{index}");
        assert_eq!(
            guard.check(&call("s", "t", &id, tool, signature)),
            Verdict::Allow
        );
    }
}

/// The stand-in the runtime writes for a kept result, made by its own code,
/// is what the plugin finds: the call, the path and the length.
#[test]
#[cfg(unix)]
fn the_plugin_reads_the_runtimes_own_stand_in() {
    let (_dir, home) = plugin_home();
    let guards = home.join("plugins/subrosa_code/guards.py");
    let script = r#"
import importlib.util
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
    let guards = guards.to_string_lossy().into_owned();
    for (source, python) in runtime_sources() {
        let found = run_in_runtime(&source, &python, script, &[&guards]);
        assert_eq!(
            found,
            serde_json::json!([[
                "call_7",
                "/var/folders/a b/T/hermes-results/call_7.txt",
                184_220
            ]])
        );
    }
}

/// What the plugin reports of a completion: its usage when it came with
/// one; without (the `/router` rail), an estimate from characters, four to
/// a token, marked as not metered. Arguments that are not a mapping are
/// compared by their value.
#[test]
fn the_plugin_estimates_a_completion_without_usage_and_says_so() {
    if !crate::test_python::python3_available("the guards plugin's test") {
        return;
    }
    let (_dir, home) = plugin_home();
    let guards = home.join("plugins/subrosa_code/guards.py");
    let script = r#"
import importlib.util, json, sys, types
spec = importlib.util.spec_from_file_location('g', sys.argv[1])
g = importlib.util.module_from_spec(spec)
spec.loader.exec_module(g)
call = types.SimpleNamespace(function=types.SimpleNamespace(arguments='x' * 40))
message = types.SimpleNamespace(tool_calls=[call, {'function': {'arguments': 'y' * 20}}], reasoning='r' * 100)
tools = [{'type': 'function', 'function': {'name': 'terminal', 'parameters': {'type': 'object'}}}]
g._pre_api_request(session_id='', api_request_id='req-1', request_char_count=4000,
                   request={'method': 'POST', 'body': {'messages': [], 'tools': tools}})
print(json.dumps({
  'request_chars': g._request_chars.get('req-1'),
  'conversation': [x for x in [
    g._pre_api_request(session_id='s9', api_request_id='s9-1', request_char_count=8000, platform='tui'),
    g._request_chars.get('s9-1'),
    g._post_api_request(session_id='s9', api_request_id='s9-1', usage=None),
    g._pre_api_request(session_id='s9', api_request_id='s9-2', request_char_count=10000, platform='tui'),
    g._request_chars.get('s9-2'),
    g.usage_report('m', None, 10000, 400, 8000)['cache_read_tokens'],
  ] if x is not None],
  'child': [g._pre_api_request(session_id='c1', api_request_id='c1-1', request_char_count=4, platform='subagent'),
            g._platforms.get('c1')][1],
  'tools_chars': len(json.dumps(tools, ensure_ascii=False)),
  'answer_chars': g._answer_chars(message, 340),
  'none': g.usage_report('m', None, 4000, 400),
  'empty': g.usage_report('m', {'prompt_tokens': 0, 'output_tokens': 0}, 41, 3),
  'real': g.usage_report('m', {'prompt_tokens': 5, 'output_tokens': 2, 'cache_read_tokens': 1}, 4000, 400),
  'by_value': [g.signature('t', 'abc') != g.signature('t', 'abd'), g.signature('t', 'abc') != g.signature('t', {}),
               g.signature('t', {'a': 1, 'b': 2}) == g.signature('t', {'b': 2, 'a': 1})],
}))
"#;
    let output = Command::new("python3")
        .arg("-c")
        .arg(script)
        .arg(&guards)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let read: serde_json::Value = serde_json::from_slice(output.stdout.trim_ascii()).unwrap();
    assert_eq!(
        read["none"],
        serde_json::json!({"model": "m", "metered": false, "prompt_tokens": 1000, "output_tokens": 100, "cache_read_tokens": 0})
    );
    // The request's messages and its tool schemas; the answer's text,
    // reasoning and tool call arguments.
    assert_eq!(
        read["request_chars"][0].as_u64().unwrap(),
        4000 + read["tools_chars"].as_u64().unwrap()
    );
    // A conversation resends its prefix: what the previous request of the
    // session sent is counted as cached.
    assert_eq!(
        read["conversation"],
        serde_json::json!([[8000, 0], [10000, 8000], 2000])
    );
    assert_eq!(read["child"], "subagent");
    assert_eq!(read["answer_chars"], 340 + 100 + 40 + 20);
    assert_eq!(read["empty"]["metered"], false);
    assert_eq!(read["empty"]["prompt_tokens"], 10);
    assert_eq!(
        read["real"],
        serde_json::json!({"model": "m", "metered": true, "prompt_tokens": 5, "output_tokens": 2, "cache_read_tokens": 1})
    );
    assert_eq!(read["by_value"], serde_json::json!([true, true, true]));
}

/// Through the service, as the plugin reports a completion without usage:
/// with its estimate, the run's spending is estimated; without, the budget
/// is said not applied.
#[test]
fn a_completion_without_usage_reaches_an_app_run_as_estimated_or_unmetered() {
    let service = crate::code::service::ensure_started().unwrap();
    set_price_table(kimi_table());
    let guard = Arc::new(RunGuard::new("run_app_router", Driver::App, Some(2.0), 0.0));
    register("session-guard-router", guard.clone());
    let estimated = r#"{"session_id":"session-guard-router","model":"kimi-k2-7-code","metered":false,"prompt_tokens":3000,"output_tokens":100}"#;
    post(service.port, &service.token, "/guard/usage", estimated);
    assert_eq!(guard.metering(), Metering::Estimated);
    assert!(guard.spent_usd() > 0.0);
    let blind = Arc::new(RunGuard::new("run_app_blind", Driver::App, Some(2.0), 0.0));
    register("session-guard-blind", blind.clone());
    let none = r#"{"session_id":"session-guard-blind","model":"kimi-k2-7-code","metered":false}"#;
    post(service.port, &service.token, "/guard/usage", none);
    assert_eq!(blind.metering(), Metering::Unmetered);
    assert_eq!(blind.spent_usd(), 0.0);
    unregister("session-guard-router");
    unregister("session-guard-blind");
}

/// The cache, estimated: a run of 50 completions whose prompt grows by 2,000
/// tokens a step (the auditor's simulation, kimi-k2-7-code prices), each
/// reported without usage and with the previous request counted as cached,
/// stays under the default $2 budget and within 30 % of what the operator
/// would bill with 98 % of each later prompt cached.
#[test]
fn an_estimated_run_counts_the_cache_and_stays_near_the_bill() {
    let guard = RunGuard::new("run_cache", Driver::App, Some(DEFAULT_APP_BUDGET_USD), 0.0);
    let table = kimi_table();
    let price = kimi();
    let mut billed = 0.0;
    let mut previous = 0;
    for step in 0..50u64 {
        let prompt = 18_000 + 2_000 * step;
        let estimate = Tokens {
            prompt,
            completion: 400,
            cached: previous.min(prompt),
        };
        guard.record_completion(completion("kimi-k2-7-code", estimate, true), Some(&table));
        let real_cached = if step == 0 { 0 } else { prompt * 98 / 100 };
        billed += price.cost_usd(Tokens {
            prompt,
            completion: 400,
            cached: real_cached,
        });
        previous = prompt;
    }
    let spent = guard.spent_usd();
    assert!(spent < DEFAULT_APP_BUDGET_USD, "{spent}");
    assert!(!guard.wrapping_up());
    assert!(
        ((spent - billed) / billed).abs() < 0.3,
        "{spent} against {billed}"
    );
}

/// After a compression the run's live session has a new stored id whose
/// parent is the old one: the stop goes to it, found through the run's own
/// chain; of two live sessions with one stored id, the busy one is chosen.
#[test]
fn a_stop_finds_the_runs_session_after_a_compression() {
    let guard = RunGuard::new("run_compressed", Driver::App, Some(1.0), 0.0);
    guard.note_own(vec!["stored-new".into(), "stored-old".into()], false);
    let candidates = guard.session_candidates("stored-old");
    assert_eq!(
        candidates,
        vec!["stored-new".to_string(), "stored-old".to_string()]
    );
    let list = serde_json::json!({"sessions": [
        {"id": "rt-idle", "session_key": "stored-new", "status": "idle"},
        {"id": "rt-busy", "session_key": "stored-new", "status": "working"},
        {"id": "rt-old", "session_key": "stored-old", "status": "idle"}
    ]});
    assert_eq!(
        super::act::runtime_session(&list, &candidates).as_deref(),
        Some("rt-busy")
    );
    // Before any report the run's own id is the only candidate.
    let fresh = RunGuard::new("run_fresh", Driver::App, Some(1.0), 0.0);
    assert_eq!(
        fresh.session_candidates("stored-old"),
        vec!["stored-old".to_string()]
    );
}

/// A turn's completions after the budget is reached (C1.6): each turn
/// starts its own count, and since C8.1's pass 8 a delegated child's
/// completion counts as the agent's own: one completion at most passes the
/// cap, in all, the child's included.
#[test]
fn completions_start_their_turn_and_a_childs_count_too() {
    let service = crate::code::service::ensure_started().unwrap();
    set_price_table(kimi_table());
    let guard = Arc::new(RunGuard::new(
        "run_turn_usage",
        Driver::App,
        Some(0.0001),
        0.0,
    ));
    register("session-guard-turns", guard.clone());
    guard.reach_budget(0.001);
    let report = |request: &str, subagent: bool| {
        format!(
            r#"{{"session_id":"session-guard-turns","model":"kimi-k2-7-code","prompt_tokens":10,"output_tokens":1,"api_request_id":"{request}","subagent":{subagent}}}"#
        )
    };
    // A child's completion after the cap: the stop.
    post(
        service.port,
        &service.token,
        "/guard/usage",
        &report("c:api:1", true),
    );
    assert!(
        guard.take_stop(),
        "a child's completion passed the cap uncounted"
    );
    // The next turn: its count starts over, and its own completion stops it.
    post(
        service.port,
        &service.token,
        "/guard/usage",
        &report("t2:api:1", false),
    );
    assert!(guard.take_stop());
    unregister("session-guard-turns");
}

/// The audit's C16-CHILD essai (C8.1, pass 8), ported: after the cap, a
/// delegated child that asks for a tool at each completion, or answers
/// without one, passes one completion at most before the stop; no new
/// child starts (its `delegate_task` is refused) and the running child's
/// calls are refused.
#[test]
fn audit_c81f_a_childs_completions_after_the_cap() {
    let tokens = Tokens {
        prompt: 10,
        completion: 1,
        cached: 0,
    };
    let guard = RunGuard::new("run_audit_child", Driver::App, Some(0.01), 0.0);
    guard.reach_budget(0.011);
    let mut delegate = call("parent", "t", "d0", "delegate_task", "d0");
    delegate.api_request_id = "t:api:9".into();
    assert!(
        matches!(guard.check(&delegate), Verdict::Block(_)),
        "a new child starts after the cap"
    );
    let _ = guard.take_stop();
    let guard = RunGuard::new("run_audit_child", Driver::App, Some(0.01), 0.0);
    guard.reach_budget(0.011);
    let mut stopped_at = None;
    for index in 0..10 {
        guard.record_completion_of(
            false,
            completion("kimi-k2-7-code", tokens, false),
            Some(&kimi_table()),
        );
        let mut child = call(
            "child",
            "t",
            &format!("c{index}"),
            "terminal",
            &format!("c{index}"),
        );
        child.subagent = true;
        child.api_request_id = format!("child:api:{index}");
        assert!(matches!(guard.check(&child), Verdict::Block(_)));
        if guard.take_stop() {
            stopped_at = Some(index + 1);
            break;
        }
    }
    assert_eq!(
        stopped_at,
        Some(1),
        "a child passed more than one completion"
    );
    let guard = RunGuard::new("run_audit_child2", Driver::App, Some(0.01), 0.0);
    guard.reach_budget(0.011);
    let mut n = 0;
    while n < 10 && !guard.take_stop() {
        guard.record_completion_of(
            false,
            completion("kimi-k2-7-code", tokens, false),
            Some(&kimi_table()),
        );
        n += 1;
    }
    assert_eq!(n, 1, "a child answering without a tool was never stopped");
}

/// The person's message waits in the queue when the turn is stopped: the
/// stop drops it and a card says so; with nothing waiting, no card.
#[test]
fn a_stop_says_it_dropped_a_message_only_when_one_waited() {
    for queued in [false, true] {
        let guard = RunGuard::new("run_queue", Driver::App, Some(0.01), 0.0);
        guard.note_own(vec!["s".into()], queued);
        guard.reach_budget(0.02);
        for request in ["a", "b", "c"] {
            let _ = guard.check(&call_of(request, "s", "t", request, "terminal", request));
        }
        let notice = super::commands::notice_of("s", &guard).unwrap();
        assert!(notice.stop);
        let dropped = |events: &[CodeEvent]| {
            events.iter().any(|event| {
                matches!(event, CodeEvent::Error { code: Some(code), .. } if code == "queued_message_dropped")
            })
        };
        assert_eq!(dropped(&notice.notice.events), queued, "queued: {queued}");
        let recent: Vec<CodeEvent> = guard.recent().into_iter().map(|(_, event)| event).collect();
        assert_eq!(dropped(&recent), queued);
        // Said once.
        assert!(guard.stop_drops_a_message().is_none());
    }
}

/// The run's own session as the service hears it: a check from the live
/// session a compression made (its parent the followed one) becomes the
/// first to act on; a child's completion does not; what waited in the queue
/// comes with the reports.
#[test]
fn the_service_learns_the_runs_own_session_from_its_reports() {
    let service = crate::code::service::ensure_started().unwrap();
    let guard = Arc::new(RunGuard::new("run_own", Driver::App, Some(1.0), 0.0));
    register("stored-own-old", guard.clone());
    let check = r#"{"session_id":"stored-own-new","lineage":["stored-own-old"],"turn_id":"t1","tool_call_id":"c1","tool_name":"terminal","signature":"a","api_request_id":"t1:api:1","queued":true}"#;
    let (_, answer) = post(service.port, &service.token, "/guard/check", check);
    assert_eq!(answer["action"], "allow");
    assert_eq!(
        guard.session_candidates("stored-own-old"),
        vec!["stored-own-new".to_string(), "stored-own-old".to_string()]
    );
    let child = r#"{"session_id":"child-x","lineage":["stored-own-new","stored-own-old"],"model":"m","metered":false,"api_request_id":"x:api:1","subagent":true}"#;
    post(service.port, &service.token, "/guard/usage", child);
    assert_eq!(
        guard.session_candidates("stored-own-old")[0],
        "stored-own-new"
    );
    // The queued message reported with the check is what a stop would drop.
    assert!(guard.stop_drops_a_message().is_some());
    let usage = r#"{"session_id":"stored-own-new","lineage":["stored-own-old"],"model":"m","metered":false,"api_request_id":"t1:api:2","queued":false}"#;
    post(service.port, &service.token, "/guard/usage", usage);
    assert!(guard.stop_drops_a_message().is_none());
    unregister("stored-own-old");
}

#[test]
fn the_log_tells_a_failed_gateway_from_a_session_that_is_gone() {
    assert!(super::act::not_found_reason(0).contains("no live session"));
    assert!(super::act::not_found_reason(1).contains("gateway failed"));
}

/// What the plugin reads in the runtime's own process: the background
/// review (a thread whitelist set) and the person's queued message (the
/// gateway's session table). Stood in here as the runtime defines them; when
/// the pinned runtime is installed, its source is checked to still define
/// them so.
#[test]
fn the_plugin_tells_the_background_review_and_a_queued_message() {
    if !crate::test_python::python3_available("the guards plugin's test") {
        return;
    }
    if let Some(installed) = installed_runtime() {
        let plugins = std::fs::read_to_string(installed.join("hermes_cli/plugins.py")).unwrap();
        assert!(plugins.contains("_thread_tool_whitelist = threading.local()"));
        let review = std::fs::read_to_string(installed.join("agent/background_review.py")).unwrap();
        assert!(review.contains("set_thread_tool_whitelist("));
        let server = std::fs::read_to_string(installed.join("tui_gateway/server.py")).unwrap();
        assert!(server
            .contains("def _session_lookup_key(session: dict, *, fallback: str = \"\") -> str:"));
        assert!(server.contains("session[\"queued_prompt\"] = None"));
    }
    let (_dir, home) = plugin_home();
    let guards = home.join("plugins/subrosa_code/guards.py");
    let script = r#"
import importlib.util, json, sys, threading, types
plugins = types.ModuleType('hermes_cli.plugins')
plugins._thread_tool_whitelist = threading.local()
sys.modules['hermes_cli.plugins'] = plugins
server = types.ModuleType('tui_gateway.server')
server._sessions = {'rt1': {'key': 's1', 'queued_prompt': {'text': 'and the tests'}}, 'rt2': {'key': 's2'}}
server._session_lookup_key = lambda session, fallback='': session.get('key') or fallback
sys.modules['tui_gateway.server'] = server
spec = importlib.util.spec_from_file_location('g', sys.argv[1])
g = importlib.util.module_from_spec(spec)
spec.loader.exec_module(g)
out = {'own': g.not_own('s1'), 'queued': [g.queued_message('s1'), g.queued_message('s2'), g.queued_message('s3')]}
plugins._thread_tool_whitelist.allowed = {'memory'}
out['review'] = g.not_own('s1')
# The review shares the session id: its requests change nothing of the session's.
g._pre_api_request(session_id='s1', api_request_id='r-1', request_char_count=9999, platform='tui')
out['review_platform'] = g._platforms.get('s1')
plugins._thread_tool_whitelist.allowed = None
# A retry is not cached by itself; what came back is.
g._pre_api_request(session_id='s1', api_request_id='a-1', request_char_count=1000, platform='tui')
g._pre_api_request(session_id='s1', api_request_id='a-1', request_char_count=1000, platform='tui')
out['retry'] = g._request_chars.get('a-1')
g._post_api_request(session_id='s1', api_request_id='a-1', usage=None)
g._pre_api_request(session_id='s1', api_request_id='a-2', request_char_count=1200, platform='tui')
out['after_success'] = g._request_chars.get('a-2')
# A full table of platforms is not emptied by the cache of sizes.
for i in range(g.MAX_REQUESTS + 5):
    g._previous_chars[f'x{i}'] = 1
g._pre_api_request(session_id='s1', api_request_id='a-3', request_char_count=1, platform='tui')
out['platform_kept'] = g._platforms.get('s1')
print(json.dumps(out))
"#;
    let output = Command::new("python3")
        .arg("-c")
        .arg(script)
        .arg(&guards)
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
        serde_json::json!({
            "own": false,
            "queued": [true, false, false],
            "review": true,
            "review_platform": null,
            "retry": [1000, 0],
            "after_success": [1200, 1000],
            "platform_kept": "tui",
        })
    );
}

/// C8.1, pass 9 (the audit's G4): a delegated child's completion that
/// reported no usage, after the cap, counts as its metered ones do.
#[test]
fn a_childs_unmetered_completion_after_the_cap_stops_the_turn() {
    let guard = RunGuard::new("run_child_unmetered", Driver::App, Some(0.01), 0.0);
    guard.reach_budget(0.011);
    assert!(!guard.take_stop());
    guard.record_unmetered_of(false);
    assert!(
        guard.take_stop(),
        "a child's unmetered completion passed the cap"
    );
}
