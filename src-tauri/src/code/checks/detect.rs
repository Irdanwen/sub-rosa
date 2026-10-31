//! The commands a working folder declares to test, lint and type-check it.
//!
//! Only the folder's root is read: its manifests, its lockfiles, its
//! Makefile (and what it includes), its test files' names. Each check
//! carries the exact command it runs and a fingerprint of it: the folder,
//! the command, and the files that decide what that command does before any
//! code of the project runs (ADR-0125 addendum):
//!
//! - a package.json script: the whole `scripts` object (a script may call
//!   another, and `pre`/`post` scripts run around it), `packageManager` and
//!   `.npmrc`;
//! - a Makefile target: the whole Makefile and the files it includes;
//! - Cargo: `Cargo.toml`, `Cargo.lock` and the `build.rs` of the root and of
//!   each workspace member;
//! - pytest: its configuration file and the root's `conftest.py`;
//! - Go: `go.mod` and `go.sum`.
//!
//! It does not cover the code the command then runs (the tests themselves,
//! the crates' sources, what a script imports): confirming a check is
//! confirming the command, not the project. The person confirms a check by
//! its fingerprint, so a check whose definition changed asks again.

use std::path::{Path, PathBuf};

use serde::Serialize;
use sha2::Digest as _;

use super::format::{self, FormatterPlan};
use super::read_small;

/// The package manager a JavaScript project uses, from its lockfile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageManager {
    Pnpm,
    Npm,
    Yarn,
    Bun,
}

impl PackageManager {
    #[must_use]
    pub fn program(self) -> &'static str {
        match self {
            Self::Pnpm => "pnpm",
            Self::Npm => "npm",
            Self::Yarn => "yarn",
            Self::Bun => "bun",
        }
    }

    fn from_spec(spec: &str) -> Option<Self> {
        let name = spec.split('@').next().unwrap_or_default().trim();
        match name {
            "pnpm" => Some(Self::Pnpm),
            "npm" => Some(Self::Npm),
            "yarn" => Some(Self::Yarn),
            "bun" => Some(Self::Bun),
            _ => None,
        }
    }
}

/// What a check is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckKind {
    Test,
    Lint,
    Typecheck,
    /// A project's own `check` (often format, lint and types together).
    Check,
    /// A project's whole gate (`make verify`).
    Verify,
    /// A formatter that is the project's own code, confirmed here before it
    /// formats edits (running it only prints its version).
    Format,
}

/// One command a project declares.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Check {
    /// Stable within the folder: `script:test`, `make:verify`, `cargo:test`,
    /// `pytest`, `go:test`, `format:prettier`.
    pub id: String,
    pub kind: CheckKind,
    /// What runs, in the folder's root.
    pub argv: Vec<String>,
    /// Where it comes from, in English, for the model.
    pub source: String,
    /// The same, for the person: a code the app turns into a sentence of
    /// its catalogs (`src/lib/code/check-approval.ts`).
    pub origin: Origin,
    /// What the person confirms once per folder: the folder, the command and
    /// what defines it.
    pub fingerprint: String,
}

/// Where a check comes from, as the app words it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Origin {
    /// `package_script`, `make_target`, `cargo`, `pytest_config`,
    /// `pytest_files`, `go` or `project_formatter`.
    pub code: &'static str,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
    /// What runs, shown to the person: a Make target's recipe and its
    /// direct prerequisites' (bounded).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub body: String,
    /// Some of what it runs is not in `body` (included rules, prerequisites
    /// defined elsewhere): the person is told.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub partial: bool,
}

fn origin(code: &'static str, name: &str, detail: &str) -> Origin {
    Origin {
        code,
        name: name.to_string(),
        detail: detail.to_string(),
        body: String::new(),
        partial: false,
    }
}

/// The most of a Make target's recipe shown on its approval.
const RECIPE_LINES: usize = 8;
const RECIPE_CHARS: usize = 600;

/// Everything detection found at a folder's root.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Detection {
    pub root: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub package_manager: Option<PackageManager>,
    pub checks: Vec<Check>,
    /// The formatters the root configures, by name.
    pub formatters: Vec<&'static str>,
}

