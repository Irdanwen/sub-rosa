//! The commands a working folder declares to test, lint and type-check it.
//!
//! Only the folder's root is read: its manifests, its lockfiles and its
//! Makefile. Each check carries the exact command it runs and a fingerprint
//! of it (the folder, the command, and the definition it runs: the script's
//! text, the target's recipe). The person confirms a check by its
//! fingerprint, so a check whose definition changed asks again.

use std::path::Path;

use serde::Serialize;
use sha2::Digest as _;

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
}

/// One command a project declares.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Check {
    /// Stable within the folder: `script:test`, `make:verify`, `cargo:test`,
    /// `pytest`, `go:test`.
    pub id: String,
    pub kind: CheckKind,
    /// What runs, in the folder's root.
    pub argv: Vec<String>,
    /// Where it comes from, for the person confirming it.
    pub source: String,
    /// What the person confirms once per folder: the folder, the command and
    /// what it runs.
    pub fingerprint: String,
}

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

/// The checks, package manager and formatters of `root`.
#[must_use]
pub fn detect(root: &Path) -> Detection {
    let root_text = root.to_string_lossy().into_owned();
    let mut checks = Vec::new();
    let package = read_small(&root.join("package.json"))
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
    let package_manager = package
        .as_ref()
        .map(|package| package_manager(root, package));
    if let (Some(package), Some(manager)) = (&package, package_manager) {
        let scripts = package
            .get("scripts")
            .and_then(serde_json::Value::as_object);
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
                format!("package.json script `{name}`: {body}"),
                body,
            ));
        }
    }
    if let Some(makefile) = MAKEFILES
        .iter()
        .find_map(|name| read_small(&root.join(name)).map(|text| (*name, text)))
    {
        for (target, kind) in MAKE_TARGETS {
            if let Some(recipe) = make_target(&makefile.1, target) {
                checks.push(check(
                    &root_text,
                    format!("make:{target}"),
                    *kind,
                    vec!["make".into(), (*target).into()],
                    format!("{} target `{target}`", makefile.0),
                    &recipe,
                ));
            }
        }
    }
    if root.join("Cargo.toml").is_file() {
        checks.push(check(
            &root_text,
            "cargo:test".into(),
            CheckKind::Test,
            vec!["cargo".into(), "test".into()],
            "Cargo.toml".into(),
            "",
        ));
        checks.push(check(
            &root_text,
            "cargo:clippy".into(),
            CheckKind::Lint,
            vec!["cargo".into(), "clippy".into()],
            "Cargo.toml".into(),
            "",
        ));
    }
    if let Some(source) = pytest_source(root) {
        checks.push(check(
            &root_text,
            "pytest".into(),
            CheckKind::Test,
            pytest_argv(root),
            source.into(),
            "",
        ));
    }
    if root.join("go.mod").is_file() {
        checks.push(check(
            &root_text,
            "go:test".into(),
            CheckKind::Test,
            vec!["go".into(), "test".into(), "./...".into()],
            "go.mod".into(),
            "",
        ));
    }
    Detection {
        root: root_text,
        package_manager,
        checks,
        formatters: super::format::configured(root),
    }
}

fn check(
    root: &str,
    id: String,
    kind: CheckKind,
    argv: Vec<String>,
    source: String,
    definition: &str,
) -> Check {
    let fingerprint = fingerprint(root, &argv, definition);
    Check {
        id,
        kind,
        argv,
        source,
        fingerprint,
    }
}

/// 16 hex digits of a hash over the folder, the command and its definition,
/// each field length-prefixed so no two inputs collide by concatenation.
#[must_use]
pub fn fingerprint(root: &str, argv: &[String], definition: &str) -> String {
    let mut hasher = sha2::Sha256::new();
    hasher.update(b"subrosa-checks-v1");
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

/// A rule for `target` (not a variable assignment), with its recipe: the
/// rule line and the tab-indented lines after it.
fn make_target(makefile: &str, target: &str) -> Option<String> {
    let mut lines = makefile.lines();
    while let Some(line) = lines.next() {
        if line.starts_with('\t') || line.trim_start().starts_with('#') {
            continue;
        }
        let Some((targets, rest)) = line.split_once(':') else {
            continue;
        };
        if rest.starts_with('=') || targets.contains('=') {
            continue;
        }
        if !targets.split_whitespace().any(|name| name == target) {
            continue;
        }
        let mut recipe = line.to_string();
        for next in lines.by_ref() {
            if next.starts_with('\t') {
                recipe.push('\n');
                recipe.push_str(next);
            } else if next.trim().is_empty() {
                continue;
            } else {
                break;
            }
        }
        return Some(recipe);
    }
    None
}

/// Where pytest is configured, when it is.
fn pytest_source(root: &Path) -> Option<&'static str> {
    if root.join("pytest.ini").is_file() {
        return Some("pytest.ini");
    }
    let section = |file: &str, marker: &str| {
        read_small(&root.join(file)).is_some_and(|text| text.contains(marker))
    };
    if section("pyproject.toml", "[tool.pytest") {
        return Some("pyproject.toml [tool.pytest]");
    }
    if section("setup.cfg", "[tool:pytest]") {
        return Some("setup.cfg [tool:pytest]");
    }
    if section("tox.ini", "[pytest]") {
        return Some("tox.ini [pytest]");
    }
    if root.join("conftest.py").is_file() {
        return Some("conftest.py");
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
