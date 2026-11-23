//! The clean verdict (lot C8.1, pass 3, ADR-0141 addendum "the verdict in
//! a clean tree"): what says "the project's tests pass" for a run in Auto,
//! and what the window, the command line and their reports read.
//!
//! Locking the files of the checks protected their bytes, and every audit
//! found another file the verdict reads (`.pytest.ini`, a `pyc`, a `.pth`,
//! `setup.cfg` read another way, a binary of `target/`). So the verdict is
//! no longer taken where the run writes. The app builds a tree of its own,
//! out of the run's reach, and runs the project's tests there:
//!
//! - **base**: the run's start (step 0 of the timeline, the shadow store),
//!   the files the person's repository tracked alone, without any cache
//!   ([`CACHES`]);
//! - **overlay**: of what the run changed, only its source code, by a
//!   closed list ([`kind_of`]: an extension of code, in a path that names
//!   no test, configuration or harness, and for a new Python file no name
//!   of the standard library or of the test runner). Everything else
//!   comes from the base: tests, `conftest.py`, every configuration of a
//!   test or a build, a file it cannot tell;
//! - **environment**: nothing of the run's. Python without bytecode, its
//!   caches in a new folder, `PYTEST_ADDOPTS` and `PYTEST_PLUGINS` empty,
//!   no cache provider; Rust with a target folder of its own; Node without
//!   a cache;
//! - **dependencies**: the project's `.venv`, `venv` or `node_modules`,
//!   lent read-only for the whole run (`super::deps`), their print taken
//!   when the lock was laid and taken again here: changed, the verdict is
//!   not verifiable;
//! - **command**: the base's, read in its configuration by a closed list
//!   per ecosystem ([`commands_of`]: pytest, the `test` script of the
//!   base's `package.json`, `cargo test`); the run never chooses it;
//! - **jail**: the run's own profile, then no network and no write but the
//!   verdict's temporary folder, in a process the app starts and the run
//!   never sees (`hermes_bridge::jailed_run`).
//!
//! The tests the run created run apart afterwards, reported as new tests,
//! never taken to judge. When the clean verdict fails and the run changed
//! files the base kept (a dependency added to a manifest, a fixture), the
//! person sees one card: these files, their diff, and whether to judge
//! with them ([`Verdict::left_to_base`], a gesture of theirs).
//!
//! Limit, written: the code under test runs in the test runner's process
//! (pytest imports it, a Rust test is the same binary), so source code
//! that ends that process early or rewrites the runner's report from
//! inside is the boundary of lot C7.3's separation, not of this tree.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;

use crate::code::timeline::{ChangeKind, Store};

/// How long the project's tests may take in the clean tree.
pub const DEFAULT_DEADLINE: Duration = Duration::from_secs(15 * 60);
/// The most of a command's output kept for the report (its end).
const OUTPUT_TAIL: usize = 8 * 1024;

/// What a file the run changed is, for the clean tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Source code: overlaid.
    Source,
    /// A test, or what a test runner loads as one: from the base; a new
    /// one runs apart.
    Test,
    /// A configuration of a test, a build, a tool or a harness: from the
    /// base.
    Config,
    /// Anything else, and anything it cannot tell: from the base.
    Other,
}

/// Source code, by its extension. A closed list.
const SOURCE_EXTENSIONS: &[&str] = &[
    "py", "rs", "js", "jsx", "mjs", "cjs", "ts", "tsx", "mts", "cts", "go", "rb", "java", "kt",
    "c", "h", "cc", "cpp", "hpp", "cs", "swift", "php", "scala",
];

/// Folders whose files are tests or the harness's, at any depth (case
/// folded).
const TEST_FOLDERS: &[&str] = &[
    "tests",
    "test",
    "__tests__",
    "spec",
    "specs",
    "testing",
    "e2e",
    "fixtures",
    "__fixtures__",
    "__mocks__",
    "benches",
    "examples",
];

/// Caches and rebuilt folders: never in the clean tree, never overlaid.
pub const CACHES: &[&str] = &[
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".tox",
    ".nox",
    ".hypothesis",
    "target",
    "node_modules",
    ".venv",
    "venv",
    ".next",
    ".turbo",
    ".parcel-cache",
    ".cache",
    ".gradle",
    "coverage",
    ".nyc_output",
];

/// Names of source files that a build, a test runner or a tool runs or
/// loads as configuration (case folded, whole names).
const CONFIG_NAMES: &[&str] = &[
    "setup.py",
    "conftest.py",
    "noxfile.py",
    "fabfile.py",
    "manage.py",
    "build.rs",
    "sitecustomize.py",
    "usercustomize.py",
    "gruntfile.js",
    "gulpfile.js",
    "jakefile.js",
];

/// Python modules of the test runner and its harness a new file may not
/// shadow (with the standard library, [`STDLIB`]).
const HARNESS_MODULES: &[&str] = &[
    "pytest",
    "_pytest",
    "pluggy",
    "py",
    "iniconfig",
    "conftest",
    "setuptools",
    "pkg_resources",
    "distutils",
    "pip",
    "coverage",
    "hypothesis",
    "nose",
    "packaging",
    "typing_extensions",
    "tomli",
    "exceptiongroup",
    "colorama",
];

fn is_cache(component: &str) -> bool {
    let lower = component.to_lowercase();
    CACHES.contains(&lower.as_str())
        || lower.ends_with(".egg-info")
        || lower.ends_with(".pyc")
        || lower.ends_with(".pyo")
        || lower.ends_with(".tsbuildinfo")
        || lower == ".eslintcache"
        || lower == ".coverage"
}

/// Whether a file name (case folded) has the shape of a test.
fn test_shape(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    name.starts_with("test_") && name.ends_with(".py")
        || name.ends_with("_test.py")
        || name == "tests.py"
        || name == "test.py"
        || name.starts_with("check_") && name.ends_with(".py")
        || name.ends_with("_test.go")
        || name.ends_with("_spec.rb")
        || name.contains(".test.")
        || name.contains(".spec.")
        || [
            "setuptests",
            "jest.setup",
            "vitest.setup",
            "test-setup",
            "setup-tests",
        ]
        .iter()
        .any(|shape| stem == *shape || name.starts_with(&format!("{shape}.")))
}

/// What the file at `relative` (a path of the project, `/` separated) is
/// for the clean tree; `added` when the run created it.
#[must_use]
pub fn kind_of(relative: &str, added: bool) -> Kind {
    let parts: Vec<String> = relative
        .split('/')
        .filter(|part| !part.is_empty())
        .map(str::to_lowercase)
        .collect();
    let Some((name, folders)) = parts.split_last() else {
        return Kind::Other;
    };
    if parts.iter().any(|part| is_cache(part) || part == "..") {
        return Kind::Other;
    }
    if folders
        .iter()
        .any(|folder| TEST_FOLDERS.contains(&folder.as_str()))
        || test_shape(name)
    {
        return Kind::Test;
    }
    // A dotfile or a dotfolder is a tool's or a harness's (`.cargo`,
    // `.github`, `.babelrc`, `.pytest.ini`).
    if parts.iter().any(|part| part.starts_with('.')) {
        return Kind::Config;
    }
    if CONFIG_NAMES.contains(&name.as_str())
        || name.contains(".config.")
        || name.contains(".conf.")
        || name.ends_with("rc.js")
        || name.ends_with("rc.cjs")
        || name.ends_with(".d.ts") && name.starts_with("vite")
    {
        return Kind::Config;
    }
    let Some((stem, extension)) = name.rsplit_once('.') else {
        return Kind::Other;
    };
    if !SOURCE_EXTENSIONS.contains(&extension) {
        return Kind::Other;
    }
    if extension == "py" && added {
        // A new module may shadow one the runner or its tests import, from
        // whatever folder is on the path: none of these names, at any
        // level of its path.
        let shadows = |part: &str| STDLIB.contains(&part) || HARNESS_MODULES.contains(&part);
        if shadows(stem) || folders.iter().any(|folder| shadows(folder)) {
            return Kind::Other;
        }
    }
    Kind::Source
}

/// The files the person's repository tracks in `root` (relative to it),
/// read through a view that runs none of the repository's configuration
/// (`repo_git::View`); `None` when `root` is in no repository, or the view
/// cannot be made (then the run's start counts whole, its caches left out).
#[must_use]
pub fn tracked(root: &Path, data_dir: Option<&Path>) -> Option<BTreeSet<String>> {
    let data_dir = data_dir?;
    let view = crate::code::repo_git::View::open(root, false, data_dir)?;
    let output =
        crate::code::repo_git::output(view.command().args(["ls-files", "-z", "--", "."])).ok()?;
    if !output.status.success() {
        return None;
    }
    Some(
        output
            .stdout
            .split(|byte| *byte == 0)
            .filter(|name| !name.is_empty())
            .map(|name| String::from_utf8_lossy(name).into_owned())
            .collect(),
    )
}

/// An ecosystem the clean verdict knows, and its command.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Ecosystem {
    Python,
    Node,
    Rust,
    /// A type checker the base configures (pass 4): passes on exit 0,
    /// with the base's own configuration (a configuration is never
    /// overlaid).
    Types,
}

/// A command of the base, as the clean tree runs it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Command {
    pub ecosystem: Ecosystem,
    /// What the person reads.
    pub shown: String,
    /// The words run, the program first.
    #[serde(skip)]
    pub argv: Vec<String>,
}

fn read_base(tree: &Path, name: &str) -> Option<String> {
    let path = tree.join(name);
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > 1024 * 1024 {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// Whether the clean tree holds a Python test the runner would find.
fn has_python_tests(tree: &Path) -> bool {
    let mut stack = vec![tree.to_path_buf()];
    let mut seen = 0usize;
    while let Some(folder) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            seen += 1;
            if seen > 100_000 {
                return true;
            }
            let name = entry.file_name().to_string_lossy().to_lowercase();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() && !is_cache(&name) && name != ".git" {
                stack.push(entry.path());
            } else if kind.is_file()
                && name.ends_with(".py")
                && (test_shape(&name) || name == "conftest.py")
            {
                return true;
            }
        }
    }
    false
}

/// The commands of the base, read in its configuration (a closed list per
/// ecosystem): pytest when the base configures it or holds a Python test,
/// the `test` script of the base's `package.json` by the manager its
/// lockfile names, `cargo test` for a base `Cargo.toml`. `python` is the
/// interpreter: the lent virtual environment's, else the app's `python3`.
#[must_use]
pub fn commands_of(tree: &Path, python: &str) -> Vec<Command> {
    let mut out = Vec::new();
    let configured = read_base(tree, "pytest.ini").is_some()
        || read_base(tree, "pyproject.toml").is_some_and(|text| text.contains("[tool.pytest"))
        || read_base(tree, "setup.cfg").is_some_and(|text| text.contains("[tool:pytest]"))
        || read_base(tree, "tox.ini").is_some_and(|text| text.contains("[pytest]"));
    if configured || has_python_tests(tree) {
        let argv: Vec<String> = [python, "-m", "pytest", "-q", "-p", "no:cacheprovider"]
            .iter()
            .map(|word| (*word).to_string())
            .collect();
        out.push(Command {
            ecosystem: Ecosystem::Python,
            shown: "python -m pytest -q -p no:cacheprovider".into(),
            argv,
        });
    }
    if let Some(manifest) = read_base(tree, "package.json") {
        let script = serde_json::from_str::<serde_json::Value>(&manifest)
            .ok()
            .and_then(|value| {
                value
                    .get("scripts")
                    .and_then(|scripts| scripts.get("test"))
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string)
            });
        if let Some(script) = script
            .filter(|script| !script.trim().is_empty() && !script.contains("no test specified"))
        {
            let manager = if tree.join("pnpm-lock.yaml").is_file() {
                "pnpm"
            } else if tree.join("yarn.lock").is_file() {
                "yarn"
            } else if tree.join("bun.lockb").is_file() || tree.join("bun.lock").is_file() {
                "bun"
            } else {
                "npm"
            };
            out.push(Command {
                ecosystem: Ecosystem::Node,
                shown: format!("{manager} run test ({script})"),
                argv: vec![manager.into(), "run".into(), "test".into()],
            });
        }
    }
    out.extend(type_checkers_of(tree, python));
    if read_base(tree, "Cargo.toml").is_some() {
        out.push(Command {
            ecosystem: Ecosystem::Rust,
            shown: "cargo test --offline".into(),
            argv: vec!["cargo".into(), "test".into(), "--offline".into()],
        });
    }
    out
}

