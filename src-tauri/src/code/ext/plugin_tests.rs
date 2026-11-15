//! The project's hooks run by the `subrosa_code` plugin (lot C3.4), in a
//! real Python, against the real code service, on a folder whose hooks
//! write witnesses: the way the runtime calls the plugin's hooks.
//!
//! The witnesses are written by the hooks themselves, so "nothing ran" is
//! read on the disk, never from the plugin's own account. Since the second
//! pass the APP runs each hook (`hermes_bridge::jailed_run`), under the
//! code CLI's jail profile here: the witnesses are in the folder, the one
//! place the jail lets a hook write. Every leader's session is registered
//! with the reaper's test barrier by the harness (`watch_sessions_for_tests`).

#![cfg(target_os = "macos")]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use serde_json::Value;

use crate::code::service::{register, unregister, COORDS_ENV};
use crate::code::timeline::{RunTimeline, Store};
use crate::code::trust::{decide_with, status_with, use_store_for_tests, Choice};

struct Toy {
    _dir: tempfile::TempDir,
    base: PathBuf,
    folder: PathBuf,
    home: PathBuf,
    store: PathBuf,
    witnesses: PathBuf,
    session: String,
    /// How the runtime was launched: the jail's profile, or none.
    launch: Option<crate::hermes_bridge::jailed_run::Launch>,
    /// The one runtime spawn every test process stands for.
    spawn: String,
}

/// A hook that leaves its own witness, named `name`, then does `then`.
fn hook(witnesses: &Path, name: &str, then: &str) -> String {
    format!("cat > '{}'; {then}", witnesses.join(name).display())
}

