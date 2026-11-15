//! The six essays of the audit's counter-check of the second pass
//! (2026-11-14, `_pilot/audit-c42/essais/audit2_passe2.rs`), kept as
//! non-regression tests: each `defect_*` now asserts its fault is gone, a
//! `note_*` keeps the fact it recorded. Then the catalog's freshness, held
//! at the call.

use std::time::{Duration, Instant};

use tokio::net::TcpStream;

use super::super::*;
use super::*;

fn sonnet_like_pricing() -> String {
    serde_json::json!({"models": [
        {"model": "claude-haiku-5-5", "inputPrice": 3.0, "outputPrice": 15.0,
         "cacheInputPrice": 0.3, "cacheWritePrice": 3.75},
        {"model": "kimi-k2-7-code", "inputPrice": 0.5, "outputPrice": 2.0},
    ]})
    .to_string()
}

fn body_with(extra: serde_json::Value, content: serde_json::Value) -> String {
    let mut body = serde_json::json!({
        "model": "claude-haiku-5-5", "max_tokens": 64, "stream": true,
        "messages": [{"role": "user", "content": content}]
    });
    if let (Some(target), serde_json::Value::Object(more)) = (body.as_object_mut(), extra) {
        target.extend(more);
    }
    body.to_string()
}

#[tokio::test]
async fn holds_a_ceiling_that_does_not_fit_says_so_with_its_amounts() {
    let bench = bench().await;
    let grant = bench.open("run-sentence", Some(0.5)).await;
    let body = body_with(
        serde_json::json!({}),
        serde_json::json!("x".repeat(400_000)),
    );
    let answer = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &body,
    )
    .await;
    let stats = bench.stats("run-sentence");
    assert_eq!(answer.status, 402);
    assert_eq!(error_type(&answer), "billing_error");
    assert!(
        !answer.body.contains("has reached its budget"),
        "{}",
        answer.body
    );
    assert!(
        answer.body.contains("may cost up to") && answer.body.contains("($0.5000)"),
        "{}",
        answer.body
    );
    assert_eq!(
        (stats.spent_usd, stats.ceiling_refused, stats.refused),
        (0.0, 1, 1)
    );
    // A budget really reached keeps its own sentence, and its own count.
    let bench = super::bench().await;
    let grant = bench.open("run-reached", Some(0.017)).await;
    let mut steps = vec![Step::Send(message_start(0))];
    for _ in 0..40 {
        steps.push(Step::Send(text_delta(&"x".repeat(2000))));
    }
    bench.script(ok_stream(steps));
    send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &request_body("claude-haiku-5-5", 100),
    )
    .await;
    let answer = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &request_body("claude-haiku-5-5", 64),
    )
    .await;
    assert!(
        answer.body.contains("has reached its budget"),
        "{}",
        answer.body
    );
    assert_eq!(bench.stats("run-reached").ceiling_refused, 0);
}

/// A Claude Code sized request (500 KB of context, `max_tokens` 32 000) on
/// a Sonnet-class price, under the default $2 budget, with nothing spent:
/// its ceiling (about $2.40) does not fit, though cached it would cost a
/// few cents (ADR-0128: C4.3 sets the engine's output and budget for it).
#[tokio::test]
async fn note_a_claude_code_sized_request_does_not_fit_the_default_budget() {
    let bench = bench().await;
    *bench.fake.pricing.lock().unwrap() = Some(sonnet_like_pricing());
    let grant = bench.open("run-cc", None).await;
    let body = serde_json::json!({
        "model": "claude-haiku-5-5", "max_tokens": 32000, "stream": true,
        "system": [{"type": "text", "text": "s".repeat(80_000),
                    "cache_control": {"type": "ephemeral"}}],
        "messages": [{"role": "user", "content": "c".repeat(420_000)}]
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
    assert!(answer.body.contains("may cost up to"), "{}", answer.body);
    assert!(bench.fake.messages().is_empty());
}

/// `max_tokens` over the model's limit is refused; the engine's variables
/// do not set `CLAUDE_CODE_MAX_OUTPUT_TOKENS` (C4.3's to set).
#[tokio::test]
async fn note_max_tokens_over_the_model_limit_is_refused_and_not_set_for_the_engine() {
    let bench = bench().await;
    let grant = bench.open("run-max", Some(50.0)).await;
    let answer = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &request_body("kimi-k2-7-code", 65_537),
    )
    .await;
    assert_eq!(answer.status, 400);
    let env: HashMap<_, _> = grant.engine_env().into_iter().collect();
    assert!(!env.contains_key("CLAUDE_CODE_MAX_OUTPUT_TOKENS"));
}

#[tokio::test]
async fn holds_top_level_spellings_do_not_pass() {
    let bench = bench().await;
    let grant = bench.open("run-body", Some(5.0)).await;
    let raw_dup = r#"{"model":"kimi-k2-7-code","max_tokens":64,"stream":true,"venice_parameters":{"enable_web_search":"on"},"messages":[{"role":"user","content":"hi"}],"venice_parameters":{"enable_x_search":true},"Venice_Parameters":{"enable_web_scraping":true},"VENICE_PARAMETERS":{},"model":"claude-haiku-5-5","tools":[{"type":"web_search_20250305","name":"web_search"},{"name":"ok","input_schema":{"type":"object"}}]}"#;
    bench.script(ok_stream(recorded_stream()));
    let answer = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        raw_dup,
    )
    .await;
    assert_eq!(answer.status, 200);
    let seen = bench.fake.messages();
    let sent: serde_json::Value = serde_json::from_slice(&seen[0].body).unwrap();
    let text = sent.to_string().to_ascii_lowercase();
    assert!(!text.contains("venice"));
    assert!(!text.contains("web_search_2025"));
    assert_eq!(sent["model"], "claude-haiku-5-5");
    let answer = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &body_with(
            serde_json::json!({}),
            serde_json::json!([{"type": "image", "source": {"type": "URL", "url": "https://x.test/a.png"}}]),
        ),
    )
    .await;
    assert_eq!(answer.status, 400);
}

