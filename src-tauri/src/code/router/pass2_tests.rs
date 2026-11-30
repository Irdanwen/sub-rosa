//! Lot C8.6, second pass: the cases of the independent audit (a86), kept in
//! the repository. They go through the product's real transport
//! (`CarpeOperator`) against a local fake operator that keeps every body it is
//! sent, with the prices of the catalog read on 2026-11-30.

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::oracle::{self, Error, Request};
use super::transport::{Boxed, CarpeOperator, Operator};
use super::{consult, route_in, Candidate, Facts, Privacy, Step};
use crate::code::auto::judge::{Failure, Reply};
use crate::code::guard::{Driver, RunGuard};
use crate::redacted::Redacted;

// --- a fake operator that keeps what it is sent -----------------------------

pub(super) enum Wire {
    Json {
        status: u16,
        headers: Vec<(String, String)>,
        body: String,
    },
    Drop,
    Partial,
}

pub(super) struct Server {
    pub(super) port: u16,
    seen: Arc<Mutex<Vec<serde_json::Value>>>,
    stop: Arc<AtomicBool>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

type Script = dyn Fn(usize) -> (Duration, Wire) + Send + Sync;

fn handle(
    mut stream: TcpStream,
    seen: &Mutex<Vec<serde_json::Value>>,
    script: &Script,
    count: &AtomicUsize,
) {
    stream.set_nonblocking(false).ok();
    stream.set_read_timeout(Some(Duration::from_secs(10))).ok();
    let mut data = Vec::new();
    let mut buf = [0u8; 8192];
    let (head_end, length) = loop {
        let n = match stream.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        data.extend_from_slice(&buf[..n]);
        if let Some(pos) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&data[..pos]).to_lowercase();
            let length = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(0);
            break (pos + 4, length);
        }
    };
    while data.len() < head_end + length {
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => data.extend_from_slice(&buf[..n]),
        }
    }
    let end = (head_end + length).min(data.len());
    let body: serde_json::Value = serde_json::from_slice(&data[head_end..end]).unwrap_or_default();
    let index = count.fetch_add(1, Ordering::SeqCst);
    seen.lock().unwrap().push(body);
    let (delay, wire) = script(index);
    std::thread::sleep(delay);
    match wire {
        Wire::Drop => {}
        Wire::Partial => {
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 5000\r\nconnection: close\r\n\r\n{\"choices\":",
            );
        }
        Wire::Json {
            status,
            headers,
            body,
        } => {
            let mut text = format!(
                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n",
                body.len()
            );
            for (name, value) in headers {
                text.push_str(&format!("{name}: {value}\r\n"));
            }
            text.push_str("\r\n");
            text.push_str(&body);
            let _ = stream.write_all(text.as_bytes());
        }
    }
    let _ = stream.flush();
}

impl Server {
    pub(super) fn start(
        script: impl Fn(usize) -> (Duration, Wire) + Send + Sync + 'static,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let count = Arc::new(AtomicUsize::new(0));
        let script: Arc<Script> = Arc::new(script);
        {
            let (seen, stop) = (seen.clone(), stop.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let (seen, script, count) =
                                (seen.clone(), script.clone(), count.clone());
                            std::thread::spawn(move || handle(stream, &seen, &*script, &count));
                        }
                        Err(_) => std::thread::sleep(Duration::from_millis(5)),
                    }
                }
            });
        }
        Self { port, seen, stop }
    }

    pub(super) fn bodies(&self) -> Vec<serde_json::Value> {
        self.seen.lock().unwrap().clone()
    }
}

pub(super) fn answer(prompt: u64, completion: u64) -> String {
    serde_json::json!({
        "choices": [{"message": {"content": "Split the parser first."}}],
        "usage": {"prompt_tokens": prompt, "completion_tokens": completion}
    })
    .to_string()
}

pub(super) fn ok(headers: Vec<(&str, &str)>, body: String) -> (Duration, Wire) {
    (
        Duration::ZERO,
        Wire::Json {
            status: 200,
            headers: headers
                .into_iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect(),
            body,
        },
    )
}

/// The product's real transport, the catalog scripted.
pub(super) struct Hybrid {
    catalog: Vec<Candidate>,
    wire: CarpeOperator,
}

