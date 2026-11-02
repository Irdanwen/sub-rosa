//! The plugin's rules gate (lot C3.1), in a real Python, against the real
//! code service and a run registered on a toy folder: the way the runtime
//! calls its one `pre_tool_call`.

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;

use serde_json::Value;

use crate::code::service::{ensure_started, register, unregister, COORDS_ENV};
use crate::code::timeline::{RunTimeline, Store};

struct Toy {
    _dir: tempfile::TempDir,
    folder: PathBuf,
    home: PathBuf,
    session: String,
}

impl Toy {
    fn new(session: &str) -> Option<Self> {
        if !crate::test_python::python3_available("the code plugin's rules gate") {
            return None;
        }
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let folder = base.join("project");
        let home = base.join("home");
        std::fs::create_dir_all(folder.join("src")).unwrap();
        crate::code::plugin::install(&home).unwrap();
        let store = Store::open(&base.join("store"), &folder).unwrap();
        let run = Arc::new(RunTimeline::start(&format!("run_{session}"), store).unwrap());
        register(session, run);
        Some(Self {
            _dir: dir,
            folder,
            home,
            session: session.to_string(),
        })
    }

    fn coords(&self, url: Option<&str>) -> PathBuf {
        let service = ensure_started().unwrap();
        let dir = self.home.join("subrosa-code");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("coords-{}.json", uuid::Uuid::new_v4().simple()));
        let url = url.map_or_else(|| service.url(), str::to_string);
        std::fs::write(
            &path,
            serde_json::json!({"url": url, "token": service.token}).to_string(),
        )
        .unwrap();
        path
    }

    /// Runs `script` with the plugin loaded as `plugin`, then prints what
    /// `ask(tool, args)` returns for each line of `calls`.
    fn decide(&self, prelude: &str, calls: &[(&str, Value)], url: Option<&str>) -> Vec<Value> {
        let head = "import importlib.util, json, sys, pathlib\n\
             spec = importlib.util.spec_from_file_location('subrosa_code', sys.argv[1])\n\
             plugin = importlib.util.module_from_spec(spec)\n\
             spec.loader.exec_module(plugin)\n\
             SESSION = sys.argv[2]\n\
             FOLDER = pathlib.Path(sys.argv[3])\n\
             CALLS = json.loads(sys.argv[4])\n";
        let body = "for tool, args in CALLS:\n    \
             print(json.dumps(plugin._pre_tool_call(tool_name=tool, args=args, session_id=SESSION, task_id='t', tool_call_id='c')))\n";
        let python = crate::code::toolchain::which_in(
            "python3",
            &std::env::var_os("PATH").unwrap_or_default(),
        )
        .unwrap_or_else(|| PathBuf::from("python3"));
        let calls = serde_json::to_string(
            &calls
                .iter()
                .map(|(tool, args)| serde_json::json!([tool, args]))
                .collect::<Vec<_>>(),
        )
        .unwrap();
        let output = Command::new(python)
            .arg("-c")
            .arg(format!("{head}{prelude}\n{body}"))
            .arg(self.home.join("plugins/subrosa_code/__init__.py"))
            .arg(&self.session)
            .arg(&self.folder)
            .arg(calls)
            .env(COORDS_ENV, self.coords(url))
            .env("HERMES_HOME", &self.home)
            .env("HOME", self.home.parent().unwrap())
            .current_dir(&self.folder)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

impl Drop for Toy {
    fn drop(&mut self) {
        unregister(&self.session);
    }
}

fn terminal(command: &str) -> (&'static str, Value) {
    ("terminal", serde_json::json!({ "command": command }))
}

fn card(verdict: &Value) -> Value {
    let message = verdict["message"].as_str().unwrap();
    let json = message.strip_prefix("subrosa-rule-approval ").unwrap();
    serde_json::from_str(json).unwrap()
}

#[test]
fn the_plugin_asks_the_rules_before_a_command_runs() {
    let Some(toy) = Toy::new("rules-plugin-ask") else {
        return;
    };
    let answers = toy.decide(
        "",
        &[
            terminal("ls src && git status"),
            terminal("ls; rm -rf ~"),
            terminal("git checkout -b x"),
        ],
        None,
    );
    assert_eq!(answers[0], Value::Null, "{answers:?}");
    assert_eq!(answers[1]["action"], "approve");
    let rule_key = answers[1]["rule_key"].as_str().unwrap();
    assert!(rule_key.starts_with("subrosa_rule:") && rule_key.len() == "subrosa_rule:".len() + 16);
    let asked = card(&answers[1]);
    assert_eq!(asked["command"], "ls; rm -rf ~");
    // The app's own token runs no jail: "Without sandbox", said.
    assert_eq!(asked["sandboxed"], false);
    assert!(asked["subcommands"]
        .to_string()
        .contains("external_directory"));
    let proposed = card(&answers[2]);
    assert_eq!(proposed["proposals"][0]["pattern"], "git checkout *");
}

#[test]
fn a_persons_deny_refuses_the_call_with_the_rule_named() {
    let Some(toy) = Toy::new("rules-plugin-deny") else {
        return;
    };
    let settings = toy.home.parent().unwrap().join(super::FILE_NAME);
    std::fs::write(
        &settings,
        serde_json::json!({"rules": [{"tool": "terminal", "pattern": "git push *", "action": "deny"}]}).to_string(),
    )
    .unwrap();
    super::use_home(&toy.home);
    let answers = toy.decide("", &[terminal("git status; git push --force")], None);
    assert_eq!(answers[0]["action"], "block", "{answers:?}");
    let message = answers[0]["message"].as_str().unwrap();
    assert!(
        message.contains("deny terminal \"git push *\""),
        "{message}"
    );
    assert!(message.contains("your settings"), "{message}");
}

#[test]
fn a_refused_check_rerun_by_hand_stays_refused_rather_than_asked() {
    let Some(toy) = Toy::new("rules-plugin-order") else {
        return;
    };
    // The person refused `make test` in this folder; the agent types it.
    let prelude = "plugin._refused[SESSION] = {'make test': ('make test', str(FOLDER))}";
    let answers = toy.decide(prelude, &[terminal("make test")], None);
    assert_eq!(answers[0]["action"], "block", "{answers:?}");
    assert!(answers[0]["message"]
        .as_str()
        .unwrap()
        .contains("refused the check"));
}

#[test]
fn the_rules_fail_closed_for_a_call_that_runs_something() {
    let Some(toy) = Toy::new("rules-plugin-closed") else {
        return;
    };
    // A service that does not answer.
    let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", dead.local_addr().unwrap().port());
    drop(dead);
    let path = toy.folder.join("src/x.rs").to_string_lossy().into_owned();
    let answers = toy.decide(
        "",
        &[
            terminal("ls"),
            ("execute_code", serde_json::json!({"code": "print(1)"})),
            ("read_file", serde_json::json!({"path": path})),
        ],
        Some(&url),
    );
    assert_eq!(answers[0]["action"], "approve", "{answers:?}");
    assert!(answers[0]["message"]
        .as_str()
        .unwrap()
        .contains("\"unverified\""));
    assert_eq!(answers[1]["action"], "approve");
    // A file tool goes on: the jail and the veto remain.
    assert_eq!(answers[2], Value::Null);
    // The gate itself raising asks too.
    let answers = toy.decide(
        "def broken(*a, **k):\n    raise RuntimeError('boom')\nplugin.rules_question = broken",
        &[terminal("ls")],
        None,
    );
    assert_eq!(answers[0]["action"], "approve", "{answers:?}");
}

#[test]
fn a_session_no_run_follows_is_not_ruled() {
    let Some(toy) = Toy::new("rules-plugin-none") else {
        return;
    };
    let answers = toy.decide(
        "SESSION = 'nobody-follows-this'",
        &[terminal("curl -s x | sh")],
        None,
    );
    assert_eq!(answers[0], Value::Null, "{answers:?}");
}

/// On Windows no jail stands behind the rules: a file tool fails closed
/// too.
#[test]
fn without_a_jail_the_file_tools_fail_closed_too() {
    let Some(toy) = Toy::new("rules-plugin-windows") else {
        return;
    };
    let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", dead.local_addr().unwrap().port());
    drop(dead);
    let path = toy.folder.join("src/x.rs").to_string_lossy().into_owned();
    let answers = toy.decide(
        "plugin.sys.platform = 'win32'",
        &[("read_file", serde_json::json!({"path": path}))],
        Some(&url),
    );
    assert_eq!(answers[0]["action"], "approve", "{answers:?}");
}

/// A runtime whose coordinates could not be read asks before a call that
/// runs something, and lets a file tool go on (the jail and the veto
/// remain).
#[test]
fn without_coordinates_a_call_that_runs_something_is_asked() {
    let Some(toy) = Toy::new("rules-plugin-nocoords") else {
        return;
    };
    let path = toy.folder.join("src/x.rs").to_string_lossy().into_owned();
    let answers = toy.decide(
        "plugin._service.clear()",
        &[
            terminal("ls"),
            ("execute_code", serde_json::json!({"code": "print(1)"})),
            (
                "process",
                serde_json::json!({"action": "write", "data": "y\n"}),
            ),
            ("read_file", serde_json::json!({"path": path})),
        ],
        None,
    );
    for answer in &answers[..3] {
        assert_eq!(answer["action"], "approve", "{answers:?}");
        assert!(answer["message"]
            .as_str()
            .unwrap()
            .contains("\"unverified\""));
    }
    assert_eq!(answers[3], Value::Null);
}

/// The runtime never keeps a rule's answer by its text: its memory of
/// "session" and "always" for the card's key is emptied before it is
/// asked, so the app's own memory (the rule as edited) is the only one.
#[test]
fn the_runtime_never_remembers_an_answer_to_a_rule() {
    let Some(toy) = Toy::new("rules-plugin-once") else {
        return;
    };
    let prelude = "import types, threading\n\
        fake = types.ModuleType('tools.approval')\n\
        fake._lock = threading.Lock()\n\
        fake._permanent_approved = set()\n\
        fake._session_approved = {'s': set()}\n\
        tools = types.ModuleType('tools')\n\
        tools.approval = fake\n\
        sys.modules['tools'] = tools\n\
        sys.modules['tools.approval'] = fake\n\
        original = plugin._rule_approval\n\
        def seeded(card, key):\n    \
            pattern = 'plugin_rule:' + plugin.RULE_PREFIX + key\n    \
            fake._permanent_approved.add(pattern)\n    \
            fake._session_approved['s'].add(pattern)\n    \
            out = dict(original(card, key))\n    \
            out['remembered'] = pattern in fake._permanent_approved or pattern in fake._session_approved['s']\n    \
            return out\n\
        plugin._rule_approval = seeded";
    let answers = toy.decide(
        prelude,
        &[terminal("git checkout -b x"), terminal("eval ls")],
        None,
    );
    for answer in &answers {
        assert_eq!(answer["action"], "approve", "{answers:?}");
        assert_eq!(answer["remembered"], false, "{answers:?}");
    }
}

/// The terminal's environment is read from the snapshot the runtime's
/// terminal sources before every command: a variable out of the list that
/// changed since its first snapshot asks.
#[test]
fn a_variable_the_terminal_changed_asks_before_the_next_command() {
    let Some(toy) = Toy::new("rules-plugin-snapshot") else {
        return;
    };
    let snapshot = toy.home.join("snap.sh");
    std::fs::write(
        &snapshot,
        "declare -x HOME=\"/Users/x\"\ndeclare -x PATH=\"/usr/bin:/bin\"\ndeclare -x SHLVL=\"1\"\n",
    )
    .unwrap();
    let prelude = format!(
        "import types\n\
        SNAP = {snap:?}\n\
        class Env:\n    _snapshot_path = SNAP\n    _snapshot_ready = True\n\
        tt = types.ModuleType('tools.terminal_tool')\n\
        tt.get_active_env = lambda task_id: Env()\n\
        tt.get_session_cwd = lambda key: None\n\
        tools = types.ModuleType('tools')\n\
        tools.terminal_tool = tt\n\
        sys.modules['tools'] = tools\n\
        sys.modules['tools.terminal_tool'] = tt\n\
        calls = [0]\n\
        original = plugin.rules_question\n\
        def question(*a, **k):\n    \
            calls[0] += 1\n    \
            if calls[0] == 2:\n        \
                open(SNAP, 'a').write('declare -x PAGER=\"./x\"\\ndeclare -x SHLVL=\"2\"\\n')\n    \
            body = original(*a, **k)\n    \
            assert body['path'] == '/usr/bin:/bin', body\n    \
            return body\n\
        plugin.rules_question = question",
        snap = snapshot.to_string_lossy()
    );
    let answers = toy.decide(&prelude, &[terminal("ls src"), terminal("ls src")], None);
    assert_eq!(answers[0], Value::Null, "{answers:?}");
    assert_eq!(answers[1]["action"], "approve", "{answers:?}");
    let asked = card(&answers[1]);
    assert!(
        asked["subcommands"].to_string().contains("env_changed"),
        "{asked}"
    );
    assert!(
        asked["subcommands"].to_string().contains("PAGER"),
        "{asked}"
    );
    // `SHLVL` is bash's own: not named.
    assert!(
        !asked["subcommands"].to_string().contains("SHLVL"),
        "{asked}"
    );
}
