//! What a run of the checks did, read from the runner's structured report
//! and decided by its exit code (lot C7.3: "l'app reconnaît un vrai échec
//! d'assertion").
//!
//! Each runner is read through the format it writes for machines: pytest's
//! junit XML (`--junitxml`), Node's junit reporter, vitest's and jest's
//! JSON, and libtest's text, read strictly (stable Cargo writes no JSON).
//! An assertion failure is told from every other failure by what the
//! runner itself records, never by a loose pattern over the output:
//!
//! - pytest: a `<failure>` (never an `<error>`: a collection error, an
//!   import that fails, a fixture that breaks) whose message is the
//!   `AssertionError` the assert statement raised;
//! - Node: a failure whose cause is `AssertionError [ERR_ASSERTION]`, with
//!   its `code: 'ERR_ASSERTION'`; a file that does not import is reported
//!   as a test named after the file, its cause no assertion;
//! - vitest: the failure message starts `AssertionError:`; jest: the
//!   failure carries the matcher's result;
//! - libtest: the test's panic, located in a check file, says `assertion`
//!   first (`assertion failed:`, ``assertion `left == right` failed``);
//!   a test binary that did not build ran no test.
//!
//! Then the exit code decides: a red is read only from the runner's
//! "tests failed" exit, a green only from 0, and a report that disagrees
//! with its exit is not verifiable.

use std::collections::{BTreeMap, BTreeSet};

use super::{Ecosystem, Reason};

/// How one test ended, as the runner recorded it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TestStatus {
    Passed,
    /// Failed on an assertion of the check.
    Assertion,
    /// Failed on anything else (a TypeError, an unwrap, a fixture).
    Failed,
    /// Did not run: an import, a collection, a build.
    Errored,
    Skipped,
}

/// One test of a report.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct TestResult {
    /// The check file it belongs to.
    pub file: String,
    pub name: String,
    pub status: TestStatus,
    /// The first line of its failure, bounded.
    pub detail: String,
}

/// One launch of the runner, as the app saw it.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Run {
    /// The check files it ran.
    pub files: Vec<String>,
    /// Its exit code; `None` when it was stopped or did not start.
    pub exit: Option<i32>,
    pub timed_out: bool,
    /// Something of its run could not be stopped, or it wrote too much.
    pub uncontained: bool,
    /// What its report says, `None` when there was none to read.
    pub tests: Option<Vec<TestResult>>,
    /// The end of what it wrote, for the person and the seats.
    pub tail: String,
    /// What of the tree was not exported (links, gitlinks).
    pub left_out: Vec<String>,
}

fn first_line(text: &str) -> String {
    let line = text.trim().lines().next().unwrap_or_default();
    line.chars().take(300).collect()
}

// --- Readers -----------------------------------------------------------

/// A junit document, read without trusting its shape: the testcases with
/// their attributes, and what each holds (failure, error, skipped) with the
/// failure's message and text. `None` when it is not one well-formed
/// document whose root is `testsuites` or `testsuite`.
struct Case {
    attrs: BTreeMap<String, String>,
    failure: Option<(String, String)>,
    error: Option<(String, String)>,
    skipped: bool,
}

