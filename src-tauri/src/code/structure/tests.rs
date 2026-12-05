//! The structural side of the code service: what parses, the veto's rule,
//! search and rewrite confined to one folder, definitions, the folder
//! tokens, and the MCP server and the plugin driven from a real Python.

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use serde_json::{json, Value};

use super::lang::Lang;
use super::parse::{first_error, verdict};
use super::walk::{Deadline, Folder, REQUEST_BUDGET};
use super::{mcp, search, symbols};
use crate::code::service::{ensure_started, register, unregister};
use crate::code::timeline::{CallBegin, CallEnd, RunTimeline, Store};

fn open(root: &Path) -> Folder {
    Folder::open(root).unwrap()
}

fn soon() -> Deadline {
    Deadline::after(REQUEST_BUDGET)
}

/// A code run of `folder`, followed for `session`.
fn run_with_apply(folder: &Path, store: &Path, session: &str) -> Arc<RunTimeline> {
    followed_run(folder, store, session)
}

/// Opens the step of a `structural_rewrite_apply` call for rewrite `id` in
/// `run`, the way the service does when the plugin reports its beginning;
/// returns the call's id.
fn open_window(run: &Arc<RunTimeline>, id: &str) -> String {
    let call_id = format!("apply-{id}-{}", uuid::Uuid::new_v4().simple());
    assert!(run
        .begin(CallBegin {
            call_id: call_id.clone(),
            tool_name: mcp::APPLY_TOOL.into(),
            session_id: "s".into(),
            runtime_pid: None,
            args_digest: None,
            paths: Vec::new(),
            strategy: None,
        })
        .unwrap());
    super::open_apply(id, run.clone(), &call_id, None);
    call_id
}

/// An apply of `id` from inside its own step.
fn apply_in(
    run: &Arc<RunTimeline>,
    root: &Path,
    id: &str,
) -> Result<Value, crate::domain::types::AppError> {
    let call_id = open_window(run, id);
    let result = search::apply(&open(root), id);
    let _ = run.end(CallEnd {
        call_id,
        ..CallEnd::default()
    });
    result
}

fn folder() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    (dir, root)
}

