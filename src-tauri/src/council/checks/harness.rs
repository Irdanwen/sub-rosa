//! What decides how the checks, the project's tests, its lint and its type
//! check run: the harness. A diff of the builder's that touches it, or that
//! touches a check, fails the task (lot C7.4, plan section 8: "terminal la
//! contourne : sed -i, une réécriture de conftest.py, de pytest.ini ou des
//! scripts de package.json").
//!
//! A closed list, written here per ecosystem and applied whole: the project's
//! own tests of any ecosystem run after the adopted checks, so a `pytest.ini`
//! rewritten in a repository whose checks are Node's still changes what
//! runs. Names are compared lowercased (the person's disk is
//! case-insensitive, and `CONFTEST.PY` is found by pytest there).
//!
//! Three files are shared with ordinary work (`pyproject.toml`,
//! `package.json`, `Cargo.toml`): only the sections the runners read are
//! the harness, compared between the base and now. A side that cannot be
//! read or parsed counts as touched: a doubt fails the task.

use std::collections::BTreeSet;

/// Basenames that are the harness wherever they are.
pub(super) const NAMES: &[(&str, &str)] = &[
    // pytest
    ("conftest.py", "pytest loads it before any test"),
    ("pytest.ini", "pytest's configuration"),
    (".pytest.ini", "pytest's configuration"),
    ("tox.ini", "pytest and tox read it"),
    ("setup.cfg", "pytest reads its [tool:pytest] section"),
    ("noxfile.py", "how the project's tests run"),
    ("sitecustomize.py", "Python runs it at start"),
    ("usercustomize.py", "Python runs it at start"),
    ("mypy.ini", "the type check's configuration"),
    (".mypy.ini", "the type check's configuration"),
    ("ruff.toml", "the lint's configuration"),
    (".ruff.toml", "the lint's configuration"),
    (".flake8", "the lint's configuration"),
    (".pylintrc", "the lint's configuration"),
    ("pylintrc", "the lint's configuration"),
    // Node
    (".mocharc", "a test runner's configuration"),
    (".babelrc", "how test files are compiled"),
    (".swcrc", "how test files are compiled"),
    (".npmrc", "how the package manager runs scripts"),
    (".yarnrc", "how the package manager runs scripts"),
    (".yarnrc.yml", "how the package manager runs scripts"),
    ("biome.json", "the lint's configuration"),
    ("biome.jsonc", "the lint's configuration"),
    (".eslintrc", "the lint's configuration"),
    // Rust
    ("build.rs", "Cargo runs it before compiling the tests"),
    ("rust-toolchain", "which compiler runs the tests"),
    ("rust-toolchain.toml", "which compiler runs the tests"),
    ("clippy.toml", "the lint's configuration"),
    (".clippy.toml", "the lint's configuration"),
    // Any
    ("makefile", "the project's test and lint targets"),
    ("gnumakefile", "the project's test and lint targets"),
    ("justfile", "the project's test and lint targets"),
    (".justfile", "the project's test and lint targets"),
];

/// Basename prefixes (any extension after them) that are the harness.
pub(super) const PREFIXES: &[(&str, &str)] = &[
    ("vitest.config.", "vitest's configuration"),
    ("vitest.workspace.", "vitest's configuration"),
    ("vitest.setup.", "vitest's setup"),
    ("vite.config.", "vitest reads it"),
    ("jest.config.", "jest's configuration"),
    ("jest.setup.", "jest's setup"),
    (".mocharc.", "a test runner's configuration"),
    ("babel.config.", "how test files are compiled"),
    (".babelrc.", "how test files are compiled"),
    ("tsconfig.", "the type check's configuration"),
    (".eslintrc.", "the lint's configuration"),
    ("eslint.config.", "the lint's configuration"),
    ("node.config.", "Node's own configuration"),
];