fn read_junit(xml: &str) -> Option<Vec<Case>> {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut cases = Vec::new();
    let mut current: Option<Case> = None;
    // Inside a <failure> or an <error>: which, its message, its text.
    let mut inside: Option<(bool, String, String)> = None;
    let mut root_seen = false;
    let mut depth = 0usize;
    let mut root_closed = false;
    let attrs_of = |start: &quick_xml::events::BytesStart<'_>| -> Option<BTreeMap<String, String>> {
        let mut map = BTreeMap::new();
        for attr in start.attributes() {
            let attr = attr.ok()?;
            let key = attr.key.as_ref().to_string();
            let value = attr
                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .ok()?
                .into_owned();
            map.insert(key, value);
        }
        Some(map)
    };
    loop {
        let event = reader.read_event().ok()?;
        let empty = matches!(&event, Event::Empty(_));
        match event {
            Event::Eof => break,
            Event::Decl(_) | Event::Comment(_) | Event::PI(_) | Event::DocType(_) => {}
            _ if root_closed => {
                // Only whitespace may follow the root.
                if let Event::Text(text) = &event {
                    if text.trim().is_empty() {
                        continue;
                    }
                }
                return None;
            }
            Event::Start(start) | Event::Empty(start) => {
                let name = start.name().as_ref().to_string();
                if !root_seen {
                    if name != "testsuites" && name != "testsuite" {
                        return None;
                    }
                    root_seen = true;
                }
                match name.as_str() {
                    "testcase" => {
                        if current.is_some() {
                            return None;
                        }
                        let case = Case {
                            attrs: attrs_of(&start)?,
                            failure: None,
                            error: None,
                            skipped: false,
                        };
                        if empty {
                            cases.push(case);
                        } else {
                            current = Some(case);
                        }
                    }
                    "failure" | "error" if current.is_some() => {
                        let attrs = attrs_of(&start)?;
                        let message = attrs.get("message").cloned().unwrap_or_default();
                        let is_failure = name == "failure";
                        if empty {
                            if let Some(case) = current.as_mut() {
                                let slot = if is_failure {
                                    &mut case.failure
                                } else {
                                    &mut case.error
                                };
                                *slot = Some((message, String::new()));
                            }
                        } else {
                            inside = Some((is_failure, message, String::new()));
                        }
                    }
                    "skipped" if current.is_some() => {
                        if let Some(case) = current.as_mut() {
                            case.skipped = true;
                        }
                    }
                    _ => {}
                }
                if !empty {
                    depth += 1;
                } else if depth == 0 {
                    root_closed = true;
                }
            }
            Event::Text(text) => {
                if let Some((_, _, body)) = inside.as_mut() {
                    body.push_str(&text.xml_content(quick_xml::XmlVersion::Implicit1_0));
                }
            }
            // Each entity is its own event: the five of XML and character
            // references, nothing else (an undeclared one is no junit).
            Event::GeneralRef(reference) => {
                let resolved = match reference.resolve_char_ref() {
                    Ok(Some(c)) => c.to_string(),
                    _ => match &*reference {
                        "amp" => "&".into(),
                        "lt" => "<".into(),
                        "gt" => ">".into(),
                        "quot" => "\"".into(),
                        "apos" => "'".into(),
                        _ => return None,
                    },
                };
                if let Some((_, _, body)) = inside.as_mut() {
                    body.push_str(&resolved);
                }
            }
            Event::CData(data) => {
                if let Some((_, _, body)) = inside.as_mut() {
                    body.push_str(&data);
                }
            }
            Event::End(end) => {
                let name = end.name().as_ref().to_string();
                match name.as_str() {
                    "failure" | "error" => {
                        if let (Some((is_failure, message, body)), Some(case)) =
                            (inside.take(), current.as_mut())
                        {
                            let slot = if is_failure {
                                &mut case.failure
                            } else {
                                &mut case.error
                            };
                            *slot = Some((message, body));
                        }
                    }
                    "testcase" => {
                        cases.push(current.take()?);
                    }
                    _ => {}
                }
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    root_closed = true;
                }
            }
        }
    }
    (root_seen && root_closed && current.is_none()).then_some(cases)
}

/// Node's junit report of one check file `file`.
#[must_use]
pub fn read_node_junit(xml: &str, file: &str) -> Option<Vec<TestResult>> {
    let cases = read_junit(xml)?;
    let mut out = Vec::new();
    for case in cases {
        let name = case.attrs.get("name")?.clone();
        let (status, detail) = if case.skipped {
            (TestStatus::Skipped, String::new())
        } else if let Some((message, body)) = case.failure.or(case.error) {
            // The runner prints the failure's cause with its class and its
            // code: an assertion of `node:assert` is the only one with both.
            let assertion = body.lines().any(|line| {
                line.trim_start()
                    .starts_with("cause: AssertionError [ERR_ASSERTION]")
            }) && body
                .lines()
                .any(|line| line.trim() == "code: 'ERR_ASSERTION',");
            let file_level = name == file || name.ends_with(&format!("/{file}"));
            let status = if file_level {
                TestStatus::Errored
            } else if assertion {
                TestStatus::Assertion
            } else {
                TestStatus::Failed
            };
            (status, first_line(&message))
        } else {
            (TestStatus::Passed, String::new())
        };
        out.push(TestResult {
            file: file.to_string(),
            name,
            status,
            detail,
        });
    }
    Some(out)
}

