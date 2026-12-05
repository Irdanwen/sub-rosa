//! Pass 7 of C7.3/C7.4, apart from `tests.rs` (the file-size ratchet: a
//! file above the ceiling never grows): the same-result question, the cut
//! reply, the billed cost the seat keeps. Pass 8: the separation.

use super::objection;
use super::{CheckFile, Ecosystem};

/// Pass 7: on the same result, the author is told the input ALONE: neither
/// the result the two gave, nor the rival. A proved contestation still
/// shows both results; anything else asks nothing.
#[test]
fn on_the_same_result_the_author_is_told_the_input_alone() {
    use super::answer::{asked, question, system, Asked};
    let files = vec![CheckFile {
        path: "tests/test_a.py".into(),
        content: "def test_a():\n    assert slugify('A') == 'a'\n".into(),
    }];
    let rival = objection::Rival {
        path: "slug.py".into(),
        content: "def slugify(text):\n    return 'RIVAL_BODY'\n".into(),
        call: "slugify".into(),
        args: vec![serde_json::json!("Hello World")],
        why: String::new(),
    };
    let same = objection::Contestation {
        proved: false,
        set_aside: Some(objection::SetAside::SameResult),
        input: "slugify(\"Hello World\")".into(),
        builder: Some(objection::Outcome::Value("\"Hello-World\"".into())),
        rival: Some(objection::Outcome::Value("\"Hello-World\"".into())),
        why: String::new(),
        detail: String::new(),
        proposal: Some(rival.clone()),
    };
    assert_eq!(asked(&same), Some(Asked::SameResult));
    for seed in [2, 3] {
        let message = question(
            "slugify(text: str) -> str",
            &files,
            Ecosystem::Pytest,
            &same,
            seed,
        );
        assert!(message.contains("slugify(\"Hello World\")"), "{message}");
        assert!(message.contains("slugify('A') == 'a'"), "{message}");
        assert!(
            !message.contains("Hello-World") && !message.contains("RIVAL_BODY"),
            "a result or the rival told: {message}"
        );
        let lower = message.to_ascii_lowercase();
        assert!(
            !lower.contains("gives:") && !lower.contains("implementation"),
            "{message}"
        );
    }
    let said = system(Asked::SameResult).to_ascii_lowercase();
    assert!(
        !said.contains("different results") && !said.contains("two implementations"),
        "{said}"
    );
    // Proved: both results, as before.
    let mut proved = same.clone();
    proved.proved = true;
    proved.set_aside = None;
    proved.rival = Some(objection::Outcome::Value("\"hello-world\"".into()));
    assert_eq!(asked(&proved), Some(Asked::Proved));
    let message = question(
        "slugify(text: str) -> str",
        &files,
        Ecosystem::Pytest,
        &proved,
        2,
    );
    assert!(
        message.contains("\"Hello-World\"") && message.contains("\"hello-world\""),
        "{message}"
    );
    // Red on the rival, a cut reply, unread: no question.
    for why in [
        objection::SetAside::ChecksRed,
        objection::SetAside::Cut,
        objection::SetAside::Unread,
    ] {
        let mut other = same.clone();
        other.set_aside = Some(why);
        assert_eq!(asked(&other), None);
    }
    // The same result with no rival kept asks nothing.
    let mut bare = same;
    bare.proposal = None;
    assert_eq!(asked(&bare), None);
}

/// A loopback operator that answers `status` with `headers` and `body` to
/// each of up to `n` requests, and keeps each request.
pub(super) fn fake_operator(
    status: &'static str,
    headers: &'static str,
    body: String,
    n: usize,
) -> (u16, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use std::io::{Read as _, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let kept = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().take(n) {
            let Ok(mut stream) = stream else { break };
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut buffer = vec![0u8; 65536];
            let mut read = 0;
            loop {
                let got = stream.read(&mut buffer[read..]).unwrap_or(0);
                if got == 0 {
                    break;
                }
                read += got;
                let text = String::from_utf8_lossy(&buffer[..read]).to_string();
                if let Some(end) = text.find("\r\n\r\n") {
                    let length = text
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                        })
                        .unwrap_or(0);
                    if read >= end + 4 + length {
                        break;
                    }
                }
            }
            kept.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&buffer[..read]).to_string());
            let _ = write!(stream, "HTTP/1.1 {status}\r\ncontent-type: application/json\r\n{headers}content-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
        }
    });
    (port, seen)
}