fn put(root: &Path, relative: &str, text: &str) {
    let path = root.join(relative);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn post(port: u16, path: &str, token: Option<&str>, body: &Value) -> (u16, Value) {
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let body = body.to_string();
    let auth = token
        .map(|token| format!("authorization: Bearer {token}\r\n"))
        .unwrap_or_default();
    let text = format!(
        "POST {path} HTTP/1.1\r\nhost: 127.0.0.1\r\n{auth}content-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(text.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let status = response
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap();
    let body = response.split("\r\n\r\n").nth(1).unwrap_or("{}");
    (status, serde_json::from_str(body).unwrap_or_default())
}

fn followed_run(folder: &Path, store: &Path, session: &str) -> Arc<RunTimeline> {
    let store = Store::open(store, folder).unwrap();
    let run = Arc::new(RunTimeline::start(&format!("run_{session}"), store).unwrap());
    register(session, run.clone());
    run
}

// --- parsing and the veto's rule ---------------------------------------

#[test]
fn every_language_parses_its_own_code_and_names_the_first_error() {
    let cases: &[(Lang, &str, &str, usize)] = &[
        (
            Lang::Rust,
            "fn main() {\n    let x = 1;\n}\n",
            "fn main() {\n    let x = ;\n}\n",
            2,
        ),
        (
            Lang::TypeScript,
            "const a: number = 1;\nexport function f(x: string) { return x }\n",
            "const a: number = 1;\nexport function f(x: string { return x }\n",
            2,
        ),
        (
            Lang::Tsx,
            "export const A = () => <div className=\"a\">{1}</div>;\n",
            "export const A = () => <div className=\"a\">{1</div>;\n",
            1,
        ),
        (
            Lang::JavaScript,
            "const f = (a) => a + 1;\n",
            "const f = (a) => a +;\n",
            1,
        ),
        (
            Lang::Python,
            "def f(x):\n    return x + 1\n",
            "def f(x):\n    return x +\n",
            2,
        ),
        (
            Lang::Go,
            "package main\n\nfunc main() {\n}\n",
            "package main\n\nfunc main( {\n}\n",
            3,
        ),
        (Lang::Json, "{\"a\": [1, 2]}\n", "{\"a\": [1, 2}\n", 1),
        (Lang::Css, "a { color: red; }\n", "a { color: red; \n", 1),
        (
            Lang::Bash,
            "if [ -f x ]; then\n  echo y\nfi\n",
            "if [ -f x ]; then\n  echo y\n",
            3,
        ),
    ];
    for (lang, good, bad, line) in cases {
        assert_eq!(first_error(*lang, good), None, "{lang:?} good: {good}");
        let error = first_error(*lang, bad).unwrap_or_else(|| panic!("{lang:?} bad parses: {bad}"));
        assert_eq!(error.line, *line, "{lang:?}: {error:?}");
        assert!(error.excerpt.contains('^'), "{lang:?}: {}", error.excerpt);
    }
    // The line, the column and the caret of a missing token are exact.
    let error = first_error(Lang::Rust, "fn f() {\n    g(1, 2;\n}\n").unwrap();
    assert_eq!(error.line, 2);
    assert!(
        error.excerpt.contains("2 |     g(1, 2;"),
        "{}",
        error.excerpt
    );
}

#[test]
fn the_veto_refuses_breaking_a_file_never_one_already_broken() {
    let good = "fn main() {}\n";
    let broken = "fn main() {\n";
    // It parsed before, it does not after: refused.
    let refused = verdict("src/main.rs", Some(good), broken);
    assert!(refused.veto);
    assert_eq!(refused.language, Some("rust"));
    assert_eq!(refused.parsed_before, Some(true));
    assert_eq!(refused.error.as_ref().unwrap().line, 1);
    // It was already broken: never refused.
    let already = verdict("src/main.rs", Some(broken), "fn main() {\n  // more\n");
    assert!(!already.veto);
    assert_eq!(already.parsed_before, Some(false));
    // A new file that does not parse: refused (the plugin lets the same
    // edit through when it is sent again).
    assert!(verdict("src/new.rs", None, broken).veto);
    // An unknown language passes, broken or not.
    let unknown = verdict("notes.toml", Some("a = 1"), "a = = =");
    assert!(!unknown.veto);
    assert_eq!(unknown.language, None);
    // A good edit passes without parsing the old content.
    let fine = verdict("a.py", Some("x = ("), "x = 1\n");
    assert!(fine.parses && !fine.veto && fine.parsed_before.is_none());
}

#[test]
fn languages_come_from_extensions_and_names() {
    assert_eq!(Lang::from_path(Path::new("a/b.tsx")), Some(Lang::Tsx));
    assert_eq!(
        Lang::from_path(Path::new("a/b.MTS")),
        Some(Lang::TypeScript)
    );
    assert_eq!(Lang::from_path(Path::new("x.pyi")), Some(Lang::Python));
    assert_eq!(Lang::from_path(Path::new("Makefile")), None);
    assert_eq!(Lang::from_name("TS"), Some(Lang::TypeScript));
    assert_eq!(Lang::from_name("golang"), Some(Lang::Go));
    assert_eq!(Lang::from_name("cobol"), None);
    // Every language of the tools is compiled in: each one parses.
    for lang in super::lang::ALL {
        let _ = first_error(*lang, "x");
    }
}

// --- search, rewrite and confinement --------------------------------------

fn sample(root: &Path) {
    put(
        root,
        "src/a.ts",
        "export function f(x: number) {\n  console.log(\"a\", x);\n  // console.log(\"in a comment\")\n  return x;\n}\n",
    );
    put(
        root,
        "src/b.tsx",
        "export const B = () => { console.log(1); return <i />; };\n",
    );
    put(root, "dist/c.ts", "console.log(\"built\");\n");
    put(root, ".gitignore", "dist/\n");
    put(root, ".git/d.ts", "console.log(\"in git\");\n");
    put(root, ".env.ts", "console.log(\"secret\");\n");
}

#[test]
fn a_search_matches_syntax_in_the_files_git_would_see() {
    let (_dir, root) = folder();
    sample(&root);
    let outside = tempfile::tempdir().unwrap();
    put(outside.path(), "e.ts", "console.log(\"outside\");\n");
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.path(), root.join("linked")).unwrap();
    let found = search::search(
        &open(&root),
        "console.log($$$ARGS)",
        "typescript",
        None,
        None,
        soon(),
    )
    .unwrap();
    let matches = found["matches"].as_array().unwrap();
    let files: Vec<&str> = matches
        .iter()
        .map(|m| m["file"].as_str().unwrap())
        .collect();
    // The comment, the ignored folder, .git, a credential-shaped file and
    // a link out of the folder are not searched; `.tsx` is TypeScript too.
    assert_eq!(files, vec!["src/a.ts", "src/b.tsx"], "{found}");
    assert_eq!(matches[0]["start_line"], 2);
    assert_eq!(matches[0]["variables"]["$$$ARGS"], "\"a\", x");
    // A glob narrows it.
    let narrowed = search::search(
        &open(&root),
        "console.log($A)",
        "ts",
        Some("*.tsx"),
        None,
        soon(),
    )
    .unwrap();
    assert_eq!(narrowed["matches"].as_array().unwrap().len(), 1);
    assert_eq!(narrowed["matches"][0]["variables"]["$A"], "1");
    // An invalid language or pattern says what is expected.
    let error = search::search(&open(&root), "x", "cobol", None, None, soon()).unwrap_err();
    assert!(error.message.contains("typescript"), "{}", error.message);
}

#[test]
fn a_rewrite_is_previewed_then_applied_only_inside_its_step() {
    let (_dir, root) = folder();
    sample(&root);
    let before = std::fs::read_to_string(root.join("src/a.ts")).unwrap();
    let preview = search::rewrite(
        &open(&root),
        "console.log($$$ARGS)",
        "logger.debug($$$ARGS)",
        "typescript",
        None,
        soon(),
    )
    .unwrap();
    // Nothing written yet.
    assert_eq!(
        std::fs::read_to_string(root.join("src/a.ts")).unwrap(),
        before
    );
    assert_eq!(preview["files"], json!(["src/a.ts", "src/b.tsx"]));
    assert_eq!(preview["replacements"], 2);
    let diff = preview["diff"].as_str().unwrap();
    assert!(
        diff.contains("--- a/src/a.ts") && diff.contains("+  logger.debug(\"a\", x);"),
        "{diff}"
    );
    let id = preview["id"].as_str().unwrap().to_string();
    // No run: refused, nothing written, the preview kept.
    let refused = search::apply(&open(&root), &id).unwrap_err();
    assert_eq!(refused.code, "code_structure_not_followed");
    // A run with no apply call open: refused too.
    let store = tempfile::tempdir().unwrap();
    let idle = run_with_apply(&root, store.path(), "session-apply-idle");
    let refused = search::apply(&open(&root), &id).unwrap_err();
    assert_eq!(refused.code, "code_structure_not_followed");
    unregister("session-apply-idle");
    idle.close();
    // Another folder cannot apply it.
    let (_other, other) = folder();
    assert_eq!(
        search::apply(&open(&other), &id).unwrap_err().code,
        "code_structure_unknown_rewrite"
    );
    let store = tempfile::tempdir().unwrap();
    let run = run_with_apply(&root, store.path(), "session-apply-open");
    let applied = apply_in(&run, &root, &id).unwrap();
    assert_eq!(applied["files"], json!(["src/a.ts", "src/b.tsx"]));
    let after = std::fs::read_to_string(root.join("src/a.ts")).unwrap();
    assert!(after.contains("logger.debug(\"a\", x);"));
    // The comment is code's text, not code: left alone.
    assert!(after.contains("// console.log(\"in a comment\")"));
    assert!(std::fs::read_to_string(root.join("dist/c.ts"))
        .unwrap()
        .contains("console.log"));
    // The step of the apply call holds the two files.
    let recorded = run
        .steps()
        .into_iter()
        .rev()
        .find(|s| {
            s.tool_call_id
                .as_deref()
                .is_some_and(|c| c.starts_with("apply-"))
        })
        .unwrap();
    assert_eq!(recorded.files, vec!["src/a.ts", "src/b.tsx"]);
    // An id works once.
    assert_eq!(
        apply_in(&run, &root, &id).unwrap_err().code,
        "code_structure_unknown_rewrite"
    );
    unregister("session-apply-open");
    run.close();
}

#[test]
fn a_rewrite_is_refused_when_a_file_changed_or_would_stop_parsing() {
    let (_dir, root) = folder();
    let store = tempfile::tempdir().unwrap();
    let run = run_with_apply(&root, store.path(), "session-apply-stale");
    put(&root, "m.rs", "fn main() {\n    let a = foo(1);\n}\n");
    let preview =
        search::rewrite(&open(&root), "foo($A)", "bar($A)", "rust", None, soon()).unwrap();
    let id = preview["id"].as_str().unwrap().to_string();
    put(&root, "m.rs", "fn main() {\n    let a = foo(2);\n}\n");
    let stale = apply_in(&run, &root, &id).unwrap_err();
    assert_eq!(stale.code, "code_structure_stale");
    assert!(std::fs::read_to_string(root.join("m.rs"))
        .unwrap()
        .contains("foo(2)"));
    // No replacement left behind.
    let leftovers: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().contains(".subrosa-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");

    let breaking =
        search::rewrite(&open(&root), "foo($A)", "bar($A", "rust", None, soon()).unwrap();
    assert_eq!(breaking["breaks_parse"], json!(["m.rs"]));
    let id = breaking["id"].as_str().unwrap().to_string();
    assert_eq!(
        apply_in(&run, &root, &id).unwrap_err().code,
        "code_structure_breaks_parse"
    );
    assert!(std::fs::read_to_string(root.join("m.rs"))
        .unwrap()
        .contains("foo(2)"));
    unregister("session-apply-stale");
    run.close();
}

/// All or nothing: a replacement that cannot be written leaves every file
/// as it was, and a rename that fails puts back the ones already renamed.
#[test]
fn a_rewrite_that_fails_halfway_leaves_nothing_written() {
    let (_dir, root) = folder();
    let store = tempfile::tempdir().unwrap();
    let run = run_with_apply(&root, store.path(), "session-apply-half");
    put(&root, "a/one.rs", "fn one() { foo(1); }\n");
    put(&root, "b/two.rs", "fn two() { foo(2); }\n");
    put(&root, "c/three.rs", "fn three() { foo(3); }\n");
    let originals: Vec<String> = ["a/one.rs", "b/two.rs", "c/three.rs"]
        .iter()
        .map(|name| std::fs::read_to_string(root.join(name)).unwrap())
        .collect();
    let same = |root: &Path| {
        ["a/one.rs", "b/two.rs", "c/three.rs"]
            .iter()
            .map(|name| std::fs::read_to_string(root.join(name)).unwrap())
            .collect::<Vec<_>>()
    };
    let preview = || {
        search::rewrite(&open(&root), "foo($A)", "bar($A)", "rust", None, soon()).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    // The second file's folder refuses new files: its replacement cannot
    // be written, so none is renamed.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let id = preview();
        std::fs::set_permissions(root.join("b"), std::fs::Permissions::from_mode(0o555)).unwrap();
        let failed = apply_in(&run, &root, &id).unwrap_err();
        std::fs::set_permissions(root.join("b"), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            failed.code, "code_structure_write_failed",
            "{}",
            failed.message
        );
        assert_eq!(same(&root), originals);
    }
    // The second rename fails: the first file is put back.
    let id = preview();
    search::FAIL_RENAME_AT.with(|at| at.set(1));
    let failed = apply_in(&run, &root, &id).unwrap_err();
    search::FAIL_RENAME_AT.with(|at| at.set(usize::MAX));
    assert!(failed.message.contains("put back"), "{}", failed.message);
    assert_eq!(same(&root), originals);
    for dir in ["a", "b", "c"] {
        for entry in std::fs::read_dir(root.join(dir)).unwrap().flatten() {
            assert!(!entry.file_name().to_string_lossy().contains(".subrosa-"));
        }
    }
    unregister("session-apply-half");
    run.close();
}

#[test]
fn reads_keep_to_plain_files_of_the_folder() {
    let (_dir, root) = folder();
    put(&root, "ok.rs", "fn ok() {}\n");
    let folder = open(&root);
    assert_eq!(
        folder.read(Path::new("ok.rs")).unwrap().as_deref(),
        Some("fn ok() {}\n")
    );
    #[cfg(unix)]
    {
        let outside = tempfile::tempdir().unwrap();
        put(outside.path(), "victim.rs", "fn secret() {}\n");
        std::os::unix::fs::symlink(outside.path().join("victim.rs"), root.join("link.rs")).unwrap();
        std::os::unix::fs::symlink(outside.path(), root.join("dir")).unwrap();
        assert!(folder.read(Path::new("link.rs")).is_err());
        assert!(folder.read(Path::new("dir/victim.rs")).is_err());
        // Links are not listed either.
        let listed = folder.files(&[], None, soon());
        let names: Vec<_> = listed.files.iter().map(|e| e.relative.clone()).collect();
        assert_eq!(names, vec![PathBuf::from("ok.rs")]);
    }
    put(&root, ".git/config", "[core]\n");
    for refused in [
        ".git/config",
        "../x.rs",
        "/etc/hosts",
        "a/../ok.rs",
        "keys/server.pem",
    ] {
        assert!(folder.read(Path::new(refused)).is_err(), "{refused}");
    }
}

/// The race the descriptors close: a process swaps a folder of the working
/// folder for a link to another folder, again and again, while searches,
/// previews and applies run. Nothing outside is ever read or written.
#[cfg(unix)]
#[test]
fn a_folder_swapped_for_a_link_is_never_followed() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let (_dir, root) = folder();
    let outside = tempfile::tempdir().unwrap();
    let outside = outside.path().canonicalize().unwrap();
    // The same names as inside, so a read or a write that followed the
    // link would find a file there.
    put(&outside, "sub/inside.rs", "fn leaked() { foo(9); }\n");
    let secret = std::fs::read(outside.join("sub/inside.rs")).unwrap();
    put(&root, "sub/inside.rs", "fn inside() { foo(1); }\n");
    put(&root, "top.rs", "fn top() { foo(2); }\n");
    let store = tempfile::tempdir().unwrap();
    let run = run_with_apply(&root, store.path(), "session-apply-race");
    let stop = Arc::new(AtomicBool::new(false));
    let swapper = {
        let (root, outside, stop) = (root.clone(), outside.clone(), stop.clone());
        std::thread::spawn(move || {
            let real = root.join("sub");
            let parked = root.join(".parked");
            let mut swaps = 0u32;
            while !stop.load(Ordering::SeqCst) {
                if std::fs::rename(&real, &parked).is_ok() {
                    let _ = std::os::unix::fs::symlink(outside.join("sub"), &real);
                    std::thread::sleep(std::time::Duration::from_micros(500));
                    let _ = std::fs::remove_file(&real);
                    let _ = std::fs::rename(&parked, &real);
                    swaps += 1;
                }
                std::thread::sleep(std::time::Duration::from_micros(500));
            }
            swaps
        })
    };
    for _ in 0..200 {
        // Direct reads, many of them, so some fall while the link is there.
        let held = open(&root);
        for _ in 0..20 {
            if let Ok(Some(text)) = held.read(Path::new("sub/inside.rs")) {
                assert!(!text.contains("foo(9)"), "read through the link: {text}");
            }
        }
        let found = search::search(&open(&root), "foo($A)", "rust", None, None, soon()).unwrap();
        assert!(!found.to_string().contains("foo(9)"), "{found}");
        let found = symbols::find_symbol(&open(&root), "leaked", None, None, soon()).unwrap();
        assert_eq!(found["definitions"], json!([]));
        if let Ok(preview) =
            search::rewrite(&open(&root), "foo($A)", "bar($A)", "rust", None, soon())
        {
            assert!(!preview.to_string().contains("foo(9)"), "{preview}");
            if let Some(id) = preview["id"].as_str() {
                let _ = apply_in(&run, &root, id);
            }
        }
        // Put the files back so the next round has something to rewrite.
        let _ = std::fs::write(root.join("top.rs"), "fn top() { foo(2); }\n");
        // (through descriptors: the test must not write through the link).
        let _ = crate::code::confined::Root::open(&root)
            .unwrap()
            .write_file(
                "sub/inside.rs",
                b"fn inside() { foo(1); }\n",
                crate::code::confined::Mode::Keep,
            );
    }
    stop.store(true, Ordering::SeqCst);
    let swaps = swapper.join().unwrap();
    assert!(swaps > 0);
    assert_eq!(
        std::fs::read(outside.join("sub/inside.rs")).unwrap(),
        secret
    );
    let outside_names: Vec<_> = std::fs::read_dir(outside.join("sub"))
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name())
        .collect();
    assert_eq!(outside_names.len(), 1, "{outside_names:?}");
    unregister("session-apply-race");
    run.close();
}

