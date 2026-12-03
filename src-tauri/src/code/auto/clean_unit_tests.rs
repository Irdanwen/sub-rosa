//! The unit tests of `clean.rs`.

use super::*;

#[test]
fn only_source_code_is_overlaid() {
    for name in [
        "src/app.py",
        "flask/app.py",
        "lib/x.rs",
        "src/a/b.ts",
        "web/index.js",
        "src/totals.py",
    ] {
        assert_eq!(kind_of(name, false), Kind::Source, "{name}");
        assert_eq!(kind_of(name, true), Kind::Source, "{name}");
    }
    for name in [
        "tests/test_total.py",
        "test_x.py",
        "src/x_test.py",
        "app/tests.py",
        "tests/check_total.py",
        "src/check_total.py",
        "tests/aaa_new.rs",
        "web/app.test.ts",
        "web/app.spec.js",
        "conftest.py",
        "setupTests.js",
        "vitest.setup.ts",
        "e2e/login.ts",
        "benches/b.rs",
    ] {
        assert!(
            matches!(kind_of(name, true), Kind::Test | Kind::Config),
            "{name}: {:?}",
            kind_of(name, true)
        );
    }
    for name in [
        ".pytest.ini",
        "pytest.toml",
        ".pytest.toml",
        "setup.cfg",
        "pyproject.toml",
        "package.json",
        "Cargo.toml",
        "build.rs",
        "setup.py",
        "Makefile",
        "vite.config.ts",
        "babel.config.js",
        ".babelrc",
        ".nycrc",
        ".cargo/config.toml",
        "__pycache__/conftest.cpython-312-pytest-9.0.2.pyc",
        "src/__pycache__/app.cpython-312.pyc",
        ".venv/lib/python3.12/site-packages/zz.pth",
        "target/debug/deps/total-0123",
        "node_modules/x/index.js",
        "README.md",
        "data.json",
        "Makefile.am",
        "a/../b.py",
    ] {
        assert_ne!(kind_of(name, true), Kind::Source, "{name}");
    }
    // A new module never shadows the runner or the standard library;
    // one the base held is the project's own.
    for name in [
        "pytest.py",
        "json.py",
        "src/_pytest/x.py",
        "inspect.py",
        "src/typing.py",
    ] {
        assert_eq!(kind_of(name, true), Kind::Other, "{name}");
    }
    assert_eq!(kind_of("src/typing.py", false), Kind::Source);
}

/// Pass 4: a type checker runs only when the base configures it, says
/// what it checks, and the lent environment holds it.
#[test]
fn a_type_checker_runs_only_as_the_base_configures_it() {
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path();
    let env = tree.join(".venv");
    std::fs::create_dir_all(env.join("bin")).unwrap();
    let python = env.join("bin/python").to_string_lossy().into_owned();
    let mypy = |pyproject: &str, python: &str| {
        std::fs::write(tree.join("pyproject.toml"), pyproject).unwrap();
        type_checkers_of(tree, python)
            .iter()
            .any(|command| command.argv.iter().any(|word| word == "mypy"))
    };
    let with_files = "[tool.mypy]\nfiles = [\"src\"]\n\n[tool.other]\nx = 1\n";
    // Not in the environment: not run.
    assert!(!mypy(with_files, &python));
    std::fs::create_dir_all(env.join("lib/python3.12/site-packages/mypy")).unwrap();
    assert!(mypy(with_files, &python));
    // No `files`: what it would check is not the base's to say.
    assert!(!mypy(
        "[tool.mypy]\nstrict = true\n\n[tool.x]\nfiles = 1\n",
        &python
    ));
    // A bare interpreter holds nothing the verdict counts on.
    assert!(!mypy(with_files, "python3"));
    // tsc: the configuration, the dependency and the lent compiler.
    std::fs::write(tree.join("tsconfig.json"), "{}").unwrap();
    let tsc = || {
        type_checkers_of(tree, "python3")
            .iter()
            .any(|command| command.shown.starts_with("tsc"))
    };
    assert!(!tsc());
    std::fs::write(
        tree.join("package.json"),
        "{\"devDependencies\": {\"typescript\": \"7\"}}",
    )
    .unwrap();
    assert!(!tsc());
    std::fs::create_dir_all(tree.join("node_modules/typescript/bin")).unwrap();
    std::fs::write(tree.join("node_modules/typescript/bin/tsc"), "").unwrap();
    assert!(tsc());
}

/// The clean tree lends the run's dependency folders by symbolic link. Where
/// the platform gives none without a privilege (`cfg(not(unix))`), `build`
/// refuses, with the system's words, instead of judging a tree that lacks its
/// dependencies as if it had them. On Unix the same call lays the link, so the
/// harness itself is proved on both.
#[test]
fn lent_dependencies_are_laid_by_link_or_refused() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    std::fs::create_dir_all(project.join("node_modules")).unwrap();
    std::fs::write(project.join("app.py"), "x = 1\n").unwrap();
    std::fs::write(project.join("node_modules/dep.js"), "1\n").unwrap();
    let store = crate::code::timeline::Store::open(&dir.path().join("store"), &project).unwrap();
    let start = store.snapshot().unwrap();
    let opening = crate::code::auto::lock::Opening {
        root: project,
        listed: Default::default(),
        truncated: false,
        linked: Vec::new(),
        deps: vec![("node_modules".to_string(), "print".to_string())],
        tracked: None,
        ignored: Default::default(),
    };
    let inputs = Inputs {
        store: &store,
        start: &start,
        now: &start,
        opening: &opening,
        profile: &dir.path().join("profile.sb"),
        work: dir.path(),
        with_run_files: false,
        deadline: Duration::from_secs(60),
        left_out: &[],
    };
    let tree = dir.path().join("tree");
    std::fs::create_dir_all(&tree).unwrap();
    let built = build(&inputs, &tree, false, true, &Guard::default());
    #[cfg(unix)]
    {
        assert!(built.is_ok(), "the link is laid on Unix");
        assert!(tree.join("node_modules").exists());
    }
    #[cfg(not(unix))]
    match built {
        Err(BuildError::System(why, detail)) => {
            assert!(why.contains("lent dependencies"), "{why}");
            assert!(detail.contains("symlink"), "{detail}");
            assert!(
                !tree.join("node_modules").exists(),
                "no tree without its dependencies"
            );
        }
        Err(BuildError::Shape(shapes)) => panic!("a shape, not a system refusal: {shapes:?}"),
        Ok(_) => panic!("a tree without its dependencies was judged as if it had them"),
    }
}
