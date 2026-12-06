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

#[path = "clean_node.rs"]
mod node;
use node::*;

#[path = "clean_types.rs"]
mod types;
use types::*;

#[path = "clean_report.rs"]
mod report;
use report::*;

#[path = "clean_sentence.rs"]
mod sentence;

#[path = "clean_disk.rs"]
mod disk;
pub use disk::judged_left_out;
use disk::*;

#[path = "clean_base.rs"]
mod base;
pub use base::*;

#[path = "clean_witness.rs"]
mod witness;
pub use witness::*;

#[path = "clean_stdlib.rs"]
mod stdlib;
use stdlib::*;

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
/// interpreter: the lent virtual environment's, else the `python3` of the
/// `PATH` (the person's own, on purpose: it runs their project's tests,
/// never one of the app's scripts, which run the runtime's interpreter).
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
            // Pass 10: the function or class each error lies in, part of
            // its identity (`base_red_types`); the verdict is the same.
            argv: vec![
                python.into(),
                "-m".into(),
                "mypy".into(),
                "--show-error-context".into(),
            ],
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
    /// The tests red at the base that are red still, by the identifier the
    /// runner's report gives (pass 8): the only ones this command failed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub base_red: Vec<String>,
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
    /// The modules pytest could not collect, as its report names them
    /// (pass 9): their identity for "red at the start".
    pub collect_errors: Vec<String>,
    /// The type checker's errors, each `file [code] message` without its
    /// line (pass 9), read on its output.
    pub type_errors: Vec<String>,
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
    /// The tests red at the base and red still (pass 8, the pilot's
    /// decision): with `passed` `None` and nothing else failed, the state
    /// `base_red`, said as such, neither a green nor a red.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub base_red: Vec<String>,
    /// The base's files whose shape the run changed (a file made a folder, a
    /// link, a folder made a file), which the clean tree could not lay
    /// (pass 8): a red, never "not verifiable".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shape_changed: Vec<String>,
    /// The system's own words when the verdict is not verifiable (pass 8):
    /// apart from the translated reason, never in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unverifiable_detail: Option<String>,
    /// The files of the run's folder the verdict could not judge as they
    /// are on the disk (pass 9): a red, never a green, never a grey.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unjudged: Vec<String>,
    /// The type checker's errors already there at the start and there
    /// still, none new (pass 9): red at the start, never "types verified".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub base_red_types: Vec<String>,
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
    /// A type stub the run added or changed, judged with the run's files
    /// (pass 8): it decides what the checker reads of its module.
    Stub,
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
            Self::Stub => "a type stub the run added or changed",
        }
    }
}

