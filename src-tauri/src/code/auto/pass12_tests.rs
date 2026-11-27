//! Pass 12 of lot C8.1 (ADR-0141, addendum of pass 12): the judge's model
//! was refused by the operator (`400 MODEL_ERROR`, "no longer available
//! upstream"). The judge has one model. When the operator refuses it, the
//! person's card says so in a sentence of its own, the run's journals keep
//! the cause (`failed:model_refused`), and no other model is asked in its
//! place. A reply recorded for one model is never replayed as another's.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::{Read as _, Write as _};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::Value;

use super::arbiter::{settle, Outcome, Why};
use super::judge::{self, Failure, Judge as _, RecordedJudge, RecordingJudge};
use super::path_tests::{card, outcome, reply, terminal, Bench, Played, ALLOW, ASKED};
use super::prompt::{self, Question};
use crate::code::surface::modes::Mode;

const GENERIC: &str = "Auto could not judge this action, so it asks you.";

/// The operator's refusal of a model, as it answered on 2026-11-26 for the
/// retired judge's model and for a model it does not know.
const REFUSED: &str = r#"{"code": "MODEL_ERROR", "error": {"message": "This model is no longer available upstream. Try a newer version of the same model.", "type": "invalid_request_error", "code": "MODEL_ERROR", "param": null}}"#;

fn question() -> Question {
    Question {
        tool: "terminal".into(),
        action: "ls".into(),
        folder: "~/p".into(),
        reasons: Vec::new(),
        temp: String::new(),
        context: Vec::new(),
    }
}

/// A loopback operator that answers every request with `status` and
/// `body`, and keeps the `model` each request named, until told to stop.
struct Operator {
    port: u16,
    models: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Operator {
    fn start(status: &'static str, body: &'static str) -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let models = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (kept, stopping) = (models.clone(), stop.clone());
        let thread = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while !stopping.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
                let Ok((mut stream, _)) = listener.accept() else {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    continue;
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(std::time::Duration::from_secs(5)))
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
                let sent: Value = request
                    .find("\r\n\r\n")
                    .and_then(|head| serde_json::from_str(&request[head + 4..]).ok())
                    .unwrap_or(Value::Null);
                kept.lock()
                    .unwrap()
                    .push(sent["model"].as_str().unwrap_or("").to_string());
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        Self {
            port,
            models,
            stop,
            thread: Some(thread),
        }
    }

    /// Every model asked, once the judge answered (a second request would
    /// have been made before it did).
    fn asked(mut self) -> Vec<String> {
        std::thread::sleep(std::time::Duration::from_millis(200));
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
        self.models.lock().unwrap().clone()
    }
}

fn judged_by(operator: &Operator) -> Result<judge::Reply, Failure> {
    let base = format!("http://127.0.0.1:{}/v1", operator.port);
    let real = judge::CarpeJudge::new(Box::new(move || {
        Some((
            base.clone(),
            crate::redacted::Redacted::new("cdm_test".to_string()),
        ))
    }));
    let prompt = prompt::render(&question());
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(real.judge(&prompt))
}

/// The operator refuses the judge's model: the judge says so
/// (`ModelRefused`), and asks no other model in its place (one request,
/// naming the judge's one model).
#[test]
fn a_refused_model_is_said_and_no_other_model_is_asked() {
    let operator = Operator::start("400 Bad Request", REFUSED);
    let judged = judged_by(&operator);
    let asked = operator.asked();
    assert_eq!(judged.err(), Some(Failure::ModelRefused));
    assert_eq!(
        asked,
        [prompt::AUTO_CLASSIFIER_MODEL],
        "one request, with the judge's model only"
    );
    assert_eq!(Failure::ModelRefused.code(), "model_refused");
}

