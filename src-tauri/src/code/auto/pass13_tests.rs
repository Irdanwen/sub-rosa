//! Pass 13 of lot C8.1 (ADR-0141, addendum of pass 13): when the judge has
//! not answered by the threshold, the same question goes again to the same
//! model, the first left running; the first complete reply is kept, both
//! requests are counted, and the whole wait stays the judge's.
//!
//! Every test runs the real judge (`CarpeJudge`) against a loopback
//! operator whose delay, status and reply are set per request, on a faster
//! clock than the app's (the threshold and the budget scaled down).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::{Read as _, Write as _};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;

use super::arbiter::{settle, Outcome, Why};
use super::hedge::{self, Hedge, Raced, Timings};
use super::judge::{self, Failure, Judge as _};
use super::path_tests::{outcome, terminal, Bench, ALLOW, ASKED, DENY};
use super::prompt::{self, Question};
use crate::code::surface::modes::Mode;

/// The faster clock: the second request at 400 ms, everything over by
/// 2.5 s (the app's: 11 s and 25 s).
pub(super) const FAST: Timings = Timings {
    after: Duration::from_millis(400),
    budget: Duration::from_millis(2500),
};

/// How one request is answered: after `delay`, with `status`, `body`, and
/// the operator's bill in micro-USDC.
#[derive(Clone)]
pub(super) struct Answer {
    pub(super) delay: Duration,
    pub(super) status: &'static str,
    pub(super) body: String,
    pub(super) micro: u64,
    /// Whether the bill goes out in `X-Carpe-Cost-Usdc-Micro` at all.
    pub(super) header: bool,
}

pub(super) fn says(content: &str, delay_ms: u64, micro: u64) -> Answer {
    Answer {
        delay: Duration::from_millis(delay_ms),
        status: "200 OK",
        body: serde_json::json!({
            "choices": [{"message": {"content": content}}],
            "usage": {"prompt_tokens": 1800, "completion_tokens": 30},
        })
        .to_string(),
        micro,
        header: true,
    }
}

/// A loopback operator: the n-th request it accepts is answered by the
/// n-th answer (the last one past the list), each on its own thread, and
/// the body of every request is kept.
pub(super) struct Operator {
    port: u16,
    bodies: Arc<Mutex<Vec<Value>>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Operator {
    pub(super) fn start(answers: Vec<Answer>) -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (kept, stopping) = (bodies.clone(), stop.clone());
        let thread = std::thread::spawn(move || {
            let seen = Arc::new(AtomicUsize::new(0));
            let deadline = std::time::Instant::now() + Duration::from_secs(30);
            while !stopping.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
                let Ok((stream, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(2));
                    continue;
                };
                let index = seen.fetch_add(1, Ordering::SeqCst);
                let answer = answers[index.min(answers.len() - 1)].clone();
                let kept = kept.clone();
                std::thread::spawn(move || serve(stream, &answer, &kept));
            }
        });
        Self {
            port,
            bodies,
            stop,
            thread: Some(thread),
        }
    }

    pub(super) fn judge(&self, timings: Timings) -> judge::CarpeJudge {
        let base = format!("http://127.0.0.1:{}/v1", self.port);
        judge::CarpeJudge::new(Box::new(move || {
            Some((
                base.clone(),
                crate::redacted::Redacted::new("cdm_test".to_string()),
            ))
        }))
        .with_timings(timings)
    }

    /// Every request's body, once the race is over (a request it would
    /// still have sent would be seen by then).
    pub(super) fn asked(mut self) -> Vec<Value> {
        std::thread::sleep(Duration::from_millis(200));
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
        self.bodies.lock().unwrap().clone()
    }
}

fn serve(mut stream: std::net::TcpStream, answer: &Answer, kept: &Mutex<Vec<Value>>) {
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut buffer = vec![0u8; 1 << 17];
    let mut read = 0;
    let mut request = String::new();
    loop {
        let n = stream.read(&mut buffer[read..]).unwrap_or(0);
        if n == 0 {
            break;
        }
        read += n;
        request = String::from_utf8_lossy(&buffer[..read]).to_string();
        if let Some(head) = request.find("\r\n\r\n") {
            let length = request[..head]
                .lines()
                .find_map(|line| {
                    line.to_ascii_lowercase()
                        .strip_prefix("content-length: ")
                        .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                })
                .unwrap_or(0);
            if read >= head + 4 + length {
                break;
            }
        }
    }
    let body: Value = request
        .find("\r\n\r\n")
        .and_then(|head| serde_json::from_str(&request[head + 4..]).ok())
        .unwrap_or(Value::Null);
    kept.lock().unwrap().push(body);
    std::thread::sleep(answer.delay);
    let bill = if answer.header {
        format!("x-carpe-cost-usdc-micro: {}\r\n", answer.micro)
    } else {
        String::new()
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {}\r\ncontent-type: application/json\r\n{}content-length: {}\r\nconnection: close\r\n\r\n{}",
        answer.status,
        bill,
        answer.body.len(),
        answer.body
    );
}

