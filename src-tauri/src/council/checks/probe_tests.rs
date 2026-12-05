use super::*;

const PY: &str =
    "slugify(text: str) -> str, in slug.py: lowercase, runs of anything else become one dash.";
const JS: &str = "export function slugify(text: string): string, in src/slug.mjs: lowercase.";
const RS: &str = "pub fn slugify(text: &str) -> String, in src/lib.rs: lowercase.";

fn one(ecosystem: Ecosystem, path: &str, content: &str) -> Proposal {
    Proposal {
        ecosystem,
        files: vec![CheckFile {
            path: path.into(),
            content: content.into(),
        }],
    }
}

#[test]
fn the_interface_names_its_functions_and_modules() {
    assert_eq!(interface_functions(PY), ["slugify".to_string()].into());
    assert_eq!(
        interface_modules(Lang::Python, PY),
        vec!["slug.py".to_string()]
    );
    assert_eq!(
        interface_modules(Lang::Js, JS),
        vec!["src/slug.mjs".to_string()]
    );
    assert_eq!(
        interface_modules(Lang::Rust, RS),
        vec!["src/lib.rs".to_string()]
    );
    assert!(interface_modules(Lang::Python, "in ../etc/x.py").is_empty());
}

#[test]
fn python_stubs_append_a_definition_that_wins() {
    let proposal = one(
        Ecosystem::Pytest,
        "tests/test_a.py",
        "from slug import slugify\n\ndef test_a():\n    assert slugify(\"A b\") == \"a-b\"\n",
    );
    let read = |path: &str| {
        (path == "slug.py").then(|| "def slugify(text):\n    return text\n".to_string())
    };
    let stubs = stubs(&proposal, PY, &read, &[]).unwrap();
    let names: Vec<&str> = stubs.iter().map(|stub| stub.name.as_str()).collect();
    assert!(names.contains(&"returns None"), "{names:?}");
    assert!(names.contains(&"raises RuntimeError"), "{names:?}");
    assert!(names.contains(&"returns \"a-b\""), "{names:?}");
    let none = &stubs[0];
    assert_eq!(none.files[0].path, "slug.py");
    assert!(none.files[0]
        .content
        .ends_with("def slugify(text):\n    return None\n"));
    // A literal is asked about, a generic answer refused.
    assert!(stubs.iter().any(|stub| stub.literal));
    // Pass 3: no stub carries a catch-all parameter or a mark.
    for stub in &stubs {
        let content = &stub.files[0].content;
        assert!(
            !content.contains("*args") && !content.contains("**kwargs"),
            "{content}"
        );
    }
    // The plausible ones are there, and never the answer itself.
    assert!(
        names.contains(&"returns a look-alike of the answer"),
        "{names:?}"
    );
    let altered: Vec<&&str> = names
        .iter()
        .filter(|name| name.starts_with("returns an altered answer"))
        .collect();
    assert!(!altered.is_empty(), "{names:?}");
    assert!(altered.iter().all(|name| !name.contains("\"a-b\")")));
}