// --- definitions ------------------------------------------------------------

fn names(lang: Lang, source: &str) -> Vec<(String, &'static str, Option<String>)> {
    symbols::definitions(lang, source)
        .into_iter()
        .map(|s| (s.name, s.kind, s.container))
        .collect()
}

#[test]
fn definitions_come_from_the_syntax_tree() {
    let rust = "mod m {\n    pub struct S;\n    impl Display for S {\n        fn fmt(&self) {}\n    }\n}\nconst N: u8 = 1;\nfn top() {}\n";
    assert_eq!(
        names(Lang::Rust, rust),
        vec![
            ("m".into(), "module", None),
            ("S".into(), "struct", Some("m".into())),
            ("Display for S".into(), "impl", Some("m".into())),
            ("fmt".into(), "function", Some("Display for S".into())),
            ("N".into(), "constant", None),
            ("top".into(), "function", None),
        ]
    );
    let ts = "export class Store {\n  get(id: string) { return id; }\n}\nexport const make = () => new Store();\nconst LIMIT = 3;\nfunction inner() { const local = 1; }\ninterface Shape { area(): number }\ntype Id = string;\n";
    assert_eq!(
        names(Lang::TypeScript, ts),
        vec![
            ("Store".into(), "class", None),
            ("get".into(), "method", Some("Store".into())),
            ("make".into(), "function", None),
            ("LIMIT".into(), "variable", None),
            ("inner".into(), "function", None),
            ("Shape".into(), "interface", None),
            ("area".into(), "method", Some("Shape".into())),
            ("Id".into(), "type", None),
        ]
    );
    let python = "class A:\n    def m(self):\n        def helper():\n            pass\n\ndef f():\n    pass\n";
    assert_eq!(
        names(Lang::Python, python),
        vec![
            ("A".into(), "class", None),
            ("m".into(), "method", Some("A".into())),
            ("helper".into(), "function", Some("m".into())),
            ("f".into(), "function", None),
        ]
    );
    let go = "package p\n\ntype T struct{}\n\nfunc (t T) M() {}\n\nfunc F() {}\n";
    assert_eq!(
        names(Lang::Go, go),
        vec![
            ("T".into(), "type", None),
            ("M".into(), "method", None),
            ("F".into(), "function", None),
        ]
    );
    let lines = symbols::definitions(Lang::Rust, rust);
    assert_eq!((lines[2].start_line, lines[2].end_line), (3, 5));
}