impl Verdict {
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
            base_red: Vec::new(),
            shape_changed: Vec::new(),
            unverifiable_detail: None,
            unjudged: Vec::new(),
            base_red_types: Vec::new(),
        }
    }

    /// The verdict could not judge these files as they are on the disk
    /// (pass 9): a red, named.
    pub fn unjudged(paths: Vec<String>, with_run_files: bool) -> Self {
        let mut verdict = Self::shape_changed(Vec::new(), with_run_files);
        verdict.unjudged = paths;
        verdict
    }

    /// Not verifiable for a cause of the system (pass 8): a translated
    /// sentence, and the system's words apart.
    fn unverifiable_with(why: String, detail: impl std::fmt::Display) -> Self {
        let mut verdict = Self::unverifiable(why);
        verdict.unverifiable_detail = Some(detail.to_string());
        verdict
    }

    /// The run changed the shape of files of the base (pass 8): a red.
    fn shape_changed(paths: Vec<String>, with_run_files: bool) -> Self {
        let mut verdict = Self::unverifiable(String::new());
        verdict.unverifiable = None;
        verdict.passed = Some(false);
        verdict.with_run_files = with_run_files;
        verdict.shape_changed = paths;
        verdict
    }

    /// Whether the verdict is red at the start (`base_red`, passes 8 and
    /// 9): neither a green nor a red.
    #[must_use]
    pub fn red_at_the_start(&self) -> bool {
        self.unverifiable.is_none()
            && self.passed.is_none()
            && !(self.base_red.is_empty() && self.base_red_types.is_empty())
    }

    /// Whether the person's card is due: the clean verdict failed (or is
    /// red at the start, pass 8), and the run changed files the base kept
    /// that might be why.
    #[must_use]
    pub fn offers_run_files(&self) -> bool {
        // Pass 8: red at the start too, the run's kept files may be why the
        // base's failing test still fails.
        let not_green = self.passed == Some(false) || self.red_at_the_start();
        not_green && !self.with_run_files && !self.left_to_base.is_empty()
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
    /// What the store left out of the snapshot `now` is (pass 9,
    /// [`judged_left_out`]): never passed over.
    pub left_out: &'a [String],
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

/// Why the clean tree could not be laid (pass 8).
#[derive(Debug)]
enum BuildError {
    /// The run changed the shape of files of the base (a file made a
    /// folder, a link, a folder made a file): a red, never a grey.
    Shape(Vec<String>),
    /// A cause outside the run: a translated sentence, the system's words.
    System(String, String),
}

/// Whether laying `relative` in `tree` meets a shape the base gave another
/// form (pass 8): a file, or a link, where a folder of its path must be, or
/// a folder where the file must be.
fn shape_conflict(tree: &Path, relative: &str) -> bool {
    let path = tree.join(relative);
    if path.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
        return true;
    }
    let mut at = tree.to_path_buf();
    let parts: Vec<&str> = relative.split('/').collect();
    for part in &parts[..parts.len().saturating_sub(1)] {
        at.push(part);
        match at.symlink_metadata() {
            Ok(meta) if !meta.is_dir() => return true,
            Ok(_) => {}
            Err(_) => return false,
        }
    }
    false
}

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
) -> Result<Built, BuildError> {
    let base = base_files(inputs.store, inputs.start, inputs.opening.tracked.as_ref());
    let system = |why: String, detail: String| BuildError::System(why, detail);
    inputs.store.export(inputs.start, tree).map_err(|error| {
        system(
            crate::tr!("the run's start could not be read"),
            error.message.clone(),
        )
    })?;
    // What the export wrote that is not the base (an untracked file of the
    // start, a cache) goes.
    prune(tree, tree, &base);
    let changes = inputs
        .store
        .diff(inputs.start, inputs.now)
        .map_err(|error| {
            system(
                crate::tr!("the run's changes could not be read"),
                error.message.clone(),
            )
        })?;
    let names: Vec<String> = changes.keys().cloned().collect();
    let entries = inputs.store.entries(inputs.now, &names).map_err(|error| {
        system(
            crate::tr!("the run's changes could not be read"),
            error.message.clone(),
        )
    })?;
    let (mut overlaid, mut left, mut new_tests) = (Vec::new(), Vec::new(), Vec::new());
    let mut shapes: Vec<String> = Vec::new();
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
                    system(
                        crate::tr!("a changed file could not be read"),
                        error.message.clone(),
                    )
                })?;
                // Pass 8: a write the run's shape refuses is a red, named;
                // any other is the system's.
                if shape_conflict(tree, name) {
                    shapes.push(name.clone());
                    continue;
                }
                // Pass 9 (the pilot's decision 2): the path's origin
                // decides, never the error's code. A path the run made or
                // changed that the clean tree cannot lay (too long, a
                // folder in the way, refused) is the run's red.
                if put(tree, name, &bytes).is_err() {
                    shapes.push(name.clone());
                    continue;
                }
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
            std::os::unix::fs::symlink(&lent, tree.join(name)).map_err(|error| {
                system(
                    crate::tr!("the lent dependencies could not be laid in the clean tree"),
                    error.to_string(),
                )
            })?;
            // Dependencies are lent by a symlink, which Windows does not give
            // without a privilege. Auto is never offered there, but a tree
            // without its dependencies must not be judged as if it had them.
            #[cfg(not(unix))]
            {
                let _ = &lent;
                return Err(system(
                    crate::tr!("the lent dependencies could not be laid in the clean tree"),
                    "dependencies are lent by symlink, which this platform does not offer"
                        .to_string(),
                ));
            }
        }
    }
    if !shapes.is_empty() {
        shapes.sort();
        return Err(BuildError::Shape(shapes));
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
                ..Report::default()
            }
        }
        Ecosystem::Types => Report {
            type_errors: type_errors_of(&whole),
            ..Report::default()
        },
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
        base_red: Vec::new(),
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
            return Verdict::unverifiable_with(
                crate::tr!(
                    "no jail for the clean tree: {why}",
                    why = crate::tr!("the run's jail profile could not be read")
                ),
                error,
            )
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
            return Verdict::unverifiable_with(
                crate::tr!(
                    "no clean tree: {why}",
                    why = crate::tr!("its folder could not be made")
                ),
                error,
            )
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

