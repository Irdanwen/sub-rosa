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
    // Pass 10 (F2, F6): a number JSON does not keep exactly decides nothing.
    if let Some(number) = inexact_number(text) {
        return Ok(Said::Undecided(format!(
            "the answer holds a number JSON does not keep exactly ({number}): the card's words cannot be checked on it"
        )));
    }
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

/// The exception classes whose names do not end in `Error` or
/// `Exception`, which the languages the round check runs on define.
const OTHER_EXCEPTIONS: [&str; 6] = [
    "StopIteration",
    "StopAsyncIteration",
    "KeyboardInterrupt",
    "SystemExit",
    "GeneratorExit",
    "ExceptionGroup",
];

/// The names too general to be a precondition by themselves: prose says
/// "Error handling" without naming an exception.
const BARE: [&str; 3] = ["Error", "Exception", "BaseException"];

/// What `c` makes of a name it touches: a letter, a digit, `_` or `-`
/// glues, so `TypeErrors`, `non-TypeError`, `éTypeError` name nothing.
fn glues(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
}

/// Where `name` stands in `text` as a whole word (nothing that glues on
/// either side): the byte range of each occurrence.
fn words_of(text: &str, name: &str) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    if name.is_empty() {
        return found;
    }
    for (at, _) in text.match_indices(name) {
        let end = at + name.len();
        let before = text[..at].chars().next_back();
        let after = text[end..].chars().next();
        if !before.is_some_and(glues) && !after.is_some_and(glues) {
            found.push((at, end));
        }
    }
    found
}

/// Whether the card's own text names the exception `name` (pass 10, F3):
/// the only exceptions the author may say E raises (its written
/// precondition). The rule, in three parts:
///
/// - `name` stands in the card as a whole word (no letter, digit, `_` or
///   `-` against it): `Type` in `TypeError`, `éTypeError`, `non-TypeError`
///   name nothing;
/// - it has the form of an exception's name: ends in `Error` or
///   `Exception` (`ValueError`, `SlugError`), or is one of the language's
///   others ([`OTHER_EXCEPTIONS`]), or is a class the card's own code
///   declares as an exception (`class NotFound(Exception)`,
///   `class NotFound extends Error`; a class that derives from no
///   exception, `class Slugger:`, is none);
/// - it does not stand in a link (`https://...`, `x.y/ValueError.html`);
/// - a bare `Error` or `Exception` ([`BARE`]) counts only where the card
///   writes it as code (in backticks) or right after a word that raises
///   (`raise`, `raises`, `throw`, `throws`, ...): "Error handling is out of
///   scope" names no exception.
///
/// What it lets through (the limits, in ADR-0132's addendum of 2026-11-30):
/// a specific exception name written whole anywhere in the card, even in a
/// sentence about the caller and even in a sentence that denies it
/// ("never raises ValueError": telling a denial from a statement takes a
/// list of turns of phrase, which this does not keep), a name in a comment
/// of the card's code, a name of the right form that no code raises
/// (`NoError`); what it keeps out: a word of prose, a part of a word, a
/// bare general name in a sentence that does not raise it, a name in a
/// link, a class that is no exception.
#[must_use]
pub fn named_by_card(interface: &str, name: &str) -> bool {
    let words: Vec<(usize, usize)> = words_of(interface, name)
        .into_iter()
        .filter(|&(at, end)| !in_a_link(interface, at, end))
        .collect();
    if words.is_empty() {
        return false;
    }
    if declares_an_exception(interface, name) {
        return true;
    }
    let shaped = (name.len() > "Error".len() && name.ends_with("Error"))
        || (name.len() > "Exception".len() && name.ends_with("Exception"))
        || OTHER_EXCEPTIONS.contains(&name);
    if shaped {
        return true;
    }
    if !BARE.contains(&name) {
        return false;
    }
    let Ok(raising) =
        regex::Regex::new(r"(?i)\b(?:raise|raises|raised|raising|throw|throws|thrown|throwing)\b")
    else {
        return false;
    };
    words.iter().any(|&(at, end)| {
        let coded = interface[..at].ends_with('`') && interface[end..].starts_with('`');
        let sentence = interface[..at]
            .rsplit(['.', '\n', '!', '?'])
            .next()
            .unwrap_or_default();
        coded || raising.is_match(sentence)
    })
}