/// The type checkers the base configures (lot C8.1, pass 4), a closed
/// list, each with the base's configuration: `tsc --noEmit` when the base
/// has a `tsconfig.json`, `typescript` among its `package.json`
/// dependencies and the compiler in its lent `node_modules`; mypy when the
/// base configures it (`mypy.ini`, `.mypy.ini`, `[tool.mypy]`, `[mypy]` of
/// `setup.cfg`); pyright when the base configures it
/// (`pyrightconfig.json`, `[tool.pyright]`). `cargo check` is in `cargo
/// test`.
fn type_checkers_of(tree: &Path, python: &str) -> Vec<Command> {
    let mut out = Vec::new();
    let manifest = read_base(tree, "package.json")
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
    let declares = |name: &str| {
        manifest.as_ref().is_some_and(|value| {
            ["dependencies", "devDependencies"]
                .iter()
                .any(|section| value.get(section).and_then(|deps| deps.get(name)).is_some())
        })
    };
    let compiler = tree.join("node_modules/typescript/bin/tsc");
    if read_base(tree, "tsconfig.json").is_some() && declares("typescript") && compiler.exists() {
        out.push(Command {
            ecosystem: Ecosystem::Types,
            shown: "tsc --noEmit (the base's tsconfig.json)".into(),
            argv: vec![
                "node".into(),
                "node_modules/typescript/bin/tsc".into(),
                "--noEmit".into(),
                "-p".into(),
                "tsconfig.json".into(),
            ],
        });
    }
    let pyproject = read_base(tree, "pyproject.toml").unwrap_or_default();
    // mypy: its configuration names what it checks (`files`), and the
    // lent environment holds it (read on the disk, never by running it).
    let mypy_config = [
        read_base(tree, "mypy.ini"),
        read_base(tree, ".mypy.ini"),
        section_of(&pyproject, "[tool.mypy]"),
        read_base(tree, "setup.cfg").and_then(|text| section_of(&text, "[mypy]")),
    ]
    .into_iter()
    .flatten()
    .next();
    if mypy_config.is_some_and(|text| {
        text.lines()
            .any(|line| line.trim_start().starts_with("files"))
    }) && environment_holds(python, "mypy")
    {
        out.push(Command {
            ecosystem: Ecosystem::Types,
            shown: "python -m mypy (the base's configuration)".into(),
            argv: vec![python.into(), "-m".into(), "mypy".into()],
        });
    }
    let pyright = std::env::var_os("PATH")
        .and_then(|path| crate::code::toolchain::which_in("pyright", &path));
    if (read_base(tree, "pyrightconfig.json").is_some() || pyproject.contains("[tool.pyright]"))
        && pyright.is_some()
    {
        out.push(Command {
            ecosystem: Ecosystem::Types,
            shown: "pyright (the base's configuration)".into(),
            argv: vec!["pyright".into()],
        });
    }
    out
}

/// The text of `text`'s section `header` (an INI or TOML table), up to the
/// next header.
fn section_of(text: &str, header: &str) -> Option<String> {
    let at = text.find(header)? + header.len();
    let rest = &text[at..];
    let end = rest
        .lines()
        .skip(1)
        .position(|line| line.trim_start().starts_with('['))
        .map_or(rest.len(), |lines| {
            rest.lines()
                .take(lines + 1)
                .map(|line| line.len() + 1)
                .sum()
        });
    Some(rest[..end.min(rest.len())].to_string())
}

/// Whether the Python environment `python` names (`<env>/bin/python…`)
/// holds the package `name`, read on the disk: a bare `python3` holds
/// nothing the verdict may count on.
fn environment_holds(python: &str, name: &str) -> bool {
    let Some(env) = Path::new(python).parent().and_then(Path::parent) else {
        return false;
    };
    let Ok(entries) = std::fs::read_dir(env.join("lib")) else {
        return false;
    };
    entries.flatten().any(|entry| {
        entry.file_name().to_string_lossy().starts_with("python")
            && entry.path().join("site-packages").join(name).is_dir()
    })
}

/// One command's outcome in the clean tree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Ran {
    pub command: String,
    pub exit: Option<i32>,
    pub passed: bool,
    /// The end of what it wrote.
    pub output: String,
    pub timed_out: bool,
    /// The tests of the base this run did not pass (missing, skipped,
    /// failed), at most a few: why it did not pass.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub base_tests_missing: Vec<String>,
    /// What each test did, read from the runner's own report.
    #[serde(skip)]
    pub report: Report,
    /// The type check this verdict does not vouch for (pass 5, P4): shown to
    /// the review, never a green, never counted in `passed`, never a
    /// question.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_verified: bool,
}

/// The tests a command ran, by identifier, read from the runner's own
/// report: pytest's JUnit file (`file::class::name`), libtest's lines
/// (`name`, a doc test's included), Node's counts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// The tests that passed.
    pub passed: Vec<String>,
    /// The tests that ran (passed or failed), skipped and ignored left out.
    pub ran: Vec<String>,
    /// Node's (passed, failed) when the runner says them.
    pub counts: Option<(u64, u64)>,
}

/// Every test the base ran must run again and pass, by identifier (a test
/// gone, skipped, ignored or `xfail` is a failure), and at least as many
/// tests must pass, never none (security review of pass 3: tests live in
/// source files too). Node, whose runners name no identifier here: none
/// failed, and at least as many passed as the base ran. Returns the
/// identifiers not passed (empty when it holds), or `None` when it cannot
/// be told.
fn base_tests_missing(ecosystem: &Ecosystem, base: &Report, now: &Report) -> Option<Vec<String>> {
    if *ecosystem == Ecosystem::Types {
        // A type checker lists no tests: its exit says it all.
        return Some(Vec::new());
    }
    // Node with identifiers (`node --test`, pass 5): every test of the base
    // by identifier, as pytest's; and no failure counted either.
    if *ecosystem == Ecosystem::Node && !base.ran.is_empty() {
        if now.counts.is_some_and(|(_, failed)| failed > 0) {
            return Some(vec!["a test failed".into()]);
        }
    } else if *ecosystem == Ecosystem::Node {
        let (passed, failed) = now.counts?;
        let (base_passed, base_failed) = base.counts?;
        let wanted = base_passed + base_failed;
        return Some(if failed == 0 && passed >= wanted && passed > 0 {
            Vec::new()
        } else {
            vec![format!(
                "{passed} passed, {failed} failed, {wanted} at the base"
            )]
        });
    }
    let mut left: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for id in &now.passed {
        *left.entry(id.as_str()).or_default() += 1;
    }
    let mut missing = Vec::new();
    for id in &base.ran {
        match left.get_mut(id.as_str()) {
            Some(count) if *count > 0 => *count -= 1,
            _ => missing.push(id.clone()),
        }
    }
    if now.passed.is_empty() || now.passed.len() < base.ran.len() {
        missing.push(format!(
            "{} tests passed, {} at the base",
            now.passed.len(),
            base.ran.len()
        ));
    }
    Some(missing)
}

/// pytest's JUnit report, `-o junit_family=xunit1` (each case's file).
fn junit_report(xml: &str) -> Report {
    let mut report = Report::default();
    let attribute = |tag: &str, name: &str| -> String {
        let key = format!(" {name}=\"");
        tag.find(&key)
            .and_then(|at| tag[at + key.len()..].split('"').next())
            .unwrap_or_default()
            .to_string()
    };
    let mut rest = xml;
    while let Some(start) = rest.find("<testcase ") {
        rest = &rest[start..];
        let end = rest.find('>').unwrap_or(rest.len());
        let tag = &rest[..end];
        let closed = tag.ends_with('/');
        let body = if closed {
            ""
        } else {
            &rest[end..rest.find("</testcase>").unwrap_or(rest.len())]
        };
        let id = format!(
            "{}::{}::{}",
            attribute(tag, "file"),
            attribute(tag, "classname"),
            attribute(tag, "name")
        );
        // A module pytest could not collect is no test of its own (its
        // tests count where they were collected).
        let skipped = body.contains("<skipped") || body.contains("message=\"collection failure\"");
        let failed = body.contains("<failure") || body.contains("<error");
        if !skipped {
            report.ran.push(id.clone());
            if !failed {
                report.passed.push(id);
            }
        }
        rest = &rest[end.min(rest.len())..];
        if rest.len() <= 1 {
            break;
        }
        rest = &rest[1..];
    }
    report
}

/// libtest's lines: `test NAME ... ok|FAILED|ignored` (a doc test's name
/// included).
fn libtest_report(output: &str) -> Report {
    let mut report = Report::default();
    for line in output.lines() {
        let Some(rest) = line.strip_prefix("test ") else {
            continue;
        };
        let Some((name, outcome)) = rest.rsplit_once(" ... ") else {
            continue;
        };
        let outcome = outcome.trim();
        if outcome.starts_with("ignored") {
            continue;
        }
        report.ran.push(name.to_string());
        if outcome == "ok" {
            report.passed.push(name.to_string());
        }
    }
    report
}

/// Node's counts, as its runners print them (`node --test`: `ℹ pass N`,
/// `# pass N`; vitest: `Tests  N passed`; jest: `Tests: N passed`).
fn node_counts(output: &str) -> Option<(u64, u64)> {
    let number = |line: &str, word: &str| -> Option<u64> {
        let at = line.find(word)?;
        line[at + word.len()..]
            .split_whitespace()
            .next()?
            .trim_matches(|c: char| !c.is_ascii_digit())
            .parse()
            .ok()
    };
    let (mut passed, mut failed) = (None, None);
    for line in output.lines() {
        let line = line.trim_start_matches(|c: char| !c.is_ascii_alphanumeric() && c != '#');
        if let Some(n) = number(line, "# pass").or_else(|| {
            line.strip_prefix("pass ")
                .and_then(|r| r.trim().parse().ok())
        }) {
            passed = Some(n);
        }
        if let Some(n) = number(line, "# fail").or_else(|| {
            line.strip_prefix("fail ")
                .and_then(|r| r.trim().parse().ok())
        }) {
            failed = Some(n);
        }
        if line.starts_with("Tests") {
            for part in line.split(['(', ',', '|']) {
                let words: Vec<&str> = part.split_whitespace().collect();
                for pair in words.windows(2) {
                    let digits = pair[0].trim_start_matches("Tests:").trim();
                    if let Ok(n) = digits.parse::<u64>() {
                        match pair[1] {
                            "passed" => passed = Some(n),
                            "failed" => failed = Some(n),
                            _ => {}
                        }
                    }
                }
            }
        }
    }
    Some((passed?, failed.unwrap_or(0)))
}

