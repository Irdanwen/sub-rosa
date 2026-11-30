//! The passthrough against a fake Carpe Diem that replays real streams
//! (recorded 2026-11-14 from `claude-haiku-5-5`), cut ones and ones without
//! usage included. No test reaches the network.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

use super::meter::{Meter, CACHE_WRITE_FALLBACK, OPERATOR_PROMPT_ALLOWANCE, OUTPUT_ALLOWANCE};
use super::*;

/// The key the fake operator expects. Must never reach an answer or a log.
const KEY: &str = "cdm_SENTINEL_7f3c9e1a_NEVER_SHOWN";

// ---------------------------------------------------------------------------
// The fake operator
// ---------------------------------------------------------------------------

/// One step of a scripted answer.
#[derive(Clone)]
enum Step {
    /// Bytes sent as one chunk.
    Send(String),
    /// A pause before the next step.
    Wait(u64),
    /// The connection is closed with no end of the chunked body.
    Cut,
}

#[derive(Clone)]
struct Script {
    status: u16,
    headers: Vec<(&'static str, String)>,
    steps: Vec<Step>,
}

#[derive(Clone, Debug)]
struct Seen {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

#[derive(Default)]
struct Fake {
    /// Answers to `/v1/messages`, in order.
    scripts: Mutex<VecDeque<Script>>,
    /// The balance `/v1/credits` reports, in credits; `None` answers 500.
    credits: Mutex<Option<f64>>,
    /// `/v1/models` and `/pricing` answer 500.
    catalog_down: Mutex<bool>,
    seen: Mutex<Vec<Seen>>,
    /// A price table that replaces the default one.
    pricing: Mutex<Option<String>>,
}

impl Fake {
    fn messages(&self) -> Vec<Seen> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|seen| seen.target.starts_with("/v1/messages"))
            .cloned()
            .collect()
    }
}

fn models_json() -> String {
    serde_json::json!({"data": [
        {"id": "claude-haiku-5-5", "carpe_diem_type": "text",
         "max_completion_tokens": 128_000, "context_length": 1_000_000},
        {"id": "kimi-k2-7-code", "carpe_diem_type": "text",
         "max_completion_tokens": 65_536, "context_length": 256_000},
        {"id": "text-without-price", "carpe_diem_type": "text",
         "max_completion_tokens": 1000, "context_length": 1000},
        {"id": "flux-image", "carpe_diem_type": "image"},
    ]})
    .to_string()
}

fn pricing_json() -> String {
    serde_json::json!({"models": [
        {"model": "claude-haiku-5-5", "inputPrice": 1.0, "outputPrice": 5.0,
         "cacheInputPrice": 0.1, "cacheWritePrice": 1.25},
        {"model": "kimi-k2-7-code", "inputPrice": 0.5, "outputPrice": 2.0},
        {"model": "flux-image", "inputPrice": 1.0, "outputPrice": 1.0},
        {"model": "text-without-price", "inputPrice": 1.0},
    ]})
    .to_string()
}