/// Whether a name has the form of an exception's: ends in `Error` or
/// `Exception` (but is not only that), is one of the language's others, or
/// is one of the general names ([`BARE`]).
fn exception_shaped(name: &str) -> bool {
    (name.len() > "Error".len() && name.ends_with("Error"))
        || (name.len() > "Exception".len() && name.ends_with("Exception"))
        || OTHER_EXCEPTIONS.contains(&name)
        || BARE.contains(&name)
}

/// Whether the card's own code declares `name` as a class that derives
/// from an exception (pass 11, point 3): `class NotFound(Exception)`,
/// `class NotFound(Mixin, ValueError)`, `class NotFound extends Error`. A
/// class that derives from nothing, or from a class that is no exception's
/// (`class Slugger:`, `class Slugger(object)`), is no exception.
fn declares_an_exception(interface: &str, name: &str) -> bool {
    let escaped = regex::escape(name);
    let python = regex::Regex::new(&format!(r"\bclass\s+{escaped}\s*\(([^)]*)\)"));
    let script = regex::Regex::new(&format!(
        r"\bclass\s+{escaped}\s+extends\s+([A-Za-z_$][\w$.]*)"
    ));
    let derives = |pattern: Result<regex::Regex, regex::Error>| {
        pattern.is_ok_and(|pattern| {
            pattern.captures_iter(interface).any(|found| {
                found[1].split(',').any(|base| {
                    base.trim()
                        .rsplit('.')
                        .next()
                        .is_some_and(|last| exception_shaped(last.trim()))
                })
            })
        })
    };
    derives(python) || derives(script)
}

