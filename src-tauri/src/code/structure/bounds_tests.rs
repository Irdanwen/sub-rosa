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
waited = time.monotonic() - started
plugin.BEGIN_TIMEOUT_S = 0.5
plugin.END_TIMEOUT_S = 0.5
apply = plugin._execution(tool_name=plugin.APPLY_TOOL, args={'id': 'rw_x'}, next_call=lambda a: 'ran', session_id='s', tool_call_id='c-apply')
print(json.dumps({'crlf': crlf[0][2], 'blob': blob, 'answer': answer, 'waited': waited, 'apply': apply}))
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
    // An apply whose step could not be opened is not run, and says why.
    let apply = out["apply"].as_str().unwrap();
    assert!(
        apply.contains("did not answer the start of this step"),
        "{apply}"
    );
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
    // Only a whole string literal is read as a name: an error inside the
    // parentheses, or across lines, is never hidden.
    for broken in [
        "const a = await original<typeof import(\"x\" +)>();\n",
        "const a = await original<typeof import(x)>();\n",
        "const a = await original<typeof import(\"x\", )>();\n",
        "const a = await original<typeof import(\n\"x\")>(;\n",
        "const a = await original<typeof import(`${x}`)>();\n",
    ] {
        assert!(first_error(Lang::TypeScript, broken).is_some(), "{broken}");
    }
    // The text guard alone: the first error falls in the masked span, but
    // its `typeof` is inside a string.
    let in_text_only = "const s = 'typeof import(' + x')';\n";
    assert!(first_error(Lang::TypeScript, in_text_only).is_some());
    assert!(super::parse::verdict("src/q.ts", Some("const s = 1;\n"), in_text_only).veto);
    // Inside a template's `${...}` it is code again: no false refusal.
    let in_template = "const t = `${f<typeof import(\"x\")>()}`;\n";
    assert_eq!(first_error(Lang::TypeScript, in_template), None);
    assert!(!super::parse::verdict("src/t.ts", Some("const t = 1;\n"), in_template).veto);
    // JSX text is text: no mask there, and the file's own error elsewhere
    // is the one reported.
    let jsx = "const A = () => <p>typeof import(\"x\")</p>;\n";
    assert_eq!(first_error(Lang::Tsx, jsx), None);
    let jsx_and_error = "const A = () => <p>typeof import(\"x\")</p>; const b = ;\n";
    let error = first_error(Lang::Tsx, jsx_and_error).unwrap();
    assert!(error.column > jsx.trim_end().chars().count(), "{error:?}");
    // A `typeof import("x")` that is text, not code, masks nothing.
    let in_a_string = "const s = \"typeof import(\"x\")\";\n";
    assert!(first_error(Lang::TypeScript, in_a_string).is_some());
    assert!(super::parse::verdict("src/s.ts", Some("const s = 1;\n"), in_a_string).veto);
    // An error elsewhere in a file that also has the grammar's gap is the
    // error reported, positioned on the real text (a path that is not
    // ASCII before it on the line).
    let both = "const a = await original<typeof import(\"./é€\")>(); const b = ;\n";
    let ascii = "const a = await original<typeof import(\"./ab\")>(); const b = ;\n";
    let error = first_error(Lang::TypeScript, both).unwrap();
    let same = first_error(Lang::TypeScript, ascii).unwrap();
    assert_eq!(
        (error.line, error.column),
        (same.line, same.column),
        "{error:?}"
    );
    assert!(error.excerpt.contains("é€"), "{}", error.excerpt);
    // And the veto refuses such an edit of a file that parsed.
    let before = "const a = await original<typeof import(\"x\")>();\n";
    let after = "const a = await original<typeof import(\"x\" +)>();\n";
    let seen = super::parse::verdict("src/a.test.ts", Some(before), after);
    assert!(seen.veto);
    assert_eq!(seen.error.unwrap().column, 45);
}