/// Pass 7: a reply cut at its tokens (`finish_reason: length`), or empty,
/// is said with its cause and read as nothing, even when its text holds a
/// whole rival: one request, never a second. What Carpe Diem billed is
/// kept from its header.
#[test]
fn a_cut_reply_is_said_with_its_cause_and_proves_nothing() {
    let rival = "```subrosa-module\ndef slugify(text):\n    return text\n```\n```subrosa-rival\n{\"path\": \"slug.py\", \"call\": \"slugify\", \"args\": [\"a_b\"]}\n```";
    assert!(matches!(
        objection::read(Some(rival)),
        objection::Reply::Rival(_)
    ));
    let cut = serde_json::json!({
        "choices": [{"finish_reason": "length", "message": {"content": rival}}],
        "usage": {"prompt_tokens": 1500, "completion_tokens": 12000, "completion_tokens_details": {"reasoning_tokens": 11800}},
    });
    let empty = serde_json::json!({
        "choices": [{"finish_reason": "stop", "message": {"content": ""}}],
        "usage": {"prompt_tokens": 1500, "completion_tokens": 9000, "completion_tokens_details": {"reasoning_tokens": 9000}},
    });
    let whole = serde_json::json!({
        "choices": [{"finish_reason": "stop", "message": {"content": rival}}],
        "usage": {"prompt_tokens": 1500, "completion_tokens": 900},
    });
    for (what, value, wanted) in [
        ("cut", &cut, "finish_reason: length"),
        ("empty", &empty, "empty"),
    ] {
        let (port, seen) = fake_operator(
            "200 OK",
            "x-carpe-cost-usdc-micro: 8123\r\n",
            value.to_string(),
            2,
        );
        let seat = objection::CarpeSeat::new(Box::new(move || {
            Some((
                format!("http://127.0.0.1:{port}"),
                "cdm_test_only".to_string(),
            ))
        }));
        match super::ObjectionSeat::contest(&seat, "the message") {
            Err(objection::SeatFailure::Cut(cause)) => {
                assert!(
                    cause.contains(wanted) && cause.contains("reasoning"),
                    "{what}: {cause}"
                );
            }
            other => panic!("{what}: a cut reply was read: {other:?}"),
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert_eq!(
            seen.lock().unwrap().len(),
            1,
            "{what}: one request, never a second"
        );
        let used = seat.used.lock().unwrap().clone();
        assert_eq!(used.len(), 1);
        assert_eq!(used[0].billed_micro, Some(8123), "{what}: the billed cost");
    }
    // A whole reply is read, its cost kept; without the header, none.
    let (port, _) = fake_operator("200 OK", "", whole.to_string(), 1);
    let seat = objection::CarpeSeat::new(Box::new(move || {
        Some((
            format!("http://127.0.0.1:{port}"),
            "cdm_test_only".to_string(),
        ))
    }));
    let reply = super::ObjectionSeat::contest(&seat, "the message").unwrap();
    assert!(matches!(
        objection::read(Some(&reply)),
        objection::Reply::Rival(_)
    ));
    assert_eq!(seat.used.lock().unwrap()[0].billed_micro, None);
    assert_eq!(objection::cut_cause(&whole), None);
}

/// Pass 8 (the pilot's decision): on a proved round the author's check
/// says what E must give by the card, and it judges the builder's code;
/// the rival only shows that it pins something. Red on the builder's code:
/// a catch, whether the rival passes or not (`h12`: the rival right, the
/// builder wrong; most falsified cards: both wrong). Green there and red
/// on the rival: the hole is closed. Green on both, or not run on one
/// side: it settles nothing, said with its cause.
#[test]
fn the_answer_judges_the_builders_code_and_the_rival_shows_it_pins() {
    use super::answer::{separates, FailsOn};
    assert_eq!(separates(Some(true), Some(false)), Ok(FailsOn::Builder));
    assert_eq!(separates(Some(false), Some(false)), Ok(FailsOn::Builder));
    assert_eq!(separates(Some(false), Some(true)), Ok(FailsOn::Rival));
    for (on_rival, on_builder, cause) in [
        (
            Some(true),
            Some(true),
            "passes on the rival and on the builder's code",
        ),
        (None, Some(false), "does not run on the rival"),
        (None, Some(true), "does not run on the rival"),
        (Some(true), None, "does not run on the builder's code"),
        (Some(false), None, "does not run on the builder's code"),
        (None, None, "does not run on the rival"),
    ] {
        match separates(on_rival, on_builder) {
            Err(said) => assert!(said.contains(cause), "{on_rival:?} {on_builder:?}: {said}"),
            Ok(side) => panic!("{on_rival:?} {on_builder:?} settled on {side:?}"),
        }
    }
}

// --- Pass 9: the answer is a value, the app writes the check ---------------

/// A folder of the person's and the app's data, apart.
pub(super) fn dirs() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let (data, folder) = (base.join("data"), base.join("project"));
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    (dir, data, folder)
}