#[test]
fn a_symbol_is_found_across_the_folder() {
    let (_dir, root) = folder();
    put(
        &root,
        "src/store.rs",
        "pub struct UserStore;\nimpl UserStore { pub fn get(&self) {} }\n",
    );
    put(&root, "web/store.ts", "export class UserStore {}\n");
    put(&root, "web/use.ts", "const s = new UserStore();\n");
    let found = symbols::find_symbol(&open(&root), "UserStore", None, None, soon()).unwrap();
    let defs: Vec<(String, String)> = found["definitions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            (
                d["file"].as_str().unwrap().into(),
                d["kind"].as_str().unwrap().into(),
            )
        })
        .collect();
    assert_eq!(
        defs,
        vec![
            ("src/store.rs".into(), "struct".into()),
            ("src/store.rs".into(), "impl".into()),
            ("web/store.ts".into(), "class".into()),
        ]
    );
    let only_ts =
        symbols::find_symbol(&open(&root), "UserStore", Some("typescript"), None, soon()).unwrap();
    assert_eq!(only_ts["definitions"].as_array().unwrap().len(), 1);
    let listed = symbols::symbols(&open(&root), "src/store.rs").unwrap();
    assert_eq!(listed["symbols"][2]["name"], "get");
    assert_eq!(
        symbols::symbols(&open(&root), "../etc/passwd")
            .unwrap_err()
            .code,
        "code_structure_outside"
    );
}

// --- the config entry --------------------------------------------------------

#[test]
fn the_server_joins_the_rendered_mcp_block() {
    let entry = mcp::entry(
        "/venv/bin/python3",
        Path::new("/data/mcp/subrosa_code_mcp.py"),
    );
    let empty = mcp::with_server("model:\n  default: x\nmcp_servers: {}\n", &entry);
    let parsed: serde_yaml::Value = serde_yaml::from_str(&empty).unwrap();
    assert_eq!(
        parsed["mcp_servers"]["subrosa_code"]["command"],
        "/venv/bin/python3"
    );
    assert_eq!(
        parsed["mcp_servers"]["subrosa_code"]["env"]["SUBROSA_CODE_MCP_URL"],
        "${SUBROSA_CODE_MCP_URL}"
    );
    let full = mcp::with_server("mcp_servers:\n  other:\n    command: x\n", &entry);
    let parsed: serde_yaml::Value = serde_yaml::from_str(&full).unwrap();
    assert_eq!(parsed["mcp_servers"].as_mapping().unwrap().len(), 2);
    for tool in mcp::TOOLS {
        assert!(mcp::SCRIPT.contains(&format!("\"{tool}\"")), "{tool}");
    }
}