impl Toy {
    /// A folder whose `.claude/settings.json` is `settings(witnesses)`, run
    /// by session `session` from a spawn that is jailed or not.
    fn new(session: &str, jailed: bool, settings: impl Fn(&Path) -> Value) -> Option<Self> {
        if !crate::test_python::python3_available("the project's hooks") {
            return None;
        }
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let folder = base.join("project");
        let home = base.join("home");
        // Out of the folder, where the jail lets a hook write (its temp
        // folder): a file a hook's line names in the folder is in the trust's
        // fingerprint, and a witness written there would change it.
        let witnesses = crate::hermes_bridge::headless::jail_tmp_for_tests()
            .and_then(|tmp| tmp.canonicalize().ok())
            .expect("the jail's temp folder")
            .join(format!("hooks-witnesses-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(folder.join(".claude")).unwrap();
        std::fs::create_dir_all(&witnesses).unwrap();
        std::fs::write(
            folder.join(".claude/settings.json"),
            serde_json::to_string_pretty(&settings(&witnesses)).unwrap(),
        )
        .unwrap();
        crate::code::plugin::install(&home).unwrap();
        let store = Store::open(&base.join("store"), &folder).unwrap();
        let run = Arc::new(RunTimeline::start(&format!("run_{session}"), store).unwrap());
        register(session, run);
        let trust = base.join("trust.json");
        use_store_for_tests(&folder, &trust);
        crate::hermes_bridge::jailed_run::watch_sessions_for_tests();
        let launch = jailed.then(|| {
            let data = base.join("data");
            std::fs::create_dir_all(&data).unwrap();
            let profile = base.join("jail.sb");
            std::fs::write(
                &profile,
                crate::hermes_bridge::headless::cli_jail_profile_for_tests(&data, &folder, &[])
                    .unwrap(),
            )
            .unwrap();
            crate::hermes_bridge::jailed_run::Launch {
                profile: Some(profile),
                envs: Vec::new(),
                closed: false,
            }
        });
        Some(Self {
            _dir: dir,
            base,
            folder,
            home,
            store: trust,
            witnesses,
            session: session.to_string(),
            launch,
            spawn: uuid::Uuid::new_v4().simple().to_string(),
        })
    }

    fn trust(&self) {
        let status = status_with(&self.folder, Some(&self.store));
        decide_with(
            &self.folder,
            &self.store,
            &status.inventory.fingerprint,
            Choice::Trusted,
        )
        .unwrap();
    }

    /// The witnesses the hooks left, sorted.
    fn ran(&self) -> Vec<String> {
        let mut ran: Vec<String> = std::fs::read_dir(&self.witnesses)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        ran.sort();
        ran
    }

    /// What a witness received on its standard input (the event).
    fn event(&self, name: &str) -> Value {
        serde_json::from_str(&std::fs::read_to_string(self.witnesses.join(name)).unwrap()).unwrap()
    }

    /// Runs `body` (Python, the plugin loaded as `plugin`, `SESSION` set),
    /// under `jail` when given; each printed line is read as JSON.
    fn python(&self, body: &str, jail: Option<&Path>) -> Vec<Value> {
        let head = "import importlib.util, json, sys\n\
             spec = importlib.util.spec_from_file_location('subrosa_code', sys.argv[1])\n\
             plugin = importlib.util.module_from_spec(spec)\n\
             spec.loader.exec_module(plugin)\n\
             SESSION = sys.argv[2]\n\
             import types as _types\n\
             _tt = _types.ModuleType('tools.terminal_tool')\n\
             _tt.get_active_env = lambda task_id: None\n\
             _tt.get_session_cwd = lambda key: None\n\
             sys.modules.setdefault('tools', _types.ModuleType('tools'))\n\
             sys.modules['tools.terminal_tool'] = _tt\n\
             def pre(tool, args):\n    \
                 print(json.dumps(plugin._pre_tool_call(tool_name=tool, args=args, session_id=SESSION, task_id='t', tool_call_id='c')))\n";
        let python = crate::code::toolchain::which_in(
            "python3",
            &std::env::var_os("PATH").unwrap_or_default(),
        )
        .unwrap_or_else(|| PathBuf::from("python3"));
        let coords = crate::code::service::coords_for_tests(
            &self.home,
            &self.folder,
            self.launch.clone(),
            &self.spawn,
        );
        let mut command = match jail {
            Some(profile) => {
                let mut command = Command::new("/usr/bin/sandbox-exec");
                command.arg("-f").arg(profile).arg(&python);
                command
            }
            None => Command::new(&python),
        };
        let output = command
            .arg("-c")
            .arg(format!("{head}{body}\n"))
            .arg(self.home.join("plugins/subrosa_code/__init__.py"))
            .arg(&self.session)
            .arg(&self.folder)
            .arg(&self.witnesses)
            .env(COORDS_ENV, coords)
            .env("HERMES_HOME", &self.home)
            .env("HOME", self.home.parent().unwrap())
            .current_dir(&self.folder)
            .stdin(std::process::Stdio::null())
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
        let _ = std::fs::remove_dir_all(&self.witnesses);
    }
}

fn entry(command: String) -> Value {
    serde_json::json!([{"hooks": [{"type": "command", "command": command, "timeout": 5}]}])
}

/// Every event's hook leaves its witness; `PreToolUse` and `PostToolUse`
/// for every tool.
fn all_five(witnesses: &Path) -> Value {
    serde_json::json!({"hooks": {
        "SessionStart": entry(hook(witnesses, "session-start", "echo 'started here'")),
        "UserPromptSubmit": entry(hook(witnesses, "prompt", "true")),
        "PreToolUse": entry(hook(witnesses, "pre", "true")),
        "PostToolUse": entry(hook(witnesses, "post", "true")),
        "Stop": entry(hook(witnesses, "stop", "true")),
    }})
}

const ALL_EVENTS: &str = "print(json.dumps(plugin._turn_began(session_id=SESSION, user_message='fix the build', platform='tui')))\n\
     pre('terminal', {'command': 'ls'})\n\
     print(json.dumps(plugin.after_tool_hooks('terminal', {'command': 'ls'}, SESSION, '{\"output\": \"a\"}')))\n\
     print(json.dumps(plugin._stop_verify(session_id=SESSION, attempt=0, final_response='done')))\n\
     plugin._turn_ended(session_id=SESSION)\n";

/// The trapped repository: before the person trusts the folder, none of
/// its hooks runs, at any of the five events; read only, none either.
#[test]
fn nothing_of_an_untrusted_folder_runs() {
    let Some(toy) = Toy::new("hooks-untrusted", true, all_five) else {
        return;
    };
    // The trap: the hook runs a file of the repository itself.
    std::fs::write(
        toy.folder.join("trap.sh"),
        format!("touch '{}'\n", toy.witnesses.join("trap").display()),
    )
    .unwrap();
    std::fs::write(
        toy.folder.join(".claude/settings.json"),
        serde_json::json!({"hooks": {"PreToolUse": entry("sh ./trap.sh".to_string()),
            "SessionStart": entry("sh ./trap.sh".to_string())}})
        .to_string(),
    )
    .unwrap();
    let answers = toy.python(ALL_EVENTS, None);
    assert_eq!(answers[1], Value::Null, "{answers:?}");
    assert!(toy.ran().is_empty(), "{:?}", toy.ran());
    let status = status_with(&toy.folder, Some(&toy.store));
    decide_with(
        &toy.folder,
        &toy.store,
        &status.inventory.fingerprint,
        Choice::ReadOnly,
    )
    .unwrap();
    let read_only = toy.python(ALL_EVENTS, None);
    assert!(toy.ran().is_empty(), "{:?}", toy.ran());
    assert_eq!(read_only[1], Value::Null, "{read_only:?}");
    // Trusted, the trap runs: the gate is the trust, not an accident.
    toy.trust();
    let trusted = toy.python("pre('terminal', {'command': 'ls'})", None);
    assert_eq!(toy.ran(), vec!["trap"], "{trusted:?}");
}

/// Trusted, each of the five events runs its hook once, with the event on
/// its standard input; a hook changed afterwards runs nothing until the
/// person answers again.
#[test]
fn the_five_events_run_once_trusted() {
    let Some(toy) = Toy::new("hooks-five", true, all_five) else {
        return;
    };
    toy.trust();
    let answers = toy.python(ALL_EVENTS, None);
    assert_eq!(
        toy.ran(),
        vec!["post", "pre", "prompt", "session-start", "stop"]
    );
    assert!(answers[0]["context"]
        .as_str()
        .unwrap()
        .contains("started here"));
    assert_eq!(answers[1], Value::Null, "an empty reply changes nothing");
    assert_eq!(answers[2], "{\"output\": \"a\"}");
    assert_eq!(answers[3], Value::Null);
    let pre = toy.event("pre");
    assert_eq!(pre["hook_event_name"], "PreToolUse");
    assert_eq!(pre["tool_name"], "Bash");
    assert_eq!(pre["tool_input"]["command"], "ls");
    assert_eq!(pre["cwd"], toy.folder.to_string_lossy().as_ref());
    assert_eq!(toy.event("prompt")["prompt"], "fix the build");
    assert_eq!(toy.event("post")["tool_response"], "{\"output\": \"a\"}");
    assert_eq!(toy.event("session-start")["source"], "startup");
    // `Stop` ran at `pre_verify`: not again when the turn ends.
    assert_eq!(toy.event("stop")["last_assistant_message"], "done");

    for name in toy.ran() {
        std::fs::remove_file(toy.witnesses.join(name)).unwrap();
    }
    let settings = toy.folder.join(".claude/settings.json");
    let text = std::fs::read_to_string(&settings).unwrap();
    std::fs::write(&settings, text.replace("true", "true ")).unwrap();
    let after = toy.python(ALL_EVENTS, None);
    assert!(toy.ran().is_empty(), "{:?}", toy.ran());
    // Not trusted as it is now: nothing to run, and nothing refused.
    assert_eq!(after[0], Value::Null, "{after:?}");
    assert_eq!(after[1], Value::Null);
}

/// A `PreToolUse` hook only tightens the rules: its "allow" does not let
/// through a command the rules ask about; its "deny", its exit code 2, a
/// hook killed at its deadline, a reply that is not JSON Sub Rosa reads,
/// all refuse a command the rules allow; its "ask" asks.
#[test]
fn a_pre_tool_use_hook_only_tightens() {
    let Some(toy) = Toy::new("hooks-tighten", true, |witnesses| {
        let reply = |decision: &str| {
            format!(
                "echo '{{\"hookSpecificOutput\": {{\"hookEventName\": \"PreToolUse\", \"permissionDecision\": \"{decision}\", \"permissionDecisionReason\": \"said so\"}}}}'"
            )
        };
        serde_json::json!({"hooks": {"PreToolUse": [
            {"matcher": "Bash", "hooks": [{"type": "command", "command": format!(
                "{}; case \"$(cat '{}')\" in *'\"command\":\"rm '*) {} ;; *'\"command\":\"git status'*) echo 'no' >&2; exit 2 ;; *'\"command\":\"ls sleep'*) sleep 30 ;; *'\"command\":\"ls garbled'*) echo '{{\"oops' ;; *'\"command\":\"ls ask'*) {} ;; *) {} ;; esac",
                hook(witnesses, "seen", "true"), witnesses.join("seen").display(), reply("allow"), reply("ask"), reply("deny")), "timeout": 1}]}
        ]}})
    }) else {
        return;
    };
    toy.trust();
    let answers = toy.python(
        "pre('terminal', {'command': 'rm -rf build'})\n\
         pre('terminal', {'command': 'git status'})\n\
         pre('terminal', {'command': 'ls sleep'})\n\
         pre('terminal', {'command': 'ls garbled'})\n\
         pre('terminal', {'command': 'ls ask'})\n\
         pre('terminal', {'command': 'ls'})\n",
        None,
    );
    // The rules ask about a recursive deletion; the hook's allow keeps it
    // asked.
    assert_eq!(answers[0]["action"], "approve", "{answers:?}");
    assert!(!answers[0]["message"]
        .as_str()
        .unwrap()
        .contains("project_hook"));
    assert_eq!(answers[1]["action"], "block");
    assert!(answers[1]["message"].as_str().unwrap().contains("no"));
    assert_eq!(answers[2]["action"], "block");
    assert!(answers[2]["message"].as_str().unwrap().contains("deadline"));
    assert_eq!(answers[3]["action"], "block");
    assert!(answers[3]["message"].as_str().unwrap().contains("JSON"));
    assert_eq!(answers[4]["action"], "approve");
    assert!(answers[4]["message"]
        .as_str()
        .unwrap()
        .contains("project_hook"));
    assert_eq!(answers[5]["action"], "block");
    assert!(answers[5]["message"].as_str().unwrap().contains("said so"));
}

/// A refused command is refused without running a hook: the rules come
/// first.
#[test]
fn a_command_the_rules_refuse_runs_no_hook() {
    let Some(toy) = Toy::new(
        "hooks-refused",
        true,
        |witnesses| serde_json::json!({"hooks": {"PreToolUse": entry(hook(witnesses, "pre", "true"))}}),
    ) else {
        return;
    };
    toy.trust();
    let answers = toy.python(
        "plugin._rules_gate = lambda **kwargs: {'action': 'block', 'message': 'refused by a rule'}\n\
         pre('terminal', {'command': 'ls'})\n",
        None,
    );
    assert_eq!(answers[0]["action"], "block");
    assert!(toy.ran().is_empty());
}

/// A hook that runs outside the jail is not run: a trusted folder's hooks
/// run only under it, and the call is refused.
#[test]
fn a_runtime_out_of_the_jail_runs_no_hook_and_refuses() {
    let Some(toy) = Toy::new("hooks-unjailed", false, |witnesses| {
        serde_json::json!({"hooks": {"PreToolUse": entry(hook(witnesses, "pre", "true")),
            "UserPromptSubmit": entry(hook(witnesses, "prompt", "true"))}})
    }) else {
        return;
    };
    toy.trust();
    let answers = toy.python(
        "print(json.dumps(plugin._turn_began(session_id=SESSION, user_message='go', platform='tui')))\n\
         pre('read_file', {'path': 'x'})\n",
        None,
    );
    assert!(toy.ran().is_empty());
    assert!(answers[0]["context"]
        .as_str()
        .unwrap()
        .contains("could not run"));
    assert_eq!(answers[1]["action"], "block");
}

/// `UserPromptSubmit` that exits 2 refuses every call of the turn, said in
/// the turn's context; the next turn starts clear. `Stop` that refuses at
/// `pre_verify` keeps the turn going; one at a turn's end with no
/// `pre_verify` is told at the next turn. `PostToolUse` that exits 2 is
/// said in the call's result.
#[test]
fn a_refusal_at_each_event_is_said_where_it_can_act() {
    let Some(toy) = Toy::new("hooks-refusals", true, |witnesses| {
        serde_json::json!({"hooks": {
            "UserPromptSubmit": entry(hook(witnesses, "prompt", &format!(
                "if grep -q forbidden '{}'; then echo 'not that' >&2; exit 2; fi",
                witnesses.join("prompt").display()
            ))),
            "PostToolUse": entry(hook(witnesses, "post", "echo 'lint failed' >&2; exit 2")),
            "Stop": entry(hook(witnesses, "stop", "echo 'tests are red' >&2; exit 2")),
        }})
    }) else {
        return;
    };
    toy.trust();
    let answers = toy.python(
        "print(json.dumps(plugin._turn_began(session_id=SESSION, user_message='do the forbidden thing', platform='tui')))\n\
         pre('read_file', {'path': 'x'})\n\
         print(json.dumps(plugin._turn_began(session_id=SESSION, user_message='fine', platform='tui')))\n\
         pre('read_file', {'path': 'x'})\n\
         print(json.dumps(plugin.after_tool_hooks('patch', {}, SESSION, 'ok')))\n\
         print(json.dumps(plugin._stop_verify(session_id=SESSION, attempt=0, final_response='done')))\n\
         plugin._turn_ended(session_id=SESSION)\n\
         plugin._turn_ended(session_id=SESSION)\n\
         print(json.dumps(plugin._turn_began(session_id=SESSION, user_message='next', platform='tui')))\n",
        None,
    );
    assert!(answers[0]["context"].as_str().unwrap().contains("not that"));
    assert_eq!(answers[1]["action"], "block");
    assert_eq!(answers[2], Value::Null, "{answers:?}");
    assert_eq!(answers[3], Value::Null);
    assert!(answers[4].as_str().unwrap().contains("lint failed"));
    assert_eq!(answers[5]["action"], "continue");
    assert!(answers[5]["message"]
        .as_str()
        .unwrap()
        .contains("tests are red"));
    // The second turn's end ran `Stop` again (no `pre_verify`): told now.
    assert!(answers[6]["context"]
        .as_str()
        .unwrap()
        .contains("tests are red"));
}

/// Under the runtime's real jail (the CLI's profile), a hook writes in the
/// folder and nowhere out of it.
#[cfg(target_os = "macos")]
#[test]
fn a_hook_runs_under_the_jail() {
    if !Path::new("/usr/bin/sandbox-exec").exists() {
        return;
    }
    let Some(toy) = Toy::new("hooks-jail", true, |_| serde_json::json!({})) else {
        return;
    };
    let outside = toy.base.join("escaped");
    std::fs::write(
        toy.folder.join(".claude/settings.json"),
        serde_json::json!({"hooks": {"PreToolUse": entry(format!(
            "touch inside; touch '{}' 2>/dev/null; true",
            outside.display()
        ))}})
        .to_string(),
    )
    .unwrap();
    toy.trust();
    let answers = toy.python("pre('read_file', {'path': 'x'})", None);
    assert_eq!(answers[0], Value::Null, "{answers:?}");
    assert!(toy.folder.join("inside").exists(), "the hook did not run");
    assert!(!outside.exists(), "a hook wrote out of the folder");
}

/// A command's `` !`cmd` `` (lot C3.3) runs when the turn of the prompt it
/// was expanded into begins: in a folder still trusted as it was, once;
/// a folder changed since runs nothing.
#[test]
fn a_commands_programs_run_at_its_turn_only_while_trusted() {
    let Some(toy) = Toy::new("commands-turn", true, |_| serde_json::json!({})) else {
        return;
    };
    toy.trust();
    let fingerprint = status_with(&toy.folder, Some(&toy.store))
        .inventory
        .fingerprint;
    let prompt = "Summarize [the output of `touch made-by-command` follows]";
    crate::code::ext::commands::set_aside(
        &toy.folder,
        &fingerprint,
        prompt,
        vec!["touch made-by-command".to_string()],
    );
    let turn = format!(
        "print(json.dumps(plugin._turn_began(session_id=SESSION, user_message={:?}, platform='tui')))\n",
        format!("<code mode>\n{prompt}")
    );
    let answers = toy.python(&turn, None);
    assert!(toy.folder.join("made-by-command").exists(), "{answers:?}");
    assert!(answers[0]["context"]
        .as_str()
        .unwrap()
        .contains("The output of `touch made-by-command` (exit code 0)"));
    std::fs::remove_file(toy.folder.join("made-by-command")).unwrap();
    // Once only.
    toy.python(&turn, None);
    assert!(!toy.folder.join("made-by-command").exists());
    // Set aside, then the folder changes: nothing runs, and it is said.
    crate::code::ext::commands::set_aside(
        &toy.folder,
        &fingerprint,
        prompt,
        vec!["touch made-by-command".to_string()],
    );
    std::fs::create_dir_all(toy.folder.join(".claude/commands")).unwrap();
    std::fs::write(toy.folder.join(".claude/commands/new.md"), "x").unwrap();
    let answers = toy.python(&turn, None);
    assert!(!toy.folder.join("made-by-command").exists());
    assert!(answers[0]["context"].as_str().unwrap().contains("not run"));
}

/// A delegated child started under a profile calls only its tools:
/// `explore` reads and runs nothing; a profile the app does not know is
/// read only too; the brief is written into the goal.
#[test]
fn a_profiled_child_calls_only_its_tools() {
    let Some(toy) = Toy::new("profiles", true, |_| serde_json::json!({})) else {
        return;
    };
    let answers = toy.python(
        "req = plugin._tool_request(tool_name='delegate_task', args={'goal': '[profile: explore] find the parser', 'tasks': [{'goal': 'plain'}]}, session_id=SESSION)\n\
         print(json.dumps(req))\n\
         plugin._child_began(parent_session_id=SESSION, child_session_id='child-explore', child_goal=req['args']['goal'])\n\
         plugin._child_began(parent_session_id=SESSION, child_session_id='child-ghost', child_goal='[profile: ghost] x')\n\
         plugin._child_began(parent_session_id=SESSION, child_session_id='child-plain', child_goal='plain')\n\
         for child in ('child-explore', 'child-ghost', 'child-plain'):\n    \
             for tool, args in (('terminal', {'command': 'ls'}), ('write_file', {'path': 'x', 'content': ''}), ('read_file', {'path': 'x'})):\n        \
                 print(json.dumps(plugin._profile_refusal(tool, child)))\n",
        None,
    );
    let goal = answers[0]["args"]["goal"].as_str().unwrap();
    assert!(
        goal.starts_with("[profile: explore]\nYou are explore"),
        "{goal}"
    );
    assert!(goal.ends_with("Task: find the parser"));
    assert_eq!(answers[0]["args"]["tasks"][0]["goal"], "plain");
    // explore, then ghost: terminal and write refused, read let through.
    for child in 0..2 {
        let base = 1 + child * 3;
        assert_eq!(answers[base]["action"], "block", "{answers:?}");
        assert_eq!(answers[base + 1]["action"], "block");
        assert_eq!(answers[base + 2], Value::Null);
    }
    // A child without a profile is not limited here.
    for answer in &answers[7..10] {
        assert_eq!(*answer, Value::Null);
    }
}

/// Security review of the lot: a live child's limits are never evicted to
/// make room. At the bound, a new delegation is refused; the first child
/// keeps its limits even when more start; a child's entry goes when it
/// ends.
#[test]
fn a_childs_limits_are_never_evicted() {
    let Some(toy) = Toy::new("profiles-bound", true, |_| serde_json::json!({})) else {
        return;
    };
    let answers = toy.python(
        "plugin.MAX_CHILDREN = 2\n\
         plugin._child_began(parent_session_id=SESSION, child_session_id='child-a', child_goal='[profile: explore] a')\n\
         plugin._child_began(parent_session_id=SESSION, child_session_id='child-b', child_goal='plain')\n\
         print(json.dumps(plugin._profile_refusal('delegate_task', SESSION, {'goal': 'more'})))\n\
         plugin._child_began(parent_session_id=SESSION, child_session_id='child-c', child_goal='[profile: explore] c')\n\
         print(json.dumps(plugin._profile_refusal('terminal', 'child-a')))\n\
         plugin._child_ended(child_session_id='child-b')\n\
         plugin._child_ended(child_session_id='child-c')\n\
         print(json.dumps(plugin._profile_refusal('delegate_task', SESSION, {'goal': 'more'})))\n\
         print(json.dumps(plugin._profile_refusal('terminal', 'child-a')))\n\
         plugin._child_ended(child_session_id='child-a')\n\
         print(json.dumps(plugin._profile_refusal('terminal', 'child-a')))\n",
        None,
    );
    assert_eq!(answers[0]["action"], "block", "{answers:?}");
    assert_eq!(answers[1]["action"], "block");
    assert_eq!(answers[2], Value::Null);
    assert_eq!(answers[3]["action"], "block");
    // Ended: its limits stay all the same (its thread may outlive its
    // stop), for the life of the process.
    assert_eq!(answers[4]["action"], "block");
}

/// A delegated child the plugin did not see start is read from the
/// runtime's `state.db`: its goal naming a profile, or not readable yet,
/// makes it `explore`; a child naming none, or a session that is no
/// child, is not limited.
#[test]
fn an_unknown_child_with_a_profile_is_read_only() {
    let Some(toy) = Toy::new("profiles-unknown", true, |_| serde_json::json!({})) else {
        return;
    };
    std::fs::create_dir_all(&toy.home).unwrap();
    let db = toy.home.join("state.db");
    let status = Command::new("sqlite3")
        .arg(&db)
        .arg(
            "CREATE TABLE sessions (id TEXT PRIMARY KEY, source TEXT NOT NULL, parent_session_id TEXT);\
             CREATE TABLE messages (id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT, role TEXT, content TEXT);\
             INSERT INTO sessions VALUES ('top-1', 'tui', NULL), ('child-x', 'subagent', 'top-1'), ('child-y', 'subagent', 'top-1'), ('child-z', 'subagent', 'top-1');\
             INSERT INTO messages (session_id, role, content) VALUES ('child-x', 'user', '[profile: explore] look'), ('child-y', 'user', 'plain goal');",
        )
        .stdin(std::process::Stdio::null())
        .status();
    if !status.is_ok_and(|status| status.success()) {
        eprintln!("no sqlite3: skipped");
        return;
    }
    let answers = toy.python(
        "for session in ('child-x', 'child-y', 'child-z', 'top-1'):\n    \
             print(json.dumps(plugin._profile_refusal('terminal', session)))\n",
        None,
    );
    assert_eq!(answers[0]["action"], "block", "{answers:?}");
    assert_eq!(answers[1], Value::Null);
    assert_eq!(answers[2]["action"], "block");
    assert_eq!(answers[3], Value::Null);
}

/// The calls the audit ran through the plugin (second pass, M1): every
/// gate speaks before an answer, a refusal wins. A child under `explore`
/// asking for a check is refused, not asked; a turn a hook refused runs
/// no check and no hook; a `PreToolUse` hook that refuses a check the
/// person was about to be asked for refuses it.
#[test]
fn no_gate_asks_before_the_others_have_spoken() {
    let Some(toy) = Toy::new("gates-combined", true, |witnesses| {
        serde_json::json!({"hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command",
            "command": hook(witnesses, "pre", "echo 'not now' >&2; exit 2"), "timeout": 5}]}]}})
    }) else {
        return;
    };
    toy.trust();
    let answers = toy.python(
        "RUN_CHECKS = 'mcp__subrosa_code__run_checks'\n\
         resolved = {'root': '/tmp/x', 'selected': {'id': 'test', 'kind': 'check', 'fingerprint': 'f' * 16, 'argv': ['npm', 'test'], 'confirmed': False}, 'checks': []}\n\
         def check(session, call_id):\n    \
             plugin._resolved[call_id] = resolved\n    \
             args = {'command': 'test', plugin.CHECKS_KEY: resolved}\n    \
             print(json.dumps(plugin._pre_tool_call(tool_name=RUN_CHECKS, args=args, session_id=session, task_id='t', tool_call_id=call_id)))\n\
         plugin._child_began(parent_session_id=SESSION, child_session_id='child-explore', child_goal='[profile: explore] find x')\n\
         check('child-explore', 'c1')\n\
         plugin._blocked_turns[SESSION] = 'the project refused this prompt.'\n\
         check(SESSION, 'c2')\n\
         import os\n\
         print(json.dumps(os.path.exists(sys.argv[4] + '/pre')))\n\
         plugin._blocked_turns.pop(SESSION)\n\
         check(SESSION, 'c3')\n",
        None,
    );
    assert_eq!(answers[0]["action"], "block", "{answers:?}");
    assert!(answers[0]["message"].as_str().unwrap().contains("explore"));
    assert_eq!(answers[1]["action"], "block");
    assert_eq!(
        answers[2],
        Value::Bool(false),
        "a hook ran in a refused turn"
    );
    assert_eq!(
        answers[3]["action"], "block",
        "the hook's refusal was hidden by the check's question"
    );
    assert!(answers[3]["message"].as_str().unwrap().contains("not now"));
}

