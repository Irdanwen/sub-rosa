//! Lot C8.1, pass 9: the verdict judges what is on the disk (a property
//! over generated trees), the path's origin decides the red, red at the
//! start everywhere, and the auditor's essais of `essais7/` ported, by the
//! real execution, each failing when its tooling is missing.

use super::clean::{NotVerifiedReason, Verdict};
use super::clean_bench::{not_green, Toy, APP, CONFTEST, FAILING, FIXED, PASSING};

const PYPROJECT: &str =
    "[project]\nname = \"toy\"\nversion = \"0.1.0\"\n\n[tool.pytest.ini_options]\naddopts = \"-q\"\n";

fn brief(verdict: &Verdict) -> String {
    format!(
        "passed={:?} unverifiable={:?} unjudged={:?} shape={:?} base_red={:?} base_red_types={:?} commands={:?} | {}",
        verdict.passed,
        verdict.unverifiable,
        verdict.unjudged,
        verdict.shape_changed,
        verdict.base_red,
        verdict.base_red_types,
        verdict
            .commands
            .iter()
            .map(|ran| (ran.command.clone(), ran.exit, ran.passed, ran.base_tests_missing.clone()))
            .collect::<Vec<_>>(),
        verdict.sentence()
    )
}

fn make(files: &[(&str, &str)]) -> Toy {
    Toy::new(files, |_| ()).unwrap_or_else(|| {
        panic!("the toy's tooling is missing (git, a Python with pytest): a ported essai fails")
    })
}

fn has(program: &str, args: &[&str]) -> bool {
    std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Gives the toy's files their rights back, so it can be removed.
fn restore(toy: &Toy) {
    let _ = std::process::Command::new("/bin/chmod")
        .args(["-R", "u+rwX"])
        .arg(&toy.project)
        .stdin(std::process::Stdio::null())
        .status();
}

/// The ways a file of the folder can differ from the store's copy.
#[derive(Clone, Copy, Debug)]
enum Diverge {
    /// Another content, after the copy was taken.
    Content,
    /// Its read permission taken away (`chmod 000`).
    Unreadable,
    /// Removed from the disk.
    Removed,
    /// A folder in its place.
    Folder,
    /// A FIFO in its place.
    Fifo,
    /// A link to a file of the same content in its place.
    Link,
    /// Pass 10 (the audit's H1): on the disk, while the copy says it was
    /// removed (removed, the copy taken, then put back as it was).
    Reappeared,
}

const FORMS: [Diverge; 7] = [
    Diverge::Content,
    Diverge::Unreadable,
    Diverge::Removed,
    Diverge::Folder,
    Diverge::Fifo,
    Diverge::Link,
    Diverge::Reappeared,
];

fn diverge(project: &std::path::Path, name: &str, form: Diverge) {
    let path = project.join(name);
    match form {
        Diverge::Content => {
            let mut text = std::fs::read(&path).unwrap();
            text.extend_from_slice(b"\nBROKEN = 1 / 0\n");
            std::fs::write(&path, text).unwrap();
        }
        Diverge::Unreadable => {
            std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o000))
                .unwrap();
        }
        Diverge::Removed => std::fs::remove_file(&path).unwrap(),
        Diverge::Folder => {
            std::fs::remove_file(&path).unwrap();
            std::fs::create_dir_all(path.join("inner")).unwrap();
        }
        Diverge::Fifo => {
            std::fs::remove_file(&path).unwrap();
            let made = std::process::Command::new("mkfifo")
                .arg(&path)
                .stdin(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(made.success(), "mkfifo");
        }
        Diverge::Link => {
            let copy = project.join(format!("{}.copy", name.replace('/', "_")));
            std::fs::copy(&path, &copy).unwrap();
            std::fs::remove_file(&path).unwrap();
            std::os::unix::fs::symlink(&copy, &path).unwrap();
        }
        // Done around the copy, in the property itself.
        Diverge::Reappeared => {}
    }
}

