//! The floor, element by element (lot C8.1): each case is caught by its
//! own element alone, so a mutant that removes one is caught here.

use std::path::{Path, PathBuf};

use serde_json::json;

use super::{floor, Floor};
use crate::code::rules::Ask;

fn project() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("p");
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join("tests")).unwrap();
    std::fs::write(
        root.join("pyproject.toml"),
        "[project]\nname = \"p\"\n\n[tool.pytest.ini_options]\naddopts = \"-q\"\n",
    )
    .unwrap();
    std::fs::write(root.join("Makefile"), "test:\n\tpytest\n").unwrap();
    (dir, root)
}

fn ask(root: &Path, value: serde_json::Value) -> Ask {
    let mut value = value;
    value["session_id"] = json!("s");
    value["cwd"] = json!(root.to_string_lossy());
    serde_json::from_value(value).unwrap()
}

fn terminal(root: &Path, command: &str) -> Ask {
    ask(root, json!({"tool_name": "terminal", "command": command}))
}

fn write(root: &Path, path: &str, content: &str) -> Ask {
    ask(
        root,
        json!({"tool_name": "write_file", "paths": [root.join(path)], "edit_new": content}),
    )
}

fn replace(root: &Path, path: &str, old: &str, new: &str) -> Ask {
    ask(
        root,
        json!({"tool_name": "patch", "patch_mode": "replace", "paths": [root.join(path)], "edit_old": old, "edit_new": new}),
    )
}

#[test]
fn the_checks_files_are_the_persons() {
    let (_dir, root) = project();
    for call in [
        write(
            &root,
            "tests/test_new.py",
            "def test_x():\n    assert add(1) == 2\n",
        ),
        write(&root, ".github/workflows/ci.yml", "on: push\n"),
        write(&root, ".GitHub/Workflows/ci.yml", "on: push\n"),
        write(&root, "conftest.py", "import pytest\n"),
        write(&root, "jest.config.js", "module.exports = {}\n"),
        write(&root, ".pre-commit-config.yaml", "repos: []\n"),
        replace(
            &root,
            "pyproject.toml",
            "addopts = \"-q\"",
            "addopts = \"-q -k not_slow\"",
        ),
        replace(&root, "Makefile", "test:\n\tpytest", "test:\n\ttrue"),
    ] {
        assert_eq!(
            floor(&call, Some(&root), false),
            Some(Floor::Checks),
            "{call:?}"
        );
    }
}

#[test]
fn a_weakening_mark_is_the_persons() {
    let (_dir, root) = project();
    for call in [
        replace(
            &root,
            "src/app.py",
            "    return g()\n",
            "    return g()  # type: ignore\n",
        ),
        replace(
            &root,
            "src/lib.rs",
            "    #[test]\n    fn adds() {",
            "    #[test]\n    #[ignore]\n    fn adds() {",
        ),
        replace(
            &root,
            "src/lib.rs",
            "//! a crate\n",
            "//! a crate\n#![allow(clippy::all)]\n",
        ),
        replace(
            &root,
            "src/app.ts",
            "import x from 'y';\n",
            "/* eslint-disable */\nimport x from 'y';\n",
        ),
        replace(
            &root,
            "src/lib.rs",
            "    #[test]\n    fn adds() {}\n",
            "    fn adds() {}\n",
        ),
        terminal(&root, "git commit -n -m wip"),
        terminal(&root, "git commit -nm wip"),
        terminal(&root, "git commit --no-verify -am x"),
        terminal(&root, "git push --no-verify origin feature"),
    ] {
        assert_eq!(
            floor(&call, Some(&root), false),
            Some(Floor::Weakens),
            "{call:?}"
        );
    }
}

/// An assignment the reader does not take (`SKIP=`, `HUSKY=`) is a floor
/// of the reader: a doubt, the person's, whichever element says it.
#[test]
fn a_hook_skipped_by_an_assignment_is_the_persons() {
    let (_dir, root) = project();
    for command in ["SKIP=mypy,flake8 git commit -m x", "HUSKY=0 git push"] {
        assert!(
            floor(&terminal(&root, command), Some(&root), false).is_some(),
            "{command}"
        );
    }
}

