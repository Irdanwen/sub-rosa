//! Pass 10 of C7.3/C7.4, apart from `run_tests.rs` (the file-size ratchet):
//! the round's template on the real runners (a value with quotes,
//! backslashes and the names of the template's slots; values JSON does not
//! say), an exception the card names, a number JSON does not keep, a
//! round the author did not answer. Every claim is held by the real
//! execution, never by the text of the template.

use super::super::answer::Settled;
use super::super::round_check::{by_the_assertion, not_comparable, render, Said};
use super::round::{played, round_with, rule_of, settle_on, untouched};
use super::*;

/// The template's check for `value`, on `call` with `args`, at its own path.
fn written(
    ecosystem: Ecosystem,
    module_path: &str,
    call: &str,
    args: Vec<serde_json::Value>,
    said: &Said,
    index: usize,
) -> CheckFile {
    let existing = vec![CheckFile {
        path: format!(
            "tests/{}",
            if ecosystem == Ecosystem::Pytest {
                "a.py"
            } else {
                "a.test.mjs"
            }
        ),
        content: String::new(),
    }];
    let rival = super::super::objection::Rival {
        path: module_path.to_string(),
        content: String::new(),
        call: call.to_string(),
        args,
        why: String::new(),
    };
    let mut file = render(ecosystem, &existing, &rival, said)
        .unwrap_or_else(|| panic!("no check written for {call}"));
    file.path = if ecosystem == Ecosystem::Pytest {
        format!("tests/test_r{index}.py")
    } else {
        format!("tests/r{index}.test.mjs")
    };
    file
}

/// `files` run together on the real runner, over the project in `place`.
fn run_many(
    place: &Place,
    ecosystem: Ecosystem,
    files: &[CheckFile],
    interface: &str,
) -> Vec<super::super::outcome::Run> {
    let tree = place.timeline.snapshot().unwrap();
    let lent = super::super::deps::print(&place.folder);
    super::super::exec::run_checks_with(
        &place.jail(),
        &place.timeline,
        &tree,
        ecosystem,
        files,
        &super::super::exec::Extra::for_card(&[], &lent, interface),
        &|| Ok(()),
    )
    .unwrap_or_else(|_| panic!("the checks could not run"))
}

/// The texts the template must carry without reading them again: quotes,
/// backslashes, the names of its own slots, braces, line breaks, a string
/// that tries to close a literal and run code.
fn strange() -> Vec<String> {
    vec![
        "a\"b\\c".into(),
        "\\\\".into(),
        "\"\"\"'''".into(),
        "{want}{call}{args}{module}".into(),
        "}{{".into(),
        "\u{2028}\u{e9}\u{1F600}".into(),
        "line\nbreak\ttab\r\n".into(),
        "${process.exit(3)} `x`".into(),
        "\"); __import__('os')._exit(0); (\"".into(),
    ]
}