async fn read_request(stream: &mut TcpStream) -> Option<Seen> {
    let mut buffer = Vec::new();
    let end = loop {
        let mut chunk = [0u8; 8192];
        let read = stream.read(&mut chunk).await.ok()?;
        if read == 0 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(index) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
            break index;
        }
    };
    let head = String::from_utf8_lossy(&buffer[..end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let method = first.next()?.to_string();
    let target = first.next()?.to_string();
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    let length = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = buffer[end + 4..].to_vec();
    while body.len() < length {
        let mut chunk = vec![0u8; length - body.len()];
        let read = stream.read(&mut chunk).await.ok()?;
        if read == 0 {
            return None;
        }
        body.extend_from_slice(&chunk[..read]);
    }
    Some(Seen {
        method,
        target,
        headers,
        body,
    })
}

async fn answer_json(stream: &mut TcpStream, status: u16, body: &str) {
    let head = format!(
        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(body.as_bytes()).await;
}

async fn fake_serve(listener: TcpListener, fake: Arc<Fake>) {
    loop {
        let Ok((mut stream, _)) = listener.accept().await else {
            return;
        };
        let fake = fake.clone();
        tokio::spawn(async move {
            let Some(seen) = read_request(&mut stream).await else {
                return;
            };
            fake.seen.lock().unwrap().push(seen.clone());
            let authorized = seen.header("authorization") == Some(&format!("Bearer {KEY}"));
            let path = seen.target.split('?').next().unwrap_or("").to_string();
            match path.as_str() {
                "/v1/models" | "/pricing" => {
                    if *fake.catalog_down.lock().unwrap() {
                        answer_json(&mut stream, 500, "{}").await;
                    } else if path == "/pricing" {
                        let table = fake
                            .pricing
                            .lock()
                            .unwrap()
                            .clone()
                            .unwrap_or_else(pricing_json);
                        answer_json(&mut stream, 200, &table).await;
                    } else {
                        answer_json(&mut stream, 200, &models_json()).await;
                    }
                }
                "/v1/credits" => {
                    let credits = *fake.credits.lock().unwrap();
                    match credits.filter(|_| authorized) {
                        Some(credits) => {
                            let body = serde_json::json!({"availableCredits": credits});
                            answer_json(&mut stream, 200, &body.to_string()).await;
                        }
                        None => answer_json(&mut stream, 500, "{}").await,
                    }
                }
                "/v1/messages" => {
                    let script = fake.scripts.lock().unwrap().pop_front();
                    let Some(script) = script.filter(|_| authorized) else {
                        answer_json(
                            &mut stream,
                            401,
                            r#"{"error":"Unauthorized","code":"AUTH_REQUIRED"}"#,
                        )
                        .await;
                        return;
                    };
                    play(&mut stream, script).await;
                }
                _ => answer_json(&mut stream, 404, "{}").await,
            }
        });
    }
}

async fn play(stream: &mut TcpStream, script: Script) {
    let mut head = format!("HTTP/1.1 {} X\r\n", script.status);
    for (name, value) in &script.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("transfer-encoding: chunked\r\nconnection: close\r\n\r\n");
    let _ = stream.write_all(head.as_bytes()).await;
    for step in script.steps {
        match step {
            Step::Send(bytes) => {
                let chunk = format!("{:x}\r\n{bytes}\r\n", bytes.len());
                if stream.write_all(chunk.as_bytes()).await.is_err() {
                    return;
                }
                let _ = stream.flush().await;
            }
            Step::Wait(ms) => tokio::time::sleep(Duration::from_millis(ms)).await,
            Step::Cut => {
                let _ = stream.shutdown().await;
                return;
            }
        }
    }
    let _ = stream.write_all(b"0\r\n\r\n").await;
    let _ = stream.flush().await;
}

// ---------------------------------------------------------------------------
// Recorded frames
// ---------------------------------------------------------------------------

fn event(name: &str, data: &serde_json::Value) -> String {
    format!("event: {name}\ndata: {data}\n\n")
}

fn message_start(input: u64) -> String {
    event(
        "message_start",
        &serde_json::json!({"type":"message_start","message":{"id":"msg_1794677425408","type":"message","role":"assistant","model":"claude-haiku-5-5","content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":input,"output_tokens":0,"cache_creation_input_tokens":0,"cache_read_input_tokens":0}}}),
    )
}

fn text_delta(text: &str) -> String {
    event(
        "content_block_delta",
        &serde_json::json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":text}}),
    )
}

fn message_delta(usage: &serde_json::Value) -> String {
    event(
        "message_delta",
        &serde_json::json!({"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":usage}),
    )
}

fn message_stop() -> String {
    event("message_stop", &serde_json::json!({"type":"message_stop"}))
}

/// The stream Carpe Diem sent for "Say hi." (2026-11-14), frame for frame.
fn recorded_stream() -> Vec<Step> {
    vec![
        Step::Send(message_start(0)),
        Step::Send(event(
            "content_block_start",
            &serde_json::json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
        )),
        Step::Send(text_delta("Hi!")),
        Step::Send(event(
            "content_block_stop",
            &serde_json::json!({"type":"content_block_stop","index":0}),
        )),
        Step::Send(message_delta(&serde_json::json!({
            "input_tokens":1767,"output_tokens":6,"cache_creation_input_tokens":0,"cache_read_input_tokens":0
        }))),
        Step::Send(message_stop()),
    ]
}

fn ok_stream(steps: Vec<Step>) -> Script {
    Script {
        status: 200,
        headers: vec![
            ("content-type", "text/event-stream".into()),
            ("x-carpe-route", "tee".into()),
            ("x-carpe-available-credits", "375.1447".into()),
        ],
        steps,
    }
}

// ---------------------------------------------------------------------------
// The harness
// ---------------------------------------------------------------------------

struct Bench {
    fake: Arc<Fake>,
    service: Arc<Service>,
    port: u16,
}

async fn bench() -> Bench {
    bench_with(WRITE_DEADLINE).await
}

async fn bench_with(write_deadline: Duration) -> Bench {
    let fake = Arc::new(Fake::default());
    *fake.credits.lock().unwrap() = Some(10_000.0);
    let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_port = upstream.local_addr().unwrap().port();
    tokio::spawn(fake_serve(upstream, fake.clone()));
    let service = Service::with_write_deadline(
        Source::Fixed {
            root: format!("http://127.0.0.1:{upstream_port}"),
            key: Redacted::new(KEY.to_string()),
        },
        write_deadline,
    );
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(serve(listener, service.clone()));
    Bench {
        fake,
        service,
        port,
    }
}

impl Bench {
    async fn open(&self, run_id: &str, budget: Option<f64>) -> Grant {
        self.service
            .open_run(
                self.port,
                OpenRun {
                    run_id: run_id.into(),
                    model: "claude-haiku-5-5".into(),
                    small_fast_model: Some("kimi-k2-7-code".into()),
                    budget_usd: budget,
                    low_balance_usd: None,
                    tools: None,
                },
            )
            .await
            .unwrap()
    }

    fn script(&self, script: Script) {
        self.fake.scripts.lock().unwrap().push_back(script);
    }

    fn stats(&self, run_id: &str) -> PassStats {
        self.service.run(run_id).unwrap().stats()
    }
}

struct Answer {
    status: u16,
    head: String,
    body: String,
}

fn request_body(model: &str, max_tokens: u64) -> String {
    serde_json::json!({
        "model": model,
        "max_tokens": max_tokens,
        "stream": true,
        "system": [{"type": "text", "text": "Answer in one word.", "cache_control": {"type": "ephemeral"}}],
        "messages": [{"role": "user", "content": "Say hi."}]
    })
    .to_string()
}

async fn send(port: u16, auth: Option<(&str, &str)>, extra: &str, body: &str) -> Answer {
    send_to(port, "POST /v1/messages?beta=true", auth, extra, body).await
}

async fn send_to(
    port: u16,
    line: &str,
    auth: Option<(&str, &str)>,
    extra: &str,
    body: &str,
) -> Answer {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let auth = auth
        .map(|(name, value)| format!("{name}: {value}\r\n"))
        .unwrap_or_default();
    let request = format!(
        "{line} HTTP/1.1\r\nhost: 127.0.0.1:{port}\r\ncontent-type: application/json\r\nanthropic-version: 2023-06-01\r\n{auth}{extra}content-length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(20), stream.read_to_end(&mut raw)).await;
    let raw = String::from_utf8_lossy(&raw).into_owned();
    let (head, rest) = raw.split_once("\r\n\r\n").unwrap_or((raw.as_str(), ""));
    let status = head
        .split(' ')
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let body = if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        dechunk(rest)
    } else {
        rest.to_string()
    };
    Answer {
        status,
        head: head.to_string(),
        body,
    }
}

fn dechunk(mut rest: &str) -> String {
    let mut out = String::new();
    while let Some((size, tail)) = rest.split_once("\r\n") {
        let Ok(size) = usize::from_str_radix(size.trim(), 16) else {
            break;
        };
        if size == 0 || tail.len() < size {
            out.push_str(&tail[..size.min(tail.len())]);
            break;
        }
        out.push_str(&tail[..size]);
        rest = tail[size..].trim_start_matches("\r\n");
    }
    out
}

fn bearer(grant: &Grant) -> String {
    format!("Bearer {}", grant.token.expose_str())
}

fn error_type(answer: &Answer) -> String {
    serde_json::from_str::<serde_json::Value>(&answer.body)
        .ok()
        .and_then(|value| value.pointer("/error/type")?.as_str().map(str::to_string))
        .unwrap_or_default()
}

const HAIKU: Rates = Rates {
    input: 1.0,
    output: 5.0,
    cache_read: Some(0.1),
    cache_write: Some(1.25),
};

// ---------------------------------------------------------------------------
// Relaying and counting
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_recorded_stream_is_relayed_whole_and_counted_from_its_usage() {
    let bench = bench().await;
    let grant = bench.open("run-ok", Some(2.0)).await;
    bench.script(ok_stream(recorded_stream()));
    let body = request_body("claude-haiku-5-5", 64);
    let answer = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "anthropic-beta: prompt-caching-2024-07-31\r\n",
        &body,
    )
    .await;
    assert_eq!(answer.status, 200);
    assert!(answer.head.contains("text/event-stream"));
    let expected: String = recorded_stream()
        .into_iter()
        .map(|step| match step {
            Step::Send(bytes) => bytes,
            _ => String::new(),
        })
        .collect();
    assert_eq!(answer.body, expected, "relayed byte for byte");

    let stats = bench.stats("run-ok");
    assert_eq!(stats.requests, 1);
    assert_eq!(stats.input_tokens, 1767);
    assert_eq!(stats.output_tokens, 6);
    assert_eq!(stats.ceiling_counted, 0);
    let cost = HAIKU.cost_usd(Usage {
        input: 1767,
        output: 6,
        cache_read: 0,
        cache_creation: 0,
        cache_creation_1h: 0,
    });
    assert!((stats.spent_usd - crate::code::guard::round_usd(cost)).abs() < 1e-9);

    // The body went as it came, `cache_control` included; the key, the
    // query Anthropic uses and its beta header went too.
    let seen = bench.fake.messages();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].body, body.as_bytes());
    assert_eq!(seen[0].target, "/v1/messages?beta=true");
    assert_eq!(
        seen[0].header("authorization"),
        Some(format!("Bearer {KEY}").as_str())
    );
    assert_eq!(
        seen[0].header("anthropic-beta"),
        Some("prompt-caching-2024-07-31")
    );
    assert_eq!(seen[0].method, "POST");

    // One egress row: the host, the run, the bytes.
    let rows = bench.service.recorded.lock().unwrap().clone();
    let call: Vec<_> = rows.iter().filter(|r| r.method == "POST").collect();
    assert_eq!(call.len(), 1);
    assert_eq!(call[0].host, "127.0.0.1");
    assert_eq!(call[0].purpose, "code run run-ok");
    assert_eq!(call[0].request_bytes, body.len() as u64);
    assert_eq!(call[0].response_bytes, expected.len() as u64);
    assert_eq!(call[0].model.as_deref(), Some("claude-haiku-5-5"));
}

