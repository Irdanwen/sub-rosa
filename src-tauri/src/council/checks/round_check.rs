//! The check of a round, written by the app (lot C7.3/C7.4, pass 9, the
//! pilot's decision): the check author answers with a VALUE, never code.
//!
//! Pass 8's audit (E1, E2) found the root of two faults in one freedom: at
//! the round, the author wrote free code, which could be red on the
//! builder's code for another reason than the contested input E (a module
//! it imported and the project lacks, a `TypeError` of its own, an
//! expectation on another input, a precondition read too far). That
//! freedom is gone. The author says, in a strict block ([`read_said`]),
//! one of three things: what the card's function must return on E
//! (`{"returns": <JSON>}`), the exception it must raise
//! (`{"raises": "<Name>"}`, only a name the card's own text writes,
//! [`named_by_card`]), or that the card does not decide E. The app writes
//! the check from a fixed template per runner ([`render`]): one call on E,
//! the input the seat wrote, then one assertion of equality on what the
//! call gave (a value, or the name of an exception the project raised).
//!
//! A catch needs a red BY THAT ASSERTION on the builder's code
//! ([`by_the_assertion`]). Anything else (an import that fails, an error
//! of the runner outside the call, a run past its time, a write the jail
//! refuses, a skip, a reach past the separation) did not run the
//! assertion: "not run", and the answer is refused.
//!
//! The template is the app's, not the author's: the static gate, which
//! guards against an author's tricks with the runner, does not read it.
//! Only this file, as [`render`] wrote it byte for byte, is spared
//! (`adopt::adopt_round`); the batch's other files are read as ever.

use super::objection::Rival;
use super::outcome::{Run, TestStatus};
use super::{CheckFile, Ecosystem};

/// The author's block at the round.
pub const ANSWER_FENCE: &str = "subrosa-answer";

/// What the author said for E.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Said {
    /// The value the call on E must return.
    Returns(serde_json::Value),
    /// The exception the call on E must raise, by its name.
    Raises(String),
    /// The card's words do not decide E; why, in one sentence.
    Undecided(String),
}

/// The block's form: exactly one of the three keys, nothing else.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    returns: Option<serde_json::Value>,
    raises: Option<String>,
    undecided: Option<String>,
}

/// The author's answer, read strictly: one block tagged
/// [`ANSWER_FENCE`], holding one JSON object with exactly one key.
///
/// # Errors
///
/// Why the reply is no answer.
pub fn read_said(reply: &str) -> Result<Said, String> {
    let opening = format!("```{ANSWER_FENCE}");
    let blocks: Vec<&str> = reply
        .split(&opening)
        .skip(1)
        .filter_map(|rest| rest.split("```").next())
        .collect();
    let [block] = blocks.as_slice() else {
        return Err(if blocks.is_empty() {
            "the reply holds no answer block".into()
        } else {
            "the reply holds more than one answer block".into()
        });
    };
    let text = block.trim();
    let object: serde_json::Map<String, serde_json::Value> = serde_json::from_str(text)
        .map_err(|_| "the answer block is not one JSON object".to_string())?;
    if object.len() != 1 {
        return Err("the answer holds exactly one of returns, raises, undecided".into());
    }
    let wire: Wire = serde_json::from_value(serde_json::Value::Object(object.clone()))
        .map_err(|_| "the answer holds exactly one of returns, raises, undecided".to_string())?;
    if object.contains_key("returns") {
        return Ok(Said::Returns(
            wire.returns.unwrap_or(serde_json::Value::Null),
        ));
    }
    if let Some(name) = wire.raises {
        let identifier = name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !identifier || name.len() > 100 {
            return Err("the exception is not a name".into());
        }
        return Ok(Said::Raises(name));
    }
    match wire.undecided {
        Some(why) => Ok(Said::Undecided(why.chars().take(600).collect())),
        None => Err("the answer holds exactly one of returns, raises, undecided".into()),
    }
}

/// Whether the card's own text writes `name`, as a whole word: the only
/// exceptions the author may say E raises (its written precondition).
#[must_use]
pub fn named_by_card(interface: &str, name: &str) -> bool {
    let Ok(word) = regex::Regex::new(&format!(
        r"(?:^|[^A-Za-z0-9_]){}(?:$|[^A-Za-z0-9_])",
        regex::escape(name)
    )) else {
        return false;
    };
    word.is_match(interface)
}

/// Where the round's check goes: beside the batch's first check, under
/// a name its runner collects.
#[must_use]
pub fn path_for(ecosystem: Ecosystem, existing: &[CheckFile]) -> Option<String> {
    let dir = existing
        .first()
        .and_then(|file| file.path.rsplit_once('/').map(|(dir, _)| dir.to_string()))
        .unwrap_or_default();
    let name = match ecosystem {
        Ecosystem::Pytest => "test_subrosa_round.py",
        Ecosystem::NodeTest => "subrosa_round.test.mjs",
        _ => return None,
    };
    Some(if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    })
}

