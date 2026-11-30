//! Pass 10 of C7.3/C7.4, apart from `answer_tests.rs` (the file-size
//! ratchet): the finishing of the round. The template filled in one pass
//! (F1), a number JSON does not keep (F2, F6), an exception named by the
//! card (F3), a round consumed only by an answer (F4), the seat's usage at
//! the cap (F5).

use super::answer::{ask, ask_again};
use super::answer_tests::{dirs, fake_operator, proved};
use super::round_check::{named_by_card, read_said, render, Said};
use super::{objection, CheckFile, Ecosystem};

fn existing() -> Vec<CheckFile> {
    vec![CheckFile {
        path: "tests/test_weak.py".into(),
        content: String::new(),
    }]
}

fn rival_on(path: &str, call: &str, args: serde_json::Value) -> objection::Rival {
    objection::Rival {
        path: path.into(),
        content: "RIVAL".into(),
        call: call.into(),
        args: args.as_array().unwrap().clone(),
        why: String::new(),
    }
}

/// F1: the template is filled in ONE pass. A value, or an input E, that
/// holds the name of a slot (`{want}`, `{call}`, `{args}`, `{module}`)
/// stays text: the line that carries it is exactly the literal of the
/// original value, in both runners.
#[test]
fn a_value_that_names_a_slot_stays_text() {
    let literal =
        |value: &serde_json::Value| super::separation::literal(&super::separation::literal(value));
    for slot in ["{want}", "{call}", "{args}", "{module}", "{want}{want}"] {
        let text = format!("x {slot} y");
        let args = serde_json::json!([text, {"k": slot}]);
        let value = serde_json::json!([slot, text]);
        let wanted_want = literal(&serde_json::json!({ "returns": value }));
        let wanted_args = literal(&args);
        for (ecosystem, path, line_args, line_want, end) in [
            (
                Ecosystem::Pytest,
                "src/slug.py",
                "_SR_ARGS = _sr_json.loads(",
                "_SR_WANT = _sr_json.loads(",
                ")",
            ),
            (
                Ecosystem::NodeTest,
                "src/slug.mjs",
                "const SR_ARGS = JSON.parse(",
                "const SR_WANT = JSON.parse(",
                ");",
            ),
        ] {
            let file = render(
                ecosystem,
                &existing(),
                &rival_on(path, "slugify", args.clone()),
                &Said::Returns(value.clone()),
            )
            .unwrap();
            assert!(
                file.content
                    .lines()
                    .any(|line| line == format!("{line_args}{wanted_args}{end}")),
                "{slot} {ecosystem:?}: the input was read again\n{}",
                file.content
            );
            assert!(
                file.content
                    .lines()
                    .any(|line| line == format!("{line_want}{wanted_want}{end}")),
                "{slot} {ecosystem:?}: the value was read again\n{}",
                file.content
            );
        }
    }
}

fn said(body: &str) -> Result<Said, String> {
    read_said(&format!("```subrosa-answer\n{body}\n```"))
}

/// F2 and F6: a number JSON does not keep exactly decides nothing: an
/// integer past 2^53, a negative zero, wherever it stands in the value, is
/// "the card does not decide", never a value the check would compare.
#[test]
fn a_number_json_does_not_keep_exactly_decides_nothing() {
    for number in [
        "15511210043330985984000000",
        "18446744073709551617",
        "18446744073709551616",
        "9007199254740993",
        "-9007199254740993",
        "123456789012345678901234567890",
        "-0",
        "-0.0",
        "[1, [9007199254740993]]",
        "{\"k\": [0, -0]}",
    ] {
        let got = said(&format!("{{\"returns\": {number}}}"));
        assert!(
            matches!(&got, Ok(Said::Undecided(why)) if why.contains("does not keep")),
            "{number}: {got:?}"
        );
    }
    // What JSON keeps is a value.
    for (number, value) in [
        (
            "9007199254740992",
            serde_json::json!(9_007_199_254_740_992_u64),
        ),
        (
            "-9007199254740992",
            serde_json::json!(-9_007_199_254_740_992_i64),
        ),
        ("1e15", serde_json::json!(1e15)),
        (
            "0.30000000000000004",
            serde_json::json!(0.300_000_000_000_000_04),
        ),
        ("0", serde_json::json!(0)),
        ("0.0", serde_json::json!(0.0)),
        ("-1", serde_json::json!(-1)),
        (
            "\"123456789012345678901234567890\"",
            serde_json::json!("123456789012345678901234567890"),
        ),
        ("{\"-0\": \"-0\"}", serde_json::json!({"-0": "-0"})),
        (
            "[1, 2.5, \"a\\\"9007199254740993\"]",
            serde_json::json!([1, 2.5, "a\"9007199254740993"]),
        ),
    ] {
        let got = said(&format!("{{\"returns\": {number}}}"));
        assert_eq!(got, Ok(Said::Returns(value)), "{number}");
    }
}