// Read by the macOS-only passes' tests.
#[cfg(all(test, target_os = "macos"))]
pub(super) fn admitted_text_for_tests(bytes: &[u8], name: &str) -> Option<String> {
    admitted_text(bytes, name)
}

// Read by the macOS-only passes' tests.
#[cfg(all(test, target_os = "macos"))]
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
    base_tests_missing(ecosystem, base, now).map(|(missing, _)| missing)
}

// Read by the macOS-only passes' tests.
#[cfg(all(test, target_os = "macos"))]
pub(super) fn covered_by_a_glob_for_tests(name: &str, configs: &str) -> bool {
    covered_by_a_glob(name, configs)
}

// Read by the macOS-only passes' tests.
#[cfg(all(test, target_os = "macos"))]
pub(super) fn type_errors_of_for_tests(output: &str) -> Vec<String> {
    type_errors_of(output)
}

/// The type errors of `now` that the base's (`base`) do not hold, counted
/// (pass 10, the audit's H3).
// Read by the macOS-only passes' tests.
#[cfg(all(test, target_os = "macos"))]
pub(super) fn new_type_errors_for_tests(base: &str, now: &str) -> Vec<String> {
    let report = |output: &str| Report {
        type_errors: type_errors_of(output),
        ..Report::default()
    };
    base_tests_missing(&Ecosystem::Types, &report(base), &report(now))
        .map(|(missing, _)| missing)
        .unwrap_or_default()
}

// Read by the macOS-only passes' tests.
#[cfg(all(test, target_os = "macos"))]
pub(super) fn base_red_for_tests(
    ecosystem: &Ecosystem,
    base: &Report,
    now: &Report,
) -> Option<(Vec<String>, Vec<String>)> {
    base_tests_missing(ecosystem, base, now)
}

// Read by the macOS-only passes' tests.
#[cfg(all(test, target_os = "macos"))]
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
        base_red: Vec::new(),
    };
    base_collects_nothing(&ran, tree, opening)
}

// Read by the macOS-only passes' tests.
#[cfg(all(test, target_os = "macos"))]
pub(super) fn print_of_for_tests(path: &Path) -> Option<String> {
    print_of(path)
}