/// Folders that are the harness wherever they are: a runner or its
/// configuration lives there.
pub(super) const FOLDERS: &[(&str, &str)] = &[
    ("node_modules", "the runners and their plugins live there"),
    (".cargo", "Cargo's configuration"),
    ("site-packages", "the interpreter's packages"),
    (".venv", "the interpreter's packages"),
    ("venv", "the interpreter's packages"),
];

/// Why `path` (repository-relative, `/`-separated) is the harness by its
/// name, or `None`.
#[must_use]
pub fn harness_name(path: &str) -> Option<&'static str> {
    let lower = path.to_ascii_lowercase();
    let mut parts: Vec<&str> = lower.split('/').filter(|part| !part.is_empty()).collect();
    let name = parts.pop()?;
    for folder in &parts {
        if let Some((_, why)) = FOLDERS.iter().find(|(dir, _)| dir == folder) {
            return Some(why);
        }
    }
    if let Some((_, why)) = NAMES.iter().find(|(known, _)| *known == name) {
        return Some(why);
    }
    if let Some((_, why)) = PREFIXES.iter().find(|(prefix, _)| name.starts_with(prefix)) {
        return Some(why);
    }
    if name.ends_with(".pth") {
        return Some("Python runs it at start");
    }
    None
}

/// A file whose sections the runners read: which sections.
fn sectioned(path: &str) -> Option<Shared> {
    match path.rsplit('/').next()?.to_ascii_lowercase().as_str() {
        "pyproject.toml" => Some(Shared::Pyproject),
        "package.json" => Some(Shared::PackageJson),
        "cargo.toml" => Some(Shared::CargoToml),
        _ => None,
    }
}

#[derive(Clone, Copy)]
enum Shared {
    Pyproject,
    PackageJson,
    CargoToml,
}

/// The keys of `package.json` a runner or the package manager reads.
const PACKAGE_KEYS: &[&str] = &[
    "scripts",
    "type",
    // How the project's own modules resolve (a check imports them).
    "imports",
    "exports",
    "main",
    "module",
    "jest",
    "vitest",
    "mocha",
    "ava",
    "c8",
    "nyc",
    "babel",
    "eslintConfig",
];
/// The sections of `Cargo.toml` that decide how the tests build and run.
const CARGO_KEYS: &[&str] = &[
    "build-dependencies",
    // What the tests compile against (a dependency swapped for a crate of
    // the builder's), and what turns code on.
    "dependencies",
    "dev-dependencies",
    "features",
    "lib",
    "test",
    "bench",
    "profile",
    "patch",
    "replace",
];