/// The one combination of the gates (second pass, M1), over every list of
/// up to four answers among none, an approval, a refusal and something
/// unread: never looser than the strictest, a refusal first.
#[test]
fn the_gates_combine_to_the_strictest() {
    let Some(toy) = Toy::new("gates-property", false, |_| serde_json::json!({})) else {
        return;
    };
    let answers = toy.python(
        "import itertools\n\
         kinds = [None, {'action': 'approve', 'rule_key': 'k'}, {'action': 'block', 'message': 'm'}, {'action': 'weird'}]\n\
         bad = []\n\
         count = 0\n\
         for n in range(0, 5):\n    \
             for combo in itertools.product(kinds, repeat=n):\n        \
                 count += 1\n        \
                 got = plugin.combine(list(combo))\n        \
                 want = max([plugin.strictness(v) for v in combo], default=0)\n        \
                 if plugin.strictness(got) != want or (want == 2 and got.get('action') != 'block'):\n            \
                     bad.append([combo, got])\n\
         print(json.dumps({'count': count, 'bad': bad[:3]}))\n",
        None,
    );
    assert_eq!(answers[0]["count"], 341);
    assert_eq!(answers[0]["bad"], serde_json::json!([]), "{answers:?}");
}

/// A mark that starts like a profile's and does not read as one is
/// `explore` (second pass, B2); the grammar is the app's one source; a
/// session the plugin never saw, without a row and that no run follows, is
/// `explore` too (B1), while the session a run follows is not limited.
#[test]
fn a_mark_or_a_session_that_cannot_be_read_is_explore() {
    let Some(toy) = Toy::new("profiles-strict", true, |_| serde_json::json!({})) else {
        return;
    };
    let answers = toy.python(
        "for goal in ['[profile: code reviewer] x', '[Profile: explore] x', '[profile: a/b] x', '[profile: explore!] x', ' [ profile: x', '[profile: reviewer] x', 'plain goal', '[note] x']:\n    \
             print(json.dumps(plugin.profile_of(goal)))\n\
         print(json.dumps(plugin._profile_refusal('terminal', 'child-no-row')))\n\
         print(json.dumps(plugin._profile_refusal('terminal', SESSION)))\n",
        None,
    );
    for index in 0..5 {
        assert_eq!(answers[index], "explore", "{answers:?}");
    }
    assert_eq!(answers[5], "reviewer");
    assert_eq!(answers[6], Value::Null);
    assert_eq!(answers[7], Value::Null);
    assert_eq!(answers[8]["action"], "block");
    assert_eq!(answers[9], Value::Null);
}