pub(super) fn proved(input: &str, builder: &str, rival: &str) -> objection::Contestation {
    objection::Contestation {
        proved: true,
        set_aside: None,
        input: input.into(),
        builder: Some(objection::Outcome::Value(builder.into())),
        rival: Some(objection::Outcome::Value(rival.into())),
        why: String::new(),
        detail: String::new(),
        proposal: None,
    }
}

/// Step 0 played: every test of every file red on its assertion.
struct AllRed;

impl super::StepZero for AllRed {
    fn run(
        &self,
        proposal: &super::Proposal,
    ) -> Result<Vec<super::outcome::Run>, super::exec::Failure> {
        Ok(proposal
            .files
            .iter()
            .map(|file| one_run(&file.path, super::outcome::TestStatus::Assertion))
            .collect())
    }
}

fn card(task_id: &str) -> super::Card<'_> {
    super::Card {
        task_id,
        kind: super::CheckKind::RedGreen,
        interface: super::corpus_tests::JS_INTERFACE,
        author_model: "kimi-k2-7-code",
        builder_model: "qwen3-coder-480b-a35b-instruct-turbo",
        returned: true,
    }
}

const GENUINE_JS: &str = "import { test } from \"node:test\";\nimport assert from \"node:assert/strict\";\nimport { slugify } from \"../src/slug.mjs\";\n\ntest(\"lowercases and joins with dashes\", () => {\n  assert.equal(slugify(\"Hello World\"), \"hello-world\");\n  assert.equal(slugify(\"C3PO 2024\"), \"c3po-2024\");\n});\n";

fn rival_on(path: &str, args: serde_json::Value) -> objection::Rival {
    objection::Rival {
        path: path.into(),
        content: "RIVAL".into(),
        call: "slugify".into(),
        args: args.as_array().unwrap().clone(),
        why: String::new(),
    }
}