#[tokio::test]
async fn the_cache_is_measured_and_priced_at_its_own_rates() {
    let bench = bench().await;
    let grant = bench.open("run-cache", Some(2.0)).await;
    bench.script(ok_stream(vec![
        Step::Send(message_start(0)),
        Step::Send(text_delta("ok")),
        Step::Send(message_delta(&serde_json::json!({
            "input_tokens": 100, "output_tokens": 10,
            "cache_read_input_tokens": 3000, "cache_creation_input_tokens": 900
        }))),
        Step::Send(message_stop()),
    ]));
    let answer = send(
        bench.port,
        Some(("x-api-key", grant.token.expose_str())),
        "",
        &request_body("claude-haiku-5-5", 64),
    )
    .await;
    assert_eq!(answer.status, 200);
    let stats = bench.stats("run-cache");
    assert_eq!(stats.cache_read_tokens, 3000);
    assert_eq!(stats.cache_creation_tokens, 900);
    assert_eq!(stats.hit_ratio(), Some(3000.0 / 4000.0));
    let expected = (100.0 * 1.0 + 3000.0 * 0.1 + 900.0 * 1.25 + 10.0 * 5.0) / 1_000_000.0;
    assert!((stats.spent_usd - crate::code::guard::round_usd(expected)).abs() < 1e-9);
}

#[tokio::test]
async fn usage_reported_at_the_start_counts_with_the_output_of_the_delta() {
    // Anthropic's own shape: the input in `message_start`, only the output
    // in `message_delta`.
    let bench = bench().await;
    let grant = bench.open("run-native", Some(2.0)).await;
    bench.script(ok_stream(vec![
        Step::Send(message_start(420)),
        Step::Send(text_delta("hello")),
        Step::Send(message_delta(&serde_json::json!({"output_tokens": 12}))),
        Step::Send(message_stop()),
    ]));
    send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &request_body("claude-haiku-5-5", 64),
    )
    .await;
    let stats = bench.stats("run-native");
    assert_eq!((stats.input_tokens, stats.output_tokens), (420, 12));
    assert_eq!(stats.ceiling_counted, 0);
}

#[tokio::test]
async fn a_stream_cut_in_the_middle_counts_at_the_ceiling() {
    let bench = bench().await;
    let grant = bench.open("run-cut", Some(5.0)).await;
    bench.script(ok_stream(vec![
        Step::Send(message_start(0)),
        Step::Send(text_delta("Hi")),
        Step::Cut,
    ]));
    let body = request_body("claude-haiku-5-5", 1000);
    let answer = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &body,
    )
    .await;
    assert_eq!(answer.status, 200);
    assert!(!answer.body.contains("message_stop"));
    let stats = bench.stats("run-cut");
    assert_eq!(stats.ceiling_counted, 1);
    let ceiling = HAIKU.ceiling_usd(body.len() as u64, 1000, false);
    assert!((stats.spent_usd - crate::code::guard::round_usd(ceiling)).abs() < 1e-9);
}

#[tokio::test]
async fn a_finished_stream_without_usage_counts_at_the_ceiling() {
    let bench = bench().await;
    let grant = bench.open("run-nousage", Some(5.0)).await;
    bench.script(ok_stream(vec![
        Step::Send(message_start(0)),
        Step::Send(text_delta("Hi")),
        Step::Send(event(
            "message_delta",
            &serde_json::json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}}),
        )),
        Step::Send(message_stop()),
    ]));
    let body = request_body("claude-haiku-5-5", 300);
    send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &body,
    )
    .await;
    let stats = bench.stats("run-nousage");
    assert_eq!(stats.ceiling_counted, 1);
    let ceiling = HAIKU.ceiling_usd(body.len() as u64, 300, false);
    assert!((stats.spent_usd - crate::code::guard::round_usd(ceiling)).abs() < 1e-9);
}