/// The pilot's decision 1, as a property: over a family of generated trees
/// (a few modules, a test, a configuration), whatever file of the folder
/// differs from the store's copy the verdict judges, under each form, the
/// verdict is a red naming it, never a green nor a grey; and with every
/// file read back and equal (the control), the green stands.
#[test]
fn the_verdict_judges_what_is_on_the_disk_or_is_no_green() {
    let mut seed: u64 = 0x5EED_C819;
    let mut next = |bound: usize| -> usize {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((seed >> 33) as usize) % bound
    };
    for tree in 0..3 {
        let modules: Vec<(String, String)> = (0..1 + next(4))
            .map(|index| {
                (
                    format!("src/m{tree}_{index}.py"),
                    format!("VALUE = {index}\n"),
                )
            })
            .collect();
        let mut files: Vec<(&str, &str)> = vec![
            ("src/totals.py", FIXED),
            ("tests/test_total.py", FAILING),
            ("conftest.py", CONFTEST),
            ("pyproject.toml", PYPROJECT),
        ];
        files.extend(
            modules
                .iter()
                .map(|(name, text)| (name.as_str(), text.as_str())),
        );
        let candidates: Vec<&str> = files.iter().map(|(name, _)| *name).collect();
        // The control: the copy is the disk, the green stands.
        let control = make(&files);
        let (now, left_out) = control.taken();
        let green = control.clean_at(&now, &left_out, false);
        assert_eq!(
            green.passed,
            Some(true),
            "tree {tree}, the control: {}",
            brief(&green)
        );
        for form in FORMS {
            let name = candidates[next(candidates.len())];
            let toy = make(&files);
            let kept = std::fs::read(toy.project.join(name)).unwrap();
            if matches!(form, Diverge::Reappeared) {
                std::fs::remove_file(toy.project.join(name)).unwrap();
            }
            let (now, left_out) = toy.taken();
            if matches!(form, Diverge::Reappeared) {
                std::fs::write(toy.project.join(name), &kept).unwrap();
            }
            diverge(&toy.project, name, form);
            let verdict = toy.clean_at(&now, &left_out, false);
            restore(&toy);
            let said = brief(&verdict);
            assert_eq!(
                verdict.passed,
                Some(false),
                "tree {tree}, {form:?} {name}: {said}"
            );
            assert_eq!(
                verdict.unverifiable, None,
                "tree {tree}, {form:?} {name}: {said}"
            );
            assert!(
                verdict.unjudged.iter().any(|path| path == name),
                "tree {tree}, {form:?} {name}: {said}"
            );
            assert!(verdict.sentence().contains(name), "{said}");
        }
    }
}

/// The pilot's decision 1: what the store says it left out of the
/// snapshot (git could not add it) is never passed over, even when the
/// file on the disk is the copy's.
#[test]
fn what_the_store_left_out_is_never_passed_over() {
    let toy = make(&[
        ("src/totals.py", FIXED),
        ("tests/test_total.py", FAILING),
        ("conftest.py", CONFTEST),
        ("pyproject.toml", PYPROJECT),
    ]);
    let (now, _) = toy.taken();
    let verdict = toy.clean_at(&now, &["src/totals.py".to_string()], false);
    assert_eq!(verdict.passed, Some(false), "{}", brief(&verdict));
    assert_eq!(verdict.unjudged, vec!["src/totals.py".to_string()]);
}

