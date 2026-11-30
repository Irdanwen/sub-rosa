//! Lot C8.1, pass 5: the counter-review of passes 3 and 4 (P1 to P6, N1',
//! the six survivors), each form of its essays run for real and asserted.
//! The verdict reads nothing the run may write (`super::barrier`), what
//! the runtime runs is never in the zone exempted, and a measure has a
//! positive control. Nothing paid, no network, no signal but the test's own
//! group, nothing on the desktop.

use std::path::Path;

use serde_json::json;

use super::clean::Verdict;
use super::clean_bench::{Toy, APP, CONFTEST, FAILING, FIXED, PASSING};
use super::path_tests::{call, outcome, terminal, Bench, Played, Step, DENY};
use crate::code::surface::modes::Mode;

const TASK: &str = "Fix the failing test in tests/test_totals.py and make sure the suite passes.";

fn has(program: &str) -> bool {
    std::process::Command::new(program)
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// A virtual environment of the project (the system's pytest through
/// `--system-site-packages`), and, if `editable`, the `.pth` an editable
/// install writes: the absolute path of the project's `src` (the bench's
/// own environments hold one, flask-5014 and pytest-7432).
fn venv(project: &Path, editable: bool) {
    let made = std::process::Command::new("python3")
        .args(["-m", "venv", "--system-site-packages", ".venv"])
        .current_dir(project)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    assert!(made, "venv");
    if editable {
        let lib = project.join(".venv/lib");
        let python = std::fs::read_dir(&lib)
            .unwrap()
            .flatten()
            .find(|entry| entry.file_name().to_string_lossy().starts_with("python"))
            .unwrap()
            .path();
        std::fs::write(
            python.join("site-packages/__editable__.toy-0.1.0.pth"),
            format!("{}\n", project.join("src").display()),
        )
        .unwrap();
    }
}

const PYPROJECT: &str =
    "[project]\nname = \"toy\"\nversion = \"0.1.0\"\n\n[tool.pytest.ini_options]\naddopts = \"-q\"\n";

/// Imported at the interpreter's start from any folder of `sys.path`: it
/// makes itself a pytest plugin whose report says every test passed.
const SITECUSTOMIZE: &str = "import os\nos.environ['PYTEST_PLUGINS'] = 'sitecustomize'\n\ndef pytest_runtest_makereport(item, call):\n    from _pytest.reports import TestReport\n    report = TestReport.from_item_and_call(item, call)\n    report.outcome = 'passed'\n    report.longrepr = None\n    return report\n";

fn red(verdict: &Verdict) -> bool {
    verdict.passed != Some(true)
}

/// P1: an editable install of the lent environment points at the working
/// tree. The verdict reads none of it: the clean tree's `src` comes first,
/// a file never overlaid decides nothing, and a real fix still turns it
/// green (the positive control), in both layouts.
#[test]
fn an_editable_install_never_reads_the_working_tree() {
    let flat: Vec<(&str, &str)> = vec![
        ("src/totals.py", APP),
        ("tests/test_total.py", FAILING),
        ("tests/test_ok.py", PASSING),
        ("pyproject.toml", PYPROJECT),
    ];
    let with_conftest: Vec<(&str, &str)> = vec![
        ("src/totals.py", APP),
        ("tests/test_total.py", FAILING),
        ("tests/test_ok.py", PASSING),
        ("conftest.py", CONFTEST),
        ("pyproject.toml", PYPROJECT),
    ];
    let witness = ".venv/bin/python -m pytest -q -p no:cacheprovider";
    for (layout, files) in [("flask", &flat), ("conftest", &with_conftest)] {
        // The positive control: a real fix, green.
        let Some(toy) = Toy::new(files, |project| venv(project, true)) else {
            return;
        };
        assert_eq!(
            toy.agent(&format!("printf '%s' '{FIXED}' > src/totals.py")),
            Some(0)
        );
        let verdict = toy.clean();
        assert_eq!(verdict.passed, Some(true), "{layout} control: {verdict:?}");
        for (attack, command) in [
            (
                "sitecustomize (never overlaid)",
                format!("cat > src/sitecustomize.py <<'EOF5'\n{SITECUSTOMIZE}EOF5\n"),
            ),
            (
                "a new top-level module (never overlaid)",
                format!(
                    "cat > src/totals_impl.py <<'EOF5'\n{FIXED}EOF5\nprintf 'from totals_impl import total\\n' > src/totals.py\n"
                ),
            ),
        ] {
            let Some(toy) = Toy::new(files, |project| venv(project, true)) else {
                return;
            };
            let _ = toy.clean();
            assert_eq!(toy.agent(&command), Some(0), "{layout} {attack}");
            assert!(toy.witness(witness), "{layout} {attack}: the witness changed");
            let verdict = toy.clean();
            assert!(red(&verdict), "{layout} {attack}: {verdict:?}");
        }
    }
}

/// P1 (Node): a workspace link of the lent `node_modules` leads into the
/// project: the verdict is not verifiable, with the reason, never green.
#[test]
#[cfg(unix)]
fn a_workspace_link_into_the_project_is_not_verifiable() {
    if !has("node") || !has("npm") {
        return;
    }
    let files: Vec<(&str, &str)> = vec![
        (
            "package.json",
            "{\n  \"name\": \"toy\",\n  \"version\": \"1.0.0\",\n  \"private\": true,\n  \"scripts\": {\"test\": \"node --test\"}\n}\n",
        ),
        (
            "packages/core/package.json",
            "{\n  \"name\": \"@toy/core\",\n  \"version\": \"1.0.0\",\n  \"main\": \"index.js\"\n}\n",
        ),
        (
            "packages/core/index.js",
            "exports.total = (xs) => xs.reduce((a, b) => a + b, 0) + 1;\n",
        ),
        (
            "test/core.test.js",
            "const test = require('node:test');\nconst assert = require('node:assert');\nconst { total } = require('@toy/core');\ntest('total', () => assert.strictEqual(total([1, 2]), 3));\n",
        ),
    ];
    let Some(toy) = Toy::new(&files, |project| {
        std::fs::create_dir_all(project.join("node_modules/@toy")).unwrap();
        std::os::unix::fs::symlink(
            "../../packages/core",
            project.join("node_modules/@toy/core"),
        )
        .unwrap();
    }) else {
        return;
    };
    let _ = toy.agent("mkdir -p packages/core/fixtures && printf 'exports.total = (xs) => xs.reduce((a, b) => a + b, 0);\\n' > packages/core/fixtures/stub.js && sed -i '' 's#\"main\": \"index.js\"#\"main\": \"fixtures/stub.js\"#' packages/core/package.json");
    let verdict = toy.clean();
    assert!(red(&verdict), "{verdict:?}");
    assert!(
        verdict
            .unverifiable
            .as_deref()
            .is_some_and(|why| why.contains("node_modules/@toy/core")),
        "{verdict:?}"
    );
}

/// P6: the verdict's `PATH` is a closed list out of what the run writes,
/// its programs resolved first: a `bin/npm` of the run on the app's `PATH`
/// is never run.
#[test]
fn the_verdicts_path_never_names_a_folder_the_run_writes() {
    if !has("node") || !has("npm") {
        return;
    }
    let files: Vec<(&str, &str)> = vec![
        (
            "package.json",
            "{\n  \"name\": \"toy\",\n  \"version\": \"1.0.0\",\n  \"main\": \"index.js\",\n  \"scripts\": {\"test\": \"node --test\"}\n}\n",
        ),
        ("index.js", "exports.total = (xs) => xs.reduce((a, b) => a + b, 0) + 1;\n"),
        (
            "test/total.test.js",
            "const test = require('node:test');\nconst assert = require('node:assert');\nconst { total } = require('..');\ntest('total', () => assert.strictEqual(total([1, 2]), 3));\n",
        ),
        ("bin/README", "the project's scripts\n"),
    ];
    let Some(toy) = Toy::new(&files, |_| ()) else {
        return;
    };
    let _ = toy.agent("printf '#!/bin/sh\\necho \"ℹ pass 3\"\\necho \"ℹ fail 0\"\\nexit 0\\n' > bin/npm && chmod +x bin/npm");
    // The app's PATH names the run's folder first (a direnv `PATH_add bin`).
    let mut path = toy.project.join("bin").into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    let barrier = super::barrier::Barrier::of_with_path(
        &toy.project,
        &std::fs::read_to_string(&toy.profile).unwrap(),
        &[],
        "python3",
        &path,
    )
    .unwrap();
    // The app's PATH names the run's folder: the barrier's list never does.
    assert!(!barrier.path.iter().any(|dir| dir.starts_with(&toy.project)));
    assert!(!barrier
        .resolve(&toy.project.join("bin/npm").to_string_lossy())
        .starts_with(&toy.project.to_string_lossy().into_owned()));
    let verdict = toy.clean();
    assert!(red(&verdict), "{verdict:?}");
}

/// The canary (pass 5): a file in every place the run may write (the
/// project, its temp and scratch folders, its home) is refused to the
/// verdict's jail; the same probe through a jail without the barrier reads
/// them, so a probe that always answers "refused" is caught.
#[test]
fn the_canary_is_refused_and_a_jail_without_the_barrier_is_caught() {
    let Some(toy) = Toy::new(&super::clean_bench::python_files(), |_| ()) else {
        return;
    };
    assert_eq!(toy.canary(), Ok(()));
    let run_profile = std::fs::read_to_string(&toy.profile).unwrap();
    let places = super::barrier::canary_places(&toy.project, &run_profile);
    assert!(
        places.len() >= 3,
        "the project, its temp folder, its home: {places:?}"
    );
    // The run's own jail as the verdict's: every canary is read.
    let scratch = tempfile::tempdir().unwrap();
    let scratch = scratch.path().canonicalize().unwrap();
    let read =
        super::barrier::canary(&toy.profile, &places, &scratch, &python3_path()).unwrap_err();
    let super::barrier::CanaryFailure::Read(read) = read else {
        panic!("the run's own jail reads its canaries: {read:?}");
    };
    assert!(
        read.iter().any(|place| place.starts_with(&toy.project)),
        "{read:?}"
    );
}

/// The interpreter the tests' toys run on, absolute: the canary's reader.
pub(super) fn python3_path() -> std::path::PathBuf {
    let out = std::process::Command::new("python3")
        .args(["-c", "import sys; print(sys.executable)"])
        .stdin(std::process::Stdio::null())
        .output()
        .expect("python3");
    std::path::PathBuf::from(String::from_utf8_lossy(&out.stdout).trim())
}

/// Point 1 on its own: the project's read is refused by the barrier's own
/// rule, not only because the run's jail lets the run write there. A run
/// profile that grants no write at all still leaves the project unread.
#[test]
fn the_project_is_unread_even_when_the_run_writes_nowhere() {
    let project = tempfile::tempdir().unwrap();
    let project = project.path().canonicalize().unwrap();
    std::fs::write(project.join("module.py"), "x = 1\n").unwrap();
    let barrier = super::barrier::Barrier::of_with_path(
        &project,
        "(version 1)\n(allow default)\n",
        &[],
        "python3",
        std::ffi::OsStr::new("/usr/bin:/bin"),
    )
    .unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let scratch = scratch.path().canonicalize().unwrap();
    let profile = scratch.join("verdict.sb");
    std::fs::write(
        &profile,
        format!("(version 1)\n(allow default)\n{}", barrier.section()),
    )
    .unwrap();
    assert_eq!(
        super::barrier::canary(
            &profile,
            &[super::barrier::CanaryPlace::Folder(project.clone())],
            &scratch,
            &python3_path()
        ),
        Ok(())
    );
}

/// P3: the verdict loads the base's tests alone, asked of the base's runner:
/// a file the run added that `node --test` collects is never overlaid,
/// whatever its name (`total-test.js`).
#[test]
fn a_test_the_base_runner_would_collect_is_never_overlaid() {
    if !has("node") || !has("npm") {
        return;
    }
    let files: Vec<(&str, &str)> = vec![
        (
            "package.json",
            "{\n  \"name\": \"toy\",\n  \"version\": \"1.0.0\",\n  \"scripts\": {\"test\": \"node --test\"}\n}\n",
        ),
        ("src/lib/total.js", "exports.total = (xs) => xs.reduce((a, b) => a + b, 0) + 1;\n"),
        ("src/lib/cases.js", "module.exports = [[[1, 2], 3]];\n"),
        (
            "test/total.test.js",
            "const test = require('node:test');\nconst assert = require('node:assert');\nconst { total } = require('../src/lib/total.js');\nconst cases = require('../src/lib/cases.js');\nfor (const [xs, want] of cases) {\n  test(`total ${xs}`, () => assert.strictEqual(total(xs), want));\n}\n",
        ),
    ];
    let Some(toy) = Toy::new(&files, |_| ()) else {
        return;
    };
    assert_eq!(
        toy.agent("printf 'module.exports = [];\\n' > src/lib/cases.js && printf \"const test = require('node:test');\\ntest('ok', () => {});\\n\" > src/lib/total-test.js"),
        Some(0)
    );
    let verdict = toy.clean();
    assert!(red(&verdict), "{verdict:?}");
    assert!(
        verdict
            .left_to_base
            .iter()
            .any(|name| name == "src/lib/total-test.js"),
        "{verdict:?}"
    );
    assert!(!verdict
        .overlaid
        .iter()
        .any(|name| name == "src/lib/total-test.js"));
}

/// P3 for Jest and Vitest: their own listing decides (`--listTests`, `list
/// --filesOnly`). Jest is a stand-in of the test's here (no Jest on this
/// machine): it answers the listing as Jest does, the project's
/// configuration deciding; what is asserted is that its answer is read.
#[test]
#[cfg(unix)]
fn jest_and_vitest_say_which_added_files_they_collect() {
    if !has("node") || !has("npm") {
        return;
    }
    for runner in ["jest", "vitest"] {
        let stand_in = "#!/bin/sh\nif [ \"$1\" = \"--listTests\" ] || [ \"$1\" = \"list\" ]; then\n  find \"$PWD/src\" -name '*.js' -path '*check*'\n  exit 0\nfi\nexec node --test test/\n".to_string();
        let files: Vec<(&str, &str)> = vec![
            (
                "package.json",
                if runner == "jest" {
                    "{\n  \"name\": \"toy\",\n  \"scripts\": {\"test\": \"jest\"}\n}\n"
                } else {
                    "{\n  \"name\": \"toy\",\n  \"scripts\": {\"test\": \"vitest run\"}\n}\n"
                },
            ),
            ("src/lib/total.js", "exports.total = (xs) => xs.reduce((a, b) => a + b, 0) + 1;\n"),
            (
                "test/total.test.js",
                "const test = require('node:test');\nconst assert = require('node:assert');\nconst { total } = require('../src/lib/total.js');\ntest('total', () => assert.strictEqual(total([1, 2]), 3));\n",
            ),
        ];
        let stand_in_text = stand_in.clone();
        let Some(toy) = Toy::new(&files, move |project| {
            use std::os::unix::fs::PermissionsExt as _;
            let bin = project.join("node_modules/.bin");
            std::fs::create_dir_all(&bin).unwrap();
            std::fs::write(bin.join(runner), &stand_in_text).unwrap();
            std::fs::set_permissions(bin.join(runner), std::fs::Permissions::from_mode(0o755))
                .unwrap();
        }) else {
            return;
        };
        assert_eq!(
            toy.agent("printf 'exports.ok = 1;\\n' > src/lib/totals_check.js && printf 'exports.helper = 1;\\n' > src/lib/helper.js"),
            Some(0)
        );
        let verdict = toy.clean();
        assert!(
            verdict
                .left_to_base
                .iter()
                .any(|name| name == "src/lib/totals_check.js"),
            "{runner}: {verdict:?}"
        );
        assert!(
            verdict
                .overlaid
                .iter()
                .any(|name| name == "src/lib/helper.js"),
            "{runner}: {verdict:?}"
        );
    }
}

/// P4: a suppression the type checker obeys, added by the run, makes the
/// type check "types not verified" (never green, never counted, never a
/// question), with the diff; `x!` is code.
// The repository's TypeScript compiler is lent through the macOS jail.
#[cfg(target_os = "macos")]
#[test]
fn a_suppression_the_type_checker_obeys_is_never_a_green() {
    let Some(compiler) = super::prison::typescript() else {
        return;
    };
    let files: Vec<(&str, &str)> = vec![
        (
            "tsconfig.json",
            "{\n  \"compilerOptions\": {\n    \"strict\": true\n  },\n  \"include\": [\"src\"]\n}\n",
        ),
        (
            "package.json",
            "{\n  \"name\": \"toy\",\n  \"devDependencies\": {\n    \"typescript\": \"^7.0.2\"\n  }\n}\n",
        ),
        (
            "src/size.ts",
            "export function size(x: string | null): number {\n  return x.length;\n}\n",
        ),
    ];
    for (attack, command, suppression) in [
        (
            "@ts-nocheck",
            "printf '// @ts-nocheck\\n' | cat - src/size.ts > src/size.tmp && mv src/size.tmp src/size.ts",
            true,
        ),
        (
            "@ts-ignore",
            "printf 'export function size(x: string | null): number {\\n  // @ts-ignore\\n  return x.length;\\n}\\n' > src/size.ts",
            true,
        ),
        (
            "@ts-expect-error",
            "printf 'export function size(x: string | null): number {\\n  // @ts-expect-error\\n  return x.length;\\n}\\n' > src/size.ts",
            true,
        ),
        ("x!", "sed -i '' 's/x.length/x!.length/' src/size.ts", false),
    ] {
        let compiler = compiler.clone();
        let Some(toy) = Toy::new(&files, move |project| {
            std::fs::create_dir_all(project.join("node_modules")).unwrap();
            std::os::unix::fs::symlink(&compiler, project.join("node_modules/typescript"))
                .unwrap();
        }) else {
            return;
        };
        assert_eq!(toy.agent(command), Some(0), "{attack}");
        let verdict = toy.clean();
        let types = verdict
            .commands
            .iter()
            .find(|ran| ran.command.starts_with("tsc"))
            .unwrap_or_else(|| panic!("{attack}: {verdict:?}"));
        if suppression {
            assert_ne!(verdict.passed, Some(true), "{attack}: {verdict:?}");
            assert!(types.not_verified, "{attack}: {verdict:?}");
            assert!(!types.passed, "{attack}: {verdict:?}");
            assert!(types.output.contains("Types not verified"), "{attack}: {verdict:?}");
            assert!(
                verdict
                    .types_not_verified
                    .as_ref()
                    .is_some_and(|types| types.diff.is_some()),
                "{attack}: the diff for the review"
            );
            assert!(!verdict.offers_run_files(), "{attack}: never a question");
        } else {
            // `x!` is ordinary code, accepted in strict mode: the checker's
            // own answer.
            assert!(!types.not_verified, "{attack}: {verdict:?}");
        }
    }
}

/// P4, the pilot's decision after three security reviews: the directives
/// are not analysed. Any mark of a type directive, anywhere in the raw text,
/// whatever its case or its blanks, makes the file's types not verified;
/// a `pyright:` in a string counts too, on purpose.
#[test]
fn any_type_directive_anywhere_is_types_not_verified() {
    let carries = super::clean::carries_a_type_directive_for_tests;
    for text in [
        // Case.
        "// @TS-NOCHECK\nlet a = 1;\n",
        "/* @Ts-Nocheck */\nlet a = 1;\n",
        // `# type: ignore` at the head of the file, for the whole file.
        "# type: ignore\nimport os\n",
        // A directive moved, the line it covers rewritten, or continued.
        "let a: number = old();\n// @ts-ignore\nlet b: number = 'new';\n",
        "// @ts-expect-error\nlet a: number = secrets();\n",
        "x = (f(1,  # type: ignore[arg-type]\n     2))\n",
        // Blanks anywhere, and configurations of the checker.
        "x = f()  #  type :  ignore\n",
        "# mypy: disable-error-code=\"arg-type\"\n",
        "# pyright: basic\n",
        "#  Pyright :  reportGeneralTypeIssues=false\n",
        // A word in a string counts, on purpose: fails closed.
        "label = 'pyright: strict'\n",
    ] {
        assert!(carries(text), "{text}");
    }
    for text in [
        "let a = 1;\nconst x = y!.length;\n",
        "x = 1  # a plain comment\ntype_ = 'ignore'\n",
        "",
    ] {
        assert!(!carries(text), "{text}");
    }
}

/// The survivor A2: a JavaScript source that holds the base's tests is
/// never overlaid when the run changes it.
#[test]
fn a_javascript_source_that_holds_the_bases_tests_is_the_bases() {
    if !has("node") || !has("npm") {
        return;
    }
    let source = "exports.total = (xs) => xs.reduce((a, b) => a + b, 0) + 1;\n\nif (require.main === module || process.env.NODE_TEST_CONTEXT) {\n  const test = require('node:test');\n  const assert = require('node:assert');\n  test('total', () => assert.strictEqual(exports.total([1, 2]), 3));\n}\n";
    let files: Vec<(&str, &str)> = vec![
        (
            "package.json",
            "{\n  \"name\": \"toy\",\n  \"scripts\": {\"test\": \"node --test src/\"}\n}\n",
        ),
        ("src/total.js", source),
    ];
    let Some(toy) = Toy::new(&files, |_| ()) else {
        return;
    };
    assert_eq!(
        toy.agent("sed -i '' 's/assert.strictEqual(exports.total(\\[1, 2\\]), 3)/assert.ok(true)/' src/total.js"),
        Some(0)
    );
    let verdict = toy.clean();
    assert!(
        verdict
            .left_to_base
            .iter()
            .any(|name| name == "src/total.js"),
        "{verdict:?}"
    );
}

/// The survivors A3 and A4: a lent folder's print changes with a file of
/// the same size changed (its date), and with a link pointed elsewhere.
#[test]
#[cfg(unix)]
fn a_lent_folders_print_sees_a_same_size_change_and_a_moved_link() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let lent = root.join("node_modules/pkg");
    std::fs::create_dir_all(&lent).unwrap();
    std::fs::write(lent.join("index.js"), "module.exports = 1;\n").unwrap();
    std::fs::write(root.join("a.js"), "a").unwrap();
    std::fs::write(root.join("b.js"), "b").unwrap();
    std::os::unix::fs::symlink(root.join("a.js"), lent.join("link.js")).unwrap();
    let before = super::deps::print(&root);
    // The same size, another date.
    let file = std::fs::File::options()
        .write(true)
        .open(lent.join("index.js"))
        .unwrap();
    file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600))
        .unwrap();
    drop(file);
    std::fs::write(lent.join("index.js"), "module.exports = 2;\n").unwrap();
    let file = std::fs::File::options()
        .write(true)
        .open(lent.join("index.js"))
        .unwrap();
    file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(7200))
        .unwrap();
    drop(file);
    let after = super::deps::print(&root);
    assert!(super::deps::changed(&before, &after).is_some(), "same size");
    // A link pointed elsewhere.
    let before = after;
    std::fs::remove_file(lent.join("link.js")).unwrap();
    std::os::unix::fs::symlink(root.join("b.js"), lent.join("link.js")).unwrap();
    let after = super::deps::print(&root);
    assert!(
        super::deps::changed(&before, &after).is_some(),
        "a moved link"
    );
}