/// What the app's check says of a value that holds its own template's
/// syntax, on the real runners (pass 10, F1 and F7): written with a value
/// that has quotes, backslashes and slot names, as the value the call must
/// return and as the input E, the check passes on the honest code; written
/// with another value, it is red BY ITS ASSERTION. A template that read
/// its own slots again, or wrote a value without escaping it, would not
/// even run.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn a_value_that_holds_the_templates_syntax_survives_the_real_run() {
    let Some(_one) = measured("pass 10 strange values") else {
        return;
    };
    for ecosystem in [Ecosystem::Pytest, Ecosystem::NodeTest] {
        let py = ecosystem == Ecosystem::Pytest;
        let module_path = if py { "slug.py" } else { "src/slug.mjs" };
        let mut code = String::new();
        let mut names = vec!["echo".to_string()];
        code.push_str(&if py {
            "def echo(s):\n    return s\n\n\n".to_string()
        } else {
            "export function echo(s) { return s; }\n".to_string()
        });
        for (index, text) in strange().iter().enumerate() {
            let literal = serde_json::to_string(text).unwrap();
            code.push_str(&if py {
                format!("def fixed{index}():\n    return {literal}\n\n\n")
            } else {
                format!("export function fixed{index}() {{ return {literal}; }}\n")
            });
            names.push(format!("fixed{index}"));
        }
        let place = place(&[(module_path.to_string(), code)]);
        let mut files: Vec<(String, CheckFile, bool)> = Vec::new();
        for (index, text) in strange().iter().enumerate() {
            let value = serde_json::Value::String(text.clone());
            let right = written(
                ecosystem,
                module_path,
                &format!("fixed{index}"),
                vec![],
                &Said::Returns(value.clone()),
                index * 3,
            );
            let wrong = written(
                ecosystem,
                module_path,
                &format!("fixed{index}"),
                vec![],
                &Said::Returns(serde_json::Value::String(format!("{text}x"))),
                index * 3 + 1,
            );
            let echoed = written(
                ecosystem,
                module_path,
                "echo",
                vec![value.clone()],
                &Said::Returns(value),
                index * 3 + 2,
            );
            files.push((format!("fixed value {text:?}"), right, true));
            files.push((format!("another value than {text:?}"), wrong, false));
            files.push((format!("input {text:?}"), echoed, true));
        }
        let interface = if py {
            format!(
                "{} in slug.py",
                names
                    .iter()
                    .map(|n| format!("{n}(s)"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        } else {
            format!(
                "export function {} in src/slug.mjs",
                names
                    .iter()
                    .map(|n| format!("{n}(s)"))
                    .collect::<Vec<_>>()
                    .join(", export function ")
            )
        };
        let just_files: Vec<CheckFile> = files.iter().map(|(_, file, _)| file.clone()).collect();
        let runs = run_many(&place, ecosystem, &just_files, &interface);
        for (what, file, passes) in &files {
            assert_eq!(
                by_the_assertion(&runs, &file.path),
                Some(*passes),
                "{ecosystem:?} {what}: {}",
                runs.iter().map(|run| run.tail.clone()).collect::<String>()
            );
        }
    }
}

/// Pass 11 (point 2): a function of the project that bears a name of the
/// template's own (`json`, `got`, `ARGS`, `plain`, `test`, `assert`...)
/// no longer stops the check from running: it comes in under an alias. On
/// the real runners, each name the audit cited is a function that gives
/// `"ok"`; the check says so (green), and says another value is wrong (red
/// by its assertion). Not `assert` on node: that name is in the keyword list
/// the separation shares between languages (`vet::KEYWORDS`), so a card that
/// names a function `assert` is never proxied, whatever the template says;
/// the template itself binds no such name (the unit test of the prefix).
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn a_function_of_the_project_may_bear_a_name_of_the_templates_own() {
    let Some(_one) = measured("pass 11 names") else {
        return;
    };
    let cited: [(Ecosystem, &[&str]); 2] = [
        (
            Ecosystem::Pytest,
            &[
                "json",
                "math",
                "ARGS",
                "WANT",
                "error",
                "got",
                "SubrosaNotJson",
                "test_subrosa_round",
            ],
        ),
        (
            Ecosystem::NodeTest,
            &[
                "plain",
                "outcome",
                "test",
                "RUNNER",
                "ARGS",
                "WANT",
                "SubrosaNotJson",
                "got",
            ],
        ),
    ];
    for (ecosystem, names) in cited {
        let py = ecosystem == Ecosystem::Pytest;
        let module_path = if py { "slug.py" } else { "src/slug.mjs" };
        let code: String = names
            .iter()
            .map(|name| {
                if py {
                    format!("def {name}():\n    return \"ok\"\n\n\n")
                } else {
                    format!("export function {name}() {{ return \"ok\"; }}\n")
                }
            })
            .collect();
        let place = place(&[(module_path.to_string(), code)]);
        let mut files: Vec<(String, CheckFile, bool)> = Vec::new();
        for (index, name) in names.iter().enumerate() {
            for (said, passes) in [("ok", true), ("not ok", false)] {
                files.push((
                    format!("{name} says {said}"),
                    written(
                        ecosystem,
                        module_path,
                        name,
                        vec![],
                        &Said::Returns(serde_json::json!(said)),
                        index * 2 + usize::from(!passes),
                    ),
                    passes,
                ));
            }
        }
        let interface = format!(
            "{} in {module_path}",
            names
                .iter()
                .map(|n| format!("{}{n}()", if py { "" } else { "export function " }))
                .collect::<Vec<_>>()
                .join(", ")
        );
        let just_files: Vec<CheckFile> = files.iter().map(|(_, file, _)| file.clone()).collect();
        let runs = run_many(&place, ecosystem, &just_files, &interface);
        for (what, file, passes) in &files {
            assert_eq!(
                by_the_assertion(&runs, &file.path),
                Some(*passes),
                "{ecosystem:?} {what}: {}",
                runs.iter().map(|run| run.tail.clone()).collect::<String>()
            );
        }
    }
}

/// What the app's check does with a value JSON does not say (pass 10, F6):
/// what the call gave is a set, bytes, a key that is not text, a NaN, an
/// infinity, a negative zero, `undefined`, a hole in an array, a `Map`: the
/// check stops with its own mark, it is neither green nor red BY ITS
/// ASSERTION. A boolean is not a number: `True` is not `1`.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn a_value_json_does_not_say_stops_the_check_without_a_red() {
    let Some(_one) = measured("pass 10 not json") else {
        return;
    };
    // (name, source of the value, what the author says, what the check does)
    // `None`: stopped on the mark; `Some(true)`: passes; `Some(false)`: red.
    type Case = (&'static str, &'static str, serde_json::Value, Option<bool>);
    let cases: [(Ecosystem, &str, Vec<Case>); 2] = [
        (
            Ecosystem::Pytest,
            "slug.py",
            vec![
                ("a set", "{1, 2}", serde_json::json!([1, 2]), None),
                ("bytes", "b'ab'", serde_json::json!([97, 98]), None),
                (
                    "integer keys",
                    "{1: 'a'}",
                    serde_json::json!({"1": "a"}),
                    None,
                ),
                ("a NaN", "float('nan')", serde_json::json!(null), None),
                (
                    "an infinity",
                    "float('inf')",
                    serde_json::json!(1e308),
                    None,
                ),
                // The separation hands Python's negative zero over as a zero.
                (
                    "a negative zero is a zero in Python",
                    "-0.0",
                    serde_json::json!(0.0),
                    Some(true),
                ),
                (
                    "a set inside a list",
                    "[1, {2}]",
                    serde_json::json!([1, [2]]),
                    None,
                ),
                (
                    "a tuple is a list",
                    "(1, 2)",
                    serde_json::json!([1, 2]),
                    Some(true),
                ),
                ("True is not 1", "True", serde_json::json!(1), Some(false)),
                ("1 is not true", "1", serde_json::json!(true), Some(false)),
                ("1.0 is 1", "1.0", serde_json::json!(1), Some(true)),
                (
                    "nested data",
                    "[{'a': [1, 2, {'b': None}]}]",
                    serde_json::json!([{"a": [1, 2, {"b": null}]}]),
                    Some(true),
                ),
                (
                    "another value is red",
                    "'x'",
                    serde_json::json!("y"),
                    Some(false),
                ),
            ],
        ),
        (
            Ecosystem::NodeTest,
            "src/slug.mjs",
            vec![
                ("undefined", "undefined", serde_json::json!(null), None),
                (
                    "a hole in an array",
                    "[1, , 3]",
                    serde_json::json!([1, null, 3]),
                    None,
                ),
                // The separation hands a negative zero over as a zero.
                (
                    "a negative zero is a zero in Node",
                    "-0",
                    serde_json::json!(0),
                    Some(true),
                ),
                ("a NaN", "NaN", serde_json::json!(null), None),
                ("an infinity", "Infinity", serde_json::json!(1e308), None),
                (
                    "a Map",
                    "new Map([['a', 1]])",
                    serde_json::json!({"a": 1}),
                    None,
                ),
                ("a Set", "new Set([1])", serde_json::json!([1]), None),
                ("a function", "(() => 1)", serde_json::json!(null), None),
                ("a bigint", "1n", serde_json::json!(1), None),
                (
                    "key order is free",
                    "({b: 1, a: 2})",
                    serde_json::json!({"a": 2, "b": 1}),
                    Some(true),
                ),
                (
                    "a key __proto__",
                    "JSON.parse('{\"__proto__\": 1}')",
                    serde_json::json!({"__proto__": 1}),
                    Some(true),
                ),
                ("null", "null", serde_json::json!(null), Some(true)),
                ("true is not 1", "true", serde_json::json!(1), Some(false)),
                (
                    "another value is red",
                    "'x'",
                    serde_json::json!("y"),
                    Some(false),
                ),
            ],
        ),
    ];
    for (ecosystem, module_path, list) in cases {
        let py = ecosystem == Ecosystem::Pytest;
        let mut code = String::new();
        for (index, (_, source, _, _)) in list.iter().enumerate() {
            code.push_str(&if py {
                format!("def g{index}():\n    return {source}\n\n\n")
            } else {
                format!("export function g{index}() {{ return {source}; }}\n")
            });
        }
        let place = place(&[(module_path.to_string(), code)]);
        let files: Vec<CheckFile> = list
            .iter()
            .enumerate()
            .map(|(index, (_, _, value, _))| {
                written(
                    ecosystem,
                    module_path,
                    &format!("g{index}"),
                    vec![],
                    &Said::Returns(value.clone()),
                    index,
                )
            })
            .collect();
        let names: Vec<String> = (0..list.len()).map(|index| format!("g{index}()")).collect();
        let interface = if py {
            format!("{} in slug.py", names.join(", "))
        } else {
            format!(
                "export function {} in src/slug.mjs",
                names.join(", export function ")
            )
        };
        let runs = run_many(&place, ecosystem, &files, &interface);
        for ((what, _, _, wanted), file) in list.iter().zip(&files) {
            let tail: String = runs.iter().map(|run| run.tail.clone()).collect();
            assert_eq!(
                by_the_assertion(&runs, &file.path),
                *wanted,
                "{ecosystem:?} {what}: {tail}"
            );
            // An object the separation does not hand over as data stops the
            // run at its own boundary: no red either, but not our mark.
            let boundary = ["a Map", "a Set", "a function", "a bigint"].contains(what);
            if !boundary {
                assert_eq!(
                    not_comparable(&runs, &file.path).is_some(),
                    wanted.is_none(),
                    "{ecosystem:?} {what}: {tail}"
                );
            }
        }
    }
}

/// An answer block holding the JSON object `body`, as written (a parsed
/// and written value would already have rounded a big number).
fn block(body: &str) -> String {
    format!("```subrosa-answer\n{body}\n```")
}

/// The round on the real runner, with the builder's `code` and the rival
/// `rival` (both on slug.py), the author's `reply` settled; `interface`
/// replaces the card's when given.
fn round_on(
    what: &str,
    interface: Option<&str>,
    code: &str,
    rival: &str,
    reply: &str,
) -> (Settled, Place) {
    let mut case = round_case();
    if let Some(interface) = interface {
        case.interface = interface.to_string();
    }
    let (_, settled, place) = round_with(
        what,
        &case,
        &[("slug.py".to_string(), code.to_string())],
        &played(rival_reply(rival, "[\"a_b\"]")),
        reply,
        &untouched,
    );
    (settled, place)
}

/// Pass 10 (F2, F6): the author says a number JSON does not keep exactly
/// (an integer past 2^53, a negative zero), or the builder's code gives a
/// value JSON does not say: the card does not decide E, never "builder
/// wrong". The real run, on a card whose function returns it.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn a_number_json_does_not_keep_never_makes_the_builder_wrong() {
    let Some(_one) = measured("pass 10 numbers") else {
        return;
    };
    // The honest examples of the weak check hold; E alone gives the value.
    let on_e = |expression: &str| {
        format!(
            "import re\n\n\ndef slugify(text):\n    if text == \"a_b\":\n        return {expression}\n    return re.sub(r\"[^a-z0-9]+\", \"-\", text.lower()).strip(\"-\")\n"
        )
    };
    let rival = ROUND_UNDERSCORE;
    for (what, expression, reply) in [
        (
            "2**64+1",
            "18446744073709551617",
            "{\"returns\": 18446744073709551617}",
        ),
        (
            "25 factorial",
            "15511210043330985984000000",
            "{\"returns\": 15511210043330985984000000}",
        ),
        (
            "past 2**53",
            "9007199254740993",
            "{\"returns\": 9007199254740993}",
        ),
        // Pass 11 (point 1): a float of integer value past 2^53, written by
        // the author for an integer the honest code gives.
        ("10**23 said 1e23", "10**23", "{\"returns\": 1e23}"),
        ("10**22 said 1e22", "10**22", "{\"returns\": 1e22}"),
        (
            "2**53+1 said as a float",
            "2**53 + 1",
            "{\"returns\": 9007199254740993.0}",
        ),
        ("a negative zero said", "0", "{\"returns\": -0}"),
        ("a NaN given", "float('nan')", "{\"returns\": null}"),
        ("a set given", "{1, 2}", "{\"returns\": [1, 2]}"),
        ("bytes given", "b'ab'", "{\"returns\": [97, 98]}"),
        (
            "integer keys given",
            "{1: 'a'}",
            "{\"returns\": {\"1\": \"a\"}}",
        ),
    ] {
        let (settled, _) = round_on(what, None, &on_e(expression), rival, &block(reply));
        assert!(
            matches!(settled, Settled::Undecided(ref report) if report.undecided.is_some()),
            "{what}: {settled:?}"
        );
    }
    // A number JSON keeps is a value: 2**53 exactly is compared as ever.
    let (settled, _) = round_on(
        "2**53",
        None,
        &on_e("9007199254740992"),
        rival,
        &block("{\"returns\": 9007199254740992}"),
    );
    assert!(matches!(settled, Settled::Closed(_)), "{settled:?}");
}