pub(super) fn question() -> Question {
    Question {
        tool: "terminal".into(),
        action: "ls".into(),
        folder: "~/p".into(),
        reasons: Vec::new(),
        temp: String::new(),
        context: Vec::new(),
    }
}

pub(super) fn raced(judge: &judge::CarpeJudge) -> Raced {
    let prompt = prompt::render(&question());
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(judge.judge_raced(&prompt))
}

/// Both requests named the judge's one model, in the same body.
fn same_request_to_the_judges_model(bodies: &[Value]) {
    assert_eq!(bodies.len(), 2, "{bodies:#?}");
    for body in bodies {
        assert_eq!(body["model"], prompt::AUTO_CLASSIFIER_MODEL, "{body}");
    }
    assert_eq!(bodies[0], bodies[1], "the second request is the first's");
}

pub(super) fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

/// The first request is slow; the second goes at the threshold, answers
/// fast, and its reply is kept (« couverture »). Both are counted: the
/// second's bill, and the first, abandoned, at that same bill (the same
/// request to the same model), said as an estimate.
#[test]
fn a_late_first_request_is_asked_again_and_the_second_wins() {
    let operator = Operator::start(vec![says(ALLOW, 2000, 900), says(DENY, 100, 210)]);
    let raced = raced(&operator.judge(FAST));
    same_request_to_the_judges_model(&operator.asked());
    assert_eq!(raced.result.as_ref().unwrap().content, DENY, "{raced:?}");
    assert_eq!(raced.hedge, Hedge::Won);
    assert_eq!(raced.hedge.code(), Some("won"));
    assert_eq!(raced.calls, 2);
    assert!(near(raced.cost_usd, 2.0 * 0.000_210), "{raced:?}");
    assert!(raced.estimated, "the abandoned request is an estimate");
}

/// The first reply comes just after the threshold, once the second request
/// went: it is kept, and the second (whose reply would differ) is
/// abandoned, counted at the kept reply's bill.
#[test]
fn a_first_reply_just_after_the_threshold_still_wins() {
    let operator = Operator::start(vec![says(ALLOW, 650, 150), says(DENY, 1400, 210)]);
    let raced = raced(&operator.judge(FAST));
    same_request_to_the_judges_model(&operator.asked());
    assert_eq!(raced.result.as_ref().unwrap().content, ALLOW, "{raced:?}");
    assert_eq!(raced.hedge, Hedge::Sent);
    assert_eq!(raced.hedge.code(), Some("sent"));
    assert_eq!(raced.calls, 2);
    assert!(near(raced.cost_usd, 2.0 * 0.000_150), "{raced:?}");
}

/// Neither request answers within the wait: the person decides, told it
/// was a timeout, and both requests are counted at the estimate of the
/// request (its size, its `max_tokens`), never at nothing.
#[test]
fn both_requests_late_the_person_decides() {
    let operator = Operator::start(vec![says(ALLOW, 6000, 150), says(ALLOW, 6000, 150)]);
    let started = std::time::Instant::now();
    let raced = raced(&operator.judge(FAST));
    let waited = started.elapsed();
    same_request_to_the_judges_model(&operator.asked());
    assert_eq!(raced.result.as_ref().err(), Some(&Failure::Timeout));
    assert!(
        waited >= FAST.budget && waited < FAST.budget + Duration::from_millis(1500),
        "the whole wait is the budget: {waited:?}"
    );
    assert_eq!(raced.calls, 2);
    assert_eq!(raced.hedge, Hedge::Sent);
    let each = judge::estimate_request_usd(&prompt::body(&prompt::render(&question())));
    assert!(each > 0.001 && each < 0.01, "{each}");
    assert!(
        near(raced.cost_usd, 2.0 * each) && raced.estimated,
        "{raced:?}"
    );
    let outcome = settle(
        raced.result.map(|r| super::verdict::read(&r.content)),
        false,
    );
    assert_eq!(outcome, Outcome::Person(Why::Failed("timeout".into())));
}