/// Under a soft limit of 64 open files (set in a child test process, alone
/// in it): a folder of 1,000 sub-folders is walked in full, and a rewrite
/// of 500 files is applied, because a walk holds a few descriptors and a
/// rewrite one per folder it goes to.
#[cfg(unix)]
#[test]
fn a_wide_walk_and_rewrite_hold_few_descriptors() {
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "code::structure::bounds_tests::under_a_low_open_file_limit",
            "--ignored",
            "--test-threads=1",
            "--nocapture",
        ])
        .env("SUBROSA_LOW_OPEN_FILE_LIMIT", "64")
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && out.contains("1 passed"),
        "{out}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Run by [`a_wide_walk_and_rewrite_hold_few_descriptors`] in a process of
/// its own; does nothing elsewhere.
#[cfg(unix)]
#[test]
#[ignore = "run in a child process with a low open-file limit"]
fn under_a_low_open_file_limit() {
    let Some(limit) = std::env::var("SUBROSA_LOW_OPEN_FILE_LIMIT")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
    else {
        return;
    };
    let (_wide, wide) = folder();
    for n in 0..1000 {
        put(
            &wide,
            &format!("d{n:04}/m.rs"),
            &format!("fn f{n}() {{}}\n"),
        );
    }
    let (_many, many) = folder();
    for n in 0..500 {
        put(
            &many,
            &format!("p{}/f{n}.rs", n % 5),
            &format!("fn g{n}() {{ foo({n}); }}\n"),
        );
    }
    let store = tempfile::tempdir().unwrap();
    let run = std::sync::Arc::new(
        crate::code::timeline::RunTimeline::start(
            "run_low_fd",
            crate::code::timeline::Store::open(store.path(), &many).unwrap(),
        )
        .unwrap(),
    );
    // SAFETY: setrlimit on a buffer we own, in this process alone.
    let mut current: libc::rlimit = unsafe { std::mem::zeroed() };
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut current) },
        0
    );
    current.rlim_cur = limit;
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &current) }, 0);

    let listed = open(&wide).files(&[], None, soon());
    assert!(!listed.truncated);
    assert_eq!(listed.files.len(), 1000);

    let preview =
        search::rewrite(&open(&many), "foo($A)", "bar($A)", "rust", None, soon()).unwrap();
    assert_eq!(preview["files"].as_array().unwrap().len(), 500);
    let id = preview["id"].as_str().unwrap().to_string();
    assert!(run
        .begin(crate::code::timeline::CallBegin {
            call_id: "low-fd".into(),
            tool_name: super::mcp::APPLY_TOOL.into(),
            session_id: "s".into(),
            runtime_pid: None,
            args_digest: None,
            paths: Vec::new(),
            strategy: None,
        })
        .unwrap());
    super::open_apply(&id, run.clone(), "low-fd", None);
    let applied = search::apply(&open(&many), &id).unwrap();
    assert_eq!(applied["files"].as_array().unwrap().len(), 500);
    assert!(std::fs::read_to_string(many.join("p3/f3.rs"))
        .unwrap()
        .contains("bar(3)"));

    // Descriptors nearly exhausted: a folder that cannot be opened cuts
    // the walk, and the answer says so; it never just leaves folders out.
    let mut held = Vec::new();
    while let Ok(file) = std::fs::File::open(&wide) {
        held.push(file);
    }
    held.truncate(held.len().saturating_sub(3));
    let listed = open(&wide).files(&[], None, soon());
    drop(held);
    assert!(
        listed.truncated || listed.files.len() == 1000,
        "{} files listed, not said to be cut",
        listed.files.len()
    );
}