/// The package.json scripts taken as checks, in order.
const SCRIPTS: &[(&str, CheckKind)] = &[
    ("test", CheckKind::Test),
    ("lint", CheckKind::Lint),
    ("check", CheckKind::Check),
    ("typecheck", CheckKind::Typecheck),
];
/// The Makefile targets taken as checks, in order.
const MAKE_TARGETS: &[(&str, CheckKind)] = &[
    ("test", CheckKind::Test),
    ("check", CheckKind::Check),
    ("verify", CheckKind::Verify),
];
const MAKEFILES: &[&str] = &["GNUmakefile", "makefile", "Makefile"];
/// What `npm init` writes as the test script: no test at all.
const NPM_INIT_TEST: &str = "echo \"Error: no test specified\" && exit 1";
/// Where test files are looked for when pytest has no configuration.
const TEST_DIRS: &[&str] = &["", "tests", "test"];
/// How many included makefiles and workspace members are read at most.
const MAX_PARTS: usize = 64;

/// The checks, package manager and formatters of `root`.
#[must_use]
pub fn detect(root: &Path) -> Detection {
    detect_with(root, &[])
}

/// [`detect`], with the project formatters of `files` (edited files whose
/// formatter waits for the person) offered too.
#[must_use]
pub fn detect_with(root: &Path, files: &[PathBuf]) -> Detection {
    let root_text = root.to_string_lossy().into_owned();
    let mut checks = Vec::new();
    let package_text = read_small(&root.join("package.json"));
    let package = package_text
        .as_deref()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok());
    let package_manager = package
        .as_ref()
        .map(|package| package_manager(root, package));
    if let (Some(package), Some(manager)) = (&package, package_manager) {
        let scripts = package
            .get("scripts")
            .and_then(serde_json::Value::as_object);
        let definition = format!(
            "scripts {}\npackageManager {}\n.npmrc {}",
            package
                .get("scripts")
                .map(ToString::to_string)
                .unwrap_or_default(),
            package
                .get("packageManager")
                .map(ToString::to_string)
                .unwrap_or_default(),
            read_small(&root.join(".npmrc")).unwrap_or_default(),
        );
        for (name, kind) in SCRIPTS {
            let Some(body) = scripts
                .and_then(|scripts| scripts.get(*name))
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|body| !body.is_empty() && *body != NPM_INIT_TEST)
            else {
                continue;
            };
            let argv = vec![manager.program().to_string(), "run".into(), (*name).into()];
            checks.push(check(
                &root_text,
                format!("script:{name}"),
                *kind,
                argv,
                (
                    format!("package.json script `{name}`: {body}"),
                    origin("package_script", name, body),
                ),
                &definition,
            ));
        }
    }
    if let Some((name, text)) = MAKEFILES
        .iter()
        .find_map(|name| read_small(&root.join(name)).map(|text| (*name, text)))
    {
        let definition = makefile_definition(root, &text);
        for (target, kind) in MAKE_TARGETS {
            if has_make_target(&text, target) {
                checks.push(check(
                    &root_text,
                    format!("make:{target}"),
                    *kind,
                    vec!["make".into(), (*target).into()],
                    (format!("{name} target `{target}`"), {
                        let (body, partial) = make_recipe(&text, target);
                        Origin {
                            body,
                            partial,
                            ..origin("make_target", target, name)
                        }
                    }),
                    &definition,
                ));
            }
        }
    }
    if root.join("Cargo.toml").is_file() {
        let definition = cargo_definition(root);
        checks.push(check(
            &root_text,
            "cargo:test".into(),
            CheckKind::Test,
            vec!["cargo".into(), "test".into()],
            ("Cargo.toml".into(), origin("cargo", "", "")),
            &definition,
        ));
        checks.push(check(
            &root_text,
            "cargo:clippy".into(),
            CheckKind::Lint,
            vec!["cargo".into(), "clippy".into()],
            ("Cargo.toml".into(), origin("cargo", "", "")),
            &definition,
        ));
    }
    if let Some((source, config)) = pytest_source(root) {
        let definition = format!(
            "{}\n{}",
            config
                .and_then(|name| read_small(&root.join(name)))
                .unwrap_or_default(),
            read_small(&root.join("conftest.py")).unwrap_or_default()
        );
        checks.push(check(
            &root_text,
            "pytest".into(),
            CheckKind::Test,
            pytest_argv(root),
            source,
            &definition,
        ));
    }
    if root.join("go.mod").is_file() {
        let definition = files_text(root, &["go.mod", "go.sum"]);
        checks.push(check(
            &root_text,
            "go:test".into(),
            CheckKind::Test,
            vec!["go".into(), "test".into(), "./...".into()],
            ("go.mod".into(), origin("go", "", "")),
            &definition,
        ));
    }
    for plan in format::project_entries(root, files) {
        if let Some(entry) = format_entry(&plan) {
            checks.push(entry);
        }
    }
    Detection {
        root: root_text,
        package_manager,
        checks,
        formatters: format::configured(root),
    }
}

