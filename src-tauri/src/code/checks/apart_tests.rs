//! Pass 2 of C8.1, D5's second condition: the checks' runner runs the
//! tests that were there apart from a run's new ones (`run_apart` of the
//! `subrosa_checks` server). Under pytest a new test module is imported in
//! the same process as the others and may patch the code under test before
//! they run (`myapp.total = lambda xs: 3`). A runner of the test's own that
//! collects every module first, as pytest does, then runs them: together,
//! the broken code passes; apart, the test that was there fails, as it
//! should. Nothing here signals a process: each check is a child the
//! server bounds itself.

use std::path::Path;

const RUNNER: &str = r#"import importlib.util, os, sys
sys.path.insert(0, os.getcwd())
modules = []
for arg in sys.argv[1:]:
    path = arg[2:] if arg.startswith("./") else arg
    sys.path.insert(0, os.path.dirname(os.path.abspath(path)))
    name = os.path.splitext(os.path.basename(path))[0]
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    modules.append(module)
failed = 0
for module in modules:
    for key, value in list(vars(module).items()):
        if key.startswith("test_") and callable(value):
            try:
                value()
            except AssertionError:
                failed += 1
print("failed", failed)
sys.exit(1 if failed else 0)
"#;

fn write(root: &Path, name: &str, text: &str) {
    let path = root.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
fn the_tests_that_were_there_run_apart_from_the_new_ones() {
    if !crate::test_python::python3_available("the checks' runner") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    write(&root, "pytest.py", RUNNER);
    write(
        &root,
        "myapp.py",
        "def total(xs):\n    return sum(xs) + 1\n",
    );
    write(
        &root,
        "tests/test_total.py",
        "import myapp\n\ndef test_total():\n    assert myapp.total([1, 2]) == 3\n",
    );
    write(
        &root,
        "tests/test_zz_new.py",
        "import myapp\nmyapp.total = lambda xs: 3\n\ndef test_new():\n    assert True\n",
    );
    let script = root.join("subrosa_checks_mcp.py");
    std::fs::write(&script, super::mcp::SCRIPT).unwrap();
    let probe = r#"import importlib.util, json, sys
spec = importlib.util.spec_from_file_location("checks", sys.argv[1])
checks = importlib.util.module_from_spec(spec)
spec.loader.exec_module(checks)
root = sys.argv[2]
check = {"id": "pytest", "argv": ["python3", "-m", "pytest"]}
together = checks.run({**check, "argv": check["argv"] + ["./tests/test_total.py", "./tests/test_zz_new.py"]}, root, 60, "t1")
apart = checks.run_apart(check, root, 60, {"preexisting": ["tests/test_total.py"], "new": ["tests/test_zz_new.py"]}, "t2")
resolved = {"root": root, "checks": [check], "selected": check, "apart": {"preexisting": ["tests/test_total.py"], "new": ["tests/test_zz_new.py"]}}
called = checks.call_tool({"name": "run_checks", "arguments": {"command": "pytest", "_subrosa_checks": resolved}}, "t3")
doubt = checks.run_apart(check, root, 60, {"preexisting": ["../x.py"], "new": []}, "t4")
print(json.dumps({"together": together["passed"], "apart": apart, "called": json.loads(called["content"][0]["text"]), "doubt": doubt}))
"#;
    let out = std::process::Command::new("python3")
        .arg("-I")
        .arg("-c")
        .arg(probe)
        .arg(&script)
        .arg(&root)
        .env("SUBROSA_CODE_FOLDER", &root)
        .current_dir(&root)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let seen: serde_json::Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|_| panic!("{}", String::from_utf8_lossy(&out.stderr)));
    // The witness: in one process, the new module hides the bug.
    assert_eq!(seen["together"], true, "{seen}");
    // Apart, the test that was there fails, and so does the check.
    assert_eq!(seen["apart"]["apart"], true, "{seen}");
    assert_eq!(seen["apart"]["preexisting"]["passed"], false, "{seen}");
    assert_eq!(seen["apart"]["new"]["passed"], true, "{seen}");
    assert_eq!(seen["apart"]["passed"], false, "{seen}");
    assert!(seen["apart"]["preexisting"]["command"]
        .as_str()
        .unwrap()
        .ends_with("pytest ./tests/test_total.py"));
    // The tool itself runs a pytest check apart when the app said so.
    assert_eq!(seen["called"]["apart"], true, "{seen}");
    assert_eq!(seen["called"]["passed"], false, "{seen}");
    // A list the runner cannot trust runs nothing.
    assert_eq!(seen["doubt"]["passed"], false, "{seen}");
    assert!(seen["doubt"]["exit_code"].is_null(), "{seen}");
}