impl Hybrid {
    pub(super) fn new(port: u16, catalog: Vec<Candidate>) -> Self {
        let base = format!("http://127.0.0.1:{port}");
        Self {
            catalog,
            wire: CarpeOperator::new(Box::new(move || {
                Some((base.clone(), Redacted::new("cdm_FAKEKEY0000".to_string())))
            })),
        }
    }
}

impl Operator for Hybrid {
    fn catalog(&self) -> Boxed<'_, Option<Vec<Candidate>>> {
        Box::pin(async { Some(self.catalog.clone()) })
    }
    fn chat(&self, body: serde_json::Value) -> Boxed<'_, Result<Reply, Failure>> {
        self.wire.chat(body)
    }
}

pub(super) fn cand(id: &str, privacy: Privacy, tools: bool, rates: (f64, f64)) -> Candidate {
    Candidate {
        id: id.into(),
        family: crate::council::seats::model_family(id),
        privacy,
        tools,
        rates: Some(rates),
    }
}

/// The real prices of 2026-11-30 (USD per million tokens).
pub(super) fn catalog() -> Vec<Candidate> {
    vec![
        cand("claude-opus-5-5", Privacy::Anonymized, true, (2.2, 11.0)),
        cand("claude-haiku-5-5", Privacy::Anonymized, true, (0.2, 1.0)),
        cand("kimi-k3", Privacy::Private, true, (2.0625, 10.3125)),
        cand("e2ee-kimi-k3-1-pro-p", Privacy::Tee, true, (1.375, 6.875)),
        cand("kimi-k2-7-code", Privacy::Private, true, (0.4125, 1.925)),
        cand("e2ee-glm-5-3-p", Privacy::Tee, true, (0.9625, 3.025)),
    ]
}

pub(super) fn guard(budget: f64) -> Arc<RunGuard> {
    Arc::new(RunGuard::new("run-a86", Driver::App, Some(budget), 0.0))
}

fn left(guard: &RunGuard) -> f64 {
    match guard.try_reserve_side(1.0e6, 0.0) {
        Some(held) => {
            guard.settle_side(held, 0.0);
            held
        }
        None => 0.0,
    }
}

pub(super) fn run<T>(future: impl std::future::Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(future)
}

pub(super) fn req(question: &str, context: &str) -> Request {
    Request {
        question: question.into(),
        context: context.into(),
        kind: "plan".into(),
    }
}

pub(super) fn marks() -> (std::sync::MutexGuard<'static, ()>, tempfile::TempDir) {
    let held = crate::code::rules::secret_sessions::TEST_FOLDER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().unwrap();
    crate::code::rules::secret_sessions::use_dir(dir.path());
    crate::code::rules::secret_values::use_test_key();
    crate::code::rules::secret_values::forget_all();
    // `forget_all` drops the key too: a key for this process again.
    crate::code::rules::secret_values::use_test_key();
    (held, dir)
}

/// What 30 000 prompt and 4 000 answer tokens cost at Opus's table price.
pub(super) const REAL_USD: f64 = 30_000.0 * 2.2e-6 + 4_000.0 * 11.0e-6;

pub(super) fn counted_with(
    headers: Vec<(&'static str, &'static str)>,
    body: String,
    run_id: &str,
) -> (f64, f64) {
    let server = Server::start(move |_| ok(headers.clone(), body.clone()));
    let op = Hybrid::new(server.port, catalog());
    let g = guard(5.0);
    let got = run(oracle::ask(
        &op,
        run_id,
        &g,
        "claude-haiku-5-5",
        &[],
        &req("How do I split it?", ""),
    ))
    .unwrap();
    assert_eq!(got.model, "claude-opus-5-5");
    (g.spent_usd(), got.held_usd)
}

// --- D2: the cost is counted at the worst when it is not sure -----------------

#[test]
fn the_margin_over_the_tables_price_is_fixed_here() {
    assert!((oracle::ESTIMATE_FACTOR - 1.25).abs() < f64::EPSILON);
}