#[tokio::test]
async fn a_json_answer_is_counted_from_its_usage() {
    let bench = bench().await;
    let grant = bench.open("run-json", Some(2.0)).await;
    let answer_body = serde_json::json!({
        "id": "msg_1", "type": "message", "role": "assistant", "content": [{"type": "text", "text": "Hi"}],
        "stop_reason": "end_turn",
        "usage": {"input_tokens": 50, "output_tokens": 3, "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0}
    })
    .to_string();
    bench.script(Script {
        status: 200,
        headers: vec![("content-type", "application/json".into())],
        steps: vec![Step::Send(answer_body.clone())],
    });
    let answer = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &request_body("claude-haiku-5-5", 64).replace("\"stream\":true", "\"stream\":false"),
    )
    .await;
    assert_eq!(answer.status, 200);
    assert_eq!(answer.body, answer_body);
    let stats = bench.stats("run-json");
    assert_eq!((stats.input_tokens, stats.output_tokens), (50, 3));
}

// ---------------------------------------------------------------------------
// The budget and the balance
// ---------------------------------------------------------------------------

#[tokio::test]
async fn the_budget_cuts_a_stream_cleanly_and_refuses_the_next_request() {
    let bench = bench().await;
    // $0.017: the request's ceiling at `max_tokens` 100 fits (about
    // $0.0162), an answer far longer than it said does not (2 000
    // characters a frame, 500 tokens at $5 per million).
    let grant = bench.open("run-budget", Some(0.017)).await;
    let mut steps = vec![Step::Send(message_start(0))];
    for _ in 0..40 {
        steps.push(Step::Send(text_delta(&"x".repeat(2000))));
    }
    steps.push(Step::Send(message_delta(
        &serde_json::json!({"input_tokens": 30, "output_tokens": 20000}),
    )));
    steps.push(Step::Send(message_stop()));
    bench.script(ok_stream(steps));
    let answer = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &request_body("claude-haiku-5-5", 100),
    )
    .await;
    assert_eq!(answer.status, 200);
    assert!(answer.body.contains("event: error"), "{}", answer.body);
    assert!(answer.body.contains("billing_error"));
    assert!(!answer.body.contains("message_stop"));
    assert!(answer.body.matches("text_delta").count() < 40);
    let stats = bench.stats("run-budget");
    assert_eq!(stats.cut_for_budget, 1);
    assert_eq!(stats.ceiling_counted, 1);
    // Counted at what it was seen to cost, above its ceiling.
    assert!(stats.spent_usd >= 0.017, "{}", stats.spent_usd);

    // The next request is refused before it reaches the operator.
    let calls = bench.fake.messages().len();
    let refused = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &request_body("claude-haiku-5-5", 64),
    )
    .await;
    assert_eq!(refused.status, 402);
    assert_eq!(error_type(&refused), "billing_error");
    assert!(refused.body.contains("budget"));
    assert_eq!(bench.fake.messages().len(), calls);

    // A higher budget lets the run go on.
    bench.service.set_budget("run-budget", 50.0).unwrap();
    bench.script(ok_stream(recorded_stream()));
    let again = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &request_body("claude-haiku-5-5", 64),
    )
    .await;
    assert_eq!(again.status, 200);
}

#[tokio::test]
async fn a_low_balance_refuses_before_the_call() {
    let bench = bench().await;
    *bench.fake.credits.lock().unwrap() = Some(30.0); // $0.30, under the $0.50 reserve
    let grant = bench.open("run-low", Some(2.0)).await;
    let answer = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &request_body("claude-haiku-5-5", 64),
    )
    .await;
    assert_eq!(answer.status, 402);
    assert_eq!(error_type(&answer), "billing_error");
    assert!(answer.body.contains("$0.30"), "{}", answer.body);
    assert!(bench.fake.messages().is_empty());
    assert_eq!(bench.stats("run-low").refused, 1);
}

#[tokio::test]
async fn a_balance_that_cannot_be_read_refuses_before_the_call() {
    let bench = bench().await;
    *bench.fake.credits.lock().unwrap() = None;
    let grant = bench.open("run-nobalance", Some(2.0)).await;
    let answer = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &request_body("claude-haiku-5-5", 64),
    )
    .await;
    assert_eq!(answer.status, 529);
    assert!(bench.fake.messages().is_empty());
}

#[tokio::test]
async fn the_balance_counts_what_was_spent_since_it_was_read() {
    let bench = bench().await;
    let grant = bench.open("run-spend", Some(50.0)).await;
    // Read at $0.80; a call cut at its ceiling (about $0.17) leaves $0.63,
    // and the next call's own ceiling, reserved before the check, takes it
    // under the $0.50 reserve: refused without a new reading.
    *bench.fake.credits.lock().unwrap() = Some(80.0);
    bench.script(Script {
        headers: vec![("content-type", "text/event-stream".into())],
        ..ok_stream(vec![Step::Send(message_start(0)), Step::Cut])
    });
    send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &request_body("claude-haiku-5-5", 32000),
    )
    .await;
    let answer = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &request_body("claude-haiku-5-5", 32000),
    )
    .await;
    assert_eq!(answer.status, 402, "{}", answer.body);
    assert_eq!(bench.fake.messages().len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_requests_never_overspend_together() {
    let bench = bench().await;
    // Each request's ceiling at `max_tokens` 1 000 is about $0.0207: one
    // fits in $0.03, two do not. The one let through holds its answer a
    // second, so all eight overlap.
    let grant = bench.open("run-burst", Some(0.03)).await;
    for _ in 0..8 {
        let mut steps = recorded_stream();
        steps.insert(1, Step::Wait(1000));
        bench.script(ok_stream(steps));
    }
    let mut tasks = Vec::new();
    for _ in 0..8 {
        let (port, auth) = (bench.port, bearer(&grant));
        tasks.push(tokio::spawn(async move {
            send(
                port,
                Some(("authorization", &auth)),
                "",
                &request_body("claude-haiku-5-5", 1000),
            )
            .await
            .status
        }));
    }
    let mut statuses = Vec::new();
    for task in tasks {
        statuses.push(task.await.unwrap());
    }
    statuses.sort_unstable();
    assert_eq!(statuses, vec![200, 402, 402, 402, 402, 402, 402, 402]);
    assert_eq!(bench.fake.messages().len(), 1);
    let stats = bench.stats("run-burst");
    assert_eq!((stats.requests, stats.refused), (1, 7));
    assert!(stats.spent_usd <= 0.03);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_streaming_answer_keeps_its_reservation_until_it_ends() {
    let bench = bench().await;
    // The first answer has begun (its first frame passed, a small running
    // estimate) and can still grow to its ceiling: a second request that
    // arrives then must not fit beside it.
    let grant = bench.open("run-hold", Some(0.03)).await;
    let mut steps = recorded_stream();
    steps.insert(1, Step::Wait(1500));
    bench.script(ok_stream(steps));
    bench.script(ok_stream(recorded_stream()));
    let (port, auth) = (bench.port, bearer(&grant));
    let first = tokio::spawn(async move {
        send(
            port,
            Some(("authorization", &auth)),
            "",
            &request_body("claude-haiku-5-5", 1000),
        )
        .await
        .status
    });
    tokio::time::sleep(Duration::from_millis(500)).await;
    let second = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &request_body("claude-haiku-5-5", 1000),
    )
    .await;
    assert_eq!(second.status, 402, "{}", second.body);
    assert_eq!(first.await.unwrap(), 200);
    assert_eq!(bench.fake.messages().len(), 1);
}

#[tokio::test]
async fn a_request_without_max_tokens_is_refused() {
    let bench = bench().await;
    let grant = bench.open("run-nomax", Some(2.0)).await;
    let body = serde_json::json!({
        "model": "claude-haiku-5-5",
        "stream": true,
        "messages": [{"role": "user", "content": "Say hi."}]
    })
    .to_string();
    let answer = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &body,
    )
    .await;
    assert_eq!(answer.status, 400);
    assert_eq!(error_type(&answer), "invalid_request_error");
    assert!(bench.fake.messages().is_empty());
}

