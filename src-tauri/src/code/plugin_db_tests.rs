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
