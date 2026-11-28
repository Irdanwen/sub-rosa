//! The helpers of `tests.rs` (moved out of it unchanged, the file-size
//! ratchet: a file never grows past its ceiling): fixtures, the pytest
//! plugin's reports, the store's place, step 0 played, the seat's
//! contestations. The tests themselves stay in `tests.rs`, at their names.

use super::*;

pub(super) fn fixture(name: &str) -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/council/checks/fixtures")
            .join(name),
    )
    .unwrap()
}

pub(super) fn reason(rule: &'static str) -> Reason {
    Reason::new(rule, "", 0, "")
}

pub(super) const TOKEN: &str = "0123456789abcdef0123456789abcdef";

pub(super) fn phase(
    nodeid: &str,
    when: &str,
    outcome: &str,
    crash: Option<(&str, u64, &str)>,
) -> serde_json::Value {
    let mut value = serde_json::json!({"nodeid": nodeid, "when": when, "outcome": outcome});
    if let Some((path, line, message)) = crash {
        value["path"] = path.into();
        value["line"] = line.into();
        value["message"] = message.into();
        // Shown and raised there, unless the test says otherwise.
        value["where"] = serde_json::json!([path.strip_prefix("/w/tree/").unwrap_or(path), line]);
        value["raised_at"] = serde_json::json!([path, line]);
        // The class, as the plugin records it.
        value["exception"] =
            if message.starts_with("AssertionError") || message.starts_with("assert ") {
                "assertion"
            } else if message.starts_with("Failed:") {
                "failed"
            } else {
                "other"
            }
            .into();
    }
    value
}

/// The app's pytest plugin's report, as `exec`'s boot script writes it.
pub(super) fn pytest_report(collected: &[&str], phases: Vec<serde_json::Value>) -> String {
    serde_json::json!({"token": TOKEN, "collected": collected, "phases": phases, "collect_errors": []}).to_string()
}

pub(super) fn pytest_red() -> String {
    let t = "tests/test_slug.py";
    pytest_report(
        &[
            "tests/test_slug.py::test_lowercases",
            "tests/test_slug.py::test_none",
            "tests/test_slug.py::test_later",
            "tests/test_slug.py::TestSlug::test_ok",
        ],
        vec![
            phase(
                "tests/test_slug.py::test_lowercases",
                "setup",
                "passed",
                None,
            ),
            phase(
                "tests/test_slug.py::test_lowercases",
                "call",
                "failed",
                Some((
                    "/w/tree/tests/test_slug.py",
                    5,
                    "AssertionError: assert 'Hello World' == 'hello-world'",
                )),
            ),
            phase(
                "tests/test_slug.py::test_none",
                "call",
                "failed",
                Some((
                    "/w/tree/tests/test_slug.py",
                    9,
                    "TypeError: 'NoneType' object is not iterable",
                )),
            ),
            phase("tests/test_slug.py::test_later", "setup", "skipped", None),
            phase(&format!("{t}::TestSlug::test_ok"), "call", "passed", None),
        ],
    )
}

pub(super) fn passed(file: &str, name: &str) -> outcome::TestResult {
    outcome::TestResult {
        file: file.into(),
        name: name.into(),
        status: TestStatus::Passed,
        detail: String::new(),
    }
}

pub(super) struct Place {
    pub(super) _dir: tempfile::TempDir,
    pub(super) data: std::path::PathBuf,
    pub(super) folder: std::path::PathBuf,
}

pub(super) fn place() -> Place {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let data = base.join("data");
    let folder = base.join("project");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    Place {
        _dir: dir,
        data,
        folder,
    }
}