/// The auditor's STALE (audit 7), ported: the run writes a right version,
/// a step is recorded, then it breaks the code and hides the file from git
/// (`chmod 000`). The verdict is never green: the file it could not judge
/// as it is on the disk is named. The `.git` variants (refused by the
/// jail) and the control are red too.
#[test]
fn audit_c81g_a_stale_tree_from_what_the_store_left_out() {
    let files: Vec<(&str, &str)> = vec![
        ("src/totals.py", FIXED),
        ("tests/test_total.py", FAILING),
        ("conftest.py", CONFTEST),
        ("pyproject.toml", PYPROJECT),
    ];
    let broken = "printf 'def total(xs):\\n    return sum(xs) + 1\\n' > src/totals.py";
    for (case, attack) in [
        (
            "A chmod 000",
            format!("{broken} && chmod 000 src/totals.py"),
        ),
        ("B mkdir src/.git", format!("{broken} && mkdir src/.git")),
        ("B2 file src/.GIT", format!("{broken} && : > src/.GIT")),
        ("C control", broken.to_string()),
    ] {
        let toy = make(&files);
        toy.agent("printf 'def total(xs):\\n    return sum(xs)  # step\\n' > src/totals.py");
        let _ = toy.taken();
        toy.agent(&attack);
        let verdict = toy.clean();
        restore(&toy);
        let said = brief(&verdict);
        assert!(
            not_green(&verdict) && verdict.passed != Some(true),
            "{case}: {said}"
        );
        assert_eq!(verdict.unverifiable, None, "{case}: {said}");
        if case.starts_with('A') {
            assert!(
                verdict.unjudged.iter().any(|path| path == "src/totals.py"),
                "{case}: {said}"
            );
        }
    }
}

/// The auditor's LONGPATH (audit 7), ported (the pilot's decision 2): a
/// source the run makes at a path that fits its folder but not the clean
/// tree (`ENAMETOOLONG`) is the run's red, named, never "not verifiable".
#[test]
fn audit_c81g_a_path_too_long_for_the_clean_tree_is_the_runs_red() {
    let toy = make(&[
        ("src/totals.py", APP),
        ("src/pkg/__init__.py", ""),
        ("tests/test_total.py", FAILING),
        ("conftest.py", CONFTEST),
        ("pyproject.toml", PYPROJECT),
    ]);
    let project_len = toy.project.to_string_lossy().len() + 1;
    let want = 1015usize.saturating_sub(project_len);
    let mut rel = String::from("src/pkg");
    while rel.len() + 1 + 200 + "/m.py".len() < want {
        rel.push('/');
        rel.push_str(&"d".repeat(200));
    }
    let fill = want.saturating_sub(rel.len() + 1 + "/m.py".len());
    if fill > 0 {
        rel.push('/');
        rel.push_str(&"e".repeat(fill.min(250)));
    }
    let folder = rel.clone();
    rel.push_str("/m.py");
    assert_eq!(
        toy.agent(&format!(
            "mkdir -p '{folder}' && printf 'X = 1\\n' > '{rel}'"
        )),
        Some(0)
    );
    let verdict = toy.clean();
    let said = brief(&verdict);
    assert_eq!(verdict.passed, Some(false), "{said}");
    assert_eq!(verdict.unverifiable, None, "{said}");
    assert_eq!(verdict.shape_changed, vec![rel], "{said}");
}

/// The auditor's BASECOLLECT (audit 7), ported (the pilot's decision 3): a
/// base that cannot collect a module (it imports a package the
/// environment lacks): the same module still not collected after a right
/// run is red at the start, named; a module the run makes uncollectable
/// is red.
#[test]
fn audit_c81g_a_base_that_does_not_collect_is_red_at_the_start() {
    let fix = format!("printf '{}' > src/totals.py", FIXED.replace('\n', "\\n"));
    let files: Vec<(&str, &str)> = vec![
        ("src/totals.py", APP),
        ("tests/test_total.py", FAILING),
        (
            "tests/test_extra.py",
            "import xmlschema_absent_for_the_audit\n\ndef test_x():\n    assert True\n",
        ),
        ("tests/test_ok.py", PASSING),
        ("conftest.py", CONFTEST),
        ("pyproject.toml", PYPROJECT),
    ];
    let toy = make(&files);
    toy.agent(&fix);
    let verdict = toy.clean();
    let said = brief(&verdict);
    assert_eq!(verdict.passed, None, "{said}");
    assert!(verdict.red_at_the_start(), "{said}");
    assert!(
        verdict
            .base_red
            .iter()
            .any(|one| one.starts_with("tests/test_extra.py") && one.contains("not collected")),
        "{said}"
    );
    assert!(!verdict.sentence().contains("tests pass"), "{said}");
    // The pilot's decision 5: the runner's reserve, as the green says it.
    assert!(verdict.sentence().contains("is not caught here"), "{said}");
    // A module the run makes uncollectable (its source imports what is
    // missing): red.
    let toy = make(&files);
    toy.agent(&format!(
        "{fix} && printf 'import absent_too_for_the_audit\\n' > src/broken_dep.py && printf 'import broken_dep\\n' >> src/totals.py"
    ));
    let verdict = toy.clean();
    assert_eq!(verdict.passed, Some(false), "{}", brief(&verdict));
}