// Read by the macOS-only passes' tests.
#[cfg(all(test, target_os = "macos"))]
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
) -> Result<Vec<Report>, BuildError> {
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
    let system = |error: std::io::Error| {
        BuildError::System(
            crate::tr!("the base's clean tree could not be written"),
            error.to_string(),
        )
    };
    std::fs::create_dir_all(&tree).map_err(system)?;
    std::fs::create_dir_all(&tmp).map_err(system)?;
    build(inputs, &tree, false, false, &Guard::default())?;
    let profile_path = at.join("verdict.sb");
    let text = profile(inputs.profile, &at, &tmp, barrier).map_err(|why| {
        BuildError::System(
            crate::tr!(
                "no jail for the clean tree: {why}",
                why = crate::tr!("its profile could not be read")
            ),
            why,
        )
    })?;
    std::fs::write(&profile_path, text).map_err(system)?;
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
                return Err(BuildError::System(why, String::new()));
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
    // Pass 9 (the pilot's decision 1): what is judged is what is on the
    // disk, read back by the app, or it is no green.
    match not_as_on_the_disk(inputs) {
        Ok(paths) if paths.is_empty() => {}
        Ok(paths) => return Verdict::unjudged(paths, inputs.with_run_files),
        Err(why) => {
            return Verdict::unjudged(
                vec![crate::tr!(
                    "the run's folder (the store could not be read: {why})",
                    why = why
                )],
                inputs.with_run_files,
            )
        }
    }
    let (tree, tmp) = (dir.join("tree"), dir.join("tmp"));
    let python = python_of(inputs.opening);
    // The base's own tests, by identifier (security review of pass 3): the
    // base alone, in a tree of its own, run once by the same commands.
    let base = match base_reports(inputs, dir, &python, barrier) {
        Ok(base) => base,
        // The base alone has no shape of the run's: a shape here is the
        // system's too.
        Err(BuildError::Shape(paths)) => {
            return Verdict::unverifiable_with(
                crate::tr!("the base's clean tree could not be written"),
                paths.join(", "),
            )
        }
        Err(BuildError::System(why, detail)) if detail.is_empty() => {
            return Verdict::unverifiable(why)
        }
        Err(BuildError::System(why, detail)) => return Verdict::unverifiable_with(why, detail),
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
        // Pass 8 (the pilot's decision): a grey never takes a red away,
        // anywhere. The run's shape is a red, named.
        Err(BuildError::Shape(paths)) => {
            return Verdict::shape_changed(paths, inputs.with_run_files)
        }
        Err(BuildError::System(why, detail)) => return Verdict::unverifiable_with(why, detail),
    };
    let profile_path = dir.join("verdict.sb");
    match profile(inputs.profile, dir, &tmp, barrier) {
        Ok(text) => {
            if let Err(error) = std::fs::write(&profile_path, text) {
                return Verdict::unverifiable_with(
                    crate::tr!("the clean tree's jail could not be written"),
                    error,
                );
            }
        }
        Err(why) => {
            return Verdict::unverifiable_with(
                crate::tr!(
                    "no jail for the clean tree: {why}",
                    why = crate::tr!("its profile could not be read")
                ),
                why,
            )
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
    // Pass 9: which of `ran` is the type checker's.
    let mut types_of: Vec<bool> = Vec::new();
    let mut counts_only: Vec<String> = Vec::new();
    for (index, command) in commands.iter().enumerate() {
        if command.ecosystem == Ecosystem::Types && !not_verified.is_empty() {
            types_of.push(true);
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
                base_red: Vec::new(),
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
            Some((missing, red)) if missing.is_empty() => {
                // Pass 8: failed only by tests red at the base, and the
                // runner ended as "tests failed" (never an error of its
                // own): the state `base_red`.
                if !one.passed && !red.is_empty() && fails_as_tests_failed(&command.ecosystem, &one)
                {
                    one.base_red = red;
                }
            }
            Some((missing, _)) => {
                one.passed = false;
                one.base_tests_missing = missing.into_iter().take(8).collect();
            }
            None => {
                one.passed = false;
                one.base_tests_missing = vec!["the runner's report could not be read".into()];
            }
        }
        types_of.push(command.ecosystem == Ecosystem::Types);
        ran.push(one);
    }
    // A type check not verified is information for the review: never in
    // `passed`, so never a green and never the person's card.
    let counted: Vec<&Ran> = ran.iter().filter(|one| !one.not_verified).collect();
    let passed = (!counted.is_empty()).then(|| counted.iter().all(|one| one.passed));
    // Pass 8: every command passed or failed by tests red at the base
    // alone, one at least: `base_red`, neither a green nor a red.
    let red_at_start = passed == Some(false)
        && counted
            .iter()
            .all(|one| one.passed || !one.base_red.is_empty());
    // Pass 9: the type checker's red at the start apart from the tests'.
    let of_kind = |types: bool| -> Vec<String> {
        ran.iter()
            .zip(&types_of)
            .filter(|(one, is_types)| red_at_start && !one.not_verified && **is_types == types)
            .flat_map(|(one, _)| one.base_red.clone())
            .collect()
    };
    let (base_red, base_red_types) = (of_kind(false), of_kind(true));
    let passed = if base_red.is_empty() && base_red_types.is_empty() {
        passed
    } else {
        None
    };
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
        base_red,
        shape_changed: Vec::new(),
        unverifiable_detail: None,
        unjudged: Vec::new(),
        base_red_types,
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

#[cfg(test)]
#[path = "clean_unit_tests.rs"]
mod tests;
