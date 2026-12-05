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
//! - pytest: the app's own plugin's report (`read_pytest_report`): a call
//!   that failed on the `AssertionError` the assert statement raised (or a
//!   `pytest.raises` that did not raise), located in the check file; never a
//!   setup, a teardown or a collection that failed;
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
    /// Reached past what the separation passes (pass 3): an introspection
    /// of the project's code, a value that is not data, a file of the
    /// project read from the check. Caught or not, the check is asked
    /// about, never adopted in silence; `detail` says what.
    Boundary,
}

/// What the runner prints when the separation refuses something.
pub const BOUNDARY_MARK: &str = "SubrosaBoundary: Sub Rosa separates the project from the checks";

/// The tests of `runs` that reached past the separation, as reasons to ask.
#[must_use]
pub fn boundaries(runs: &[Run]) -> Vec<Reason> {
    let mut out: Vec<Reason> = Vec::new();
    for test in runs.iter().flat_map(|run| run.tests.iter().flatten()) {
        if test.status == TestStatus::Boundary
            && !out
                .iter()
                .any(|known| known.path == test.file && known.detail == test.detail)
        {
            out.push(Reason::new("boundary", &test.file, 0, test.detail.clone()));
        }
    }
    out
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
    /// Its report and its exit code said opposite things (pass 4, A6):
    /// neither is read, and `tests` is `None`.
    #[serde(default)]
    pub disagreed: bool,
    /// What its report says, `None` when there was none to read.
    pub tests: Option<Vec<TestResult>>,
    /// The end of what it wrote, for the person and the seats.
    pub tail: String,
    /// What of the tree was not exported (links, gitlinks).
    pub left_out: Vec<String>,
}