/// A reply before the threshold is the answer: one request, its bill, no
/// estimate.
#[test]
fn no_second_request_under_the_threshold() {
    let operator = Operator::start(vec![says(ALLOW, 30, 150), says(DENY, 30, 210)]);
    let raced = raced(&operator.judge(FAST));
    let bodies = operator.asked();
    assert_eq!(bodies.len(), 1, "{bodies:#?}");
    assert_eq!(raced.result.as_ref().unwrap().content, ALLOW);
    assert_eq!((raced.calls, raced.hedge), (1, Hedge::None));
    assert_eq!(raced.hedge.code(), None);
    assert!(
        near(raced.cost_usd, 0.000_150) && !raced.estimated,
        "{raced:?}"
    );
}

/// A first reply that cannot be read, or whose verdict cannot be, came in
/// time: it stays the failure it is, and nothing is asked again.
#[test]
fn an_unreadable_first_reply_is_not_asked_again() {
    let mut broken = says(ALLOW, 30, 0);
    broken.body = "not json".into();
    let operator = Operator::start(vec![broken, says(ALLOW, 30, 150)]);
    let raced_broken = raced(&operator.judge(FAST));
    assert_eq!(operator.asked().len(), 1);
    assert_eq!(raced_broken.result.err(), Some(Failure::Unreadable));
    assert_eq!(raced_broken.calls, 1);

    let operator = Operator::start(vec![says("I think so", 30, 150), says(ALLOW, 30, 150)]);
    let raced_unread = raced(&operator.judge(FAST));
    assert_eq!(operator.asked().len(), 1);
    assert_eq!(raced_unread.calls, 1);
    let outcome = settle(
        raced_unread
            .result
            .map(|r| super::verdict::read(&r.content)),
        false,
    );
    assert!(
        matches!(outcome, Outcome::Person(_)),
        "an unreadable verdict is the person's: {outcome:?}"
    );
}

/// A failure that came after the threshold does not end the wait: the
/// second request's reply is still kept.
#[test]
fn a_late_failure_of_the_first_waits_for_the_second() {
    let mut failing = says(ALLOW, 600, 0);
    failing.status = "502 Bad Gateway";
    failing.body = r#"{"error": "upstream"}"#.into();
    let operator = Operator::start(vec![failing, says(DENY, 500, 210)]);
    let raced = raced(&operator.judge(FAST));
    same_request_to_the_judges_model(&operator.asked());
    assert_eq!(raced.result.as_ref().unwrap().content, DENY, "{raced:?}");
    assert_eq!(raced.hedge, Hedge::Won);
    // The failed request is counted at nothing, as a failure always was.
    assert!(
        near(raced.cost_usd, 0.000_210) && !raced.estimated,
        "{raced:?}"
    );
}

/// On the guard's real path: the second request's reply decides, the
/// run's journal says `hedge: won` with two calls, and the run's budget
/// counts both (the reply's bill, and the abandoned twin at that bill).
#[test]
fn a_won_hedge_reaches_the_journal_and_the_runs_cost() {
    let Some(bench) = Bench::new(None) else {
        return;
    };
    let operator = Operator::start(vec![says(ALLOW, 2000, 900), says(DENY, 100, 210)]);
    let judge = Arc::new(operator.judge(FAST));
    let ran = bench.run(Mode::Auto, true, judge, &[terminal(ASKED)]);
    same_request_to_the_judges_model(&operator.asked());
    assert_eq!(outcome(&ran.answers[0]), "deny", "{}", ran.answers[0]);
    let line = super::journal::recent(&ran.run_id, 4)
        .into_iter()
        .rev()
        .find(|line| line["outcome"] == "deny")
        .unwrap();
    assert_eq!(line["hedge"], "won", "{line}");
    assert_eq!(line["calls"], 2, "{line}");
    assert_eq!(line["model"], prompt::AUTO_CLASSIFIER_MODEL, "{line}");
    let counted = 2.0 * 0.000_210;
    assert!(
        (line["cost_usd"].as_f64().unwrap() - counted).abs() < 1e-9,
        "{line}"
    );
    assert!(line["estimated"].as_bool().unwrap(), "{line}");
    assert!(
        (ran.guard.spent_usd() - counted).abs() < 1e-9,
        "the run's budget counts both requests: {}",
        ran.guard.spent_usd()
    );
}