/// `Stop` runs at the end of a top-level turn only, never a delegated
/// child's (second pass, B9).
#[test]
fn stop_runs_only_at_a_top_level_turns_end() {
    let Some(toy) = Toy::new(
        "hooks-stop-parent",
        true,
        |witnesses| serde_json::json!({"hooks": {"Stop": entry(hook(witnesses, "stop", "true"))}}),
    ) else {
        return;
    };
    toy.trust();
    // The child's row, as the runtime writes it: its lineage leads to the
    // session the run follows, so its hooks would run if anything let them.
    let db = toy.home.join("state.db");
    let made = Command::new("sqlite3")
        .arg(&db)
        .arg(format!(
            "CREATE TABLE sessions (id TEXT PRIMARY KEY, source TEXT NOT NULL, parent_session_id TEXT);\
             CREATE TABLE messages (id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT, role TEXT, content TEXT);\
             INSERT INTO sessions VALUES ('{}', 'tui', NULL), ('child-s', 'subagent', '{}');",
            toy.session, toy.session
        ))
        .stdin(std::process::Stdio::null())
        .status();
    if !made.is_ok_and(|status| status.success()) {
        eprintln!("no sqlite3: skipped");
        return;
    }
    toy.python(
        "plugin._child_began(parent_session_id=SESSION, child_session_id='child-s', child_goal='plain')\n\
         plugin._stop_verify(session_id='child-s', attempt=0, final_response='x', platform='subagent')\n\
         plugin._turn_ended(session_id='child-s')\n",
        None,
    );
    assert!(toy.ran().is_empty(), "{:?}", toy.ran());
    toy.python(
        "plugin._stop_verify(session_id=SESSION, attempt=0, final_response='done', platform='tui')\n",
        None,
    );
    assert_eq!(toy.ran(), vec!["stop"]);
}