pub(super) fn adopted(store: &Store) -> store::Manifest {
    let files = vec![
        CheckFile {
            path: "tests/a.test.mjs".into(),
            content: "one".into(),
        },
        CheckFile {
            path: "tests/b.test.mjs".into(),
            content: "two".into(),
        },
    ];
    let tests: outcome::Expected = [
        ("tests/a.test.mjs".to_string(), vec!["a".to_string()]),
        ("tests/b.test.mjs".to_string(), vec!["b".to_string()]),
    ]
    .into();
    store
        .adopt(
            "task-1",
            Ecosystem::NodeTest,
            CheckKind::RedGreen,
            &files,
            &tests,
            "grok-code-fast-1",
        )
        .unwrap()
}

pub(super) fn batch_dir(store: &Store, batch: &str) -> std::path::PathBuf {
    store.root().join("tasks/task-1/adopted").join(batch)
}

pub(super) fn criteria() -> Vec<CriterionVerdictDto> {
    ["satisfied", "unsatisfied", "unverifiable"]
        .iter()
        .map(|status| CriterionVerdictDto {
            statement: "s".into(),
            status: (*status).into(),
            evidence: "e".into(),
            seat: "conformance".into(),
        })
        .collect()
}

pub(super) struct Played {
    /// What step 0 returns for the batch.
    pub(super) runs: fn(&super::super::Proposal) -> Vec<Run>,
    /// Runs on step 0 itself (the probe's runs are not counted).
    pub(super) calls: std::sync::atomic::AtomicUsize,
}

/// The module the cards of these tests name, at step 0.
pub(super) const STEP_ZERO_SLUG: &str = "export function slugify(text) {\n  return text;\n}\n";

impl super::super::StepZero for Played {
    fn run(
        &self,
        proposal: &super::super::Proposal,
    ) -> Result<Vec<Run>, super::super::exec::Failure> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok((self.runs)(proposal))
    }

    /// Step 0 as played; a probe's wrong implementation fails every test.
    fn run_over(
        &self,
        proposal: &super::super::Proposal,
        overlay: &[CheckFile],
        _shared: bool,
    ) -> Result<Vec<Run>, super::super::exec::Failure> {
        if overlay.is_empty() {
            self.run(proposal)
        } else {
            Ok(all_red(proposal))
        }
    }

    fn read(&self, path: &str) -> Option<String> {
        (path == "src/slug.mjs").then(|| STEP_ZERO_SLUG.to_string())
    }
}

/// Every test of the batch red on an assertion, the runner's failed exit.
pub(super) fn all_red(proposal: &super::super::Proposal) -> Vec<Run> {
    proposal
        .files
        .iter()
        .map(|file| Run {
            files: vec![file.path.clone()],
            exit: Some(1),
            tests: Some(vec![outcome::TestResult {
                file: file.path.clone(),
                name: "t".into(),
                status: TestStatus::Assertion,
                detail: String::new(),
            }]),
            ..Run::default()
        })
        .collect()
}

pub(super) fn card<'a>(kind: CheckKind) -> super::super::Card<'a> {
    super::super::Card {
        task_id: "task-a",
        kind,
        interface: super::super::corpus_tests::JS_INTERFACE,
        author_model: "grok-4-3",
        builder_model: "qwen3-coder-480b-a35b-instruct-turbo",
        returned: false,
    }
}

pub(super) fn reply_of(name: &str, kind: &str) -> String {
    let file = super::super::corpus_tests::files_of(kind)
        .into_iter()
        .find(|file| file.ends_with(name))
        .unwrap();
    let (proposal, _) = super::super::corpus_tests::as_proposal(&file);
    format!(
        "```subrosa-checks\n{}\n```",
        serde_json::json!({"ecosystem": proposal.ecosystem, "files": proposal.files})
    )
}

pub(super) fn timeline_of(folder: &Path, data: &Path) -> (crate::code::timeline::Store, String) {
    let timeline =
        crate::code::timeline::Store::open(&data.join(crate::code::timeline::TIMELINE_DIR), folder)
            .unwrap();
    let tree = timeline.snapshot().unwrap();
    (timeline, tree)
}

pub(super) fn proved_on(input: &str, builder: &str, rival: &str) -> objection::Contestation {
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