/// F3: an exception is named by the card as an identifier of the language,
/// never by a word of prose.
#[test]
fn an_exception_is_named_by_the_card_as_an_identifier_not_as_prose() {
    for (card, name, wanted) in [
        // The audit's card: prose, no exception.
        (
            "Error handling is out of scope for this card.",
            "Error",
            false,
        ),
        (
            "Exception safety is the caller's concern.",
            "Exception",
            false,
        ),
        // A bare general name, raised or written as code.
        ("slugify raises Error on None.", "Error", true),
        ("Throws an Error when the text is empty.", "Error", true),
        ("An empty text gives `Error`.", "Error", true),
        ("It raises an Exception for None.", "Exception", true),
        (
            "Nothing is raised. Error handling is out of scope.",
            "Error",
            false,
        ),
        // A specific name, whole, anywhere in the card (the limit).
        ("slugify gives TypeError on None.", "TypeError", true),
        (
            "The caller may see a ValueError of its own.",
            "ValueError",
            true,
        ),
        ("raises `SlugError`.", "SlugError", true),
        (
            "Stops with StopIteration when exhausted.",
            "StopIteration",
            true,
        ),
        // Not whole words.
        ("TypeErrors are fine.", "TypeError", false),
        ("éTypeError", "TypeError", false),
        ("a non-TypeError result", "TypeError", false),
        ("slugify gives TypeError on None.", "Type", false),
        ("slugify gives TypeError on None.", "Error", false),
        ("slugify gives TypeError on None.", "ValueError", false),
        ("slugify gives TypeError on None.", "typeerror", false),
        // A class the card's own code declares.
        ("class NotFound(Exception): pass", "NotFound", true),
        ("class NotFound extends Error {}", "NotFound", true),
        ("NotFound handling lives elsewhere.", "NotFound", false),
        // A name of no exception's form, though the card writes it.
        ("slugify gives Oops on None.", "Oops", false),
        ("", "TypeError", false),
        ("TypeError", "", false),
    ] {
        assert_eq!(named_by_card(card, name), wanted, "{name} in {card:?}");
    }
}

/// F4: a round is consumed only by an answer. An author that gave nothing
/// leaves it tried without an answer: counted, never settled, open to ONE
/// retry, never a loop; an answer, at either try, settles once.
#[test]
fn a_round_is_consumed_only_by_an_answer_and_retried_once() {
    let (_dir, data, folder) = dirs();
    let store = super::store::Store::open(&data, &folder).unwrap();
    let judged = proved("slugify(\"a_b\")", "\"a-b\"", "\"a_b\"");
    let silent = || None;
    let answers = || Some("the reply".to_string());
    // The first call gave nothing: tried, without an answer.
    assert_eq!(ask(&store, "t1", &judged, &silent), Ok(None));
    assert!(store.round_opened("t1") && store.round_silent("t1"));
    assert!(
        store.settle_round("t1").is_err(),
        "a round without an answer cannot be settled"
    );
    // Without a try, nothing to retry; a round is not asked again by `ask`.
    assert!(ask_again(&store, "never", &answers).is_err());
    assert!(matches!(
        ask(&store, "t1", &judged, &answers),
        Err(ref reason) if reason.rule == "round_taken"
    ));
    // The explicit retry answers: the round settles, once.
    assert_eq!(
        ask_again(&store, "t1", &answers),
        Ok(Some("the reply".into()))
    );
    assert!(!store.round_silent("t1"));
    assert!(store.settle_round("t1").is_ok());
    assert!(store.settle_round("t1").is_err(), "settled twice");
    // Never a second retry.
    assert!(matches!(
        ask_again(&store, "t1", &answers),
        Err(ref reason) if reason.rule == "retry_taken"
    ));
    let counted = store.rounds_refused("t1");
    assert_eq!(counted.get("no answer"), Some(&1), "{counted:?}");
    assert!(
        counted.get("retry refused").copied().unwrap_or(0) >= 1,
        "{counted:?}"
    );
    // Two silences: one retry, then nothing.
    assert_eq!(ask(&store, "t2", &judged, &silent), Ok(None));
    assert_eq!(ask_again(&store, "t2", &silent), Ok(None));
    let loop_again = ask_again(&store, "t2", &answers);
    assert!(
        matches!(loop_again, Err(ref reason) if reason.rule == "retry_taken"),
        "{loop_again:?}"
    );
    let counted = store.rounds_refused("t2");
    assert_eq!(counted.get("no answer"), Some(&1), "{counted:?}");
    assert_eq!(counted.get("no answer again"), Some(&1), "{counted:?}");
    // An answered round is never retried.
    assert_eq!(
        ask(&store, "t3", &judged, &answers),
        Ok(Some("the reply".into()))
    );
    assert!(ask_again(&store, "t3", &answers).is_err());
    // A restart keeps it all.
    let restarted = super::store::Store::open(&data, &folder).unwrap();
    assert!(restarted.round_opened("t2") && restarted.round_silent("t2"));
    assert!(ask_again(&restarted, "t2", &answers).is_err());
}