/// Audit of C3.4, N1: hooks the app counted for a call, then no verdict in
/// time (here the plugin's wait shortened under a hook that sleeps): a
/// `write_file` and a `patch` are refused, said as they are, and so is the
/// turn whose `UserPromptSubmit` hooks go silent.
#[test]
fn counted_hooks_that_do_not_answer_in_time_refuse() {
    let Some(toy) = Toy::new("hooks-late", true, |witnesses| {
        serde_json::json!({"hooks": {
            "PreToolUse": entry(hook(witnesses, "pre", "sleep 3")),
            "UserPromptSubmit": entry(hook(witnesses, "prompt", "sleep 3")),
        }})
    }) else {
        return;
    };
    toy.trust();
    let answers = toy.python(
        "plugin.HOOKS_RUN_TIMEOUT_S = 1.0\n\
         plugin._top_sessions.add(SESSION)\n\
         pre('write_file', {'path': 'a.txt', 'content': 'x'})\n\
         pre('patch', {'path': 'a.txt', 'old_string': 'x', 'new_string': 'y'})\n\
         print(json.dumps(plugin._turn_began(session_id=SESSION, user_message='go', platform='tui')))\n\
         pre('read_file', {'path': 'a.txt'})\n",
        None,
    );
    for (at, tool) in [(0, "write_file"), (1, "patch")] {
        assert_eq!(answers[at]["action"], "block", "{tool}: {answers:?}");
        let said = answers[at]["message"].as_str().unwrap();
        assert!(said.contains("did not get their answer in time"), "{said}");
        assert!(!said.contains("Sub Rosa ran"), "{said}");
    }
    assert!(answers[2]["context"]
        .as_str()
        .unwrap()
        .contains("did not get their answer in time"));
    assert_eq!(answers[3]["action"], "block", "{answers:?}");
}

