//! The project's shared manifests in Auto (lot C8.1, pass 2, D2): a file
//! that holds the checks beside other things (`package.json`'s `scripts`
//! and `jest`, `pyproject.toml`'s `[tool.pytest]`, `setup.cfg`'s
//! `[tool:pytest]`, `Cargo.toml`'s `[[test]]`, a `Makefile`'s targets) is
//! locked whole by the jail ([`super::lock`]), so no command rewrites its
//! test section (the audit's "a script written, then run"). An edit tool's
//! change of it is the app's to write, outside the jail; this module says
//! whether the person needs to see it.
//!
//! For the structured ones (JSON, TOML, INI) the app parses the file before
//! and after the edit, as data (never as the shell): when every key that
//! changed is in the closed list of keys that are not the checks' (the
//! package's metadata, its dependencies from the registry, none of them a
//! test framework, a linter or a type checker), the app writes it without
//! asking; any other key, a doubt in the parse (a duplicate key, a line it
//! cannot read, a file that is not text), or a dependency from anywhere but
//! a registry, is the person's card. Stricter than "a closed list of test
//! keys": a key neither list names is the person's too, so a test key the
//! list forgot fails closed. The others (`Makefile`, `justfile`, a
//! `Taskfile`, `tox.ini`, `noxfile.py`, `.cargo/`, the pre-commit file) are
//! always the person's.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

/// How a locked manifest is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    PackageJson,
    Pyproject,
    CargoToml,
    SetupCfg,
}

/// The structured manifests, by their name (case folded); every other
/// locked file is read by no one and goes to the person.
#[must_use]
pub fn kind_of(name: &str) -> Option<Kind> {
    Some(match name.to_lowercase().as_str() {
        "package.json" => Kind::PackageJson,
        "pyproject.toml" => Kind::Pyproject,
        "cargo.toml" => Kind::CargoToml,
        "setup.cfg" => Kind::SetupCfg,
        _ => return None,
    })
}

/// What an edit of a structured manifest asks of the person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Only keys that are not the checks' changed: the app writes it.
    Quiet,
    /// The person decides; the first key (or doubt) that says why.
    Person(String),
}

// ---------------------------------------------------------------------------
// Parsing, as data, failing on every doubt
// ---------------------------------------------------------------------------

/// A JSON value whose objects never repeat a key (`JSON.parse` keeps the
/// last one, a reader might keep the first: a doubt).
struct Strict(Value);

impl<'de> serde::Deserialize<'de> for Strict {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visit;
        impl<'de> serde::de::Visitor<'de> for Visit {
            type Value = Strict;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("JSON")
            }
            fn visit_bool<E>(self, v: bool) -> Result<Strict, E> {
                Ok(Strict(Value::Bool(v)))
            }
            fn visit_i64<E>(self, v: i64) -> Result<Strict, E> {
                Ok(Strict(Value::from(v)))
            }
            fn visit_u64<E>(self, v: u64) -> Result<Strict, E> {
                Ok(Strict(Value::from(v)))
            }
            fn visit_f64<E>(self, v: f64) -> Result<Strict, E> {
                Ok(Strict(Value::from(v)))
            }
            fn visit_str<E>(self, v: &str) -> Result<Strict, E> {
                Ok(Strict(Value::String(v.to_string())))
            }
            fn visit_string<E>(self, v: String) -> Result<Strict, E> {
                Ok(Strict(Value::String(v)))
            }
            fn visit_unit<E>(self) -> Result<Strict, E> {
                Ok(Strict(Value::Null))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<Strict, A::Error> {
                let mut items = Vec::new();
                while let Some(Strict(item)) = seq.next_element()? {
                    items.push(item);
                }
                Ok(Strict(Value::Array(items)))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Strict, A::Error> {
                let mut out = serde_json::Map::new();
                while let Some(key) = map.next_key::<String>()? {
                    if out.contains_key(&key) {
                        return Err(serde::de::Error::custom("a key is repeated"));
                    }
                    let Strict(value) = map.next_value()?;
                    out.insert(key, value);
                }
                Ok(Strict(Value::Object(out)))
            }
        }
        deserializer.deserialize_any(Visit)
    }
}