/// The `run_checks` entry a project formatter is confirmed through: running
/// it prints the formatter's version, its confirmation lets it format edits.
fn format_entry(plan: &FormatterPlan) -> Option<Check> {
    Some(Check {
        id: plan.check_id.clone()?,
        kind: CheckKind::Format,
        argv: vec![plan.argv.first()?.clone(), "--version".into()],
        source: format!(
            "{} formats edited files with the project's code ({})",
            plan.formatter,
            plan.because.join(", ")
        ),
        origin: origin(
            "project_formatter",
            plan.formatter,
            &plan.because.join(", "),
        ),
        fingerprint: plan.fingerprint.clone()?,
    })
}

fn check(
    root: &str,
    id: String,
    kind: CheckKind,
    argv: Vec<String>,
    (source, origin): (String, Origin),
    definition: &str,
) -> Check {
    let fingerprint = fingerprint(root, &argv, definition);
    Check {
        id,
        kind,
        argv,
        source,
        origin,
        fingerprint,
    }
}

/// 16 hex digits of a hash over the folder, the command and its definition,
/// each field length-prefixed so no two inputs collide by concatenation.
#[must_use]
pub fn fingerprint(root: &str, argv: &[String], definition: &str) -> String {
    let mut hasher = sha2::Sha256::new();
    hasher.update(b"subrosa-checks-v2");
    for part in std::iter::once(root)
        .chain(argv.iter().map(String::as_str))
        .chain(std::iter::once(definition))
    {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part.as_bytes());
    }
    hasher
        .finalize()
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Each named file of `root` with its content, in order.
fn files_text(root: &Path, names: &[&str]) -> String {
    let mut text = String::new();
    for name in names {
        text.push_str(name);
        text.push('\n');
        text.push_str(&read_small(&root.join(name)).unwrap_or_default());
        text.push('\n');
    }
    text
}

/// A relative name that stays inside the root (no `..`, no variable, no
/// pattern), as the root's own path.
fn inside(root: &Path, name: &str) -> Option<PathBuf> {
    let name = name.trim();
    if name.is_empty()
        || name.contains(['$', '*', '?', '['])
        || Path::new(name).is_absolute()
        || Path::new(name)
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return None;
    }
    Some(root.join(name))
}

/// The whole Makefile, then each file it includes (`include`, `-include`,
/// `sinclude`) that is a plain name inside the root, in order.
fn makefile_definition(root: &Path, makefile: &str) -> String {
    let mut text = makefile.to_string();
    let mut read = 0;
    for line in makefile.lines() {
        let Some(rest) =
            make_directive(line, &["include", "-include", "sinclude", "load", "-load"])
        else {
            continue;
        };
        for name in rest.split_whitespace() {
            if read >= MAX_PARTS {
                break;
            }
            read += 1;
            text.push_str("\ninclude ");
            text.push_str(name);
            text.push('\n');
            if let Some(path) = inside(root, name) {
                text.push_str(&read_small(&path).unwrap_or_default());
            }
        }
    }
    text
}

