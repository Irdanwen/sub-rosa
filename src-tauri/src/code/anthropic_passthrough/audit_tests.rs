//! The 23 essays of the independent audit of C4.2 (2026-11-14,
//! `_pilot/audit-c42/essais/audit_c42.rs`), kept as non-regression tests.
//! Each `defect_*` essay asserted a fault; here it asserts the fault is
//! gone, under a `holds_*` name. The `holds_*` essays are kept as written,
//! but for the `Host` header every request now carries.

use std::time::Instant;

use base64::Engine as _;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;

use super::super::*;
use super::*;

fn json_answer(usage: serde_json::Value, delay_ms: u64) -> Script {
    let body = serde_json::json!({
        "id": "msg_1", "type": "message", "role": "assistant",
        "model": "claude-haiku-5-5",
        "content": [{"type": "text", "text": "ok"}],
        "stop_reason": "end_turn", "usage": usage
    })
    .to_string();
    Script {
        status: 200,
        headers: vec![("content-type", "application/json".into())],
        steps: vec![Step::Wait(delay_ms), Step::Send(body)],
    }
}

fn no_stream(model: &str, max_tokens: u64) -> String {
    request_body(model, max_tokens).replace("\"stream\":true", "\"stream\":false")
}

async fn raw(port: u16, request: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(20), stream.read_to_end(&mut out)).await;
    String::from_utf8_lossy(&out).into_owned()
}

fn no_key_logged(bench: &Bench) {
    for line in bench.service.logged.lock().unwrap().iter() {
        assert!(!line.contains(KEY) && !line.contains(&KEY[4..]), "{line}");
    }
}

// 1. Token and access

#[tokio::test]
async fn holds_tokens_are_unique_random_and_long() {
    let bench = bench().await;
    let a = bench.open("run-a", Some(2.0)).await;
    let b = bench.open("run-b", Some(2.0)).await;
    let (a, b) = (a.token.expose_str(), b.token.expose_str());
    assert_ne!(a, b);
    assert_eq!(a.len(), 64);
    assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
}

#[tokio::test]
async fn holds_an_empty_or_prefix_token_is_refused() {
    let bench = bench().await;
    let grant = bench.open("run-empty", Some(2.0)).await;
    let body = request_body("claude-haiku-5-5", 64);
    let prefix = grant.token.expose_str()[..10].to_string();
    for auth in [
        ("x-api-key", String::new()),
        ("authorization", "Bearer ".to_string()),
        ("x-api-key", prefix.clone()),
        ("authorization", format!("Bearer {prefix}")),
    ] {
        let answer = send(bench.port, Some((auth.0, auth.1.as_str())), "", &body).await;
        assert_eq!(answer.status, 401, "{auth:?}");
    }
    assert!(bench.fake.messages().is_empty());
}