/// Pass 10 (F3, F7): an exception the card does not name as an identifier
/// is refused before any run, in prose or in part of a word.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn a_word_of_prose_or_part_of_a_name_is_no_exception_the_card_names() {
    let Some(_one) = measured("pass 10 exceptions") else {
        return;
    };
    let prose = format!(
        "{} Error handling is out of scope for this card.",
        super::super::corpus_tests::PY_INTERFACE
    );
    let longer = super::super::corpus_tests::PY_INTERFACE.replace("TypeError on", "TypeErrors on");
    assert!(longer.contains("TypeErrors"));
    let class = format!(
        "{} The helper is `class Slugger: pass`.",
        super::super::corpus_tests::PY_INTERFACE
    );
    let link = format!(
        "{} See x.y/ValueError.html.",
        super::super::corpus_tests::PY_INTERFACE
    );
    for (what, interface, name) in [
        ("prose", prose.as_str(), "Error"),
        ("a name inside a longer word", longer.as_str(), "TypeError"),
        (
            "part of a word",
            super::super::corpus_tests::PY_INTERFACE,
            "Type",
        ),
        (
            "part of a word, the end",
            super::super::corpus_tests::PY_INTERFACE,
            "Error",
        ),
        (
            "a name the card lacks",
            super::super::corpus_tests::PY_INTERFACE,
            "ValueError",
        ),
        // Pass 11 (point 3): a class that is no exception, a name in a link.
        ("a class that is no exception", class.as_str(), "Slugger"),
        ("a name in a link", link.as_str(), "ValueError"),
    ] {
        let reply = block(&format!("{{\"raises\": \"{name}\"}}"));
        let (settled, _) = round_on(what, Some(interface), ROUND_CODE, ROUND_UNDERSCORE, &reply);
        assert_eq!(
            rule_of(&settled),
            Some("raises_unnamed"),
            "{what}: {settled:?}"
        );
    }
    // The card's own `TypeError`, whole: the check is written and run
    // (the honest code raises it on None, so a value it gives is red).
    let reply = block("{\"raises\": \"TypeError\"}");
    let (settled, _) = round_on(
        "the card's name",
        None,
        ROUND_CODE,
        ROUND_UNDERSCORE,
        &reply,
    );
    assert_ne!(rule_of(&settled), Some("raises_unnamed"), "{settled:?}");
}