/// F5: the seat keeps what the cap needs of an incomplete reply: a 429 is a
/// lost call (it may have been billed), a usage with a count missing is
/// partial, and the sizes of the request and of the reply are kept.
#[test]
fn the_seat_keeps_what_the_cap_needs_of_an_incomplete_reply() {
    let rival = "```subrosa-module\ndef slugify(text):\n    return text\n```\n```subrosa-rival\n{\"path\": \"slug.py\", \"call\": \"slugify\", \"args\": [\"a_b\"]}\n```";
    let seat_on = |port: u16| {
        objection::CarpeSeat::new(Box::new(move || {
            Some((
                format!("http://127.0.0.1:{port}"),
                "cdm_test_only".to_string(),
            ))
        }))
    };
    // A 429: lost, with the request's size.
    let (port, _) = fake_operator(
        "429 Too Many Requests",
        "",
        "{\"error\": \"slow down\"}".into(),
        1,
    );
    let seat = seat_on(port);
    assert!(super::ObjectionSeat::contest(&seat, "the message").is_err());
    std::thread::sleep(std::time::Duration::from_millis(100));
    let used = seat.used.lock().unwrap().clone();
    assert_eq!(used.len(), 1, "a 429 is kept for the cap");
    assert!(used[0].lost && used[0].asked_chars > 0, "{used:?}");
    // A usage with the completion missing: partial. A whole one: not.
    for (usage, partial) in [
        (serde_json::json!({"prompt_tokens": 4000}), true),
        (serde_json::json!({"completion_tokens": 900}), true),
        (serde_json::json!({}), true),
        (
            serde_json::json!({"prompt_tokens": 1500, "completion_tokens": 900}),
            false,
        ),
    ] {
        let body = serde_json::json!({
            "choices": [{"finish_reason": "stop", "message": {"content": rival}}],
            "usage": usage,
        });
        let (port, _) = fake_operator("200 OK", "", body.to_string(), 1);
        let seat = seat_on(port);
        super::ObjectionSeat::contest(&seat, "the message").unwrap();
        let used = seat.used.lock().unwrap().clone();
        assert_eq!(used[0].partial, partial, "{usage}");
        assert_eq!(used[0].answered_chars, rival.len() as u64);
        assert!(used[0].asked_chars > "the message".len() as u64);
    }
}

/// F6, step 0: the stub of a module that does not exist yet may give a
/// value JSON does not say (`undefined`): the app's round check then stops
/// on its own mark, and that is a check that fails before the code, as step
/// 0 wants. Only the round check the app wrote, only the mark.
#[test]
fn the_stub_of_a_new_module_may_stop_the_round_check_on_its_mark() {
    use super::outcome::{red_at_step_zero_sparing, Run, TestResult, TestStatus};
    let path = "tests/subrosa_round.test.mjs";
    let run = |status: TestStatus, detail: &str| Run {
        files: vec![path.into()],
        exit: Some(1),
        tests: Some(vec![TestResult {
            file: path.into(),
            name: "subrosa round".into(),
            status,
            detail: detail.into(),
        }]),
        ..Run::default()
    };
    let files = [path.to_string()];
    let step_zero = |run: Run, spared: Option<&str>| {
        red_at_step_zero_sparing(Ecosystem::NodeTest, &[run], &files, spared)
    };
    let mark = "SubrosaNotJson: a value JSON does not say: undefined";
    assert!(step_zero(run(TestStatus::Failed, mark), Some(path)).is_ok());
    // Any other failure that is not the assertion's is refused...
    assert!(step_zero(run(TestStatus::Failed, "TypeError: x"), Some(path)).is_err());
    assert!(step_zero(run(TestStatus::Errored, mark), Some(path)).is_err());
    // ...and so is the mark in a check the app did not write.
    assert!(step_zero(run(TestStatus::Failed, mark), None).is_err());
    assert!(step_zero(run(TestStatus::Failed, mark), Some("tests/other.test.mjs")).is_err());
}