/// pytest's junit report of a run over `files`: each testcase is placed in
/// the check file its `file` attribute or its `classname` names (a dotted
/// module path); one placed in none is an error of the run.
#[must_use]
pub fn read_pytest_junit(xml: &str, files: &[String]) -> Option<Vec<TestResult>> {
    let cases = read_junit(xml)?;
    let module_of = |path: &str| path.trim_end_matches(".py").replace('/', ".");
    let mut out = Vec::new();
    for case in cases {
        let name = case.attrs.get("name").cloned().unwrap_or_default();
        let classname = case.attrs.get("classname").cloned().unwrap_or_default();
        let declared = case.attrs.get("file").cloned();
        let file = files
            .iter()
            .find(|file| {
                declared.as_deref() == Some(file.as_str())
                    || classname == module_of(file)
                    || classname.starts_with(&format!("{}.", module_of(file)))
                    // A collection error names the module in `name`.
                    || (classname.is_empty() && name == module_of(file))
            })
            .cloned()
            .unwrap_or_default();
        let (status, detail) = if let Some((message, _)) = case.error {
            (TestStatus::Errored, first_line(&message))
        } else if case.skipped {
            (TestStatus::Skipped, String::new())
        } else if let Some((message, body)) = case.failure {
            // pytest records the exception's own line: `AssertionError`
            // for a failed `assert`, its rewritten comparison in the text;
            // `Failed: DID NOT RAISE` for a `pytest.raises` whose block did
            // not raise. Either counts only when the failure is located in
            // the check file itself (the traceback's last `path:line:`): an
            // assertion of a helper of the project's is no red of the check.
            let head = message.trim_start();
            let kind = head.starts_with("AssertionError")
                || head.starts_with("Failed: DID NOT RAISE")
                || (head.starts_with("assert ") && body.lines().any(|line| line.starts_with("E ")));
            let located = body
                .lines()
                .rev()
                .map(str::trim_end)
                .find(|line| !line.is_empty())
                .and_then(|last| last.split_once(':'))
                .is_some_and(|(path, rest)| {
                    file == path
                        && rest.split_once(':').is_some_and(|(line, _)| {
                            !line.is_empty() && line.bytes().all(|b| b.is_ascii_digit())
                        })
                });
            let assertion = kind && located;
            let status = if assertion {
                TestStatus::Assertion
            } else {
                TestStatus::Failed
            };
            (status, first_line(&message))
        } else {
            (TestStatus::Passed, String::new())
        };
        out.push(TestResult {
            file,
            name: if classname.is_empty() {
                name
            } else {
                format!("{classname}::{name}")
            },
            status,
            detail,
        });
    }
    Some(out)
}

/// libtest's text for the integration test `file` (`tests/<name>.rs`),
/// read strictly: every `test <name> ... <result>` line of the one
/// `running N tests` block whose count matches, and for a failed test its
/// panic, located in `file`, saying `assertion` first. A binary that did
/// not build runs no test: `None`.
#[must_use]
pub fn read_libtest(text: &str, file: &str) -> Option<Vec<TestResult>> {
    let mut lines = text.lines().peekable();
    let mut declared: Option<usize> = None;
    let mut results: Vec<(String, &str)> = Vec::new();
    while let Some(line) = lines.next() {
        if let Some(rest) = line.strip_prefix("running ") {
            let count = rest
                .strip_suffix(" tests")
                .or_else(|| rest.strip_suffix(" test"))?
                .parse::<usize>()
                .ok()?;
            if declared.is_some() {
                // One integration test file is one binary: a second block
                // is another target (the crate's own tests), not ours.
                return None;
            }
            declared = Some(count);
            for _ in 0..count {
                let line = lines.next()?;
                let rest = line.strip_prefix("test ")?;
                let (name, result) = rest.rsplit_once(" ... ")?;
                if !["ok", "FAILED", "ignored"].contains(&result) {
                    return None;
                }
                results.push((name.to_string(), result));
            }
        }
    }
    declared?;
    let mut out = Vec::new();
    for (name, result) in results {
        let (status, detail) = match result {
            "ok" => (TestStatus::Passed, String::new()),
            "ignored" => (TestStatus::Skipped, String::new()),
            _ => {
                // ---- name stdout ----
                // thread 'name' panicked at tests/x.rs:5:5:
                // assertion `left == right` failed
                let header = format!("---- {name} stdout ----");
                let mut section = text.split(&header).nth(1).unwrap_or_default().lines();
                let mut status = TestStatus::Failed;
                let mut detail = String::new();
                while let Some(line) = section.next() {
                    if line.starts_with("---- ") {
                        break;
                    }
                    // `thread 'name' panicked at`, or with the thread's id
                    // between (`thread 'name' (81242026) panicked at`).
                    let panicked =
                        line.strip_prefix(&format!("thread '{name}' "))
                            .and_then(|rest| {
                                let rest = match rest.strip_prefix('(') {
                                    Some(id) => {
                                        let (digits, after) = id.split_once(") ")?;
                                        digits
                                            .bytes()
                                            .all(|b| b.is_ascii_digit())
                                            .then_some(after)?
                                    }
                                    None => rest,
                                };
                                rest.strip_prefix("panicked at ")
                            });
                    if let Some(rest) = panicked {
                        let located = rest.starts_with(&format!("{file}:"));
                        let message = section.next().unwrap_or_default();
                        detail = first_line(message);
                        if located
                            && (message.starts_with("assertion failed:")
                                || message.starts_with("assertion `left == right` failed")
                                || message.starts_with("assertion `left != right` failed"))
                        {
                            status = TestStatus::Assertion;
                        }
                        break;
                    }
                }
                (status, detail)
            }
        };
        out.push(TestResult {
            file: file.to_string(),
            name,
            status,
            detail,
        });
    }
    Some(out)
}