#[test]
fn a_missing_header_counts_the_answers_tokens_at_the_models_price() {
    let (_h, _d) = marks();
    let (counted, _) = counted_with(vec![], answer(30_000, 4_000), "run-p2-c1");
    assert!(
        counted >= REAL_USD,
        "counted {counted} for tokens worth {REAL_USD}"
    );
    assert!(
        (counted - REAL_USD * oracle::ESTIMATE_FACTOR).abs() < 1e-9,
        "{counted}"
    );
}

#[test]
fn a_header_at_zero_is_no_price() {
    let (_h, _d) = marks();
    let (counted, _) = counted_with(
        vec![("x-carpe-cost-usdc-micro", "0")],
        answer(30_000, 4_000),
        "run-p2-c2",
    );
    assert!(
        (counted - REAL_USD * oracle::ESTIMATE_FACTOR).abs() < 1e-9,
        "{counted}"
    );
}

#[test]
fn a_header_that_is_negative_or_unreadable_is_no_price() {
    let (_h, _d) = marks();
    for (i, value) in ["abc", "-5", "1e3", "NaN"].into_iter().enumerate() {
        let (counted, _) = counted_with(
            vec![("x-carpe-cost-usdc-micro", value)],
            answer(30_000, 4_000),
            &format!("run-p2-c3-{i}"),
        );
        assert!(
            (counted - REAL_USD * oracle::ESTIMATE_FACTOR).abs() < 1e-9,
            "{value}: {counted}"
        );
    }
}

#[test]
fn a_header_lower_than_the_tokens_are_worth_is_not_believed_alone() {
    let (_h, _d) = marks();
    // 0.02 $ billed for tokens worth 0.11 $ at the table: the dearer counts.
    let (counted, _) = counted_with(
        vec![("x-carpe-cost-usdc-micro", "20000")],
        answer(30_000, 4_000),
        "run-p2-c4",
    );
    assert!(
        (counted - REAL_USD * oracle::ESTIMATE_FACTOR).abs() < 1e-9,
        "{counted}"
    );
}

#[test]
fn a_header_dearer_than_the_estimate_counts_as_billed() {
    let (_h, _d) = marks();
    let (counted, _) = counted_with(
        vec![("x-carpe-cost-usdc-micro", "500000")],
        answer(30_000, 4_000),
        "run-p2-c5",
    );
    assert!((counted - 0.5).abs() < 1e-9, "{counted}");
}

#[test]
fn no_usage_and_no_header_counts_the_whole_hold() {
    let (_h, _d) = marks();
    let body = serde_json::json!({"choices":[{"message":{"content":"x"}}]}).to_string();
    let (counted, held) = counted_with(vec![], body, "run-p2-c6");
    assert!(
        held > 0.0 && (counted - held).abs() < 1e-9,
        "counted {counted} of a hold of {held}"
    );
}

#[test]
fn a_header_at_zero_without_usage_counts_the_whole_hold() {
    let (_h, _d) = marks();
    let body = serde_json::json!({"choices":[{"message":{"content":"x"}}]}).to_string();
    let (counted, held) = counted_with(vec![("x-carpe-cost-usdc-micro", "0")], body, "run-p2-c6b");
    assert!(
        held > 0.0 && (counted - held).abs() < 1e-9,
        "counted {counted} of a hold of {held}"
    );
}

#[test]
fn a_usage_missing_one_side_counts_that_side_at_its_most() {
    let (_h, _d) = marks();
    let body = serde_json::json!({"choices":[{"message":{"content":"x"}}], "usage": {"prompt_tokens": 30000}}).to_string();
    let (counted, held) = counted_with(vec![], body, "run-p2-c7");
    let most = (30_000.0 * 2.2 + (4_000.0 + 1024.0) * 11.0) / 1_000_000.0 * oracle::ESTIMATE_FACTOR;
    // The operator's own count of the prompt may exceed what was held: it is counted.
    assert!(
        (counted - most).abs() < 1e-9 && held > 0.0,
        "{counted} {most}"
    );
}