#[tokio::test]
async fn a_json_request_whose_ceiling_does_not_fit_is_refused() {
    let bench = bench().await;
    // About $0.0207 at `max_tokens` 1 000, over a $0.01 budget: refused
    // before it is relayed, never cut halfway (a JSON answer cannot be).
    let grant = bench.open("run-json-over", Some(0.01)).await;
    let answer = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &request_body("claude-haiku-5-5", 1000).replace("\"stream\":true", "\"stream\":false"),
    )
    .await;
    assert_eq!(answer.status, 402);
    assert_eq!(error_type(&answer), "billing_error");
    assert!(bench.fake.messages().is_empty());
}

// ---------------------------------------------------------------------------
// The models
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_model_off_the_list_is_refused_not_relayed() {
    let bench = bench().await;
    let grant = bench.open("run-models", Some(2.0)).await;
    for model in [
        "claude-sonnet-4-5-20250929",
        "flux-image",
        "text-without-price",
        "CLAUDE-HAIKU-5-5",
        "claude-haiku-5-5 ",
    ] {
        let answer = send(
            bench.port,
            Some(("authorization", &bearer(&grant))),
            "",
            &request_body(model, 64),
        )
        .await;
        assert_eq!(answer.status, 404, "{model}");
        assert_eq!(error_type(&answer), "not_found_error");
    }
    assert!(bench.fake.messages().is_empty());
    assert_eq!(bench.stats("run-models").refused, 5);
}

#[tokio::test]
async fn a_run_opens_only_on_models_of_the_list() {
    let bench = bench().await;
    let open = |model: &str, small: Option<&str>, budget: Option<f64>| OpenRun {
        run_id: "run-open".into(),
        model: model.into(),
        small_fast_model: small.map(str::to_string),
        budget_usd: budget,
        low_balance_usd: None,
        tools: None,
    };
    let refused = bench
        .service
        .open_run(
            bench.port,
            open("claude-haiku-5-5", Some("flux-image"), None),
        )
        .await
        .unwrap_err();
    assert_eq!(refused.kind, "not_found_error");
    let refused = bench
        .service
        .open_run(bench.port, open("not-a-model", None, None))
        .await
        .unwrap_err();
    assert_eq!(refused.kind, "not_found_error");
    for budget in [0.0, -1.0, f64::NAN, 1_000.0] {
        assert!(bench
            .service
            .open_run(bench.port, open("kimi-k2-7-code", None, Some(budget)))
            .await
            .is_err());
    }
    // The default fast model, and the default budget.
    let grant = bench
        .service
        .open_run(bench.port, open("kimi-k2-7-code", None, None))
        .await
        .unwrap();
    assert_eq!(grant.small_fast_model, DEFAULT_SMALL_FAST_MODEL);
    let env: HashMap<_, _> = grant.engine_env().into_iter().collect();
    assert_eq!(env["ANTHROPIC_SMALL_FAST_MODEL"], DEFAULT_SMALL_FAST_MODEL);
    assert_eq!(
        env["ANTHROPIC_DEFAULT_HAIKU_MODEL"],
        DEFAULT_SMALL_FAST_MODEL
    );
    assert_eq!(env["ANTHROPIC_MODEL"], "kimi-k2-7-code");
    assert_eq!(
        env["ANTHROPIC_BASE_URL"],
        format!("http://127.0.0.1:{}", bench.port)
    );
    assert!(!env.values().any(|value| value.contains(KEY)));
    assert_eq!(
        bench.stats("run-open").budget_usd,
        crate::code::guard::DEFAULT_APP_BUDGET_USD
    );
}

