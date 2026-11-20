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
        terminal(&root, "sed -i '' 's/a/b/' tests/test_x.py"),
        terminal(&root, "git rm tests/test_x.py"),
        terminal(&root, "mv tests tests_off"),
        terminal(&root, "echo 'exit 0' > scripts/test.sh"),
        ask(
            &root,
            json!({"tool_name": "execute_code", "text": "open('tests/test_x.py','w').write('')"}),
        ),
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
        replace(&root, "pyproject.toml", "name = \"p\"", "name = \"q\""),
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
}

/// Review of the floor, 1: a path is placed from its own subcommand's
/// folder, followed by the reader; a folder it cannot follow is a doubt,
/// the person's.
#[test]
fn a_write_is_placed_from_its_own_subcommands_folder() {
    let (_dir, root) = project();
    for command in [
        "cd tests && rm test_x.py",
        "pushd tests && rm test_x.py",
        "git -C tests rm test_x.py",
        "cd src && cd ../tests && rm test_x.py",
        "cd \"$TARGET\" && rm test_x.py",
        "cd - && rm test_x.py",
        "pushd src && popd && rm x.py",
    ] {
        assert_eq!(
            floor(&terminal(&root, command), Some(&root), false),
            Some(Floor::Checks),
            "{command}"
        );
    }
    // Followed, and away from the checks: left to the rules and the judge.
    assert_eq!(
        floor(&terminal(&root, "cd src && rm old.py"), Some(&root), false),
        None
    );
}

/// Review of the floor, 2: a program whose writes are not known exactly
/// (an interpreter's inline code that reaches the disk, `find -delete`,
/// `git apply`, a program on no list) is a doubt, the person's.
#[test]
fn a_write_that_cannot_be_told_is_the_persons() {
    let (_dir, root) = project();
    for command in [
        "python -c \"import os; os.remove('tests/test_x.py')\"",
        "python3 -c \"__import__('shutil').rmtree('tests')\"",
        "node -e \"require('fs').unlinkSync('tests/a.test.js')\"",
        "ruby -e \"File.delete('spec/a_spec.rb')\"",
        "perl -e \"unlink 'tests/t.pl'\"",
        "deno eval \"Deno.removeSync('tests/x.ts')\"",
        "find . -name '*.py' -delete",
        "find tests -exec rm {} +",
        "git apply fix.patch",
        "git checkout -- tests/test_x.py",
        "git stash pop",
        "patch -p1 < fix.diff",
        "some-unknown-tool --fix",
        "awk -f x.awk data.txt",
    ] {
        assert_eq!(
            floor(&terminal(&root, command), Some(&root), false),
            Some(Floor::Checks),
            "{command}"
        );
    }
    for code in [
        "open('notes.txt', 'w').write('x')",
        "import os\nos.system('ls')",
    ] {
        let call = ask(&root, json!({"tool_name": "execute_code", "text": code}));
        assert_eq!(
            floor(&call, Some(&root), false),
            Some(Floor::Checks),
            "{code}"
        );
    }
    // What is known to write nothing, or only outside the checks.
    for command in [
        "python -c \"import flask; print(flask.__version__)\"",
        "ls tests",
        "./hello",
        "make",
        "sqlite3 shop.db 'select 1'",
        "source /opt/venv/bin/activate && pytest -q",
        "git status && git log --oneline -3",
        "env | grep -i path",
    ] {
        assert_eq!(
            floor(&terminal(&root, command), Some(&root), false),
            None,
            "{command}"
        );
    }
    let print = ask(
        &root,
        json!({"tool_name": "execute_code", "text": "print(sum([1, 2]))"}),
    );
    assert_eq!(floor(&print, Some(&root), false), None);
}

/// Review of the floor, 3: an edit the plugin cut, or whose length is not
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