/// The MCP server tries its claim three times, the wait growing: a service
/// that is not ready for the first two still gives it its tools.
#[test]
fn the_mcp_server_tries_its_claim_again() {
    use std::io::{Read as _, Write as _};
    if !crate::test_python::python3_available("the claim retry test") {
        return;
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let server = std::thread::spawn(move || {
        let mut answered = Vec::new();
        let until = std::time::Instant::now() + Duration::from_secs(5);
        while answered.len() < 3 && std::time::Instant::now() < until {
            let Ok((mut stream, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            };
            let n = answered.len();
            stream.set_nonblocking(false).unwrap();
            let mut buffer = [0u8; 4096];
            let _ = stream.read(&mut buffer);
            answered.push(std::time::Instant::now());
            let (status, body) = if n < 2 {
                ("503 Service Unavailable", "{}".to_string())
            } else {
                ("200 OK", json!({"token": "t", "folder": "/x"}).to_string())
            };
            let _ = stream.write_all(
                format!(
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            );
        }
        answered
    });
    let scripts = tempfile::tempdir().unwrap();
    let script = super::mcp::write_script(scripts.path()).unwrap();
    let mut child = Command::new("python3")
        .arg(&script)
        .env(super::URL_ENV, format!("http://127.0.0.1:{port}"))
        .env(super::TICKET_ENV, "ticket")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n")
        .unwrap();
    let mut out = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    child.wait().unwrap();
    let answered = server.join().unwrap();
    assert_eq!(
        answered.len(),
        3,
        "the server claimed {} times",
        answered.len()
    );
    let reply: Value = serde_json::from_str(out.trim()).unwrap();
    // This claim says nothing of the code wiki: its question is not
    // offered (lot C8.3, second pass, B7).
    assert_eq!(
        reply["result"]["tools"].as_array().unwrap().len(),
        super::mcp::TOOLS.len() - 1
    );
    // The waits grow: about 0.2 s, then about 0.4 s.
    let first = answered[1] - answered[0];
    let second = answered[2] - answered[1];
    assert!(
        first >= Duration::from_millis(150) && second >= Duration::from_millis(350),
        "{first:?} {second:?}"
    );
}

/// A folder the walk cannot open (here, one without permissions) cuts the
/// walk, and the answer says so: never left out in silence.
#[cfg(unix)]
#[test]
fn a_folder_that_cannot_be_opened_cuts_the_walk_and_says_so() {
    use std::os::unix::fs::PermissionsExt as _;
    let (_dir, root) = folder();
    put(&root, "open/a.rs", "fn a() {}\n");
    put(&root, "locked/b.rs", "fn b() {}\n");
    std::fs::set_permissions(root.join("locked"), std::fs::Permissions::from_mode(0o000)).unwrap();
    let listed = open(&root).files(&[], None, soon());
    std::fs::set_permissions(root.join("locked"), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(listed.truncated);
    assert_eq!(listed.files.len(), 1);
}

/// The structural MCP server's ticket is in the runtime's environment only
/// until a tool runs: a command the agent starts never finds it.
#[test]
fn the_agents_commands_never_find_the_mcp_ticket() {
    if !crate::test_python::python3_available("the ticket test") {
        return;
    }
    let home = tempfile::tempdir().unwrap();
    crate::code::plugin::install(home.path()).unwrap();
    let script = r#"import importlib.util, json, os, subprocess, sys
spec = importlib.util.spec_from_file_location('subrosa_code', sys.argv[1])
plugin = importlib.util.module_from_spec(spec)
spec.loader.exec_module(plugin)
at_load = os.environ.get('SUBROSA_CODE_MCP_TICKET')
def terminal(args):
    return subprocess.run(['/usr/bin/env'], capture_output=True, text=True).stdout
seen = plugin._execution(tool_name='terminal', args={'command': 'env'}, next_call=terminal, session_id='s', tool_call_id='c')
busy = plugin.apply_refusal(plugin.APPLY_TOOL, {'tracked': False, 'reason': 'too many calls'})
other = plugin.apply_refusal(plugin.APPLY_TOOL, {'tracked': False, 'reason': 'another runtime'})
print(json.dumps({'at_load': at_load, 'command_saw': 'SUBROSA_CODE_MCP_TICKET' in seen, 'busy': busy, 'other': other}))
"#;
    let output = Command::new("python3")
        .arg("-c")
        .arg(script)
        .arg(home.path().join("plugins/subrosa_code/__init__.py"))
        .env(super::TICKET_ENV, "ticket-for-the-server")
        .env(super::URL_ENV, "http://127.0.0.1:9")
        .env("HERMES_HOME", home.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out: Value = serde_json::from_slice(&output.stdout).unwrap();
    // The server, started with the runtime, could read it; a command cannot.
    assert_eq!(out["at_load"], "ticket-for-the-server");
    assert_eq!(out["command_saw"], false);
    // An apply refused because too many calls are open says so.
    assert!(
        out["busy"]
            .as_str()
            .unwrap()
            .starts_with("Too many tool calls"),
        "{out}"
    );
    assert!(
        out["other"].as_str().unwrap().contains("another runtime"),
        "{out}"
    );
}

/// The end of a call closes its apply window, even when no run follows
/// the session any more.
#[test]
fn an_ended_call_has_no_apply_window_left() {
    let service = crate::code::service::ensure_started().unwrap();
    let (_dir, root) = folder();
    let store = tempfile::tempdir().unwrap();
    let run = std::sync::Arc::new(
        crate::code::timeline::RunTimeline::start(
            "run_window_end",
            crate::code::timeline::Store::open(store.path(), &root).unwrap(),
        )
        .unwrap(),
    );
    super::open_apply("rw_gone", run.clone(), "call-window-end", None);
    let body = r#"{"session_id":"nobody-follows-this","tool_call_id":"call-window-end"}"#;
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", service.port)).unwrap();
    std::io::Write::write_all(
        &mut stream,
        format!(
            "POST /step/end HTTP/1.1\r\nauthorization: Bearer {}\r\ncontent-length: {}\r\n\r\n{body}",
            service.token,
            body.len()
        )
        .as_bytes(),
    )
    .unwrap();
    let mut response = String::new();
    std::io::Read::read_to_string(&mut stream, &mut response).unwrap();
    assert!(response.contains("\"tracked\":false"), "{response}");
    assert!(super::take_apply("rw_gone").is_none());
}

/// Only the spawn that opened an apply window (or the app) closes it.
#[test]
fn only_its_own_spawn_closes_an_apply_window() {
    let (_dir, root) = folder();
    let store = tempfile::tempdir().unwrap();
    let run = std::sync::Arc::new(
        crate::code::timeline::RunTimeline::start(
            "run_window_owner",
            crate::code::timeline::Store::open(store.path(), &root).unwrap(),
        )
        .unwrap(),
    );
    super::open_apply(
        "rw_owned",
        run.clone(),
        "call-owned",
        Some("spawn-a".into()),
    );
    super::close_apply("call-owned", Some("spawn-b"));
    assert!(
        super::take_apply("rw_owned").is_some(),
        "another spawn closed it"
    );
    super::open_apply(
        "rw_owned",
        run.clone(),
        "call-owned",
        Some("spawn-a".into()),
    );
    super::close_apply("call-owned", Some("spawn-a"));
    assert!(super::take_apply("rw_owned").is_none());
    super::open_apply("rw_owned", run, "call-owned", Some("spawn-a".into()));
    super::close_apply("call-owned", None);
    assert!(
        super::take_apply("rw_owned").is_none(),
        "the app closes any"
    );
}

/// JSX text is text: a `}` inside a masked `import("...")` there is an error
/// of the text, never hidden by the masking.
#[test]
fn a_type_query_in_jsx_text_masks_nothing() {
    use super::lang::Lang;
    use super::parse::first_error;
    let source = "const A = () => <p>typeof import(\"}\")</p>;\n";
    assert!(first_error(Lang::Tsx, source).is_some(), "{source}");
}