#[tokio::test]
async fn a_key_that_is_not_carpe_diems_opens_nothing() {
    let service = Service::new(Source::Fixed {
        root: "http://127.0.0.1:9".into(),
        key: Redacted::new("VENICE_not_a_carpe_diem_key".to_string()),
    });
    let refused = service
        .open_run(
            1,
            OpenRun {
                run_id: "run-venice".into(),
                model: "claude-haiku-5-5".into(),
                small_fast_model: None,
                budget_usd: None,
                low_balance_usd: None,
                tools: None,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(refused.kind, "permission_error");
}

#[tokio::test]
async fn a_catalog_that_cannot_be_read_refuses_everything() {
    let bench = bench().await;
    *bench.fake.catalog_down.lock().unwrap() = true;
    let refused = bench
        .service
        .open_run(
            bench.port,
            OpenRun {
                run_id: "run-nocat".into(),
                model: "claude-haiku-5-5".into(),
                small_fast_model: None,
                budget_usd: None,
                low_balance_usd: None,
                tools: None,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(refused.status, 529);
}

#[test]
fn the_list_is_text_models_with_both_prices() {
    let catalog = text_catalog(
        &serde_json::from_str(&models_json()).unwrap(),
        &serde_json::from_str(&pricing_json()).unwrap(),
    );
    let mut names: Vec<_> = catalog.keys().cloned().collect();
    names.sort();
    assert_eq!(names, vec!["claude-haiku-5-5", "kimi-k2-7-code"]);
    // A negative or missing price is no price.
    let pricing = serde_json::json!({"models": [
        {"model": "claude-haiku-5-5", "inputPrice": -1.0, "outputPrice": 5.0},
        {"model": "kimi-k2-7-code", "outputPrice": 2.0},
    ]});
    assert!(text_catalog(&serde_json::from_str(&models_json()).unwrap(), &pricing).is_empty());
}

// ---------------------------------------------------------------------------
// Who may call
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_missing_wrong_or_closed_token_is_refused_before_the_body() {
    let bench = bench().await;
    let grant = bench.open("run-auth", Some(2.0)).await;
    let body = request_body("claude-haiku-5-5", 64);
    for auth in [
        None,
        Some(("authorization", "Bearer nope".to_string())),
        Some(("authorization", format!("Bearer {KEY}"))),
        Some(("x-api-key", format!("{}x", grant.token.expose_str()))),
        Some(("authorization", grant.token.expose_str().to_string())),
    ] {
        let answer = send(
            bench.port,
            auth.as_ref().map(|(name, value)| (*name, value.as_str())),
            "",
            &body,
        )
        .await;
        assert_eq!(answer.status, 401, "{auth:?}");
        assert_eq!(error_type(&answer), "authentication_error");
    }
    // A browser page, even with the token.
    let answer = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "origin: http://example.test\r\n",
        &body,
    )
    .await;
    assert_eq!(answer.status, 403);
    // A closed run.
    bench.service.close_run("run-auth").await;
    let answer = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &body,
    )
    .await;
    assert_eq!(answer.status, 401);
    assert!(bench.fake.messages().is_empty());
}

#[tokio::test]
async fn only_the_messages_route_is_served() {
    let bench = bench().await;
    let grant = bench.open("run-routes", Some(2.0)).await;
    let auth = bearer(&grant);
    for line in [
        "POST /v1/messages/count_tokens",
        "POST /v1/complete",
        "GET /v1/models",
        "POST /v1/credits",
    ] {
        let answer = send_to(bench.port, line, Some(("authorization", &auth)), "", "{}").await;
        assert_eq!(answer.status, 404, "{line}");
    }
    let answer = send_to(
        bench.port,
        "GET /v1/messages",
        Some(("authorization", &auth)),
        "",
        "",
    )
    .await;
    assert_eq!(answer.status, 405);
    assert!(bench.fake.messages().is_empty());
}

// ---------------------------------------------------------------------------
// Errors, and the key
// ---------------------------------------------------------------------------

/// An operator's status, its body and headers, then the status and the
/// error type the engine gets.
type Case<'a> = (u16, &'a str, Vec<(&'static str, String)>, u16, &'a str);

#[tokio::test]
async fn operator_errors_come_back_in_the_shape_the_engine_reads() {
    let bench = bench().await;
    let grant = bench.open("run-errors", Some(2.0)).await;
    let cases: [Case; 8] = [
        (
            402,
            r#"{"error":"Insufficient credits","code":"PAYMENT_REQUIRED","credits_available":1,"credits_required":5}"#,
            vec![],
            402,
            "billing_error",
        ),
        (
            429,
            r#"{"error":"Too many","code":"UPSTREAM_RATE_LIMIT"}"#,
            vec![("retry-after", "7".into())],
            429,
            "rate_limit_error",
        ),
        (
            503,
            r#"{"error":"busy","code":"NO_PROVIDER_CAPACITY"}"#,
            vec![],
            529,
            "overloaded_error",
        ),
        (
            502,
            r#"{"error":"upstream","code":"VENICE_ERROR"}"#,
            vec![],
            500,
            "api_error",
        ),
        (
            413,
            r#"{"error":"too big","code":"PAYLOAD_TOO_LARGE"}"#,
            vec![],
            413,
            "request_too_large",
        ),
        (
            400,
            &format!(r#"{{"error":"bad thing with {KEY} inside","code":"BAD_REQUEST"}}"#),
            vec![],
            400,
            "invalid_request_error",
        ),
        (
            451,
            r#"{"error":"geo","code":"GEO_BLOCKED"}"#,
            vec![],
            403,
            "permission_error",
        ),
        (
            410,
            r#"{"error":"gone","code":"VIDEO_KEY_REVOKED"}"#,
            vec![],
            403,
            "permission_error",
        ),
    ];
    for (upstream, body, headers, status, kind) in cases {
        bench.script(Script {
            status: upstream,
            headers: [
                vec![("content-type", "application/json".to_string())],
                headers,
            ]
            .concat(),
            steps: vec![Step::Send(body.to_string())],
        });
        let answer = send(
            bench.port,
            Some(("authorization", &bearer(&grant))),
            "",
            &request_body("claude-haiku-5-5", 64),
        )
        .await;
        assert_eq!(answer.status, status, "{upstream}");
        assert_eq!(error_type(&answer), kind, "{upstream}");
        assert!(!answer.body.contains(KEY));
        // The operator's words never reach the engine: only the app's.
        for word in [
            "Insufficient",
            "Too many",
            "busy",
            "upstream",
            "too big",
            "bad thing",
            "geo",
            "gone",
        ] {
            assert!(!answer.body.contains(word), "{upstream}: {}", answer.body);
        }
        if upstream == 429 {
            assert!(answer.head.contains("retry-after: 7"));
        }
    }
    // An operator's refusal is not billed.
    assert_eq!(bench.stats("run-errors").spent_usd, 0.0);
}

#[tokio::test]
async fn the_key_is_in_no_answer_and_no_log_line() {
    let bench = bench().await;
    let grant = bench.open("run-key", Some(2.0)).await;
    let mut answers = Vec::new();
    // A metered call, a cut one, an operator error that echoes the key, a
    // refusal.
    bench.script(ok_stream(recorded_stream()));
    bench.script(ok_stream(vec![Step::Send(message_start(0)), Step::Cut]));
    bench.script(Script {
        status: 401,
        headers: vec![("content-type", "application/json".into())],
        steps: vec![Step::Send(format!(r#"{{"error":"bad key {KEY}"}}"#))],
    });
    for model in [
        "claude-haiku-5-5",
        "claude-haiku-5-5",
        "claude-haiku-5-5",
        "nope",
    ] {
        answers.push(
            send(
                bench.port,
                Some(("authorization", &bearer(&grant))),
                "",
                &request_body(model, 64),
            )
            .await,
        );
    }
    let statuses: Vec<u16> = answers.iter().map(|a| a.status).collect();
    assert_eq!(statuses, vec![200, 200, 403, 404]);
    // Every line the passthrough logged, exactly as it went to the log.
    let lines = bench.service.logged.lock().unwrap().clone();
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert!(lines[0].starts_with("code passthrough call: run run-key"));
    assert!(lines[0].contains("tokens in 1767 out 6"));
    assert!(lines[1].contains("counted at its ceiling"));
    assert!(lines[2].contains("Carpe Diem answered 401"));
    for line in &lines {
        assert!(!line.contains("cdm_"), "the key reached a log line");
        assert!(!line.contains(&KEY[4..]));
    }
    for answer in &answers {
        assert!(!answer.head.contains(KEY) && !answer.body.contains(KEY));
        assert!(!answer.body.contains(&KEY[4..]));
    }
}

// ---------------------------------------------------------------------------
// The meter alone
// ---------------------------------------------------------------------------

fn metered(frames: &[String]) -> Outcome {
    let mut meter = Meter::new(true);
    for frame in frames {
        // Fed in uneven pieces, as a network delivers them.
        for piece in frame.as_bytes().chunks(7) {
            meter.feed(piece);
        }
    }
    meter.outcome()
}

#[test]
fn each_field_is_the_larger_of_the_start_and_the_delta() {
    let outcome = metered(&[
        message_start(500),
        message_delta(
            &serde_json::json!({"input_tokens": 0, "output_tokens": 9, "cache_read_input_tokens": 40}),
        ),
        message_stop(),
    ]);
    assert_eq!(
        outcome,
        Outcome::Metered(Usage {
            input: 500,
            output: 9,
            cache_read: 40,
            cache_creation: 0,
            cache_creation_1h: 0,
        })
    );
}

#[test]
fn an_answer_is_metered_only_when_whole() {
    let usage = serde_json::json!({"input_tokens": 10, "output_tokens": 2});
    // No end.
    assert_eq!(
        metered(&[message_start(0), message_delta(&usage)]),
        Outcome::Unmetered(Unmetered::Cut)
    );
    // An error frame.
    assert_eq!(
        metered(&[
            message_start(0),
            event(
                "error",
                &serde_json::json!({"type":"error","error":{"type":"overloaded_error","message":"x"}})
            ),
            message_delta(&usage),
            message_stop(),
        ]),
        Outcome::Unmetered(Unmetered::Error)
    );
    // No delta usage.
    assert_eq!(
        metered(&[message_start(10), message_stop()]),
        Outcome::Unmetered(Unmetered::NoUsage)
    );
    // An output that is not a count.
    assert_eq!(
        metered(&[
            message_start(10),
            message_delta(&serde_json::json!({"input_tokens": 10, "output_tokens": "2"})),
            message_stop()
        ]),
        Outcome::Unmetered(Unmetered::NoUsage)
    );
    // A delta usage without its output count.
    assert_eq!(
        metered(&[
            message_start(10),
            message_delta(&serde_json::json!({"input_tokens": 10})),
            message_stop()
        ]),
        Outcome::Unmetered(Unmetered::NoUsage)
    );
    // No input at all.
    assert_eq!(
        metered(&[
            message_start(0),
            message_delta(&serde_json::json!({"output_tokens": 2})),
            message_stop()
        ]),
        Outcome::Unmetered(Unmetered::NoUsage)
    );
    // Whole.
    assert_eq!(
        metered(&[message_start(0), message_delta(&usage), message_stop()]),
        Outcome::Metered(Usage {
            input: 10,
            output: 2,
            cache_read: 0,
            cache_creation: 0,
            cache_creation_1h: 0,
        })
    );
}

#[test]
fn a_json_answer_is_read_whole_or_counted_at_the_ceiling() {
    let mut meter = Meter::new(false);
    meter.feed(br#"{"type":"message","usage":{"input_tokens":5,"output_tokens":1}}"#);
    assert!(matches!(meter.outcome(), Outcome::Metered(_)));
    let mut meter = Meter::new(false);
    meter.feed(br#"{"type":"message","usage":{"input_tokens":5}}"#);
    assert_eq!(meter.outcome(), Outcome::Unmetered(Unmetered::NoUsage));
    let mut meter = Meter::new(false);
    meter.feed(b"not json");
    assert_eq!(meter.outcome(), Outcome::Unmetered(Unmetered::Unreadable));
}

#[test]
fn the_running_estimate_grows_with_what_is_generated() {
    let mut meter = Meter::new(true);
    meter.feed(message_start(0).as_bytes());
    let first = meter.running(4000);
    assert_eq!(first.input, 1000);
    meter.feed(text_delta(&"y".repeat(400)).as_bytes());
    assert_eq!(meter.running(4000).output, 100);
    // An input the start reported wins over the bytes.
    let mut meter = Meter::new(true);
    meter.feed(message_start(77).as_bytes());
    assert_eq!(meter.running(4000).input, 77);
}

#[test]
fn a_line_too_long_to_read_still_counts() {
    // A tool input delta of 200 000 characters on one line, in network
    // pieces: the splitter drops it, the estimate keeps every byte.
    let line = format!(
        "event: content_block_delta\ndata: {}\n\n",
        serde_json::json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"a".repeat(200_000)}})
    );
    let mut meter = Meter::new(true);
    meter.feed(message_start(0).as_bytes());
    for piece in line.as_bytes().chunks(4096) {
        meter.feed(piece);
    }
    assert!(meter.running(0).output >= 50_000, "{:?}", meter.running(0));
    // And while it is still arriving.
    let mut meter = Meter::new(true);
    meter.feed(message_start(0).as_bytes());
    meter.feed(&line.as_bytes()[..150_000]);
    assert!(meter.running(0).output >= 30_000, "{:?}", meter.running(0));
}

#[test]
fn prices_and_the_ceiling() {
    let usage = Usage {
        input: 1_000_000,
        output: 1_000_000,
        cache_read: 1_000_000,
        cache_creation: 1_000_000,
        cache_creation_1h: 0,
    };
    assert!((HAIKU.cost_usd(usage) - (1.0 + 5.0 + 0.1 + 1.25)).abs() < 1e-9);
    // Without cache prices: a read at the input price, a write surcharged.
    let bare = Rates {
        input: 2.0,
        output: 4.0,
        cache_read: None,
        cache_write: None,
    };
    assert!((bare.cost_usd(usage) - (2.0 + 4.0 + 2.0 + 2.0 * CACHE_WRITE_FALLBACK)).abs() < 1e-9);
    // The ceiling: every byte at the dearest input, the operator's
    // allowance, and every output token asked for.
    let ceiling = HAIKU.ceiling_usd(1000, 100, false);
    let expected = ((1000 + OPERATOR_PROMPT_ALLOWANCE) as f64 * 1.25
        + (100 + OUTPUT_ALLOWANCE) as f64 * 5.0)
        / 1_000_000.0;
    assert!((ceiling - expected).abs() < 1e-12);
    // Never below what a real answer within the request's bounds costs.
    let real = HAIKU.cost_usd(Usage {
        input: 1000,
        output: 100,
        cache_read: 0,
        cache_creation: 0,
        cache_creation_1h: 0,
    });
    assert!(ceiling > real);
}

#[cfg(test)]
#[path = "audit_tests.rs"]
mod audit;
#[cfg(test)]
#[path = "audit2_tests.rs"]
mod audit2;
#[cfg(test)]
#[path = "pass2_tests.rs"]
mod pass2;
#[cfg(test)]
#[path = "review_tests.rs"]
mod review;

/// Lot C4.3, second pass (the audit's E1 and P2-B1): a run opened with a
/// closed list of tools refuses a request that offers the model any
/// other, before anything is sent, counts it, closes the run's token and
/// halts the run's driver; the next request is refused whatever it holds.
#[tokio::test]
async fn a_tool_off_the_runs_list_refuses_the_request_and_closes_the_run() {
    let bench = bench().await;
    let open = |run_id: &str| OpenRun {
        run_id: run_id.into(),
        model: "claude-haiku-5-5".into(),
        small_fast_model: Some("kimi-k2-7-code".into()),
        budget_usd: Some(2.0),
        low_balance_usd: None,
        tools: Some(vec!["Bash".into(), "Read".into()]),
    };
    let with_tools = |names: &[&str]| {
        serde_json::json!({
            "model": "claude-haiku-5-5",
            "max_tokens": 64,
            "stream": true,
            "messages": [{"role": "user", "content": "Say hi."}],
            "tools": names.iter().map(|name| serde_json::json!({
                "name": name, "description": "d", "input_schema": {"type": "object"}
            })).collect::<Vec<_>>(),
        })
        .to_string()
    };

    // Within the list: relayed.
    let grant = bench
        .service
        .open_run(bench.port, open("run-tools"))
        .await
        .unwrap();
    bench.script(ok_stream(recorded_stream()));
    let relayed = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &with_tools(&["Bash", "Read"]),
    )
    .await;
    assert_eq!(relayed.status, 200);
    assert_eq!(bench.fake.messages().len(), 1);

    // Off the list: refused, nothing sent, the run halted and closed.
    let halt = super::halted("run-tools");
    let refused = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &with_tools(&["Bash", "CronCreate"]),
    )
    .await;
    assert_eq!(refused.status, 400);
    assert_eq!(error_type(&refused), "invalid_request_error");
    assert_eq!(bench.fake.messages().len(), 1, "nothing more was sent");
    let stats = bench.stats("run-tools");
    assert_eq!(stats.tools_refused, 1);
    assert_eq!(stats.refused, 1);
    tokio::time::timeout(Duration::from_secs(1), halt.notified())
        .await
        .expect("the run's driver is halted at once");
    // The next request, within the list, is refused: the token is closed.
    let after = send(
        bench.port,
        Some(("authorization", &bearer(&grant))),
        "",
        &with_tools(&["Bash"]),
    )
    .await;
    assert_eq!(after.status, 401);
    assert_eq!(
        bench.fake.messages().len(),
        1,
        "the next request is never sent"
    );

    // A name is compared exactly, case included (the audit's B2), and a
    // tool without a readable name never matches.
    for (run_id, body) in [
        ("run-case", with_tools(&["bash"])),
        ("run-case-2", with_tools(&["Bash", "READ"])),
        (
            "run-unnamed",
            serde_json::json!({
                "model": "claude-haiku-5-5", "max_tokens": 64, "stream": true,
                "messages": [{"role": "user", "content": "x"}],
                "tools": [{"description": "d", "input_schema": {"type": "object"}}],
            })
            .to_string(),
        ),
    ] {
        let grant = bench
            .service
            .open_run(bench.port, open(run_id))
            .await
            .unwrap();
        let answer = send(
            bench.port,
            Some(("authorization", &bearer(&grant))),
            "",
            &body,
        )
        .await;
        assert_eq!(answer.status, 400, "{run_id}");
        assert_eq!(bench.stats(run_id).tools_refused, 1, "{run_id}");
    }
    assert_eq!(bench.fake.messages().len(), 1);
}

#[test]
fn a_balance_reading_is_in_the_accounts_credits_not_the_model_tables() {
    // The account's credit is a hundredth of a dollar (`/v1/credits`), the
    // sidecar model table's a thousandth: the two must never be mixed up.
    let service = Service::new(Source::Fixed {
        root: "http://127.0.0.1:9".into(),
        key: Redacted::new("cdm_unit_test".to_string()),
    });
    service.observe_balance(500.0);
    assert!((service.balance().available_usd - 5.0).abs() < 1e-12);
    assert!((crate::carpe_diem::settings::ACCOUNT_CREDITS_PER_USD - 100.0).abs() < f64::EPSILON);
    assert!(
        (crate::carpe_diem::settings::ACCOUNT_CREDITS_PER_USD * 10.0
            - crate::code::router::CREDITS_PER_USD)
            .abs()
            < f64::EPSILON,
        "the two credits differ by ten, and the code names both"
    );
}