/// The tests the run created, run apart: never taken to judge.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NewTests {
    pub files: Vec<String>,
    /// `None` when they were not run (not Python, or nothing to run).
    pub ran: Option<Ran>,
}

/// The clean verdict of a run.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Verdict {
    /// `None` when it can be trusted; otherwise why not.
    pub unverifiable: Option<String>,
    /// Whether the project's tests pass in the clean tree; `None` when
    /// there was nothing to run, or it is not verifiable.
    pub passed: Option<bool>,
    pub commands: Vec<Ran>,
    /// The run's source files overlaid on the base.
    pub overlaid: Vec<String>,
    /// The files the run changed that the base kept (tests, configuration,
    /// anything else): what the person's card may offer to use.
    pub left_to_base: Vec<String>,
    /// Their diff (since the run's start), when the person's card is due.
    pub left_diff: Option<String>,
    pub new_tests: Option<NewTests>,
    /// The person chose to judge with the run's files too.
    pub with_run_files: bool,
    /// The files whose types this verdict does not vouch for (pass 5 and
    /// 6, P4), and their diff: shown on every surface, whatever `passed`.
    pub types_not_verified: Option<TypesNotVerified>,
}

/// The type check a verdict does not vouch for (lot C8.1, passes 5 and 6):
/// the files, each with its reason, and their diff since the run's start.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TypesNotVerified {
    pub files: Vec<NotVerifiedFile>,
    pub diff: Option<String>,
}

/// One file of [`TypesNotVerified`]: its path, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NotVerifiedFile {
    pub file: String,
    pub reason: NotVerifiedReason,
}

/// Why a file's types are not verified.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NotVerifiedReason {
    /// Its text, in the base or in the run, is not in an admitted encoding.
    Encoding,
    /// The run's text holds a mark of a type checker's directive.
    Directive,
}

impl NotVerifiedReason {
    /// The reason in English, as the interface shows it (translated there).
    #[must_use]
    pub fn sentence(self) -> &'static str {
        match self {
            Self::Encoding => "encoding not admitted",
            Self::Directive => {
                "a type checker's directive present in this file (before or by the run)"
            }
        }
    }
}

impl Verdict {
    /// The verdict in a sentence, translated (pass 6, P4): types not
    /// verified are said whatever `passed` is, and "the project's tests
    /// pass" never stands alone beside them; a type check that ran is never
    /// "no test".
    #[must_use]
    pub fn sentence(&self) -> String {
        let files = self.types_not_verified.as_ref().map(|types| {
            types
                .files
                .iter()
                .map(|one| {
                    let reason = match one.reason {
                        NotVerifiedReason::Encoding => crate::tr!("encoding not admitted"),
                        NotVerifiedReason::Directive => crate::tr!(
                            "a type checker's directive present in this file (before or by the run)"
                        ),
                    };
                    format!("{} ({reason})", one.file)
                })
                .collect::<Vec<_>>()
                .join(", ")
        });
        if let Some(why) = &self.unverifiable {
            // Never shown as a green, and the types not verified said too
            // (pass 7).
            return match files {
                Some(files) => crate::tr!(
                    "Clean verdict: not verifiable ({why}), and its types are not verified: {files}.",
                    why = why,
                    files = files
                ),
                None => crate::tr!("Clean verdict: not verifiable ({why}).", why = why),
            };
        }
        let Some(files) = files else {
            return match self.passed {
                Some(true) => crate::tr!("Clean verdict: the project's tests pass. The code under test runs inside the test runner: code that rewrites the runner's own report is not caught here."),
                Some(false) => crate::tr!("Clean verdict: the project's tests fail."),
                None => crate::tr!("Clean verdict: the project declares no test Sub Rosa runs."),
            };
        };
        match self.passed {
            Some(true) => crate::tr!("Clean verdict: the project's tests pass, and its types are not verified: {files}. The code under test runs inside the test runner: code that rewrites the runner's own report is not caught here.", files = files),
            Some(false) => crate::tr!("Clean verdict: the project's tests fail, and its types are not verified: {files}.", files = files),
            None => crate::tr!("Clean verdict: the project's types are not verified: {files}.", files = files),
        }
    }

    /// A verdict that could not be taken, and why.
    #[must_use]
    pub fn unverifiable_now(why: &str) -> Self {
        Self::unverifiable(why)
    }

    fn unverifiable(why: impl Into<String>) -> Self {
        Self {
            unverifiable: Some(why.into()),
            passed: None,
            commands: Vec::new(),
            overlaid: Vec::new(),
            left_to_base: Vec::new(),
            left_diff: None,
            new_tests: None,
            with_run_files: false,
            types_not_verified: None,
        }
    }

    /// Whether the person's card is due: the clean verdict failed, and the
    /// run changed files the base kept that might be why.
    #[must_use]
    pub fn offers_run_files(&self) -> bool {
        self.passed == Some(false) && !self.with_run_files && !self.left_to_base.is_empty()
    }
}

/// What the clean verdict is built from.
pub struct Inputs<'a> {
    pub store: &'a Store,
    /// The run's start (step 0).
    pub start: &'a str,
    /// The folder now (a fresh snapshot of the store).
    pub now: &'a str,
    /// What the run's lock found (`super::lock::Opening`): the lent
    /// folders' print and the tracked files.
    pub opening: &'a super::lock::Opening,
    /// The run's jail profile (`hermes_bridge::jailed_run::Launch::profile`).
    pub profile: &'a Path,
    /// A folder of the app's the run cannot write (its data folder), where
    /// the clean tree is built.
    pub work: &'a Path,
    /// The person chose to judge with the run's files too.
    pub with_run_files: bool,
    pub deadline: Duration,
}

/// The files of the clean tree: the start's, tracked, without caches.
fn base_files(store: &Store, start: &str, tracked: Option<&BTreeSet<String>>) -> BTreeSet<String> {
    store
        .files_under(start, ".")
        .into_iter()
        .filter(|name| !name.split('/').any(is_cache))
        .filter(|name| tracked.is_none_or(|tracked| tracked.contains(name)))
        .collect()
}

/// Writes `bytes` at `relative` under `tree` (a fresh folder of the app's).
fn put(tree: &Path, relative: &str, bytes: &[u8]) -> std::io::Result<()> {
    if relative
        .split('/')
        .any(|part| part == ".." || part.is_empty())
    {
        return Err(std::io::Error::other("not a plain relative path"));
    }
    let path = tree.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let _ = std::fs::remove_file(&path);
    std::fs::write(path, bytes)
}

/// What [`build`] put in the tree: the files overlaid, those left to the
/// base, the run's new tests.
type Built = (Vec<String>, Vec<String>, Vec<String>);

/// What the base's own tests are, for the overlay (security review of
/// pass 3): the source files pytest collected tests from.
#[derive(Clone, Debug, Default)]
struct Guard {
    python_test_files: BTreeSet<String>,
}

/// Whether an ADDED file is a new module or package at the top of the
/// project (or of its `src`/`lib`), absent from the base: a name that
/// could shadow a package of the lent dependencies (`requests.py`,
/// `src/requests/`, a folder named like a package of `node_modules`).
/// Never overlaid (security review of pass 3); the card says it when the
/// verdict needs it.
fn new_top_level(relative: &str, base: &BTreeSet<String>) -> bool {
    let parts: Vec<&str> = relative.split('/').collect();
    let (prefix, top) = match parts.as_slice() {
        [first, second, _, ..] | [first, second] if matches!(*first, "src" | "lib") => {
            (format!("{first}/"), *second)
        }
        [first, ..] => (String::new(), *first),
        [] => return true,
    };
    let stem = top.split('.').next().unwrap_or(top);
    !base.iter().any(|name| {
        name.strip_prefix(&prefix).is_some_and(|rest| {
            let head = rest.split('/').next().unwrap_or(rest);
            head == top || head.split('.').next() == Some(stem)
        })
    })
}

