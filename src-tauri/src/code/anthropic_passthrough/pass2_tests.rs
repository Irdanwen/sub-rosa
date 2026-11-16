//! The second pass (ADR-0128, second addendum): the operator's cost, the
//! closed body, the prices, the fixed errors, the bounds, the connections.

use std::time::Instant;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;

use super::super::*;
use super::*;

fn with_cost(steps: Vec<Step>, micro: &str) -> Script {
    let mut script = ok_stream(steps);
    script
        .headers
        .push(("x-carpe-cost-usdc-micro", micro.to_string()));
    script
}

async fn call(bench: &Bench, grant: &Grant, body: &str) -> Answer {
    send(
        bench.port,
        Some(("authorization", &bearer(grant))),
        "",
        body,
    )
    .await
}

// ---------------------------------------------------------------------------
// 1. The operator's cost
// ---------------------------------------------------------------------------

#[tokio::test]
async fn the_operator_cost_counts_when_it_is_higher() {
    let bench = bench().await;
    let grant = bench.open("run-cost", Some(2.0)).await;
    // The usage prices at about $0.0018; the operator says $0.005.
    bench.script(with_cost(recorded_stream(), "5000"));
    call(&bench, &grant, &request_body("claude-haiku-5-5", 64)).await;
    let stats = bench.stats("run-cost");
    assert!(
        (stats.spent_usd - 0.005).abs() < 1e-9,
        "{}",
        stats.spent_usd
    );
    assert_eq!(stats.cost_unreported, 0);
    // Lower than the usage: the usage counts.
    bench.script(with_cost(recorded_stream(), "1"));
    call(&bench, &grant, &request_body("claude-haiku-5-5", 64)).await;
    let usage = HAIKU.cost_usd(Usage {
        input: 1767,
        output: 6,
        ..Usage::default()
    });
    let stats = bench.stats("run-cost");
    assert!((stats.spent_usd - crate::code::guard::round_usd(0.005 + usage)).abs() < 1e-9);
}

#[tokio::test]
async fn a_missing_cost_header_is_noted_and_an_unreadable_one_counts_the_ceiling() {
    let bench = bench().await;
    let grant = bench.open("run-cost2", Some(2.0)).await;
    bench.script(ok_stream(recorded_stream()));
    call(&bench, &grant, &request_body("claude-haiku-5-5", 64)).await;
    assert_eq!(bench.stats("run-cost2").cost_unreported, 1);
    bench.script(with_cost(recorded_stream(), "about a cent"));
    let body = request_body("claude-haiku-5-5", 64);
    call(&bench, &grant, &body).await;
    let stats = bench.stats("run-cost2");
    assert_eq!(stats.ceiling_counted, 1);
    let usage = HAIKU.cost_usd(Usage {
        input: 1767,
        output: 6,
        ..Usage::default()
    });
    let ceiling = HAIKU.ceiling_usd(body.len() as u64, 64, true);
    assert!(
        stats.spent_usd
            >= crate::code::guard::round_usd(
                usage + HAIKU.ceiling_usd(body.len() as u64, 64, false)
            ) - 1e-9
    );
    assert!(stats.spent_usd <= usage + ceiling + 1e-6);
}

#[tokio::test]
async fn an_absurd_operator_cost_is_not_believed() {
    let bench = bench().await;
    let grant = bench.open("run-cost3", Some(2.0)).await;
    bench.script(with_cost(recorded_stream(), "999999999999999"));
    call(&bench, &grant, &request_body("claude-haiku-5-5", 64)).await;
    let stats = bench.stats("run-cost3");
    assert_eq!(stats.ceiling_counted, 1);
    assert!(stats.spent_usd < 1.0);
}

// ---------------------------------------------------------------------------
// 2. The closed body
// ---------------------------------------------------------------------------