/// The round's check, from the app's template for `ecosystem`: one call
/// of `rival.call` on `rival.args` (E, as the seat wrote it), one
/// assertion that what it gave equals what the author said. `None`: the
/// runner has no template (only the separated runners are contested), or
/// the author said nothing to assert.
#[must_use]
pub fn render(
    ecosystem: Ecosystem,
    existing: &[CheckFile],
    rival: &Rival,
    said: &Said,
) -> Option<CheckFile> {
    let want = match said {
        Said::Returns(value) => serde_json::json!({ "returns": value }),
        Said::Raises(name) => serde_json::json!({ "raises": name }),
        Said::Undecided(_) => return None,
    };
    let call = &rival.call;
    let identifier = call
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
        && call
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$');
    if !identifier {
        return None;
    }
    let path = path_for(ecosystem, existing)?;
    let args = super::separation::literal(&super::separation::literal(&rival.args));
    let want = super::separation::literal(&super::separation::literal(&want));
    let content = match ecosystem {
        Ecosystem::Pytest => {
            let module = rival
                .path
                .strip_prefix("src/")
                .unwrap_or(&rival.path)
                .strip_suffix(".py")?
                .replace('/', ".");
            PY_TEMPLATE
                .replace("{module}", &module)
                .replace("{call}", call)
                .replace("{args}", &args)
                .replace("{want}", &want)
        }
        Ecosystem::NodeTest => {
            let depth = path.matches('/').count();
            let module = if depth == 0 {
                format!("./{}", rival.path)
            } else {
                format!("{}{}", "../".repeat(depth), rival.path)
            };
            JS_TEMPLATE
                .replace("{module}", &super::separation::literal(&module))
                .replace("{call}", call)
                .replace("{args}", &args)
                .replace("{want}", &want)
        }
        _ => return None,
    };
    Some(CheckFile { path, content })
}

/// pytest's template. The call's own exceptions are the project's (made by
/// the separation, module `subrosa.project`): an outcome of E. Any other
/// is the runner's: it propagates, and the test did not run its assertion.
const PY_TEMPLATE: &str = "# Written by Sub Rosa from the check author's answer: one call on the\n# contested input, one assertion. Not the author's code.\nimport json\n\nfrom {module} import {call}\n\nARGS = json.loads({args})\nWANT = json.loads({want})\n\n\ndef _plain(value):\n    if isinstance(value, (list, tuple)):\n        return [_plain(item) for item in value]\n    if isinstance(value, dict):\n        return {key: _plain(item) for key, item in value.items()}\n    return value\n\n\ndef _outcome():\n    try:\n        got = {call}(*ARGS)\n    except Exception as error:\n        if type(error).__module__ != \"subrosa.project\":\n            raise\n        names = [kind.__name__ for kind in type(error).__mro__]\n        if \"raises\" in WANT and WANT[\"raises\"] in names:\n            return {\"raises\": WANT[\"raises\"]}\n        return {\"raises\": type(error).__name__}\n    return {\"returns\": _plain(got)}\n\n\ndef test_subrosa_round():\n    assert _outcome() == WANT\n";

/// `node --test`'s template. The separation remakes the project's errors
/// as classes of their own: one of the runner's own classes, or its
/// refusal, propagates.
const JS_TEMPLATE: &str = "// Written by Sub Rosa from the check author's answer: one call on the\n// contested input, one assertion. Not the author's code.\nimport { test } from \"node:test\";\nimport assert from \"node:assert/strict\";\nimport { {call} } from {module};\n\nconst ARGS = JSON.parse({args});\nconst WANT = JSON.parse({want});\nconst RUNNER = new Set([Error, TypeError, RangeError, SyntaxError, ReferenceError, EvalError, URIError]);\n\nfunction outcome() {\n  let got;\n  try {\n    got = {call}(...ARGS);\n  } catch (error) {\n    if (!(error instanceof Error) || RUNNER.has(error.constructor) || error.name === \"SubrosaBoundary\") {\n      throw error;\n    }\n    const names = [];\n    for (let proto = Object.getPrototypeOf(error); proto; proto = Object.getPrototypeOf(proto)) {\n      names.push(proto.constructor?.name);\n    }\n    if (\"raises\" in WANT && names.includes(WANT.raises)) {\n      return { raises: WANT.raises };\n    }\n    return { raises: error.name };\n  }\n  return { returns: got };\n}\n\ntest(\"subrosa round\", () => {\n  assert.deepStrictEqual(outcome(), WANT);\n});\n";

/// Where the round's check stands on one side (pass 9, E1): `Some(true)`,
/// its test passed; `Some(false)`, red BY ITS ASSERTION (the only one it
/// holds); `None`, anything else: it did not run the assertion (an
/// import, an error of the runner, a run past its time or not contained,
/// a skip, a reach past the separation), or the report is not readable.
#[must_use]
pub fn by_the_assertion(runs: &[Run], file: &str) -> Option<bool> {
    let run = runs
        .iter()
        .find(|run| run.files.iter().any(|name| name == file))?;
    if run.timed_out || run.uncontained || run.disagreed {
        return None;
    }
    let tests: Vec<&super::outcome::TestResult> = run
        .tests
        .as_ref()?
        .iter()
        .filter(|test| test.file == file)
        .collect();
    let [test] = tests.as_slice() else {
        return None;
    };
    match test.status {
        TestStatus::Passed => Some(true),
        TestStatus::Assertion => Some(false),
        _ => None,
    }
}