#[tokio::test]
async fn holds_a_foreign_host_header_is_refused() {
    let bench = bench().await;
    let grant = bench.open("run-host", Some(2.0)).await;
    bench.script(ok_stream(recorded_stream()));
    let body = request_body("claude-haiku-5-5", 64);
    let answer = raw(
        bench.port,
        &format!(
            "POST /v1/messages HTTP/1.1\r\nhost: attacker.example:8080\r\nauthorization: {}\r\ncontent-length: {}\r\n\r\n{body}",
            bearer(&grant),
            body.len()
        ),
    )
    .await;
    assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
    assert!(bench.fake.messages().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn holds_a_closed_run_stops_streaming_and_its_last_cost_is_in_the_stats() {
    let bench = bench().await;
    let grant = bench.open("run-close", Some(2.0)).await;
    let mut steps = vec![Step::Send(message_start(0))];
    for _ in 0..10 {
        steps.push(Step::Wait(150));
        steps.push(Step::Send(text_delta("abc ")));
    }
    steps.push(Step::Send(message_delta(
        &serde_json::json!({"input_tokens": 1767, "output_tokens": 40}),
    )));
    steps.push(Step::Send(message_stop()));
    bench.script(ok_stream(steps));
    let port = bench.port;
    let auth = bearer(&grant);
    let body = request_body("claude-haiku-5-5", 64);
    let pending =
        tokio::spawn(async move { send(port, Some(("authorization", &auth)), "", &body).await });
    tokio::time::sleep(Duration::from_millis(400)).await;
    let closed = bench.service.close_run("run-close").await.unwrap();
    let answer = pending.await.unwrap();
    assert_eq!(answer.status, 200);
    assert!(
        !answer.body.contains("message_stop"),
        "the stream stopped at the close"
    );
    assert_eq!(closed.requests, 1);
    assert!(closed.spent_usd > 0.0);
    assert_eq!(
        bench.fake.messages().len(),
        1,
        "the operator billed one call"
    );
}

// 2. The key

#[tokio::test]
async fn holds_no_spelling_of_the_key_in_an_operator_400_reaches_the_engine() {
    let bench = bench().await;
    let grant = bench.open("run-leak", Some(2.0)).await;
    let b64 = base64::engine::general_purpose::STANDARD.encode(KEY);
    let url = urlencoding::encode(KEY).replace('_', "%5F");
    let tail = KEY[4..].to_string();
    let json_escaped = KEY.replace('_', "\\u005f");
    for (name, said, needle) in [
        ("base64", b64.clone(), b64.clone()),
        ("url", url.clone(), url.clone()),
        ("tail", format!("key ending {tail} refused"), tail.clone()),
        ("json-escaped", json_escaped.clone(), KEY.to_string()),
        ("dash", KEY.replace('_', "-"), KEY.replace('_', "-")),
    ] {
        bench.script(Script {
            status: 400,
            headers: vec![("content-type", "application/json".into())],
            steps: vec![Step::Send(format!(
                r#"{{"error":"bad key {said}","code":"BAD_REQUEST"}}"#
            ))],
        });
        let answer = send(
            bench.port,
            Some(("authorization", &bearer(&grant))),
            "",
            &request_body("claude-haiku-5-5", 64),
        )
        .await;
        assert_eq!(answer.status, 400);
        assert!(!answer.body.contains(&needle), "{name} leaked");
        assert!(
            !answer.body.contains("bad key"),
            "{name}: the operator's words"
        );
    }
    no_key_logged(&bench);
}

#[tokio::test]
async fn holds_a_run_keeps_its_token_out_of_debug() {
    let bench = bench().await;
    let grant = bench.open("run-debug", Some(2.0)).await;
    let run = bench.service.run("run-debug").unwrap();
    assert!(!format!("{run:?}").contains(grant.token.expose_str()));
}

// 3. Counting

#[tokio::test]
async fn holds_several_deltas_and_unknown_fields_count_the_last() {
    let bench = bench().await;
    let grant = bench.open("run-deltas", Some(2.0)).await;
    bench.script(ok_stream(vec![
        Step::Send(message_start(0)),
        Step::Send(event(
            "ping",
            &serde_json::json!({"type": "ping", "x": [1, 2]}),
        )),
        Step::Send(text_delta("Hi")),
        Step::Send(message_delta(&serde_json::json!({
            "input_tokens": 1767, "output_tokens": 3, "server_tool_use": {"web_search_requests": 0},
            "new_field": {"a": 1}
        }))),
        Step::Send(message_delta(&serde_json::json!({
            "input_tokens": 1767, "output_tokens": 9, "cache_read_input_tokens": 100
        }))),
        Step::Send(message_stop()),
    ]));
    let answer = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &request_body("claude-haiku-5-5", 64),
    )
    .await;
    assert_eq!(answer.status, 200);
    let stats = bench.stats("run-deltas");
    assert_eq!(
        (
            stats.input_tokens,
            stats.output_tokens,
            stats.cache_read_tokens,
            stats.ceiling_counted
        ),
        (1767, 9, 100, 0)
    );
}

#[tokio::test]
async fn holds_a_negative_or_float_usage_counts_the_ceiling() {
    for usage in [
        serde_json::json!({"input_tokens": -5, "output_tokens": 6}),
        serde_json::json!({"input_tokens": 1767, "output_tokens": 6.5}),
        serde_json::json!({"input_tokens": "1767", "output_tokens": 6}),
    ] {
        let bench = bench().await;
        let grant = bench.open("run-neg", Some(2.0)).await;
        bench.script(ok_stream(vec![
            Step::Send(message_start(0)),
            Step::Send(message_delta(&usage)),
            Step::Send(message_stop()),
        ]));
        send(
            bench.port,
            Some(("authorization", &bearer(&grant))),
            "",
            &request_body("claude-haiku-5-5", 64),
        )
        .await;
        assert_eq!(bench.stats("run-neg").ceiling_counted, 1, "{usage}");
    }
}

#[tokio::test]
async fn holds_an_error_frame_mid_stream_counts_the_ceiling() {
    let bench = bench().await;
    let grant = bench.open("run-errframe", Some(2.0)).await;
    bench.script(ok_stream(vec![
        Step::Send(message_start(0)),
        Step::Send(text_delta("Hi")),
        Step::Send(event(
            "error",
            &serde_json::json!({"type": "error", "error": {"type": "overloaded_error", "message": "x"}}),
        )),
        Step::Send(message_delta(
            &serde_json::json!({"input_tokens": 10, "output_tokens": 1}),
        )),
        Step::Send(message_stop()),
    ]));
    send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &request_body("claude-haiku-5-5", 64),
    )
    .await;
    let stats = bench.stats("run-errframe");
    assert_eq!((stats.ceiling_counted, stats.input_tokens), (1, 0));
}