/// Point 1 (pass 11): a float of integer value from 2^53 up is no value the
/// check compares. The author who writes `1e23` for the integer `10**23`
/// an honest code gives would make the builder wrong on honest code: the
/// float is `9.999999999999999e22`, not that integer. "The card does not
/// decide", wherever the float stands in the value.
#[test]
fn a_float_of_integer_value_past_2_53_decides_nothing() {
    for number in [
        "1e23",
        "-1e23",
        "1E23",
        "1e22",
        "1.0e22",
        "1.5e300",
        "9007199254740992.0",
        "9007199254740993.0",
        "-9007199254740993.0",
        "100000000000000000000000.0",
        "[1, {\"k\": [1e23]}]",
    ] {
        let got = said(&format!("{{\"returns\": {number}}}"));
        assert!(
            matches!(&got, Ok(Said::Undecided(why)) if why.contains("does not keep")),
            "{number}: {got:?}"
        );
    }
    // What stays a float: a float below 2^53, whole or not.
    for (number, value) in [
        ("1e15", serde_json::json!(1e15)),
        ("1e-7", serde_json::json!(1e-7)),
        ("1.5e3", serde_json::json!(1500.0)),
        ("123456789.5", serde_json::json!(123_456_789.5)),
    ] {
        let got = said(&format!("{{\"returns\": {number}}}"));
        assert_eq!(got, Ok(Said::Returns(value)), "{number}");
    }
}

/// Point 2 (pass 11): the template's own names live where no function of
/// the project can take them. The project's function comes in under an
/// alias (`_sr_call`, `sr_call`), its name stands once, in the import; every
/// name the template binds at the top of the file carries the reserved
/// prefix, bar the two the runners and the app read by name. Checked on the
/// rendered files, for every name the audit cited and for a sentinel.
#[test]
fn the_templates_own_names_carry_a_reserved_prefix() {
    let binder = regex::Regex::new(
        r"(?m)^(?:(?:async\s+)?def|class|function|const|let|var)\s+([A-Za-z_$][\w$]*)|^([A-Za-z_][\w]*)\s*=|^import\s+(?:\{[^}]*\bas\s+([\w$]+)[^}]*\}|(?:[\w.]+\s+as\s+)?([\w$]+))|^from\s+\S+\s+import\s+[\w$]+\s+as\s+([\w$]+)",
    )
    .unwrap();
    let reserved = |name: &str| {
        ["_sr_", "_SR_", "sr_", "SR_"]
            .iter()
            .any(|prefix| name.starts_with(prefix))
            || name == "SubrosaNotJson"
            || name == "test_subrosa_round"
    };
    let cited = [
        "plain",
        "test",
        "assert",
        "json",
        "math",
        "ARGS",
        "WANT",
        "got",
        "error",
        "outcome",
        "RUNNER",
        "SubrosaNotJson",
        "test_subrosa_round",
        "want",
        "call",
        "module",
        "args",
        "same",
        "names",
        "value",
        "item",
        "key",
        "kind",
        "proto",
        "items",
        "index",
    ];
    for (ecosystem, path) in [
        (Ecosystem::Pytest, "src/slug.py"),
        (Ecosystem::NodeTest, "src/slug.mjs"),
    ] {
        for call in cited.iter().copied().chain(["zzcallzz"]) {
            let file = render(
                ecosystem,
                &existing(),
                &rival_on(path, call, serde_json::json!(["a"])),
                &Said::Returns(serde_json::json!("a")),
            )
            .unwrap();
            let braced = regex::Regex::new(r"(?m)^import\s*\{([^}]*)\}").unwrap();
            let mut bound: Vec<String> = binder
                .captures_iter(&file.content)
                .map(|found| {
                    found
                        .iter()
                        .skip(1)
                        .flatten()
                        .next()
                        .map_or(String::new(), |name| name.as_str().to_string())
                })
                .collect();
            // Every name of a braced import, as it is bound (`a as b` binds b).
            for found in braced.captures_iter(&file.content) {
                for item in found[1].split(',') {
                    bound.push(item.rsplit(" as ").next().unwrap_or("").trim().to_string());
                }
            }
            for name in &bound {
                assert!(
                    reserved(name),
                    "{ecosystem:?} {call}: the template binds `{name}`\n{}",
                    file.content
                );
            }
        }
        // The sentinel stands once: where the project's name is imported.
        let file = render(
            ecosystem,
            &existing(),
            &rival_on(path, "zzcallzz", serde_json::json!(["a"])),
            &Said::Returns(serde_json::json!("a")),
        )
        .unwrap();
        assert_eq!(
            file.content.matches("zzcallzz").count(),
            1,
            "{}",
            file.content
        );
    }
}