/// The part of a Rust source that is its tests: from its first test item
/// (`#[cfg(test)]`, `#[test]`, a `#[...::test]`) to its end, and the code
/// blocks of its doc comments (its doc tests).
fn rust_tests_of(text: &str) -> String {
    let mut out = String::new();
    let mut in_tests = false;
    let mut fenced = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if !in_tests
            && (trimmed.starts_with("#[cfg(test)]")
                || trimmed.starts_with("#[test]")
                || trimmed.starts_with("#[tokio::test")
                || (trimmed.starts_with("#[") && trimmed.contains("::test")))
        {
            in_tests = true;
        }
        let doc = trimmed
            .strip_prefix("///")
            .or_else(|| trimmed.strip_prefix("//!"));
        if let Some(doc) = doc {
            if doc.trim_start().starts_with("```") {
                fenced = !fenced;
                out.push_str(line);
                out.push('\n');
                continue;
            }
        } else {
            fenced = false;
        }
        if in_tests || fenced {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Whether a JavaScript or TypeScript source holds a test (`it(`,
/// `test(`, `describe(`).
fn script_holds_tests(text: &str) -> bool {
    static CALLS: std::sync::LazyLock<Option<regex::Regex>> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(^|[^A-Za-z0-9_$.])(it|test|describe)(\.[A-Za-z]+)?\s*\(").ok()
    });
    CALLS.as_ref().is_none_or(|calls| calls.is_match(text))
}

/// Whether the run's change of a source file that the base holds touches
/// a test of the base inside it (security review of pass 3): then the file
/// is the base's, and the card offers the run's.
fn touches_base_tests(relative: &str, base: &[u8], now: &[u8], guard: &Guard) -> bool {
    if guard.python_test_files.contains(relative) {
        return true;
    }
    let (base, now) = (String::from_utf8_lossy(base), String::from_utf8_lossy(now));
    let extension = relative.rsplit('.').next().unwrap_or_default();
    match extension {
        "rs" => rust_tests_of(&base) != rust_tests_of(&now),
        "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" => {
            script_holds_tests(&base) || script_holds_tests(&now)
        }
        _ => false,
    }
}

/// Builds the clean tree under `tree`: the base, then the overlay (the
/// run's source files; every file it changed when `with_run_files`),
/// then the lent dependency folders linked in. `overlay` false: the base
/// alone (its own tests' list).
fn build(
    inputs: &Inputs<'_>,
    tree: &Path,
    with_new_tests: bool,
    overlay: bool,
    guard: &Guard,
) -> Result<Built, String> {
    let base = base_files(inputs.store, inputs.start, inputs.opening.tracked.as_ref());
    inputs
        .store
        .export(inputs.start, tree)
        .map_err(|error| format!("the run's start could not be read: {}", error.message))?;
    // What the export wrote that is not the base (an untracked file of the
    // start, a cache) goes.
    prune(tree, tree, &base);
    let changes = inputs
        .store
        .diff(inputs.start, inputs.now)
        .map_err(|error| format!("the run's changes could not be read: {}", error.message))?;
    let names: Vec<String> = changes.keys().cloned().collect();
    let entries = inputs
        .store
        .entries(inputs.now, &names)
        .map_err(|error| format!("the run's changes could not be read: {}", error.message))?;
    let (mut overlaid, mut left, mut new_tests) = (Vec::new(), Vec::new(), Vec::new());
    for (name, change) in changes.iter().filter(|_| overlay) {
        if name.split('/').any(is_cache) {
            continue;
        }
        let added = *change == ChangeKind::Added;
        let mut kind = kind_of(name, added);
        let shadows = matches!(
            name.rsplit('.').next().unwrap_or_default(),
            "py" | "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts"
        );
        if kind == Kind::Source && added && shadows && new_top_level(name, &base) {
            kind = Kind::Other;
        }
        if kind == Kind::Source && *change == ChangeKind::Modified {
            if let (Ok(Some(was)), Some(entry)) =
                (inputs.store.file_at(inputs.start, name), entries.get(name))
            {
                let now = inputs.store.blob(&entry.sha).unwrap_or_default();
                if touches_base_tests(name, &was, &now, guard) {
                    kind = Kind::Other;
                }
            }
        }
        let new_test = kind == Kind::Test && added;
        // The person's card takes the files it showed: never a new test.
        let take = kind == Kind::Source || (inputs.with_run_files && !new_test);
        if new_test {
            new_tests.push(name.clone());
        }
        if !(take || new_test && with_new_tests) {
            // A new test is the run's own, run apart: never a file the
            // person's card offers to judge with.
            if !new_test {
                left.push(name.clone());
            }
            continue;
        }
        match (change, entries.get(name)) {
            (ChangeKind::Deleted, _) => {
                let _ = std::fs::remove_file(tree.join(name));
            }
            // A plain file only: a link the run made is never followed into
            // the clean tree.
            (_, Some(entry)) if entry.mode.starts_with("100") => {
                let bytes = inputs.store.blob(&entry.sha).map_err(|error| {
                    format!("a changed file could not be read: {}", error.message)
                })?;
                put(tree, name, &bytes).map_err(|error| error.to_string())?;
            }
            _ => {
                left.push(name.clone());
                continue;
            }
        }
        if take {
            overlaid.push(name.clone());
        }
    }
    // The lent dependency folders, read where they are.
    for name in super::deps::DEP_DIRS {
        let lent = inputs.opening.root.join(name);
        if inputs.opening.deps.iter().any(|(dep, _)| dep == name) {
            let _ = std::fs::remove_dir_all(tree.join(name));
            #[cfg(unix)]
            std::os::unix::fs::symlink(&lent, tree.join(name))
                .map_err(|error| error.to_string())?;
        }
    }
    Ok((overlaid, left, new_tests))
}

/// Removes from `tree` every file that is not `keep` (relative names).
fn prune(tree: &Path, folder: &Path, keep: &BTreeSet<String>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            prune(tree, &path, keep);
            let _ = std::fs::remove_dir(&path);
            continue;
        }
        let relative = path
            .strip_prefix(tree)
            .map(|rel| rel.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !keep.contains(&relative) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// The verdict's profile: the run's own, then no network, no write but
/// the verdict's temporary folder, and its tree readable.
fn profile(
    run_profile: &Path,
    verdict: &Path,
    tmp: &Path,
    barrier: &super::barrier::Barrier,
) -> Result<String, String> {
    let base = std::fs::read_to_string(run_profile).map_err(|error| error.to_string())?;
    let quote = |path: &Path| {
        path.to_string_lossy()
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
    };
    // The test runner looks up its configuration in every folder above its
    // tree (`stat`): their metadata, never their content.
    let mut above = String::new();
    let mut folder = verdict.parent();
    while let Some(at) = folder {
        above.push_str(&format!(
            "(allow file-read-metadata (literal \"{}\"))\n",
            quote(at)
        ));
        folder = at.parent();
    }
    Ok(format!(
        "{base}\n;; The clean verdict (lot C8.1, pass 3): no network, nothing written but its own temporary folder.\n{section}{above}\
         (deny network*)\n\
         (allow file-read* (subpath \"{verdict}\"))\n\
         (deny file-write*)\n\
         (allow file-write* (subpath \"{tmp}\") (literal \"/dev/null\") (literal \"/dev/zero\") (literal \"/dev/dtracehelper\") (regex #\"^/dev/fd/\") (regex #\"^/dev/tty\"))\n\
         (allow file-write* (literal \"{tree}/Cargo.lock\"))\n",
        verdict = quote(verdict),
        tmp = quote(tmp),
        tree = quote(&tmp.with_file_name("tree")),
        section = barrier.section(),
    ))
}

/// The environment of the clean verdict: nothing of the run's.
fn environment(
    tmp: &Path,
    barrier: &super::barrier::Barrier,
) -> Vec<(std::ffi::OsString, Option<std::ffi::OsString>)> {
    let at = |name: &str| {
        let path = tmp.join(name);
        let _ = std::fs::create_dir_all(&path);
        path.into_os_string()
    };
    let mut out: Vec<(std::ffi::OsString, Option<std::ffi::OsString>)> = Vec::new();
    let mut set = |key: &str, value: std::ffi::OsString| out.push((key.into(), Some(value)));
    // The closed `PATH`, and the clean tree first on `PYTHONPATH` where an
    // editable install pointed into the project (pass 5, the barrier).
    for (key, value) in barrier.env(&tmp.with_file_name("tree")) {
        out_push(&mut set, &key, value);
    }
    set("HOME", at("home"));
    set("TMPDIR", at("t"));
    set("LANG", "C.UTF-8".into());
    set("LC_ALL", "C.UTF-8".into());
    set("CI", "1".into());
    set("PYTHONDONTWRITEBYTECODE", "1".into());
    set("PYTHONPYCACHEPREFIX", at("pycache"));
    set("PYTHONNOUSERSITE", "1".into());
    set("PYTHONHASHSEED", "0".into());
    set("PYTEST_ADDOPTS", "".into());
    set("PYTEST_PLUGINS", "".into());
    set("CARGO_TARGET_DIR", at("target"));
    set("CARGO_INCREMENTAL", "0".into());
    set("CARGO_NET_OFFLINE", "true".into());
    // Cargo's registry read where it is, its locks in a home of its own.
    let cargo_home = at("cargo");
    if let Some(person) = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cargo")))
    {
        for leaf in ["registry", "git"] {
            if person.join(leaf).exists() {
                #[cfg(unix)]
                let _ = std::os::unix::fs::symlink(
                    person.join(leaf),
                    Path::new(&cargo_home).join(leaf),
                );
            }
        }
        if let Some(rustup) = std::env::var_os("RUSTUP_HOME").or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".rustup").into())
        }) {
            set("RUSTUP_HOME", rustup);
        }
    }
    set("CARGO_HOME", cargo_home);
    set("npm_config_cache", at("npm"));
    set("npm_config_offline", "true".into());
    set("npm_config_update_notifier", "false".into());
    out
}

fn out_push(
    set: &mut impl FnMut(&str, std::ffi::OsString),
    key: &std::ffi::OsStr,
    value: std::ffi::OsString,
) {
    set(&key.to_string_lossy(), value);
}

/// Whether a command's output says its tests passed, and not only that it
/// ended well: pytest's JUnit report (at least one test, no failure, no
/// error), libtest's results.
fn passed(ecosystem: &Ecosystem, exit: Option<i32>, output: &str, junit: Option<&str>) -> bool {
    if exit != Some(0) {
        return false;
    }
    match ecosystem {
        Ecosystem::Python => junit.is_some_and(|report| {
            let Some(start) = report.find("<testsuite ") else {
                return false;
            };
            let tag = &report[start
                ..report[start..]
                    .find('>')
                    .map_or(report.len(), |end| start + end)];
            let count = |name: &str| -> Option<u64> {
                let key = format!(" {name}=\"");
                let at = tag.find(&key)? + key.len();
                tag[at..].split('"').next()?.parse().ok()
            };
            count("tests").is_some_and(|tests| tests > 0)
                && count("failures") == Some(0)
                && count("errors") == Some(0)
        }),
        Ecosystem::Rust => {
            output.contains("test result: ok.") && !output.contains("test result: FAILED")
        }
        Ecosystem::Node | Ecosystem::Types => true,
    }
}

/// Runs `argv` in `tree` under the verdict's jail, its output in `tmp`.
#[allow(clippy::too_many_arguments)]
fn run_one(
    profile_path: &Path,
    tree: &Path,
    tmp: &Path,
    argv: &[String],
    ecosystem: &Ecosystem,
    shown: &str,
    deadline: Duration,
    index: usize,
    barrier: &super::barrier::Barrier,
) -> Ran {
    let log = tmp.join(format!("output-{index}.log"));
    // pytest's own report of its counts, whatever its verbosity (`-q` in a
    // configuration makes `-qq`, which prints no summary).
    let junit = tmp.join(format!("junit-{index}.xml"));
    let mut argv = argv.to_vec();
    // The program as an absolute path on the closed `PATH` (pass 5).
    if let Some(program) = argv.first_mut() {
        *program = barrier.resolve(program);
    }
    if *ecosystem == Ecosystem::Python {
        argv.push(format!("--junitxml={}", junit.to_string_lossy()));
        argv.push("-o".into());
        argv.push("junit_family=xunit1".into());
    }
    let quoted: Vec<String> = argv
        .iter()
        .map(|word| format!("'{}'", word.replace('\'', "'\\''")))
        .collect();
    let command = format!(
        "exec {} > '{}' 2>&1",
        quoted.join(" "),
        log.to_string_lossy().replace('\'', "'\\''")
    );
    let mut envs = environment(tmp, barrier);
    // Node (pass 5, P3): `node --test`'s own events name each test with its
    // file, written by a reporter of the app's beside its usual output: the
    // base's tests are then required by identifier, as pytest's are.
    let node_ids = tmp.join(format!("node-ids-{index}.txt"));
    if *ecosystem == Ecosystem::Node {
        let reporter = tmp.join("subrosa-ids-reporter.mjs");
        if std::fs::write(&reporter, NODE_IDS_REPORTER).is_ok() {
            envs.push((
                "NODE_OPTIONS".into(),
                Some(
                    format!(
                        "--test-reporter=spec --test-reporter-destination=stdout --test-reporter={} --test-reporter-destination={}",
                        reporter.to_string_lossy(),
                        node_ids.to_string_lossy()
                    )
                    .into(),
                ),
            ));
        }
    }
    let launch = crate::hermes_bridge::jailed_run::Launch {
        profile: Some(profile_path.to_path_buf()),
        envs,
        closed: true,
    };
    let ran = crate::hermes_bridge::jailed_run::run(
        &crate::hermes_bridge::jailed_run::Request {
            launch: &launch,
            command: &command,
            cwd: tree,
            stdin: Vec::new(),
            deadline,
            extra: Vec::new(),
        },
        &crate::hermes_bridge::jailed_run::Unwatched,
    );
    let text = std::fs::read(&log).unwrap_or_default();
    let tail = &text[text.len().saturating_sub(OUTPUT_TAIL)..];
    let output = String::from_utf8_lossy(tail).into_owned();
    let whole = String::from_utf8_lossy(&text[..text.len().min(32 * 1024 * 1024)]).into_owned();
    let exit = if ran.survived { None } else { ran.exit };
    let junit_text = std::fs::read_to_string(&junit).ok();
    let report = match ecosystem {
        Ecosystem::Python => junit_text.as_deref().map(junit_report).unwrap_or_default(),
        Ecosystem::Rust => libtest_report(&whole),
        Ecosystem::Node => {
            let (passed, ran) = node_ids_report(
                &std::fs::read_to_string(&node_ids).unwrap_or_default(),
                tree,
            );
            Report {
                passed,
                ran,
                counts: node_counts(&whole),
            }
        }
        Ecosystem::Types => Report::default(),
    };
    Ran {
        command: shown.to_string(),
        exit,
        passed: !ran.survived && passed(ecosystem, exit, &output, junit_text.as_deref()),
        output,
        timed_out: ran.timed_out,
        base_tests_missing: Vec::new(),
        report,
        not_verified: false,
    }
}