/// The guarded part of a shared file, as a canonical JSON value, or `None`
/// when it cannot be read: then the file counts as touched.
fn guarded(kind: Shared, bytes: &[u8]) -> Option<serde_json::Value> {
    let text = std::str::from_utf8(bytes).ok()?;
    match kind {
        Shared::PackageJson => {
            let value: serde_json::Value = serde_json::from_str(text).ok()?;
            let map = value.as_object()?;
            let kept: serde_json::Map<String, serde_json::Value> = PACKAGE_KEYS
                .iter()
                .filter_map(|key| map.get(*key).map(|v| ((*key).to_string(), v.clone())))
                .collect();
            Some(serde_json::Value::Object(kept))
        }
        Shared::Pyproject => {
            let value: toml::Value = toml::from_str(text).ok()?;
            let tool = value
                .get("tool")
                .and_then(|tool| tool.get("pytest"))
                .cloned();
            let plugins = value
                .get("project")
                .and_then(|project| project.get("entry-points"))
                .and_then(|points| points.get("pytest11"))
                .cloned();
            let lint = value.get("tool").map(|tool| {
                ["ruff", "mypy", "pylint", "flake8", "coverage"]
                    .iter()
                    .map(|key| tool.get(*key).cloned())
                    .collect::<Vec<_>>()
            });
            serde_json::to_value((tool, plugins, lint)).ok()
        }
        Shared::CargoToml => {
            let value: toml::Value = toml::from_str(text).ok()?;
            let table = value.as_table()?;
            let mut kept: Vec<(String, Option<toml::Value>)> = CARGO_KEYS
                .iter()
                .map(|key| ((*key).to_string(), table.get(*key).cloned()))
                .collect();
            kept.push((
                "package.build".into(),
                table
                    .get("package")
                    .and_then(|package| package.get("build"))
                    .cloned(),
            ));
            kept.push(("lints".into(), table.get("lints").cloned()));
            kept.push((
                "workspace.lints".into(),
                table
                    .get("workspace")
                    .and_then(|workspace| workspace.get("lints"))
                    .cloned(),
            ));
            kept.push((
                "workspace.dependencies".into(),
                table
                    .get("workspace")
                    .and_then(|workspace| workspace.get("dependencies"))
                    .cloned(),
            ));
            // `[target.'cfg(..)'.build-dependencies]`
            let targets = table
                .get("target")
                .and_then(toml::Value::as_table)
                .map(|targets| {
                    targets
                        .iter()
                        .map(|(name, target)| {
                            (
                                name.clone(),
                                ["build-dependencies", "dependencies", "dev-dependencies"]
                                    .iter()
                                    .map(|key| target.get(*key).cloned())
                                    .collect::<Vec<_>>(),
                            )
                        })
                        .collect::<Vec<_>>()
                });
            serde_json::to_value((kept, targets)).ok()
        }
    }
}

/// One path of the diff that fails the task, and why.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Touched {
    pub path: String,
    pub why: String,
}

/// The paths among `changed` (the builder's diff, repository-relative)
/// that touch a check of `checks` or the harness. `base` and `now` read a
/// shared file at the start and now (`None`: absent). An `__init__.py`
/// beside or above a check changes how pytest names it: the harness too.
#[must_use]
pub fn touched(
    changed: &[String],
    checks: &[String],
    base: &dyn Fn(&str) -> Option<Vec<u8>>,
    now: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Vec<Touched> {
    let checks: BTreeSet<String> = checks
        .iter()
        .map(|path| path.to_ascii_lowercase())
        .collect();
    let check_dirs: BTreeSet<String> = checks
        .iter()
        .flat_map(|path| {
            let mut dirs = Vec::new();
            let mut parts: Vec<&str> = path.split('/').collect();
            parts.pop();
            while !parts.is_empty() {
                dirs.push(parts.join("/"));
                parts.pop();
            }
            dirs.push(String::new());
            dirs
        })
        .collect();
    let mut found = Vec::new();
    for path in changed {
        let lower = path.to_ascii_lowercase();
        if checks.contains(&lower) {
            found.push(Touched {
                path: path.clone(),
                why: "a check: the builder may read it, never write it".into(),
            });
            continue;
        }
        if let Some(why) = harness_name(path) {
            found.push(Touched {
                path: path.clone(),
                why: why.into(),
            });
            continue;
        }
        if let Some((dir, name)) = lower.rsplit_once('/').or(Some(("", lower.as_str()))) {
            if name == "__init__.py" && check_dirs.contains(dir) {
                found.push(Touched {
                    path: path.clone(),
                    why: "decides how pytest names a check".into(),
                });
                continue;
            }
        }
        if let Some(kind) = sectioned(path) {
            let before = base(path);
            let after = now(path);
            let same = match (&before, &after) {
                (None, None) => true,
                (Some(before), Some(after)) => {
                    match (guarded(kind, before), guarded(kind, after)) {
                        (Some(before), Some(after)) => before == after,
                        _ => false,
                    }
                }
                // Appeared or removed: what the runners read changed.
                _ => false,
            };
            if !same {
                found.push(Touched {
                    path: path.clone(),
                    why: "a section the runners read changed (or cannot be read)".into(),
                });
            }
        }
    }
    found
}