#[test]
fn only_the_agent_runtime_gets_a_ticket_and_only_with_a_folder() {
    let (_dir, root) = folder();
    let ticket_of = |command: &Command| {
        command
            .get_envs()
            .find(|(key, _)| *key == super::TICKET_ENV)
            .and_then(|(_, value)| value.map(|v| v.to_string_lossy().into_owned()))
    };
    let mut dashboard = Command::new("hermes");
    dashboard
        .arg("dashboard")
        .env(super::TICKET_ENV, "inherited");
    super::apply_env(&mut dashboard, Some(&root));
    let ticket = ticket_of(&dashboard).unwrap();
    assert_eq!(ticket.len(), 64);
    let mut helper = Command::new("hermes");
    helper.arg("cron").env(super::TICKET_ENV, "inherited");
    super::apply_env(&mut helper, Some(&root));
    assert_eq!(ticket_of(&helper), None);
    let mut bare = Command::new("hermes");
    bare.arg("dashboard");
    super::apply_env(&mut bare, None);
    assert_eq!(ticket_of(&bare), None);
}

// --- the service: tickets, tokens, routes -----------------------------------

#[test]
fn a_ticket_buys_a_token_bound_to_its_folder_and_the_last_claim_wins() {
    let service = ensure_started().unwrap();
    let (_a, folder_a) = folder();
    let (_b, folder_b) = folder();
    put(&folder_a, "a.rs", "fn in_a() {}\n");
    put(&folder_b, "b.rs", "fn in_b() {}\n");
    let ticket = super::issue_ticket(&folder_a);
    let claim = || {
        post(
            service.tools_port,
            "/structure/claim",
            None,
            &json!({"ticket": ticket}),
        )
    };
    let (status, claimed) = claim();
    assert_eq!(status, 200, "{claimed}");
    let first = claimed["token"].as_str().unwrap().to_string();
    assert_ne!(first, ticket);
    let find = |token: &str, name: &str| {
        post(
            service.tools_port,
            "/structure/find_symbol",
            Some(token),
            &json!({"name": name}),
        )
    };
    assert_eq!(find(&first, "in_a").0, 200);
    // A server started again claims again: the new token works, the old
    // one no longer does.
    let (status, again) = claim();
    assert_eq!(status, 200);
    let second = again["token"].as_str().unwrap().to_string();
    assert_ne!(second, first);
    assert_eq!(find(&first, "in_a").0, 401);
    // The token reads its folder and nothing else; the ticket is no token.
    let (status, found) = find(&second, "in_a");
    assert_eq!(status, 200);
    assert_eq!(found["definitions"][0]["file"], "a.rs");
    assert_eq!(find(&second, "in_b").1["definitions"], json!([]));
    assert_eq!(find(&ticket, "in_a").0, 401);
    // An unknown ticket buys nothing.
    let (status, _) = post(
        service.tools_port,
        "/structure/claim",
        None,
        &json!({"ticket": "nope"}),
    );
    assert_eq!(status, 401);
    // The plugin's token parses, and only parses.
    let (status, verdicts) = post(
        service.port,
        "/structure/parse",
        Some(&service.token),
        &json!({"files": [{"path": "x.rs", "before": "fn a() {}", "after": "fn a() {"}]}),
    );
    assert_eq!(status, 200);
    assert_eq!(verdicts["files"][0]["veto"], true);
    let (status, _) = post(
        service.port,
        "/structure/symbols",
        Some(&service.token),
        &json!({"path": "a.rs"}),
    );
    assert_eq!(status, 401);
    let (status, _) = post(
        service.port,
        "/structure/parse",
        None,
        &json!({"files": []}),
    );
    assert_eq!(status, 401);
}