/// vitest's (`--reporter=json`) or jest's (`--json`) report, its files
/// relative to `root`.
#[must_use]
pub fn read_js_json(json: &str, root: &str, ecosystem: Ecosystem) -> Option<Vec<TestResult>> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    let suites = value.get("testResults")?.as_array()?;
    let mut out = Vec::new();
    for suite in suites {
        let name = suite.get("name")?.as_str()?;
        let file = name
            .strip_prefix(root)
            .map(|rest| rest.trim_start_matches('/'))
            .unwrap_or(name)
            .to_string();
        let cases = suite.get("assertionResults")?.as_array()?;
        if cases.is_empty() {
            // A suite that failed before any test (an import): no test ran.
            out.push(TestResult {
                file,
                name: String::new(),
                status: TestStatus::Errored,
                detail: first_line(suite.get("message").and_then(|m| m.as_str()).unwrap_or("")),
            });
            continue;
        }
        for case in cases {
            let title = case
                .get("fullName")
                .or_else(|| case.get("title"))?
                .as_str()?;
            let status = match case.get("status")?.as_str()? {
                "passed" => TestStatus::Passed,
                "failed" => {
                    let messages: Vec<&str> = case
                        .get("failureMessages")
                        .and_then(|m| m.as_array())
                        .map(|m| m.iter().filter_map(|m| m.as_str()).collect())
                        .unwrap_or_default();
                    let assertion = match ecosystem {
                        Ecosystem::Jest => case
                            .get("failureDetails")
                            .and_then(|d| d.as_array())
                            .is_some_and(|details| {
                                !details.is_empty()
                                    && details.iter().all(|d| {
                                        d.get("matcherResult")
                                            .is_some_and(serde_json::Value::is_object)
                                    })
                            }),
                        _ => {
                            !messages.is_empty()
                                && messages.iter().all(|m| m.starts_with("AssertionError:"))
                        }
                    };
                    if assertion {
                        TestStatus::Assertion
                    } else {
                        TestStatus::Failed
                    }
                }
                _ => TestStatus::Skipped,
            };
            out.push(TestResult {
                file: file.clone(),
                name: title.to_string(),
                status,
                detail: String::new(),
            });
        }
    }
    Some(out)
}

// --- Judging -------------------------------------------------------------

/// The tests each check file holds, as step 0 established them.
pub type Expected = BTreeMap<String, Vec<String>>;

fn refused(rule: &'static str, file: &str, detail: impl Into<String>) -> Reason {
    Reason::new(rule, file, 0, detail)
}

/// What each run must hold to be read at all: a start, an end in time,
/// nothing left behind, a report, and every file it ran present with at
/// least one test of unique name.
fn readable(runs: &[Run], files: &[String]) -> Result<Expected, Vec<Reason>> {
    let mut problems = Vec::new();
    let mut expected: Expected = BTreeMap::new();
    for run in runs {
        let label = run.files.join(", ");
        if run.timed_out {
            problems.push(refused(
                "not_verifiable",
                &label,
                "The run passed its deadline.",
            ));
            continue;
        }
        if run.uncontained {
            problems.push(refused(
                "not_verifiable",
                &label,
                "Something of the run could not be stopped, or it wrote too much.",
            ));
            continue;
        }
        let Some(tests) = &run.tests else {
            problems.push(refused(
                "not_verifiable",
                &label,
                "The runner wrote no report the app can read.",
            ));
            continue;
        };
        for test in tests {
            if !run.files.contains(&test.file) {
                problems.push(refused(
                    "not_verifiable",
                    &label,
                    format!("The report names a test of no check: {}", test.name),
                ));
            }
            expected
                .entry(test.file.clone())
                .or_default()
                .push(test.name.clone());
        }
    }
    for file in files {
        let names = expected.get(file).cloned().unwrap_or_default();
        if names.is_empty() {
            problems.push(refused(
                "empty",
                file,
                "The runner found no test in this check.",
            ));
        }
        let unique: BTreeSet<&String> = names.iter().collect();
        if unique.len() != names.len() {
            problems.push(refused(
                "duplicate_test",
                file,
                "Two tests share a name: one hides the other.",
            ));
        }
    }
    if problems.is_empty() {
        Ok(expected)
    } else {
        Err(problems)
    }
}