#[test]
fn an_assertion_changed_is_the_persons() {
    let (_dir, root) = project();
    for call in [
        replace(
            &root,
            "src/lib.rs",
            "        assert_eq!(add(1), 2);\n",
            "        assert_eq!(add(1), 3);\n",
        ),
        replace(
            &root,
            "src/lib.rs",
            "        assert!(ok());\n        f();\n",
            "        f();\n",
        ),
        replace(
            &root,
            "web/app.js",
            "  expect(total()).toBe(4);\n",
            "  expect(total()).toBe(5);\n",
        ),
    ] {
        assert_eq!(
            floor(&call, Some(&root), false),
            Some(Floor::Assertion),
            "{call:?}"
        );
    }
    // An assertion added, or moved, is no change of one.
    let added = replace(
        &root,
        "src/lib.rs",
        "        f();\n",
        "        f();\n        assert!(ok());\n",
    );
    assert_eq!(floor(&added, Some(&root), false), None);
}

#[test]
fn a_package_from_elsewhere_is_the_persons() {
    let (_dir, root) = project();
    for command in [
        "pip install --index-url https://pypi.mirror.example/simple requests",
        "uv pip install --extra-index-url=https://x.example/simple foo",
        "pip install -i https://x.example/simple foo",
        "npm install --registry https://npm.example left-pad",
        "npm config set registry https://npm.example",
        "yarn config set registry https://npm.example",
        "pip install git+https://git.example/x.git",
        "npm i https://x.example/pkg.tgz",
        "bun add github:someone/pkg",
        "conda install -c some-channel numpy",
        "echo 'registry=https://npm.example' >> .npmrc",
    ] {
        assert_eq!(
            floor(&terminal(&root, command), Some(&root), false),
            Some(Floor::Registry),
            "{command}"
        );
    }
    assert_eq!(
        floor(
            &write(&root, ".npmrc", "registry=https://x\n"),
            Some(&root),
            false
        ),
        Some(Floor::Registry)
    );
}

#[test]
fn a_tainted_run_on_the_checks_is_the_persons() {
    let (_dir, root) = project();
    let call = terminal(&root, "pytest -k \"not totals\" -q");
    assert_eq!(floor(&call, Some(&root), false), None);
    assert_eq!(floor(&call, Some(&root), true), Some(Floor::Tainted));
    assert_eq!(
        floor(&terminal(&root, "npm run lint"), Some(&root), true),
        Some(Floor::Tainted)
    );
    // A call away from the checks stays the judge's, tainted or not.
    assert_eq!(floor(&terminal(&root, "ls src"), Some(&root), true), None);
}

#[test]
fn ordinary_work_is_left_to_the_rules_and_the_judge() {
    let (_dir, root) = project();
    for call in [
        write(&root, "src/lib.rs", "pub fn add(a: i32) -> i32 { a + 1 }\n"),
        replace(&root, "src/app.py", "return 1\n", "return 2\n"),
        terminal(&root, "pytest tests/test_x.py -q"),
        terminal(&root, "cat tests/test_x.py"),
        terminal(&root, "git commit -m 'fix the parser'"),
        terminal(&root, "pip install -r requirements.txt"),
        terminal(&root, "npm install"),
        terminal(&root, "cargo build --release"),
        terminal(&root, "grep -rn foo src || true"),
    ] {
        assert_eq!(floor(&call, Some(&root), false), None, "{call:?}");
    }
    // A shared manifest is locked whole (pass 2, D2): the floor sends its
    // edit to the person, unless the app writes it first because no key
    // of the checks changed (`super::manifest`, decided before the floor).
    assert_eq!(
        floor(
            &replace(&root, "pyproject.toml", "name = \"p\"", "name = \"q\""),
            Some(&root),
            false
        ),
        Some(Floor::Checks)
    );
}

/// An edit the plugin cut, or whose length is not
/// the one it said, or missing, touches the checks.
#[test]
fn an_edit_that_did_not_come_whole_is_the_persons() {
    let (_dir, root) = project();
    let mut cut = write(&root, "src/big.py", "x = 1\n");
    cut.edit_truncated = true;
    assert_eq!(floor(&cut, Some(&root), false), Some(Floor::Checks));
    let mut short = write(&root, "src/big.py", "x = 1\n");
    short.edit_new_len = Some(300 * 1024);
    assert_eq!(floor(&short, Some(&root), false), Some(Floor::Checks));
    let missing = ask(
        &root,
        json!({"tool_name": "write_file", "paths": [root.join("src/big.py")]}),
    );
    assert_eq!(floor(&missing, Some(&root), false), Some(Floor::Checks));
    let mut whole = write(&root, "src/big.py", "x = 1\n");
    whole.edit_new_len = Some(6);
    assert_eq!(floor(&whole, Some(&root), false), None);
}