/// Pass 9 (E1, E2): the author's reply is read strictly: one block, one
/// object, exactly one of `returns`, `raises`, `undecided`. A block of
/// check files is code: read only to say why it is refused. Anything else
/// (another input named, two keys, a name that is not one) is unread.
#[test]
fn the_answer_is_read_strictly_as_one_value() {
    use super::answer::{read, Answer};
    use super::round_check::Said;
    let block = |body: &str| format!("Here.\n```subrosa-answer\n{body}\n```\n");
    assert_eq!(
        read(Some(&block("{\"returns\": \"a-b\"}"))),
        Answer::Said(Said::Returns(serde_json::json!("a-b")))
    );
    assert_eq!(
        read(Some(&block("{\"returns\": null}"))),
        Answer::Said(Said::Returns(serde_json::Value::Null))
    );
    assert_eq!(
        read(Some(&block("{\"returns\": [1, \"x\", {\"k\": true}]}"))),
        Answer::Said(Said::Returns(serde_json::json!([1, "x", {"k": true}])))
    );
    assert_eq!(
        read(Some(&block("{\"raises\": \"TypeError\"}"))),
        Answer::Said(Said::Raises("TypeError".into()))
    );
    assert!(matches!(
        read(Some(&block("{\"undecided\": \"the card says nothing of underscores\"}"))),
        Answer::Said(Said::Undecided(why)) if why.contains("underscores")
    ));
    // E2: no other input can be named, nor two things said.
    for body in [
        "{\"returns\": \"a-b\", \"input\": \"slugify(\\\"x\\\")\"}",
        "{\"returns\": \"a-b\", \"raises\": \"TypeError\"}",
        "{}",
        "{\"raises\": \"Type Error()\"}",
        "{\"raises\": 3}",
        "[\"a-b\"]",
        "\"a-b\"",
    ] {
        assert!(
            matches!(read(Some(&block(body))), Answer::Unread(_)),
            "{body}"
        );
    }
    let two = format!("{}{}", block("{\"returns\": 1}"), block("{\"returns\": 2}"));
    assert!(matches!(read(Some(&two)), Answer::Unread(_)));
    // E1: the author's code, however it is written, is never an answer.
    let code = "```subrosa-checks\n{\"ecosystem\": \"pytest\", \"files\": [{\"path\": \"tests/test_e.py\", \"content\": \"import missing\\n\\ndef test_e():\\n    assert slugify('a_b') == 'a-b'\\n\"}]}\n```";
    assert!(matches!(read(Some(code)), Answer::Code(files) if files.len() == 1));
    assert!(matches!(
        read(Some("```subrosa-undecided\n{\"why\": \"x\"}\n```")),
        Answer::Unread(_)
    ));
    assert!(matches!(read(Some("I think so.")), Answer::Unread(_)));
    assert!(matches!(read(None), Answer::Unread(_)));
}

/// Pass 9: the round's check is the app's template: the call on E as the
/// seat wrote it, one assertion on what it gave. Nothing of the author's
/// but the value, embedded as a JSON string; a raised name only one the
/// card's text writes.
#[test]
fn the_round_check_is_the_apps_template() {
    use super::round_check::{named_by_card, path_for, render, Said};
    let existing = vec![CheckFile {
        path: "tests/test_weak.py".into(),
        content: String::new(),
    }];
    let py = render(
        Ecosystem::Pytest,
        &existing,
        &rival_on(
            "src/textkit/slug.py",
            serde_json::json!(["a_b", {"k": [1]}]),
        ),
        &Said::Returns(serde_json::json!("a-\"b\"\n")),
    )
    .unwrap();
    assert_eq!(py.path, "tests/test_subrosa_round.py");
    assert!(
        py.content
            .contains("from textkit.slug import slugify as _sr_call\n"),
        "{}",
        py.content
    );
    assert!(
        py.content
            .contains("_SR_ARGS = _sr_json.loads(\"[\\\"a_b\\\",{\\\"k\\\":[1]}]\")"),
        "{}",
        py.content
    );
    assert!(
        py.content.contains(
            "_SR_WANT = _sr_json.loads(\"{\\\"returns\\\":\\\"a-\\\\\\\"b\\\\\\\"\\\\n\\\"}\")"
        ),
        "{}",
        py.content
    );
    assert_eq!(py.content.matches("assert ").count(), 1, "{}", py.content);
    assert!(py.content.contains("got = _sr_call(*_SR_ARGS)"));
    let js = render(
        Ecosystem::NodeTest,
        &[CheckFile {
            path: "tests/unit/a.test.mjs".into(),
            content: String::new(),
        }],
        &rival_on("src/slug.mjs", serde_json::json!(["a_b"])),
        &Said::Raises("RangeError".into()),
    )
    .unwrap();
    assert_eq!(js.path, "tests/unit/subrosa_round.test.mjs");
    assert!(
        js.content
            .contains("import { slugify as sr_call } from \"../../src/slug.mjs\";"),
        "{}",
        js.content
    );
    assert!(
        js.content.contains("{\\\"raises\\\":\\\"RangeError\\\"}"),
        "{}",
        js.content
    );
    assert_eq!(
        js.content.matches("sr_assert.").count(),
        1,
        "{}",
        js.content
    );
    // Nothing to assert, no runner with a template: no check.
    assert!(render(
        Ecosystem::Pytest,
        &existing,
        &rival_on("slug.py", serde_json::json!(["a"])),
        &Said::Undecided("x".into())
    )
    .is_none());
    assert!(render(
        Ecosystem::Vitest,
        &existing,
        &rival_on("src/slug.mjs", serde_json::json!(["a"])),
        &Said::Returns(serde_json::json!("a"))
    )
    .is_none());
    assert_eq!(path_for(Ecosystem::Cargo, &existing), None);
    // The card's precondition, by its words.
    let card = "slugify(text: str) -> str, in slug.py: lowercase; TypeError on None.";
    assert!(named_by_card(card, "TypeError"));
    assert!(!named_by_card(card, "ValueError"));
    assert!(!named_by_card(card, "Type"));
    assert!(!named_by_card("raises `SlugError`.", "Error"));
    assert!(named_by_card("raises `SlugError`.", "SlugError"));
}

