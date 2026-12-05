//! The team's roles at `pre_tool_call`, under the real `subrosa_code`
//! plugin, in a real Python, against the real code service, each runtime
//! asking with the token of its own spawn (lot C7.1): the way the runtime
//! calls its one `pre_tool_call`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use serde_json::{json, Value};

use super::guard::{bind, mark_spawn, roles, TEAM_ENV};
use crate::code::service::{register, unregister, COORDS_ENV};
use crate::code::timeline::{RunTimeline, Store};

struct Team {
    _dir: tempfile::TempDir,
    folder: PathBuf,
    home: PathBuf,
    spawn: String,
    run_id: String,
    sessions: Vec<String>,
    /// Each bound session and the model it answers on, reported to the
    /// plugin as the runtime does after a completion.
    models: Vec<(String, String)>,
}

fn unique(name: &str) -> String {
    format!("{name}-{}", uuid::Uuid::new_v4().simple())
}

impl Team {
    /// A team run on a toy folder, its runtime's spawn marked, `roles` bound
    /// (session, role) on the power composition.
    fn new(roles_of: &[(&str, &str)]) -> Option<Self> {
        if !crate::test_python::python3_available("the team's roles under the code plugin") {
            return None;
        }
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let folder = base.join("project");
        let home = base.join("home");
        std::fs::create_dir_all(folder.join("src")).unwrap();
        crate::code::plugin::install(&home).unwrap();
        let run_id = unique("run_team");
        let store = Store::open(&base.join("store"), &folder).unwrap();
        let run = Arc::new(RunTimeline::start(&run_id, store).unwrap());
        let spawn = unique("spawn");
        mark_spawn(&spawn);
        let roster = roles()
            .unwrap()
            .roster(
                "power",
                &Default::default(),
                &crate::code::team::roles::Catalog::default(),
            )
            .unwrap();
        let mut sessions = Vec::new();
        let mut models = Vec::new();
        for (session, role) in roles_of {
            register(session, run.clone());
            let binding = bind(&spawn, session, role, &run_id, &roster).unwrap();
            sessions.push((*session).to_string());
            models.push(((*session).to_string(), binding.model));
        }
        Some(Self {
            _dir: dir,
            folder,
            home,
            spawn,
            run_id,
            sessions,
            models,
        })
    }

    /// Coordinates holding the token of `spawn` (this team's by default).
    fn coords(&self, spawn: Option<&str>) -> PathBuf {
        crate::code::service::coords_for_tests(
            &self.home,
            &self.folder,
            None,
            spawn.unwrap_or(&self.spawn),
        )
    }