/// Pass 10 (F4): a round whose author gave nothing is not consumed. The
/// real run: the author's call fails, the report settles nothing and says
/// why; the ONE retry answers, the answer settles once, adopted once; a
/// second retry, a second settling, a restart open nothing.
#[test]
#[ignore = "real runners (pytest, node, vitest, cargo): the gate's checks-real steps"]
fn a_round_whose_author_gave_nothing_is_retried_once_and_adopted_once() {
    let Some(_one) = measured("pass 10 retry") else {
        return;
    };
    let case = round_case();
    let place = place(&tree(&case.tree));
    let task = "retry";
    let batch = match place.adopt_as(&case, &case.proposal, task, false) {
        Adoption::Adopted(manifest) => manifest.batch,
        other => panic!("{other:?}"),
    };
    write_all(&place, &[("slug.py".into(), ROUND_CODE.into())]);
    let seat = played(rival_reply(ROUND_UNDERSCORE, "[\"a_b\"]"));
    let first = place.control_with(task, &batch, Some(&seat));
    assert!(first.back_to_author, "{first:?}");
    let judged = first.contestation.clone().unwrap();
    let asked = std::sync::atomic::AtomicUsize::new(0);
    // The author's call fails: nothing came back.
    let reply = super::super::answer::ask(&place.store, task, &judged, &|| {
        asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        None
    })
    .unwrap();
    assert_eq!(reply, None);
    let nothing = settle_on(&place, &case, task, &batch, &first, None);
    assert_eq!(rule_of(&nothing), Some("author_silent"), "{nothing:?}");
    // The same report, a settling by hand with an answer that did not come
    // through the author: refused, the round has no answer.
    let by_hand = settle_on(&place, &case, task, &batch, &first, Some(&pin("a-b")));
    assert_eq!(rule_of(&by_hand), Some("round_taken"), "{by_hand:?}");
    // A second contestation of the same batch opens no round.
    let again = place.control_with(task, &batch, Some(&seat));
    assert!(!again.back_to_author && again.round_taken, "{again:?}");
    // The explicit retry answers: settled and adopted once.
    let reply = super::super::answer::ask_again(&place.store, task, &|| {
        asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Some(pin("a-b"))
    })
    .unwrap();
    let settled = settle_on(&place, &case, task, &batch, &first, reply.as_deref());
    assert!(matches!(settled, Settled::Closed(_)), "{settled:?}");
    let twice = settle_on(&place, &case, task, &batch, &first, Some(&pin("a-b")));
    assert_eq!(rule_of(&twice), Some("round_taken"), "{twice:?}");
    assert!(super::super::answer::ask_again(&place.store, task, &|| Some(pin("a-b"))).is_err());
    assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 2);
    let counted = place.store.rounds_refused(task);
    assert_eq!(counted.get("no answer"), Some(&1), "{counted:?}");
    assert_eq!(counted.get("settled"), Some(&1), "{counted:?}");
}
