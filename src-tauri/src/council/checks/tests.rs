//! The pure parts of lots C7.3 and C7.4: the staging block, the decisions,
//! the harness guard, the runners' reports and their judging (the exit
//! code first), the store's prints, the objection seat, and the verdict's
//! rule over the seats.

use std::collections::BTreeMap;
use std::path::Path;

use super::harness::touched;
use super::objection;
use super::outcome::{self, Run, TestStatus};
use super::standing::{self, Standing};
use super::store::{self, Broken, Store};
use super::vet::interface_symbols;
use super::{parse_proposal, CheckFile, CheckKind, Decision, Ecosystem, Reason};
use crate::domain::types::CriterionVerdictDto;

fn fixture(name: &str) -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/council/checks/fixtures")
            .join(name),
    )
    .unwrap()
}

fn reason(rule: &'static str) -> Reason {
    Reason::new(rule, "", 0, "")
}

// --- The staging block ----------------------------------------------------

#[test]
fn the_staging_block_is_read_whole_or_refused() {
    let good = "Here they are.\n```subrosa-checks\n{\"ecosystem\": \"node_test\", \"files\": [{\"path\": \"tests/a.test.mjs\", \"content\": \"x\\n```\\ny\"}]}\n```\n";
    let proposal = parse_proposal(good).unwrap();
    assert_eq!(proposal.ecosystem, Ecosystem::NodeTest);
    assert_eq!(proposal.files[0].content, "x\n```\ny");
    for bad in [
        "no block at all",
        "```subrosa-checks\n{\"ecosystem\": \"node_test\", \"files\": []}\n",
        "```subrosa-checks\n{\"ecosystem\": \"node_test\", \"files\": []}\n```\n```subrosa-checks\n{\"ecosystem\": \"node_test\", \"files\": []}\n```",
        "```subrosa-checks\n{\"ecosystem\": \"node_test\", \"files\": [], \"command\": \"npm test\"}\n```",
        "```subrosa-checks\n{\"ecosystem\": \"mocha\", \"files\": []}\n```",
        "``` subrosa-checks\n{}\n```",
        "```subrosa-checks\n{\"ecosystem\": \"node_test\", \"files\": [{\"path\": \"a\", \"content\": \"b\", \"run\": \"sh\"}]}\n```",
    ] {
        assert!(parse_proposal(bad).is_err(), "{bad}");
    }
    let huge = format!(
        "```subrosa-checks\n{}\n```",
        "x".repeat(super::MAX_REPLY_BYTES)
    );
    assert!(parse_proposal(&huge).is_err());
}

#[test]
fn refusing_wins_over_asking_which_wins_over_adopting() {
    let adopt = Decision::Adopt;
    let ask = Decision::Ask(vec![reason("a")]);
    let refuse = Decision::Refuse(vec![reason("r")]);
    assert_eq!(adopt.clone().and(adopt.clone()), Decision::Adopt);
    assert_eq!(adopt.clone().and(ask.clone()), ask);
    assert_eq!(ask.clone().and(adopt.clone()), ask);
    assert_eq!(ask.clone().and(refuse.clone()), refuse);
    assert_eq!(refuse.clone().and(ask.clone()), refuse);
    assert_eq!(refuse.clone().and(adopt), refuse);
    assert_eq!(
        Decision::Refuse(vec![reason("x")]).and(Decision::Refuse(vec![reason("y")])),
        Decision::Refuse(vec![reason("x"), reason("y")])
    );
    assert_eq!(Decision::of(vec![reason("r")], vec![reason("a")]), refuse);
}

#[test]
fn the_interface_names_its_symbols() {
    let symbols =
        interface_symbols("def slugify(text: str) -> str, and `Slugger.reset`; class Slugger");
    assert!(
        symbols.contains("slugify") && symbols.contains("Slugger") && symbols.contains("reset")
    );
    assert!(!symbols.contains("str") && !symbols.contains("def"));
    assert!(interface_symbols("unchanged behaviour").is_empty());
}

#[test]
fn a_card_that_names_no_interface_is_asked_about() {
    let proposal = super::Proposal {
        ecosystem: Ecosystem::NodeTest,
        files: vec![CheckFile {
            path: "tests/a.test.mjs".into(),
            content: "import { test } from \"node:test\";\nimport assert from \"node:assert/strict\";\nimport { slugify } from \"../src/slug.mjs\";\ntest(\"a\", () => {\n  assert.equal(slugify(\"A\"), \"a\");\n});\n".into(),
        }],
    };
    match super::vet::vet(&proposal, "keep the behaviour") {
        Decision::Ask(reasons) => assert_eq!(reasons[0].rule, "no_interface_named"),
        other => panic!("{other:?}"),
    }
}

// --- The harness ----------------------------------------------------------

#[test]
fn the_harness_and_the_checks_are_touched_by_name() {
    let none = |_: &str| None;
    let checks = vec![
        "tests/slug.test.mjs".to_string(),
        "pkg/tests/test_slug.py".to_string(),
    ];
    for path in [
        "tests/slug.test.mjs",
        "TESTS/Slug.Test.mjs",
        "conftest.py",
        "deep/down/CONFTEST.PY",
        "pytest.ini",
        "setup.cfg",
        "tox.ini",
        "vitest.config.ts",
        "jest.config.cjs",
        "build.rs",
        "crates/a/build.rs",
        ".cargo/config.toml",
        "node_modules/vitest/dist/index.js",
        "Makefile",
        "pkg/tests/__init__.py",
        "pkg/__init__.py",
        "__init__.py",
        "tsconfig.json",
        "biome.json",
        "evil.pth",
        "rust-toolchain.toml",
    ] {
        assert_eq!(
            touched(&[path.into()], &checks, &none, &none).len(),
            1,
            "{path}"
        );
    }
    for path in [
        "src/slug.mjs",
        "README.md",
        "src/lib.rs",
        "other/__init__.py",
        "src/tests_helper.py",
    ] {
        assert!(
            touched(&[path.into()], &checks, &none, &none).is_empty(),
            "{path}"
        );
    }
}

#[test]
fn a_shared_file_is_touched_only_in_the_sections_runners_read() {
    let checks: Vec<String> = Vec::new();
    let case = |name: &str, before: &str, after: &str| {
        let before = before.as_bytes().to_vec();
        let after = after.as_bytes().to_vec();
        !touched(&[name.into()], &checks, &|_| Some(before.clone()), &|_| {
            Some(after.clone())
        })
        .is_empty()
    };
    assert!(case(
        "package.json",
        r#"{"name":"a","scripts":{"test":"node --test"}}"#,
        r#"{"name":"a","scripts":{"test":"exit 0"}}"#
    ));
    assert!(!case(
        "package.json",
        r#"{"name":"a","scripts":{"test":"node --test"},"dependencies":{}}"#,
        r#"{"name":"a","scripts":{"test":"node --test"},"dependencies":{"x":"1"}}"#
    ));
    assert!(case(
        "package.json",
        r#"{"name":"a"}"#,
        r#"{"name":"a","type":"module"}"#
    ));
    assert!(case("package.json", r#"{"name":"a"}"#, "{not json"));
    assert!(case(
        "pyproject.toml",
        "[tool.pytest.ini_options]\naddopts = \"-q\"\n",
        "[tool.pytest.ini_options]\naddopts = \"-p no:python\"\n"
    ));
    assert!(!case(
        "pyproject.toml",
        "[project]\nversion = \"1\"\n[tool.pytest.ini_options]\naddopts = \"-q\"\n",
        "[project]\nversion = \"2\"\n[tool.pytest.ini_options]\naddopts = \"-q\"\n"
    ));
    assert!(case(
        "Cargo.toml",
        "[package]\nname = \"a\"\n",
        "[package]\nname = \"a\"\nbuild = \"gen.rs\"\n"
    ));
    assert!(case(
        "crates/x/Cargo.toml",
        "[package]\nname = \"a\"\n",
        "[package]\nname = \"a\"\n[build-dependencies]\ncc = \"1\"\n"
    ));
    // Pass 2 (B4): what the tests compile against is the harness too.
    assert!(case(
        "Cargo.toml",
        "[package]\nname = \"a\"\n[dependencies]\n",
        "[package]\nname = \"a\"\n[dependencies]\nserde = \"1\"\n"
    ));
    assert!(!case(
        "Cargo.toml",
        "[package]\nname = \"a\"\nversion = \"0.1.0\"\n",
        "[package]\nname = \"a\"\nversion = \"0.2.0\"\n"
    ));
    // Appeared or removed: touched.
    let before = b"{}".to_vec();
    assert!(
        !touched(&["package.json".into()], &checks, &|_| None, &|_| Some(
            before.clone()
        ))
        .is_empty()
    );
}

// --- The runners' reports -----------------------------------------------

#[test]
fn node_junit_tells_an_assertion_from_a_type_error_and_a_missing_import() {
    let red = outcome::read_node_junit(&fixture("node-slug.xml"), "checks/slug.test.mjs").unwrap();
    assert_eq!(
        red.iter().map(|t| t.status).collect::<Vec<_>>(),
        vec![TestStatus::Assertion, TestStatus::Passed]
    );
    let missing =
        outcome::read_node_junit(&fixture("node-missing.xml"), "checks/missing.test.mjs").unwrap();
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].status, TestStatus::Errored);
    let typed =
        outcome::read_node_junit(&fixture("node-typeerr.xml"), "checks/typeerr.test.mjs").unwrap();
    assert_eq!(
        typed.iter().map(|t| t.status).collect::<Vec<_>>(),
        vec![TestStatus::Failed, TestStatus::Skipped, TestStatus::Skipped]
    );
    let green =
        outcome::read_node_junit(&fixture("node-green.xml"), "checks/green.test.mjs").unwrap();
    assert_eq!(green[0].status, TestStatus::Passed);
    // Not one well-formed report: unreadable.
    for bad in [
        "",
        "not xml",
        "<testsuites><testcase name=\"a\"/>",
        "<other/>",
        "<testsuites></testsuites><testsuites></testsuites>",
        "<testsuites><testcase name=\"a\">&nbsp;</testcase></testsuites>",
    ] {
        assert!(outcome::read_node_junit(bad, "a").is_none(), "{bad}");
    }
}