/// What the separation refused, read from a failure's text.
fn boundary_line(text: &str) -> String {
    text.lines()
        .find_map(|line| line.split_once(BOUNDARY_MARK).map(|(_, rest)| rest))
        .map(|rest| first_line(rest.trim_start_matches(':').trim()))
        .unwrap_or_default()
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
            let boundary = message.contains(BOUNDARY_MARK) || body.contains(BOUNDARY_MARK);
            let status = if boundary {
                TestStatus::Boundary
            } else if file_level {
                TestStatus::Errored
            } else if assertion {
                TestStatus::Assertion
            } else {
                TestStatus::Failed
            };
            let detail = if boundary {
                boundary_line(&format!("{message}\n{body}"))
            } else {
                first_line(&message)
            };
            (status, detail)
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

/// The report of the app's pytest plugin (`exec`'s boot script) for a run
/// over `files` in `tree`: one JSON document, nothing beside it, carrying
/// this run's `token`; the collection's test ids and every phase of every
/// test, each test collected reported and none reported uncollected. Then,
/// per test: skipped in any phase, skipped; its setup or teardown failed,
/// errored (a fixture, an import); its call failed on an `AssertionError`
/// or a `pytest.raises` that did not raise, LOCATED in the check file (the
/// crash's frame: an assertion of a helper of the project's is no red of
/// the check), an assertion; any other failure, failed. A collection error
/// is a test that errored. Anything else: `None`, not verifiable.
#[must_use]
pub fn read_pytest_report(
    text: &str,
    files: &[String],
    tree: &str,
    token: &str,
) -> Option<Vec<TestResult>> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Phase {
        nodeid: String,
        when: String,
        outcome: String,
        // Read whole (`deny_unknown_fields`): where the exception's object
        // says it was raised; `raised_at` is what decides.
        #[serde(default)]
        #[allow(dead_code)]
        path: String,
        #[serde(default)]
        #[allow(dead_code)]
        line: u64,
        #[serde(default)]
        message: String,
        /// The last entry of the traceback as pytest shows it.
        #[serde(default, rename = "where")]
        shown: Option<(String, u64)>,
        /// The class of what the phase raised: `assertion` (an
        /// `AssertionError`), `failed` (pytest's own failure, as a
        /// `pytest.raises` that did not raise), `other`.
        #[serde(default)]
        exception: String,
        /// Where it was really raised: the deepest frame of the whole
        /// traceback outside pytest and the standard library, hidden frames
        /// included (the plugin's own walk).
        #[serde(default)]
        raised_at: Option<(String, u64)>,
        /// What the separation refused during this test (pass 3).
        #[serde(default)]
        boundary: Option<String>,
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Failed {
        nodeid: String,
        path: String,
        line: u64,
        message: String,
        #[serde(default, rename = "where")]
        shown: Option<(String, u64)>,
        #[serde(default)]
        boundary: bool,
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Report {
        token: String,
        collected: Option<Vec<String>>,
        phases: Vec<Phase>,
        collect_errors: Vec<Failed>,
    }
    // One document: serde refuses anything after it but whitespace.
    let report: Report = serde_json::from_str(text.trim()).ok()?;
    if token.is_empty() || report.token != token {
        return None;
    }
    let file_of = |nodeid: &str| {
        let path = nodeid.split("::").next().unwrap_or_default();
        files
            .iter()
            .find(|file| file.as_str() == path)
            .cloned()
            .unwrap_or_default()
    };
    let relative = |path: &str| {
        path.strip_prefix(tree)
            .map(|rest| rest.trim_start_matches('/').to_string())
            .unwrap_or_else(|| path.to_string())
    };
    let mut out = Vec::new();
    for error in &report.collect_errors {
        let _ = (error.line, &error.path, &error.shown);
        let boundary = error.boundary || error.message.contains(BOUNDARY_MARK);
        out.push(TestResult {
            file: file_of(&error.nodeid),
            name: error.nodeid.clone(),
            status: if boundary {
                TestStatus::Boundary
            } else {
                TestStatus::Errored
            },
            detail: if boundary {
                boundary_line(&error.message)
            } else {
                first_line(&error.message)
            },
        });
    }
    let collected = match report.collected {
        Some(collected) => collected,
        // No collection finished: only its errors to read.
        None if !report.collect_errors.is_empty() && report.phases.is_empty() => Vec::new(),
        None => return None,
    };
    let unique: BTreeSet<&String> = collected.iter().collect();
    if unique.len() != collected.len() {
        return None;
    }
    // Every phase of a collected test, every collected test reported.
    let mut phases: BTreeMap<&str, Vec<&Phase>> = BTreeMap::new();
    for phase in &report.phases {
        if !unique.contains(&phase.nodeid)
            || !["setup", "call", "teardown"].contains(&phase.when.as_str())
        {
            return None;
        }
        phases.entry(phase.nodeid.as_str()).or_default().push(phase);
    }
    if phases.len() != collected.len() {
        return None;
    }
    for nodeid in &collected {
        let file = file_of(nodeid);
        let seen = &phases[nodeid.as_str()];
        let failed = |when: &str| {
            seen.iter()
                .find(|p| p.when == when && p.outcome == "failed")
        };
        let refused = seen.iter().find(|p| {
            p.outcome == "failed"
                && (p.exception == "boundary" || p.message.contains(BOUNDARY_MARK))
        });
        let (status, detail) = if let Some(why) = seen.iter().find_map(|p| p.boundary.clone()) {
            (TestStatus::Boundary, first_line(&why))
        } else if let Some(phase) = refused {
            (TestStatus::Boundary, boundary_line(&phase.message))
        } else if seen.iter().any(|p| p.outcome == "skipped") {
            (TestStatus::Skipped, String::new())
        } else if let Some(phase) = failed("setup").or_else(|| failed("teardown")) {
            (TestStatus::Errored, first_line(&phase.message))
        } else if let Some(phase) = failed("call") {
            // By the exception's class (the message of a rewritten
            // assert starts `assert ...`), and pytest's own failure only for
            // a `pytest.raises` that did not raise.
            let kind = phase.exception == "assertion"
                || (phase.exception == "failed" && phase.message.contains("DID NOT RAISE"));
            // In the check file both where pytest shows the failure and where
            // it was really raised: a helper hiding its frame
            // (`__tracebackhide__`) shows the check's line but raised in the
            // helper's file.
            let in_check = |place: &Option<(String, u64)>| {
                place.as_ref().is_some_and(|(path, line)| {
                    !file.is_empty() && relative(path) == file && *line > 0
                })
            };
            let located = in_check(&phase.shown) && in_check(&phase.raised_at);
            (
                if kind && located {
                    TestStatus::Assertion
                } else {
                    TestStatus::Failed
                },
                first_line(&phase.message),
            )
        } else if seen
            .iter()
            .any(|p| p.when == "call" && p.outcome == "passed")
        {
            (TestStatus::Passed, String::new())
        } else {
            (TestStatus::Errored, "no call was reported".to_string())
        };
        out.push(TestResult {
            file,
            name: nodeid.clone(),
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

/// The report of the app's reporter for vitest or jest (`exec`): one JSON
/// document carrying this run's `token`, its files relative to `root`, as
/// many tests as its `numTotalTests` says.
#[must_use]
pub fn read_js_json(
    json: &str,
    root: &str,
    ecosystem: Ecosystem,
    token: &str,
) -> Option<Vec<TestResult>> {
    let value: serde_json::Value = serde_json::from_str(json.trim()).ok()?;
    if token.is_empty() || value.get("token")?.as_str()? != token {
        return None;
    }
    let declared = value.get("numTotalTests")?.as_u64()?;
    let suites = value.get("testResults")?.as_array()?;
    let counted: usize = suites
        .iter()
        .map(|suite| {
            suite
                .get("assertionResults")
                .and_then(serde_json::Value::as_array)
                .map_or(0, Vec::len)
        })
        .sum();
    if counted as u64 != declared {
        return None;
    }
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

/// Whether a report agrees with its runner's exit: the success exit with
/// no test failing, any other exit with at least one test that did not
/// pass (or none at all). A report that disagrees with its exit (every test
/// green and a failed exit, or a red test and exit 0) is no report: one of
/// the two was written by something else than the runner.
#[must_use]
pub fn agrees(exit: Option<i32>, tests: &[TestResult]) -> bool {
    let failing = tests.iter().any(|test| {
        matches!(
            test.status,
            TestStatus::Assertion | TestStatus::Failed | TestStatus::Errored
        )
    });
    // A refusal of the separation the check caught passes; one it did not
    // fails: either agrees with its exit.
    let refused = tests.iter().any(|test| test.status == TestStatus::Boundary);
    match exit {
        Some(0) => !failing,
        Some(_) => failing || refused || tests.is_empty(),
        None => true,
    }
}

// --- Judging -------------------------------------------------------------

/// Why a run whose report and exit code disagree is read as neither.
pub const DISAGREED: &str =
    "The runner's report and its exit code say opposite things: neither is read.";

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
                if run.disagreed {
                    DISAGREED
                } else {
                    "The runner wrote no report the app can read."
                },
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
    red_at_step_zero_sparing(ecosystem, runs, files, None)
}

/// [`red_at_step_zero`], `spared` (pass 9, B3: the round's check the app
/// wrote) held only to run: its test fails on its assertion or passes,
/// never anything else. A run of it alone may end green.
pub fn red_at_step_zero_sparing(
    ecosystem: Ecosystem,
    runs: &[Run],
    files: &[String],
    spared: Option<&str>,
) -> Result<Expected, Vec<Reason>> {
    let expected = readable(runs, files)?;
    let mut problems = Vec::new();
    for run in runs {
        let alone = spared.is_some_and(|spared| run.files.iter().all(|file| file == spared));
        if run.exit != Some(ecosystem.failed_exit()) && !(alone && run.exit == Some(0)) {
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
            if spared == Some(file.as_str()) {
                continue;
            }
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
            // Pass 10 (F6): the stub of a module that does not exist yet
            // may give no value JSON can say (`undefined`): the round
            // check then stops on its own mark, and still fails before the
            // code, as it must.
            let stopped_on_a_value = spared == Some(test.file.as_str())
                && test.status == TestStatus::Failed
                && test.detail.contains(super::round_check::NOT_JSON_MARK);
            if stopped_on_a_value {
                continue;
            }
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
                            TestStatus::Boundary => "reaches past the separation",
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
            problems.push(refused(
                "not_verifiable",
                &label,
                if run.disagreed {
                    DISAGREED
                } else {
                    "No report to read."
                },
            ));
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

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod pass3_tests {
    use super::*;

    fn report(where_: &str, raised: &str, exception: &str, extra: &str) -> String {
        format!(
            r#"{{"token": "t", "collected": ["tests/test_a.py::test_a"], "phases": [{{"nodeid": "tests/test_a.py::test_a", "when": "setup", "outcome": "passed"}}, {{"nodeid": "tests/test_a.py::test_a", "when": "call", "outcome": "failed", "path": "", "line": 0, "message": "assert x{extra}", "where": ["/t/{where_}", 3], "exception": "{exception}", "raised_at": ["/t/{raised}", 3]}}, {{"nodeid": "tests/test_a.py::test_a", "when": "teardown", "outcome": "passed"}}], "collect_errors": []}}"#
        )
    }

    fn status(text: &str) -> TestStatus {
        read_pytest_report(text, &["tests/test_a.py".into()], "/t", "t").unwrap()[0].status
    }

    /// The audit of pass 2's A5: a red is located where pytest shows it AND
    /// where it was really raised; either one alone is no red of the check.
    #[test]
    fn a_red_is_located_by_both_places_never_one() {
        assert_eq!(
            status(&report(
                "tests/test_a.py",
                "tests/test_a.py",
                "assertion",
                ""
            )),
            TestStatus::Assertion
        );
        assert_eq!(
            status(&report("slug.py", "tests/test_a.py", "assertion", "")),
            TestStatus::Failed
        );
        assert_eq!(
            status(&report("tests/test_a.py", "slug.py", "assertion", "")),
            TestStatus::Failed
        );
    }

    /// Pass 3: a test failed on the separation's refusal is a boundary,
    /// whatever its place, and its reason is kept.
    #[test]
    fn a_refusal_of_the_separation_is_a_boundary() {
        let text = report(
            "tests/test_a.py",
            "tests/test_a.py",
            "boundary",
            &format!(": {BOUNDARY_MARK}: the check reads __code__ of the project's code"),
        );
        let tests = read_pytest_report(&text, &["tests/test_a.py".into()], "/t", "t").unwrap();
        assert_eq!(tests[0].status, TestStatus::Boundary);
        assert!(tests[0].detail.contains("__code__"), "{}", tests[0].detail);
        let runs = [Run {
            files: vec!["tests/test_a.py".into()],
            exit: Some(1),
            tests: Some(tests),
            ..Run::default()
        }];
        assert_eq!(boundaries(&runs)[0].rule, "boundary");
        // A boundary with a failing exit agrees; with a success exit and
        // nothing else failing, it agrees too (the check caught it).
        assert!(agrees(Some(1), runs[0].tests.as_ref().unwrap()));
        assert!(agrees(Some(0), runs[0].tests.as_ref().unwrap()));
        // And in Node's junit, by its mark.
        let xml = format!(
            "<testsuites><testsuite name=\"s\"><testcase name=\"t\" classname=\"c\"><failure message=\"{BOUNDARY_MARK}: the check reads length of the project&apos;s code\">x</failure></testcase></testsuite></testsuites>"
        );
        let node = read_node_junit(&xml, "tests/a.test.mjs").unwrap();
        assert_eq!(node[0].status, TestStatus::Boundary, "{node:?}");
    }
}