#[tokio::test]
async fn fields_off_the_list_and_server_tools_are_not_relayed() {
    let bench = bench().await;
    let grant = bench.open("run-body", Some(2.0)).await;
    bench.script(ok_stream(recorded_stream()));
    let body = serde_json::json!({
        "model": "claude-haiku-5-5", "max_tokens": 64, "stream": true,
        "system": [{"type": "text", "text": "Be brief.", "cache_control": {"type": "ephemeral"}}],
        "messages": [{"role": "user", "content": "Say hi."}],
        "venice_parameters": {"enable_web_search": "on", "enable_web_scraping": true},
        "mcp_servers": [{"type": "url", "url": "https://example.test"}],
        "service_tier": "priority",
        "tools": [
            {"name": "Read", "input_schema": {"type": "object"}},
            {"type": "web_search_20250305", "name": "web_search"},
            {"type": "custom", "name": "Edit", "input_schema": {"type": "object"}}
        ]
    })
    .to_string();
    let answer = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "anthropic-beta: claude-code-20250219,context-1m-2025-08-07\r\n",
        &body,
    )
    .await;
    assert_eq!(answer.status, 200);
    let seen = bench.fake.messages();
    let relayed: serde_json::Value = serde_json::from_slice(&seen[0].body).unwrap();
    let names: Vec<&str> = relayed
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        names,
        vec![
            "max_tokens",
            "messages",
            "model",
            "stream",
            "system",
            "tools"
        ]
    );
    let tools: Vec<&str> = relayed["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(tools, vec!["Read", "Edit"]);
    assert_eq!(relayed["system"][0]["cache_control"]["type"], "ephemeral");
    assert_eq!(
        seen[0].header("anthropic-beta"),
        Some("claude-code-20250219")
    );
    let log = bench.service.logged.lock().unwrap().join("\n");
    assert!(log.contains("venice_parameters") && log.contains("context-1m-2025-08-07"));
    assert!(
        !log.contains("enable_web_search"),
        "values are never logged"
    );
}

#[tokio::test]
async fn a_document_read_from_an_address_is_refused() {
    let bench = bench().await;
    let grant = bench.open("run-url", Some(2.0)).await;
    for source in [
        serde_json::json!({"type": "url", "url": "https://example.test/big.pdf"}),
        serde_json::json!({"type": "file", "file_id": "file_1"}),
    ] {
        let body = serde_json::json!({
            "model": "claude-haiku-5-5", "max_tokens": 64,
            "messages": [{"role": "user", "content": [
                {"type": "document", "source": source},
                {"type": "text", "text": "Summarize."}
            ]}]
        })
        .to_string();
        let answer = call(&bench, &grant, &body).await;
        assert_eq!(answer.status, 400, "{}", answer.body);
    }
    assert!(bench.fake.messages().is_empty());
}

#[test]
fn a_one_hour_cache_raises_the_ceiling_and_its_writes_cost_more() {
    let short = HAIKU.ceiling_usd(1000, 10, false);
    let long = HAIKU.ceiling_usd(1000, 10, true);
    assert!(long > short);
    let usage = Usage {
        cache_creation: 1000,
        cache_creation_1h: 1000,
        ..Usage::default()
    };
    // At least twice the input price for each token written for an hour.
    assert!(HAIKU.cost_usd(usage) >= 1000.0 * 2.0 * HAIKU.input / 1_000_000.0 - 1e-12);
    let filtered = body::filter(
        br#"{"model":"m","max_tokens":5,"messages":[{"role":"user","content":[{"type":"text","text":"x","cache_control":{"type":"ephemeral","ttl":"1h"}}]}]}"#,
    )
    .unwrap();
    assert!(filtered.long_cache);
}

// ---------------------------------------------------------------------------
// 3. Prices
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_price_that_changes_during_a_run_counts_at_the_higher() {
    let bench = bench().await;
    let grant = bench.open("run-price", Some(2.0)).await;
    let table = |input: f64, output: f64| {
        serde_json::json!({"models": [
            {"model": "claude-haiku-5-5", "inputPrice": input, "outputPrice": output},
            {"model": "kimi-k2-7-code", "inputPrice": 0.5, "outputPrice": 2.0},
        ]})
        .to_string()
    };
    // The operator raises its price; a run opening reads the table again.
    *bench.fake.pricing.lock().unwrap() = Some(table(6.0, 30.0));
    bench.open("run-other", Some(2.0)).await;
    bench.script(ok_stream(recorded_stream()));
    call(&bench, &grant, &request_body("claude-haiku-5-5", 64)).await;
    let high = (1767.0 * 6.0 + 6.0 * 30.0) / 1_000_000.0;
    let spent = bench.stats("run-price").spent_usd;
    assert!(
        (spent - crate::code::guard::round_usd(high)).abs() < 1e-9,
        "{spent}"
    );
    // It falls again: this run still counts at the higher of the two.
    *bench.fake.pricing.lock().unwrap() = Some(table(0.1, 0.1));
    bench.open("run-third", Some(2.0)).await;
    bench.script(ok_stream(recorded_stream()));
    call(&bench, &grant, &request_body("claude-haiku-5-5", 64)).await;
    let spent = bench.stats("run-price").spent_usd;
    assert!(
        (spent - crate::code::guard::round_usd(2.0 * high)).abs() < 1e-9,
        "{spent}"
    );
}

