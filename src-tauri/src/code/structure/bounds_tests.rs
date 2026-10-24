//! The structural tools' bounds and the veto's precision: one walk at a
//! time and one deadline per request, a cap on what previews keep, JSONC,
//! `.gitignore` for `symbols`, and the plugin's prediction where the runtime
//! normalizes or refuses.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde_json::{json, Value};

use super::parse::verdict;
use super::walk::{Deadline, Folder, REQUEST_BUDGET};
use super::{search, symbols};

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

fn open(root: &Path) -> Folder {
    Folder::open(root).unwrap()
}

fn soon() -> Deadline {
    Deadline::after(REQUEST_BUDGET)
}

#[test]
fn one_walk_at_a_time_and_one_deadline_per_request() {
    let (_dir, root) = folder();
    put(&root, "a.rs", "fn a() { foo(1); }\n");
    {
        let _held = search::one_at_a_time(&root).unwrap();
        let busy = search::search(&open(&root), "foo($A)", "rust", None, None, soon()).unwrap_err();
        assert_eq!(busy.code, "code_structure_busy");
        assert_eq!(
            symbols::find_symbol(&open(&root), "a", None, None, soon())
                .unwrap_err()
                .code,
            "code_structure_busy"
        );
    }
    // Free again once the first one answered.
    let found = search::search(&open(&root), "foo($A)", "rust", None, None, soon()).unwrap();
    assert_eq!(found["matches"].as_array().unwrap().len(), 1);
    // A deadline already passed: nothing parsed, and said so.
    let late = search::search(
        &open(&root),
        "foo($A)",
        "rust",
        None,
        None,
        Deadline::after(Duration::ZERO),
    )
    .unwrap();
    assert_eq!(late["matches"], json!([]));
    assert_eq!(late["truncated_walk"], true);
}

#[test]
fn previews_keep_a_bounded_amount_of_content() {
    let (_dir, root) = folder();
    put(
        &root,
        "a.rs",
        &format!("fn a() {{ foo(1); }}\n{}", "// pad\n".repeat(200)),
    );
    search::KEPT_CAP.with(|cap| cap.set(500));
    let refused =
        search::rewrite(&open(&root), "foo($A)", "bar($A)", "rust", None, soon()).unwrap_err();
    search::KEPT_CAP.with(|cap| cap.set(search::MAX_KEPT_BYTES));
    assert_eq!(refused.code, "code_structure_too_large");
    assert!(refused.message.contains("path_glob"), "{}", refused.message);
    assert!(search::rewrite(&open(&root), "foo($A)", "bar($A)", "rust", None, soon()).is_ok());
}

#[test]
fn jsonc_is_never_held_to_strict_json() {
    let broken_jsonc = "{\n  // a comment\n  \"a\": 1,\n}\n";
    for path in [
        "tsconfig.json",
        "packages/x/tsconfig.build.json",
        "jsconfig.json",
        ".vscode/settings.json",
        ".devcontainer/devcontainer.json",
    ] {
        let seen = verdict(path, Some("{\"a\": 1}\n"), broken_jsonc);
        assert!(!seen.veto, "{path}");
        assert_eq!(seen.language, Some("jsonc"), "{path}");
    }
    // A JSON file that used comments before the edit is JSONC too.
    let commented = verdict(
        "config/app.json",
        Some("{\n  // note\n  \"a\": 1\n}\n"),
        "{\"a\": 1,}",
    );
    assert!(!commented.veto);
    // A plain JSON file is held to JSON.
    assert!(verdict("package.json", Some("{\"a\": 1}\n"), "{\"a\": 1,,}").veto);
}

#[test]
fn symbols_leave_ignored_files_out() {
    let (_dir, root) = folder();
    put(&root, ".gitignore", "generated/\n*.gen.rs\n");
    put(&root, "generated/a.rs", "fn hidden() {}\n");
    put(&root, "b.gen.rs", "fn hidden_too() {}\n");
    put(&root, "src/c.rs", "fn shown() {}\n");
    put(&root, "src/.gitignore", "local.rs\n");
    put(&root, "src/local.rs", "fn local() {}\n");
    for ignored in ["generated/a.rs", "b.gen.rs", "src/local.rs"] {
        assert_eq!(
            symbols::symbols(&open(&root), ignored).unwrap_err().code,
            "code_structure_ignored",
            "{ignored}"
        );
    }
    assert_eq!(
        symbols::symbols(&open(&root), "src/c.rs").unwrap()["symbols"][0]["name"],
        "shown"
    );
    let listed: Vec<PathBuf> = open(&root)
        .files(&[], None, soon())
        .files
        .into_iter()
        .map(|entry| entry.relative)
        .collect();
    assert_eq!(listed, vec![PathBuf::from("src/c.rs")]);
}