#[test]
fn a_usage_missing_its_prompt_counts_the_prompt_at_its_most() {
    let (_h, _d) = marks();
    let body = serde_json::json!({"choices":[{"message":{"content":"x"}}], "usage": {"completion_tokens": 500}}).to_string();
    let (counted, _) = counted_with(vec![], body, "run-p2-c8");
    // The request's bytes and the operator's allowance of 8 192 tokens, at least.
    let least = (8_192.0 * 2.2 + 500.0 * 11.0) / 1_000_000.0 * oracle::ESTIMATE_FACTOR;
    assert!(
        counted >= least - 1e-9,
        "counted {counted}, at least {least}"
    );
}

#[test]
fn a_line_cut_after_the_request_left_counts_the_hold_and_says_so() {
    let (_h, _d) = marks();
    let server = Server::start(|_| (Duration::ZERO, Wire::Drop));
    let op = Hybrid::new(server.port, catalog());
    let g = guard(5.0);
    let err = run(oracle::ask(
        &op,
        "run-p2-d1",
        &g,
        "claude-haiku-5-5",
        &[],
        &req("How do I split it?", ""),
    ))
    .unwrap_err();
    assert_eq!(server.bodies().len(), 1, "the request did leave");
    assert!(g.spent_usd() > 0.0, "a cut line counted at nothing");
    assert!((left(&g) + g.spent_usd() - 5.0).abs() < 1e-9);
    assert!(
        err.sentence().contains("may have billed"),
        "{}",
        err.sentence()
    );
}

#[test]
fn a_refused_connection_counts_nothing_because_nothing_left() {
    let (_h, _d) = marks();
    let port = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let op = Hybrid::new(port, catalog());
    let g = guard(5.0);
    let err = run(oracle::ask(
        &op,
        "run-p2-d2",
        &g,
        "claude-haiku-5-5",
        &[],
        &req("How do I split it?", ""),
    ))
    .unwrap_err();
    assert!(
        matches!(err, Error::Failed(Failure::Unreachable)),
        "{err:?}"
    );
    assert!(g.spent_usd().abs() < 1e-12 && (left(&g) - 5.0).abs() < 1e-9);
    assert!(!err.sentence().contains("may have billed"));
}

#[test]
fn a_body_cut_and_a_garbage_answer_count_the_hold() {
    let (_h, _d) = marks();
    let server = Server::start(|_| (Duration::ZERO, Wire::Partial));
    let op = Hybrid::new(server.port, catalog());
    let g = guard(5.0);
    run(oracle::ask(
        &op,
        "run-p2-d3",
        &g,
        "claude-haiku-5-5",
        &[],
        &req("How do I split it?", ""),
    ))
    .unwrap_err();
    assert!(g.spent_usd() > 0.0);
    let server = Server::start(|_| ok(vec![], "not json at all".into()));
    let op = Hybrid::new(server.port, catalog());
    let g = guard(5.0);
    run(oracle::ask(
        &op,
        "run-p2-d4",
        &g,
        "claude-haiku-5-5",
        &[],
        &req("How do I split it?", ""),
    ))
    .unwrap_err();
    assert!(g.spent_usd() > 0.0);
}

#[test]
fn an_error_status_asks_once_and_gives_the_hold_back() {
    let (_h, _d) = marks();
    for (i, status) in [429u16, 500, 502, 503, 404, 401].into_iter().enumerate() {
        let server = Server::start(move |_| {
            (
                Duration::ZERO,
                Wire::Json {
                    status,
                    headers: vec![],
                    body: "{\"error\":\"x\"}".into(),
                },
            )
        });
        let op = Hybrid::new(server.port, catalog());
        let g = guard(5.0);
        run(oracle::ask(
            &op,
            &format!("run-p2-e{i}"),
            &g,
            "claude-haiku-5-5",
            &[],
            &req("How do I split it?", ""),
        ))
        .unwrap_err();
        assert_eq!(server.bodies().len(), 1, "{status}");
        assert!(
            (left(&g) - 5.0).abs() < 1e-9 && g.spent_usd().abs() < 1e-12,
            "{status}"
        );
    }
}

// --- D3: Plan allows the oracle and nothing else that writes --------------------

