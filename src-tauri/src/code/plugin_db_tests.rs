//! The runtime's plugins (`subrosa_guard.py`, `subrosa_code.py`) open its
//! `state.db` read-only by a URI made with `Path.as_uri`, never by the path
//! pasted into one (lot X1, second pass, B5): pasted, a home whose path
//! held `#`, `?` or `%XX` opened another file (the lineage of a session read
//! from a decoy, or from an empty database made beside it), and a child of
//! a temporary chat was not seen as temporary. A real Python reads a real
//! database under each trap path, a decoy waiting where the misread lands.

use std::path::{Path, PathBuf};
use std::process::Command;

const SCRIPT: &str = r#"
import importlib.util, json, sqlite3, sys
from pathlib import Path

def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module

guard = load("subrosa_guard", sys.argv[1])
code = load("subrosa_code", sys.argv[2])
home = Path(sys.argv[3])
print("RESULT " + json.dumps({
    "guard_parent": guard._parent(home, "child"),
    "code_parent": code._parent(home, "child"),
    "children": code._children("parent"),
    "facts": code._child_facts("child"),
}))
"#;

/// A `state.db` at `path` whose session `child` descends from `parent`
/// (or from `decoy`, for a decoy), its first message `goal`.
fn state_db(path: &Path, parent: &str, goal: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let python = python().unwrap();
    let status = Command::new(python)
        .args(["-I", "-B", "-c"])
        .arg(
            "import sqlite3, sys\n\
             db = sqlite3.connect(sys.argv[1])\n\
             db.execute('CREATE TABLE sessions (id TEXT, parent_session_id TEXT, source TEXT)')\n\
             db.execute('CREATE TABLE messages (id INTEGER PRIMARY KEY, session_id TEXT, role TEXT, content TEXT)')\n\
             db.execute('INSERT INTO sessions VALUES (?, ?, ?)', ('child', sys.argv[2], 'subagent'))\n\
             db.execute('INSERT INTO sessions VALUES (?, NULL, ?)', (sys.argv[2], 'cli'))\n\
             db.execute('INSERT INTO messages (session_id, role, content) VALUES (?, ?, ?)', ('child', 'user', sys.argv[3]))\n\
             db.commit(); db.close()\n",
        )
        .arg(path)
        .arg(parent)
        .arg(goal)
        .stdin(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(
        status.success(),
        "the test's state.db at {}",
        path.display()
    );
}

/// The Python the plugins run on here: `SUBROSA_WIN_PYTHON` on Windows
/// (the PC's lane names it), `python3` elsewhere; `None` (skipped, failed
/// under CI) when there is none.
fn python() -> Option<PathBuf> {
    if cfg!(windows) {
        if let Some(python) = std::env::var_os("SUBROSA_WIN_PYTHON") {
            return Some(PathBuf::from(python));
        }
    }
    crate::test_python::python3_available("the plugins' read of state.db")
        .then(|| PathBuf::from("python3"))
}

/// The plugins' answers for the home `home`, a real Python over the real
/// plugins, the homes temporary.
fn answers(home: &Path, person: &Path) -> serde_json::Value {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut command = Command::new(python().unwrap());
    command
        .args(["-I", "-B", "-c", SCRIPT])
        .arg(manifest.join("src/hermes/subrosa_guard.py"))
        .arg(manifest.join("src/hermes/subrosa_code.py"))
        .arg(home)
        .env("HERMES_HOME", home)
        .env("HOME", person)
        .env("USERPROFILE", person)
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .env_remove(crate::code::service::COORDS_ENV)
        .current_dir(person)
        .stdin(std::process::Stdio::null());
    let output = command.output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let line = stdout
        .lines()
        .find_map(|line| line.strip_prefix("RESULT "))
        .unwrap_or_else(|| {
            panic!(
                "{}: {stdout}\n{}",
                home.display(),
                String::from_utf8_lossy(&output.stderr)
            )
        });
    serde_json::from_str(line).unwrap()
}

#[test]
fn the_plugins_read_the_state_db_of_a_home_a_url_would_misread() {
    if python().is_none() {
        return;
    }
    let base = tempfile::Builder::new()
        .prefix("subrosa-x1-uri-")
        .tempdir()
        .unwrap();
    let base = std::fs::canonicalize(base.path()).unwrap();
    let person = base.join("person");
    std::fs::create_dir_all(&person).unwrap();
    // Each trap home, and the decoy a pasted path opens instead: `%41` is
    // read `A`; `#` ends the path at the fragment; `?` at the query (Unix:
    // Windows refuses it in a name).
    let mut traps = vec![
        ("home%41x", base.join("homeAx").join("state.db")),
        ("ho#me", base.join("ho")),
    ];
    if cfg!(unix) {
        traps.push(("ho?me", base.join("ho")));
    }
    for (name, decoy) in traps {
        let home = base.join(name);
        state_db(&home.join("state.db"), "parent", "the goal");
        let _ = std::fs::remove_file(&decoy);
        state_db(&decoy, "decoy", "the decoy's goal");
        let got = answers(&home, &person);
        let want = serde_json::json!({
            "guard_parent": "parent",
            "code_parent": "parent",
            "children": ["child"],
            "facts": ["child", "the goal"],
        });
        assert_eq!(
            got,
            want,
            "the plugins read another file for {}",
            home.display()
        );
    }
}

/// Runs `script` over both plugins, a real Python, `args` after them; the
/// parsed `RESULT` line.
fn run_plugins(
    script: &str,
    args: &[&std::ffi::OsStr],
    env: &[(&str, &Path)],
    cwd: &Path,
) -> serde_json::Value {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut command = Command::new(python().unwrap());
    command
        .args(["-I", "-B", "-c", script])
        .arg(manifest.join("src/hermes/subrosa_guard.py"))
        .arg(manifest.join("src/hermes/subrosa_code.py"))
        .args(args)
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .env_remove(crate::code::service::COORDS_ENV)
        .current_dir(cwd)
        .stdin(std::process::Stdio::null());
    for (key, value) in env {
        command.env(key, value);
    }
    let output = command.output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let line = stdout
        .lines()
        .find_map(|line| line.strip_prefix("RESULT "))
        .unwrap_or_else(|| panic!("{stdout}\n{}", String::from_utf8_lossy(&output.stderr)));
    serde_json::from_str(line).unwrap()
}

/// The plugins' URI of a Windows path, on every system (lot X1, third pass,
/// B-J): a drive, its verbatim form, a share (`\\server\share`) and its
/// verbatim form (`\\?\UNC\`) each get the URI SQLite opens as that path,
/// both plugins alike; a form no URI names safely is refused, never read
/// as another file or as nothing.
#[test]
fn the_plugins_build_a_windows_uri_for_every_form_of_path() {
    const SCRIPT: &str = r#"
import importlib.util, json, sys
def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module
plugins = [load("subrosa_guard", sys.argv[1]), load("subrosa_code", sys.argv[2])]
cases = json.loads(sys.argv[3])
out = []
for plugin in plugins:
    got = {}
    for path in cases:
        try:
            got[path] = plugin.windows_uri(path)
        except plugin.UnreadablePath:
            got[path] = "refused"
    out.append(got)
print("RESULT " + json.dumps(out))
"#;
    if python().is_none() {
        return;
    }
    let want = serde_json::json!({
        r"C:\Users\a b\state.db": "file:///C:/Users/a%20b/state.db",
        r"\\?\C:\h\é#?%41\state.db": "file:///C:/h/%C3%A9%23%3F%2541/state.db",
        r"\\?\UNC\fileserver\share\Users\a\state.db": "file:////fileserver/share/Users/a/state.db",
        r"\\fileserver\share\Users\a b\state.db": "file:////fileserver/share/Users/a%20b/state.db",
        r"\\fileserver\share#1\x?\state.db": "file:////fileserver/share%231/x%3F/state.db",
        r"\\.\C:\h\state.db": "refused",
        r"\\?\Volume{0f1e2d3c}\h\state.db": "refused",
        r"\\\share\h\state.db": "refused",
        r"\\fileserver": "refused",
        r"h\state.db": "refused",
    });
    let cases: Vec<&String> = want.as_object().unwrap().keys().collect();
    let cases = serde_json::to_string(&cases).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let got = run_plugins(SCRIPT, &[std::ffi::OsStr::new(&cases)], &[], dir.path());
    assert_eq!(got, serde_json::json!([want.clone(), want]));
}

/// On Windows, SQLite reads a share's URI as that share (B-J), measured
/// with no network: a share of this machine that does not exist
/// (`\\127.0.0.1\…`) is "unable to open", never an "invalid uri authority",
/// never a decoy where a misread would land (under the working folder).
#[cfg(windows)]
#[test]
fn sqlite_reads_a_plugins_share_uri_as_that_share() {
    const SCRIPT: &str = r#"
import importlib.util, json, sqlite3, sys
from pathlib import Path
spec = importlib.util.spec_from_file_location("subrosa_guard", sys.argv[1])
guard = importlib.util.module_from_spec(spec)
spec.loader.exec_module(guard)
out = {"sqlite": sqlite3.sqlite_version}
for path in sys.argv[3:]:
    uri = guard._read_only_uri(Path(path))
    try:
        db = sqlite3.connect(uri, uri=True, timeout=2)
        try:
            out[path] = ["opened", db.execute("SELECT parent_session_id FROM sessions WHERE id = 'child'").fetchone()]
        finally:
            db.close()
    except sqlite3.Error as error:
        out[path] = ["error", str(error), uri]
print("RESULT " + json.dumps(out))
"#;
    if python().is_none() {
        return;
    }
    let base = tempfile::Builder::new()
        .prefix("subrosa-x1-unc-")
        .tempdir()
        .unwrap();
    let share = "subrosa-x1-no-such-share";
    // Where a misread of the share's path would land, from here.
    for decoy in [
        base.path().join(share).join("x").join("state.db"),
        base.path()
            .join("127.0.0.1")
            .join(share)
            .join("x")
            .join("state.db"),
    ] {
        state_db(&decoy, "decoy", "the decoy's goal");
    }
    let plain = format!(r"\\127.0.0.1\{share}\x\state.db");
    let verbatim = format!(r"\\?\UNC\127.0.0.1\{share}\x\state.db");
    let got = run_plugins(
        SCRIPT,
        &[
            std::ffi::OsStr::new(&plain),
            std::ffi::OsStr::new(&verbatim),
        ],
        &[],
        base.path(),
    );
    eprintln!("X1P3 unc {got}");
    for path in [&plain, &verbatim] {
        let answer = &got[path.as_str()];
        assert_eq!(answer[0], "error", "{path} opened a file: {answer}");
        let message = answer[1].as_str().unwrap();
        assert!(
            message.contains("unable to open"),
            "{path}: SQLite did not read the share ({message}, {})",
            answer[2]
        );
    }
}

/// On Windows, a home under a form no URI names safely (a device path,
/// `\\.\C:\…`) fails closed (B-J): the guard refuses a temporary chat's
/// child its write rather than read "no parent", and the code plugin's
/// lineage raises rather than read nothing.
#[cfg(windows)]
#[test]
fn a_home_no_uri_names_fails_closed() {
    const SCRIPT: &str = r#"
import importlib.util, json, sys
from pathlib import Path
def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module
guard = load("subrosa_guard", sys.argv[1])
code = load("subrosa_code", sys.argv[2])
home = Path(sys.argv[3])
out = {"db_seen": (home / "state.db").exists(), "write": guard._pre_tool_call(tool_name="memory", session_id="child")}
try:
    out["lineage"] = code.lineage("child", home)
except code.UnreadablePath as error:
    out["lineage"] = "refused: " + str(error)
print("RESULT " + json.dumps(out))
"#;
    if python().is_none() {
        return;
    }
    let base = tempfile::Builder::new()
        .prefix("subrosa-x1-device-")
        .tempdir()
        .unwrap();
    let real = base.path().join("home");
    state_db(&real.join("state.db"), "parent", "the goal");
    std::fs::write(
        real.join("subrosa-guard.json"),
        r#"{"temporarySessions": ["parent"]}"#,
    )
    .unwrap();
    let text = real.to_string_lossy().into_owned();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    let device = PathBuf::from(format!(r"\\.\{text}"));
    let got = run_plugins(
        SCRIPT,
        &[device.as_os_str()],
        &[("HERMES_HOME", device.as_path())],
        base.path(),
    );
    eprintln!("X1P3 device {got}");
    assert_eq!(
        got["db_seen"], true,
        "the device path names the home: {got}"
    );
    assert_eq!(
        got["write"]["action"], "block",
        "a temporary chat's child wrote under a home no URI names: {got}"
    );
    assert!(
        got["lineage"]
            .as_str()
            .is_some_and(|text| text.starts_with("refused: ")),
        "the lineage read nothing instead of refusing: {got}"
    );
}