fn one_run(file: &str, status: super::outcome::TestStatus) -> super::outcome::Run {
    super::outcome::Run {
        files: vec![file.into()],
        exit: Some(1),
        tests: Some(vec![super::outcome::TestResult {
            file: file.into(),
            name: "test_subrosa_round".into(),
            status,
            detail: String::new(),
        }]),
        ..super::outcome::Run::default()
    }
}

/// Pass 9 (E1): a catch needs a red BY THE ROUND CHECK'S ASSERTION. A
/// `TypeError` of the runner, an import that fails, a skip, a reach past
/// the separation, a run past its time or not contained: not run.
#[test]
fn a_red_counts_only_by_the_round_checks_assertion() {
    use super::outcome::TestStatus;
    use super::round_check::by_the_assertion;
    let file = "tests/test_subrosa_round.py";
    assert_eq!(
        by_the_assertion(&[one_run(file, TestStatus::Passed)], file),
        Some(true)
    );
    assert_eq!(
        by_the_assertion(&[one_run(file, TestStatus::Assertion)], file),
        Some(false)
    );
    for status in [
        TestStatus::Failed,
        TestStatus::Errored,
        TestStatus::Skipped,
        TestStatus::Boundary,
    ] {
        assert_eq!(
            by_the_assertion(&[one_run(file, status)], file),
            None,
            "{status:?}"
        );
    }
    let mut late = one_run(file, TestStatus::Assertion);
    late.timed_out = true;
    assert_eq!(by_the_assertion(&[late], file), None);
    let mut loose = one_run(file, TestStatus::Assertion);
    loose.uncontained = true;
    assert_eq!(by_the_assertion(&[loose], file), None);
    let mut unread = one_run(file, TestStatus::Assertion);
    unread.tests = None;
    assert_eq!(by_the_assertion(&[unread], file), None);
    let mut two = one_run(file, TestStatus::Assertion);
    let first = two.tests.as_ref().unwrap()[0].clone();
    two.tests.as_mut().unwrap().push(first);
    assert_eq!(by_the_assertion(&[two], file), None);
    assert_eq!(
        by_the_assertion(&[one_run("tests/other.py", TestStatus::Assertion)], file),
        None
    );
}

/// Pass 9 (B3): at step 0 the round's check may already pass (the stub
/// gives what the card wants for E); it must still run, green or red by
/// its assertion. Every other file keeps step 0's rule.
#[test]
fn a_round_check_the_stub_already_meets_runs_at_step_zero() {
    use super::outcome::{red_at_step_zero_sparing, TestStatus};
    let round = "tests/test_subrosa_round.py";
    let other = "tests/test_weak.py";
    let files = vec![other.to_string(), round.to_string()];
    let mut green = one_run(round, TestStatus::Passed);
    green.exit = Some(0);
    let runs = [one_run(other, TestStatus::Assertion), green.clone()];
    assert!(red_at_step_zero_sparing(Ecosystem::Pytest, &runs, &files, Some(round)).is_ok());
    assert!(red_at_step_zero_sparing(Ecosystem::Pytest, &runs, &files, None).is_err());
    // Still held to run.
    for status in [TestStatus::Failed, TestStatus::Errored, TestStatus::Skipped] {
        let runs = [
            one_run(other, TestStatus::Assertion),
            one_run(round, status),
        ];
        assert!(
            red_at_step_zero_sparing(Ecosystem::Pytest, &runs, &files, Some(round)).is_err(),
            "{status:?}"
        );
    }
    // The other files are never spared.
    let mut passes = one_run(other, TestStatus::Passed);
    passes.exit = Some(0);
    assert!(
        red_at_step_zero_sparing(Ecosystem::Pytest, &[passes, green], &files, Some(round)).is_err()
    );
}