#[test]
fn plan_serves_the_oracle_and_still_refuses_a_write() {
    use crate::code::surface::modes::{plan_gate, reads_only, Mode, PlanCall};
    let call = |tool| PlanCall {
        tool,
        paths: &[],
        patch_mode: None,
    };
    assert!(plan_gate(Mode::Plan, &call(super::window::TOOL), None).is_none());
    for tool in [
        "write_file",
        "patch",
        "terminal",
        "mcp__subrosa_code__structural_rewrite_apply",
    ] {
        assert!(plan_gate(Mode::Plan, &call(tool), None).is_some(), "{tool}");
    }
    // A run held by a phone instruction spends nothing either.
    assert!(!reads_only(super::window::TOOL));
    assert!(reads_only("read_file"));
}

// --- the router's rules are read: measured -------------------------------------

#[test]
fn the_router_chooses_for_no_live_session_until_the_rules_are_measured() {
    let cat = catalog();
    let facts = Facts {
        catalog: &cat,
        sensitive: false,
        author: "claude-haiku-5-5",
        left_usd: Some(5.0),
    };
    let refusal = super::route(Step::Plan, &facts).unwrap_err();
    assert!(refusal.unmeasured && refusal.skipped.is_empty());
    assert!(refusal.sentence().contains("not measured"));
    // The oracle alone consults without the bench, under the same floor.
    assert!(consult(Step::Plan, &facts).is_ok());
    // With the gate's word (a table marked measured) the router chooses.
    let mut table = super::rules::table().unwrap().clone();
    assert!(route_in(&table, Step::Plan, &facts).is_err());
    table.measured = true;
    assert_eq!(
        route_in(&table, Step::Plan, &facts).unwrap().model,
        "claude-opus-5-5"
    );
}

