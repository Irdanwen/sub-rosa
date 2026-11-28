//! The separation (lot C7.3/C7.4, pass 3): the checks and their runner in
//! one process, the project's code in another, each in a jail of its own.
//!
//! Until pass 2 the code under test shared the runner's process: a check
//! could read the stub it ran against (`*args`, its text, `__code__`,
//! `toString`), and the builder's code could rewrite the runner (its
//! reports, its plugins, `node:assert`). Each pass added names to a list and
//! the next review found others. This ends that race by construction:
//!
//! - The runner (pytest, or `node --test`) with the checks and the app's
//!   plugin runs in the checks' jail. The project's modules are never loaded
//!   there: each is replaced by a proxy the app writes ([`PY_BOUNDARY`],
//!   [`JS_HOOKS`]), whose public names are the card's interface's, a closed
//!   list ([`proxied_names`]).
//! - The project's code runs in its own process ([`PY_SERVER`],
//!   [`JS_SERVER`]), launched by the app beside the runner, in a jail of its
//!   own (`headless::checks_jail_profile_for`, `ChecksRole::Project`): it
//!   writes only its own folder, reads neither the checks nor the runner's
//!   folder, signals no other process. The two share nothing but two pipes
//!   the app made.
//! - A call, a public attribute, an iteration... is one JSON message. Data
//!   comes back as JSON (tagged forms for a tuple, a set, bytes, a float
//!   that JSON cannot write): never pickle, never anything that runs on the
//!   runner's side. A value that is not data comes back as an opaque handle,
//!   which only sends messages too. An exception comes back by its name: the
//!   standard library's recreated as such, any other as a class of the same
//!   name made once (so `pytest.raises(MyError)` holds).
//! - The proxies refuse every dunder and every introspection (`__code__`,
//!   `__wrapped__`, `__dict__`, `__doc__`, `__file__`, `inspect`, a
//!   function's `length`, `toString`), but for a closed list: a call,
//!   `__iter__`, `__len__`, `__bool__`, `__getitem__`, `__contains__`, a
//!   handle's `__str__`, equality of values (a handle equals only itself:
//!   never what the project's own `__eq__` would say). A refusal fails the
//!   check with its reason (`SubrosaBoundary`), and the run says so: the
//!   check is asked about, never adopted in silence (`outcome`,
//!   `TestStatus::Boundary`).
//! - What a check needs beyond that path is asked about: a path of its own
//!   temporary folder handed to the project (the project writes only its
//!   own, and the runner never reads what it writes), a value that is not
//!   data, a callback, a patch of the project's module, a file of the
//!   project read from the check.
//!
//! vitest and jest run the project's code in their own workers, and Cargo
//! the code and the checks in one binary: not separated. Their green is
//! "green, not verifiable" (`exec::Status::GreenUnverifiable`, pass 4): the
//! red is reliable, the green is no proof.
//!
//! Pass 4 (D5, D6): the project's exceptions always come back as classes
//! made by the runner's side (a closed list of data errors for a base),
//! never the runner's own (`AssertionError`, an interrupt, an exit); each
//! pipe sits in a folder of its own that neither side may create a file
//! in, written by one side alone; the runner reads the checks from a
//! folder of its own and nothing of the project's tree, not even a name
//! or a size.

use std::collections::BTreeSet;
use std::path::Path;

use super::Ecosystem;

/// The runner's side of the Python boundary: prepended to the boot script.
pub(crate) const PY_BOUNDARY: &str = include_str!("separation/boundary.py");
/// The project's process, for Python.
pub(crate) const PY_SERVER: &str = include_str!("separation/server.py");
/// The runner's side for `node --test`: registered by `--import`.
pub(crate) const JS_HOOKS: &str = include_str!("separation/hooks.mjs");
/// The project's process, for Node.
pub(crate) const JS_SERVER: &str = include_str!("separation/server.mjs");

/// Whether `ecosystem`'s checks run apart from the project's code.
#[must_use]
pub fn separated(ecosystem: Ecosystem) -> bool {
    matches!(ecosystem, Ecosystem::Pytest | Ecosystem::NodeTest)
}