#[tokio::test]
async fn holds_nested_fields_are_removed_and_foreign_block_types_refused() {
    let bench = bench().await;
    let grant = bench.open("run-nest", Some(5.0)).await;
    // Hidden in kept fields and in a block: removed, the rest relayed.
    bench.script(ok_stream(recorded_stream()));
    let body = body_with(
        serde_json::json!({
            "metadata": {"user_id": "u", "venice_parameters": {"enable_web_search": "on"}},
            "thinking": {"type": "enabled", "budget_tokens": 32, "venice_parameters": {"enable_x_search": true}}
        }),
        serde_json::json!([
            {"type": "text", "text": "what is in this?", "venice_parameters": {"enable_web_scraping": true}},
        ]),
    );
    let answer = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &body,
    )
    .await;
    assert_eq!(answer.status, 200);
    let sent = String::from_utf8_lossy(&bench.fake.messages()[0].body).into_owned();
    assert!(!sent.contains("venice_parameters"), "{sent}");
    assert!(sent.contains("\"user_id\":\"u\"") && sent.contains("\"budget_tokens\":32"));
    // A block in another API's shape, read from an address: refused.
    for block in [
        serde_json::json!({"type": "image_url", "image_url": {"url": "https://x.test/a.png"}}),
        serde_json::json!({"type": "video_url", "video_url": {"url": "https://www.youtube.com/watch?v=x"}}),
        serde_json::json!({"type": "input_audio", "input_audio": {"data": "AAAA", "format": "wav"}}),
    ] {
        let answer = send(
            bench.port,
            Some(("authorization", &bearer(&grant))),
            "",
            &body_with(serde_json::json!({}), serde_json::json!([block])),
        )
        .await;
        assert_eq!(answer.status, 400, "{block}");
    }
    assert_eq!(bench.fake.messages().len(), 1);
}

#[tokio::test]
async fn holds_sixty_four_silent_connections_never_close_the_engine_out() {
    let bench = bench().await;
    let grant = bench.open("run-room", Some(2.0)).await;
    let mut idle = Vec::new();
    for _ in 0..WAITING_CONNECTIONS {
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
    assert!(started.elapsed() < Duration::from_secs(3));
    drop(idle);
}

/// Past 00:00 UTC the next call reads the table again, whatever the
/// freshness of the last read: a request counts at the new day's price.
#[tokio::test]
async fn holds_the_catalog_is_read_again_at_the_call_after_midnight_utc() {
    let bench = bench().await;
    let grant = bench.open("run-midnight", Some(2.0)).await;
    *bench.fake.pricing.lock().unwrap() = Some(sonnet_like_pricing());
    bench
        .service
        .days_ahead
        .store(1, std::sync::atomic::Ordering::SeqCst);
    bench.script(ok_stream(recorded_stream()));
    send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &request_body("claude-haiku-5-5", 64),
    )
    .await;
    let new = (1767.0 * 3.0 + 6.0 * 15.0) / 1_000_000.0;
    let spent = bench.stats("run-midnight").spent_usd;
    assert!(
        (spent - crate::code::guard::round_usd(new)).abs() < 1e-9,
        "{spent}"
    );
}