/// Whether the occurrence at `at..end` is a part of a link: the stretch of
/// the text with no space around it holds `://`, or begins with a domain
/// (`docs.python.org/...`, `x.y/ValueError.html`). A name in an address is
/// no exception the card names (pass 11, point 3). `TypeError/ValueError`
/// is two names, not an address.
fn in_a_link(text: &str, at: usize, end: usize) -> bool {
    let start = text[..at].rfind(char::is_whitespace).map_or(0, |space| {
        space + text[space..].chars().next().map_or(1, char::len_utf8)
    });
    let stop = text[end..]
        .find(char::is_whitespace)
        .map_or(text.len(), |space| end + space);
    let chunk = &text[start..stop];
    let Ok(domain) = regex::Regex::new(r"^\W*(?:www\.)?[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+/") else {
        return false;
    };
    chunk.contains("://") || domain.is_match(chunk)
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

/// The template with each slot (`{name}`) replaced by its value, in ONE
/// pass over the template (pass 10, F1): what a value holds is never read
/// again, so a value (or an input E) that contains `{want}`, or any other
/// slot's name, stays text.
fn fill(template: &str, slots: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len() + 256);
    let mut rest = template;
    while let Some(at) = rest.find('{') {
        out.push_str(&rest[..at]);
        let after = &rest[at..];
        let slot = slots.iter().find(|(name, _)| {
            after.starts_with('{')
                && after[1..].starts_with(name)
                && after[1 + name.len()..].starts_with('}')
        });
        match slot {
            Some((name, value)) => {
                out.push_str(value);
                rest = &after[name.len() + 2..];
            }
            None => {
                out.push('{');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// A number of the answer's text that JSON does not keep exactly (pass 10,
/// F2 and F6), as the text writes it: an integer past 2^53 in absolute
/// value (a reader that holds numbers as floats rounds it), `-0` and
/// `-0.0` (an integer to one language, a negative zero to the other), a
/// float that does not fit one, a float of integer value from 2^53 up
/// (`1e23` for the integer `10**23` an honest code gives: pass 11, C7.3/C7.4
/// point 1). The strings of the text are skipped.
fn inexact_number(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let (mut in_string, mut escaped, mut at) = (false, false, 0);
    while at < bytes.len() {
        let c = bytes[at];
        if in_string {
            if escaped {
                escaped = false;
            } else if c == b'\\' {
                escaped = true;
            } else if c == b'"' {
                in_string = false;
            }
            at += 1;
            continue;
        }
        if c == b'"' {
            in_string = true;
            at += 1;
            continue;
        }
        if c == b'-' || c.is_ascii_digit() {
            let start = at;
            while at < bytes.len()
                && matches!(bytes[at], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
            {
                at += 1;
            }
            let token = &text[start..at];
            let integer = !token.contains(['.', 'e', 'E']);
            let bad = if integer {
                let digits = token.trim_start_matches('-');
                token == "-0"
                    || digits.len() > 16
                    || digits.parse::<u64>().map_or(true, |n| n > (1u64 << 53))
            } else {
                token.parse::<f64>().map_or(true, |n| {
                    !n.is_finite()
                        || (n == 0.0 && token.starts_with('-'))
                        // A float of integer value from 2^53 up (`1e23`):
                        // the author may mean the integer (`10**23`) the
                        // code gives, which that float is not.
                        || (n.fract() == 0.0 && n.abs() >= 9_007_199_254_740_992.0)
                })
            };
            if bad {
                return Some(token.chars().take(40).collect());
            }
            continue;
        }
        at += 1;
    }
    None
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
            fill(
                PY_TEMPLATE,
                &[
                    ("module", &module),
                    ("call", call),
                    ("args", &args),
                    ("want", &want),
                ],
            )
        }
        Ecosystem::NodeTest => {
            let depth = path.matches('/').count();
            let module = if depth == 0 {
                format!("./{}", rival.path)
            } else {
                format!("{}{}", "../".repeat(depth), rival.path)
            };
            fill(
                JS_TEMPLATE,
                &[
                    ("module", &super::separation::literal(&module)),
                    ("call", call),
                    ("args", &args),
                    ("want", &want),
                ],
            )
        }
        _ => return None,
    };
    Some(CheckFile { path, content })
}

/// The mark of a value the call gave that JSON does not say (pass 10, F6):
/// the check does not decide, it never counts as a red of its assertion.
pub const NOT_JSON_MARK: &str = "SubrosaNotJson";

/// pytest's template. The call's own exceptions are the project's (made by
/// the separation, module `subrosa.project`): an outcome of E. Any other
/// is the runner's: it propagates, and the test did not run its assertion.
/// What the call gave is compared as JSON says it (pass 10, F6): a set,
/// bytes, a key that is not text, a NaN, an infinity, a negative zero are
/// not JSON, and the check stops with `SubrosaNotJson`, not with a red.
/// Every name of the template's own carries the reserved prefix (`_sr_`,
/// `_SR_`; pass 11): the project's function comes in under the alias
/// `_sr_call`, so no name of the project, whatever it is (`json`, `got`,
/// `ARGS`), takes the place of one of the template.
const PY_TEMPLATE: &str = r####"# Written by Sub Rosa from the check author's answer: one call on the
# contested input, one assertion. Not the author's code.
import json as _sr_json
import math as _sr_math

from {module} import {call} as _sr_call

_SR_ARGS = _sr_json.loads({args})
_SR_WANT = _sr_json.loads({want})


class SubrosaNotJson(Exception):
    pass


def _sr_plain(value):
    if value is None or isinstance(value, (bool, int, str)):
        return value
    if isinstance(value, float):
        if not _sr_math.isfinite(value) or (value == 0 and _sr_math.copysign(1.0, value) < 0):
            raise SubrosaNotJson("a number JSON does not keep: " + repr(value))
        return value
    if isinstance(value, (list, tuple)):
        return [_sr_plain(item) for item in value]
    if isinstance(value, dict):
        for key in value:
            if not isinstance(key, str):
                raise SubrosaNotJson("a key that is not text: " + repr(key))
        return {key: _sr_plain(item) for key, item in value.items()}
    raise SubrosaNotJson("a value JSON does not say: " + type(value).__name__)


def _sr_same(got, want):
    if isinstance(got, bool) or isinstance(want, bool):
        return isinstance(got, bool) and isinstance(want, bool) and got == want
    if isinstance(got, list) and isinstance(want, list):
        return len(got) == len(want) and all(_sr_same(a, b) for a, b in zip(got, want))
    if isinstance(got, dict) and isinstance(want, dict):
        return got.keys() == want.keys() and all(_sr_same(got[key], want[key]) for key in got)
    return got == want


def _sr_outcome():
    try:
        got = _sr_call(*_SR_ARGS)
    except Exception as error:
        if type(error).__module__ != "subrosa.project":
            raise
        names = [kind.__name__ for kind in type(error).__mro__]
        if "raises" in _SR_WANT and _SR_WANT["raises"] in names:
            return {"raises": _SR_WANT["raises"]}
        return {"raises": type(error).__name__}
    return {"returns": _sr_plain(got)}


def test_subrosa_round():
    assert _sr_same(_sr_outcome(), _SR_WANT)
"####;

/// `node --test`'s template. The separation remakes the project's errors
/// as classes of their own: one of the runner's own classes, or its
/// refusal, propagates. What the call gave is compared as JSON says it
/// (pass 10, F6): `undefined`, a hole in an array, a `-0`, a NaN, an
/// infinity, a `Map`, a `Set`, a function are not JSON, and the check
/// stops with `SubrosaNotJson`, not with a red. Every name of the
/// template's own carries the reserved prefix (`SR_`, `sr_`; pass 11):
/// the project's function comes in under the alias `sr_call`, so no name
/// of the project, whatever it is, takes the place of one of the template.
const JS_TEMPLATE: &str = r####"// Written by Sub Rosa from the check author's answer: one call on the
// contested input, one assertion. Not the author's code.
import { test as sr_test } from "node:test";
import sr_assert from "node:assert/strict";
import { {call} as sr_call } from {module};

const SR_ARGS = JSON.parse({args});
const SR_WANT = JSON.parse({want});
const SR_RUNNER = new Set([Error, TypeError, RangeError, SyntaxError, ReferenceError, EvalError, URIError]);

class SubrosaNotJson extends Error {
  constructor(why) {
    super("SubrosaNotJson: " + why);
    this.name = "SubrosaNotJson";
  }
}

function sr_plain(value) {
  if (value === null || typeof value === "string" || typeof value === "boolean") {
    return value;
  }
  if (typeof value === "number") {
    if (!Number.isFinite(value) || Object.is(value, -0)) {
      throw new SubrosaNotJson("a number JSON does not keep: " + String(value));
    }
    return value;
  }
  if (Array.isArray(value)) {
    const items = [];
    for (let index = 0; index < value.length; index += 1) {
      if (!(index in value)) {
        throw new SubrosaNotJson("a hole in an array");
      }
      items.push(sr_plain(value[index]));
    }
    return items;
  }
  if (typeof value === "object") {
    const proto = Object.getPrototypeOf(value);
    if (proto !== Object.prototype && proto !== null) {
      throw new SubrosaNotJson("an object JSON does not say");
    }
    return Object.fromEntries(Object.keys(value).map((key) => [key, sr_plain(value[key])]));
  }
  throw new SubrosaNotJson("a value JSON does not say: " + typeof value);
}

function sr_outcome() {
  let got;
  try {
    got = sr_call(...SR_ARGS);
  } catch (error) {
    if (!(error instanceof Error) || SR_RUNNER.has(error.constructor) || error.name === "SubrosaBoundary") {
      throw error;
    }
    const names = [];
    for (let proto = Object.getPrototypeOf(error); proto; proto = Object.getPrototypeOf(proto)) {
      names.push(proto.constructor?.name);
    }
    if ("raises" in SR_WANT && names.includes(SR_WANT.raises)) {
      return { raises: SR_WANT.raises };
    }
    return { raises: error.name };
  }
  return { returns: sr_plain(got) };
}

sr_test("subrosa round", () => {
  sr_assert.deepStrictEqual(sr_outcome(), SR_WANT);
});
"####;

/// Whether the round check stopped because what the call gave is a value
/// JSON does not say (pass 10, F6), and why: its test failed on anything but
/// its assertion, with [`NOT_JSON_MARK`] first on the line.
#[must_use]
pub fn not_comparable(runs: &[Run], file: &str) -> Option<String> {
    let run = runs
        .iter()
        .find(|run| run.files.iter().any(|name| name == file))?;
    if run.timed_out || run.uncontained || run.disagreed {
        return None;
    }
    run.tests
        .as_ref()?
        .iter()
        .filter(|test| test.file == file && test.status == TestStatus::Failed)
        .find_map(|test| {
            let at = test.detail.find(NOT_JSON_MARK)?;
            let rest = &test.detail[at + NOT_JSON_MARK.len()..];
            Some(
                rest.trim_start_matches([':', ' '])
                    .chars()
                    .take(120)
                    .collect(),
            )
        })
}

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