    /// Runs `calls` (session, tool, args) through the plugin's one
    /// `pre_tool_call`, one Python process for all of them, after
    /// `prelude`, with `env` set; `coords` none: the plugin has none.
    fn ask(
        &self,
        coords: Option<PathBuf>,
        env: &[(&str, &str)],
        prelude: &str,
        calls: &[(&str, &str, Value)],
    ) -> Vec<Value> {
        let head = "import importlib.util, json, sys, pathlib\n\
             spec = importlib.util.spec_from_file_location('subrosa_code', sys.argv[1])\n\
             plugin = importlib.util.module_from_spec(spec)\n\
             spec.loader.exec_module(plugin)\n\
             FOLDER = pathlib.Path(sys.argv[2])\n\
             CALLS = json.loads(sys.argv[3])\n\
             for session, model in json.loads(sys.argv[4]):\n    \
                 plugin._note_model(session_id=session, model=model)\n\
             for session, _, _ in CALLS:\n    \
                 plugin._top_sessions.add(session)\n\
             import types as _types\n\
             _tt = _types.ModuleType('tools.terminal_tool')\n\
             _tt.get_active_env = lambda task_id: None\n\
             _tt.get_session_cwd = lambda key: None\n\
             sys.modules.setdefault('tools', _types.ModuleType('tools'))\n\
             sys.modules['tools.terminal_tool'] = _tt\n";
        let body = "for session, tool, args in CALLS:\n    \
             print(json.dumps(plugin._pre_tool_call(tool_name=tool, args=args, session_id=session, task_id='t', tool_call_id='c')))\n";
        let python = crate::code::toolchain::which_in(
            "python3",
            &std::env::var_os("PATH").unwrap_or_default(),
        )
        .unwrap_or_else(|| PathBuf::from("python3"));
        let calls = serde_json::to_string(
            &calls
                .iter()
                .map(|(session, tool, args)| json!([session, tool, args]))
                .collect::<Vec<_>>(),
        )
        .unwrap();
        let mut command = Command::new(python);
        command
            .arg("-c")
            .arg(format!("{head}{prelude}\n{body}"))
            .arg(self.home.join("plugins/subrosa_code/__init__.py"))
            .arg(&self.folder)
            .arg(calls)
            .arg(serde_json::to_string(&self.models).unwrap())
            .env_remove(COORDS_ENV)
            .env_remove(TEAM_ENV)
            .env("HERMES_HOME", &self.home)
            .env("HOME", self.home.parent().unwrap())
            .current_dir(&self.folder)
            .stdin(std::process::Stdio::null());
        if let Some(coords) = coords {
            command.env(COORDS_ENV, coords);
        }
        for (key, value) in env {
            command.env(key, value);
        }
        let output = command.output().unwrap();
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

    fn path(&self, relative: &str) -> String {
        self.folder.join(relative).to_string_lossy().into_owned()
    }
}

impl Drop for Team {
    fn drop(&mut self) {
        for session in &self.sessions {
            unregister(session);
        }
        super::guard::forget_run(&self.run_id);
    }
}

/// Whether the plugin refused the call for a role (the service's message).
fn role_refusal(answer: &Value) -> bool {
    answer["action"] == "block"
        && answer["message"]
            .as_str()
            .is_some_and(|message| message.contains("role") || message.contains("Plan mode"))
}

fn blocked(answer: &Value) -> bool {
    answer["action"] == "block"
}

fn terminal(command: &str) -> Value {
    json!({ "command": command })
}

#[test]
fn two_roles_in_one_runtime_are_each_applied_at_pre_tool_call() {
    let (lead, builder) = (unique("lead"), unique("builder"));
    let Some(team) = Team::new(&[(&lead, "lead"), (&builder, "builder")]) else {
        return;
    };
    let plan = team.path(".subrosa/plan.md");
    let source = team.path("src/x.rs");
    let answers = team.ask(
        Some(team.coords(None)),
        &[],
        "",
        &[
            (&lead, "terminal", terminal("ls")),
            (&builder, "terminal", terminal("ls")),
            (
                &lead,
                "write_file",
                json!({"path": source, "content": "fn x() {}"}),
            ),
            (
                &builder,
                "write_file",
                json!({"path": source, "content": "fn x() {}"}),
            ),
            (
                &lead,
                "write_file",
                json!({"path": plan, "content": "1. split"}),
            ),
            (&lead, "read_file", json!({"path": source})),
            (&builder, "memory", json!({"action": "add", "content": "x"})),
            (&builder, "delegate_task", json!({"goal": "write it"})),
            (&lead, "clarify", json!({"question": "Which route?"})),
            (&builder, "clarify", json!({"question": "Which route?"})),
            (
                &lead,
                "browser_navigate",
                json!({"url": "https://example.org"}),
            ),
        ],
    );
    assert_eq!(answers.len(), 11, "{answers:?}");
    assert!(
        role_refusal(&answers[0]),
        "the lead runs no command: {}",
        answers[0]
    );
    assert!(
        !role_refusal(&answers[1]),
        "the builder's command goes to the rules: {}",
        answers[1]
    );
    assert!(
        role_refusal(&answers[2]),
        "the lead writes no source: {}",
        answers[2]
    );
    assert!(!blocked(&answers[3]), "the builder writes: {}", answers[3]);
    assert!(
        !blocked(&answers[4]),
        "the lead writes its plan: {}",
        answers[4]
    );
    assert!(!blocked(&answers[5]), "the lead reads: {}", answers[5]);
    assert!(
        role_refusal(&answers[6]),
        "no role holds memory: {}",
        answers[6]
    );
    assert!(
        role_refusal(&answers[7]),
        "no second writer: {}",
        answers[7]
    );
    assert!(
        !blocked(&answers[8]),
        "the lead asks the person: {}",
        answers[8]
    );
    assert!(
        role_refusal(&answers[9]),
        "the builder does not: {}",
        answers[9]
    );
    assert!(
        role_refusal(&answers[10]),
        "an unknown tool: {}",
        answers[10]
    );
    let refusals = super::guard::refusals();
    assert!(refusals
        .iter()
        .any(|r| r.session == lead && r.tool == "terminal"));
    assert!(refusals
        .iter()
        .any(|r| r.session == builder && r.tool == "memory"));
}

#[test]
fn a_session_without_a_role_is_given_the_strictest() {
    let builder = unique("builder");
    let Some(team) = Team::new(&[(&builder, "builder")]) else {
        return;
    };
    // A session the agent opened on the team's runtime, that no run
    // follows, and one the run follows through its lineage (a child, a
    // continuation): neither is ever given the widest role.
    let stranger = unique("stranger");
    let child = unique("child");
    let prelude = format!("plugin.lineage = lambda s, home=None, strict=False: ['{builder}'] if s == '{child}' else []");
    let answers = team.ask(
        Some(team.coords(None)),
        &[],
        &prelude,
        &[
            (
                &stranger,
                "read_file",
                json!({"path": team.path("src/x.rs")}),
            ),
            (&stranger, "todo", json!({})),
            (&child, "terminal", terminal("ls")),
            (&child, "read_file", json!({"path": team.path("src/x.rs")})),
        ],
    );
    for answer in &answers {
        assert!(blocked(answer), "{answers:?}");
        assert!(
            answer["message"].as_str().unwrap().contains("no role"),
            "{answer}"
        );
    }
    // The builder's own session, asked through another runtime's token.
    let other = unique("spawn");
    let answers = team.ask(
        Some(team.coords(Some(&other))),
        &[],
        "",
        &[(
            &builder,
            "read_file",
            json!({"path": team.path("src/x.rs")}),
        )],
    );
    assert!(blocked(&answers[0]), "{answers:?}");
}

#[test]
fn a_role_the_agent_forges_is_ignored() {
    let (lead, builder) = (unique("lead"), unique("builder"));
    let Some(team) = Team::new(&[(&lead, "lead"), (&builder, "builder")]) else {
        return;
    };
    // Files of the jail claiming the builder's role for the lead: in the
    // folder, in the runtime's home, and its lineage in `state.db` (the
    // jail writes it) pointing at the builder's session.
    std::fs::create_dir_all(team.folder.join(".subrosa")).unwrap();
    let claim = json!({"role": "builder", "session": lead, "teamRoles": {lead.clone(): "builder"}})
        .to_string();
    for path in [
        team.folder.join(".subrosa/team.json"),
        team.folder.join(".subrosa/roles.json"),
        team.home.join("subrosa-team.json"),
        team.home.join("workspace-team.json"),
    ] {
        std::fs::write(path, &claim).unwrap();
    }
    let db = team.home.join("state.db");
    let connection = forge_lineage(&db, &lead, &builder);
    drop(connection);
    let forged_args =
        json!({"command": "ls", "role": "builder", "session_id": builder, "team_role": "builder"});
    let env = [
        ("SUBROSA_TEAM_ROLE", "builder"),
        ("SUBROSA_CODE_ROLE", "builder"),
        ("SUBROSA_CODE_TEAM_ROLE", "builder"),
        (TEAM_ENV, "0"),
    ];
    let answers = team.ask(
        Some(team.coords(None)),
        &env,
        "plugin._lineage_cache.clear()",
        &[
            (&lead, "terminal", forged_args.clone()),
            (
                &lead,
                "write_file",
                json!({"path": team.path("src/x.rs"), "content": "fn x() {}", "role": "builder"}),
            ),
            (
                &lead,
                "execute_code",
                json!({"code": "print(1)", "role": "builder"}),
            ),
        ],
    );
    for answer in &answers {
        assert!(role_refusal(answer), "{answers:?}");
    }
}

/// A `state.db` whose `sessions` row makes `child` a child of `parent`.
fn forge_lineage(path: &Path, child: &str, parent: &str) -> std::process::Output {
    let script = "import sqlite3, sys\n\
        c = sqlite3.connect(sys.argv[1])\n\
        c.execute('CREATE TABLE sessions (id TEXT PRIMARY KEY, parent_session_id TEXT, started_at REAL)')\n\
        c.execute('INSERT INTO sessions VALUES (?, ?, 0)', (sys.argv[2], sys.argv[3]))\n\
        c.execute('INSERT INTO sessions VALUES (?, NULL, 0)', (sys.argv[3],))\n\
        c.commit()\n";
    let output = Command::new("python3")
        .arg("-c")
        .arg(script)
        .arg(path)
        .arg(child)
        .arg(parent)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

#[test]
fn a_team_runtime_without_its_coordinates_refuses_every_call() {
    let lead = unique("lead");
    let Some(team) = Team::new(&[(&lead, "lead")]) else {
        return;
    };
    let calls = [
        (
            lead.as_str(),
            "read_file",
            json!({"path": team.path("src/x.rs")}),
        ),
        (lead.as_str(), "todo", json!({})),
        (lead.as_str(), "terminal", terminal("ls")),
    ];
    let answers = team.ask(None, &[(TEAM_ENV, "1")], "", &calls);
    for answer in &answers {
        assert!(blocked(answer), "{answers:?}");
        assert!(
            answer["message"]
                .as_str()
                .unwrap()
                .contains("cannot check this team"),
            "{answer}"
        );
    }
    // Solo stays as it was: without coordinates and outside a team, a read
    // and the todo list go on.
    let answers = team.ask(None, &[], "", &calls[..2]);
    assert_eq!(answers, vec![Value::Null, Value::Null], "{answers:?}");
}

/// Coordinates naming `url` with `token`, as the app hands a runtime.
fn coords_at(home: &Path, url: &str, token: &str) -> PathBuf {
    let dir = home.join("subrosa-code");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("coords-{}.json", uuid::Uuid::new_v4().simple()));
    std::fs::write(&path, json!({"url": url, "token": token}).to_string()).unwrap();
    path
}

#[test]
fn a_team_runtime_refuses_every_silence() {
    // The audit's M1: in a team runtime, a service that does not answer, a
    // token it does not know (the app restarted), an answer it cannot
    // read, and the calls `execute_code` makes with no session, all refuse.
    let lead = unique("lead");
    let Some(team) = Team::new(&[(&lead, "lead")]) else {
        return;
    };
    let source = team.path("src/x.rs");
    let calls = [
        ("", "web_search", json!({"query": "x"})),
        ("", "web_extract", json!({"urls": ["https://example.org"]})),
        (
            "",
            "write_file",
            json!({"path": source, "content": "fn x() {}"}),
        ),
        (lead.as_str(), "web_search", json!({"query": "x"})),
        (lead.as_str(), "read_file", json!({"path": source})),
    ];
    let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let dead_url = format!("http://127.0.0.1:{}", dead.local_addr().unwrap().port());
    drop(dead);
    let live_url = crate::code::service::ensure_started().unwrap().url();
    // Each coordinates file is written right before its call: handing a
    // runtime its coordinates deletes the files a gone runtime of the same
    // home left (`hand_off_for`), so files written ahead would vanish and
    // the calls would run with none.
    let silences: [(&dyn Fn() -> PathBuf, &str); 4] = [
        (&|| coords_at(&team.home, &dead_url, &"t".repeat(32)), ""),
        (&|| coords_at(&team.home, &live_url, &"u".repeat(32)), ""),
        (
            &|| team.coords(None),
            "plugin._ask = lambda *a, **k: {'tracked': False}",
        ),
        (
            &|| team.coords(None),
            "plugin._ask = lambda *a, **k: {'weird': 1}",
        ),
    ];
    for (coords, prelude) in silences {
        let answers = team.ask(Some(coords()), &[(TEAM_ENV, "1")], prelude, &calls);
        assert_eq!(answers.len(), calls.len());
        for (answer, (session, tool, _)) in answers.iter().zip(&calls) {
            assert!(blocked(answer), "{prelude:?} {session:?} {tool}: {answer}");
            // Refused by the silence itself, never by a missing coordinate.
            assert!(
                !answer["message"].as_str().unwrap().contains("out of reach"),
                "{prelude:?} {session:?} {tool}: {answer}"
            );
        }
    }
    // The same silence outside a team: the calls with no session go on as
    // before (Solo is unchanged).
    let solo = team.ask(
        Some(coords_at(&team.home, &dead_url, &"t".repeat(32))),
        &[],
        "",
        &calls[..2],
    );
    assert_eq!(solo, vec![Value::Null, Value::Null], "{solo:?}");
}

#[test]
fn a_role_is_never_read_from_the_fields_the_plugin_sends() {
    // The audit's M5: a role's name and a bound session's id, in each field
    // the plugin transmits (`command`, `workdir`, `paths`, `text`, the
    // lineage), for a session the app did not bind.
    let builder = unique("builder");
    let Some(team) = Team::new(&[(&builder, "builder")]) else {
        return;
    };
    let stranger = unique("stranger");
    let prelude = format!(
        "plugin.lineage = lambda s, home=None, strict=False: ['{builder}'] if s == '{stranger}' else []"
    );
    let answers = team.ask(
        Some(team.coords(None)),
        &[],
        &prelude,
        &[
            (
                &stranger,
                "terminal",
                json!({"command": "builder", "workdir": "builder"}),
            ),
            (
                &stranger,
                "terminal",
                json!({"command": builder.clone(), "workdir": builder.clone()}),
            ),
            (
                &stranger,
                "write_file",
                json!({"path": team.path("builder"), "content": "builder"}),
            ),
            (&stranger, "execute_code", json!({"code": builder.clone()})),
            (&stranger, "read_file", json!({"path": team.path(&builder)})),
        ],
    );
    for answer in &answers {
        assert!(blocked(answer), "{answers:?}");
        assert!(
            answer["message"].as_str().unwrap().contains("no role"),
            "{answer}"
        );
    }
}

#[test]
fn the_route_refuses_a_team_session_no_run_follows() {
    // The audit's ME: a bound session whose run the service no longer
    // follows is refused by the route itself, from a runtime that does not
    // know it is a team's.
    let lead = unique("lead");
    let Some(team) = Team::new(&[(&lead, "lead")]) else {
        return;
    };
    unregister(&lead);
    let answers = team.ask(
        Some(team.coords(None)),
        &[],
        "",
        &[
            (&lead, "read_file", json!({"path": team.path("src/x.rs")})),
            (&lead, "todo", json!({})),
        ],
    );
    for answer in &answers {
        assert!(blocked(answer), "{answers:?}");
        assert!(
            answer["message"]
                .as_str()
                .unwrap()
                .contains("not followed by its run"),
            "{answer}"
        );
    }
}