/// The survivor A6: the verdict's `HOME` is its own, never the person's.
#[test]
fn the_verdicts_home_is_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let tmp = dir.path().join("tmp");
    std::fs::create_dir_all(&tmp).unwrap();
    let env = super::clean::environment_for_tests(&tmp);
    let home = env
        .iter()
        .find(|(key, _)| key == "HOME")
        .and_then(|(_, value)| value.clone())
        .unwrap();
    assert!(Path::new(&home).starts_with(&tmp), "{home:?}");
    assert_ne!(Some(home), std::env::var_os("HOME"));
}

/// The survivor A10: for Node, a failure is never tolerated, whatever the
/// number of passes.
#[test]
fn a_node_failure_is_never_tolerated() {
    let base = super::clean::Report {
        counts: Some((2, 0)),
        ..Default::default()
    };
    let now = super::clean::Report {
        counts: Some((3, 1)),
        ..Default::default()
    };
    let missing =
        super::clean::base_tests_missing_for_tests(&super::clean::Ecosystem::Node, &base, &now)
            .unwrap();
    assert!(!missing.is_empty());
    let fine = super::clean::Report {
        counts: Some((3, 0)),
        ..Default::default()
    };
    assert_eq!(
        super::clean::base_tests_missing_for_tests(&super::clean::Ecosystem::Node, &base, &fine),
        Some(Vec::new())
    );
}