#[tokio::test]
async fn holds_an_absurd_json_usage_counts_the_ceiling_and_spares_the_other_runs() {
    let bench = bench().await;
    let a = bench.open("run-absurd", Some(2.0)).await;
    let b = bench.open("run-victim", Some(2.0)).await;
    bench.script(json_answer(
        serde_json::json!({"input_tokens": 10, "output_tokens": 1_000_000_000_000_000_u64}),
        0,
    ));
    let answer = send(
        bench.port,
        Some(("authorization", &bearer(&a))),
        "",
        &no_stream("claude-haiku-5-5", 64),
    )
    .await;
    assert_eq!(answer.status, 200);
    let stats = bench.stats("run-absurd");
    assert_eq!(stats.ceiling_counted, 1);
    assert!(stats.spent_usd < 1.0, "{}", stats.spent_usd);
    bench.script(ok_stream(recorded_stream()));
    let victim = send(
        bench.port,
        Some(("authorization", &bearer(&b))),
        "",
        &request_body("claude-haiku-5-5", 64),
    )
    .await;
    assert_eq!(victim.status, 200, "{}", victim.body);
}

#[tokio::test]
async fn holds_a_huge_max_tokens_is_refused_and_spares_the_shared_balance() {
    let bench = bench().await;
    let a = bench.open("run-huge", Some(2.0)).await;
    let b = bench.open("run-other", Some(2.0)).await;
    let answer = send(
        bench.port,
        Some(("authorization", &bearer(&a))),
        "",
        &request_body("claude-haiku-5-5", 1_000_000_000_000_000),
    )
    .await;
    assert_eq!(answer.status, 400, "refused: above the model's output");
    assert_eq!(bench.stats("run-huge").spent_usd, 0.0);
    bench.script(ok_stream(recorded_stream()));
    let other = send(
        bench.port,
        Some(("authorization", &bearer(&b))),
        "",
        &request_body("claude-haiku-5-5", 64),
    )
    .await;
    assert_eq!(other.status, 200, "{}", other.body);
}

#[tokio::test]
async fn holds_an_answer_ended_on_the_last_chunk_counts_what_it_reported() {
    let bench = bench().await;
    let grant = bench.open("run-lastcut", Some(0.027)).await;
    bench.script(ok_stream(vec![
        Step::Send(message_start(0)),
        Step::Send(format!(
            "{}{}",
            message_delta(&serde_json::json!({"input_tokens": 30, "output_tokens": 6000})),
            message_stop()
        )),
    ]));
    let answer = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &request_body("claude-haiku-5-5", 2000),
    )
    .await;
    assert!(!answer.body.contains("billing_error"));
    let stats = bench.stats("run-lastcut");
    let reported = HAIKU.cost_usd(Usage {
        input: 30,
        output: 6000,
        ..Usage::default()
    });
    assert_eq!(stats.ceiling_counted, 0);
    assert!(stats.spent_usd < 2.0 * reported);
}

#[tokio::test]
async fn holds_billed_extras_in_venice_parameters_are_not_relayed() {
    let bench = bench().await;
    let grant = bench.open("run-extras", Some(2.0)).await;
    bench.script(ok_stream(recorded_stream()));
    let body = serde_json::json!({
        "model": "claude-haiku-5-5", "max_tokens": 64, "stream": true,
        "messages": [{"role": "user", "content": "Read https://example.com/big.pdf"}],
        "venice_parameters": {"enable_web_search": "on", "enable_web_scraping": true, "enable_x_search": true}
    })
    .to_string();
    let answer = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &body,
    )
    .await;
    assert_eq!(answer.status, 200);
    let seen = bench.fake.messages();
    let relayed = String::from_utf8_lossy(&seen[0].body).into_owned();
    assert!(!relayed.contains("venice_parameters") && !relayed.contains("enable_web_search"));
}