/// The plugin's prediction where the runtime normalizes line endings or
/// cannot read a file, and its veto when the service hangs.
#[test]
fn the_plugin_predicts_line_endings_skips_binaries_and_fails_open_on_a_delay() {
    if !crate::test_python::python3_available("the veto prediction test") {
        return;
    }
    let (_dir, root) = folder();
    put(&root, "crlf.rs", "fn a() {\r\n    1\r\n}\r\n");
    std::fs::write(root.join("blob.rs"), [0u8, 159, 146, 150, 0, 1, 2, 3]).unwrap();
    // A service that accepts and never answers.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = silent.local_addr().unwrap().port();
    let home = tempfile::tempdir().unwrap();
    crate::code::plugin::install(home.path()).unwrap();
    let coords = home.path().join("coords-silent.json");
    std::fs::write(
        &coords,
        json!({"url": format!("http://127.0.0.1:{port}"), "token": "t"}).to_string(),
    )
    .unwrap();
    let script = r#"import importlib.util, json, sys, time
sys.path.insert(0, sys.argv[2])
spec = importlib.util.spec_from_file_location('subrosa_code', sys.argv[1])
plugin = importlib.util.module_from_spec(spec)
spec.loader.exec_module(plugin)
plugin.VETO_TIMEOUT_S = 0.5
crlf = plugin.edits_of('patch', {'path': 'crlf.rs', 'old_string': '    1\n}', 'new_string': '    2\n}'})
blob = plugin.edits_of('patch', {'mode': 'patch', 'patch': '*** Begin Patch\n*** Add File: blob.rs\n+fn x( {}\n*** End Patch\n'})
started = time.monotonic()
answer = plugin._veto(tool_name='write_file', args={'path': 'crlf.rs', 'content': 'fn a( {'}, session_id='s')
print(json.dumps({'crlf': crlf[0][2], 'blob': blob, 'answer': answer, 'waited': time.monotonic() - started}))
"#;
    let output = Command::new("python3")
        .arg("-c")
        .arg(script)
        .arg(home.path().join("plugins/subrosa_code/__init__.py"))
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hermes-pinned"))
        .env(crate::code::service::COORDS_ENV, &coords)
        .env("HERMES_HOME", home.path())
        .env("TERMINAL_CWD", &root)
        .current_dir(&root)
        .output()
        .unwrap();
    drop(silent);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).unwrap();
    // The runtime writes a replacement with the file's own endings.
    assert_eq!(out["crlf"], "fn a() {\r\n    2\r\n}\r\n");
    // A file the runtime does not read as text is not checked at all.
    assert_eq!(out["blob"], Value::Null);
    // A service that does not answer lets the edit through, in time.
    assert_eq!(out["answer"], Value::Null);
    assert!(out["waited"].as_f64().unwrap() < 3.0, "{out}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("the edit is not checked"));
}

/// How often the veto would have refused an edit a person committed: every
/// file changed by the last 200 commits of this repository (merges left
/// out), replayed as an edit from its version before to its version after.
/// A refusal there is a false refusal. `cargo test --lib --features
/// code-cli the_veto_precision -- --ignored --nocapture`;
/// `SUBROSA_VETO_REPO` and `SUBROSA_VETO_COMMITS` change the repository and
/// the count.
#[test]
#[ignore = "a measurement, not a check"]
fn the_veto_precision_on_committed_edits() {
    let repo = std::env::var_os("SUBROSA_VETO_REPO")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join(".."));
    let commits = std::env::var("SUBROSA_VETO_COMMITS").unwrap_or_else(|_| "200".into());
    let git = |args: &[&str]| -> Option<Vec<u8>> {
        let output = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            .output()
            .ok()?;
        output.status.success().then_some(output.stdout)
    };
    let list = git(&["log", "--no-merges", "-n", &commits, "--format=%H"]).unwrap();
    let (mut edits, mut created, mut refused, mut refused_new) = (0, 0, Vec::new(), Vec::new());
    for commit in String::from_utf8_lossy(&list).lines() {
        let changed = git(&[
            "diff-tree",
            "--no-commit-id",
            "-r",
            "--name-status",
            "--no-renames",
            commit,
        ])
        .unwrap_or_default();
        for line in String::from_utf8_lossy(&changed).lines() {
            let mut parts = line.split('\t');
            let (Some(status), Some(path)) = (parts.next(), parts.next()) else {
                continue;
            };
            if super::lang::Lang::from_path(Path::new(path)).is_none() {
                continue;
            }
            let Some(after) = git(&["show", &format!("{commit}:{path}")]) else {
                continue;
            };
            let Ok(after) = String::from_utf8(after) else {
                continue;
            };
            if after.len() > 1_000_000 {
                continue;
            }
            match status {
                "M" => {
                    let Some(before) = git(&["show", &format!("{commit}^:{path}")])
                        .and_then(|bytes| String::from_utf8(bytes).ok())
                    else {
                        continue;
                    };
                    edits += 1;
                    let seen = verdict(path, Some(&before), &after);
                    if seen.veto {
                        refused.push(format!(
                            "{} {path} {:?}",
                            &commit[..9],
                            seen.error.map(|e| (e.line, e.column))
                        ));
                    }
                }
                "A" => {
                    created += 1;
                    if verdict(path, None, &after).veto {
                        refused_new.push(format!("{} {path}", &commit[..9]));
                    }
                }
                _ => {}
            }
        }
    }
    eprintln!(
        "veto precision: {edits} edits of existing files, {} refused ({:.2} %); {created} new files, {} refused once ({:.2} %)\nrefused edits: {refused:#?}\nrefused new files: {refused_new:#?}",
        refused.len(),
        100.0 * refused.len() as f64 / f64::from(edits.max(1)),
        refused_new.len(),
        100.0 * refused_new.len() as f64 / f64::from(created.max(1)),
    );
}

#[test]
fn typescript_type_queries_of_an_import_parse() {
    use super::lang::Lang;
    use super::parse::first_error;
    for source in [
        "const actual = await original<typeof import(\"../lib/a\")>();\n",
        "vi.mock(\"x\", async (importOriginal) => ({ ...(await importOriginal<typeof import('x')>()) }));\n",
        "type A = typeof import(\"./a\");\n",
    ] {
        assert_eq!(first_error(Lang::TypeScript, source), None, "{source}");
        assert_eq!(first_error(Lang::Tsx, source), None, "{source}");
    }
}