#[test]
fn the_catalog_is_trusted_fifteen_minutes_and_never_past_midnight_utc() {
    let read_at = Instant::now();
    let day = chrono::NaiveDate::from_ymd_opt(2026, 11, 14).unwrap();
    let next = chrono::NaiveDate::from_ymd_opt(2026, 11, 15).unwrap();
    assert!(catalog_fresh(
        read_at,
        day,
        read_at + Duration::from_secs(60),
        day
    ));
    assert!(!catalog_fresh(read_at, day, read_at + CATALOG_FRESH, day));
    assert!(!catalog_fresh(
        read_at,
        day,
        read_at + Duration::from_secs(60),
        next
    ));
}

#[tokio::test]
async fn the_catalog_is_read_again_when_a_run_opens() {
    let bench = bench().await;
    bench.open("run-a", Some(2.0)).await;
    let reads = || {
        bench
            .fake
            .seen
            .lock()
            .unwrap()
            .iter()
            .filter(|seen| seen.target == "/pricing")
            .count()
    };
    let before = reads();
    bench.open("run-b", Some(2.0)).await;
    assert_eq!(reads(), before + 1);
}

// ---------------------------------------------------------------------------
// 5. Bounds
// ---------------------------------------------------------------------------

#[tokio::test]
async fn max_tokens_above_the_models_output_is_refused() {
    let bench = bench().await;
    let grant = bench.open("run-max", Some(50.0)).await;
    let answer = call(&bench, &grant, &request_body("claude-haiku-5-5", 128_001)).await;
    assert_eq!(answer.status, 400);
    let answer = call(
        &bench,
        &grant,
        &request_body("claude-haiku-5-5", 1_000_000_000_000_000),
    )
    .await;
    assert_eq!(answer.status, 400);
    assert!(bench.fake.messages().is_empty());
}

#[tokio::test]
async fn an_impossible_usage_counts_the_ceiling_and_spares_the_other_runs() {
    let bench = bench().await;
    let grant = bench.open("run-absurd", Some(2.0)).await;
    let other = bench.open("run-victim", Some(2.0)).await;
    bench.script(ok_stream(vec![
        Step::Send(message_start(0)),
        Step::Send(message_delta(
            &serde_json::json!({"input_tokens": 10, "output_tokens": 1_000_000_000_000_000_u64}),
        )),
        Step::Send(message_stop()),
    ]));
    let body = request_body("claude-haiku-5-5", 64);
    call(&bench, &grant, &body).await;
    let stats = bench.stats("run-absurd");
    assert_eq!(stats.ceiling_counted, 1);
    assert!(stats.spent_usd < 1.0, "{}", stats.spent_usd);
    bench.script(ok_stream(recorded_stream()));
    let answer = call(&bench, &other, &request_body("claude-haiku-5-5", 64)).await;
    assert_eq!(answer.status, 200, "{}", answer.body);
}

#[tokio::test]
async fn the_balance_sentence_names_what_the_operator_reported() {
    let bench = bench().await;
    *bench.fake.credits.lock().unwrap() = Some(51.0); // $0.51
    let grant = bench.open("run-say", Some(2.0)).await;
    let answer = call(&bench, &grant, &request_body("claude-haiku-5-5", 4000)).await;
    assert_eq!(answer.status, 402);
    assert!(answer.body.contains("$0.51"), "{}", answer.body);
    assert!(!answer.body.contains("$0.00"));
}