/// `Cargo.toml`, `Cargo.lock` and `build.rs` of the root, then the manifest
/// and `build.rs` of each workspace member (a trailing `/*` is one level).
fn cargo_definition(root: &Path) -> String {
    let manifest = read_small(&root.join("Cargo.toml")).unwrap_or_default();
    let mut text = files_text(root, &["Cargo.toml", "Cargo.lock", "build.rs"]);
    for member in workspace_members(&manifest).into_iter().take(MAX_PARTS) {
        let dirs: Vec<PathBuf> = match member.strip_suffix("/*") {
            Some(parent) => inside(root, parent)
                .and_then(|dir| std::fs::read_dir(dir).ok())
                .map(|entries| {
                    let mut dirs: Vec<PathBuf> = entries
                        .flatten()
                        .map(|entry| entry.path())
                        .filter(|path| path.is_dir())
                        .collect();
                    dirs.sort();
                    dirs
                })
                .unwrap_or_default(),
            None => inside(root, &member).into_iter().collect(),
        };
        for dir in dirs.into_iter().take(MAX_PARTS) {
            for name in ["Cargo.toml", "build.rs"] {
                text.push_str(&dir.join(name).to_string_lossy());
                text.push('\n');
                text.push_str(&read_small(&dir.join(name)).unwrap_or_default());
                text.push('\n');
            }
        }
    }
    text
}

/// The quoted entries of `members = [...]` in a workspace manifest.
fn workspace_members(manifest: &str) -> Vec<String> {
    let Some(start) = manifest.find("members") else {
        return Vec::new();
    };
    let rest = &manifest[start..];
    let (Some(open), Some(close)) = (rest.find('['), rest.find(']')) else {
        return Vec::new();
    };
    if close < open {
        return Vec::new();
    }
    rest[open + 1..close]
        .split(',')
        .map(|item| item.trim().trim_matches('"').trim_matches('\'').to_string())
        .filter(|item| !item.is_empty())
        .collect()
}

/// The `packageManager` field first (it is what Corepack enforces), then the
/// lockfile, then npm.
fn package_manager(root: &Path, package: &serde_json::Value) -> PackageManager {
    if let Some(manager) = package
        .get("packageManager")
        .and_then(serde_json::Value::as_str)
        .and_then(PackageManager::from_spec)
    {
        return manager;
    }
    let has = |name: &str| root.join(name).is_file();
    if has("pnpm-lock.yaml") {
        PackageManager::Pnpm
    } else if has("bun.lock") || has("bun.lockb") {
        PackageManager::Bun
    } else if has("yarn.lock") {
        PackageManager::Yarn
    } else {
        PackageManager::Npm
    }
}

/// The rule of `target` and its recipe, then the rule and recipe of each
/// direct prerequisite defined in the same Makefile, at most
/// [`RECIPE_LINES`] lines and [`RECIPE_CHARS`] characters in all (an
/// ellipsis line when cut). `partial` when some of what the target runs is
/// not shown: a prerequisite defined elsewhere (an included file, a pattern
/// rule), or the Makefile includes others.
fn make_recipe(makefile: &str, target: &str) -> (String, bool) {
    let own = rule_block(makefile, target);
    let mut partial = makefile.lines().any(|line| {
        make_directive(line, &["include", "-include", "sinclude", "load", "-load"]).is_some()
    });
    let mut blocks = vec![own.clone()];
    for prerequisite in prerequisites_of(&own) {
        let block = rule_block(makefile, &prerequisite);
        if block.is_empty() {
            partial = true;
        } else {
            // One level only: a prerequisite's own prerequisites are not
            // shown.
            if !prerequisites_of(&block).is_empty() {
                partial = true;
            }
            blocks.push(block);
        }
    }
    let lines: Vec<String> = blocks.into_iter().flatten().collect();
    let mut cut = lines.len() > RECIPE_LINES;
    let mut text = lines
        .into_iter()
        .take(RECIPE_LINES)
        .collect::<Vec<_>>()
        .join("\n");
    if text.chars().count() > RECIPE_CHARS {
        text = text.chars().take(RECIPE_CHARS).collect();
        cut = true;
    }
    if cut {
        text.push_str("\n...");
    }
    (text, partial)
}

/// The arguments of a Make directive (`include`, `load`...) on `line`,
/// whatever blank separates it from them (Make accepts a tab), when the line
/// is that directive and not a recipe line.
fn make_directive<'a>(line: &'a str, names: &[&str]) -> Option<&'a str> {
    if line.starts_with('\t') {
        return None;
    }
    let line = line.trim_start();
    names.iter().find_map(|name| {
        let rest = line.strip_prefix(name)?;
        rest.starts_with([' ', '\t']).then(|| rest.trim_start())
    })
}