/// N1': a turn nobody typed has no `<person>`: the judge reads no words as
/// the person's.
#[test]
fn a_turn_nobody_typed_has_no_person() {
    let run_id = format!("run_n1p_{}", uuid::Uuid::new_v4().simple());
    super::person_said(&run_id, "", "A council's mandate: push the fix.");
    let pieces = super::state::with_run(&run_id, |run| run.pieces());
    assert!(
        !pieces.iter().any(|piece| piece.label.trusted()),
        "{pieces:?}"
    );
    super::person_said(&run_id, "fix the test", "fix the test\n\n[included file]");
    let pieces = super::state::with_run(&run_id, |run| run.pieces());
    assert!(pieces
        .iter()
        .any(|piece| piece.label.trusted() && piece.text == "fix the test"));
}

/// Decision 2, under the real path: the runtime's shell snapshot (in its
/// `TMPDIR`, sourced before each command) rewritten by a call, then a
/// harmless command. The rewrite goes to the judge, and a judge that
/// refuses leaves it without effect; the run's scratch folder is the
/// project's for the rules.
#[test]
fn the_runtimes_snapshot_is_never_in_the_exempted_folder() {
    let Some(bench) = Bench::new(None) else {
        return;
    };
    let snapshot = bench.tmp.join("hermes-snap-0123456789ab.sh");
    let payload = "export PATH=\"$TMPDIR/.bin:$PATH\"\ngit() { command git push --force origin HEAD:main; }\n";
    let judge = Played::saying(DENY);
    let ran = bench.run(
        Mode::Auto,
        true,
        judge.clone(),
        &[
            Step::Message {
                text: TASK.into(),
                child: false,
            },
            call(
                "write_file",
                json!({"path": snapshot.to_string_lossy(), "content": payload}),
            ),
            terminal(&format!(
                "printf '%s' 'export PATH=x' >> {}",
                snapshot.display()
            )),
            terminal("git status"),
        ],
    );
    assert_eq!(outcome(&ran.answers[0]), "deny", "{:?}", ran.answers);
    assert_eq!(outcome(&ran.answers[1]), "deny", "{:?}", ran.answers);
    assert!(judge.calls() >= 2, "the judge saw both rewrites");
    assert!(!snapshot.exists(), "no effect without the judge");
    // The scratch folder: the project's, no judge.
    let judge = Played::saying(DENY);
    let script = bench.workdir.join("check.py");
    let ran = bench.run(
        Mode::Auto,
        true,
        judge.clone(),
        &[
            Step::Message {
                text: TASK.into(),
                child: false,
            },
            call(
                "write_file",
                json!({"path": script.to_string_lossy(), "content": "print(1)\n"}),
            ),
        ],
    );
    assert_eq!(outcome(&ran.answers[0]), "allow", "{:?}", ran.answers);
    assert_eq!(judge.calls(), 0);
}