/// Step 0 of a red→green task: the runner says tests failed, every check
/// file holds at least one test that fails on an assertion, and every other
/// test either fails on an assertion or passes (a regression test beside
/// the red ones: it must still pass after the commit). A test that does not
/// run, fails otherwise, or is skipped refuses. Returns the tests.
pub fn red_at_step_zero(
    ecosystem: Ecosystem,
    runs: &[Run],
    files: &[String],
) -> Result<Expected, Vec<Reason>> {
    let expected = readable(runs, files)?;
    let mut problems = Vec::new();
    for run in runs {
        if run.exit != Some(ecosystem.failed_exit()) {
            problems.push(refused(
                "not_red_by_assertion",
                &run.files.join(", "),
                format!(
                    "The runner did not end as failed tests (exit {:?}).",
                    run.exit
                ),
            ));
        }
        for file in &run.files {
            let red = run
                .tests
                .iter()
                .flatten()
                .any(|test| &test.file == file && test.status == TestStatus::Assertion);
            if !red {
                problems.push(refused(
                    "not_red_by_assertion",
                    file,
                    "No test of this check fails on an assertion before the code: it shows nothing missing.",
                ));
            }
        }
        for test in run.tests.iter().flatten() {
            if !matches!(test.status, TestStatus::Assertion | TestStatus::Passed) {
                problems.push(refused(
                    "not_red_by_assertion",
                    &test.file,
                    format!(
                        "{} {}: {}",
                        test.name,
                        match test.status {
                            TestStatus::Passed => "already passes before the code",
                            TestStatus::Errored => "does not even run (an import, a build)",
                            TestStatus::Skipped => "is skipped",
                            TestStatus::Failed => "fails, but not on an assertion",
                            TestStatus::Assertion => "",
                        },
                        test.detail
                    ),
                ));
            }
        }
    }
    if problems.is_empty() {
        Ok(expected)
    } else {
        Err(problems)
    }
}

/// Step 0 of a green→green task: every test passes, the runner exits 0.
pub fn green_at_step_zero(runs: &[Run], files: &[String]) -> Result<Expected, Vec<Reason>> {
    let expected = readable(runs, files)?;
    match green_against(runs, &expected) {
        Ok(()) => Ok(expected),
        Err(why) => Err(why),
    }
}

/// After the commit: exactly the tests of step 0, every one passed, and the
/// runner exited 0. The exit code decides first: a report of passes from a
/// run that exited otherwise is no green.
pub fn green_against(runs: &[Run], expected: &Expected) -> Result<(), Vec<Reason>> {
    let mut problems = Vec::new();
    let mut seen: Expected = BTreeMap::new();
    for run in runs {
        let label = run.files.join(", ");
        if run.timed_out || run.uncontained {
            problems.push(refused(
                "not_verifiable",
                &label,
                "The run was not contained in time.",
            ));
            continue;
        }
        if run.exit != Some(0) {
            problems.push(refused(
                "red",
                &label,
                format!("The runner exited {:?}, not 0.", run.exit),
            ));
        }
        let Some(tests) = &run.tests else {
            problems.push(refused("not_verifiable", &label, "No report to read."));
            continue;
        };
        for test in tests {
            seen.entry(test.file.clone())
                .or_default()
                .push(test.name.clone());
            if test.status != TestStatus::Passed {
                problems.push(refused(
                    "red",
                    &test.file,
                    format!("{}: {}", test.name, test.detail),
                ));
            }
        }
    }
    // Exactly the tests of step 0, as many as there were: a name twice in a
    // report is a report the run wrote itself.
    let normal = |map: &Expected| -> BTreeMap<String, Vec<String>> {
        map.iter()
            .map(|(file, names)| {
                let mut names = names.clone();
                names.sort();
                (file.clone(), names)
            })
            .collect()
    };
    if normal(&seen) != normal(expected) {
        problems.push(refused(
            "tests_changed",
            "",
            "The tests that ran are not the ones adopted at step 0.",
        ));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}