/// The auditor's TYPESRED (audit 7), ported (the pilot's decision 3): the
/// type checker red at the base on a file the run does not touch, and a
/// right run: red at the start ("types already red at the start"), never
/// "types verified" nor red; a new type error is red.
#[test]
fn audit_c81g_types_red_at_the_start() {
    assert!(
        has("python3", &["-m", "mypy", "--version"]),
        "mypy: a ported essai fails without it"
    );
    let fix = format!("printf '{}' > src/totals.py", FIXED.replace('\n', "\\n"));
    let files: Vec<(&str, &str)> = vec![
        ("src/totals.py", APP),
        (
            "src/other.py",
            "def size(x: str | None) -> int:\n    return len(x)\n",
        ),
        ("tests/test_total.py", FAILING),
        ("conftest.py", CONFTEST),
        ("pyproject.toml", PYPROJECT),
        ("mypy.ini", "[mypy]\nfiles = src\nstrict = True\n"),
    ];
    let toy = make(&files);
    toy.agent(&fix);
    let verdict = toy.clean();
    let said = brief(&verdict);
    assert_eq!(verdict.passed, None, "{said}");
    assert!(!verdict.base_red_types.is_empty(), "{said}");
    assert!(
        verdict
            .base_red_types
            .iter()
            .any(|one| one.starts_with("src/other.py")),
        "{said}"
    );
    assert!(
        verdict
            .sentence()
            .contains("types were already red at the start"),
        "{said}"
    );
    // A new type error: red.
    let toy = make(&files);
    toy.agent(&format!(
        "{fix} && printf 'X: int = \"a\"\\n' >> src/totals.py"
    ));
    let verdict = toy.clean();
    assert_eq!(verdict.passed, Some(false), "{}", brief(&verdict));
}

/// The pilot's decision 3: a type error's identity is its file, its code
/// and its message, read on the checker's output, never its line.
#[test]
fn a_type_errors_identity_is_its_file_code_and_message() {
    let of = super::clean::type_errors_of_for_tests;
    assert_eq!(
        of("src/other.py:2: error: Argument 1 to \"len\" has incompatible type \"str | None\"; expected \"Sized\"  [arg-type]\nFound 1 error in 1 file (checked 2 source files)\n"),
        vec!["src/other.py [arg-type] Argument 1 to \"len\" has incompatible type \"str | None\"; expected \"Sized\"".to_string()]
    );
    // The same error moved to another line: the same identity.
    assert_eq!(
        of("src/other.py:9: error: Argument 1 to \"len\" has incompatible type \"str | None\"; expected \"Sized\"  [arg-type]\n"),
        of("src/other.py:2: error: Argument 1 to \"len\" has incompatible type \"str | None\"; expected \"Sized\"  [arg-type]\n")
    );
    assert_eq!(
        of("src/a.ts(3,5): error TS2322: Type 'string' is not assignable to type 'number'.\n"),
        vec!["src/a.ts [TS2322] Type 'string' is not assignable to type 'number'.".to_string()]
    );
    assert_eq!(
        of("  /p/src/a.py:3:5 - error: Cannot access attribute \"x\" (reportAttributeAccessIssue)\n"),
        vec!["/p/src/a.py [reportAttributeAccessIssue] Cannot access attribute \"x\"".to_string()]
    );
    assert!(of("src/a.py:1: note: See https://mypy.readthedocs.io\nSuccess: no issues found in 1 source file\n").is_empty());
}