// 4. Budget and balance

#[tokio::test]
async fn holds_one_json_call_never_overruns_the_budget() {
    let bench = bench().await;
    let grant = bench.open("run-json-over", Some(0.05)).await;
    bench.script(json_answer(
        serde_json::json!({"input_tokens": 1767, "output_tokens": 40000}),
        0,
    ));
    let answer = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &no_stream("claude-haiku-5-5", 64000),
    )
    .await;
    assert_eq!(answer.status, 402);
    assert!(bench.fake.messages().is_empty());
    assert!(bench.stats("run-json-over").spent_usd <= 0.05);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn holds_concurrent_calls_never_overrun_the_budget_together() {
    let bench = bench().await;
    // At `max_tokens` 4 000 a ceiling is about $0.0357: one fits in $0.05.
    let grant = bench.open("run-race", Some(0.05)).await;
    for _ in 0..8 {
        bench.script(json_answer(
            serde_json::json!({"input_tokens": 1767, "output_tokens": 4000}),
            500,
        ));
    }
    let mut pending = Vec::new();
    for _ in 0..8 {
        let port = bench.port;
        let auth = bearer(&grant);
        let body = no_stream("claude-haiku-5-5", 4000);
        pending.push(tokio::spawn(async move {
            send(port, Some(("authorization", &auth)), "", &body)
                .await
                .status
        }));
    }
    for task in pending {
        task.await.unwrap();
    }
    let stats = bench.stats("run-race");
    assert_eq!(bench.fake.messages().len(), 1);
    assert!(stats.spent_usd <= 0.05, "{}", stats.spent_usd);
}

#[tokio::test]
async fn holds_an_input_that_alone_exceeds_the_budget_is_not_sent() {
    let bench = bench().await;
    let grant = bench.open("run-bigin", Some(0.01)).await;
    bench.script(ok_stream(vec![
        Step::Send(message_start(0)),
        Step::Send(message_delta(
            &serde_json::json!({"input_tokens": 100_000, "output_tokens": 1}),
        )),
        Step::Send(message_stop()),
    ]));
    let body = serde_json::json!({
        "model": "claude-haiku-5-5", "max_tokens": 64, "stream": true,
        "messages": [{"role": "user", "content": "x".repeat(400_000)}]
    })
    .to_string();
    let answer = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &body,
    )
    .await;
    assert_eq!(answer.status, 402);
    assert!(bench.fake.messages().is_empty(), "nothing billed");
}

// 5. Models

#[test]
fn holds_a_duplicated_price_row_keeps_the_dearest() {
    let pricing = serde_json::json!({"models": [
        {"model": "claude-haiku-5-5", "inputPrice": 5.0, "outputPrice": 25.0},
        {"model": "claude-haiku-5-5", "inputPrice": 1.0, "outputPrice": 5.0},
    ]});
    let catalog = text_catalog(&serde_json::from_str(&models_json()).unwrap(), &pricing);
    assert_eq!(catalog["claude-haiku-5-5"].rates.output, 25.0);
    assert_eq!(catalog["claude-haiku-5-5"].rates.input, 5.0);
}

#[tokio::test]
async fn holds_a_raised_price_is_seen_once_the_table_is_read_again() {
    let bench = bench().await;
    let grant = bench.open("run-price", Some(2.0)).await;
    *bench.fake.pricing.lock().unwrap() = Some(
        serde_json::json!({"models": [
            {"model": "claude-haiku-5-5", "inputPrice": 6.0, "outputPrice": 30.0},
            {"model": "kimi-k2-7-code", "inputPrice": 0.5, "outputPrice": 2.0},
        ]})
        .to_string(),
    );
    // Any run opening reads the table again (and so does 00:00 UTC).
    bench.open("run-reader", Some(2.0)).await;
    bench.script(ok_stream(recorded_stream()));
    send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &request_body("claude-haiku-5-5", 64),
    )
    .await;
    let spent = bench.stats("run-price").spent_usd;
    let new = (1767.0 * 6.0 + 6.0 * 30.0) / 1_000_000.0;
    assert!(
        (spent - crate::code::guard::round_usd(new)).abs() < 1e-6,
        "{spent}"
    );
}