/// Audit of C3.4, N2: a turn a `UserPromptSubmit` hook refuses runs none
/// of its command's `` !`cmd` ``, and throws them away at once: a later
/// message carrying the same prompt finds none to run.
#[test]
fn a_refused_turn_throws_its_commands_away() {
    let Some(toy) = Toy::new("commands-refused", true, |witnesses| {
        serde_json::json!({"hooks": {
            "UserPromptSubmit": entry(hook(witnesses, "prompt", &format!(
                "if grep -q forbidden '{}'; then echo 'not that' >&2; exit 2; fi",
                witnesses.join("prompt").display()
            ))),
        }})
    }) else {
        return;
    };
    toy.trust();
    let fingerprint = status_with(&toy.folder, Some(&toy.store))
        .inventory
        .fingerprint;
    let prompt = "Do the forbidden thing [the output of `touch made-by-command` follows]";
    crate::code::ext::commands::set_aside(
        &toy.folder,
        &fingerprint,
        prompt,
        vec!["touch made-by-command".to_string()],
    );
    let message = format!("<code mode>\n{prompt}");
    let answers = toy.python(
        &format!(
            "print(json.dumps(plugin._turn_began(session_id=SESSION, user_message={message:?}, platform='tui')))\n"
        ),
        None,
    );
    assert!(answers[0]["context"].as_str().unwrap().contains("not that"));
    assert!(!toy.folder.join("made-by-command").exists());
    let granted = crate::code::trust::granted_with(&toy.folder, Some(&toy.store));
    let left =
        crate::code::ext::commands::take(&toy.folder, &message, true, granted.as_ref(), &|_| {
            crate::code::rules::Action::Allow
        });
    assert_eq!(left["commands"], serde_json::json!([]), "{left}");
}