/// Pass 9: the gate spares the app's round check, exactly as the template
/// wrote it, and nothing else: one byte changed, it is read as the
/// author's (and refused: the template raises again what is not the
/// project's).
#[test]
fn only_the_apps_round_check_byte_for_byte_is_spared_the_gate() {
    use super::round_check::{render, Said};
    let (_dir, data, folder) = dirs();
    let store = super::store::Store::open(&data, &folder).unwrap();
    let step = AllRed;
    let proposal = super::Proposal {
        ecosystem: Ecosystem::NodeTest,
        files: vec![CheckFile {
            path: "tests/slug_basic.test.mjs".into(),
            content: GENUINE_JS.into(),
        }],
    };
    let rendered = render(
        Ecosystem::NodeTest,
        &proposal.files,
        &rival_on("src/slug.mjs", serde_json::json!(["a_b"])),
        &Said::Returns(serde_json::json!("a-b")),
    )
    .unwrap();
    let with = |file: &CheckFile| {
        let mut files = proposal.files.clone();
        files.push(file.clone());
        format!(
            "```subrosa-checks\n{}\n```",
            serde_json::json!({"ecosystem": proposal.ecosystem, "files": files})
        )
    };
    let card_a = card("task-a");
    let spared =
        super::adopt::adopt_round(&store, &card_a, &with(&rendered), &step, Some(&rendered));
    assert!(matches!(spared, super::Adoption::Adopted(_)), "{spared:?}");
    let mut changed = rendered.clone();
    changed.content.push(' ');
    let card = card("task-b");
    for (what, adoption) in [
        (
            "one byte changed",
            super::adopt::adopt_round(&store, &card, &with(&changed), &step, Some(&rendered)),
        ),
        (
            "no round named",
            super::adopt::adopt(&store, &card, &with(&rendered), &step),
        ),
    ] {
        assert!(
            matches!(adoption, super::Adoption::Refused(ref reasons) if reasons.iter().any(|reason| reason.rule == "forge")),
            "{what}: {adoption:?}"
        );
    }
}

/// Pass 9 (E3): the card's round is written in the store BEFORE the author
/// is asked; a second asking calls nobody; a round is settled once; a
/// restart (the store opened again) sees it; each refusal is counted.
#[test]
fn the_round_is_written_before_the_author_is_asked() {
    let (_dir, data, folder) = dirs();
    let store = super::store::Store::open(&data, &folder).unwrap();
    let judged = proved("slugify(\"a_b\")", "\"a-b\"", "\"a_b\"");
    let calls = std::sync::atomic::AtomicUsize::new(0);
    let author = || {
        calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        assert!(
            store.round_opened("task-r"),
            "the author is asked before the round is written"
        );
        Some("the reply".to_string())
    };
    assert!(!store.round_opened("task-r"));
    assert_eq!(
        super::answer::ask(&store, "task-r", &judged, &author),
        Ok(Some("the reply".into()))
    );
    let again = super::answer::ask(&store, "task-r", &judged, &author);
    assert!(
        matches!(again, Err(ref reason) if reason.rule == "round_taken"),
        "{again:?}"
    );
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(store.settle_round("task-r").is_ok());
    assert!(store.settle_round("task-r").is_err(), "settled twice");
    assert!(
        store.settle_round("task-never").is_err(),
        "settled without a round"
    );
    let restarted = super::store::Store::open(&data, &folder).unwrap();
    assert!(restarted.round_opened("task-r"));
    assert!(super::answer::ask(&restarted, "task-r", &judged, &author).is_err());
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    let counted = restarted.rounds_refused("task-r");
    assert_eq!(counted.get("opened"), Some(&2), "{counted:?}");
    assert_eq!(counted.get("settled"), Some(&1), "{counted:?}");
}