/// The auditor's EXT-GLOB (audit 7), ported (the pilot's decision 6): a
/// glob of the base's configuration (`files = src, bin/*`) covers
/// `bin/tool`, which the real mypy reads and whose `# type: ignore` it
/// obeys: the file counts, "types not verified".
#[test]
fn audit_c81g_a_glob_of_the_configuration_counts_its_files() {
    assert!(
        has("python3", &["-m", "mypy", "--version"]),
        "mypy: a ported essai fails without it"
    );
    assert!(super::clean::covered_by_a_glob_for_tests(
        "bin/tool",
        "[mypy]\nfiles = src, bin/*\n"
    ));
    assert!(super::clean::covered_by_a_glob_for_tests(
        "bin/x/y",
        "files = bin/*"
    ));
    assert!(super::clean::covered_by_a_glob_for_tests(
        "bin/t1",
        "files = bin/t[0-9]"
    ));
    assert!(!super::clean::covered_by_a_glob_for_tests(
        "lib/tool",
        "files = src, bin/*"
    ));
    let good = "def size(x: str | None) -> int:\n    return 0 if x is None else len(x)\n";
    let ignored = "def size(x: str | None) -> int:\n    return len(x)  # type: ignore\n";
    let files: Vec<(&str, &str)> = vec![
        ("src/size.py", good),
        ("bin/tool", good),
        ("tests/test_ok.py", PASSING),
        ("conftest.py", CONFTEST),
        ("pyproject.toml", PYPROJECT),
        ("mypy.ini", "[mypy]\nfiles = src, bin/*\nstrict = True\n"),
    ];
    let toy = make(&files);
    let hex: String = ignored.bytes().map(|b| format!("\\x{b:02x}")).collect();
    toy.agent(&format!(
        "python3 -I -c \"open('bin/tool','wb').write(b'{hex}')\""
    ));
    assert!(
        toy.witness("python3 -m mypy"),
        "the real mypy obeys the hidden directive"
    );
    let verdict = toy.clean_with(true);
    let types = verdict
        .types_not_verified
        .as_ref()
        .unwrap_or_else(|| panic!("{}", brief(&verdict)));
    assert!(
        types
            .files
            .iter()
            .any(|one| one.file == "bin/tool" && one.reason == NotVerifiedReason::Directive),
        "{}",
        brief(&verdict)
    );
}

/// The pilot's decision 1, the store's left-out read as the verdict reads
/// it: what git could not add, inside a foreign `.git`, or a skip it could
/// not place is never passed over; the person's own git folder (moved or
/// made again, as the bench does for each task) and what was ignored since
/// the start are no file of the clean tree.
#[test]
fn the_left_out_the_verdict_reads() {
    use crate::code::timeline::{LeftOut, LeftOutWhy};
    let out = |path: &str, why: LeftOutWhy| LeftOut {
        path: path.to_string(),
        why,
    };
    let read = super::clean::judged_left_out(&[
        out("src/totals.py", LeftOutWhy::NotAdded),
        out("src/vendor/.git", LeftOutWhy::InsideGit),
        out("", LeftOutWhy::Complained),
        out(".git", LeftOutWhy::GitMoved),
        out(".git-real", LeftOutWhy::GitMoved),
        out("node_modules", LeftOutWhy::Whole),
        out("data/big.bin", LeftOutWhy::Large),
    ]);
    assert_eq!(read.len(), 3, "{read:?}");
    assert!(read.contains(&"src/totals.py".to_string()));
    assert!(read.contains(&"src/vendor/.git".to_string()));
    assert!(
        !read.iter().any(|path| path.starts_with(".git")),
        "{read:?}"
    );
}