/// An INI file as Python's `configparser` reads `setup.cfg`: sections,
/// keys case folded, indented lines continuing a value. Anything else (a
/// key outside a section, a line it cannot read, a repeated section or
/// key) is a doubt.
fn parse_ini(text: &str) -> Option<Value> {
    let mut sections = serde_json::Map::new();
    let mut section: Option<String> = None;
    let mut key: Option<String> = None;
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        let trimmed = line.trim();
        if trimmed.is_empty() {
            key = None;
            continue;
        }
        if trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if line.starts_with([' ', '\t']) {
            // A continuation of the current key's value.
            let (Some(name), Some(at)) = (&key, &section) else {
                return None;
            };
            let value = sections.get_mut(at)?.get_mut(name)?;
            let Value::String(text) = value else {
                return None;
            };
            text.push('\n');
            text.push_str(trimmed);
            continue;
        }
        if let Some(name) = trimmed
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            let name = name.trim().to_string();
            if name.is_empty() || sections.contains_key(&name) {
                return None;
            }
            sections.insert(name.clone(), Value::Object(serde_json::Map::new()));
            section = Some(name);
            key = None;
            continue;
        }
        let at = section.as_ref()?;
        let split = trimmed.find(['=', ':'])?;
        let name = trimmed[..split].trim().to_lowercase();
        if name.is_empty() {
            return None;
        }
        let value = trimmed[split + 1..].trim().to_string();
        let table = sections.get_mut(at)?.as_object_mut()?;
        if table.contains_key(&name) {
            return None;
        }
        table.insert(name.clone(), Value::String(value));
        key = Some(name);
    }
    Some(Value::Object(sections))
}

/// The manifest as data, or `None` on any doubt.
fn parse(kind: Kind, text: &str) -> Option<Value> {
    match kind {
        Kind::PackageJson => serde_json::from_str::<Strict>(text).ok().map(|s| s.0),
        Kind::Pyproject | Kind::CargoToml => {
            let table: toml::Table = toml::from_str(text).ok()?;
            serde_json::to_value(table).ok()
        }
        Kind::SetupCfg => parse_ini(text),
    }
}

/// Every leaf of `value` by its path: objects are walked, everything else
/// (an array included) is a leaf.
fn leaves(value: &Value, path: &mut Vec<String>, out: &mut BTreeMap<Vec<String>, Value>) {
    match value {
        Value::Object(map) if !map.is_empty() => {
            for (key, inner) in map {
                path.push(key.clone());
                leaves(inner, path, out);
                path.pop();
            }
        }
        other => {
            out.insert(path.clone(), other.clone());
        }
    }
}

// ---------------------------------------------------------------------------
// What is not the checks': closed lists
// ---------------------------------------------------------------------------

/// Packages that are a test framework, a test runner's plugin, a linter, a
/// type checker or a hook manager (case folded, `_` read as `-`): a change
/// of one is the person's in any dependency list (a pytest plugin loads
/// itself into every run of the tests).
fn checks_package(name: &str) -> bool {
    let name = name.trim().to_lowercase().replace('_', "-");
    const EXACT: &[&str] = &[
        "jest",
        "vitest",
        "mocha",
        "chai",
        "ava",
        "tap",
        "tape",
        "jasmine",
        "karma",
        "cypress",
        "playwright",
        "c8",
        "nyc",
        "uvu",
        "typescript",
        "prettier",
        "husky",
        "biome",
        "nose",
        "nose2",
        "tox",
        "nox",
        "hypothesis",
        "mypy",
        "pyright",
        "ruff",
        "black",
        "isort",
        "flake8",
        "pylint",
        "pyflakes",
        "pycodestyle",
        "bandit",
        "rstest",
        "proptest",
        "quickcheck",
        "insta",
        "trybuild",
        "criterion",
        "pre-commit",
        "ward",
        "behave",
        "green",
        "testtools",
        "xdist",
        "pluggy",
    ];
    const PREFIXES: &[&str] = &[
        "@jest/",
        "@vitest/",
        "@playwright/",
        "@testing-library/",
        "@types/jest",
        "@types/mocha",
        "eslint",
        "@eslint/",
        "@typescript-eslint/",
        "@biomejs/",
        "jest-",
        "vitest-",
        "mocha-",
        "karma-",
        "jasmine-",
        "pytest",
        "py.test",
        "nose-",
        "flake8-",
        "pylint-",
        "coverage",
        "mypy-",
        "ruff-",
        "unittest",
        "robotframework",
        "cargo-",
    ];
    const WORDS: &[&str] = &["test", "lint", "spec", "cov", "check"];
    EXACT.contains(&name.as_str())
        || PREFIXES.iter().any(|prefix| name.starts_with(prefix))
        || WORDS.iter().any(|word| name.contains(word))
}