#[test]
fn only_the_oracle_goes_without_the_bench() {
    let code = |source: &str| {
        source
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let oracle = code(include_str!("oracle.rs"));
    assert!(oracle.contains("consult(step, &facts)"));
    for (name, source) in [
        ("oracle", oracle),
        ("service_route", code(include_str!("service_route.rs"))),
    ] {
        assert!(
            !source.contains("route_in(") && !source.contains("super::route("),
            "{name}"
        );
    }
}

// --- the twelve questions live in the run's row --------------------------------

#[test]
fn a_restart_does_not_give_the_twelve_questions_back() {
    use crate::code::provenance::tests::{new_run, pool};
    let (_h, _d) = marks();
    let server = Server::start(|_| ok(vec![("x-carpe-cost-usdc-micro", "1000")], answer(100, 100)));
    let op = Hybrid::new(server.port, catalog());
    let stored = |pool: sqlx_sqlite::SqlitePool, id: &'static str| async move {
        let row = sqlx::query::query("SELECT oracle_questions FROM code_runs WHERE id = ?1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
        sqlx::row::Row::get::<i64, _>(&row, 0)
    };
    // One runtime for the whole test: an in-memory database lives with it.
    run(async {
        let pool = pool().await;
        new_run(&pool, "run-p2-q", "/work/p2").await;
        let g = guard(50.0);
        let max = super::rules::table().unwrap().oracle.max_calls_per_run;
        for n in 0..max {
            oracle::ask(
                &op,
                "run-p2-q",
                &g,
                "claude-haiku-5-5",
                &[],
                &req("Why?", ""),
            )
            .await
            .unwrap();
            if n == 5 {
                // The app restarts: what the process remembered is gone.
                oracle::forget_memory();
            }
        }
        oracle::forget_memory();
        let thirteenth = oracle::ask(
            &op,
            "run-p2-q",
            &g,
            "claude-haiku-5-5",
            &[],
            &req("Why?", ""),
        )
        .await;
        assert!(matches!(thirteenth, Err(Error::TooMany)));
        assert_eq!(stored(pool.clone(), "run-p2-q").await, i64::from(max));
        // A question refused before any hold is given back in the row.
        new_run(&pool, "run-p2-q2", "/work/p2").await;
        // Another question holds most of what this run has left.
        let poor = guard(0.2);
        let hold = poor.try_reserve_side(0.15, 0.0).unwrap();
        assert!(hold > 0.0);
        let refused = oracle::ask(
            &op,
            "run-p2-q2",
            &poor,
            "claude-haiku-5-5",
            &[],
            &req("Why?", ""),
        )
        .await;
        assert!(matches!(refused, Err(Error::NotEnoughLeft { .. })));
        assert_eq!(stored(pool.clone(), "run-p2-q2").await, 0);
    });
    oracle::clear_pool();
}

// --- a model listed twice -------------------------------------------------------

#[test]
fn an_author_listed_twice_keeps_the_stricter_floor() {
    let mut cat = catalog();
    cat.insert(0, cand("kimi-k3", Privacy::Anonymized, true, (2.0, 10.0)));
    for order in [false, true] {
        let mut listing = cat.clone();
        if order {
            listing.reverse();
        }
        let facts = Facts {
            catalog: &listing,
            sensitive: false,
            author: "kimi-k3",
            left_usd: Some(5.0),
        };
        assert_eq!(
            super::floor_of(&facts),
            Privacy::Private,
            "reversed: {order}"
        );
        let decision = consult(Step::Plan, &facts).unwrap();
        assert!(decision.privacy >= Privacy::Private, "{decision:?}");
        assert_ne!(decision.model, "claude-opus-5-5");
    }
}

#[test]
fn a_rule_model_listed_twice_is_as_private_as_its_least_private_listing() {
    let mut cat = catalog();
    cat.insert(
        0,
        cand(
            "e2ee-kimi-k3-1-pro-p",
            Privacy::Anonymized,
            true,
            (1.0, 5.0),
        ),
    );
    for order in [false, true] {
        let mut listing = cat.clone();
        if order {
            listing.reverse();
        }
        let facts = Facts {
            catalog: &listing,
            sensitive: true,
            author: "kimi-k3",
            left_usd: Some(5.0),
        };
        // The only TEE the rules name is listed as anonymized once: nothing goes.
        assert!(consult(Step::Plan, &facts).is_err(), "reversed: {order}");
    }
}

// --- a served value, through the real disposition ---------------------------------

#[test]
fn a_value_the_app_served_sends_the_question_to_a_tee_only() {
    let (_h, _d) = marks();
    // Made now, so no file of the project holds it (a value the project
    // already shows protects nothing, and is not kept).
    let secret = format!("sk-live-{}", uuid::Uuid::new_v4().simple());
    let secret = secret.as_str();
    crate::code::rules::secret_values::remember(
        std::path::Path::new(".env"),
        &format!("API_KEY={secret}\nDEBUG=true\n"),
    );
    assert!(
        crate::code::rules::secret_values::any_kept(),
        "the value was kept"
    );
    let server = Server::start(|_| ok(vec![("x-carpe-cost-usdc-micro", "1000")], answer(100, 100)));
    let op = Hybrid::new(server.port, catalog());
    // In the question, and in the context.
    for (i, (question, context)) in [
        (format!("why does {secret} fail?"), String::new()),
        ("why?".to_string(), format!("env: {secret}")),
    ]
    .into_iter()
    .enumerate()
    {
        let g = guard(5.0);
        let got = run(oracle::ask(
            &op,
            &format!("run-p2-v{i}"),
            &g,
            "claude-haiku-5-5",
            &[],
            &req(&question, &context),
        ))
        .unwrap();
        assert!(got.model.starts_with("e2ee-"), "{}", got.model);
    }
    // The same question without it goes where the rules put it.
    let g = guard(5.0);
    let got = run(oracle::ask(
        &op,
        "run-p2-v9",
        &g,
        "claude-haiku-5-5",
        &[],
        &req("why?", ""),
    ))
    .unwrap();
    assert_eq!(got.model, "claude-opus-5-5");
    assert!(server
        .bodies()
        .iter()
        .take(2)
        .all(|b| b["model"].as_str().unwrap().starts_with("e2ee-")));
    crate::code::rules::secret_values::forget_all();
}

// --- the window is the print of one call -------------------------------------------

use super::window::{self, Caller, Unknown};

fn who(run: &str, session: &str) -> Caller {
    Caller {
        run_id: run.into(),
        lineage: vec![session.into()],
    }
}

fn print_of(question: &str) -> String {
    window::fingerprint(&serde_json::json!({"question": question})).unwrap()
}

#[test]
fn the_print_is_the_same_bytes_in_the_plugin_and_here() {
    // Computed by `oracle_print` of subrosa_code_guards.py.
    assert_eq!(
        window::fingerprint(&serde_json::json!({"question": "How?"})).unwrap(),
        "abd9228a3a38dc12b720f917fc1a526f7a3cdd91194bdc7c0f1af3b492b78b9e"
    );
    assert_eq!(
        window::fingerprint(&serde_json::json!({
            "question": "\u{e9} \n \"x\" \u{2028} \u{65e5}\u{672c}", "context": "c\t", "kind": "debug"
        }))
        .unwrap(),
        "35fe3c8f30b562df3ae487e65318bbc6706ae119d5429e1cd88513e419200feb"
    );
    // A field that is no string, or no question: no print, no window.
    for bad in [
        serde_json::json!({}),
        serde_json::json!({"question": 3}),
        serde_json::json!({"question": "x", "kind": null}),
        serde_json::json!({"question": "x", "context": ["a"]}),
    ] {
        assert!(window::fingerprint(&bad).is_none(), "{bad}");
    }
    // Extra keys and key order do not change it.
    assert_eq!(
        window::fingerprint(&serde_json::json!({"kind": "plan", "question": "How?", "extra": 1})),
        window::fingerprint(&serde_json::json!({"question": "How?"}))
    );
}

#[test]
fn a_window_serves_only_the_question_it_began_with() {
    window::close_spawn("sp-p2-a");
    let (pa, pb) = (print_of("A"), print_of("B"));
    assert!(window::open("sp-p2-a", "c1", who("run-A", "sess-A"), &pa));
    assert_eq!(window::take("sp-p2-a", &pb), Err(Unknown::Changed));
    assert_eq!(
        window::open_count("sp-p2-a"),
        1,
        "a stranger's question frees nothing"
    );
    assert_eq!(window::take("sp-p2-a", &pa).unwrap().run_id, "run-A");
    assert_eq!(window::take("sp-p2-a", &pa), Err(Unknown::None), "once");
    // A print that is no hash opens nothing.
    assert!(!window::open("sp-p2-a", "c2", who("run-A", "sess-A"), ""));
    assert!(!window::open(
        "sp-p2-a",
        "c2",
        who("run-A", "sess-A"),
        "abc"
    ));
}

#[test]
fn two_calls_with_one_provider_made_id_are_two_windows() {
    window::close_spawn("sp-p2-b");
    let (pa, pb) = (print_of("A"), print_of("B"));
    assert!(window::open(
        "sp-p2-b",
        "functions.ask_oracle:0",
        who("run-A", "sess-A"),
        &pa
    ));
    assert!(window::open(
        "sp-p2-b",
        "functions.ask_oracle:0",
        who("run-B", "sess-B"),
        &pb
    ));
    assert_eq!(window::take("sp-p2-b", &pb).unwrap().run_id, "run-B");
    assert_eq!(window::take("sp-p2-b", &pa).unwrap().run_id, "run-A");
}

#[test]
fn a_window_dies_with_its_call_its_run_and_its_spawn() {
    window::close_spawn("sp-p2-c");
    let p = print_of("A");
    assert!(window::open("sp-p2-c", "c1", who("run-C", "sess-C"), &p));
    window::close_call("sp-p2-c", "sess-C", "c1");
    assert_eq!(window::take("sp-p2-c", &p), Err(Unknown::None));
    assert!(window::open("sp-p2-c", "c2", who("run-C", "sess-C"), &p));
    window::close_run("run-C");
    assert_eq!(window::open_count("sp-p2-c"), 0);
    assert!(window::open("sp-p2-c", "c3", who("run-C", "sess-C"), &p));
    window::close_spawn("sp-p2-c");
    assert_eq!(window::open_count("sp-p2-c"), 0);
    // Another call's end closes nothing of this one.
    assert!(window::open("sp-p2-c", "c4", who("run-C", "sess-C"), &p));
    window::close_call("sp-p2-c", "sess-C", "c5");
    window::close_call("sp-p2-c", "sess-other", "c4");
    window::close_call("sp-p2-other", "sess-C", "c4");
    assert_eq!(window::open_count("sp-p2-c"), 1);
    window::close_spawn("sp-p2-c");
}

#[test]
fn two_windows_of_one_question_close_together_and_the_retry_is_served() {
    window::close_spawn("sp-p2-d");
    let p = print_of("A");
    assert!(window::open("sp-p2-d", "c1", who("run-D", "sess-D"), &p));
    assert!(window::open("sp-p2-d", "c2", who("run-D", "sess-D"), &p));
    assert_eq!(window::take("sp-p2-d", &p), Err(Unknown::Several));
    assert_eq!(
        window::open_count("sp-p2-d"),
        0,
        "a refusal frees its windows at once"
    );
    assert!(window::open("sp-p2-d", "c3", who("run-D", "sess-D"), &p));
    assert_eq!(window::take("sp-p2-d", &p).unwrap().run_id, "run-D");
}

// --- the plugin's half, in a real Python -------------------------------------------

/// The plugin writes the same print as the service, sends it with the
/// oracle's check only, and reports the end of the oracle's call only.
#[test]
fn the_plugin_sends_the_print_with_the_check_and_reports_the_end() {
    if !crate::test_python::python3_available("the oracle's plugin half") {
        return;
    }
    let script = r#"
import importlib.util, json, sys
spec = importlib.util.spec_from_file_location('guards', sys.argv[1])
g = importlib.util.module_from_spec(spec)
spec.loader.exec_module(g)
sent = []
g._post = lambda path, body, timeout: sent.append([path, body]) or {"action": "allow"}
g._lineage = lambda session: []
tool = g.ORACLE_TOOL
g.check_call(tool_name=tool, args={"question": "How?"}, session_id="s1", tool_call_id="c1")
g.check_call(tool_name="read_file", args={"question": "How?"}, session_id="s1", tool_call_id="c2")
g._tool_ended(tool_name=tool, tool_call_id="c1", session_id="s1")
g._tool_ended(tool_name="read_file", tool_call_id="c2", session_id="s1")
g._tool_ended(tool_name=tool, tool_call_id="c3", session_id="")
prints = [
    g.oracle_print({"question": "How?"}),
    g.oracle_print({"question": "é \n \"x\"   日本", "context": "c\t", "kind": "debug"}),
    g.oracle_print({"question": 3}),
    g.oracle_print("not a dict"),
    g.oracle_print({"question": "x", "kind": None}),
]
hooks = {}
class Ctx:
    def register_hook(self, name, fn): hooks.setdefault(name, []).append(fn)
g.install(Ctx(), lambda path, body, timeout: sent.append([path, body]) or None, lambda session: [])
ended = [fn.__name__ for fn in hooks.get("post_tool_call", [])]
print(json.dumps({"sent": sent, "prints": prints, "ended": ended}))
"#;
    let plugin =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/hermes/subrosa_code_guards.py");
    let output = std::process::Command::new("python3")
        .arg("-c")
        .arg(script)
        .arg(plugin)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let said: serde_json::Value = serde_json::from_slice(output.stdout.trim_ascii()).unwrap();
    let sent = said["sent"].as_array().unwrap();
    // The oracle's check carries the print, another tool's does not.
    assert_eq!(sent[0][0], "/guard/check");
    assert_eq!(sent[0][1]["args_sha256"], print_of("How?"));
    assert!(sent[1][1].get("args_sha256").is_none());
    // The end of the oracle's call, and of no other, nor without a session.
    assert_eq!(sent.len(), 3);
    assert_eq!(sent[2][0], "/guard/end");
    assert_eq!(sent[2][1]["tool_call_id"], "c1");
    assert_eq!(sent[2][1]["session_id"], "s1");
    assert_eq!(
        said["ended"],
        serde_json::json!(["_tool_ended"]),
        "the end hook is registered"
    );
    let prints = said["prints"].as_array().unwrap();
    assert_eq!(prints[0], print_of("How?"));
    assert_eq!(
        prints[1],
        window::fingerprint(&serde_json::json!({
            "question": "\u{e9} \n \"x\" \u{2028} \u{65e5}\u{672c}", "context": "c\t", "kind": "debug"
        }))
        .unwrap()
    );
    assert!(prints[2..].iter().all(|p| p == ""));
}