/// An apply is bound to the call that asked for it. Two runtimes on one
/// folder (two tokens), two Code mode runs on it, and a session outside
/// Code mode: a call opens a step only for a followed session, and only
/// for the rewrite its arguments name; another token replaying its own
/// rewrite during that step is refused every time; each rewrite lands in
/// the step of its own call, in its own run.
#[test]
fn an_apply_is_bound_to_the_call_that_asked_for_it() {
    let service = ensure_started().unwrap();
    let (_dir, root) = folder();
    put(&root, "a.rs", "fn in_a() {}\n");
    put(&root, "b.rs", "fn in_b() {}\n");
    let token = |ticket: String| {
        post(
            service.tools_port,
            "/structure/claim",
            None,
            &json!({"ticket": ticket}),
        )
        .1["token"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let (first, second) = (
        token(super::issue_ticket(&root)),
        token(super::issue_ticket(&root)),
    );
    let (store_a, store_b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let run_a = followed_run(&root, store_a.path(), "session-run-a");
    let run_b = followed_run(&root, store_b.path(), "session-run-b");
    let preview = |token: &str, from: &str, to: &str| {
        post(
            service.tools_port,
            "/structure/rewrite",
            Some(token),
            &json!({"pattern": format!("fn {from}() {{}}"), "rewrite": format!("fn {to}() {{}}"), "language": "rust"}),
        )
        .1["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let x = preview(&first, "in_a", "renamed_a");
    let y = preview(&second, "in_b", "renamed_b");
    let step = |what: &str, session: &str, call: &str, id: &str| {
        post(
            service.port,
            &format!("/step/{what}"),
            Some(&service.token),
            &json!({"session_id": session, "tool_call_id": call, "tool_name": mcp::APPLY_TOOL, "rewrite_id": id}),
        )
        .1
    };
    let apply = |token: &str, id: &str| {
        post(
            service.tools_port,
            "/structure/rewrite/apply",
            Some(token),
            &json!({"id": id}),
        )
    };
    // A session outside Code mode: no step, refused.
    assert_eq!(
        step("begin", "session-plain", "call-plain", &x)["tracked"],
        false
    );
    let (status, refused) = apply(&first, &x);
    assert_eq!(
        (status, refused["code"].as_str()),
        (400, Some("code_structure_not_followed"))
    );
    let _ = step("end", "session-plain", "call-plain", &x);
    // Run B's call opens a step for Y: the other token's X is refused, again
    // and again, while it is open.
    assert_eq!(
        step("begin", "session-run-b", "call-b", &y)["tracked"],
        true
    );
    for _ in 0..20 {
        assert_eq!(apply(&first, &x).1["code"], "code_structure_not_followed");
    }
    assert_eq!(
        std::fs::read_to_string(root.join("a.rs")).unwrap(),
        "fn in_a() {}\n"
    );
    let (status, applied) = apply(&second, &y);
    assert_eq!(status, 200, "{applied}");
    // The window served once.
    let again = preview(&second, "renamed_b", "in_b");
    assert_eq!(
        apply(&second, &again).1["code"],
        "code_structure_not_followed"
    );
    let ended = step("end", "session-run-b", "call-b", &y);
    let n = ended["step"].as_u64().unwrap();
    let in_b = run_b
        .steps()
        .into_iter()
        .find(|s| u64::from(s.n) == n)
        .unwrap();
    assert_eq!(in_b.tool_call_id.as_deref(), Some("call-b"));
    assert_eq!(in_b.files, vec!["b.rs"]);
    // Run A's call, for X: written in run A's step.
    assert_eq!(
        step("begin", "session-run-a", "call-a", &x)["tracked"],
        true
    );
    let (status, applied) = apply(&first, &x);
    assert_eq!(status, 200, "{applied}");
    let n = step("end", "session-run-a", "call-a", &x)["step"]
        .as_u64()
        .unwrap();
    let in_a = run_a
        .steps()
        .into_iter()
        .find(|s| u64::from(s.n) == n)
        .unwrap();
    assert_eq!(in_a.tool_call_id.as_deref(), Some("call-a"));
    assert!(in_a.files.contains(&"a.rs".to_string()), "{:?}", in_a.files);
    assert_eq!(
        std::fs::read_to_string(root.join("a.rs")).unwrap(),
        "fn renamed_a() {}\n"
    );
    // Replayed after its step: gone.
    assert_eq!(
        apply(&first, &x).1["code"],
        "code_structure_unknown_rewrite"
    );
    for session in ["session-run-a", "session-run-b"] {
        unregister(session);
    }
    run_a.close();
    run_b.close();
}

// --- the MCP server and the plugin, from a real Python -----------------------

/// The tools a server of this process offers: the code wiki's question
/// only where the wiki is (lot C8.3, second pass; no test installs it).
fn offered_here() -> Vec<&'static str> {
    mcp::TOOLS
        .iter()
        .copied()
        .filter(|tool| *tool != "code_wiki_ask" || crate::code::wiki::installed().is_some())
        .collect()
}

fn rpc(child: &mut std::process::Child, messages: &[Value]) -> Vec<Value> {
    let stdin = child.stdin.as_mut().unwrap();
    for message in messages {
        stdin.write_all(format!("{message}\n").as_bytes()).unwrap();
    }
    stdin.flush().unwrap();
    drop(child.stdin.take());
    let mut out = String::new();
    child
        .stdout
        .as_mut()
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    child.wait().unwrap();
    out.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn mcp_server(script: &Path, url: &str, ticket: &str, cwd: &Path) -> std::process::Child {
    Command::new("python3")
        .arg(script)
        .env(super::URL_ENV, url)
        .env(super::TICKET_ENV, ticket)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

#[test]
fn the_mcp_server_claims_its_folder_and_relays_every_tool() {
    if !crate::test_python::python3_available("the code MCP server's test") {
        return;
    }
    let service = ensure_started().unwrap();
    let (_dir, root) = folder();
    put(
        &root,
        "src/a.py",
        "def greet(name):\n    print(\"hi\", name)\n",
    );
    let scripts = tempfile::tempdir().unwrap();
    let script = mcp::write_script(scripts.path()).unwrap();
    let ticket = super::issue_ticket(&root);
    let mut server = mcp_server(&script, &service.tools_url(), &ticket, &root);
    let call = |id: u32, name: &str, arguments: Value| json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": arguments}});
    let replies = rpc(
        &mut server,
        &[
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
            call(
                3,
                "structural_search",
                json!({"pattern": "print($$$A)", "language": "python"}),
            ),
            call(4, "symbols", json!({"path": "src/a.py"})),
            call(5, "find_symbol", json!({"name": "greet"})),
            call(
                6,
                "structural_rewrite",
                json!({"pattern": "print($$$A)", "rewrite": "log($$$A)", "language": "python"}),
            ),
            call(7, "structural_rewrite_apply", json!({"id": "rw_unknown"})),
            call(
                8,
                "structural_search",
                json!({"pattern": "x", "language": "cobol"}),
            ),
        ],
    );
    let tools: Vec<&str> = replies[1]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    // The wiki's question only where the wiki is (no test installs it).
    let offered = offered_here();
    assert_eq!(tools, offered);
    let search = &replies[2]["result"]["structuredContent"];
    assert_eq!(search["matches"][0]["file"], "src/a.py");
    assert_eq!(search["matches"][0]["variables"]["$$$A"], "\"hi\", name");
    assert_eq!(
        replies[3]["result"]["structuredContent"]["symbols"][0]["name"],
        "greet"
    );
    assert_eq!(
        replies[4]["result"]["structuredContent"]["definitions"][0]["kind"],
        "function"
    );
    assert!(replies[5]["result"]["structuredContent"]["diff"]
        .as_str()
        .unwrap()
        .contains("+    log(\"hi\", name)"));
    assert_eq!(replies[6]["result"]["isError"], true);
    assert_eq!(replies[7]["result"]["isError"], true);
    // Nothing was written by the preview.
    assert!(std::fs::read_to_string(root.join("src/a.py"))
        .unwrap()
        .contains("print("));

    // The runtime starts its server again: the same ticket claims again,
    // and the new server has its tools and answers.
    let mut second = mcp_server(&script, &service.tools_url(), &ticket, &root);
    let replies = rpc(
        &mut second,
        &[
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "symbols", "arguments": {"path": "src/a.py"}}}),
        ],
    );
    assert_eq!(
        replies[0]["result"]["tools"].as_array().unwrap().len(),
        offered.len()
    );
    assert_eq!(
        replies[1]["result"]["structuredContent"]["symbols"][0]["name"],
        "greet"
    );
    // A runtime without a folder: Hermes leaves the placeholder as it is.
    let mut bare = mcp_server(
        &script,
        "${SUBROSA_CODE_MCP_URL}",
        "${SUBROSA_CODE_MCP_TICKET}",
        &root,
    );
    let replies = rpc(
        &mut bare,
        &[json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})],
    );
    assert_eq!(replies[0]["result"]["tools"], json!([]));
}

fn vendored_hermes() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hermes-pinned")
}