/// Point 3 (pass 11): a name written in an address, and a class that
/// derives from no exception, are no exception the card names.
#[test]
fn a_link_or_a_class_that_is_no_exception_names_no_exception() {
    for (card, name, wanted) in [
        // A name in an address.
        (
            "see https://docs.python.org/3/library/exceptions.html#ValueError",
            "ValueError",
            false,
        ),
        ("see x.y/ValueError.html for it", "ValueError", false),
        ("docs.python.org/ValueError", "ValueError", false),
        ("(www.example.com/a/TypeError)", "TypeError", false),
        // The same name, written as a name, beside an address.
        (
            "see https://x.y/a, raises ValueError on None",
            "ValueError",
            true,
        ),
        (
            "raises ValueError, see x.y/ValueError.html",
            "ValueError",
            true,
        ),
        ("TypeError/ValueError on None", "ValueError", true),
        ("TypeError/ValueError on None", "TypeError", true),
        // A class the card declares: an exception only if it derives from one.
        ("class Slugger: pass", "Slugger", false),
        ("class Slugger(object): pass", "Slugger", false),
        ("class Slugger { }", "Slugger", false),
        ("class Slugger extends Base {}", "Slugger", false),
        ("class NotFound(Exception): pass", "NotFound", true),
        ("class NotFound(Mixin, ValueError): pass", "NotFound", true),
        ("class NotFound(errors.SlugError): pass", "NotFound", true),
        ("class NotFound extends Error {}", "NotFound", true),
        (
            "class NotFound extends errors.SlugError {}",
            "NotFound",
            true,
        ),
        // A class that is no exception, with an exception's name.
        ("class SlugError: pass", "SlugError", true),
    ] {
        assert_eq!(named_by_card(card, name), wanted, "{name} in {card:?}");
    }
}

/// Point 5 (pass 11): the step-zero sparing of the mark is for the round's
/// check alone. Another file of the same run, with a test red on its
/// assertion AND a test that stopped on the mark, is not spared: only the
/// file named by the round is. Two files, in one run.
#[test]
fn the_mark_is_spared_to_the_round_check_and_to_no_other_file_of_the_run() {
    use super::outcome::{red_at_step_zero_sparing, Run, TestResult, TestStatus};
    let round = "tests/subrosa_round.test.mjs";
    let other = "tests/other.test.mjs";
    let mark = "SubrosaNotJson: a value JSON does not say: undefined";
    let test = |file: &str, status: TestStatus, detail: &str, name: &str| TestResult {
        file: file.into(),
        name: name.into(),
        status,
        detail: detail.into(),
    };
    let files = [other.to_string(), round.to_string()];
    let run = |tests: Vec<TestResult>| Run {
        files: files.to_vec(),
        exit: Some(1),
        tests: Some(tests),
        ..Run::default()
    };
    // The round's check on its mark, the other file red on its assertion:
    // the step holds.
    let fine = run(vec![
        test(other, TestStatus::Assertion, "", "red"),
        test(round, TestStatus::Failed, mark, "subrosa round"),
    ]);
    assert!(red_at_step_zero_sparing(Ecosystem::NodeTest, &[fine], &files, Some(round)).is_ok());
    // The other file has a test red on its assertion (so it passes the rule
    // of a red file) and another that stopped with the same mark: refused.
    let borrowed = run(vec![
        test(other, TestStatus::Assertion, "", "red"),
        test(other, TestStatus::Failed, mark, "stopped"),
        test(round, TestStatus::Failed, mark, "subrosa round"),
    ]);
    assert!(
        red_at_step_zero_sparing(Ecosystem::NodeTest, &[borrowed], &files, Some(round)).is_err()
    );
}
