//! The plugin's rules gate (lot C3.1), in a real Python, against the real
//! code service and a run registered on a toy folder: the way the runtime
//! calls its one `pre_tool_call`.

use std::path::{Path, PathBuf};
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
             plugin._top_sessions.add(SESSION)\n\
             FOLDER = pathlib.Path(sys.argv[3])\n\
             CALLS = json.loads(sys.argv[4])\n\
             import types as _types\n\
             _tt = _types.ModuleType('tools.terminal_tool')\n\
             _tt.get_active_env = lambda task_id: None\n\
             _tt.get_session_cwd = lambda key: None\n\
             sys.modules.setdefault('tools', _types.ModuleType('tools'))\n\
             sys.modules['tools.terminal_tool'] = _tt\n";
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
    // The jail's kernel known to hold this session's secrets (an earlier
    // answer said so): a command is asked, as before lot C3.5's third pass.
    // A session the service said has no run: silence is handled by the
    // rules' own fail-closed (audit P2, M-1). One it never answered for is
    // refused outright (`plan_mode_fails_closed_in_the_plugin`).
    let answers = toy.decide(
        "plugin._kernel_sessions[SESSION] = True\nplugin._followed[SESSION] = False",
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
    // Code can read any secret: refused, never asked without the model's
    // condition (lot C3.5).
    assert_eq!(answers[1]["action"], "block");
    // A file tool goes on: the jail and the veto remain.
    assert_eq!(answers[2], Value::Null);
    // The gate itself raising asks too.
    let answers = toy.decide(
        "plugin._kernel_sessions[SESSION] = True\nplugin._followed[SESSION] = False\ndef broken(*a, **k):\n    raise RuntimeError('boom')\nplugin.rules_question = broken",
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
        // A chat no run follows, which began a turn of its own.
        "SESSION = 'nobody-follows-this'\nplugin._top_sessions.add(SESSION)",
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
        "plugin._followed[SESSION] = False\nplugin.sys.platform = 'win32'",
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
        "plugin._service.clear()\nplugin._kernel_sessions[SESSION] = True",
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
    assert_eq!(answers[0]["action"], "approve", "{answers:?}");
    assert!(answers[0]["message"]
        .as_str()
        .unwrap()
        .contains("\"unverified\""));
    // Code and what is typed into a process can read any secret: refused
    // (lot C3.5).
    for answer in &answers[1..3] {
        assert_eq!(answer["action"], "block", "{answers:?}");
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

/// A fake runtime terminal (`tools.environments.base.BaseEnvironment`,
/// `tools.terminal_tool.get_active_env`) whose `init_session` writes the
/// snapshot, as the runtime's does; `TERMINALS` maps a task to its
/// terminal.
const FAKE_TERMINAL: &str = "import types\n\
    class BaseEnvironment:\n    \
        def __init__(self, path, body):\n        \
            self._snapshot_path = path\n        \
            self._snapshot_ready = False\n        \
            self.body = body\n    \
        def init_session(self):\n        \
            open(self._snapshot_path, 'w').write(self.body)\n        \
            self._snapshot_ready = True\n\
    base = types.ModuleType('tools.environments.base')\n\
    base.BaseEnvironment = BaseEnvironment\n\
    envs = types.ModuleType('tools.environments')\n\
    envs.base = base\n\
    TERMINALS = {}\n\
    tt = types.ModuleType('tools.terminal_tool')\n\
    tt.get_active_env = lambda task_id: TERMINALS.get(task_id)\n\
    tt.get_session_cwd = lambda key: None\n\
    tools = types.ModuleType('tools')\n\
    tools.terminal_tool = tt\n\
    tools.environments = envs\n\
    sys.modules.update({'tools': tools, 'tools.terminal_tool': tt, 'tools.environments': envs, 'tools.environments.base': base})\n\
    assert plugin.watch_terminals()\n";

/// The terminal's environment is compared with its snapshot at creation
/// (`init_session`): a variable out of the list that changed since asks,
/// whatever attributes bash shows it with.
#[test]
fn a_variable_the_terminal_changed_asks_before_the_next_command() {
    let Some(toy) = Toy::new("rules-plugin-snapshot") else {
        return;
    };
    let snapshot = toy.home.join("snap.sh");
    let prelude = format!(
        "{FAKE_TERMINAL}\
        SNAP = {snap:?}\n\
        env = BaseEnvironment(SNAP, 'declare -x HOME=\"/Users/x\"\\ndeclare -x PATH=\"/usr/bin:/bin\"\\ndeclare -x SHLVL=\"1\"\\n')\n\
        env.init_session()\n\
        TERMINALS['t'] = env\n\
        calls = [0]\n\
        original = plugin.rules_question\n\
        def question(*a, **k):\n    \
            calls[0] += 1\n    \
            if calls[0] == 2:\n        \
                open(SNAP, 'a').write('declare -rx PAGER=\"./x\"\\ndeclare -x SHLVL=\"2\"\\n')\n    \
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
    let reasons = asked["subcommands"].to_string();
    assert!(
        reasons.contains("env_changed") && reasons.contains("PAGER"),
        "{asked}"
    );
    // `SHLVL` is bash's own: not named.
    assert!(!reasons.contains("SHLVL"), "{asked}");
}

/// Every exported variable is read, whatever its attributes, and a value
/// across lines is followed to its closing quote.
#[test]
fn the_snapshot_reads_every_form_bash_writes() {
    let Some(toy) = Toy::new("rules-plugin-declare") else {
        return;
    };
    let prelude = "TEXT = 'declare -x A=\"1\"\\ndeclare -rx B=\"2\"\\ndeclare -ix C=\"3\"\\ndeclare -ax D=\\'([0]=\"1\")\\'\\ndeclare -- E=\"no\"\\ndeclare -x M=\"a\\ndeclare -x FAKE=\\\\\"1\\\\\"\"\\ndeclare -x N\\n'\n\
        names = sorted(plugin.exported(TEXT))\n\
        assert names == ['A', 'B', 'C', 'D', 'M', 'N'], names\n\
        CALLS = []";
    let answers = toy.decide(prelude, &[], None);
    assert!(answers.is_empty());
}

/// A terminal whose environment cannot be compared (its snapshot unread,
/// or no baseline from its creation) is unknown, and asked about; a task
/// with no terminal yet starts from the runtime's own environment.
#[test]
fn an_unreadable_terminal_environment_fails_closed() {
    let Some(toy) = Toy::new("rules-plugin-unknown") else {
        return;
    };
    let snapshot = toy.home.join("snap-unknown.sh");
    let prelude = format!(
        "{FAKE_TERMINAL}\
        env = BaseEnvironment({snap:?}, 'declare -x PATH=\"/usr/bin\"\\n')\n\
        env._snapshot_ready = True\n\
        open({snap:?}, 'w').write(env.body)\n\
        TERMINALS['t'] = env",
        snap = snapshot.to_string_lossy()
    );
    // The terminal exists, but no baseline was taken at its creation.
    let answers = toy.decide(&prelude, &[terminal("ls src")], None);
    assert_eq!(answers[0]["action"], "approve", "{answers:?}");
    assert!(card(&answers[0])["subcommands"]
        .to_string()
        .contains("env_unknown"));
    // No terminal yet for this task: nothing changed.
    let answers = toy.decide(FAKE_TERMINAL, &[terminal("ls src")], None);
    assert_eq!(answers[0], Value::Null, "{answers:?}");
}

/// Before the trust, a terminal that took no login snapshot (the terminal's
/// `bash` refused Hermes' prelude, ninth audit) is said: a line in the
/// runtime's log, and every command asks (`env_unknown`).
#[test]
fn a_terminal_without_its_snapshot_is_said_and_asks() {
    let Some(toy) = Toy::new("rules-plugin-no-snapshot") else {
        return;
    };
    let log = toy.home.join("no-snapshot.log");
    let prelude = format!(
        "{FAKE_TERMINAL}\
        import logging, os\n\
        os.environ['GIT_DIR'] = '/dev/null'\n\
        handler = logging.FileHandler({log:?})\n\
        plugin.logger.addHandler(handler)\n\
        plugin.logger.setLevel(logging.WARNING)\n\
        env = BaseEnvironment({snap:?}, '')\n\
        TERMINALS['t'] = env",
        log = log.to_string_lossy(),
        snap = toy.home.join("never.sh").to_string_lossy()
    );
    let answers = toy.decide(&prelude, &[terminal("ls src")], None);
    assert_eq!(answers[0]["action"], "approve", "{answers:?}");
    assert!(card(&answers[0])["subcommands"]
        .to_string()
        .contains("env_unknown"));
    let logged = std::fs::read_to_string(&log).unwrap_or_default();
    assert!(logged.contains("took no login snapshot"), "{logged}");
}

/// A baseline is never evicted while its terminal's snapshot exists.
#[test]
fn a_live_terminal_keeps_its_baseline() {
    let Some(toy) = Toy::new("rules-plugin-evict") else {
        return;
    };
    let dir = toy.home.join("snaps");
    std::fs::create_dir_all(&dir).unwrap();
    let prelude = format!(
        "{FAKE_TERMINAL}\
        import os\n\
        DIR = {dir:?}\n\
        first = BaseEnvironment(os.path.join(DIR, 'first.sh'), 'declare -x PATH=\"/bin\"\\n')\n\
        first.init_session()\n\
        for n in range(plugin.MAX_BASELINES + 50):\n    \
            BaseEnvironment(os.path.join(DIR, f'{{n}}.sh'), 'declare -x X=\"1\"\\n').init_session()\n\
        assert first._snapshot_path in plugin._env_baselines\n\
        CALLS = []",
        dir = dir.to_string_lossy()
    );
    let answers = toy.decide(&prelude, &[], None);
    assert!(answers.is_empty());
}

/// The fifth audit's E1, and the security review of the sixth pass: before
/// the trust (`GIT_DIR=/dev/null`, set only then) a `terminal(background=
/// true)` command runs through `$SHELL -lic`, not the snapshot. When that
/// shell is Sub Rosa's wrapper (which runs the PATH guard after the
/// start-up files) the command is judged as in the foreground; when it is
/// not, its PATH is unknown and it asks. The shell itself is never run to
/// find out (it would run the person's start-up files, and their hooks, in
/// the folder before the trust): a shell that leaves a mark when run
/// leaves none.
#[test]
#[cfg(unix)]
fn a_background_command_runs_the_guard_or_asks_and_no_shell_is_probed() {
    let Some(toy) = Toy::new("rules-plugin-background") else {
        return;
    };
    let mark = toy.home.join("shell-ran");
    let plain = toy.home.join("plain-shell");
    let wrappers = toy.home.join("plugins/subrosa_code/shims");
    let wrapper = wrappers.join("zsh");
    std::fs::create_dir_all(&wrappers).unwrap();
    for script in [&plain, &wrapper] {
        std::fs::write(script, format!("#!/bin/sh\ntouch '{}'\n", mark.display())).unwrap();
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let background = |command: &str| {
        (
            "terminal",
            serde_json::json!({ "command": command, "background": true }),
        )
    };
    let untrusted = |shell: &std::path::Path| {
        format!(
            "import os\nos.environ['GIT_DIR'] = '/dev/null'\nos.environ['SHELL'] = {:?}",
            shell.to_string_lossy()
        )
    };
    let unguarded = toy.decide(
        &untrusted(&plain),
        &[background("node --version"), terminal("node --version")],
        None,
    );
    assert_eq!(unguarded[0]["action"], "approve", "{unguarded:?}");
    assert!(
        unguarded[0].to_string().contains("env_unknown"),
        "{unguarded:?}"
    );
    assert_eq!(unguarded[1], Value::Null, "{unguarded:?}");
    let guarded = toy.decide(&untrusted(&wrapper), &[background("node --version")], None);
    assert_eq!(guarded[0], Value::Null, "{guarded:?}");
    // Trusted (no `GIT_DIR`): the person's shell, judged as the foreground.
    let trusted = toy.decide(
        &format!(
            "import os\nos.environ['SHELL'] = {:?}",
            plain.to_string_lossy()
        ),
        &[background("node --version")],
        None,
    );
    assert_eq!(trusted[0], Value::Null, "{trusted:?}");
    assert!(!mark.exists(), "the plugin ran a shell to read its PATH");
}

/// Lot C3.5: the plugin tells the rules the model of the session's last
/// completion; a secret file read for a model no catalog confirms in a TEE
/// is refused, with the model named, and a template is let through.
#[test]
fn a_secret_read_is_refused_for_a_model_not_confirmed_in_a_tee() {
    let Some(toy) = Toy::new("rules-plugin-secret") else {
        return;
    };
    std::fs::write(toy.folder.join(".env"), "API_KEY=x\n").unwrap();
    std::fs::write(toy.folder.join(".env.example"), "API_KEY=\n").unwrap();
    let answers = toy.decide(
        "plugin._note_model(session_id=SESSION, model='claude-opus-5-5@reasoning-effort=high')\n\
         assert plugin.session_model(SESSION) == 'claude-opus-5-5@reasoning-effort=high'\n\
         assert plugin.rules_question('terminal', {'command': 'ls'}, SESSION, 't')['model'].startswith('claude')\n\
         assert plugin.rules_question('search_files', {'path': '.', 'target': 'files'}, SESSION, 't')['target'] == 'files'",
        &[
            terminal("cat .env"),
            terminal("cat .env.example"),
            ("read_file", serde_json::json!({ "path": ".env" })),
        ],
        None,
    );
    assert_eq!(answers[0]["action"], "block", "{answers:?}");
    let message = answers[0]["message"].as_str().unwrap();
    assert!(
        message.contains("`.env`") && message.contains("claude-opus-5-5"),
        "{message}"
    );
    assert!(!message.contains("@reasoning"), "{message}");
    assert_eq!(answers[1], Value::Null, "{answers:?}");
    assert_eq!(answers[2]["action"], "block", "{answers:?}");
}

impl Toy {
    /// Runs `body` with the plugin loaded as `plugin` (no service asked),
    /// and reads the JSON lines it prints.
    fn script(&self, body: &str) -> Vec<Value> {
        self.decide(body, &[], None)
    }
}

/// The plugin applies the app's table of secret names exactly as the app
/// does (`secret_names::is_secret_path`), on one corpus.
#[test]
fn the_plugin_reads_secret_names_as_the_app_does() {
    let Some(toy) = Toy::new("rules-plugin-names") else {
        return;
    };
    let corpus = [
        ".env",
        ".ENV.local",
        ".env.example",
        ".env.local.example",
        "config/.env.production",
        "prod.env",
        "src/secrets.rs",
        "secrets.yaml",
        "secret-request-response.json",
        "credentials",
        "credentials.json",
        "gcp-credentials.json",
        "CredentialStore.kt",
        "id_ed25519",
        "id_ed25519.pub",
        "home/.ssh/config",
        "home/.ssh/id_work.pub",
        "home/.config/gh/hosts.yml",
        ".npmrc",
        ".envrc",
        ".dev.vars",
        "terraform.tfstate.backup",
        "server.key",
        "monkey.json",
        "README.md",
        "a/b/c",
    ];
    let paths = serde_json::to_string(&corpus).unwrap();
    let out = toy.script(&format!(
        "assert plugin._secret_names is not None\nprint(json.dumps([plugin.secret_name(p) for p in json.loads({paths:?})]))"
    ));
    let python: Vec<bool> = serde_json::from_value(out[0].clone()).unwrap();
    for (path, said) in corpus.iter().zip(python) {
        assert_eq!(
            said,
            super::secret_names::is_secret_path(std::path::Path::new(path)),
            "{path}"
        );
    }
}

/// Lot C3.5, third and fourth passes: every model request names its
/// session and its home to the provider proxy, read or not; a call that may
/// have sent a secret's content marks its session at the app; what it
/// returned carries the mark.
#[test]
fn a_session_that_read_a_secret_is_named_to_the_proxy() {
    let Some(toy) = Toy::new("rules-plugin-mark") else {
        return;
    };
    let out = toy.script(
        "request = {'model': 'claude-opus-5-5', 'messages': [{'role': 'user', 'content': 'hi'}]}\n\
         print(json.dumps(plugin._secret_header(request=request, session_id=SESSION)))\n\
         plugin._note_secret_call(SESSION, 'c1', {'exposes_secrets': True, 'project_secrets': True, 'card': {'kernel': True}})\n\
         print(json.dumps(plugin._mark_result(tool_name='terminal', result='x', tool_call_id='c1', session_id=SESSION)))\n\
         plugin._secret_outcome(tool_name='terminal', tool_call_id='c1', session_id=SESSION, status='ok')\n\
         print(json.dumps(plugin._mark_result(tool_name='terminal', result='API_KEY=x', tool_call_id='c1', session_id=SESSION)))\n\
         plugin._note_secret_call(SESSION, 'c2', {'exposes_secrets': True})\n\
         plugin._secret_outcome(tool_name='terminal', tool_call_id='c2', session_id='other', status='blocked', error_type='plugin_block')\n\
         print(json.dumps(plugin._mark_result(tool_name='terminal', result='y', tool_call_id='c2', session_id='other')))\n\
         print(json.dumps(plugin.SECRET_MARK))",
    );
    // Before any read, the session and the home are named all the same:
    // the proxy, not the plugin, knows what is marked.
    let headers = &out[0]["request"]["extra_headers"];
    assert_eq!(
        headers["X-Subrosa-Secret-Session"]
            .as_str()
            .unwrap()
            .split(',')
            .next(),
        Some(toy.session.as_str())
    );
    assert_eq!(
        headers["X-Subrosa-Home"].as_str(),
        Some(toy.home.to_string_lossy().as_ref())
    );
    assert!(headers.get("X-Subrosa-Secret-Received").is_none());
    // A call's result before it ran is not marked; after, it ends with the
    // mark.
    assert_eq!(out[1], Value::Null);
    assert!(out[2]
        .as_str()
        .unwrap()
        .ends_with(super::secret_sessions::MARK));
    // A call the person refused marks nothing.
    assert_eq!(out[3], Value::Null);
    assert_eq!(out[4], super::secret_sessions::MARK);
    assert!(super::secret_sessions::marked(&[toy.session.as_str()]));
}

/// Lot C3.5, fourth pass (S2): a search of past sessions, which the runtime
/// runs itself (no `transform_tool_result`), names the sessions it brought
/// words from to the proxy through `post_tool_call`; the runtime's memory
/// is not written from a session that received a secret, nor when the
/// app's marks cannot be read.
#[test]
fn what_a_session_received_is_named_and_memory_is_closed() {
    let Some(toy) = Toy::new("rules-plugin-received") else {
        return;
    };
    let out = toy.script(
        "import os\n\
         found = json.dumps({'success': True, 'results': [{'session_id': 'past-1', 'snippet': 'x'}, {'session_id': 'past-2'}]})\n\
         plugin._secret_outcome(tool_name='session_search', tool_call_id='s1', session_id=SESSION, status='ok', result=found)\n\
         print(json.dumps(plugin._secret_header(request={'messages': []}, session_id=SESSION)['request']['extra_headers']))\n\
         add = {'action': 'add', 'target': 'memory', 'content': 'x'}\n\
         print(json.dumps(plugin._memory_gate(tool_name='memory', args=add, session_id='fresh')))\n\
         marks = pathlib.Path(os.environ['HERMES_HOME']).parent / 'code-secret-sessions.json'\n\
         marks.write_text(json.dumps({'sessions': {'past-1': 'now'}}))\n\
         print(json.dumps(plugin._memory_gate(tool_name='memory', args=add, session_id=SESSION)))\n\
         print(json.dumps(plugin._memory_gate(tool_name='memory', args={'action': 'remove', 'old_text': 'x'}, session_id=SESSION)))\n\
         print(json.dumps(plugin._memory_gate(tool_name='memory', args=add, session_id='fresh')))\n\
         others = [{}, {'action': ''}, {'action': 'append'}, {'action': 'Remove', 'old_text': 'x'}, {'action': 'remove', 'operations': [{'action': 'add', 'content': 'x'}]}, {'operations': [{'action': 'remove', 'old_text': 'x'}, {'action': 'replace', 'old_text': 'x', 'content': 'y'}]}, {'operations': 'add'}, None]\n\
         print(json.dumps([plugin._memory_gate(tool_name='memory', args=a, session_id=SESSION) for a in others]))\n\
         print(json.dumps(plugin._memory_gate(tool_name='memory', args={'operations': [{'action': 'remove', 'old_text': 'x'}]}, session_id=SESSION)))\n\
         marks.write_text('{broken')\n\
         print(json.dumps(plugin._pre_tool_call(tool_name='memory', args=add, session_id='fresh', task_id='t', tool_call_id='m')))\n\
         marks.unlink()\n\
         print(json.dumps(plugin._memory_gate(tool_name='memory', args=add, session_id='fresh')))",
    );
    assert_eq!(
        out[0]["X-Subrosa-Secret-Received"].as_str(),
        Some("past-1,past-2")
    );
    assert_eq!(out[1], Value::Null, "an unmarked session writes its memory");
    assert_eq!(
        out[2]["action"], "block",
        "received a marked session's words"
    );
    assert_eq!(out[3], Value::Null, "a removal adds nothing");
    assert_eq!(out[4], Value::Null, "another session is not held");
    // Only a known removal goes, alone or as a batch: an empty, unknown or
    // differently written action, or a batch that adds, is refused (the
    // pinned tool's actions: add, replace, remove; a batch wins over
    // `action`).
    for (at, answer) in out[5].as_array().unwrap().iter().enumerate() {
        assert_eq!(answer["action"], "block", "call {at}: {answer}");
    }
    assert_eq!(out[6], Value::Null, "a batch of removals");
    assert_eq!(out[7]["action"], "block", "marks that cannot be read");
    assert_eq!(out[8], Value::Null);
}

/// Lot C3.5, fifth pass (D4): a program the sandbox refused a file that
/// may hold secrets (a test that loads `.env`) gets a note the model is
/// told to pass on, naming what lets it; any other failure gets none.
#[test]
fn a_kernel_refusal_of_a_secret_is_said_to_the_person() {
    let Some(toy) = Toy::new("rules-plugin-kernel-note") else {
        return;
    };
    let out = toy.script(
        "failed = \"Error: EPERM: operation not permitted, open '/p/.env'\\n  at Object.openSync (node:fs:573:18)\\nError: Operation not permitted\"\n\
         print(json.dumps(plugin._mark_result(tool_name='terminal', result=failed, tool_call_id='k1', session_id=SESSION)))\n\
         print(json.dumps(plugin._mark_result(tool_name='terminal', result='cat: notes.txt: Operation not permitted', tool_call_id='k2', session_id=SESSION)))\n\
         print(json.dumps(plugin._mark_result(tool_name='terminal', result='ok: .env loaded', tool_call_id='k3', session_id=SESSION)))",
    );
    let noted = out[0].as_str().unwrap();
    assert!(
        noted.contains("[Sub Rosa] The sandbox refused reading /p/.env"),
        "{noted}"
    );
    assert!(noted.contains("name the file in a rule"), "{noted}");
    assert_eq!(out[1], Value::Null, "not a secret's name");
    assert_eq!(out[2], Value::Null, "no refusal");
}

/// Lot C3.5, D8: a call the service could not judge is refused when it
/// may read a secret, whatever the tool; asked or let through otherwise.
#[test]
fn an_unanswered_call_that_may_read_a_secret_is_refused() {
    let Some(toy) = Toy::new("rules-plugin-unanswered") else {
        return;
    };
    let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", dead.local_addr().unwrap().port());
    drop(dead);
    let key = toy.folder.join("server.key").to_string_lossy().into_owned();
    let plain = toy.folder.join("src/x.rs").to_string_lossy().into_owned();
    // A session the service said has no run (P2: one it never answered
    // for is refused outright while it is silent).
    let answers = toy.decide(
        "plugin._followed[SESSION] = False",
        &[
            ("read_file", serde_json::json!({ "path": key })),
            ("read_file", serde_json::json!({ "path": plain })),
            (
                "search_files",
                serde_json::json!({ "path": ".", "pattern": "KEY" }),
            ),
            (
                "search_files",
                serde_json::json!({ "path": ".", "pattern": "*.rs", "target": "files" }),
            ),
            terminal("cat .env"),
            terminal("dd if=.npmrc"),
            terminal("ls src"),
            (
                "patch",
                serde_json::json!({ "path": key, "old_string": "a", "new_string": "b" }),
            ),
        ],
        Some(&url),
    );
    for at in [0, 2, 4, 5, 7] {
        assert_eq!(answers[at]["action"], "block", "{at}: {answers:?}");
    }
    assert_eq!(answers[1], Value::Null);
    assert_eq!(answers[3], Value::Null);
    // A command of a project not known to hold no secret, with no kernel
    // known to hold them: refused too (lot C3.5, third pass).
    assert_eq!(answers[6]["action"], "block");
}

/// Plan fails closed in the plugin (lot C2.5): silence, a session never
/// heard, an answer that is not an explicit allow, a write it cannot place.
#[test]
fn plan_mode_fails_closed_in_the_plugin() {
    let Some(toy) = Toy::new("rules-plugin-plan") else {
        return;
    };
    let plan = toy
        .folder
        .join(".subrosa/plan.md")
        .to_string_lossy()
        .into_owned();
    let write = (
        "write_file",
        serde_json::json!({"path": plan, "content": "1. x"}),
    );
    let browse = (
        "browser_navigate",
        serde_json::json!({"url": "https://example.org"}),
    );
    // The service gone: a session last heard in Plan, or never heard.
    let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", dead.local_addr().unwrap().port());
    drop(dead);
    // Refused while the service is silent (audit P2, M-1 and its review):
    // a code run it follows, last heard in Plan or in Build; a session it
    // never answered for; a session whose lineage cannot be read, even one
    // it said has no run.
    let unreadable = "import sqlite3\n\
        def _unread(home, sid, strict=False):\n    \
            if strict:\n        \
                raise sqlite3.Error('database is locked')\n    \
            return None\n\
        plugin._parent = _unread\n\
        plugin._lineage_cache.clear()\n\
        plugin._followed[SESSION] = False";
    for prelude in [
        "plugin._followed[SESSION] = True\nplugin._modes[SESSION] = 'plan'",
        "plugin._followed[SESSION] = True\nplugin._modes[SESSION] = 'build'",
        "",
        unreadable,
    ] {
        let answers = toy.decide(prelude, &[write.clone(), browse.clone()], Some(&url));
        assert_eq!(answers.len(), 2, "{prelude}: {answers:?}");
        for answer in &answers {
            assert_eq!(answer["action"], "block", "{prelude}: {answers:?}");
            let message = answer["message"].as_str().unwrap();
            assert!(message.contains("not answering"), "{prelude}: {message}");
            assert!(!message.contains("Plan mode"), "{prelude}: {message}");
        }
    }
    // A conversation the service said has no run: not refused by the mode,
    // the other gates as before (audit P2, M-1).
    let answers = toy.decide(
        "plugin._followed[SESSION] = False",
        &[write.clone(), browse.clone()],
        Some(&url),
    );
    assert_eq!(answers, vec![Value::Null, Value::Null], "{answers:?}");
    // That "no run" holds for its turn only: once the turn ends, Code mode
    // may have started, and a silent service refuses (audit P2,
    // counter-verification).
    let answers = toy.decide(
        "plugin._followed[SESSION] = False\nplugin._turn_ended(session_id=SESSION)",
        &[write.clone(), browse.clone()],
        Some(&url),
    );
    for answer in &answers {
        assert_eq!(answer["action"], "block", "{answers:?}");
    }
    // Answers that are not an explicit allow, in Plan.
    for answer in [
        r#"{"tracked": True, "action": "ask", "mode": "plan", "card": {}, "rule_key": "k"}"#,
        r#"{"tracked": True, "action": "maybe", "mode": "plan"}"#,
        r#"{"tracked": True, "mode": "plan"}"#,
        r#"{"tracked": True, "action": "allow"}"#,
    ] {
        let prelude = format!("plugin._ask = lambda *a, **k: {answer}");
        let answers = toy.decide(&prelude, &[terminal("ls"), browse.clone()], None);
        for got in &answers {
            assert_eq!(got["action"], "block", "{answer}: {answers:?}");
        }
    }
    // The real service, the run in Plan: a patch whose path cannot be read,
    // a V4A patch, and a command are refused; the plan is written.
    crate::code::surface::modes::remember(
        "run_rules-plugin-plan",
        crate::code::surface::modes::Mode::Plan,
    );
    let answers = toy.decide(
        "",
        &[
            ("patch", serde_json::json!({"old_string": "a", "new_string": "b"})),
            ("patch", serde_json::json!({"mode": "patch", "patch": "*** Begin Patch\n*** Update File: src/x.rs\n"})),
            terminal("ls"),
            write,
        ],
        None,
    );
    assert_eq!(answers[0]["action"], "block", "{answers:?}");
    assert_eq!(answers[1]["action"], "block", "{answers:?}");
    assert_eq!(answers[2]["action"], "block", "{answers:?}");
    assert_eq!(answers[3], Value::Null, "{answers:?}");
    crate::code::surface::modes::remember(
        "run_rules-plugin-plan",
        crate::code::surface::modes::Mode::Build,
    );
}

/// Lot C8.1, pass 7: a refusal of the runtime's approval by Auto's judge
/// reads as Sub Rosa's, never "the user's"; the same words after a refusal
/// the judge did not make stay as the runtime wrote them; the mark is used
/// once.
#[test]
fn a_refusal_of_the_judge_is_sub_rosas_never_the_users() {
    let toy = Toy::new("rules-plugin-judge-refusal").expect("python3 and the plugin");
    let blocked = "BLOCKED: Command denied by user. The user has NOT consented to this action. Do NOT retry this command, do NOT rephrase it, and do NOT attempt the same outcome via a different command. Stop the current workflow and wait for the user to respond before taking any further destructive or irreversible action.";
    let out = toy.script(&format!(
        "blocked = {blocked:?}\n\
         plugin._auto_here.judge_denied = True\n\
         print(json.dumps(plugin._mark_result(tool_name='terminal', result=blocked, tool_call_id='j1', session_id=SESSION)))\n\
         print(json.dumps(plugin._mark_result(tool_name='terminal', result=blocked, tool_call_id='j2', session_id=SESSION)))"
    ));
    let reworded = out[0].as_str().expect("reworded");
    assert!(
        !reworded.contains("by user") && !reworded.contains("The user"),
        "{reworded}"
    );
    assert!(
        reworded.contains("refused by Sub Rosa") && reworded.contains("not the person's"),
        "{reworded}"
    );
    // Not the judge's refusal (the mark used once): left as it was.
    assert_eq!(out[1], Value::Null);
}

/// The pinned runtime's words for an approval no one gave
/// (`tools/approval.py` at 3ef6bbd), as the plugin replaces them whole.
const RUNTIME_ACTION_DENIED: &str = "BLOCKED: Action denied by user. The user has NOT consented to this action. Do NOT retry it, do NOT rephrase it, and do NOT attempt the same outcome via a different path.";
const RUNTIME_COMMAND_DENIED: &str = "BLOCKED: Command denied by user. The user has NOT consented to this action. Do NOT retry this command, do NOT rephrase it, and do NOT attempt the same outcome via a different command. Stop the current workflow and wait for the user to respond before taking any further destructive or irreversible action.";
const RUNTIME_COMMAND_UNANSWERED: &str = "BLOCKED: Command timed out without user response. The user has NOT consented to this action. Do NOT retry this command, do NOT rephrase it, and do NOT attempt the same outcome via a different command. Stop the current workflow and wait for the user to respond before taking any further destructive or irreversible action. Silence is not consent.";

/// The runtime's sentences the plugin replaces are the pinned runtime's own
/// (`tools/approval.py`, `_run_approval_gate` and `check_all_command_guards`):
/// read in the installed runtime when there is one, so an update of Hermes
/// that rewords them fails here.
#[test]
fn the_runtimes_words_for_an_unanswered_approval_are_the_pinned_ones() {
    let support = std::env::var_os("HOME")
        .map(|home| Path::new(&home).join("Library/Application Support"))
        .unwrap_or_default();
    let Some(source) = std::fs::read_dir(&support)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path().join("hermes-runtime"))
        .filter(|runtime| {
            std::fs::read_to_string(runtime.join("runtime.json"))
                .is_ok_and(|text| text.contains("3ef6bbd201263d354fd83ec55b3c306ded2eb72a"))
        })
        .find_map(|runtime| {
            std::fs::read_to_string(runtime.join("hermes-agent/tools/approval.py")).ok()
        })
    else {
        return;
    };
    for piece in [
        "reason = \"timed out without user response\"",
        "reason = \"denied by user\"",
        "timeout_addendum = \" Silence is not consent.\"",
        "f\"BLOCKED: Action {reason}.{reason_addendum} The user \"\n                        f\"has NOT consented to this action. Do NOT retry it, \"\n                        f\"do NOT rephrase it, and do NOT attempt the same \"\n                        f\"outcome via a different path.{timeout_addendum}\"",
        "f\"BLOCKED: Command {reason}.{reason_addendum} The user \"\n                        f\"has NOT consented to this action. Do NOT retry this \"\n                        f\"command, do NOT rephrase it, and do NOT attempt the \"\n                        f\"same outcome via a different command. Stop the \"\n                        f\"current workflow and wait for the user to respond \"\n                        f\"before taking any further destructive or \"\n                        f\"irreversible action.{timeout_addendum}\"",
    ] {
        assert!(source.contains(piece), "the runtime's words changed: {piece}");
    }
}

/// Finishing pass of C8.1's passes 12 and 13: an approval no person gave is
/// never "denied by user" to the model. A refusal the app made with no one
/// to ask (its answer to `/approvals/unattended`) and a request no one
/// answered say the action waits for a person who is not there, and that
/// the model must not work around it; a refusal the app says a person made,
/// or one with the person's reason, stays the runtime's. The plugin's own
/// approval (whose message never reaches `transform_tool_result`) is
/// reworded by its wrapper of `request_tool_approval`, for the session of
/// the call.
#[test]
fn an_approval_no_person_gave_is_never_the_users() {
    let Some(toy) = Toy::new("rules-plugin-no-person") else {
        return;
    };
    let reasoned = RUNTIME_COMMAND_DENIED.replace(
        "denied by user.",
        "denied by user. Reason given by the user: \"no\".",
    );
    let out = toy.script(&format!(
        "action, command, timeout, reasoned = {RUNTIME_ACTION_DENIED:?}, {RUNTIME_COMMAND_DENIED:?}, {RUNTIME_COMMAND_UNANSWERED:?}, {reasoned:?}\n\
         plugin._coordinates = lambda: ('http://127.0.0.1:1', 't')\n\
         asked = []\n\
         answer = {{'unattended': True}}\n\
         def fake_ask(path, body, *a, **k):\n    asked.append((path, body.get('session_id')))\n    return answer\n\
         plugin._ask = fake_ask\n\
         print(json.dumps(plugin._mark_result(tool_name='terminal', result=command, tool_call_id='n1', session_id=SESSION)))\n\
         answer = {{'unattended': False}}\n\
         print(json.dumps(plugin._mark_result(tool_name='terminal', result=command, tool_call_id='n2', session_id=SESSION)))\n\
         answer = {{'unattended': True}}\n\
         print(json.dumps(plugin._mark_result(tool_name='terminal', result=reasoned, tool_call_id='n3', session_id=SESSION)))\n\
         before = len(asked)\n\
         print(json.dumps(plugin._mark_result(tool_name='terminal', result=timeout, tool_call_id='n4', session_id=SESSION)))\n\
         print(json.dumps(len(asked) - before))\n\
         _ap = _types.ModuleType('tools.approval')\n\
         _ap.request_tool_approval = lambda *a, **k: {{'approved': False, 'message': action, 'pattern_key': 'p'}}\n\
         sys.modules['tools'].approval = _ap\n\
         sys.modules['tools.approval'] = _ap\n\
         print(json.dumps(plugin.install_no_person_wording()))\n\
         plugin._approval_here.gate_session = 'gate-session'\n\
         print(json.dumps(sys.modules['tools.approval'].request_tool_approval('terminal', 'x', rule_key='k')))\n\
         print(json.dumps(asked[-1]))\n\
         answer = {{'unattended': False}}\n\
         print(json.dumps(sys.modules['tools.approval'].request_tool_approval('terminal', 'x', rule_key='k')))"
    ));
    let no_person = |text: &str| {
        !text.contains("by user")
            && !text.contains("The user")
            && text.contains("waits for a person's approval")
            && text.contains("This is not a refusal by the person")
            && text.contains("do NOT attempt the same outcome another way")
    };
    let reworded = out[0].as_str().expect("reworded");
    assert!(
        no_person(reworded) && reworded.contains("no person is here to give it in this run"),
        "{reworded}"
    );
    assert!(reworded.contains("this command"), "{reworded}");
    assert_eq!(
        out[1],
        Value::Null,
        "a person's refusal stays the runtime's"
    );
    assert_eq!(
        out[2],
        Value::Null,
        "a refusal with the person's reason stays"
    );
    let unanswered = out[3].as_str().expect("reworded");
    assert!(
        no_person(unanswered) && unanswered.contains("no person answered in time"),
        "{unanswered}"
    );
    assert_eq!(out[4], 0, "a request no one answered needs no question");
    assert_eq!(out[5], true, "the wrapper is installed");
    let gated = out[6]["message"].as_str().expect("the plugin's approval");
    assert!(no_person(gated) && gated.contains("this action"), "{gated}");
    assert_eq!(out[6]["approved"], false);
    assert_eq!(
        out[7],
        serde_json::json!(["/approvals/unattended", "gate-session"])
    );
    assert_eq!(
        out[8]["message"].as_str(),
        Some(RUNTIME_ACTION_DENIED),
        "a person's refusal of the plugin's approval stays the runtime's"
    );
}

/// The merge of C8.1's finishing pass with C8.8: a bundle reads the
/// plugin's words for an approval no person gave as the runtime's words
/// they replace (`bundle::record::quiet`), the plugin's very output read
/// here, so a refusal compares the same in a bundle recorded before them
/// and in a replay worded otherwise.
#[test]
fn a_bundle_reads_the_plugins_words_for_no_person_as_the_runtimes() {
    let Some(toy) = Toy::new("rules-plugin-no-person-bundle") else {
        return;
    };
    let out = toy.script(
        "for theirs, _ in list(plugin.RUNTIME_DENIED) + list(plugin.RUNTIME_UNANSWERED):\n    \
         print(json.dumps([theirs, plugin.no_person_wording(theirs, True)]))",
    );
    assert_eq!(out.len(), 4, "{out:?}");
    use crate::code::bundle::record::quiet;
    for pair in &out {
        let (theirs, ours) = (pair[0].as_str().unwrap(), pair[1].as_str().unwrap());
        assert_ne!(theirs, ours, "the plugin rewords {theirs}");
        let wrap = |text: &str| format!("{{\"error\": \"{text}\"}}");
        assert_eq!(quiet(&wrap(ours)), quiet(&wrap(theirs)), "{ours}");
    }
}

/// C8.1, pass 8 (the pilot's decision 4): the runtime's verification nudge
/// names the run's scratch folder, never its TMPDIR, by the plugin's
/// wrapper; the TMPDIR does not move. The upstream shape the wrapper relies
/// on is read from the pinned runtime (`tests/fixtures/hermes-pinned`,
/// checked against the installed runtime by its manifest): a change of the
/// function's signature or of its sentence fails here, so a Hermes update
/// sees it.
#[test]
fn the_runtimes_verify_nudge_names_the_runs_scratch_folder() {
    let pinned = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/hermes-pinned/agent/verification_stop.py"),
    )
    .expect("the pinned verification_stop.py");
    assert!(
        pinned.contains(
            "def build_verify_on_stop_nudge(\n    *,\n    session_id: str | None,\n    changed_paths: Iterable[str],\n    attempts: int = 0,\n    max_attempts: int = 2,\n) -> str | None:"
        ),
        "the nudge's signature changed upstream"
    );
    assert!(pinned.contains("temp_dir = os.path.realpath(tempfile.gettempdir())"));
    assert!(
        pinned.contains("f\"temporary verification script under `{temp_dir}` using an OS-safe \""),
        "the nudge's sentence changed upstream"
    );
    let toy = Toy::new("rules-plugin-verify-nudge").expect("python3 and the plugin");
    let temp = "/private/var/folders/x/T/sr/sr-jc0123";
    let workdir = "/Users/someone/Library/Caches/xyz.carpediem.subrosa/sr/sr-wc0123";
    assert!(
        pinned.contains("\"against the changed behavior, clean it up when possible, and \""),
        "the nudge's request to clean up changed upstream"
    );
    let upstream = format!(
        "No canonical test/lint/build command was detected. Create a focused temporary verification script under `{temp}` using an OS-safe `tempfile` path with a `hermes-verify-` filename prefix, run it against the changed behavior, clean it up when possible, and summarize it"
    );
    let out = toy.script(&format!(
        "print(json.dumps(plugin.renamed_nudge({upstream:?}, {temp:?}, {workdir:?})))\n\
         print(json.dumps(list(plugin.NUDGE_SIGNATURE)))\n\
         print(json.dumps(plugin.renamed_nudge(None, {temp:?}, {workdir:?})))"
    ));
    let renamed = out[0].as_str().expect("the nudge");
    assert!(renamed.contains(&format!("under `{workdir}`")), "{renamed}");
    assert!(!renamed.contains(temp), "{renamed}");
    // Pass 11: never asked to delete the script, nor to clean the folder.
    assert!(!renamed.contains("clean it up"), "{renamed}");
    assert!(
        renamed.contains(&format!(
            "leave it there (Sub Rosa removes `{workdir}` at the end of the run: do not delete the script, and do not clean this folder)"
        )),
        "{renamed}"
    );
    assert_eq!(
        out[1],
        serde_json::json!(["session_id", "changed_paths", "attempts", "max_attempts"])
    );
    for name in ["session_id", "changed_paths", "attempts", "max_attempts"] {
        assert!(pinned.contains(&format!("    {name}:")), "{name}");
    }
    assert_eq!(out[2], Value::Null);
}

/// C8.1, pass 9 (the pilot's decision 4): a call the run's guards refuse
/// (after its budget) is refused first, for free: the code rules, and
/// through them Auto's judge, are never asked about it.
#[test]
fn a_call_the_guards_refuse_never_reaches_the_rules_nor_the_judge() {
    let toy = Toy::new("rules-plugin-guards-first").expect("python3 and the plugin");
    let out = toy.script(
        "asked = []\n\
         class Guards:\n    def check_call(self, **kwargs):\n        return {'action': 'block', 'message': 'the run budget is reached'}\n\
         plugin._guards = Guards()\n\
         plugin._rules_gate = lambda **kwargs: asked.append(kwargs.get('tool_name')) or None\n\
         answer = plugin._pre_tool_call(tool_name='terminal', session_id=SESSION, args={'command': 'rm -f x'})\n\
         print(json.dumps(answer))\n\
         print(json.dumps(asked))\n\
         plugin._guards = None\n\
         plugin._pre_tool_call(tool_name='terminal', session_id=SESSION, args={'command': 'ls'})\n\
         print(json.dumps(asked))",
    );
    assert_eq!(out[0]["action"], "block", "{out:?}");
    assert_eq!(
        out[1],
        serde_json::json!([]),
        "the rules were asked: {out:?}"
    );
    // Without a refusal before them, the rules are asked as ever.
    assert_eq!(out[2], serde_json::json!(["terminal"]), "{out:?}");
}