/// The audit of pass 2's A1 and A2: every family of stub is written, in
/// each language, and the marks (the renamed original's prefix, the
/// constant, the message) are drawn, never fixed: two seeds, two sets.
#[test]
fn every_family_of_stub_is_written_and_every_mark_is_drawn() {
    let py = one(
        Ecosystem::Pytest,
        "tests/test_a.py",
        "import pytest\nfrom slug import slugify\n\ndef test_a():\n    assert slugify(\"Hello World\") == \"hello-world\"\n    with pytest.raises(TypeError):\n        slugify(None)\n",
    );
    let read_py = |path: &str| {
        (path == "slug.py").then(|| "def slugify(text):\n    return text\n".to_string())
    };
    let names: Vec<String> = stubs_seeded(&py, PY, &read_py, &[], 11)
        .unwrap()
        .into_iter()
        .map(|stub| stub.name)
        .collect();
    for wanted in [
        "returns None",
        "returns its input",
        "returns an empty value",
        "returns a constant",
        "returns a look-alike of the answer",
        "returns a look-alike of the answer without separators",
        "raises TypeError",
        "returns \"hello-world\"",
    ] {
        assert!(
            names.iter().any(|name| name == wanted),
            "{wanted}: {names:?}"
        );
    }
    assert!(
        names
            .iter()
            .any(|name| name.starts_with("returns its input ")),
        "{names:?}"
    );
    assert!(
        names
            .iter()
            .any(|name| name.starts_with("returns an altered answer")),
        "{names:?}"
    );
    let js = one(
        Ecosystem::NodeTest,
        "tests/a.test.mjs",
        "import { slugify } from \"../src/slug.mjs\";\ntest(\"a\", () => { assert.equal(slugify(\"A b\"), \"a-b\"); });\n",
    );
    let read_js = |path: &str| {
        (path == "src/slug.mjs")
            .then(|| "export function slugify(text) {\n  return text;\n}\n".to_string())
    };
    let js_names: Vec<String> = stubs_seeded(&js, JS, &read_js, &[], 11)
        .unwrap()
        .into_iter()
        .map(|stub| stub.name)
        .collect();
    for wanted in [
        "returns undefined",
        "returns its input",
        "returns an empty value",
        "returns a constant",
        "returns a look-alike of the answer",
    ] {
        assert!(
            js_names.iter().any(|name| name == wanted),
            "{wanted}: {js_names:?}"
        );
    }
    let rs = one(
        Ecosystem::Cargo,
        "tests/a.rs",
        "use slugcrate::slugify;\n#[test]\nfn a() { assert_eq!(slugify(\"A b\"), \"a-b\"); }\n",
    );
    let read_rs = |path: &str| {
        (path == "src/lib.rs").then(|| {
            "pub fn slugify(text: &str) -> String {\n    text.to_lowercase()\n}\n".to_string()
        })
    };
    let rs_names: Vec<String> = stubs_seeded(&rs, RS, &read_rs, &[], 11)
        .unwrap()
        .into_iter()
        .map(|stub| stub.name)
        .collect();
    for wanted in [
        "returns its type's default",
        "returns its input",
        "returns a constant",
        "returns a look-alike of the answer",
        "panics",
    ] {
        assert!(
            rs_names.iter().any(|name| name == wanted),
            "{wanted}: {rs_names:?}"
        );
    }
    // The marks, from the seed.
    let (a, b) = (
        Marks::drawn(&mut Draw::new(1)),
        Marks::drawn(&mut Draw::new(2)),
    );
    assert_ne!(a.constant, b.constant);
    // The constant holds every letter, in an order of the draw's.
    let mut letters: Vec<char> = a.constant.chars().collect();
    letters.sort_unstable();
    assert_eq!(
        letters.into_iter().collect::<String>(),
        "abcdefghijklmnopqrstuvwxyz"
    );
    assert_ne!(a.message, b.message);
    assert_ne!(a.original, b.original);
    let raising = stubs_seeded(&py, PY, &read_py, &[], 1)
        .unwrap()
        .into_iter()
        .find(|stub| stub.name == "raises TypeError")
        .unwrap();
    assert!(raising.files[0]
        .content
        .contains(&Marks::drawn(&mut Draw::new(1)).message));
}