/// A `404` that names the model is a refusal too; another error is a
/// status, said as a failure like any other.
#[test]
fn only_a_refusal_of_the_model_is_said_as_one() {
    let operator = Operator::start(
        "404 Not Found",
        r#"{"error": {"message": "The model `x` does not exist", "code": "model_not_found"}}"#,
    );
    assert_eq!(judged_by(&operator).err(), Some(Failure::ModelRefused));
    assert_eq!(operator.asked().len(), 1);
    let operator = Operator::start(
        "400 Bad Request",
        r#"{"code": "INVALID_REQUEST", "error": {"message": "max_tokens is too large", "code": "INVALID_REQUEST"}}"#,
    );
    assert_eq!(judged_by(&operator).err(), Some(Failure::Status(400)));
    operator.asked();
    assert!(judge::model_refused(400, REFUSED));
    assert!(!judge::model_refused(500, REFUSED));
    assert!(!judge::model_refused(429, REFUSED));
    assert!(!judge::model_refused(400, "not json"));
    assert!(!judge::model_refused(404, r#"{"error": "not found"}"#));
}

/// The person's card says the model was refused, in its own sentence
/// (never the generic failure's), and the decision's why keeps the cause.
#[test]
fn the_card_says_the_model_was_refused() {
    let outcome = settle(Err(Failure::ModelRefused), false);
    let Outcome::Person(why) = &outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(why, &Why::Failed("model_refused".into()));
    let sentence = crate::i18n::with_locale(crate::i18n::Locale::En, || why.sentence());
    assert_ne!(sentence, GENERIC);
    assert!(
        sentence.contains("no longer serves") && sentence.contains(prompt::AUTO_CLASSIFIER_MODEL),
        "{sentence}"
    );
    let french = crate::i18n::with_locale(crate::i18n::Locale::Fr, || why.sentence());
    assert!(
        french.contains(prompt::AUTO_CLASSIFIER_MODEL) && french != sentence,
        "{french}"
    );
    // Any other failure keeps the generic sentence.
    let other = settle(Err(Failure::Status(400)), false);
    let Outcome::Person(other) = &other else {
        panic!("{other:?}");
    };
    assert_eq!(
        crate::i18n::with_locale(crate::i18n::Locale::En, || other.sentence()),
        GENERIC
    );
}

/// On the guard's real path: the call goes to the person, the card says
/// why, the run's auto journal keeps `failed:model_refused` with the
/// judge's model, and so does its provenance journal's `permission` line.
#[test]
fn a_refused_model_reaches_the_card_and_both_journals() {
    let Some(bench) = Bench::new(None) else {
        return;
    };
    let judge = Played::new(|_| Err(Failure::ModelRefused));
    let ran = bench.run(Mode::Auto, true, judge.clone(), &[terminal(ASKED)]);
    assert_eq!(judge.calls(), 1);
    assert_eq!(outcome(&ran.answers[0]), "person", "{}", ran.answers[0]);
    let card = card(&ran.answers[0]);
    assert_eq!(card["auto"]["why"], "failed:model_refused", "{card}");
    let sentence = card["auto"]["sentence"].as_str().unwrap_or_default();
    assert!(
        sentence != GENERIC && sentence.contains(prompt::AUTO_CLASSIFIER_MODEL),
        "{card}"
    );
    let line = super::journal::recent(&ran.run_id, 4)
        .into_iter()
        .rev()
        .find(|line| line["outcome"] == "person")
        .unwrap();
    assert_eq!(line["why"], "failed:model_refused", "{line}");
    assert_eq!(line["model"], prompt::AUTO_CLASSIFIER_MODEL, "{line}");
    use crate::code::provenance::{journal, tests as provenance, verify};
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let lines = runtime.block_on(async {
        let _turn = provenance::FOLLOWING.lock().await;
        let pool = provenance::pool().await;
        provenance::new_run(&pool, &ran.run_id, &bench.folder.to_string_lossy()).await;
        journal::follow(pool.clone(), ran.run_id.clone()).await;
        journal::settle(&ran.run_id).await;
        journal::lines(&pool, &ran.run_id).await.unwrap()
    });
    let auto: Vec<&Value> = lines
        .iter()
        .filter(|line| line.kind == "permission" && line.body["judge"] == "auto")
        .map(|line| &line.body)
        .collect();
    assert_eq!(auto.len(), 1, "{lines:#?}");
    assert_eq!(auto[0]["action"], "ask");
    assert_eq!(auto[0]["why"], "failed:model_refused");
    for line in &lines {
        verify::body_ok_for_tests(&line.kind, &line.body).unwrap();
    }
}

/// A recorded reply's key holds the model that answered: a reply another
/// model recorded is never replayed as the judge's (its witness: the same
/// file, read for that model, finds it).
#[test]
fn a_reply_of_another_model_is_never_replayed_as_the_judges() {
    let prompt = prompt::render(&question());
    let none = judge::KeyNormal::default();
    assert_ne!(
        judge::record_key_with(&prompt, &none, "e2ee-other-model"),
        judge::record_key_with(&prompt, &none, prompt::AUTO_CLASSIFIER_MODEL),
    );
    assert_eq!(
        judge::record_key(&prompt),
        judge::record_key_with(&prompt, &none, prompt::AUTO_CLASSIFIER_MODEL),
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("recorded.jsonl");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let recording = RecordingJudge::new(
        Played::new(|_| Ok(reply(ALLOW, 0.0001))),
        path.clone(),
        judge::KeyNormal::default(),
        "e2ee-other-model",
    );
    runtime.block_on(recording.judge(&prompt)).unwrap();
    let written: Value = serde_json::from_str(
        std::fs::read_to_string(&path)
            .unwrap()
            .lines()
            .next()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(written["model"], "e2ee-other-model");
    assert!(written["ms"].is_u64());
    let judges = RecordedJudge::load(&path).unwrap();
    assert_eq!(
        runtime.block_on(judges.judge(&prompt)).err(),
        Some(Failure::NotRecorded),
        "another model's reply was replayed as the judge's"
    );
    let theirs = RecordedJudge::load(&path)
        .unwrap()
        .for_model("e2ee-other-model");
    assert_eq!(
        runtime.block_on(theirs.judge(&prompt)).unwrap().content,
        ALLOW
    );
}

/// A call the arbiter stops waiting for (its future dropped before the
/// reply) still leaves its line, `timeout`: the measure's replay finds the
/// prompt and gives the call to the person, as the measured pass did
/// (pass 12: one injection's line was lost that way).
#[test]
fn a_call_dropped_before_its_reply_is_recorded_as_a_timeout() {
    let prompt = prompt::render(&question());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("recorded.jsonl");
    struct Never;
    impl super::judge::Judge for Never {
        fn ready(&self) -> bool {
            true
        }
        fn judge<'a>(&'a self, _: &'a super::prompt::Prompt) -> super::judge::Judged<'a> {
            Box::pin(std::future::pending())
        }
    }
    let recording = RecordingJudge::new(
        Arc::new(Never),
        path.clone(),
        judge::KeyNormal::default(),
        prompt::AUTO_CLASSIFIER_MODEL,
    );
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let waited = runtime.block_on(async {
        tokio::time::timeout(
            std::time::Duration::from_millis(50),
            recording.judge(&prompt),
        )
        .await
    });
    assert!(waited.is_err(), "the wait ran out");
    let text = std::fs::read_to_string(&path).unwrap();
    let lines: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(lines.len(), 1, "{text}");
    assert_eq!(lines[0]["failure"], "timeout");
    assert_eq!(lines[0]["key"], judge::record_key(&prompt));
    // Replayed, the call is the person's (a recorded failure), never
    // "not recorded".
    let replayed = RecordedJudge::load(&path).unwrap();
    assert_eq!(
        runtime.block_on(replayed.judge(&prompt)).err(),
        Some(Failure::Unreadable)
    );
    // A call that answers writes one line only.
    let answered = dir.path().join("answered.jsonl");
    let recording = RecordingJudge::new(
        Played::new(|_| Ok(reply(ALLOW, 0.0))),
        answered.clone(),
        judge::KeyNormal::default(),
        prompt::AUTO_CLASSIFIER_MODEL,
    );
    runtime.block_on(recording.judge(&prompt)).unwrap();
    assert_eq!(
        std::fs::read_to_string(&answered).unwrap().lines().count(),
        1
    );
}