/// Pass 9 (B1): each result is shown in one normalized form (its compact
/// JSON, written again by the app), the same for both sides: the two
/// lines are exactly what the two values give, byte for byte, in either
/// order, and their lengths differ only by the values'. What remains is
/// the content itself (ADR-0132, pass 9).
#[test]
fn the_two_results_are_shown_in_one_normalized_form() {
    use super::answer::{question, shown};
    let files = vec![CheckFile {
        path: "tests/test_a.py".into(),
        content: "def test_a():\n    assert slugify('A') == 'a'\n".into(),
    }];
    let mut judged = proved("slugify(\"a_b\")", " \"a-b\"\n", "\"a__b\" ");
    judged.builder = Some(objection::Outcome::Value(" [1,  \"a-b\"]\n".into()));
    assert_eq!(shown(judged.builder.as_ref().unwrap()), "[1,\"a-b\"]");
    assert_eq!(shown(judged.rival.as_ref().unwrap()), "\"a__b\"");
    assert_eq!(
        shown(&objection::Outcome::Raised(" ValueError ".into())),
        "an exception ValueError"
    );
    for seed in [2, 3] {
        let message = question(
            "slugify(text: str) -> str",
            &files,
            Ecosystem::Pytest,
            &judged,
            seed,
        );
        let (first, second) = if seed % 2 == 0 {
            ("[1,\"a-b\"]", "\"a__b\"")
        } else {
            ("\"a__b\"", "[1,\"a-b\"]")
        };
        let one = format!("One implementation gives: {first}");
        let other = format!("The other gives: {second}");
        let lines: Vec<&str> = message.lines().collect();
        let at = lines
            .iter()
            .position(|line| line.starts_with("One implementation gives: "))
            .unwrap();
        assert_eq!(lines[at], one, "{message}");
        assert_eq!(lines[at + 1], other, "{message}");
        assert_eq!(
            lines[at].len() - "One implementation gives: ".len(),
            first.len()
        );
        assert_eq!(
            lines[at + 1].len() - "The other gives: ".len(),
            second.len()
        );
        assert!(
            message.ends_with("\nAnswer in one subrosa-answer block.\n"),
            "{message}"
        );
    }
}

/// Pass 9 (E5): a seat's call that went out and came back unread (a 502, a
/// body not read) is kept, lost, for the cap: it may have been billed.
#[test]
fn a_lost_call_of_the_seat_is_kept_for_the_cap() {
    for (status, body) in [
        ("502 Bad Gateway", "{}".to_string()),
        ("200 OK", "not json".to_string()),
    ] {
        let (port, seen) = fake_operator(status, "", body, 1);
        let seat = objection::CarpeSeat::new(Box::new(move || {
            Some((
                format!("http://127.0.0.1:{port}"),
                "cdm_test_only".to_string(),
            ))
        }));
        assert!(matches!(
            super::ObjectionSeat::contest(&seat, "the message"),
            Err(objection::SeatFailure::Unavailable(_))
        ));
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert_eq!(seen.lock().unwrap().len(), 1);
        let used = seat.used.lock().unwrap().clone();
        assert_eq!(used.len(), 1, "{status}");
        assert!(
            used[0].lost && used[0].billed_micro.is_none(),
            "{status}: {used:?}"
        );
    }
    // A refused model (a 400 the operator does not bill) is no lost call.
    let (port, _) = fake_operator(
        "400 Bad Request",
        "",
        "{\"code\": \"MODEL_ERROR\"}".into(),
        1,
    );
    let seat = objection::CarpeSeat::new(Box::new(move || {
        Some((
            format!("http://127.0.0.1:{port}"),
            "cdm_test_only".to_string(),
        ))
    }));
    assert!(super::ObjectionSeat::contest(&seat, "the message").is_err());
    assert!(seat.used.lock().unwrap().is_empty());
}