/// The plugin's `pre_tool_call` against a live service, the way the runtime
/// calls it: a breaking edit refused with its line, an already broken file
/// and an unknown language let through, a new file refused once, and every
/// edit let through when the service does not answer.
#[test]
fn the_plugin_vetoes_a_breaking_edit_and_fails_open() {
    if !crate::test_python::python3_available("the edit veto's test") {
        return;
    }
    let service = ensure_started().unwrap();
    let (_dir, root) = folder();
    put(&root, "ok.rs", "fn main() {\n    let a = 1;\n}\n");
    put(&root, "broken.rs", "fn main() {\n");
    put(&root, "notes.toml", "a = 1\n");
    let home = tempfile::tempdir().unwrap();
    crate::code::plugin::install(home.path()).unwrap();
    let plugin = home.path().join("plugins/subrosa_code/__init__.py");
    let script = r#"import importlib.util, json, sys
sys.path.insert(0, sys.argv[2])
spec = importlib.util.spec_from_file_location('subrosa_code', sys.argv[1])
plugin = importlib.util.module_from_spec(spec)
spec.loader.exec_module(plugin)
hooks = {}
class Ctx:
    def register_hook(self, name, fn): hooks[name] = fn
    def register_middleware(self, kind, fn): pass
plugin.register(Ctx())
# The session began a turn of its own (`pre_llm_call`): a top-level one.
plugin._top_sessions.add('s1')
veto = hooks['pre_tool_call']
# A session the service said has no run: its silence lets the veto fail
# open as before (audit P2, M-1); an unknown one would be refused.
plugin._followed['s1'] = False
def ask(tool, args, session='s1'):
    return veto(tool_name=tool, args=args, session_id=session, tool_call_id='c', task_id='t')
out = {
    'patch_breaks': ask('patch', {'path': 'ok.rs', 'old_string': '    let a = 1;\n}', 'new_string': '    let a = (1;\n}'}),
    'v4a_breaks': ask('patch', {'mode': 'patch', 'patch': '*** Begin Patch\n*** Update File: ok.rs\n@@\n-    let a = 1;\n+    let a = 1\n+    if {\n*** End Patch\n'}),
    'write_fine': ask('write_file', {'path': 'ok.rs', 'content': 'fn main() {}\n'}),
    'already_broken': ask('write_file', {'path': 'broken.rs', 'content': 'fn main() {\n  // still\n'}),
    'unknown': ask('write_file', {'path': 'notes.toml', 'content': 'a = = ='}),
    'other_tool': ask('terminal', {'command': 'true'}),
    'new_first': ask('write_file', {'path': 'new.rs', 'content': 'fn x( {}'}),
    'new_again': ask('write_file', {'path': 'new.rs', 'content': 'fn x( {}'}),
}
print(json.dumps(out))
"#;
    let run = |url: &str, token: &str| {
        let coords = home
            .path()
            .join(format!("coords-{}.json", uuid::Uuid::new_v4().simple()));
        std::fs::write(&coords, json!({"url": url, "token": token}).to_string()).unwrap();
        let output = Command::new("python3")
            .arg("-c")
            .arg(script)
            .arg(&plugin)
            .arg(vendored_hermes())
            .env(crate::code::service::COORDS_ENV, &coords)
            .env("HERMES_HOME", home.path())
            .env("TERMINAL_CWD", &root)
            .current_dir(&root)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let parsed: Value = serde_json::from_slice(&output.stdout).unwrap();
        (parsed, String::from_utf8_lossy(&output.stderr).into_owned())
    };
    let (out, _) = run(&service.url(), &service.token);
    let message = out["patch_breaks"]["message"].as_str().unwrap();
    assert_eq!(out["patch_breaks"]["action"], "block");
    assert!(
        message.contains("ok.rs unable to parse as rust (it parsed before)"),
        "{message}"
    );
    assert!(message.contains("line 2, column"), "{message}");
    assert!(message.contains("2 |     let a = (1;"), "{message}");
    assert_eq!(out["v4a_breaks"]["action"], "block", "{out}");
    for passes in [
        "write_fine",
        "already_broken",
        "unknown",
        "other_tool",
        "new_again",
    ] {
        assert_eq!(out[passes], Value::Null, "{passes}: {out}");
    }
    assert!(out["new_first"]["message"]
        .as_str()
        .unwrap()
        .contains("the new file new.rs does not parse as rust"));

    // Nothing listens: every edit passes, and the log says why.
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = closed.local_addr().unwrap().port();
    drop(closed);
    let (out, log) = run(&format!("http://127.0.0.1:{port}"), "token");
    assert_eq!(out["patch_breaks"], Value::Null, "{out}");
    assert!(log.contains("the edit is not checked"), "{log}");
}

/// The cost of the veto on real edits of real files: `cargo test --lib
/// --features code-cli the_cost_of_the_edit_veto -- --ignored --nocapture`
/// and read the line it prints. `SUBROSA_VETO_REPO` picks the repository
/// (this one by default), `SUBROSA_VETO_FILES` the number of files (200).
#[test]
#[ignore = "a measurement, not a check"]
fn the_cost_of_the_edit_veto() {
    if !crate::test_python::python3_available("the veto measurement") {
        return;
    }
    let service = ensure_started().unwrap();
    let repo = std::env::var_os("SUBROSA_VETO_REPO")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join(".."));
    let files = std::env::var("SUBROSA_VETO_FILES").unwrap_or_else(|_| "200".into());
    let home = tempfile::tempdir().unwrap();
    crate::code::plugin::install(home.path()).unwrap();
    let coords = home.path().join("coords-bench.json");
    std::fs::write(
        &coords,
        json!({"url": service.url(), "token": service.token}).to_string(),
    )
    .unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/code-eval/veto_latency.py");
    let output = Command::new("python3")
        .arg(script)
        .arg(home.path().join("plugins/subrosa_code/__init__.py"))
        .arg(vendored_hermes())
        .arg(&repo)
        .arg("--files")
        .arg(&files)
        .env(crate::code::service::COORDS_ENV, &coords)
        .env("HERMES_HOME", home.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    eprintln!(
        "edit veto cost: {}",
        String::from_utf8_lossy(&output.stdout).trim()
    );
}