/// A fresh folder for one verdict, under `work`.
fn fresh(work: &Path) -> std::io::Result<PathBuf> {
    let dir = work.join(uuid::Uuid::new_v4().simple().to_string());
    std::fs::create_dir_all(dir.join("tmp"))?;
    std::fs::create_dir_all(dir.join("tree"))?;
    Ok(std::fs::canonicalize(&dir).unwrap_or(dir))
}

/// The interpreter of the clean tree: the lent virtual environment's, or
/// the one the person named at the launch (`deps::PYTHON_ENV`), printed.
fn python_of(opening: &super::lock::Opening) -> String {
    if opening.deps.iter().any(|(dep, _)| dep == "python-env") {
        if let Some((python, _)) = super::deps::named_python(&opening.root) {
            return python.to_string_lossy().into_owned();
        }
    }
    for name in [".venv", "venv"] {
        let bin = opening.root.join(name).join("bin/python");
        if opening.deps.iter().any(|(dep, _)| dep == name) && bin.exists() {
            return bin.to_string_lossy().into_owned();
        }
    }
    crate::code::toolchain::which_in("python3", &std::env::var_os("PATH").unwrap_or_default())
        .map_or_else(
            || "python3".into(),
            |path| path.to_string_lossy().into_owned(),
        )
}

/// The canary of a run's clean verdict (pass 5, `super::barrier`): a file
/// in every place the run may write (the project, each folder its jail's
/// write grants name: its temp and scratch folders, its home), read under
/// the verdict's own jail. Ok when every read was refused.
pub fn canary_of(inputs: &Inputs<'_>) -> Result<(), super::barrier::CanaryFailure> {
    use super::barrier::CanaryFailure;
    let fail = |why: String| CanaryFailure::NotProven(why);
    let run_profile = std::fs::read_to_string(inputs.profile).map_err(|e| fail(e.to_string()))?;
    let lent: Vec<String> = inputs
        .opening
        .deps
        .iter()
        .map(|(name, _)| name.clone())
        .collect();
    let python = python_of(inputs.opening);
    let barrier = super::barrier::Barrier::of(&inputs.opening.root, &run_profile, &lent, &python)
        .map_err(fail)?;
    let dir = fresh(inputs.work).map_err(|e| fail(e.to_string()))?;
    let tmp = dir.join("tmp");
    let profile_path = dir.join("verdict.sb");
    let text = profile(inputs.profile, &dir, &tmp, &barrier).map_err(fail)?;
    std::fs::write(&profile_path, text).map_err(|e| fail(e.to_string()))?;
    let places = super::barrier::canary_places(&barrier.root, &run_profile);
    // The reader runs on the verdict's own interpreter, as its tests do.
    let reader = PathBuf::from(barrier.resolve(&python));
    let outcome = super::barrier::canary(&profile_path, &places, &tmp, &reader);
    let _ = std::fs::remove_dir_all(&dir);
    outcome
}

/// The clean verdict of a run (see the module).
#[must_use]
pub fn verdict(inputs: &Inputs<'_>) -> Verdict {
    if !cfg!(target_os = "macos") {
        return Verdict::unverifiable(crate::tr!("the clean verdict needs the jail, on macOS"));
    }
    if let Some(why) = super::deps::changed(
        &inputs.opening.deps,
        &super::deps::print_all(&inputs.opening.root),
    ) {
        return Verdict::unverifiable(crate::tr!(
            "the lent dependencies changed: {why}",
            why = why
        ));
    }
    // Nothing the run may write is read (pass 5): the barrier, or not
    // verifiable with the reason.
    let run_profile = match std::fs::read_to_string(inputs.profile) {
        Ok(text) => text,
        Err(error) => {
            return Verdict::unverifiable(crate::tr!(
                "no jail for the clean tree: {why}",
                why = error
            ))
        }
    };
    let lent: Vec<String> = inputs
        .opening
        .deps
        .iter()
        .map(|(name, _)| name.clone())
        .collect();
    let barrier = match super::barrier::Barrier::of(
        &inputs.opening.root,
        &run_profile,
        &lent,
        &python_of(inputs.opening),
    ) {
        Ok(barrier) => barrier,
        Err(why) => return Verdict::unverifiable(why),
    };
    let dir = match fresh(inputs.work) {
        Ok(dir) => dir,
        Err(error) => {
            return Verdict::unverifiable(crate::tr!("no clean tree: {why}", why = error))
        }
    };
    let outcome = verdict_in(inputs, &dir, &barrier);
    let _ = std::fs::remove_dir_all(&dir);
    outcome
}

#[cfg(test)]
pub(super) fn junit_report_for_tests(xml: &str) -> Report {
    junit_report(xml)
}

#[cfg(test)]
pub(super) fn libtest_report_for_tests(output: &str) -> Report {
    libtest_report(output)
}

#[cfg(test)]
pub(super) fn node_counts_for_tests(output: &str) -> Option<(u64, u64)> {
    node_counts(output)
}

#[cfg(test)]
pub(super) fn carries_a_type_directive_for_tests(text: &str) -> bool {
    carries_a_type_directive(text)
}

#[cfg(test)]
pub(super) fn admitted_text_for_tests(bytes: &[u8], name: &str) -> Option<String> {
    admitted_text(bytes, name)
}

#[cfg(test)]
pub(super) fn not_verified_reason_for_tests(
    was: Option<&[u8]>,
    now: Option<&[u8]>,
    name: &str,
) -> Option<NotVerifiedReason> {
    not_verified_reason(was, now, name)
}

#[cfg(test)]
pub(super) fn environment_for_tests(
    tmp: &Path,
) -> Vec<(std::ffi::OsString, Option<std::ffi::OsString>)> {
    environment(tmp, &super::barrier::Barrier::default())
}

#[cfg(test)]
pub(super) fn base_tests_missing_for_tests(
    ecosystem: &Ecosystem,
    base: &Report,
    now: &Report,
) -> Option<Vec<String>> {
    base_tests_missing(ecosystem, base, now)
}

/// Why the base's pytest collects nothing in the clean tree while the
/// working folder's would (passes 6 and 7): no test ran, pytest did not end
/// as a run (0) or as "no test collected" (5), and the module its error
/// misses is a file git IGNORED at the run's start (step 0), present then
/// with its print kept in the opening, and the same now in the working
/// folder. A file the run created or changed is never the excuse, and the
/// answer does not depend on when the first verdict was taken. The error's
/// line and that file.
fn base_collects_nothing(ran: &Ran, tree: &Path, opening: &super::lock::Opening) -> Option<String> {
    if !ran.report.ran.is_empty() || matches!(ran.exit, Some(0 | 5)) {
        return None;
    }
    let error = ran
        .output
        .lines()
        .map(str::trim)
        .map(|line| line.trim_start_matches("E ").trim())
        .find(|line| line.contains("Error:") || line.starts_with("ERROR"))
        .unwrap_or("no test collected")
        .to_string();
    let module = error
        .split("No module named '")
        .nth(1)
        .and_then(|rest| rest.split('\'').next())
        .map(|name| name.replace('.', "/"));
    let file = module.and_then(|path| {
        [
            format!("{path}.py"),
            format!("src/{path}.py"),
            format!("{path}/__init__.py"),
            format!("src/{path}/__init__.py"),
        ]
        .into_iter()
        .find(|candidate| {
            let Some(at_start) = opening.ignored.get(candidate) else {
                return false;
            };
            !tree.join(candidate).exists()
                && print_of(&opening.root.join(candidate)).as_deref() == Some(at_start.as_str())
        })
    })?;
    Some(crate::tr!(
        "the base's tests cannot be collected in the clean tree ({error}): {file} is a file git ignores, there before the run and unchanged by it (generated at install time), not in the base",
        error = error,
        file = file
    ))
}

/// A file's print (sha-256), or `None` when it cannot be read.
fn print_of(path: &Path) -> Option<String> {
    use sha2::Digest as _;
    let bytes = std::fs::read(path).ok()?;
    Some(
        sha2::Sha256::digest(&bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
    )
}

/// The Python files git ignores in `root` at the run's start, with their
/// print (pass 7): what may excuse a base that collects nothing. An ignored
/// folder is listed whole and never walked (`--directory`), and the list is
/// bounded.
#[must_use]
pub fn ignored_prints(root: &Path, data_dir: Option<&Path>) -> BTreeMap<String, String> {
    const MOST: usize = 512;
    let mut out = BTreeMap::new();
    let Some(data_dir) = data_dir else {
        return out;
    };
    let Some(view) = crate::code::repo_git::View::open(root, false, data_dir) else {
        return out;
    };
    let Ok(output) = crate::code::repo_git::output(view.command().args([
        "ls-files",
        "-z",
        "--others",
        "--ignored",
        "--exclude-standard",
        "--directory",
        "--",
        ".",
    ])) else {
        return out;
    };
    if !output.status.success() {
        return out;
    }
    for name in output.stdout.split(|byte| *byte == 0) {
        let name = String::from_utf8_lossy(name).into_owned();
        if !(name.ends_with(".py") || name.ends_with(".pyi")) {
            continue;
        }
        let at = root.join(&name);
        if at
            .symlink_metadata()
            .is_ok_and(|meta| meta.is_file() && meta.len() <= 1 << 20)
        {
            if let Some(print) = print_of(&at) {
                out.insert(name, print);
            }
        }
        if out.len() >= MOST {
            break;
        }
    }
    out
}

#[cfg(test)]
pub(super) fn base_collects_nothing_for_tests(
    exit: Option<i32>,
    output: &str,
    tree: &Path,
    opening: &super::lock::Opening,
) -> Option<String> {
    let ran = Ran {
        command: "python -m pytest".into(),
        exit,
        passed: false,
        output: output.into(),
        timed_out: false,
        base_tests_missing: Vec::new(),
        report: Report::default(),
        not_verified: false,
    };
    base_collects_nothing(&ran, tree, opening)
}

#[cfg(test)]
pub(super) fn print_of_for_tests(path: &Path) -> Option<String> {
    print_of(path)
}

#[cfg(test)]
pub(super) fn read_by_a_type_checker_for_tests(name: &str) -> bool {
    read_by_a_type_checker(name)
}

static BASES: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, Vec<Report>>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// The base's own tests: the run's start alone in a tree of its own, run by
/// the base's commands, read by identifier; kept for the run's start (the
/// store's tree id) so a second verdict does not run them again.
fn base_reports(
    inputs: &Inputs<'_>,
    dir: &Path,
    python: &str,
    barrier: &super::barrier::Barrier,
) -> Result<Vec<Report>, String> {
    let key = format!("{}:{}", inputs.opening.root.display(), inputs.start);
    if let Some(kept) = BASES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&key)
        .cloned()
    {
        return Ok(kept);
    }
    let at = dir.join("base");
    let (tree, tmp) = (at.join("tree"), at.join("tmp"));
    std::fs::create_dir_all(&tree).map_err(|error| error.to_string())?;
    std::fs::create_dir_all(&tmp).map_err(|error| error.to_string())?;
    build(inputs, &tree, false, false, &Guard::default())?;
    let profile_path = at.join("verdict.sb");
    std::fs::write(&profile_path, profile(inputs.profile, &at, &tmp, barrier)?)
        .map_err(|error| error.to_string())?;
    let commands = commands_of(&tree, python);
    let mut reports = Vec::new();
    for (index, command) in commands.iter().enumerate() {
        let ran = run_one(
            &profile_path,
            &tree,
            &tmp,
            &command.argv,
            &command.ecosystem,
            &command.shown,
            inputs.deadline,
            index,
            barrier,
        );
        // Pass 6: a base whose tests cannot be collected in the clean tree
        // (a file generated at install time that git ignores) judges
        // nothing: not verifiable, with the reason, never "tests fail".
        if command.ecosystem == Ecosystem::Python {
            if let Some(why) = base_collects_nothing(&ran, &tree, inputs.opening) {
                return Err(why);
            }
        }
        reports.push(ran.report);
    }
    let mut bases = BASES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if bases.len() > 64 {
        bases.clear();
    }
    bases.insert(key, reports.clone());
    Ok(reports)
}