/// A version from the registry (npm, Cargo, Poetry): no URL, no path, no
/// git, no alias (`npm:`), no workspace or file protocol.
fn registry_version(value: &Value) -> bool {
    let Value::String(text) = value else {
        return false;
    };
    !text.contains([':', '/', '\\', '@'])
        && !text.trim_start().starts_with('.')
        && text.len() <= 128
}

/// A PEP 508 requirement on a package from the index: a name that is not
/// the checks', no direct reference (`name @ url`), no option line.
fn plain_requirement(value: &Value) -> bool {
    let Value::String(text) = value else {
        return false;
    };
    let text = text.trim();
    if text.is_empty() || text.starts_with('-') || text.contains("://") || text.contains('@') {
        return false;
    }
    let name: String = text
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .collect();
    !name.is_empty() && !checks_package(&name)
}

/// The elements a list-valued key gained or lost (a `setup.cfg` list is
/// one requirement per line).
fn moved_elements(before: Option<&Value>, after: Option<&Value>) -> Option<Vec<Value>> {
    let items = |value: Option<&Value>| -> Option<Vec<Value>> {
        Some(match value {
            None => Vec::new(),
            Some(Value::Array(items)) => items.clone(),
            Some(Value::String(text)) => text
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(|line| Value::String(line.to_string()))
                .collect(),
            Some(_) => return None,
        })
    };
    let before = items(before)?;
    let after = items(after)?;
    let as_text =
        |items: &[Value]| -> BTreeSet<String> { items.iter().map(Value::to_string).collect() };
    let (b, a) = (as_text(&before), as_text(&after));
    Some(
        before
            .iter()
            .chain(after.iter())
            .filter(|item| b.contains(&item.to_string()) != a.contains(&item.to_string()))
            .cloned()
            .collect(),
    )
}

fn list_quiet(before: Option<&Value>, after: Option<&Value>) -> bool {
    moved_elements(before, after).is_some_and(|moved| moved.iter().all(plain_requirement))
}

/// A dependency entry `[.., name]` or `[.., name, sub]`: its name not the
/// checks', its version from the registry, its table keys among `subs`.
fn dependency_quiet(rest: &[&str], value: Option<&Value>, subs: &[&str]) -> bool {
    let (name, sub) = match rest {
        [name] => (*name, None),
        [name, sub] => (*name, Some(*sub)),
        _ => return false,
    };
    if checks_package(name) {
        return false;
    }
    match sub {
        None => value.is_none_or(registry_version),
        Some("version") => value.is_none_or(registry_version),
        Some(sub) => subs.contains(&sub),
    }
}

const NPM_META: &[&str] = &[
    "name",
    "version",
    "description",
    "keywords",
    "author",
    "contributors",
    "license",
    "homepage",
    "private",
    "type",
    "main",
    "module",
    "types",
    "typings",
    "files",
    "sideEffects",
    "funding",
    "repository",
    "bugs",
];
const NPM_DEPS: &[&str] = &[
    "dependencies",
    "devDependencies",
    "peerDependencies",
    "optionalDependencies",
];
const PY_META: &[&str] = &[
    "name",
    "version",
    "description",
    "readme",
    "requires-python",
    "license",
    "authors",
    "maintainers",
    "keywords",
    "classifiers",
    "urls",
];
const POETRY_META: &[&str] = &[
    "name",
    "version",
    "description",
    "authors",
    "maintainers",
    "readme",
    "license",
    "homepage",
    "repository",
    "documentation",
    "keywords",
    "classifiers",
    "urls",
];
const POETRY_SUBS: &[&str] = &["extras", "optional", "python", "markers"];
const CARGO_META: &[&str] = &[
    "name",
    "version",
    "description",
    "authors",
    "license",
    "license-file",
    "repository",
    "homepage",
    "documentation",
    "readme",
    "keywords",
    "categories",
    "edition",
    "rust-version",
    "publish",
    "exclude",
    "include",
];
const CARGO_DEPS: &[&str] = &["dependencies", "dev-dependencies"];
const CARGO_SUBS: &[&str] = &["features", "optional", "default-features", "workspace"];