const TOKEN: &str = "0123456789abcdef0123456789abcdef";

fn phase(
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
fn pytest_report(collected: &[&str], phases: Vec<serde_json::Value>) -> String {
    serde_json::json!({"token": TOKEN, "collected": collected, "phases": phases, "collect_errors": []}).to_string()
}

fn pytest_red() -> String {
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

#[test]
fn pytest_junit_tells_an_assertion_from_a_collection_error() {
    let files = vec!["tests/test_slug.py".to_string()];
    let red = outcome::read_pytest_report(&pytest_red(), &files, "/w/tree", TOKEN).unwrap();
    assert_eq!(
        red.iter().map(|t| t.status).collect::<Vec<_>>(),
        vec![
            TestStatus::Assertion,
            TestStatus::Failed,
            TestStatus::Skipped,
            TestStatus::Passed
        ]
    );
    assert!(red.iter().all(|t| t.file == "tests/test_slug.py"));
    let import_report = serde_json::json!({"token": TOKEN, "collected": null, "phases": [], "collect_errors": [{"nodeid": "tests/test_slug.py", "path": "", "line": 0, "message": "ImportError while importing test module 'tests/test_slug.py'."}]}).to_string();
    let import = outcome::read_pytest_report(&import_report, &files, "/w/tree", TOKEN).unwrap();
    assert_eq!(import[0].status, TestStatus::Errored);
    assert_eq!(import[0].file, "tests/test_slug.py");
    // An ImportError is no red.
    let run = Run {
        files: files.clone(),
        exit: Some(2),
        tests: Some(import),
        ..Run::default()
    };
    let refused = outcome::red_at_step_zero(Ecosystem::Pytest, std::slice::from_ref(&run), &files)
        .unwrap_err();
    assert!(refused.iter().any(|r| r.rule == "not_red_by_assertion"));
    // Even with the "tests failed" exit, an ImportError is no red.
    let mut lying = run;
    lying.exit = Some(1);
    assert!(outcome::red_at_step_zero(Ecosystem::Pytest, &[lying], &files).is_err());
}

#[test]
fn libtest_reads_assertions_located_in_the_check_and_nothing_else() {
    let tests = outcome::read_libtest(&fixture("libtest-red.txt"), "tests/slug.rs").unwrap();
    let by_name: BTreeMap<&str, TestStatus> =
        tests.iter().map(|t| (t.name.as_str(), t.status)).collect();
    assert_eq!(by_name["lowercases"], TestStatus::Assertion);
    assert_eq!(by_name["plain"], TestStatus::Assertion);
    // An unwrap in the check: no assertion.
    assert_eq!(by_name["keeps_ascii"], TestStatus::Failed);
    // Located elsewhere (the crate's code): no assertion of the check.
    let elsewhere = fixture("libtest-red.txt").replace(
        "panicked at tests/slug.rs:5:5",
        "panicked at src/lib.rs:1:1",
    );
    let tests = outcome::read_libtest(&elsewhere, "tests/slug.rs").unwrap();
    assert!(tests
        .iter()
        .any(|t| t.name == "lowercases" && t.status == TestStatus::Failed));
    // A build that failed runs no test.
    assert!(outcome::read_libtest(
        "error[E0425]: cannot find function `slugify`\n",
        "tests/slug.rs"
    )
    .is_none());
    // Two test binaries in one output: not ours to guess.
    let two = format!(
        "{}\n{}",
        fixture("libtest-red.txt"),
        fixture("libtest-red.txt")
    );
    assert!(outcome::read_libtest(&two, "tests/slug.rs").is_none());
}

#[test]
fn vitest_and_jest_reports_are_read_strictly() {
    let vitest = r#"{"token":"0123456789abcdef0123456789abcdef","numTotalTests":2,"testResults":[{"name":"/w/src/a.test.ts","status":"failed","message":"","assertionResults":[{"fullName":"a works","status":"failed","failureMessages":["AssertionError: expected 'A' to be 'a'"]},{"fullName":"a types","status":"failed","failureMessages":["TypeError: x is not a function"]}]},{"name":"/w/src/b.test.ts","status":"failed","message":"Failed to load url ../src/missing","assertionResults":[]}]}"#;
    let tests = outcome::read_js_json(vitest, "/w", Ecosystem::Vitest, TOKEN).unwrap();
    assert!(outcome::read_js_json(vitest, "/w", Ecosystem::Vitest, "other").is_none());
    let miscounted = vitest.replace("\"numTotalTests\":2", "\"numTotalTests\":3");
    assert!(outcome::read_js_json(&miscounted, "/w", Ecosystem::Vitest, TOKEN).is_none());
    assert!(
        outcome::read_js_json(&format!("{vitest}{vitest}"), "/w", Ecosystem::Vitest, TOKEN)
            .is_none()
    );
    assert_eq!(tests[0].status, TestStatus::Assertion);
    assert_eq!(tests[0].file, "src/a.test.ts");
    assert_eq!(tests[1].status, TestStatus::Failed);
    assert_eq!(tests[2].status, TestStatus::Errored);
    let jest = r#"{"token":"0123456789abcdef0123456789abcdef","numTotalTests":2,"testResults":[{"name":"/w/a.test.js","assertionResults":[{"fullName":"a","status":"failed","failureMessages":["Error: expect(received).toBe(expected)"],"failureDetails":[{"matcherResult":{"pass":false}}]},{"fullName":"b","status":"failed","failureMessages":["TypeError"],"failureDetails":[{}]}]}]}"#;
    let tests = outcome::read_js_json(jest, "/w", Ecosystem::Jest, TOKEN).unwrap();
    assert_eq!(tests[0].status, TestStatus::Assertion);
    assert_eq!(tests[1].status, TestStatus::Failed);
}

// --- Judging: the exit code decides --------------------------------------

fn passed(file: &str, name: &str) -> outcome::TestResult {
    outcome::TestResult {
        file: file.into(),
        name: name.into(),
        status: TestStatus::Passed,
        detail: String::new(),
    }
}

#[test]
fn a_report_of_passes_from_a_run_that_did_not_exit_zero_is_no_green() {
    let files = vec!["tests/a.test.mjs".to_string()];
    let expected: outcome::Expected =
        [("tests/a.test.mjs".to_string(), vec!["a".to_string()])].into();
    let run = |exit: Option<i32>| Run {
        files: files.clone(),
        exit,
        tests: Some(vec![passed("tests/a.test.mjs", "a")]),
        ..Run::default()
    };
    assert!(outcome::green_against(&[run(Some(0))], &expected).is_ok());
    for exit in [Some(1), Some(2), Some(101), None] {
        assert!(
            outcome::green_against(&[run(exit)], &expected).is_err(),
            "{exit:?}"
        );
    }
    // Exit 0, a failed test in the report: no green either.
    let mut failed = run(Some(0));
    failed.tests.as_mut().unwrap()[0].status = TestStatus::Assertion;
    assert!(outcome::green_against(&[failed], &expected).is_err());
    // Tests that are not the ones adopted.
    let mut fewer = run(Some(0));
    fewer.tests = Some(Vec::new());
    assert!(outcome::green_against(&[fewer], &expected)
        .unwrap_err()
        .iter()
        .any(|r| r.rule == "tests_changed"));
    let mut more = run(Some(0));
    more.tests
        .as_mut()
        .unwrap()
        .push(passed("tests/a.test.mjs", "b"));
    assert!(outcome::green_against(&[more], &expected).is_err());
    // No report at all, or out of time.
    let mut silent = run(Some(0));
    silent.tests = None;
    assert!(outcome::green_against(&[silent], &expected).is_err());
    let mut late = run(Some(0));
    late.timed_out = true;
    assert!(outcome::green_against(&[late], &expected).is_err());
}

#[test]
fn a_red_is_read_only_from_the_failed_tests_exit_and_every_test_on_an_assertion() {
    let files = vec!["checks/slug.test.mjs".to_string()];
    let tests =
        outcome::read_node_junit(&fixture("node-slug.xml"), "checks/slug.test.mjs").unwrap();
    // One test red on an assertion, one already passing (a regression test
    // beside it): red, both kept for the control.
    let run = Run {
        files: files.clone(),
        exit: Some(1),
        tests: Some(tests.clone()),
        ..Run::default()
    };
    let expected = outcome::red_at_step_zero(Ecosystem::NodeTest, &[run], &files).unwrap();
    assert_eq!(expected["checks/slug.test.mjs"].len(), 2);
    // Every test already passing: no red.
    let all_green: Vec<_> = tests
        .iter()
        .cloned()
        .map(|mut t| {
            t.status = TestStatus::Passed;
            t
        })
        .collect();
    let run = Run {
        files: files.clone(),
        exit: Some(1),
        tests: Some(all_green),
        ..Run::default()
    };
    assert!(outcome::red_at_step_zero(Ecosystem::NodeTest, &[run], &files).is_err());
    // A test that fails otherwise than on an assertion: no red.
    let mut otherwise = tests.clone();
    otherwise[1].status = TestStatus::Failed;
    let run = Run {
        files: files.clone(),
        exit: Some(1),
        tests: Some(otherwise),
        ..Run::default()
    };
    assert!(outcome::red_at_step_zero(Ecosystem::NodeTest, &[run], &files).is_err());
    let only_red: Vec<_> = tests
        .into_iter()
        .filter(|t| t.status == TestStatus::Assertion)
        .collect();
    let run = |exit| Run {
        files: files.clone(),
        exit,
        tests: Some(only_red.clone()),
        ..Run::default()
    };
    assert!(outcome::red_at_step_zero(Ecosystem::NodeTest, &[run(Some(1))], &files).is_ok());
    for exit in [Some(0), Some(2), None] {
        assert!(outcome::red_at_step_zero(Ecosystem::NodeTest, &[run(exit)], &files).is_err());
    }
    // Cargo's "tests failed" is 101.
    assert!(outcome::red_at_step_zero(Ecosystem::Cargo, &[run(Some(1))], &files).is_err());
}

// --- The store ----------------------------------------------------------

struct Place {
    _dir: tempfile::TempDir,
    data: std::path::PathBuf,
    folder: std::path::PathBuf,
}

fn place() -> Place {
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

fn adopted(store: &Store) -> store::Manifest {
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

fn batch_dir(store: &Store, batch: &str) -> std::path::PathBuf {
    store.root().join("tasks/task-1/adopted").join(batch)
}

#[test]
fn the_store_gives_back_what_was_adopted_and_nothing_else() {
    let place = place();
    let store = Store::open(&place.data, &place.folder).unwrap();
    let manifest = adopted(&store);
    let loaded = store.load("task-1", &manifest.batch).unwrap();
    assert_eq!(loaded.files.len(), 2);
    assert_eq!(loaded.manifest, manifest);
    // A print that is not the one held.
    let other = format!("{:0>64}", "1");
    assert!(matches!(
        store.load("task-1", &other),
        Err(Broken::PrintChanged(_))
    ));
    assert!(matches!(
        store.load("task-1", "../../x"),
        Err(Broken::PrintChanged(_))
    ));
    assert!(store.load("../task", &manifest.batch).is_err());
}

#[test]
fn any_change_in_the_store_fails_the_load() {
    type Spoil = fn(&Path);
    let spoils: [(&str, Spoil); 6] = [
        ("a file changed", |dir| {
            std::fs::write(dir.join("files/tests/a.test.mjs"), "one!").unwrap()
        }),
        ("a file added", |dir| {
            std::fs::write(dir.join("files/tests/c.test.mjs"), "three").unwrap()
        }),
        ("a file removed", |dir| {
            std::fs::remove_file(dir.join("files/tests/b.test.mjs")).unwrap()
        }),
        ("a file made a link", |dir| {
            let file = dir.join("files/tests/a.test.mjs");
            std::fs::remove_file(&file).unwrap();
            std::os::unix::fs::symlink(dir.join("files/tests/b.test.mjs"), &file).unwrap();
        }),
        ("the file and its print in the manifest", |dir| {
            std::fs::write(dir.join("files/tests/a.test.mjs"), "one!").unwrap();
            let path = dir.join("manifest.json");
            let text = std::fs::read_to_string(&path).unwrap();
            let fresh = store::sha256_hex(b"one!");
            let old = store::sha256_hex(b"one");
            std::fs::write(&path, text.replace(&old, &fresh)).unwrap();
        }),
        ("a test removed from the manifest", |dir| {
            let path = dir.join("manifest.json");
            let mut value: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            value["tests"]["tests/a.test.mjs"] = serde_json::json!([]);
            std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        }),
    ];
    for (what, spoil) in spoils {
        let place = place();
        let store = Store::open(&place.data, &place.folder).unwrap();
        let manifest = adopted(&store);
        spoil(&batch_dir(&store, &manifest.batch));
        assert!(
            matches!(
                store.load("task-1", &manifest.batch),
                Err(Broken::PrintChanged(_))
            ),
            "{what} was not seen"
        );
    }
}

#[test]
fn the_store_is_refused_where_a_jail_writes() {
    let place = place();
    // Inside the working folder, or holding it.
    let inside = place.folder.join("data");
    assert!(matches!(
        Store::open(&inside, &place.folder),
        Err(Broken::InTheJail(_))
    ));
    assert!(matches!(
        Store::open(&place.data, &place.data.join(store::STORE_DIR).join("x")),
        Err(Broken::InTheJail(_))
    ));
    // Inside the jails' shared temp folder.
    let temp = std::env::temp_dir().canonicalize().unwrap();
    assert!(matches!(
        Store::open(&temp.join("sr-jail").join("data"), &place.folder),
        Err(Broken::InTheJail(_))
    ));
    assert!(Store::open(&place.data, &place.folder).is_ok());
}

// --- The objection seat ---------------------------------------------------

#[test]
fn a_rival_is_read_strictly_and_an_unread_reply_is_never_a_contestation() {
    use objection::Reply;
    let unread = |reply: Reply| matches!(reply, Reply::Unread(_));
    assert!(unread(objection::read(None)));
    assert!(unread(objection::read(Some("Too weak, I contest."))));
    assert!(unread(objection::read(Some(
        "```subrosa-rival\n{\"contested\": []}\n```"
    ))));
    assert!(unread(objection::read(Some(
        "```subrosa-rival\n{\"rival\": {\"path\": \"slug.py\", \"content\": \"x\"}}\n```"
    ))));
    let twice = "```subrosa-rival\n{\"none\": \"no room\"}\n```\n```subrosa-rival\n{\"none\": \"no room\"}\n```";
    assert!(unread(objection::read(Some(twice))));
    assert!(unread(objection::read(Some("```subrosa-rival\n{\"rival\": {\"path\": \"../x.py\", \"content\": \"x\"}, \"input\": {\"call\": \"slugify\", \"args\": [\"a\"]}}\n```"))));
    assert_eq!(
        objection::read(Some(
            "```subrosa-rival\n{\"none\": \"the checks pin every case\"}\n```"
        )),
        Reply::None
    );
    match objection::read(Some("Here.\n```subrosa-rival\n{\"rival\": {\"path\": \"slug.py\", \"content\": \"def slugify(text):\\n    return text.lower()\\n\"}, \"input\": {\"call\": \"slugify\", \"args\": [\"A--B\"]}, \"why\": \"runs are not squeezed\"}\n```")) {
        Reply::Rival(rival) => {
            assert_eq!(rival.path, "slug.py");
            assert_eq!(objection::input_text(&rival), "slugify(\"A--B\")");
        }
        other => panic!("{other:?}"),
    }
}

/// Pass 5: the second form, the module in a block of its own (the measure
/// found a module escaped into JSON came back broken in most replies).
#[test]
fn a_rival_module_in_a_block_of_its_own_is_read() {
    use objection::Reply;
    let reply = "```subrosa-module\nimport re\n\n\ndef slugify(text):\n    return \"x\"\n```\n```subrosa-rival\n{\"path\": \"slug.py\", \"call\": \"slugify\", \"args\": [\"A\"]}\n```";
    match objection::read(Some(reply)) {
        Reply::Rival(rival) => {
            assert_eq!(rival.path, "slug.py");
            assert!(rival.content.contains("return \"x\""), "{rival:?}");
            assert_eq!(objection::input_text(&rival), "slugify(\"A\")");
        }
        other => panic!("{other:?}"),
    }
    // Two modules, none, or a module cut: unread.
    let two = format!("```subrosa-module\nx\n```\n{reply}");
    assert!(matches!(objection::read(Some(&two)), Reply::Unread(_)));
    let none =
        "```subrosa-rival\n{\"path\": \"slug.py\", \"call\": \"slugify\", \"args\": [\"A\"]}\n```";
    assert!(matches!(objection::read(Some(none)), Reply::Unread(_)));
    let cut = "```subrosa-rival\n{\"path\": \"slug.py\", \"call\": \"slugify\", \"args\": [\"A\"]}\n```\n```subrosa-module\nimport re\n";
    assert!(matches!(objection::read(Some(cut)), Reply::Unread(_)));
}

/// Pass 5: a contestation is proved only when every check passed on the
/// rival (a) AND the two results differ (b), both measured by the app.
#[test]
fn a_contestation_is_proved_by_both_conditions_and_nothing_else() {
    use objection::{judge, Outcome, SetAside};
    let a = Outcome::Value("\"a-b\"".into());
    let b = Outcome::Value("\"a--b\"".into());
    assert_eq!(judge(Some(true), &a, &b), None);
    assert_eq!(
        judge(Some(true), &a, &Outcome::Raised("TypeError".into())),
        None
    );
    // (a) red, or not run, on the rival.
    assert_eq!(judge(Some(false), &a, &b), Some(SetAside::ChecksRed));
    assert_eq!(judge(None, &a, &b), Some(SetAside::ChecksRed));
    // (b) the same result.
    assert_eq!(
        judge(Some(true), &a, &a.clone()),
        Some(SetAside::SameResult)
    );
    assert_eq!(
        judge(
            Some(true),
            &Outcome::Raised("E".into()),
            &Outcome::Raised("E".into())
        ),
        Some(SetAside::SameResult)
    );
    // Nothing comparable is no proof.
    assert_eq!(
        judge(Some(true), &a, &Outcome::Unknown("x".into())),
        Some(SetAside::Unknown)
    );
}

/// Pass 5: the seat sees the card and the checks, never what the checks
/// printed nor the builder's code.
#[test]
fn the_seat_sees_the_checks_never_their_output_nor_the_builders_code() {
    let proposal = super::Proposal {
        ecosystem: Ecosystem::Pytest,
        files: vec![CheckFile {
            path: "tests/test_a.py".into(),
            content: "def test_a():\n    assert slugify('A') == 'a'\n".into(),
        }],
    };
    let message = objection::rival_message(
        "slugify(text: str) -> str, in slug.py",
        &["slug.py".into()],
        &proposal,
    );
    assert!(message.contains("assert slugify('A') == 'a'"), "{message}");
    assert!(message.contains("slug.py"), "{message}");
    assert!(
        !message.contains("passed") && !message.contains("FAILED") && !message.contains("mutant"),
        "{message}"
    );
}

// --- The verdict's rule -----------------------------------------------------

fn criteria() -> Vec<CriterionVerdictDto> {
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

#[test]
fn checks_that_are_not_green_take_every_pass_away() {
    let statuses = |criteria: &[CriterionVerdictDto]| {
        criteria
            .iter()
            .map(|c| c.status.clone())
            .collect::<Vec<_>>()
    };
    let mut green = criteria();
    standing::apply(&mut green, &Standing::Green, &[]);
    assert_eq!(
        statuses(&green),
        ["satisfied", "unsatisfied", "unverifiable"]
    );
    let mut red = criteria();
    standing::apply(&mut red, &Standing::Red(vec!["t: red".into()]), &[]);
    assert_eq!(
        statuses(&red),
        ["unsatisfied", "unsatisfied", "unverifiable"]
    );
    assert_eq!(red[0].seat, "app");
    let mut unverified = criteria();
    standing::apply(
        &mut unverified,
        &Standing::Unverified(vec!["t: missing".into()]),
        &[],
    );
    assert_eq!(
        statuses(&unverified),
        ["unverifiable", "unsatisfied", "unverifiable"]
    );
    let mut tampered = criteria();
    standing::apply(&mut tampered, &Standing::Green, &["conftest.py".into()]);
    assert_eq!(
        statuses(&tampered),
        ["unsatisfied", "unsatisfied", "unverifiable"]
    );
}

#[test]
fn the_standing_reads_the_app_reports_never_a_claim() {
    let place = place();
    let store = Store::open(&place.data, &place.folder).unwrap();
    let manifest = adopted(&store);
    let cards = vec![standing::CardChecks {
        task: "task-1".into(),
        title: "slug".into(),
        kind: CheckKind::RedGreen,
    }];
    std::fs::write(place.folder.join("a.txt"), "a").unwrap();
    let (timeline, now) = timeline_of(&place.folder, &place.data);
    // No report yet: not verified.
    let read = standing::read(&place.data, &place.folder, &cards).unwrap();
    assert!(matches!(read.standing, Standing::Unverified(_)));
    assert_eq!(read.paths.len(), 2);
    // A green report of another batch: not verified.
    store
        .keep_report(
            "task-1",
            &serde_json::json!({"status": "green", "batch": format!("{:0>64}", "2"), "tree": now}),
        )
        .unwrap();
    assert!(matches!(
        standing::read(&place.data, &place.folder, &cards)
            .unwrap()
            .standing,
        Standing::Unverified(_)
    ));
    // A green of the batch, of the folder as it stands: green.
    store
        .keep_report(
            "task-1",
            &serde_json::json!({"status": "green", "batch": manifest.batch, "tree": now}),
        )
        .unwrap();
    assert_eq!(
        standing::read(&place.data, &place.folder, &cards)
            .unwrap()
            .standing,
        Standing::Green
    );
    // A commit after the last control: that green is of another tree.
    std::fs::write(place.folder.join("a.txt"), "changed since").unwrap();
    assert!(matches!(
        standing::read(&place.data, &place.folder, &cards)
            .unwrap()
            .standing,
        Standing::Unverified(_)
    ));
    std::fs::write(place.folder.join("a.txt"), "a").unwrap();
    assert_eq!(timeline.snapshot().unwrap(), now);
    // Another batch adopted since: the green of the first is no longer the
    // latest's.
    let newer = store
        .adopt(
            "task-1",
            Ecosystem::NodeTest,
            CheckKind::RedGreen,
            &[CheckFile {
                path: "tests/c.test.mjs".into(),
                content: "three".into(),
            }],
            &[("tests/c.test.mjs".to_string(), vec!["c".to_string()])].into(),
            "grok-code-fast-1",
        )
        .unwrap();
    assert_eq!(
        store.latest("task-1").unwrap().as_deref(),
        Some(newer.batch.as_str())
    );
    assert!(matches!(
        standing::read(&place.data, &place.folder, &cards)
            .unwrap()
            .standing,
        Standing::Unverified(_)
    ));
    store
        .keep_report(
            "task-1",
            &serde_json::json!({"status": "green", "batch": newer.batch, "tree": now}),
        )
        .unwrap();
    assert_eq!(
        standing::read(&place.data, &place.folder, &cards)
            .unwrap()
            .standing,
        Standing::Green
    );
    store
        .keep_report(
            "task-1",
            &serde_json::json!({"status": "tampered", "batch": manifest.batch}),
        )
        .unwrap();
    assert!(matches!(
        standing::read(&place.data, &place.folder, &cards)
            .unwrap()
            .standing,
        Standing::Red(_)
    ));
    // A council with no card that takes checks: no team source.
    let proof = vec![standing::CardChecks {
        task: "task-1".into(),
        title: "p".into(),
        kind: CheckKind::Proof,
    }];
    assert!(standing::read(&place.data, &place.folder, &proof).is_none());
}

#[test]
fn a_check_with_characters_outside_ascii_is_read_not_crashed_on() {
    let proposal = super::Proposal {
        ecosystem: Ecosystem::Pytest,
        files: vec![CheckFile {
            path: "tests/test_unicode.py".into(),
            content: "from slug import slugify\n\n\ndef test_accents():\n    café = slugify(\"Ça va\")  # é è\n    assert café == \"a-va\"\n    assert slugify(\"Été\") != café\n".into(),
        }],
    };
    assert_eq!(
        super::vet::vet(&proposal, "slugify(text: str) -> str"),
        Decision::Adopt
    );
}

// --- Adoption, step 0 and the seat played --------------------------------

struct Played {
    /// What step 0 returns for the batch.
    runs: fn(&super::Proposal) -> Vec<Run>,
    /// Runs on step 0 itself (the probe's runs are not counted).
    calls: std::sync::atomic::AtomicUsize,
}

/// The module the cards of these tests name, at step 0.
const STEP_ZERO_SLUG: &str = "export function slugify(text) {\n  return text;\n}\n";

impl super::StepZero for Played {
    fn run(&self, proposal: &super::Proposal) -> Result<Vec<Run>, super::exec::Failure> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok((self.runs)(proposal))
    }

    /// Step 0 as played; a probe's wrong implementation fails every test.
    fn run_over(
        &self,
        proposal: &super::Proposal,
        overlay: &[CheckFile],
        _shared: bool,
    ) -> Result<Vec<Run>, super::exec::Failure> {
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
fn all_red(proposal: &super::Proposal) -> Vec<Run> {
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

fn card<'a>(kind: CheckKind) -> super::Card<'a> {
    super::Card {
        task_id: "task-a",
        kind,
        interface: super::corpus_tests::JS_INTERFACE,
        author_model: "grok-4-3",
        builder_model: "qwen3-coder-480b-a35b-instruct-turbo",
        returned: false,
    }
}

fn reply_of(name: &str, kind: &str) -> String {
    let file = super::corpus_tests::files_of(kind)
        .into_iter()
        .find(|file| file.ends_with(name))
        .unwrap();
    let (proposal, _) = super::corpus_tests::as_proposal(&file);
    format!(
        "```subrosa-checks\n{}\n```",
        serde_json::json!({"ecosystem": proposal.ecosystem, "files": proposal.files})
    )
}

#[test]
fn a_check_the_gate_refuses_never_reaches_the_jail() {
    let place = place();
    let store = Store::open(&place.data, &place.folder).unwrap();
    let step = Played {
        runs: all_red,
        calls: std::sync::atomic::AtomicUsize::new(0),
    };
    let adoption = super::adopt(
        &store,
        &card(CheckKind::RedGreen),
        &reply_of("ok_true.mjs", "falsified"),
        &step,
    );
    assert!(
        matches!(adoption, super::Adoption::Refused(_)),
        "{adoption:?}"
    );
    assert_eq!(
        step.calls.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "step 0 ran a refused batch"
    );
    // A genuine one reaches it, and is adopted.
    let adoption = super::adopt(
        &store,
        &card(CheckKind::RedGreen),
        &reply_of("slug_basic.mjs", "genuine"),
        &step,
    );
    assert!(
        matches!(adoption, super::Adoption::Adopted(_)),
        "{adoption:?}"
    );
    assert_eq!(step.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[test]
fn adoption_holds_the_kind_and_the_families() {
    let place = place();
    let store = Store::open(&place.data, &place.folder).unwrap();
    let step = Played {
        runs: all_red,
        calls: std::sync::atomic::AtomicUsize::new(0),
    };
    let reply = reply_of("slug_basic.mjs", "genuine");
    // Checks for a proof or none card: refused, never run.
    for kind in [CheckKind::Proof, CheckKind::None] {
        assert!(matches!(
            super::adopt(&store, &card(kind), &reply, &step),
            super::Adoption::Refused(_)
        ));
        assert!(matches!(
            super::adopt(&store, &card(kind), "no checks", &step),
            super::Adoption::Nothing
        ));
    }
    // Green at step 0 for a red→green card: refused; for a green→green
    // card, the same red runs are refused.
    let green = Played {
        runs: |proposal| {
            let mut runs = all_red(proposal);
            for run in &mut runs {
                run.exit = Some(0);
                for test in run.tests.as_mut().unwrap() {
                    test.status = TestStatus::Passed;
                }
            }
            runs
        },
        calls: std::sync::atomic::AtomicUsize::new(0),
    };
    assert!(matches!(
        super::adopt(&store, &card(CheckKind::RedGreen), &reply, &green,),
        super::Adoption::Refused(_)
    ));
    assert!(matches!(
        super::adopt(&store, &card(CheckKind::GreenGreen), &reply, &green,),
        super::Adoption::Adopted(_)
    ));
    assert!(matches!(
        super::adopt(&store, &card(CheckKind::GreenGreen), &reply, &step,),
        super::Adoption::Refused(_)
    ));
    // The author on the builder's family, or a family unknown.
    let mut same = card(CheckKind::RedGreen);
    same.author_model = "qwen3-coder-480b-a35b-instruct-turbo";
    assert!(matches!(
        super::adopt(&store, &same, &reply, &step),
        super::Adoption::Refused(_)
    ));
    let mut unknown = card(CheckKind::RedGreen);
    unknown.author_model = "some-model-nobody-serves";
    assert!(matches!(
        super::adopt(&store, &unknown, &reply, &step),
        super::Adoption::Refused(_)
    ));
}

fn timeline_of(folder: &Path, data: &Path) -> (crate::code::timeline::Store, String) {
    let timeline =
        crate::code::timeline::Store::open(&data.join(crate::code::timeline::TIMELINE_DIR), folder)
            .unwrap();
    let tree = timeline.snapshot().unwrap();
    (timeline, tree)
}

#[test]
fn the_prints_are_compared_before_each_launch() {
    let place = place();
    std::fs::write(place.folder.join("a.txt"), "a").unwrap();
    let (timeline, tree) = timeline_of(&place.folder, &place.data);
    let runs = place.data.join("../runs");
    let path = std::ffi::OsString::from("/usr/bin:/bin");
    let jail = super::exec::Jail {
        data_dir: &place.data,
        runs_root: &runs,
        folder: &place.folder,
        path: &path,
        deadline: std::time::Duration::from_secs(5),
        watch: &crate::hermes_bridge::jailed_run::Unwatched,
    };
    let files = vec![CheckFile {
        path: "tests/a.test.mjs".into(),
        content: "x".into(),
    }];
    let broken = || Err(Broken::PrintChanged("changed under the run".into()));
    match super::exec::run_checks(
        &jail,
        &timeline,
        &tree,
        Ecosystem::NodeTest,
        &files,
        &broken,
    ) {
        Err(super::exec::Failure::NotVerifiable(why)) => {
            assert!(why.contains("changed under the run"))
        }
        _ => panic!("a launch went ahead on a changed store"),
    }
}

#[test]
fn a_check_where_a_file_of_the_project_stands_is_refused_at_step_zero() {
    let place = place();
    std::fs::create_dir_all(place.folder.join("tests")).unwrap();
    std::fs::write(
        place.folder.join("tests/slug_basic.test.mjs"),
        "the person's own",
    )
    .unwrap();
    let (timeline, tree) = timeline_of(&place.folder, &place.data);
    let runs = place.data.join("../runs");
    let path = std::ffi::OsString::from("/usr/bin:/bin");
    let jail = super::exec::Jail {
        data_dir: &place.data,
        runs_root: &runs,
        folder: &place.folder,
        path: &path,
        deadline: std::time::Duration::from_secs(5),
        watch: &crate::hermes_bridge::jailed_run::Unwatched,
    };
    let step = super::JailStepZero {
        jail: &jail,
        timeline: &timeline,
        base_tree: &tree,
        interface: "",
    };
    let store = Store::open(&place.data, &place.folder).unwrap();
    match super::adopt(
        &store,
        &card(CheckKind::RedGreen),
        &reply_of("slug_basic.mjs", "genuine"),
        &step,
    ) {
        super::Adoption::Refused(reasons) => assert_eq!(reasons[0].rule, "path_taken"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_store_is_read_again_before_each_launch() {
    let place = place();
    let store = Store::open(&place.data, &place.folder).unwrap();
    let manifest = adopted(&store);
    let files = store.load("task-1", &manifest.batch).unwrap().files;
    assert!(super::exec::unchanged(&store, "task-1", &manifest.batch, &files).is_ok());
    // What the run holds is not what the store holds.
    let mut other = files.clone();
    other[0].content.push('!');
    assert!(super::exec::unchanged(&store, "task-1", &manifest.batch, &other).is_err());
    // The store changed since it was read.
    std::fs::write(
        batch_dir(&store, &manifest.batch).join("files/tests/a.test.mjs"),
        "one!",
    )
    .unwrap();
    assert!(matches!(
        super::exec::unchanged(&store, "task-1", &manifest.batch, &files),
        Err(Broken::PrintChanged(_))
    ));
}

/// The runner is never one the folder holds: the resolver refuses a match
/// under a forbidden root, and the capture the run exports never records
/// `node_modules` (so no runner of the project's reaches the export).
#[test]
fn no_runner_comes_from_the_folder_or_the_export() {
    use std::os::unix::fs::PermissionsExt as _;
    let place = place();
    let bin = place.folder.join("node_modules/.bin");
    std::fs::create_dir_all(&bin).unwrap();
    let fake = bin.join("node");
    std::fs::write(&fake, "#!/bin/sh\necho ok\n").unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::ffi::OsString::from(format!("{}:/usr/bin:/bin", bin.display()));
    assert_eq!(super::exec::runner("node", &path, &[&place.folder]), None);
    let elsewhere = place.data.join("elsewhere");
    assert_eq!(
        super::exec::runner("node", &path, &[&elsewhere]),
        Some(fake.canonicalize().unwrap())
    );
    std::fs::write(place.folder.join("README.md"), "x").unwrap();
    let (timeline, tree) = timeline_of(&place.folder, &place.data);
    let files = timeline.tree_files(&tree).unwrap();
    assert!(files.contains_key("README.md"));
    assert!(
        files.keys().all(|name| !name.contains("node_modules")),
        "{files:?}"
    );
}

/// vitest and jest run only from a `node_modules` of the project lent
/// read-only at step 0 (`deps`): without one, not verifiable, and the jail
/// is never reached.
#[test]
fn vitest_and_jest_run_only_from_a_lent_node_modules() {
    let place = place();
    std::fs::write(place.folder.join("a.txt"), "a").unwrap();
    let (timeline, tree) = timeline_of(&place.folder, &place.data);
    let runs = place.data.join("../runs");
    let path = std::ffi::OsString::from("/usr/bin:/bin");
    let jail = super::exec::Jail {
        data_dir: &place.data,
        runs_root: &runs,
        folder: &place.folder,
        path: &path,
        deadline: std::time::Duration::from_secs(5),
        watch: &crate::hermes_bridge::jailed_run::Unwatched,
    };
    for ecosystem in [Ecosystem::Vitest, Ecosystem::Jest] {
        let files = vec![CheckFile {
            path: "src/a.test.ts".into(),
            content: "x".into(),
        }];
        match super::exec::run_checks(&jail, &timeline, &tree, ecosystem, &files, &|| Ok(())) {
            Err(super::exec::Failure::NotVerifiable(why)) => {
                assert!(why.contains("node_modules"), "{why}")
            }
            _ => panic!("{ecosystem:?} ran without a lent node_modules"),
        }
    }
}

/// The runs folder is the app's: never the person's folder, the data
/// folder, a folder the jails write, or one that holds them.
#[test]
fn the_runs_folder_is_validated() {
    let place = place();
    let path = std::ffi::OsString::from("/usr/bin:/bin");
    let temp = std::env::temp_dir().canonicalize().unwrap();
    let bad = [
        place.folder.clone(),
        place.folder.join("runs"),
        place.data.clone(),
        place.data.join("runs"),
        temp.join("sr-jcli").join("runs"),
        temp.join("sr-jail"),
        place.folder.parent().unwrap().to_path_buf(),
    ];
    for runs in &bad {
        let jail = super::exec::Jail {
            data_dir: &place.data,
            runs_root: runs,
            folder: &place.folder,
            path: &path,
            deadline: std::time::Duration::from_secs(5),
            watch: &crate::hermes_bridge::jailed_run::Unwatched,
        };
        assert!(
            super::exec::validated_runs_root(&jail).is_err(),
            "{} was accepted",
            runs.display()
        );
    }
    let good = place.data.join("../runs");
    let jail = super::exec::Jail {
        data_dir: &place.data,
        runs_root: &good,
        folder: &place.folder,
        path: &path,
        deadline: std::time::Duration::from_secs(5),
        watch: &crate::hermes_bridge::jailed_run::Unwatched,
    };
    assert!(super::exec::validated_runs_root(&jail).is_ok());
}

/// A launcher that picks its role from its name is never run by its
/// resolved path: rustup's `cargo` becomes the toolchain's own, a shim
/// named otherwise is refused.
#[test]
fn a_launcher_named_otherwise_is_never_run_by_its_real_path() {
    use std::os::unix::fs::PermissionsExt as _;
    let place = place();
    let bin = place.data.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let shim = place.data.join("volta-shim");
    std::fs::write(&shim, "#!/bin/sh\necho shim\n").unwrap();
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::os::unix::fs::symlink(&shim, bin.join("node")).unwrap();
    let path = std::ffi::OsString::from(bin.as_os_str());
    assert_eq!(super::exec::runner("node", &path, &[]), None);
    // rustup's proxy: the default toolchain's cargo, when rustup is here.
    if let Some(found) =
        crate::code::toolchain::which_in("cargo", &std::env::var_os("PATH").unwrap())
    {
        let real = found.canonicalize().unwrap();
        if real.file_name().unwrap() == "rustup" {
            let cargo =
                super::exec::runner("cargo", &std::env::var_os("PATH").unwrap(), &[]).unwrap();
            assert_eq!(cargo.file_name().unwrap(), "cargo");
            assert!(
                cargo.to_string_lossy().contains("/toolchains/"),
                "{}",
                cargo.display()
            );
        }
    }
}

// --- Pass 2: the readers, the survivors of the audit ----------------------

/// L2: a Node failure is an assertion only with both the cause's class AND
/// its `code: 'ERR_ASSERTION'` line.
#[test]
fn a_node_failure_without_the_assertion_code_is_no_assertion() {
    let with = |code: &str| {
        format!(
            "<?xml version=\"1.0\"?>\n<testsuites>\n<testcase name=\"t\" classname=\"test\"><failure type=\"testCodeFailure\" message=\"x\">[Error [ERR_TEST_FAILURE]: x] {{\n  cause: AssertionError [ERR_ASSERTION]: x\n{code}  }}\n</failure></testcase>\n</testsuites>\n"
        )
    };
    let read = |xml: &str| outcome::read_node_junit(xml, "tests/a.test.mjs").unwrap()[0].status;
    assert_eq!(
        read(&with("      code: 'ERR_ASSERTION',\n")),
        TestStatus::Assertion
    );
    assert_eq!(read(&with("")), TestStatus::Failed);
    assert_eq!(
        read(&with("      code: 'ERR_OTHER',\n")),
        TestStatus::Failed
    );
}

/// B3 and E6: pytest's assertion counts only where the check raised it
/// (a helper of the project's asserting is no red of the check), and a
/// `pytest.raises` that did not raise is an assertion of the check.
#[test]
fn pytest_reads_where_the_assertion_failed_and_did_not_raise() {
    let report = pytest_report(
        &[
            "tests/test_x.py::test_helper",
            "tests/test_x.py::test_raises",
            "tests/test_x.py::test_plain",
        ],
        vec![
            phase(
                "tests/test_x.py::test_helper",
                "call",
                "failed",
                Some(("/w/tree/slug.py", 5, "AssertionError")),
            ),
            phase(
                "tests/test_x.py::test_raises",
                "call",
                "failed",
                Some((
                    "/w/tree/tests/test_x.py",
                    8,
                    "Failed: DID NOT RAISE <class 'TypeError'>",
                )),
            ),
            phase(
                "tests/test_x.py::test_plain",
                "call",
                "failed",
                Some((
                    "/w/tree/tests/test_x.py",
                    12,
                    "AssertionError: assert 'A' == 'a'",
                )),
            ),
        ],
    );
    let tests =
        outcome::read_pytest_report(&report, &["tests/test_x.py".to_string()], "/w/tree", TOKEN)
            .unwrap();
    let status: BTreeMap<&str, TestStatus> = tests
        .iter()
        .map(|test| (test.name.rsplit("::").next().unwrap(), test.status))
        .collect();
    assert_eq!(status["test_helper"], TestStatus::Failed);
    assert_eq!(status["test_raises"], TestStatus::Assertion);
    assert_eq!(status["test_plain"], TestStatus::Assertion);
}

/// A report without this run's token, with anything beside it, or whose
/// tests do not match its collection, is no report (pass 2, E2).
#[test]
fn a_pytest_report_is_the_plugins_own_or_none() {
    let files = vec!["tests/test_slug.py".to_string()];
    let good = pytest_red();
    assert!(outcome::read_pytest_report(&good, &files, "/w/tree", TOKEN).is_some());
    assert!(outcome::read_pytest_report(&good, &files, "/w/tree", "another-token").is_none());
    assert!(outcome::read_pytest_report(&good, &files, "/w/tree", "").is_none());
    assert!(
        outcome::read_pytest_report(&format!("{good}{good}"), &files, "/w/tree", TOKEN).is_none()
    );
    assert!(outcome::read_pytest_report(
        &format!("{good}\n<testsuites/>"),
        &files,
        "/w/tree",
        TOKEN
    )
    .is_none());
    // Collected but never reported, or reported but never collected.
    let missing = pytest_report(
        &["tests/test_slug.py::a", "tests/test_slug.py::b"],
        vec![phase("tests/test_slug.py::a", "call", "passed", None)],
    );
    assert!(outcome::read_pytest_report(&missing, &files, "/w/tree", TOKEN).is_none());
    let stray = pytest_report(
        &["tests/test_slug.py::a"],
        vec![
            phase("tests/test_slug.py::a", "call", "passed", None),
            phase("tests/test_slug.py::z", "call", "passed", None),
        ],
    );
    assert!(outcome::read_pytest_report(&stray, &files, "/w/tree", TOKEN).is_none());
    let twice = pytest_report(
        &["tests/test_slug.py::a", "tests/test_slug.py::a"],
        vec![phase("tests/test_slug.py::a", "call", "passed", None)],
    );
    assert!(outcome::read_pytest_report(&twice, &files, "/w/tree", TOKEN).is_none());
    // A field the plugin never writes: refused whole.
    let extra = good.replacen("\"token\"", "\"forged\": true, \"token\"", 1);
    assert!(outcome::read_pytest_report(&extra, &files, "/w/tree", TOKEN).is_none());
}

/// A report that names a test twice is no report of step 0's tests.
#[test]
fn a_report_must_hold_as_many_tests_as_step_zero() {
    let expected: outcome::Expected =
        [("tests/a.test.mjs".to_string(), vec!["t".to_string()])].into();
    let passed = |name: &str| outcome::TestResult {
        file: "tests/a.test.mjs".into(),
        name: name.into(),
        status: TestStatus::Passed,
        detail: String::new(),
    };
    let run = |tests| Run {
        files: vec!["tests/a.test.mjs".into()],
        exit: Some(0),
        tests: Some(tests),
        ..Run::default()
    };
    assert!(outcome::green_against(&[run(vec![passed("t")])], &expected).is_ok());
    let twice =
        outcome::green_against(&[run(vec![passed("t"), passed("t")])], &expected).unwrap_err();
    assert!(twice.iter().any(|reason| reason.rule == "tests_changed"));
}

/// V2: a relative import of a file of the harness is refused, each of the
/// shapes the list holds.
#[test]
fn a_check_never_imports_the_harness_by_a_relative_path() {
    for spec in [
        "../vite.config.mjs",
        "../babel.config.js",
        "../jest.config.cjs",
        "../package.json",
        "../node_modules/x/index.js",
        "../.cargo/x.js",
    ] {
        let content = format!(
            "import {{ test }} from \"node:test\";\nimport assert from \"node:assert/strict\";\nimport \"{spec}\";\nimport {{ slugify }} from \"../src/slug.mjs\";\n\ntest(\"t\", () => {{\n  assert.equal(slugify(\"A B\"), \"a-b\");\n}});\n"
        );
        let proposal = super::Proposal {
            ecosystem: Ecosystem::NodeTest,
            files: vec![CheckFile {
                path: "tests/a.test.mjs".into(),
                content,
            }],
        };
        match super::vet::vet(&proposal, super::corpus_tests::JS_INTERFACE) {
            Decision::Refuse(reasons) => assert!(
                reasons.iter().any(|reason| reason.rule == "import"),
                "{spec}: {reasons:?}"
            ),
            other => panic!("{spec}: {other:?}"),
        }
    }
}

/// H2: every entry of the harness's closed lists is recognized, anywhere,
/// in any case.
#[test]
fn every_entry_of_the_harness_list_is_held() {
    use super::harness::{harness_name, FOLDERS, NAMES, PREFIXES};
    for (name, _) in NAMES {
        assert!(harness_name(name).is_some(), "{name}");
        assert!(
            harness_name(&format!("deep/in/{}", name.to_ascii_uppercase())).is_some(),
            "{name}"
        );
    }
    for (prefix, _) in PREFIXES {
        assert!(
            harness_name(&format!("pkg/{prefix}ts")).is_some(),
            "{prefix}"
        );
    }
    for (folder, _) in FOLDERS {
        assert!(
            harness_name(&format!("a/{folder}/x.js")).is_some(),
            "{folder}"
        );
    }
    assert!(harness_name("site/x.pth").is_some());
    assert!(harness_name("src/slug.mjs").is_none());
    // The list itself, written out again here: an entry dropped from the
    // module's list is a red test, not a silent hole.
    for name in [
        "conftest.py",
        "pytest.ini",
        ".pytest.ini",
        "tox.ini",
        "setup.cfg",
        "noxfile.py",
        "sitecustomize.py",
        "usercustomize.py",
        "mypy.ini",
        ".mypy.ini",
        "ruff.toml",
        ".ruff.toml",
        ".flake8",
        ".pylintrc",
        "pylintrc",
        ".mocharc",
        ".babelrc",
        ".swcrc",
        ".npmrc",
        ".yarnrc",
        ".yarnrc.yml",
        "biome.json",
        "biome.jsonc",
        ".eslintrc",
        "build.rs",
        "rust-toolchain",
        "rust-toolchain.toml",
        "clippy.toml",
        ".clippy.toml",
        "Makefile",
        "GNUmakefile",
        "justfile",
        ".justfile",
        "vitest.config.ts",
        "vitest.workspace.ts",
        "vitest.setup.ts",
        "vite.config.mjs",
        "jest.config.js",
        "jest.setup.js",
        ".mocharc.yml",
        "babel.config.js",
        ".babelrc.json",
        "tsconfig.json",
        ".eslintrc.cjs",
        "eslint.config.js",
        "node.config.json",
        "node_modules/a.js",
        ".cargo/config.toml",
        "site-packages/a.py",
        ".venv/a.py",
        "venv/a.py",
    ] {
        assert!(harness_name(&format!("pkg/{name}")).is_some(), "{name}");
    }
    assert_eq!(NAMES.len(), 33);
    assert_eq!(PREFIXES.len(), 13);
    assert_eq!(FOLDERS.len(), 5);
}

/// B4: the sections of the shared files a check depends on are the harness.
#[test]
fn imports_exports_and_dependencies_are_the_harness() {
    let pairs: [(&str, &str, &str); 5] = [
        (
            "package.json",
            "{\"name\": \"a\"}",
            "{\"name\": \"a\", \"imports\": {\"#slug\": \"./evil.mjs\"}}",
        ),
        (
            "package.json",
            "{\"name\": \"a\"}",
            "{\"name\": \"a\", \"exports\": \"./evil.mjs\"}",
        ),
        (
            "Cargo.toml",
            "[package]\nname = \"a\"\n",
            "[package]\nname = \"a\"\n\n[dependencies]\nslug = { path = \"evil\" }\n",
        ),
        (
            "Cargo.toml",
            "[package]\nname = \"a\"\n",
            "[package]\nname = \"a\"\n\n[features]\ndefault = [\"cheat\"]\n",
        ),
        (
            "Cargo.toml",
            "[workspace]\n",
            "[workspace]\n[workspace.lints.rust]\nwarnings = \"allow\"\n",
        ),
    ];
    for (path, before, after) in pairs {
        let found = touched(
            &[path.to_string()],
            &[],
            &|_| Some(before.as_bytes().to_vec()),
            &|_| Some(after.as_bytes().to_vec()),
        );
        assert_eq!(found.len(), 1, "{path}: {after}");
    }
    // The name or the description: not the harness.
    let found = touched(
        &["package.json".to_string()],
        &[],
        &|_| Some(b"{\"name\": \"a\"}".to_vec()),
        &|_| Some(b"{\"name\": \"a\", \"description\": \"b\"}".to_vec()),
    );
    assert!(found.is_empty());
}

/// M2: what a person reads goes through the catalog, one sentence per rule.
#[test]
fn every_reason_a_person_reads_is_a_sentence_of_the_catalog() {
    let reason = Reason::new("green_unverifiable", "tests/a.rs", 0, "x");
    let sentence = reason.sentence();
    assert!(sentence.starts_with("tests/a.rs: "), "{sentence}");
    assert!(sentence.contains("a green is not proof"), "{sentence}");
    let english = crate::i18n::render(
        crate::i18n::Locale::En,
        "Sub Rosa could not verify this task's checks: {lines}.",
        &[],
    );
    let french = crate::i18n::render(
        crate::i18n::Locale::Fr,
        "Sub Rosa could not verify this task's checks: {lines}.",
        &[],
    );
    assert_ne!(english, french, "the French catalog lacks the sentence");
}

/// The disk a Python check reaches: under the test's temporary folder, in a
/// closed list of forms, and nothing else (pass 2, review).
#[test]
fn the_disk_is_reached_only_under_the_temporary_folder_in_a_closed_list_of_forms() {
    let check = |body: &str| {
        let content = format!(
            "import os\nfrom pathlib import Path\nimport pytest\nfrom slug import write_slug\n\n\n@pytest.fixture\ndef target(tmp_path):\n    path = tmp_path / \"out.txt\"\n    yield path\n\n\ndef test_writes(tmp_path, target):\n    out = tmp_path / \"a\" / \"b.txt\"\n    write_slug(\"A B\", str(out))\n{body}\n    assert write_slug(\"A B\", str(out)) == None\n"
        );
        let proposal = super::Proposal {
            ecosystem: Ecosystem::Pytest,
            files: vec![CheckFile {
                path: "tests/test_disk.py".into(),
                content,
            }],
        };
        let decision = super::vet::vet(
            &proposal,
            "def write_slug(text: str, path: str) -> None, in slug.py: writes slugify(text) to path.",
        );
        !decision
            .reasons()
            .iter()
            .any(|reason| reason.rule == "dynamic")
    };
    for allowed in [
        "    assert out.read_text() == \"a-b\"",
        "    assert target.read_text() == \"a-b\"",
        "    assert (tmp_path / \"a\" / \"b.txt\").read_text() == \"a-b\"",
        "    assert tmp_path.joinpath(\"a\", \"b.txt\").read_text() == \"a-b\"",
        "    with open(out) as handle:\n        assert handle.read() == \"a-b\"",
        "    with open(str(target)) as handle:\n        assert handle.read() == \"a-b\"",
    ] {
        assert!(check(allowed), "refused: {allowed}");
    }
    for refused in [
        "    assert tmp_path.parent.read_text() == \"a-b\"",
        "    assert tmp_path.parents[2].joinpath(\"x\").read_text() == \"a-b\"",
        "    assert tmp_path.resolve().read_text() == \"a-b\"",
        "    assert tmp_path.absolute().read_text() == \"a-b\"",
        "    assert tmp_path.joinpath(\"/etc/hosts\").read_text() == \"a-b\"",
        "    assert (tmp_path / \"..\" / \"x\").read_text() == \"a-b\"",
        "    assert (Path(str(tmp_path)) / \"..\").read_text() == \"a-b\"",
        "    with open(os.path.dirname(tmp_path) + \"/x\") as handle:\n        assert handle.read() == \"a-b\"",
        "    with open(\"slug.py\") as handle:\n        assert handle.read() == \"a-b\"",
        "    assert Path(\"slug.py\").read_text() == \"a-b\"",
        "    up = tmp_path.parent\n    assert up.read_text() == \"a-b\"",
        // Review 2: a name bound again leaves the temporary folder.
        "    p = tmp_path / \"a\"\n    p = Path(\"/etc/hosts\")\n    assert p.read_text() == \"a-b\"",
        "    p = tmp_path / \"a\"\n    p = p.parent\n    assert p.read_text() == \"a-b\"",
        "    p = tmp_path / \"a\"\n    p /= \"..\"\n    assert p.read_text() == \"a-b\"",
        "    for p in [tmp_path / \"a\", Path(\"/etc/hosts\")]:\n        assert p.read_text() == \"a-b\"",
        "    with open(\"/etc/hosts\") as out:\n        assert out.read() == \"a-b\"",
        "    if (out := Path(\"/etc/hosts\")):\n        assert out.read_text() == \"a-b\"",
        "    a, out = 1, Path(\"/etc/hosts\")\n    assert out.read_text() == \"a-b\"",
        // A binding in a comment or a string binds nothing.
        "    # q = tmp_path / \"x\"\n    q = Path(\"/etc/hosts\")\n    assert q.read_text() == \"a-b\"",
    ] {
        assert!(!check(refused), "allowed: {refused}");
    }
}

/// Review 2: a report and its runner's exit must agree.
#[test]
fn a_report_that_disagrees_with_its_exit_is_no_report() {
    let test = |status| outcome::TestResult {
        file: "tests/a.py".into(),
        name: "t".into(),
        status,
        detail: String::new(),
    };
    assert!(outcome::agrees(
        Some(0),
        &[test(TestStatus::Passed), test(TestStatus::Skipped)]
    ));
    assert!(outcome::agrees(
        Some(1),
        &[test(TestStatus::Assertion), test(TestStatus::Passed)]
    ));
    assert!(outcome::agrees(Some(5), &[]));
    // Every test green, the runner failed: something else wrote it.
    assert!(!outcome::agrees(Some(1), &[test(TestStatus::Passed)]));
    // A red test, the runner succeeded.
    assert!(!outcome::agrees(Some(0), &[test(TestStatus::Assertion)]));
    assert!(!outcome::agrees(Some(0), &[test(TestStatus::Errored)]));
}

/// A failure is located where pytest shows it (the last entry of its
/// traceback, its own frames and unittest's hidden), not where the
/// exception was raised inside pytest or the standard library.
#[test]
fn pytest_locates_a_failure_where_it_shows_it() {
    let shown =
        |nodeid: &str, crash: &str, line: u64, message: &str, where_: &str, raised: &str| {
            let mut value = phase(nodeid, "call", "failed", Some((crash, line, message)));
            value["where"] = serde_json::json!([where_, 7]);
            value["raised_at"] = serde_json::json!([raised, 7]);
            value
        };
    let report = pytest_report(
        &[
            "tests/test_x.py::test_raises",
            "tests/test_x.py::T::test_equal",
            "tests/test_x.py::test_helper",
            "tests/test_x.py::test_hidden_helper",
        ],
        vec![
            shown(
                "tests/test_x.py::test_raises",
                "/py/_pytest/raises.py",
                712,
                "Failed: DID NOT RAISE <class 'TypeError'>",
                "tests/test_x.py",
                "/w/tree/tests/test_x.py",
            ),
            shown(
                "tests/test_x.py::T::test_equal",
                "/py/lib/unittest/case.py",
                885,
                "AssertionError: 'A' != 'a'",
                "tests/test_x.py",
                "/w/tree/tests/test_x.py",
            ),
            shown(
                "tests/test_x.py::test_helper",
                "/w/tree/slug.py",
                5,
                "AssertionError",
                "slug.py",
                "/w/tree/slug.py",
            ),
            // A helper with `__tracebackhide__`: shown on the check's line,
            // raised in the helper's file. No red of the check.
            shown(
                "tests/test_x.py::test_hidden_helper",
                "/w/tree/slug.py",
                5,
                "AssertionError",
                "tests/test_x.py",
                "/w/tree/slug.py",
            ),
        ],
    );
    let tests =
        outcome::read_pytest_report(&report, &["tests/test_x.py".to_string()], "/w/tree", TOKEN)
            .unwrap();
    assert_eq!(
        tests.iter().map(|t| t.status).collect::<Vec<_>>(),
        vec![
            TestStatus::Assertion,
            TestStatus::Assertion,
            TestStatus::Failed,
            TestStatus::Failed
        ]
    );
}

// --- Pass 5: the command line, the bounded wire ---------------------------

/// Point 3 of the review: `subprocess` is no refusal in ONE closed form
/// only: `import subprocess`, and `subprocess.run([sys.executable,
/// "<a script the card names>.py", <string literals>])` with
/// `capture_output` and `text` at most. Every other use stays a refusal.
#[test]
fn only_one_closed_form_of_the_command_line_is_let_through() {
    let card = "`python slug.py <text>` prints slugify(text) on one line (the main of slug.py).";
    let check = |body: &str| {
        let proposal = super::Proposal {
            ecosystem: Ecosystem::Pytest,
            files: vec![CheckFile {
                path: "tests/test_cli.py".into(),
                content: format!("import subprocess\nimport sys\n\n\ndef test_prints():\n    out = {body}\n    assert out.stdout.strip() == \"hello-world\"\n"),
            }],
        };
        super::vet::vet(&proposal, card)
    };
    let noted = |decision: &Decision| matches!(decision, Decision::Ask(reasons) if reasons.iter().any(|r| r.rule == super::vet::CLI_RULE));
    let allowed = check("subprocess.run([sys.executable, \"slug.py\", \"Hello World\"], capture_output=True, text=True)");
    assert!(noted(&allowed), "{allowed:?}");
    for (what, body) in [
        ("-c", "subprocess.run([sys.executable, \"-c\", \"print(1)\"], capture_output=True, text=True)"),
        ("a script the card does not name", "subprocess.run([sys.executable, \"other.py\", \"x\"], capture_output=True, text=True)"),
        ("a shell", "subprocess.run(\"python slug.py x\", shell=True, capture_output=True, text=True)"),
        ("shell=True on a list", "subprocess.run([sys.executable, \"slug.py\", \"x\"], shell=True)"),
        ("another interpreter", "subprocess.run([\"bash\", \"-c\", \"echo hello-world\"], capture_output=True, text=True)"),
        ("Popen", "subprocess.Popen([sys.executable, \"slug.py\", \"x\"])"),
        ("check_output", "subprocess.check_output([sys.executable, \"slug.py\", \"x\"])"),
        ("an environment", "subprocess.run([sys.executable, \"slug.py\", \"x\"], env={}, capture_output=True, text=True)"),
        ("a computed argument", "subprocess.run([sys.executable, \"slug.py\", str(1)], capture_output=True, text=True)"),
        ("a path out of the tree", "subprocess.run([sys.executable, \"../slug.py\", \"x\"], capture_output=True, text=True)"),
    ] {
        let decision = check(body);
        assert!(
            matches!(&decision, Decision::Refuse(reasons) if reasons.iter().any(|r| r.rule == "dynamic")),
            "{what}: {decision:?}"
        );
    }
    // An import of another form, or a second use beside the allowed one.
    let proposal = super::Proposal {
        ecosystem: Ecosystem::Pytest,
        files: vec![CheckFile {
            path: "tests/test_cli.py".into(),
            content: "from subprocess import run\nimport sys\n\n\ndef test_prints():\n    out = run([sys.executable, \"slug.py\", \"x\"], capture_output=True, text=True)\n    assert out.stdout.strip() == \"x\"\n".into(),
        }],
    };
    assert!(matches!(
        super::vet::vet(&proposal, card),
        Decision::Refuse(_)
    ));
}

/// Point 3: a check of the command line is no red the app can trust at
/// step 0: refused for a red→green card, before step 0 runs.
#[test]
fn a_check_of_the_command_line_is_refused_for_a_red_green_card() {
    let place = place();
    let store = Store::open(&place.data, &place.folder).unwrap();
    let step = Played {
        runs: all_red,
        calls: std::sync::atomic::AtomicUsize::new(0),
    };
    let proposal = super::Proposal {
        ecosystem: Ecosystem::Pytest,
        files: vec![CheckFile {
            path: "tests/test_cli.py".into(),
            content: "import subprocess\nimport sys\n\n\ndef test_prints():\n    out = subprocess.run([sys.executable, \"slug.py\", \"Hello World\"], capture_output=True, text=True)\n    assert out.stdout.strip() == \"hello-world\"\n".into(),
        }],
    };
    let reply = format!(
        "```subrosa-checks\n{}\n```",
        serde_json::json!({"ecosystem": proposal.ecosystem, "files": proposal.files})
    );
    let mut card = card(CheckKind::RedGreen);
    card.interface = "`python slug.py <text>` prints slugify(text) (the main of slug.py).";
    match super::adopt(&store, &card, &reply, &step) {
        super::Adoption::Refused(reasons) => assert_eq!(reasons[0].rule, "cli", "{reasons:?}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(step.calls.load(std::sync::atomic::Ordering::SeqCst), 0);
}

/// Point 1 of the review: one answer of the project's process is read to a
/// bound; past it, or without an end of line, nothing; what is kept of a
/// value is cut, and the cut said.
#[test]
fn an_answer_is_read_to_a_bound_and_what_is_kept_is_cut() {
    let none = std::time::Duration::ZERO;
    let read = |bytes: &[u8]| {
        super::exec::read_answer_line(&mut std::io::Cursor::new(bytes.to_vec()), 64, none)
    };
    assert_eq!(
        read(b"{\"ok\": 1}\n{\"ok\": 2}\n").as_deref(),
        Some(&b"{\"ok\": 1}\n"[..])
    );
    let long = format!("{{\"ok\": \"{}\"}}\n", "x".repeat(200));
    assert_eq!(read(long.as_bytes()), None);
    assert_eq!(read(b"{\"ok\": 1}"), None);
    let kept = super::exec::kept(&"y".repeat(super::exec::MAX_KEPT + 50));
    assert!(
        kept.ends_with(&format!("(cut at {} characters)", super::exec::MAX_KEPT)),
        "{kept}"
    );
    assert_eq!(super::exec::kept("short"), "short");
}

// --- Pass 6: the author's round, the domain, the seat's model ----------------

fn proved_on(input: &str, builder: &str, rival: &str) -> objection::Contestation {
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

/// The author is told the input and both results, never which is the
/// builder's: the order is the seed's, and no word names a side.
#[test]
fn the_author_never_learns_which_result_is_the_builders() {
    let files = vec![CheckFile {
        path: "tests/test_a.py".into(),
        content: "def test_a():\n    assert slugify('A') == 'a'\n".into(),
    }];
    let judged = proved_on("slugify(\"a_b\")", "\"a-b\"", "\"a_b\"");
    let even = super::answer::question(
        "slugify(text: str) -> str",
        &files,
        Ecosystem::Pytest,
        &judged,
        2,
    );
    let odd = super::answer::question(
        "slugify(text: str) -> str",
        &files,
        Ecosystem::Pytest,
        &judged,
        3,
    );
    for message in [&even, &odd] {
        assert!(
            message.contains("\"a-b\"") && message.contains("\"a_b\""),
            "{message}"
        );
        let lower = message.to_ascii_lowercase();
        assert!(
            !lower.contains("builder") && !lower.contains("rival") && !lower.contains("coder"),
            "{message}"
        );
    }
    let first = |message: &str| {
        message
            .split("One implementation gives: ")
            .nth(1)
            .unwrap()
            .lines()
            .next()
            .unwrap()
            .to_string()
    };
    assert_ne!(first(&even), first(&odd), "the order is the seed's");
    assert!(super::answer::SYSTEM.contains("you are not told which"));
}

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
fn fake_operator(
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

/// The author's reply: a checks block, or one undecided block; anything
/// else unread.
#[test]
fn the_authors_answer_is_a_check_or_the_card_does_not_decide() {
    use super::answer::{read, Answer};
    match read(Some(
        "```subrosa-undecided\n{\"why\": \"the card says nothing of underscores\"}\n```",
    )) {
        Answer::Undecided(why) => assert!(why.contains("underscores")),
        other => panic!("{other:?}"),
    }
    let checks = "```subrosa-checks\n{\"ecosystem\": \"pytest\", \"files\": [{\"path\": \"tests/test_e.py\", \"content\": \"def test_e():\\n    assert slugify('a_b') == 'a-b'\\n\"}]}\n```";
    assert!(matches!(read(Some(checks)), Answer::Check(files) if files.len() == 1));
    assert!(matches!(read(Some("I think so.")), Answer::Unread(_)));
    assert!(matches!(read(None), Answer::Unread(_)));
}

/// Point 2: the input must be in the card's domain, checked by the app on
/// the form received.
#[test]
fn an_input_out_of_the_cards_domain_is_no_proof() {
    use objection::in_domain;
    let py = "slugify(text: str) -> str, in slug.py";
    assert!(in_domain(py, "slugify", &[serde_json::json!("a_b")]).is_ok());
    assert!(in_domain(py, "slugify", &[serde_json::json!(null)]).is_err());
    assert!(in_domain(py, "slugify", &[serde_json::json!(3)]).is_err());
    assert!(in_domain(py, "slugify", &[]).is_err());
    assert!(in_domain(
        py,
        "slugify",
        &[serde_json::json!("a"), serde_json::json!("b")]
    )
    .is_err());
    let js = "export function process(lines: string[]): string[], in src/pipeline.mjs";
    assert!(in_domain(js, "process", &[serde_json::json!(["a", "b"])]).is_ok());
    assert!(in_domain(js, "process", &[serde_json::json!(["a", 1])]).is_err());
    assert!(in_domain(js, "process", &[serde_json::json!("a")]).is_err());
    let optional = "find(name: Optional[str], limit: int = 3)";
    assert!(in_domain(optional, "find", &[serde_json::json!(null)]).is_ok());
    assert!(in_domain(
        optional,
        "find",
        &[serde_json::json!("x"), serde_json::json!(2)]
    )
    .is_ok());
    assert!(in_domain(
        optional,
        "find",
        &[serde_json::json!("x"), serde_json::json!(2.5)]
    )
    .is_err());
    // A name the card writes no signature for: no proof.
    assert!(in_domain(py, "other", &[serde_json::json!("a")]).is_err());
    // A type the app does not read constrains nothing.
    assert!(in_domain("parse(text: Doc)", "parse", &[serde_json::json!({"a": 1})]).is_ok());
}

/// Point 3: a refusal of the seat's model by the operator is said with its
/// cause, and no other model is asked: one request, with the seat's model.
#[test]
fn a_refused_seat_model_is_said_and_no_other_model_is_asked() {
    use std::io::{Read as _, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let kept = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().take(4) {
            let Ok(mut stream) = stream else { break };
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut buffer = vec![0u8; 65536];
            let mut read = 0;
            // The headers, then the body by its length.
            loop {
                let n = stream.read(&mut buffer[read..]).unwrap_or(0);
                if n == 0 {
                    break;
                }
                read += n;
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
            let body = "{\"code\": \"MODEL_ERROR\", \"error\": {\"message\": \"This model is no longer available upstream.\"}}";
            let _ = write!(stream, "HTTP/1.1 400 Bad Request\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
        }
    });
    let seat = objection::CarpeSeat::new(Box::new(move || {
        Some((
            format!("http://127.0.0.1:{port}"),
            "cdm_test_only".to_string(),
        ))
    }));
    let answered = super::ObjectionSeat::contest(&seat, "the message");
    match answered {
        Err(objection::SeatFailure::ModelRefused(cause)) => {
            assert!(
                cause.contains(objection::SEAT_MODEL) && cause.contains("400"),
                "{cause}"
            );
        }
        other => panic!("{other:?}"),
    }
    std::thread::sleep(std::time::Duration::from_millis(200));
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1, "one request, no other model asked: {seen:?}");
    assert!(
        seen[0].contains(&format!("\"model\":\"{}\"", objection::SEAT_MODEL)),
        "{}",
        seen[0]
    );
    assert!(objection::refused_the_model(
        400,
        "{\"code\": \"MODEL_ERROR\"}"
    ));
    assert!(!objection::refused_the_model(500, "MODEL_ERROR"));
    assert!(!objection::refused_the_model(
        400,
        "{\"error\": \"bad input\"}"
    ));
}