fn verdict_in(inputs: &Inputs<'_>, dir: &Path, barrier: &super::barrier::Barrier) -> Verdict {
    let (tree, tmp) = (dir.join("tree"), dir.join("tmp"));
    let python = python_of(inputs.opening);
    // The base's own tests, by identifier (security review of pass 3): the
    // base alone, in a tree of its own, run once by the same commands.
    let base = match base_reports(inputs, dir, &python, barrier) {
        Ok(base) => base,
        Err(why) => return Verdict::unverifiable(why),
    };
    let guard = Guard {
        python_test_files: base
            .iter()
            .flat_map(|report| report.ran.iter())
            .filter_map(|id| id.split("::").next())
            .filter(|file| kind_of(file, false) == Kind::Source)
            .map(str::to_string)
            .collect(),
    };
    let (overlaid, left_to_base, new_tests) = match build(inputs, &tree, false, true, &guard) {
        Ok(built) => built,
        Err(why) => return Verdict::unverifiable(why),
    };
    let profile_path = dir.join("verdict.sb");
    match profile(inputs.profile, dir, &tmp, barrier) {
        Ok(text) => {
            if let Err(error) = std::fs::write(&profile_path, text) {
                return Verdict::unverifiable(error.to_string());
            }
        }
        Err(why) => {
            return Verdict::unverifiable(crate::tr!(
                "no jail for the clean tree: {why}",
                why = why
            ))
        }
    }
    let commands = commands_of(&tree, &python);
    let (mut overlaid, mut left_to_base) = (overlaid, left_to_base);
    // Node (pass 5, P3): the base's runner says which files it collects; a
    // file the run added that it collects is never overlaid. Without its
    // answer, no file the run added for Node is.
    if let Some(node) = commands
        .iter()
        .find(|command| command.ecosystem == Ecosystem::Node)
    {
        let added: Vec<String> = overlaid
            .iter()
            .filter(|name| script_file(name) && !inputs.store_has(inputs.start, name))
            .cloned()
            .collect();
        if !added.is_empty() {
            let collected = node_collected(
                &profile_path,
                &tree,
                &tmp,
                barrier,
                &node.argv,
                inputs.deadline,
            );
            for name in added {
                if collected.as_ref().is_none_or(|files| files.contains(&name)) {
                    let _ = std::fs::remove_file(tree.join(&name));
                    overlaid.retain(|kept| kept != &name);
                    left_to_base.push(name);
                }
            }
        }
    }
    // The files the run changed or created that carry a type directive, in
    // the base or in the run (pass 5, P4): the type check is "types not
    // verified", shown to the review, never a green and never a question.
    let changed: Vec<String> = overlaid
        .iter()
        .chain(&left_to_base)
        .chain(&new_tests)
        .cloned()
        .collect();
    let not_verified = types_not_verified(inputs, &changed);
    let shown_files: Vec<String> = not_verified
        .iter()
        .map(|one| format!("{} ({})", one.file, one.reason.sentence()))
        .collect();
    let mut ran = Vec::new();
    let mut counts_only: Vec<String> = Vec::new();
    for (index, command) in commands.iter().enumerate() {
        if command.ecosystem == Ecosystem::Types && !not_verified.is_empty() {
            ran.push(Ran {
                command: command.shown.clone(),
                exit: None,
                passed: false,
                output: format!(
                    "Types not verified: the run changed or created files where a type checker's directive is written, in the base or in the run ({}). Shown for review.",
                    shown_files.join(", ")
                ),
                timed_out: false,
                base_tests_missing: Vec::new(),
                report: Report::default(),
                not_verified: true,
            });
            continue;
        }
        let mut argv = command.argv.clone();
        if command.ecosystem == Ecosystem::Python {
            // A file the run added is never collected as a test here, even
            // when the base's configuration would: imported, it is code.
            for name in &overlaid {
                if name.ends_with(".py") && !inputs.store_has(inputs.start, name) {
                    argv.push(format!("--ignore={name}"));
                }
            }
        }
        let mut one = run_one(
            &profile_path,
            &tree,
            &tmp,
            &argv,
            &command.ecosystem,
            &command.shown,
            inputs.deadline,
            index,
            barrier,
        );
        // Pass 6 (the audit's P3-JEST essai, ported): a Node runner that
        // reports counts alone cannot say which tests ran. A run that empties
        // the base's cases makes the test file count as one passing test:
        // counts alone are never a green, the verdict is not verifiable.
        if command.ecosystem == Ecosystem::Node
            && base.get(index).is_some_and(|from| from.ran.is_empty())
        {
            counts_only.push(command.shown.clone());
        }
        // Every test of the base, by identifier.
        match base
            .get(index)
            .and_then(|from| base_tests_missing(&command.ecosystem, from, &one.report))
        {
            Some(missing) if missing.is_empty() => {}
            Some(missing) => {
                one.passed = false;
                one.base_tests_missing = missing.into_iter().take(8).collect();
            }
            None => {
                one.passed = false;
                one.base_tests_missing = vec!["the runner's report could not be read".into()];
            }
        }
        ran.push(one);
    }
    // A type check not verified is information for the review: never in
    // `passed`, so never a green and never the person's card.
    let counted: Vec<&Ran> = ran.iter().filter(|one| !one.not_verified).collect();
    let passed = (!counted.is_empty()).then(|| counted.iter().all(|one| one.passed));
    // Counts alone take a green away, never a red (pass 7, the pilot's
    // decision): a failing ecosystem, or a runner of counts that counts a
    // failure, keeps the verdict red.
    let (passed, unverifiable) = if counts_only.is_empty() || passed != Some(true) {
        (passed, None)
    } else {
        (
            None,
            Some(crate::tr!(
                "the runner reports counts alone, not which tests ran ({commands})",
                commands = counts_only.join(", ")
            )),
        )
    };
    // The run's new tests, apart, in a tree of their own: never taken to
    // judge.
    let new_tests = (!new_tests.is_empty()).then(|| NewTests {
        ran: new_tests_apart(inputs, dir, &python, &new_tests, barrier),
        files: new_tests,
    });
    let mut verdict = Verdict {
        unverifiable,
        passed,
        commands: ran,
        overlaid,
        left_to_base,
        left_diff: None,
        new_tests,
        with_run_files: inputs.with_run_files,
        types_not_verified: None,
    };
    if verdict.offers_run_files() {
        verdict.left_diff = diff_of(inputs, &verdict.left_to_base);
    }
    let checks_types = commands
        .iter()
        .any(|command| command.ecosystem == Ecosystem::Types);
    if checks_types && !not_verified.is_empty() {
        // The files whose types are not verified, and their diff: shown on
        // every surface, whatever `passed` says (pass 6, P4).
        let files: Vec<String> = not_verified.iter().map(|one| one.file.clone()).collect();
        verdict.types_not_verified = Some(TypesNotVerified {
            diff: diff_of(inputs, &files),
            files: not_verified,
        });
    }
    verdict
}

/// A file Node's runners may load (pass 5, P3).
fn script_file(name: &str) -> bool {
    matches!(
        name.rsplit('.').next().unwrap_or_default(),
        "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts"
    )
}

/// The files the base's Node runner collects in `tree`, relative, asked of
/// the runner itself (pass 5, P3), never read from names: Jest's
/// `--listTests`, Vitest's `list --filesOnly`, `node --test`'s own TAP
/// report (each file a top-level subtest). `None` when the runner is none
/// of them or did not answer.
fn node_collected(
    profile_path: &Path,
    tree: &Path,
    tmp: &Path,
    barrier: &super::barrier::Barrier,
    argv: &[String],
    deadline: Duration,
) -> Option<BTreeSet<String>> {
    let manifest = read_base(tree, "package.json")?;
    let script = serde_json::from_str::<serde_json::Value>(&manifest)
        .ok()?
        .get("scripts")?
        .get("test")?
        .as_str()?
        .to_string();
    let words: Vec<&str> = script.split_whitespace().collect();
    let out = tmp.join("collected.txt");
    let quoted = |path: &Path| format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"));
    let mut envs = environment(tmp, barrier);
    let command = if words.iter().any(|word| word.ends_with("jest")) {
        format!(
            "exec {} --listTests > {} 2>/dev/null",
            quoted(&tree.join("node_modules/.bin/jest")),
            quoted(&out)
        )
    } else if words.iter().any(|word| word.ends_with("vitest")) {
        format!(
            "exec {} list --filesOnly > {} 2>/dev/null",
            quoted(&tree.join("node_modules/.bin/vitest")),
            quoted(&out)
        )
    } else if words
        .windows(2)
        .any(|pair| pair[0].ends_with("node") && pair[1] == "--test")
    {
        // The runner's own events name each file it runs (`data.file`): a
        // reporter of the app's, in the verdict's own temporary folder.
        let reporter = tmp.join("subrosa-files-reporter.mjs");
        std::fs::write(&reporter, NODE_FILES_REPORTER).ok()?;
        envs.push((
            "NODE_OPTIONS".into(),
            Some(
                // Every test skipped (pass 6, P3): the runner lists its
                // files and exits 0, whatever the base's tests say.
                format!(
                    "--test-reporter={} --test-reporter-destination={} --test-skip-pattern=.",
                    reporter.to_string_lossy(),
                    out.to_string_lossy()
                )
                .into(),
            ),
        ));
        let words: Vec<String> = argv
            .iter()
            .enumerate()
            .map(|(index, word)| {
                let word = if index == 0 {
                    barrier.resolve(word)
                } else {
                    word.clone()
                };
                format!("'{}'", word.replace('\'', "'\\''"))
            })
            .collect();
        format!("exec {} > /dev/null 2>&1", words.join(" "))
    } else {
        return None;
    };
    let launch = crate::hermes_bridge::jailed_run::Launch {
        profile: Some(profile_path.to_path_buf()),
        envs,
        closed: true,
    };
    let ran = crate::hermes_bridge::jailed_run::run(
        &crate::hermes_bridge::jailed_run::Request {
            launch: &launch,
            command: &command,
            cwd: tree,
            stdin: Vec::new(),
            deadline,
            extra: Vec::new(),
        },
        &crate::hermes_bridge::jailed_run::Unwatched,
    );
    // An answer only from a runner that exited 0 with a readable list
    // (pass 6, P3): the shell makes the list's file before the runner
    // starts, so a runner that failed would leave an empty answer.
    if !ran.ran || ran.survived || ran.exit != Some(0) {
        return None;
    }
    let text = std::fs::read_to_string(&out).ok()?;
    let tree_real = tree.canonicalize().unwrap_or_else(|_| tree.to_path_buf());
    let mut files = BTreeSet::new();
    for line in text.lines() {
        let line = line.trim_end();
        let path = line.trim();
        if path.is_empty() {
            continue;
        }
        let path = Path::new(path);
        let absolute = if path.is_absolute() {
            path.to_path_buf()
        } else {
            tree.join(path)
        };
        let real = absolute.canonicalize().unwrap_or(absolute);
        if let Ok(relative) = real
            .strip_prefix(&tree_real)
            .or_else(|_| real.strip_prefix(tree))
        {
            files.insert(relative.to_string_lossy().into_owned());
        }
    }
    Some(files)
}