// ---------------------------------------------------------------------------
// 6. Connections
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn idle_connections_reopened_in_a_loop_never_stall_the_engine() {
    let bench = bench().await;
    let grant = bench.open("run-idle", Some(2.0)).await;
    let port = bench.port;
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flood = {
        let stop = stop.clone();
        tokio::spawn(async move {
            while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                let mut idle = Vec::new();
                for _ in 0..CONNECTIONS {
                    if let Ok(stream) = TcpStream::connect(("127.0.0.1", port)).await {
                        idle.push(stream);
                    }
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
    };
    tokio::time::sleep(Duration::from_millis(200)).await;
    bench.script(ok_stream(recorded_stream()));
    let started = Instant::now();
    let answer = call(&bench, &grant, &request_body("claude-haiku-5-5", 64)).await;
    let waited = started.elapsed();
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    let _ = flood.await;
    assert_eq!(answer.status, 200);
    assert!(waited < Duration::from_secs(1), "{waited:?}");
}

#[tokio::test]
async fn a_foreign_or_missing_host_is_refused() {
    let bench = bench().await;
    let grant = bench.open("run-host", Some(2.0)).await;
    let body = request_body("claude-haiku-5-5", 64);
    for host in [
        "host: attacker.example:8080\r\n".to_string(),
        format!("host: 127.0.0.1:{}\r\n", bench.port + 1),
        String::new(),
    ] {
        let mut stream = TcpStream::connect(("127.0.0.1", bench.port)).await.unwrap();
        let request = format!(
            "POST /v1/messages HTTP/1.1\r\n{host}authorization: {}\r\ncontent-length: {}\r\n\r\n{body}",
            bearer(&grant),
            body.len()
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut out = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut out)).await;
        assert!(
            String::from_utf8_lossy(&out).starts_with("HTTP/1.1 403"),
            "{host}"
        );
    }
    // `localhost` with this port is ours.
    bench.script(ok_stream(recorded_stream()));
    let answer = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &body,
    )
    .await;
    assert_eq!(answer.status, 200);
    assert!(host_is_ours(
        Some(&format!("localhost:{}", bench.port)),
        bench.port
    ));
    assert!(bench.fake.messages().len() == 1);
}

#[tokio::test]
async fn a_client_that_stops_reading_is_cut_at_the_deadline() {
    let bench = bench_with(Duration::from_millis(500)).await;
    let grant = bench.open("run-stuck", Some(50.0)).await;
    let mut steps = vec![Step::Send(message_start(0))];
    for _ in 0..200 {
        steps.push(Step::Send(text_delta(&"z".repeat(32 * 1024))));
    }
    steps.push(Step::Send(message_delta(
        &serde_json::json!({"input_tokens": 10, "output_tokens": 1}),
    )));
    steps.push(Step::Send(message_stop()));
    bench.script(ok_stream(steps));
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
    let run = bench.service.run("run-stuck").unwrap();
    assert_eq!((flights, run.in_flight()), (0, 0));
    assert_eq!(run.stats().ceiling_counted, 1);
    drop(client);
}

// ---------------------------------------------------------------------------
// The rest
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn closing_a_run_cuts_its_answer_and_counts_it() {
    let bench = bench().await;
    let grant = bench.open("run-close", Some(2.0)).await;
    let mut steps = vec![Step::Send(message_start(0))];
    for _ in 0..20 {
        steps.push(Step::Wait(100));
        steps.push(Step::Send(text_delta("abc ")));
    }
    steps.push(Step::Send(message_delta(
        &serde_json::json!({"input_tokens": 1767, "output_tokens": 40}),
    )));
    steps.push(Step::Send(message_stop()));
    bench.script(ok_stream(steps));
    let (port, auth) = (bench.port, bearer(&grant));
    let body = request_body("claude-haiku-5-5", 64);
    let pending =
        tokio::spawn(async move { send(port, Some(("authorization", &auth)), "", &body).await });
    tokio::time::sleep(Duration::from_millis(400)).await;
    let closed = bench.service.close_run("run-close").await.unwrap();
    let answer = pending.await.unwrap();
    assert!(!answer.body.contains("message_stop"), "the answer went on");
    assert!(answer.body.contains("permission_error"));
    assert_eq!((closed.requests, closed.ceiling_counted), (1, 1));
    assert!(closed.spent_usd > 0.0);
    // The token is dead, and the run cannot be opened again under its id.
    let again = call(&bench, &grant, &request_body("claude-haiku-5-5", 64)).await;
    assert_eq!(again.status, 401);
}

#[tokio::test]
async fn a_run_id_cannot_be_opened_twice() {
    let bench = bench().await;
    bench.open("run-twice", Some(2.0)).await;
    let refused = bench
        .service
        .open_run(
            bench.port,
            OpenRun {
                run_id: "run-twice".into(),
                model: "claude-haiku-5-5".into(),
                small_fast_model: None,
                budget_usd: Some(50.0),
                low_balance_usd: None,
                tools: None,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(refused.status, 400);
    assert_eq!(bench.stats("run-twice").budget_usd, 2.0);
}

#[tokio::test]
async fn an_answer_ended_on_the_chunk_that_passes_the_budget_counts_its_usage() {
    let bench = bench().await;
    // The ceiling at `max_tokens` 2 000 is about $0.026; the last chunk
    // announces 6 000 output tokens ($0.03) and the end together.
    let grant = bench.open("run-lastcut", Some(0.027)).await;
    bench.script(ok_stream(vec![
        Step::Send(message_start(0)),
        Step::Send(format!(
            "{}{}",
            message_delta(&serde_json::json!({"input_tokens": 30, "output_tokens": 6000})),
            message_stop()
        )),
    ]));
    let answer = call(&bench, &grant, &request_body("claude-haiku-5-5", 2000)).await;
    assert!(
        answer.body.contains("message_stop"),
        "billed whole, handed on whole"
    );
    let stats = bench.stats("run-lastcut");
    let reported = HAIKU.cost_usd(Usage {
        input: 30,
        output: 6000,
        ..Usage::default()
    });
    assert_eq!(stats.ceiling_counted, 0);
    assert!((stats.spent_usd - crate::code::guard::round_usd(reported)).abs() < 1e-9);
    let next = call(&bench, &grant, &request_body("claude-haiku-5-5", 64)).await;
    assert_eq!(next.status, 402);
}

#[tokio::test]
async fn a_cut_after_the_usage_was_announced_counts_it_not_the_ceiling() {
    let bench = bench().await;
    let grant = bench.open("run-announced", Some(2.0)).await;
    bench.script(ok_stream(vec![
        Step::Send(message_start(0)),
        Step::Send(message_delta(
            &serde_json::json!({"input_tokens": 1767, "output_tokens": 6}),
        )),
        Step::Cut,
    ]));
    let body = request_body("claude-haiku-5-5", 32000);
    call(&bench, &grant, &body).await;
    let stats = bench.stats("run-announced");
    let announced = HAIKU.cost_usd(Usage {
        input: 1767,
        output: 6,
        ..Usage::default()
    });
    assert_eq!(stats.ceiling_counted, 1);
    assert!(stats.spent_usd < HAIKU.ceiling_usd(body.len() as u64, 32000, false) / 4.0);
    assert!(stats.spent_usd >= crate::code::guard::round_usd(announced) - 1e-9);
}

#[test]
fn a_run_keeps_its_token_out_of_debug() {
    let run = PassRun {
        run_id: "r".into(),
        token: Redacted::new("0123456789abcdef".to_string()),
        credential: Credential {
            root: "http://127.0.0.1:9".into(),
            key: Redacted::new(KEY.to_string()),
        },
        low_balance_usd: 0.5,
        tools: None,
        closed: AtomicBool::new(false),
        prices: Mutex::new(HashMap::new()),
        state: Mutex::new(RunState::default()),
    };
    let printed = format!("{run:?}");
    assert!(!printed.contains("0123456789abcdef"));
    assert!(!printed.contains(&KEY[4..]));
}

#[tokio::test]
async fn budget_and_reserve_hold_at_their_exact_limits() {
    let bench = bench().await;
    let body = request_body("claude-haiku-5-5", 64);
    let ceiling = HAIKU.ceiling_usd(body.len() as u64, 64, false);
    // A budget exactly the ceiling: let through.
    let grant = bench.open("run-exact", Some(ceiling)).await;
    bench.script(ok_stream(recorded_stream()));
    assert_eq!(call(&bench, &grant, &body).await.status, 200);
    // A balance that would fall exactly to the reserve: refused.
    let bench = bench_with(WRITE_DEADLINE).await;
    *bench.fake.credits.lock().unwrap() = Some(100.0); // $1.00
    let grant = bench
        .service
        .open_run(
            bench.port,
            OpenRun {
                run_id: "run-floor".into(),
                model: "claude-haiku-5-5".into(),
                small_fast_model: None,
                budget_usd: Some(2.0),
                low_balance_usd: Some(1.0 - ceiling),
                tools: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(call(&bench, &grant, &body).await.status, 402);
    // A cent above the reserve: let through.
    let grant = bench
        .service
        .open_run(
            bench.port,
            OpenRun {
                run_id: "run-floor-2".into(),
                model: "claude-haiku-5-5".into(),
                small_fast_model: None,
                budget_usd: Some(2.0),
                low_balance_usd: Some(1.0 - ceiling - 0.01),
                tools: None,
            },
        )
        .await
        .unwrap();
    bench.script(ok_stream(recorded_stream()));
    assert_eq!(call(&bench, &grant, &body).await.status, 200);
}

#[tokio::test]
async fn the_catalog_belongs_to_the_address_it_was_read_from() {
    let bench = bench().await;
    bench.open("run-root", Some(2.0)).await;
    // Another operator address: its own table is read, never the cached one.
    let other = Arc::new(Fake::default());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let other_root = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    tokio::spawn(fake_serve(listener, other.clone()));
    bench.service.catalog(&other_root, false).await.unwrap();
    assert!(other
        .seen
        .lock()
        .unwrap()
        .iter()
        .any(|seen| seen.target == "/pricing"));
}