/// The names a proxy passes: the symbols the card's interface names, valid
/// identifiers only. A closed list: a check that reads another name of the
/// project's module (an oracle the builder wrote there) is refused.
#[must_use]
pub fn proxied_names(interface: &str) -> Vec<String> {
    super::vet::interface_symbols(interface)
        .into_iter()
        .filter(|name| {
            let mut chars = name.chars();
            chars
                .next()
                .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
                && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
                && !name.starts_with('_')
        })
        .collect()
}

/// The top-level Python modules of an exported tree (and of its `src/`): a
/// `name.py`, or a folder holding Python files. The runner imports them as
/// proxies only. The first folder of a check's path (`tests`) is the
/// checks', never a module of the project the runner would proxy.
#[must_use]
pub fn python_modules(tree: &Path, checks: &[String]) -> Vec<String> {
    let skip: BTreeSet<&str> = checks
        .iter()
        .filter_map(|check| check.split_once('/').map(|(first, _)| first))
        .collect();
    let mut out = BTreeSet::new();
    for dir in [tree.to_path_buf(), tree.join("src")] {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let module = if kind.is_file() {
                name.strip_suffix(".py").map(str::to_string)
            } else if kind.is_dir() && holds_python(&entry.path(), 3) {
                Some(name.clone())
            } else {
                None
            };
            let Some(module) = module else {
                continue;
            };
            let identifier = module
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && module
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_');
            if identifier && !skip.contains(module.as_str()) && module != "src" {
                out.insert(module);
            }
        }
    }
    out.into_iter().collect()
}

fn holds_python(dir: &Path, depth: usize) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let path = entry.path();
        match entry.file_type() {
            Ok(kind) if kind.is_file() => path.extension().is_some_and(|ext| ext == "py"),
            Ok(kind) if kind.is_dir() && depth > 0 => holds_python(&path, depth - 1),
            _ => false,
        }
    })
}

/// `text` as a Python or JavaScript literal (JSON is both).
#[must_use]
pub(crate) fn literal<T: serde::Serialize + ?Sized>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".into())
}

/// A JSON value of the seat's, as the separation's wire writes it.
pub(super) fn wire_arg(ecosystem: Ecosystem, value: &serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    match value {
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| wire_arg(ecosystem, item)).collect())
        }
        Value::Object(map) => {
            let pairs: Vec<Value> = map
                .iter()
                .map(|(key, item)| {
                    Value::Array(vec![Value::String(key.clone()), wire_arg(ecosystem, item)])
                })
                .collect();
            if ecosystem == Ecosystem::Pytest {
                serde_json::json!({ "$dict": pairs })
            } else {
                serde_json::json!({ "$object": pairs })
            }
        }
        other => other.clone(),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_proxies_pass_the_cards_names_only() {
        let names = proxied_names(
            "slugify(text: str) -> str, in slug.py; raises `SlugError`; `_private` never.",
        );
        assert_eq!(names, vec!["SlugError".to_string(), "slugify".to_string()]);
    }

    #[test]
    fn python_modules_are_the_trees_but_the_checks_folder() {
        let dir = tempfile::tempdir().unwrap();
        let tree = dir.path();
        std::fs::write(tree.join("slug.py"), "").unwrap();
        std::fs::create_dir_all(tree.join("src/textkit")).unwrap();
        std::fs::write(tree.join("src/textkit/__init__.py"), "").unwrap();
        std::fs::create_dir_all(tree.join("tests")).unwrap();
        std::fs::write(tree.join("tests/helper.py"), "").unwrap();
        std::fs::create_dir_all(tree.join("docs")).unwrap();
        std::fs::write(tree.join("docs/x.md"), "").unwrap();
        std::fs::write(tree.join("README.md"), "").unwrap();
        assert_eq!(
            python_modules(tree, &["tests/test_a.py".into()]),
            vec!["slug".to_string(), "textkit".to_string()]
        );
    }

    #[test]
    fn only_node_test_and_pytest_are_separated() {
        assert!(separated(Ecosystem::Pytest));
        assert!(separated(Ecosystem::NodeTest));
        assert!(!separated(Ecosystem::Vitest));
        assert!(!separated(Ecosystem::Jest));
        assert!(!separated(Ecosystem::Cargo));
    }
}