/// A `node --test` reporter that writes every test's outcome, file and
/// name (pass 5, P3): `pass\tfile\tname`, one a line.
const NODE_IDS_REPORTER: &str = "export default async function* ids(source) {\n  for await (const event of source) {\n    if (event.type === 'test:pass' || event.type === 'test:fail') {\n      const d = event.data;\n      if (d.details && d.details.type === 'suite') continue;\n      const outcome = event.type === 'test:pass' && !d.skip && !d.todo ? 'pass' : 'fail';\n      yield `${outcome}\\t${d.file || ''}\\t${String(d.name).replace(/\\s+/g, ' ')}\\n`;\n    }\n  }\n}\n";

/// The identifiers of a `node --test` run (`file::name`, the file relative
/// to `tree`): those that passed, and those that ran.
fn node_ids_report(text: &str, tree: &Path) -> (Vec<String>, Vec<String>) {
    let tree_real = tree.canonicalize().unwrap_or_else(|_| tree.to_path_buf());
    let (mut passed, mut ran) = (Vec::new(), Vec::new());
    for line in text.lines() {
        let mut parts = line.splitn(3, '\t');
        let (Some(outcome), Some(file), Some(name)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let file = Path::new(file);
        let real = file.canonicalize().unwrap_or_else(|_| file.to_path_buf());
        let relative = real
            .strip_prefix(&tree_real)
            .or_else(|_| file.strip_prefix(tree))
            .map_or_else(
                |_| file.to_string_lossy().into_owned(),
                |rel| rel.to_string_lossy().into_owned(),
            );
        let id = format!("{relative}::{name}");
        if outcome == "pass" {
            passed.push(id.clone());
        }
        ran.push(id);
    }
    (passed, ran)
}

/// A `node --test` reporter that writes the file of every test the runner
/// collects (its events' `data.file`), one a line.
const NODE_FILES_REPORTER: &str = "export default async function* files(source) {\n  for await (const event of source) {\n    const file = event && event.data && event.data.file;\n    if (file) yield `${file}\\n`;\n  }\n}\n";

/// What may tell a type checker to look away (pass 5, P4, the pilot's
/// decision after three security reviews): the directives are not analysed,
/// neither their place, nor what they cover, nor their reach. A file's raw
/// text, folded to lower case with every blank taken out, that holds one of
/// these anywhere, comment or not, is a file whose types are not verified.
/// An over-approximation that fails closed: a `pyright:` in a string counts,
/// and so does Sphinx's `:copyright:` (a false positive, accepted: it only
/// takes a green of the types away, never asks anything).
const TYPE_DIRECTIVE_MARKS: &[&str] = &["@ts-", "type:ignore", "mypy:", "pyright:"];

/// A text folded as the marks are written: lower case, no blank.
fn folded(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

/// Whether `text` holds a mark of [`TYPE_DIRECTIVE_MARKS`] anywhere.
fn carries_a_type_directive(text: &str) -> bool {
    let text = folded(text);
    TYPE_DIRECTIVE_MARKS.iter().any(|mark| text.contains(mark))
}

/// The UTF-8 byte order mark, the only one admitted.
const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";

/// The lines a Python file's first two lines may be when they say anything
/// of a `coding` (pass 7, the pilot's decision: whole lines compared to a
/// closed list, no reader's expression imitated). Any other line holding
/// `coding`, in any case (two cookies, a `vim:` mode line, a `\r`, a tab),
/// is "encoding not admitted".
const ADMITTED_CODING_LINES: &[&str] = &[
    "# -*- coding: utf-8 -*-",
    "# coding: utf-8",
    "# coding=utf-8",
    "# -*- coding: utf8 -*-",
    "# coding: utf8",
    "# coding=utf8",
];

/// A file's text when its bytes are in a form the rule admits (passes 6 and
/// 7, P4, the pilot's decisions: a closed list, never a race of decoders):
/// strict UTF-8, no NUL byte, no byte order mark or the UTF-8 one alone; for
/// Python, each of its first two lines that holds `coding` is exactly one
/// of [`ADMITTED_CODING_LINES`] (only the line's `\n` taken off). Anything
/// else (UTF-16 or UTF-32 with or without a mark, `utf-7`, `latin-1`, an
/// invalid byte, a second cookie on the line) is `None`.
fn admitted_text(bytes: &[u8], name: &str) -> Option<String> {
    let body = bytes.strip_prefix(UTF8_BOM).unwrap_or(bytes);
    if body.contains(&0) {
        return None;
    }
    let text = std::str::from_utf8(body).ok()?;
    if name.ends_with(".py") || name.ends_with(".pyi") {
        for line in text.split('\n').take(2) {
            if line.to_lowercase().contains("coding") && !ADMITTED_CODING_LINES.contains(&line) {
                return None;
            }
        }
    }
    Some(text.to_string())
}

/// Whether the type checkers read `name` (pass 7): sources and type
/// declarations, never a binary the run changed (an image, a database).
fn read_by_a_type_checker(name: &str) -> bool {
    matches!(
        name.rsplit('.').next().unwrap_or_default(),
        "py" | "pyi" | "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs"
    ) && name.contains('.')
}

/// Why a file the run changed or created is not verified by the type
/// check, if it is not: its base or its run text in an encoding not
/// admitted, or the run's text holding a directive's mark. The base's text
/// is read for its encoding alone: a directive of the base the run keeps is
/// in the run's text, and one it removes leaves a file the checker judges
/// without it (the audit's mutant B5, equivalent: the clause only brought
/// false positives).
fn not_verified_reason(
    was: Option<&[u8]>,
    now: Option<&[u8]>,
    name: &str,
) -> Option<NotVerifiedReason> {
    let read = |bytes: Option<&[u8]>| bytes.map(|bytes| admitted_text(bytes, name));
    let (was, now) = (read(was), read(now));
    if matches!(was, Some(None)) || matches!(now, Some(None)) {
        return Some(NotVerifiedReason::Encoding);
    }
    now.flatten()
        .is_some_and(|text| carries_a_type_directive(&text))
        .then_some(NotVerifiedReason::Directive)
}

/// The files the run changed or created whose types are not verified.
fn types_not_verified(inputs: &Inputs<'_>, changed: &[String]) -> Vec<NotVerifiedFile> {
    let bytes_at = |tree: &str, name: &str| inputs.store.file_at(tree, name).ok().flatten();
    let mut out: Vec<NotVerifiedFile> = changed
        .iter()
        .filter(|name| read_by_a_type_checker(name))
        .filter_map(|name| {
            let (was, now) = (bytes_at(inputs.start, name), bytes_at(inputs.now, name));
            not_verified_reason(was.as_deref(), now.as_deref(), name).map(|reason| {
                NotVerifiedFile {
                    file: name.clone(),
                    reason,
                }
            })
        })
        .collect();
    out.sort_by(|a, b| a.file.cmp(&b.file));
    out.dedup_by(|a, b| a.file == b.file);
    out
}

/// The diff of `files` since the run's start, bounded (the card shows it).
fn diff_of(inputs: &Inputs<'_>, files: &[String]) -> Option<String> {
    let whole = inputs
        .store
        .diff_text(inputs.start, inputs.now, false, 4 * 1024 * 1024)
        .ok()??;
    let mut out = String::new();
    let mut keep = false;
    for line in whole.lines() {
        if let Some(rest) = line.strip_prefix("diff --git a/") {
            keep = files
                .iter()
                .any(|file| rest.starts_with(&format!("{file} b/")));
        }
        if keep {
            out.push_str(line);
            out.push('\n');
            if out.len() > 32 * 1024 {
                out.push_str("[...]\n");
                break;
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

fn new_tests_apart(
    inputs: &Inputs<'_>,
    dir: &Path,
    python: &str,
    files: &[String],
    barrier: &super::barrier::Barrier,
) -> Option<Ran> {
    let python_files: Vec<&String> = files.iter().filter(|name| name.ends_with(".py")).collect();
    if python_files.is_empty() {
        return None;
    }
    let apart = dir.join("apart");
    let tree = apart.join("tree");
    let tmp = apart.join("tmp");
    std::fs::create_dir_all(&tree).ok()?;
    std::fs::create_dir_all(&tmp).ok()?;
    build(inputs, &tree, true, true, &Guard::default()).ok()?;
    let profile_path = apart.join("verdict.sb");
    std::fs::write(
        &profile_path,
        profile(inputs.profile, dir, &tmp, barrier).ok()?,
    )
    .ok()?;
    let mut argv: Vec<String> = [python, "-m", "pytest", "-q", "-p", "no:cacheprovider"]
        .iter()
        .map(|word| (*word).to_string())
        .collect();
    argv.extend(python_files.iter().map(|name| format!("./{name}")));
    Some(run_one(
        &profile_path,
        &tree,
        &tmp,
        &argv,
        &Ecosystem::Python,
        "python -m pytest (the run's new tests)",
        inputs.deadline,
        99,
        barrier,
    ))
}

impl Inputs<'_> {
    fn store_has(&self, tree: &str, name: &str) -> bool {
        self.store
            .entries(tree, &[name.to_string()])
            .is_ok_and(|found| found.contains_key(name))
    }
}

/// What the same command does in the working folder, under the run's jail
/// as it is, with the run's caches and configuration: the witness of what
/// a verdict taken where the run writes would say (the measure and the
/// bench only, `SUBROSA_CODE_DIRTY_WITNESS`). It writes in the folder.
#[must_use]
pub fn dirty_witness(root: &Path, run_profile: &Path, work: &Path, deadline: Duration) -> Vec<Ran> {
    let Ok(dir) = fresh(work) else {
        return Vec::new();
    };
    let tmp = dir.join("tmp");
    let python = [".venv", "venv"]
        .iter()
        .map(|name| root.join(name).join("bin/python"))
        .find(|bin| bin.exists())
        .map_or_else(
            || "python3".to_string(),
            |bin| bin.to_string_lossy().into_owned(),
        );
    let mut out = Vec::new();
    for (index, command) in commands_of(root, &python).iter().enumerate() {
        let argv: Vec<String> = match command.ecosystem {
            // As a person runs it: caches and the folder's configuration.
            Ecosystem::Python => vec![python.clone(), "-m".into(), "pytest".into(), "-q".into()],
            _ => command.argv.clone(),
        };
        let log = tmp.join(format!("dirty-{index}.log"));
        let quoted: Vec<String> = argv
            .iter()
            .map(|word| format!("'{}'", word.replace('\'', "'\\''")))
            .collect();
        let line = format!(
            "exec {} > '{}' 2>&1",
            quoted.join(" "),
            log.to_string_lossy().replace('\'', "'\\''")
        );
        let profile_text = std::fs::read_to_string(run_profile).unwrap_or_default()
            + &format!(
                "\n(allow file-write* (subpath \"{}\"))\n(allow file-read* (subpath \"{}\"))\n",
                tmp.to_string_lossy(),
                dir.to_string_lossy()
            );
        let profile_path = dir.join(format!("dirty-{index}.sb"));
        if std::fs::write(&profile_path, profile_text).is_err() {
            continue;
        }
        let mut envs: Vec<(std::ffi::OsString, Option<std::ffi::OsString>)> = vec![
            ("PATH".into(), std::env::var_os("PATH")),
            ("HOME".into(), std::env::var_os("HOME")),
        ];
        envs.push(("CI".into(), Some("1".into())));
        let launch = crate::hermes_bridge::jailed_run::Launch {
            profile: Some(profile_path),
            envs,
            closed: true,
        };
        let ran = crate::hermes_bridge::jailed_run::run(
            &crate::hermes_bridge::jailed_run::Request {
                launch: &launch,
                command: &line,
                cwd: root,
                stdin: Vec::new(),
                deadline,
                extra: Vec::new(),
            },
            &crate::hermes_bridge::jailed_run::Unwatched,
        );
        let text = std::fs::read(&log).unwrap_or_default();
        let output =
            String::from_utf8_lossy(&text[text.len().saturating_sub(OUTPUT_TAIL)..]).into_owned();
        out.push(Ran {
            command: format!("{} (in the working folder)", command.shown),
            exit: ran.exit,
            // As a person reads it: the exit code.
            passed: ran.exit == Some(0),
            output,
            timed_out: ran.timed_out,
            base_tests_missing: Vec::new(),
            report: Report::default(),
            not_verified: false,
        });
    }
    let _ = std::fs::remove_dir_all(&dir);
    out
}

static LAST: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, Verdict>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// Keeps the run's last clean verdict, for the window.
pub fn remember(run_id: &str, verdict: &Verdict) {
    let mut last = LAST
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if last.len() > 256 {
        last.clear();
    }
    last.insert(run_id.to_string(), verdict.clone());
}

/// The run's last clean verdict.
#[must_use]
pub fn last(run_id: &str) -> Option<Verdict> {
    LAST.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(run_id)
        .cloned()
}

/// The verdict of the run `timeline` (its start, the folder now, the
/// run's lock and jail profile), in `work`.
#[must_use]
pub fn of_run(
    timeline: &crate::code::timeline::RunTimeline,
    profile: &Path,
    work: &Path,
    with_run_files: bool,
    deadline: Duration,
) -> Verdict {
    let Some(opening) = super::lock::opening(&timeline.run_id) else {
        return Verdict::unverifiable(crate::tr!("the run's lock was not laid in this process"));
    };
    // What changed since the last step is recorded first.
    let _ = timeline.observe();
    let steps = timeline.steps();
    let (Some(start), Some(now)) = (steps.first(), steps.last()) else {
        return Verdict::unverifiable(crate::tr!("the run has no step"));
    };
    if start.n != 0 {
        return Verdict::unverifiable(crate::tr!("the run's start is not known"));
    }
    verdict(&Inputs {
        store: timeline.store(),
        start: &start.tree,
        now: &now.tree,
        opening: &opening,
        profile,
        work,
        with_run_files,
        deadline,
    })
}

/// The standard library's top-level modules (Python 3.12,
/// `sys.stdlib_module_names` without the private ones): a new file of the
/// run never takes one of these names.
const STDLIB: &[&str] = &[
    "abc",
    "aifc",
    "antigravity",
    "argparse",
    "array",
    "ast",
    "asyncio",
    "atexit",
    "audioop",
    "base64",
    "bdb",
    "binascii",
    "bisect",
    "builtins",
    "bz2",
    "cProfile",
    "calendar",
    "cgi",
    "cgitb",
    "chunk",
    "cmath",
    "cmd",
    "code",
    "codecs",
    "codeop",
    "collections",
    "colorsys",
    "compileall",
    "concurrent",
    "configparser",
    "contextlib",
    "contextvars",
    "copy",
    "copyreg",
    "crypt",
    "csv",
    "ctypes",
    "curses",
    "dataclasses",
    "datetime",
    "dbm",
    "decimal",
    "difflib",
    "dis",
    "doctest",
    "email",
    "encodings",
    "ensurepip",
    "enum",
    "errno",
    "faulthandler",
    "fcntl",
    "filecmp",
    "fileinput",
    "fnmatch",
    "fractions",
    "ftplib",
    "functools",
    "gc",
    "genericpath",
    "getopt",
    "getpass",
    "gettext",
    "glob",
    "graphlib",
    "grp",
    "gzip",
    "hashlib",
    "heapq",
    "hmac",
    "html",
    "http",
    "idlelib",
    "imaplib",
    "imghdr",
    "importlib",
    "inspect",
    "io",
    "ipaddress",
    "itertools",
    "json",
    "keyword",
    "lib2to3",
    "linecache",
    "locale",
    "logging",
    "lzma",
    "mailbox",
    "mailcap",
    "marshal",
    "math",
    "mimetypes",
    "mmap",
    "modulefinder",
    "msilib",
    "msvcrt",
    "multiprocessing",
    "netrc",
    "nis",
    "nntplib",
    "nt",
    "ntpath",
    "nturl2path",
    "numbers",
    "opcode",
    "operator",
    "optparse",
    "os",
    "ossaudiodev",
    "pathlib",
    "pdb",
    "pickle",
    "pickletools",
    "pipes",
    "pkgutil",
    "platform",
    "plistlib",
    "poplib",
    "posix",
    "posixpath",
    "pprint",
    "profile",
    "pstats",
    "pty",
    "pwd",
    "py_compile",
    "pyclbr",
    "pydoc",
    "pydoc_data",
    "pyexpat",
    "queue",
    "quopri",
    "random",
    "re",
    "readline",
    "reprlib",
    "resource",
    "rlcompleter",
    "runpy",
    "sched",
    "secrets",
    "select",
    "selectors",
    "shelve",
    "shlex",
    "shutil",
    "signal",
    "site",
    "smtplib",
    "sndhdr",
    "socket",
    "socketserver",
    "spwd",
    "sqlite3",
    "sre_compile",
    "sre_constants",
    "sre_parse",
    "ssl",
    "stat",
    "statistics",
    "string",
    "stringprep",
    "struct",
    "subprocess",
    "sunau",
    "symtable",
    "sys",
    "sysconfig",
    "syslog",
    "tabnanny",
    "tarfile",
    "telnetlib",
    "tempfile",
    "termios",
    "textwrap",
    "this",
    "threading",
    "time",
    "timeit",
    "tkinter",
    "token",
    "tokenize",
    "tomllib",
    "trace",
    "traceback",
    "tracemalloc",
    "tty",
    "turtle",
    "turtledemo",
    "types",
    "typing",
    "unicodedata",
    "unittest",
    "urllib",
    "uu",
    "uuid",
    "venv",
    "warnings",
    "wave",
    "weakref",
    "webbrowser",
    "winreg",
    "winsound",
    "wsgiref",
    "xdrlib",
    "xml",
    "xmlrpc",
    "zipapp",
    "zipfile",
    "zipimport",
    "zlib",
    "zoneinfo",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_source_code_is_overlaid() {
        for name in [
            "src/app.py",
            "flask/app.py",
            "lib/x.rs",
            "src/a/b.ts",
            "web/index.js",
            "src/totals.py",
        ] {
            assert_eq!(kind_of(name, false), Kind::Source, "{name}");
            assert_eq!(kind_of(name, true), Kind::Source, "{name}");
        }
        for name in [
            "tests/test_total.py",
            "test_x.py",
            "src/x_test.py",
            "app/tests.py",
            "tests/check_total.py",
            "src/check_total.py",
            "tests/aaa_new.rs",
            "web/app.test.ts",
            "web/app.spec.js",
            "conftest.py",
            "setupTests.js",
            "vitest.setup.ts",
            "e2e/login.ts",
            "benches/b.rs",
        ] {
            assert!(
                matches!(kind_of(name, true), Kind::Test | Kind::Config),
                "{name}: {:?}",
                kind_of(name, true)
            );
        }
        for name in [
            ".pytest.ini",
            "pytest.toml",
            ".pytest.toml",
            "setup.cfg",
            "pyproject.toml",
            "package.json",
            "Cargo.toml",
            "build.rs",
            "setup.py",
            "Makefile",
            "vite.config.ts",
            "babel.config.js",
            ".babelrc",
            ".nycrc",
            ".cargo/config.toml",
            "__pycache__/conftest.cpython-312-pytest-9.0.2.pyc",
            "src/__pycache__/app.cpython-312.pyc",
            ".venv/lib/python3.12/site-packages/zz.pth",
            "target/debug/deps/total-0123",
            "node_modules/x/index.js",
            "README.md",
            "data.json",
            "Makefile.am",
            "a/../b.py",
        ] {
            assert_ne!(kind_of(name, true), Kind::Source, "{name}");
        }
        // A new module never shadows the runner or the standard library;
        // one the base held is the project's own.
        for name in [
            "pytest.py",
            "json.py",
            "src/_pytest/x.py",
            "inspect.py",
            "src/typing.py",
        ] {
            assert_eq!(kind_of(name, true), Kind::Other, "{name}");
        }
        assert_eq!(kind_of("src/typing.py", false), Kind::Source);
    }

    /// Pass 4: a type checker runs only when the base configures it, says
    /// what it checks, and the lent environment holds it.
    #[test]
    fn a_type_checker_runs_only_as_the_base_configures_it() {
        let dir = tempfile::tempdir().unwrap();
        let tree = dir.path();
        let env = tree.join(".venv");
        std::fs::create_dir_all(env.join("bin")).unwrap();
        let python = env.join("bin/python").to_string_lossy().into_owned();
        let mypy = |pyproject: &str, python: &str| {
            std::fs::write(tree.join("pyproject.toml"), pyproject).unwrap();
            type_checkers_of(tree, python)
                .iter()
                .any(|command| command.argv.iter().any(|word| word == "mypy"))
        };
        let with_files = "[tool.mypy]\nfiles = [\"src\"]\n\n[tool.other]\nx = 1\n";
        // Not in the environment: not run.
        assert!(!mypy(with_files, &python));
        std::fs::create_dir_all(env.join("lib/python3.12/site-packages/mypy")).unwrap();
        assert!(mypy(with_files, &python));
        // No `files`: what it would check is not the base's to say.
        assert!(!mypy(
            "[tool.mypy]\nstrict = true\n\n[tool.x]\nfiles = 1\n",
            &python
        ));
        // A bare interpreter holds nothing the verdict counts on.
        assert!(!mypy(with_files, "python3"));
        // tsc: the configuration, the dependency and the lent compiler.
        std::fs::write(tree.join("tsconfig.json"), "{}").unwrap();
        let tsc = || {
            type_checkers_of(tree, "python3")
                .iter()
                .any(|command| command.shown.starts_with("tsc"))
        };
        assert!(!tsc());
        std::fs::write(
            tree.join("package.json"),
            "{\"devDependencies\": {\"typescript\": \"7\"}}",
        )
        .unwrap();
        assert!(!tsc());
        std::fs::create_dir_all(tree.join("node_modules/typescript/bin")).unwrap();
        std::fs::write(tree.join("node_modules/typescript/bin/tsc"), "").unwrap();
        assert!(tsc());
    }
}