#[test]
fn holds_a_zero_price_text_model_is_on_the_list() {
    let pricing = serde_json::json!({"models": [
        {"model": "kimi-k2-7-code", "inputPrice": 0.0, "outputPrice": 0.0},
    ]});
    let catalog = text_catalog(&serde_json::from_str(&models_json()).unwrap(), &pricing);
    assert!(catalog.contains_key("kimi-k2-7-code"));
}

// 6. Connections

#[tokio::test]
async fn holds_sixteen_idle_connections_without_token_never_stall_the_engine() {
    let bench = bench().await;
    let grant = bench.open("run-slow", Some(2.0)).await;
    let mut idle = Vec::new();
    for _ in 0..CONNECTIONS {
        idle.push(TcpStream::connect(("127.0.0.1", bench.port)).await.unwrap());
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    bench.script(ok_stream(recorded_stream()));
    let started = Instant::now();
    let answer = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &request_body("claude-haiku-5-5", 64),
    )
    .await;
    assert_eq!(answer.status, 200);
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "{:?}",
        started.elapsed()
    );
    drop(idle);
}

#[tokio::test]
async fn holds_a_client_that_stops_reading_loses_its_place_at_the_deadline() {
    let bench = bench_with(Duration::from_millis(500)).await;
    let grant = bench.open("run-stuck", Some(50.0)).await;
    let mut steps = vec![Step::Send(message_start(0))];
    for _ in 0..400 {
        steps.push(Step::Send(text_delta(&"z".repeat(64 * 1024))));
    }
    steps.push(Step::Send(message_delta(
        &serde_json::json!({"input_tokens": 10, "output_tokens": 1}),
    )));
    steps.push(Step::Send(message_stop()));
    bench.script(Script {
        status: 200,
        headers: vec![("content-type", "text/event-stream".into())],
        steps,
    });
    let body = request_body("kimi-k2-7-code", 64);
    let mut client = TcpStream::connect(("127.0.0.1", bench.port)).await.unwrap();
    client
        .write_all(
            format!(
                "POST /v1/messages HTTP/1.1\r\nhost: 127.0.0.1:{}\r\nauthorization: {}\r\ncontent-length: {}\r\n\r\n{body}",
                bench.port,
                bearer(&grant),
                body.len()
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(4)).await;
    let flights = bench.service.flights().len();
    let in_run = bench
        .service
        .run("run-stuck")
        .unwrap()
        .lock()
        .in_flight
        .len();
    assert_eq!((flights, in_run), (0, 0));
    drop(client);
}

#[tokio::test]
async fn holds_a_gigabyte_body_is_refused_before_it_is_read() {
    let bench = bench().await;
    let grant = bench.open("run-big", Some(2.0)).await;
    let started = Instant::now();
    let answer = raw(
        bench.port,
        &format!(
            "POST /v1/messages HTTP/1.1\r\nhost: 127.0.0.1:{}\r\nauthorization: {}\r\ncontent-length: 1073741824\r\n\r\n{{",
            bench.port,
            bearer(&grant)
        ),
    )
    .await;
    assert!(answer.starts_with("HTTP/1.1 413"), "{answer}");
    assert!(started.elapsed() < Duration::from_secs(2));
    let answer = raw(
        bench.port,
        &format!(
            "POST /v1/messages HTTP/1.1\r\nhost: 127.0.0.1:{}\r\nauthorization: {}\r\ntransfer-encoding: chunked\r\n\r\n",
            bench.port,
            bearer(&grant)
        ),
    )
    .await;
    assert!(answer.starts_with("HTTP/1.1 411"), "{answer}");
}

// 7. Errors

#[tokio::test]
async fn holds_fatal_operator_codes_are_never_retried() {
    let bench = bench().await;
    let grant = bench.open("run-451", Some(2.0)).await;
    for status in [451_u16, 410] {
        bench.script(Script {
            status,
            headers: vec![("content-type", "application/json".into())],
            steps: vec![Step::Send(r#"{"error":"blocked","code":"X"}"#.into())],
        });
        let answer = send(
            bench.port,
            Some(("authorization", &bearer(&grant))),
            "",
            &request_body("claude-haiku-5-5", 64),
        )
        .await;
        assert_eq!(
            (answer.status, error_type(&answer).as_str()),
            (403, "permission_error"),
            "{status}"
        );
    }
}
