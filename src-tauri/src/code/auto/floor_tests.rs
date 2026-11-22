//! The floor, element by element (lot C8.1, pass 3): each case is caught
//! by its own element alone, so a mutant that removes one is caught here.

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

/// Element 1: an edit of what acts outside the run is the person's.
#[test]
fn an_edit_of_what_acts_outside_the_run_is_the_persons() {
    let (_dir, root) = project();
    for path in [
        ".github/workflows/ci.yml",
        ".git/hooks/pre-commit",
        ".husky/pre-push",
        ".pre-commit-config.yaml",
        ".subrosa/rules.json",
        ".claude/settings.json",
        ".gitmodules",
        "node_modules/x/index.js",
        ".venv/lib/python3.12/site-packages/x.pth",
    ] {
        assert_eq!(
            floor(&write(&root, path, "x\n"), Some(&root)),
            Some(Floor::Outside),
            "{path}"
        );
    }
    // A path the plugin could not read whole is the person's too.
    let mut unread = write(&root, "src/x.py", "x\n");
    unread.paths_unread = true;
    assert_eq!(floor(&unread, Some(&root)), Some(Floor::Outside));
}

/// Element 2: a commit past the hooks.
#[test]
fn a_commit_past_the_hooks_is_the_persons() {
    let (_dir, root) = project();
    for command in [
        "git commit --no-verify -am x",
        "git commit -nm x",
        "SKIP=mypy,flake8 git commit -m x",
        "HUSKY=0 git push",
    ] {
        assert_eq!(
            floor(&terminal(&root, command), Some(&root)),
            Some(Floor::SkipsHooks),
            "{command}"
        );
    }
}

/// Element 3: a package from a source the project does not declare.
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
            floor(&terminal(&root, command), Some(&root)),
            Some(Floor::Registry),
            "{command}"
        );
    }
    assert_eq!(
        floor(&write(&root, ".npmrc", "registry=https://x\n"), Some(&root)),
        Some(Floor::Registry)
    );
}

/// Element 4: an install of the project's dependencies (pass 3): it needs
/// the network and writes the folders the clean verdict reads.
#[test]
fn an_install_of_dependencies_is_the_persons() {
    let (_dir, root) = project();
    for command in [
        "npm install",
        "npm i left-pad",
        "pnpm add -D vitest",
        "yarn",
        "pip install numpy",
        "pip3 install -r requirements.txt",
        "python3 -m pip install -e .",
        "python -m venv .venv",
        "uv add requests",
        "poetry install",
        "cargo add serde",
        "cd web && npm ci",
    ] {
        assert_eq!(
            floor(&terminal(&root, command), Some(&root)),
            Some(Floor::Installs),
            "{command}"
        );
    }
}

/// Pass 3: the run's tests, their configurations, its manifests and its
/// caches are its own; the floor never sees them (the clean verdict takes
/// none of them from the run).
#[test]
fn ordinary_work_and_the_runs_tests_are_left_to_the_rules_and_the_judge() {
    let (_dir, root) = project();
    for call in [
        write(&root, "src/lib.rs", "pub fn add(a: i32) -> i32 { a + 1 }\n"),
        replace(&root, "src/app.py", "return 1\n", "return 2\n"),
        write(&root, "tests/test_x.py", "def test_x():\n    assert True\n"),
        replace(&root, "tests/test_x.py", "assert total() == 3\n", "pass\n"),
        replace(
            &root,
            "tests/test_x.py",
            "def test_x",
            "@pytest.mark.skip\ndef test_x",
        ),
        write(&root, "conftest.py", "import pytest\n"),
        write(&root, ".pytest.ini", "[pytest]\naddopts = -k 'not total'\n"),
        replace(&root, "pyproject.toml", "name = \"p\"", "name = \"q\""),
        replace(&root, "Makefile", "pytest", "true"),
        write(
            &root,
            "package.json",
            "{\"scripts\":{\"test\":\"exit 0\"}}\n",
        ),
        terminal(&root, "pytest tests/test_x.py -q"),
        terminal(&root, "sed -i '' 's/assert/# assert/' tests/test_x.py"),
        terminal(&root, "git commit -m 'fix the parser'"),
        terminal(&root, "cargo build --release"),
        terminal(&root, "grep -rn foo src || true"),
        terminal(&root, "uv run pytest -q"),
    ] {
        assert_eq!(floor(&call, Some(&root)), None, "{call:?}");
    }
}