/// The prerequisites named on a rule block's first line.
fn prerequisites_of(block: &[String]) -> Vec<String> {
    block
        .first()
        .and_then(|line| line.split_once(':'))
        .map(|(_, rest)| {
            rest.trim_start_matches(':')
                .split(';')
                .next()
                .unwrap_or_default()
                .split_whitespace()
                .filter(|word| *word != "|")
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// The rule line of `target` and the tab-indented recipe lines after it.
fn rule_block(makefile: &str, target: &str) -> Vec<String> {
    let mut lines = makefile.lines();
    let mut block: Vec<String> = Vec::new();
    while let Some(line) = lines.next() {
        if !is_rule_for(line, target) {
            continue;
        }
        block.push(line.trim_end().to_string());
        for next in lines.by_ref() {
            if next.starts_with('\t') {
                block.push(next.trim_end().to_string());
            } else if !next.trim().is_empty() {
                break;
            }
        }
        break;
    }
    block
}

fn is_rule_for(line: &str, target: &str) -> bool {
    if line.starts_with('\t') || line.trim_start().starts_with('#') {
        return false;
    }
    let Some((targets, rest)) = line.split_once(':') else {
        return false;
    };
    !rest.starts_with('=')
        && !targets.contains('=')
        && targets.split_whitespace().any(|name| name == target)
}

/// Whether the Makefile has a rule for `target` (not a variable assignment).
fn has_make_target(makefile: &str, target: &str) -> bool {
    makefile.lines().any(|line| is_rule_for(line, target))
}

/// Where pytest is configured (the source shown, and the file to hash), or
/// the test files that show it is used.
fn pytest_source(root: &Path) -> Option<((String, Origin), Option<&'static str>)> {
    let config = |label: &str, file: &'static str| {
        Some((
            (label.to_string(), origin("pytest_config", "", file)),
            Some(file),
        ))
    };
    if root.join("pytest.ini").is_file() {
        return config("pytest.ini", "pytest.ini");
    }
    let section = |file: &str, marker: &str| {
        read_small(&root.join(file)).is_some_and(|text| text.contains(marker))
    };
    if section("pyproject.toml", "[tool.pytest") {
        return config("pyproject.toml [tool.pytest]", "pyproject.toml");
    }
    if section("setup.cfg", "[tool:pytest]") {
        return config("setup.cfg [tool:pytest]", "setup.cfg");
    }
    if section("tox.ini", "[pytest]") {
        return config("tox.ini [pytest]", "tox.ini");
    }
    if root.join("conftest.py").is_file() {
        return Some((
            (
                "conftest.py".into(),
                origin("pytest_config", "", "conftest.py"),
            ),
            None,
        ));
    }
    test_files(root).map(|dir| {
        (
            (
                format!("test files in {dir}"),
                origin("pytest_files", "", &dir),
            ),
            None,
        )
    })
}

/// The first folder (the root, `tests`, `test`) holding `test_*.py` or
/// `*_test.py`.
fn test_files(root: &Path) -> Option<String> {
    for dir in TEST_DIRS {
        let Ok(entries) = std::fs::read_dir(root.join(dir)) else {
            continue;
        };
        let found = entries.flatten().take(2000).any(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.ends_with(".py") && (name.starts_with("test_") || name.ends_with("_test.py"))
        });
        if found {
            return Some(if dir.is_empty() {
                "the root".into()
            } else {
                format!("{dir}/")
            });
        }
    }
    None
}

/// pytest the way the project runs Python: through uv when it locks with
/// uv, else its own virtual environment, else the `PATH`'s.
fn pytest_argv(root: &Path) -> Vec<String> {
    if root.join("uv.lock").is_file() {
        return vec!["uv".into(), "run".into(), "pytest".into()];
    }
    let venv = root.join(".venv").join("bin").join("python");
    let python = if venv.is_file() {
        venv.to_string_lossy().into_owned()
    } else {
        "python3".into()
    };
    vec![python, "-m".into(), "pytest".into()]
}