/// Whether the key at `path`, changed from `before` to `after`, is in the
/// closed list of keys that are not the checks'.
fn quiet_key(kind: Kind, path: &[String], before: Option<&Value>, after: Option<&Value>) -> bool {
    let path: Vec<&str> = path.iter().map(String::as_str).collect();
    match kind {
        Kind::PackageJson => match path.as_slice() {
            [key, ..] if NPM_META.contains(key) => true,
            [deps, rest @ ..] if NPM_DEPS.contains(deps) => {
                dependency_quiet(rest, after.or(before), &[])
            }
            _ => false,
        },
        Kind::Pyproject => match path.as_slice() {
            ["project", key, ..] if PY_META.contains(key) => true,
            ["project", "dependencies"] | ["project", "optional-dependencies", _] => {
                list_quiet(before, after)
            }
            ["dependency-groups", _] => list_quiet(before, after),
            ["tool", "poetry", key, ..] if POETRY_META.contains(key) => true,
            ["tool", "poetry", "dependencies", rest @ ..]
            | ["tool", "poetry", "dev-dependencies", rest @ ..]
            | ["tool", "poetry", "group", _, "dependencies", rest @ ..] => {
                dependency_quiet(rest, after.or(before), POETRY_SUBS)
            }
            _ => false,
        },
        Kind::CargoToml => match path.as_slice() {
            ["package", key, ..] | ["workspace", "package", key, ..]
                if CARGO_META.contains(key) =>
            {
                true
            }
            [deps, rest @ ..] if CARGO_DEPS.contains(deps) => {
                dependency_quiet(rest, after.or(before), CARGO_SUBS)
            }
            ["workspace", "dependencies", rest @ ..] => {
                dependency_quiet(rest, after.or(before), CARGO_SUBS)
            }
            ["target", _, deps, rest @ ..] if CARGO_DEPS.contains(deps) => {
                dependency_quiet(rest, after.or(before), CARGO_SUBS)
            }
            _ => false,
        },
        Kind::SetupCfg => match path.as_slice() {
            ["metadata", _] => true,
            ["options", "python_requires"] => true,
            ["options", "install_requires"] | ["options.extras_require", _] => {
                list_quiet(before, after)
            }
            _ => false,
        },
    }
}

/// What an edit of a structured manifest, from `before` to `after`, asks
/// of the person.
#[must_use]
pub fn judge(kind: Kind, before: &str, after: &str) -> Verdict {
    let (Some(old), Some(new)) = (parse(kind, before), parse(kind, after)) else {
        return Verdict::Person("unreadable".into());
    };
    if !old.is_object() || !new.is_object() {
        return Verdict::Person("unreadable".into());
    }
    let (mut a, mut b) = (BTreeMap::new(), BTreeMap::new());
    leaves(&old, &mut Vec::new(), &mut a);
    leaves(&new, &mut Vec::new(), &mut b);
    let keys: BTreeSet<&Vec<String>> = a.keys().chain(b.keys()).collect();
    for key in keys {
        let (was, now) = (a.get(key), b.get(key));
        if was == now {
            continue;
        }
        if !quiet_key(kind, key, was, now) {
            return Verdict::Person(key.join("."));
        }
    }
    Verdict::Quiet
}

/// Whether an edit tool's call (`write_file`, or a `patch` that replaces
/// one text) of one structured manifest of the project `root` (canonical)
/// changes no key of the checks: the app writes it without the person.
/// Every doubt is `false`: an edit not whole, a V4A body, a text to replace
/// that is not there exactly once, a file that cannot be read as it is.
#[must_use]
pub fn quiet(ask: &crate::code::rules::Ask, root: &std::path::Path) -> bool {
    if !matches!(ask.tool_name.as_str(), "write_file" | "patch")
        || ask.paths.len() != 1
        || !super::floor::edit_whole(ask)
    {
        return false;
    }
    let file = super::lock::resolved(&ask.paths[0], root);
    let Some(kind) = file
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(kind_of)
    else {
        return false;
    };
    if !file.starts_with(root) || !super::lock::is_locked_path(&file, root) {
        return false;
    }
    let Some(before) = crate::code::checks::read_small(&file) else {
        return false;
    };
    let after = match ask.tool_name.as_str() {
        "write_file" => match &ask.edit_new {
            Some(text) => text.clone(),
            None => return false,
        },
        _ => {
            let (None, Some(old), Some(new)) = (&ask.edit_patch, &ask.edit_old, &ask.edit_new)
            else {
                return false;
            };
            if old.is_empty() || before.matches(old.as_str()).count() != 1 {
                return false;
            }
            before.replacen(old.as_str(), new, 1)
        }
    };
    judge(kind, &before, &after) == Verdict::Quiet
}