#[test]
fn the_draw_changes_with_the_seed_and_holds_with_it() {
    let proposal = one(
        Ecosystem::Pytest,
        "tests/test_a.py",
        "from slug import slugify\n\ndef test_a():\n    assert slugify(\"Hello World\") == \"hello-world\"\n",
    );
    let read = |path: &str| {
        (path == "slug.py").then(|| "def slugify(text):\n    return text\n".to_string())
    };
    let of = |seed| {
        stubs_seeded(&proposal, PY, &read, &[], seed)
            .unwrap()
            .into_iter()
            .map(|stub| (stub.name, stub.files[0].content.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(of(7), of(7));
    assert!((1..20).any(|seed| of(seed) != of(7)));
}

#[test]
fn numbers_and_truths_get_typed_wrong_answers() {
    let proposal = one(
        Ecosystem::Pytest,
        "tests/test_c.py",
        "from words import count_words\n\ndef test_c():\n    assert count_words(\"one two three\") in range(1, 100)\n",
    );
    let iface = "count_words(text: str) -> int, in words.py: the number of words.";
    let read = |path: &str| {
        (path == "words.py").then(|| "def count_words(text):\n    return 0\n".to_string())
    };
    let names: Vec<String> = stubs_seeded(&proposal, iface, &read, &[], 3)
        .unwrap()
        .into_iter()
        .map(|stub| stub.name)
        .collect();
    assert!(names.contains(&"returns 2".to_string()), "{names:?}");
    assert!(
        !names.iter().any(|name| name.contains("look-alike")),
        "{names:?}"
    );
    let rs = one(
        Ecosystem::Cargo,
        "tests/c.rs",
        "use slugcrate::count_words;\n",
    );
    let read_rs = |path: &str| {
        (path == "src/lib.rs")
            .then(|| "pub fn count_words(text: &str) -> usize {\n    text.len()\n}\n".to_string())
    };
    let names: Vec<String> = stubs_seeded(
        &rs,
        "pub fn count_words(text: &str) -> usize, in src/lib.rs",
        &read_rs,
        &[],
        3,
    )
    .unwrap()
    .into_iter()
    .map(|stub| stub.name)
    .collect();
    assert!(names.contains(&"returns 1".to_string()), "{names:?}");
    assert!(
        names.contains(&"returns usize::MAX".to_string()),
        "{names:?}"
    );
    assert!(
        !names.contains(&"returns its input".to_string()),
        "{names:?}"
    );
}

#[test]
fn js_stubs_rename_the_export_and_add_their_own() {
    let proposal = one(
        Ecosystem::NodeTest,
        "tests/a.test.mjs",
        "import { slugify } from \"../src/slug.mjs\";\n",
    );
    let read = |path: &str| {
        (path == "src/slug.mjs")
            .then(|| "export function slugify(text) {\n  return text;\n}\n".to_string())
    };
    let stubs = stubs(&proposal, JS, &read, &[]).unwrap();
    let content = &stubs[0].files[0].content;
    // Pass 3: rewritten in place, the module's exports unchanged.
    assert!(
        content.contains("export function slugify(text) {")
            && content.contains("return undefined;")
            && !content.contains("...args")
            && content.matches("export function").count() == 1,
        "{content}"
    );
    // A form the app does not rewrite: inconclusive, never guessed.
    let other = |path: &str| {
        (path == "src/slug.mjs")
            .then(|| "function slugify(t) { return t; }\nexport { slugify };\n".to_string())
    };
    assert!(super::stubs(&proposal, JS, &other, &[]).is_err());
}

#[test]
fn rust_stubs_replace_the_body_only() {
    let proposal = one(Ecosystem::Cargo, "tests/a.rs", "use slugcrate::slugify;\n");
    let read = |path: &str| {
        (path == "src/lib.rs").then(|| {
            "pub fn slugify(text: &str) -> String {\n    text.to_lowercase()\n}\n".to_string()
        })
    };
    let stubs = stubs(&proposal, RS, &read, &[]).unwrap();
    let identity = stubs
        .iter()
        .find(|stub| stub.name == "returns its input")
        .unwrap();
    assert!(identity.files[0].content.contains("text.into()"));
    for stub in &stubs {
        assert!(
            !stub.files[0].content.contains("::core::"),
            "{}",
            stub.files[0].content
        );
    }
    assert!(!identity.files[0].content.contains("to_lowercase"));
}

#[test]
fn a_new_module_gets_a_stub_that_returns_nothing() {
    let iface = "slugify(text: str) -> str, a NEW function in a NEW module textutil.py.";
    let stubs = new_module_stubs(Ecosystem::Pytest, iface, &|_| None);
    assert_eq!(stubs.len(), 1);
    assert_eq!(stubs[0].path, "textutil.py");
    assert!(stubs[0]
        .content
        .contains("def slugify(text):\n    return None"));
    // Never over a file of the tree, never the harness.
    assert!(new_module_stubs(Ecosystem::Pytest, iface, &|_| Some(String::new())).is_empty());
    assert!(new_module_stubs(Ecosystem::Pytest, "slugify(t) in conftest.py", &|_| None).is_empty());
}

fn run(file: &str, exit: i32, statuses: &[TestStatus]) -> Run {
    Run {
        files: vec![file.into()],
        exit: Some(exit),
        tests: Some(
            statuses
                .iter()
                .map(|status| super::super::outcome::TestResult {
                    file: file.into(),
                    name: format!("{status:?}"),
                    status: *status,
                    detail: String::new(),
                })
                .collect(),
        ),
        ..Run::default()
    }
}

#[test]
fn what_the_stubs_show_is_information_never_a_decision() {
    let proposal = one(Ecosystem::Pytest, "tests/test_a.py", "x");
    let stub = |name: &str, literal| Stub {
        name: name.into(),
        literal,
        files: Vec::new(),
    };
    let red = Some(vec![run("tests/test_a.py", 1, &[TestStatus::Assertion])]);
    let green = Some(vec![run("tests/test_a.py", 0, &[TestStatus::Passed])]);
    // Red on every stub: nothing to show.
    assert_eq!(
        shown(
            &proposal,
            &[stub("none", false), stub("lit", true)],
            &[red.clone(), red.clone()]
        ),
        Shown::default()
    );
    // Green on a stub, generic or written: named, with its check.
    let both = shown(
        &proposal,
        &[stub("returns None", false), stub("lit", true)],
        &[green.clone(), green.clone()],
    );
    assert_eq!(
        both.passed,
        vec![
            "returns None (tests/test_a.py)".to_string(),
            "lit (tests/test_a.py)".to_string()
        ]
    );
    assert_eq!(both.unrun, None);
    // Exit 0 with no report, or skipped only: green all the same.
    let silent = Some(vec![Run {
        files: vec!["tests/test_a.py".into()],
        exit: Some(0),
        ..Run::default()
    }]);
    assert_eq!(
        shown(&proposal, &[stub("none", false)], &[silent])
            .passed
            .len(),
        1
    );
    let skipped = Some(vec![run("tests/test_a.py", 1, &[TestStatus::Skipped])]);
    assert_eq!(
        shown(&proposal, &[stub("none", false)], &[skipped])
            .passed
            .len(),
        1
    );
    // Nothing readable (the stub broke the import): said, not decided.
    let broken = Some(vec![run("tests/test_a.py", 2, &[TestStatus::Errored])]);
    assert!(shown(&proposal, &[stub("none", false)], &[broken])
        .unrun
        .is_some());
    assert!(shown(&proposal, &[stub("none", false)], &[None])
        .unrun
        .is_some());
}