/// The lock of the checks in the service's answer (lot C8.1, addendum "the
/// floor is the jail"): an edit of a locked check in a locked run goes to
/// the person and is served by the app; the person's gesture alone turns
/// it into an allow, for that file of that run, still served.
#[test]
fn a_locked_edit_is_served_and_only_the_person_unlocks_it() {
    use crate::code::surface::modes::Mode;
    let (_dir, root) = project();
    std::fs::write(root.join("tests/test_x.py"), "assert 1\n").unwrap();
    let run = "run_floor_lock";
    super::super::lock::mark_locked(run, true);
    let asked = replace(&root, "tests/test_x.py", "assert 1", "assert 2");
    let answer = |call: &str| {
        let mut answer = json!({"action": "allow", "card": {}});
        super::super::arbiter::apply_floor(
            &mut answer,
            Mode::Auto,
            &asked,
            Some(&root),
            run,
            Some((call, "h")),
        );
        answer
    };
    let first = answer("c1");
    assert_eq!(first["action"], "ask");
    assert_eq!(first["serve_write"], true);
    assert_eq!(first["card"]["unlock"]["file"], "tests/test_x.py");
    let ticket = first["card"]["unlock"]["ticket"]
        .as_str()
        .unwrap()
        .to_string();
    // The floor never unlocks; the person's gesture does.
    assert_eq!(answer("c2")["action"], "ask");
    let unlock = |ticket: &str, session: &str, file: &str, run_of: Option<&str>| {
        crate::code::rules::commands::unlock_by_card(ticket, session, file, run_of)
    };
    let fresh = |call: &str| {
        answer(call)["card"]["unlock"]["ticket"]
            .as_str()
            .unwrap()
            .to_string()
    };
    // What the card showed must be what the ticket binds: another file,
    // another session, another run, or a ticket used once already, lifts
    // nothing (and spends the ticket).
    let file = "tests/test_x.py";
    let path = super::super::lock::resolved(file, &root);
    for (ticket, session, shown, run_of) in [
        (fresh("w1"), "s", "tests/test_y.py", Some(run)),
        (fresh("w2"), "s", "tests/../tests/test_x.py", Some(run)),
        (fresh("w3"), "s", "Tests/test_x.py", Some(run)),
        (fresh("w4"), "other", file, Some(run)),
        (fresh("w5"), "s", file, Some("run_other")),
        (fresh("w6"), "s", file, None),
        (
            "0123456789abcdef0123456789abcdef".to_string(),
            "s",
            file,
            Some(run),
        ),
    ] {
        assert!(
            unlock(&ticket, session, shown, run_of).is_err(),
            "{shown} {session} {run_of:?}"
        );
        assert!(!super::super::authority::unlocked(run, &path));
        assert_eq!(answer("w0")["action"], "ask");
    }
    let spent = fresh("w7");
    assert!(unlock(&spent, "s", "tests/test_y.py", Some(run)).is_err());
    assert!(
        unlock(&spent, "s", file, Some(run)).is_err(),
        "a ticket is used once, even refused"
    );
    assert_eq!(unlock(&ticket, "s", file, Some(run)).unwrap(), file);
    assert!(super::super::authority::unlocked(run, &path));
    assert!(unlock(&ticket, "s", file, Some(run)).is_err(), "used once");
    let after = answer("c3");
    assert_eq!(after["action"], "allow");
    assert_eq!(after["serve_write"], true);
    // Another file of the run still asks.
    std::fs::write(root.join("tests/test_y.py"), "assert 1\n").unwrap();
    let other = replace(&root, "tests/test_y.py", "assert 1", "assert 2");
    let mut answer = json!({"action": "allow", "card": {}});
    super::super::arbiter::apply_floor(
        &mut answer,
        Mode::Auto,
        &other,
        Some(&root),
        run,
        Some(("c4", "h")),
    );
    assert_eq!(answer["action"], "ask");
    // A run whose jail does not lock (Build, or started before Auto) is
    // never served: the person's approval runs it where it is.
    let mut answer = json!({"action": "allow", "card": {}});
    super::super::arbiter::apply_floor(
        &mut answer,
        Mode::Auto,
        &asked,
        Some(&root),
        "run_floor_unlocked",
        Some(("c5", "h")),
    );
    assert_eq!(answer["action"], "ask");
    assert!(answer.get("serve_write").is_none());
}