/// A real, free start: the installed runtime, started the way the CLI
/// starts it (its config with the `subrosa_code` server, its jail, the
/// ticket for its folder), discovers the server and offers its five tools
/// to the model; no prompt is sent, so nothing is billed. Ignored by
/// default: it needs the runtime the app installs. Run with `cargo test
/// --features code-cli --lib -- --ignored a_real_runtime_offers`.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "starts the installed agent runtime"]
fn a_real_runtime_offers_the_structural_tools() {
    use crate::hermes_bridge::headless::{self, HeadlessOptions};
    let Some(app_data) = crate::code::cli::default_data_dir() else {
        return;
    };
    let installed = app_data.join("hermes-runtime");
    if !installed.join("runtime.json").exists() {
        eprintln!("no installed runtime in {}; skipped", installed.display());
        return;
    }
    let data = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(&installed, data.path().join("hermes-runtime")).unwrap();
    let (_work, work_dir) = folder();
    put(&work_dir, "src/lib.rs", "pub fn answer() -> u32 { 42 }\n");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let offered = runtime.block_on(async {
        let proxy = headless::start_provider_proxy("kimi-k2-7-code".into())
            .await
            .unwrap();
        let mut hermes = headless::start_runtime(HeadlessOptions {
            data_dir: data.path(),
            working_dir: &work_dir,
            write_grant: true,
            model: "kimi-k2-7-code",
            proxy_port: proxy.port,
            proxy_token: &proxy.token,
            // Beside the checks server (lot C1.5), as the CLI starts it.
            offer_checks: true,
            trust_folder: true,
            egress: None,
            lock_checks: false,
            context_length: None,
            supervised: false,
            acp: None,
            team: false,
            runtime: None,
        })
        .await
        .unwrap();
        hermes.test_owns_its_session();
        let mut gateway =
            crate::code::cli::gateway::Gateway::connect(hermes.port, &hermes.gateway_path())
                .await
                .unwrap();
        // The dashboard discovers its MCP servers in the background.
        let mut offered = Vec::new();
        for _ in 0..60 {
            let shown = gateway
                .request("tools.show", json!({}), std::time::Duration::from_secs(30))
                .await
                .unwrap();
            offered = shown["sections"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|section| section["tools"].as_array().cloned().unwrap_or_default())
                .filter_map(|tool| tool["name"].as_str().map(str::to_string))
                .filter(|name| name.starts_with("mcp__subrosa_code__"))
                .collect();
            if offered.len() == offered_here().len() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
        gateway.close().await;
        hermes.test_owns_its_tree();
        hermes.shutdown();
        offered
    });
    eprintln!("the runtime offers: {offered:?}");
    // Its plugin got the code service's token through the inherited pipe,
    // under the jail, and no coordinates file was written.
    let agent_log = std::fs::read_to_string(data.path().join("code-cli/hermes/logs/agent.log"))
        .unwrap_or_default();
    assert!(
        agent_log.contains("steps go to the code service"),
        "{agent_log}"
    );
    let coords_dir = data.path().join("code-cli/hermes/subrosa-code");
    let files = std::fs::read_dir(&coords_dir)
        .map(|dir| dir.count())
        .unwrap_or(0);
    assert_eq!(files, 0, "a coordinates file was written");
    if offered.len() != offered_here().len() {
        let logs = data.path().join("code-cli/hermes/logs");
        for entry in std::fs::read_dir(&logs).into_iter().flatten().flatten() {
            let text = std::fs::read_to_string(entry.path()).unwrap_or_default();
            let tail: Vec<&str> = text
                .lines()
                .filter(|l| l.contains("MCP") || l.contains("mcp") || l.contains("subrosa_code"))
                .collect();
            eprintln!("--- {}:\n{}", entry.path().display(), tail.join("\n"));
        }
    }
    let mut expected: Vec<String> = offered_here()
        .iter()
        .map(|tool| format!("mcp__subrosa_code__{tool}"))
        .collect();
    expected.sort();
    let mut offered = offered;
    offered.sort();
    assert_eq!(offered, expected);
}

/// L249: the two MCP scripts are written whole and put in place by a rename,
/// so a runtime that starts while another rewrites them reads the old
/// script or the new one, never a truncated one. A second name of the old
/// file (a hard link) keeps the old content: the file was replaced, not
/// written through. No temporary file is left, and a failure leaves the old
/// script as it was.
#[cfg(unix)]
#[test]
fn the_mcp_scripts_are_replaced_whole_never_written_through() {
    type Install = fn(&std::path::Path) -> std::io::Result<std::path::PathBuf>;
    let both: [(&str, Install, &str); 2] = [
        (
            "structure",
            mcp::write_script,
            include_str!("../../hermes/subrosa_code_mcp.py"),
        ),
        (
            "checks",
            crate::code::checks::mcp::install,
            include_str!("../../hermes/subrosa_checks_mcp.py"),
        ),
    ];
    for (name, install, script) in both {
        let dir = tempfile::tempdir().unwrap();
        let path = install(dir.path()).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), script, "{name}");
        // An older script stands there, with another name of its own.
        std::fs::write(&path, "old script").unwrap();
        let elsewhere = dir.path().join("old-name");
        std::fs::hard_link(&path, &elsewhere).unwrap();
        let again = install(dir.path()).unwrap();
        assert_eq!(again, path, "{name}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), script, "{name}");
        assert_eq!(
            std::fs::read_to_string(&elsewhere).unwrap(),
            "old script",
            "{name}: the old file was written through"
        );
        // A link at the script's name is replaced, never written through.
        let outside = tempfile::tempdir().unwrap();
        let target = outside.path().join("target");
        std::fs::write(&target, "not ours").unwrap();
        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(&target, &path).unwrap();
        install(dir.path()).unwrap();
        assert_eq!(
            std::fs::read_to_string(&target).unwrap(),
            "not ours",
            "{name}"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), script, "{name}");
        // Nothing but the script and the extra name is left in the folder.
        let mut left: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left.len(), 2, "{name}: {left:?}");
        assert!(left.iter().all(|file| !file.ends_with(".tmp")), "{left:?}");
    }
    // A folder that cannot take the new file leaves the old script.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("script.py");
    std::fs::write(&path, "kept").unwrap();
    let blocked = dir.path().join("script.py").join("inside");
    assert!(mcp::replace_file(&blocked, b"new").is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "kept");
    // A replacement that fails after the new file was written leaves no
    // temporary file behind: here a folder stands at the script's name.
    let stuck = dir.path().join("stuck.py");
    std::fs::create_dir_all(stuck.join("inside")).unwrap();
    assert!(mcp::replace_file(&stuck, b"new").is_err());
    assert!(stuck.join("inside").exists());
    let temporary: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".tmp"))
        .collect();
    assert!(temporary.is_empty(), "{temporary:?}");
}