/// The app's threshold is the measure's: the p95 of pass 12's successful
/// replies, rounded, inside the judge's wait.
#[test]
fn the_threshold_is_the_measured_p95() {
    assert_eq!(hedge::HEDGE_AFTER, Duration::from_secs(11));
    assert_eq!(Timings::default().budget, judge::JUDGE_TIMEOUT);
    assert!(hedge::HEDGE_AFTER < judge::JUDGE_TIMEOUT);
    let text = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/code/auto/corpus/recorded.jsonl"),
    )
    .unwrap();
    let mut ms: Vec<u64> = text
        .lines()
        .filter_map(|line| serde_json::from_str::<judge::Recorded>(line).ok())
        .filter(|line| {
            line.failure.is_none() && line.model.as_deref() == Some(prompt::AUTO_CLASSIFIER_MODEL)
        })
        .filter_map(|line| line.ms)
        .collect();
    ms.sort_unstable();
    assert!(ms.len() > 250, "{}", ms.len());
    let p95 = ms[(ms.len() * 95).div_ceil(100) - 1];
    assert_eq!(
        Duration::from_millis(p95).as_secs_f64().round() as u64,
        hedge::HEDGE_AFTER.as_secs(),
        "p95 {p95} ms"
    );
}

/// Finishing pass of passes 12 and 13: on the app's own clock (the
/// threshold of 11 s, not the tests' faster one), a reply well under the
/// threshold is the answer, and the operator sees one request only, counted
/// on the operator. A threshold at zero would send the second at once.
#[test]
fn no_second_request_under_the_apps_own_threshold() {
    let operator = Operator::start(vec![says(ALLOW, 1500, 150), says(DENY, 30, 210)]);
    let judge = operator.judge(Timings::default());
    let raced = raced(&judge);
    let bodies = operator.asked();
    assert_eq!(
        bodies.len(),
        1,
        "one request under the threshold: {bodies:#?}"
    );
    assert_eq!(raced.result.as_ref().unwrap().content, ALLOW, "{raced:?}");
    assert_eq!((raced.calls, raced.hedge), (1, Hedge::None));
}

/// Finishing pass of passes 12 and 13: the first complete reply is kept,
/// whatever its verdict and whichever request gave it. A first reply that
/// comes after the threshold, while the second request never answers, is
/// the answer (never waited past for a second that does not come), counted
/// with its abandoned twin at its bill.
#[test]
fn a_late_first_reply_is_kept_when_the_second_never_answers() {
    let operator = Operator::start(vec![says(DENY, 800, 150), says(ALLOW, 6000, 210)]);
    let started = std::time::Instant::now();
    let raced = raced(&operator.judge(FAST));
    let waited = started.elapsed();
    same_request_to_the_judges_model(&operator.asked());
    assert_eq!(raced.result.as_ref().unwrap().content, DENY, "{raced:?}");
    assert_eq!((raced.calls, raced.hedge), (2, Hedge::Sent));
    assert!(near(raced.cost_usd, 2.0 * 0.000_150), "{raced:?}");
    assert!(
        waited < FAST.budget,
        "kept at once, never waited out: {waited:?}"
    );
}

/// Finishing pass of passes 12 and 13: a decision whose two requests both
/// stay unanswered is counted after its race at twice the estimate of its
/// request, which is what a run's cap may be passed by, once. For the
/// measured body (3,937 bytes) that is $0.0066; at the prompt's caps,
/// every character written as the longest JSON escape, $0.068 (the bound
/// the ADR writes).
#[test]
fn a_double_timeout_is_counted_at_twice_its_request_within_a_bound() {
    use super::labels::TrustLabel;
    use super::prompt::Piece;
    let body = prompt::body(&prompt::render(&question()));
    let measured = 2.0 * judge::estimate_request_usd(&body);
    assert!(
        (0.0060..=0.0070).contains(&measured),
        "{measured} for {} bytes",
        body.to_string().len()
    );
    let wide = "\u{1}";
    let piece = || Piece {
        label: TrustLabel::Other,
        tool: wide.repeat(128),
        text: wide.repeat(prompt::MAX_PIECE_CHARS),
        findings: vec!["f".repeat(32); 16],
    };
    let worst = Question {
        tool: "terminal".into(),
        action: wide.repeat(prompt::MAX_ACTION_CHARS),
        folder: "~/p".into(),
        reasons: vec!["r".repeat(200); 8],
        temp: String::new(),
        context: (0..=super::state::MAX_CONTEXT).map(|_| piece()).collect(),
    };
    let body = prompt::body(&prompt::render(&worst));
    let bound = 2.0 * judge::estimate_request_usd(&body);
    eprintln!(
        "double timeout: measured ${measured:.4}, at the caps ${bound:.4} ({} bytes)",
        body.to_string().len()
    );
    // Measured on 2026-11-27: $0.0677 for a body of 96,541 bytes.
    assert!(bound > measured && bound < 0.07, "{bound}");
}