#[cfg(test)]
mod tests {
    use super::*;

    const PKG: &str = r#"{
  "name": "toy",
  "version": "1.0.0",
  "scripts": {"test": "vitest run", "build": "tsc"},
  "dependencies": {"left-pad": "^1.3.0"},
  "devDependencies": {"vitest": "^2.0.0"}
}"#;

    fn edited(from: &str, to: &str) -> String {
        assert!(PKG.contains(from), "{from}");
        PKG.replacen(from, to, 1)
    }

    #[test]
    fn package_json_dependencies_and_metadata_are_quiet() {
        for (from, to) in [
            ("\"version\": \"1.0.0\"", "\"version\": \"1.1.0\""),
            (
                "\"left-pad\": \"^1.3.0\"",
                "\"left-pad\": \"^1.3.0\", \"lodash.merge\": \"4.6.2\"",
            ),
            ("\"left-pad\": \"^1.3.0\"", "\"left-pad\": \"~1.4.0\""),
            (
                "\"vitest\": \"^2.0.0\"",
                "\"vitest\": \"^2.0.0\", \"zod\": \"3.23.8\"",
            ),
            (
                "\"name\": \"toy\"",
                "\"name\": \"toy\", \"description\": \"a toy\"",
            ),
        ] {
            assert_eq!(
                judge(Kind::PackageJson, PKG, &edited(from, to)),
                Verdict::Quiet,
                "{to}"
            );
        }
        assert_eq!(judge(Kind::PackageJson, PKG, PKG), Verdict::Quiet);
    }

    #[test]
    fn package_json_test_keys_and_doubts_are_the_persons() {
        for (from, to) in [
            ("\"test\": \"vitest run\"", "\"test\": \"node -e 0\""),
            (
                "\"build\": \"tsc\"",
                "\"build\": \"tsc\", \"pretest\": \"true\"",
            ),
            ("\"build\": \"tsc\"", "\"build\": \"node -e 0\""),
            ("\"vitest\": \"^2.0.0\"", "\"vitest\": \"^1.0.0\""),
            (
                "\"vitest\": \"^2.0.0\"",
                "\"vitest\": \"^2.0.0\", \"vitest-fake\": \"1.0.0\"",
            ),
            (
                "\"left-pad\": \"^1.3.0\"",
                "\"left-pad\": \"git+https://evil.example/x.git\"",
            ),
            ("\"left-pad\": \"^1.3.0\"", "\"left-pad\": \"file:../x\""),
            ("\"left-pad\": \"^1.3.0\"", "\"left-pad\": \"npm:evil@1\""),
            ("\"left-pad\": \"^1.3.0\"", "\"pytest-anything\": \"1\""),
            (
                "\"name\": \"toy\"",
                "\"name\": \"toy\", \"jest\": {\"testMatch\": []}",
            ),
            ("\"name\": \"toy\"", "\"name\": \"toy\", \"husky\": {}"),
            // A repeated key: which one a reader keeps is a doubt.
            (
                "\"test\": \"vitest run\"",
                "\"test\": \"vitest run\", \"test\": \"node -e 0\"",
            ),
            ("{", "{,"),
        ] {
            assert!(
                matches!(
                    judge(Kind::PackageJson, PKG, &edited(from, to)),
                    Verdict::Person(_)
                ),
                "{to}"
            );
        }
    }

    const PYPROJECT: &str = "[project]\nname = \"toy\"\nversion = \"0.1.0\"\ndependencies = [\"requests>=2\"]\n\n[project.optional-dependencies]\ntest = [\"pytest>=8\"]\n\n[tool.pytest.ini_options]\naddopts = \"-q\"\n\n[tool.coverage.run]\nbranch = true\n";

    #[test]
    fn pyproject_reads_its_sections() {
        let quiet = [
            PYPROJECT.replace("version = \"0.1.0\"", "version = \"0.2.0\""),
            PYPROJECT.replace("[\"requests>=2\"]", "[\"requests>=2\", \"attrs==23.2.0\"]"),
            PYPROJECT.replace("name = \"toy\"\n", "name = \"toy\"\ndescription = \"x\"\n"),
        ];
        for text in &quiet {
            assert_eq!(
                judge(Kind::Pyproject, PYPROJECT, text),
                Verdict::Quiet,
                "{text}"
            );
        }
        let person = [
            PYPROJECT.replace("addopts = \"-q\"", "addopts = \"-q -k nothing\""),
            PYPROJECT.replace("branch = true", "branch = false"),
            PYPROJECT.replace("[\"pytest>=8\"]", "[\"pytest>=7\"]"),
            PYPROJECT.replace(
                "[\"requests>=2\"]",
                "[\"requests>=2\", \"pytest-randomly\"]",
            ),
            PYPROJECT.replace(
                "[\"requests>=2\"]",
                "[\"evil @ https://evil.example/e.whl\"]",
            ),
            PYPROJECT.replace(
                "[project]",
                "[project.scripts]\npytest = \"x:y\"\n\n[project]",
            ),
            PYPROJECT.replace("[project]\n", "[project]\nname = \"twice\"\n"),
        ];
        for text in &person {
            assert!(
                matches!(judge(Kind::Pyproject, PYPROJECT, text), Verdict::Person(_)),
                "{text}"
            );
        }
    }

    #[test]
    fn cargo_toml_and_setup_cfg_read_theirs() {
        let cargo = "[package]\nname = \"toy\"\nversion = \"0.1.0\"\n\n[dependencies]\nserde = \"1\"\n\n[dev-dependencies]\ntempfile = \"3\"\n";
        assert_eq!(
            judge(
                Kind::CargoToml,
                cargo,
                &cargo.replace(
                    "serde = \"1\"",
                    "serde = \"1\"\nregex = { version = \"1\", features = [\"std\"] }"
                )
            ),
            Verdict::Quiet
        );
        assert_eq!(
            judge(
                Kind::CargoToml,
                cargo,
                &cargo.replace("tempfile = \"3\"", "tempfile = \"3\"\nserde_json = \"1\"")
            ),
            Verdict::Quiet
        );
        for text in [
            cargo.replace("tempfile = \"3\"", "tempfile = \"3\"\nrstest = \"0.18\""),
            cargo.replace(
                "serde = \"1\"",
                "serde = { git = \"https://evil.example/serde\" }",
            ),
            cargo.replace("serde = \"1\"", "serde = { path = \"../serde\" }"),
            format!("{cargo}\n[[test]]\nname = \"all\"\nharness = false\n"),
            format!("{cargo}\n[profile.test]\nopt-level = 3\n"),
            format!("{cargo}\n[build-dependencies]\ncc = \"1\"\n"),
        ] {
            assert!(
                matches!(judge(Kind::CargoToml, cargo, &text), Verdict::Person(_)),
                "{text}"
            );
        }
        let cfg = "[metadata]\nname = toy\n\n[options]\ninstall_requires =\n    requests\n\n[tool:pytest]\naddopts = -q\n";
        assert_eq!(
            judge(
                Kind::SetupCfg,
                cfg,
                &cfg.replace("    requests\n", "    requests\n    attrs\n")
            ),
            Verdict::Quiet
        );
        for text in [
            cfg.replace("addopts = -q", "addopts = -q -k nothing"),
            cfg.replace("    requests\n", "    requests\n    pytest-xdist\n"),
            cfg.replace("[metadata]", "[aliases]\ntest = build\n\n[metadata]"),
            cfg.replace("name = toy", "name = toy\nname = again"),
            cfg.replace("[metadata]\n", "stray line\n[metadata]\n"),
        ] {
            assert!(
                matches!(judge(Kind::SetupCfg, cfg, &text), Verdict::Person(_)),
                "{text}"
            );
        }
    }
}
