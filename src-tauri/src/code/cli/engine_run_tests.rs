//! The engine run's own pieces (the audit's M2): its environment, the mode
//! it stops on, its watch's arguments. The whole run, against a fake ACP
//! agent, is `tests/code_acp_cli.rs`.

use super::*;
use serde_json::json;

fn grant() -> Vec<(&'static str, String)> {
    vec![
        ("ANTHROPIC_BASE_URL", "http://127.0.0.1:1".to_string()),
        ("ANTHROPIC_AUTH_TOKEN", "run-token".to_string()),
    ]
}

/// The audit's A4: every switch of its own traffic and of the tools off
/// its list reaches the engine, by name and value.
#[test]
fn the_engine_gets_every_switch_and_its_own_folders() {
    let env = engine_env(&grant(), 64_000, Path::new("/d/run_1"));
    let has = |name: &str, value: &str| env.iter().any(|(n, v)| n == name && v == value);
    for (name, value) in acp::settings::TRAFFIC_OFF
        .iter()
        .chain(acp::settings::TOOLS_OFF)
    {
        assert!(has(name, value), "{name}={value}");
    }
    for name in [
        "DISABLE_TELEMETRY",
        "DISABLE_ERROR_REPORTING",
        "DISABLE_AUTOUPDATER",
        "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC",
        "CLAUDE_CODE_DISABLE_CRON",
    ] {
        assert!(has(name, "1"), "{name}");
    }
    assert!(has("CLAUDE_CODE_MAX_OUTPUT_TOKENS", "64000"));
    assert!(has("CLAUDE_CONFIG_DIR", "/d/run_1"));
    assert!(has("CLAUDE_CODE_TMPDIR", "/d/run_1/tmp"));
    assert!(has("ANTHROPIC_AUTH_TOKEN", "run-token"));
}

/// No credential name of the person's, whatever the grant held.
#[test]
fn the_engine_never_gets_a_credential_name() {
    let mut grant = grant();
    grant.push(("ANTHROPIC_API_KEY", "x".to_string()));
    grant.push(("CLAUDE_CODE_OAUTH_TOKEN", "y".to_string()));
    let env = engine_env(&grant, 0, Path::new("/d"));
    for never in acp::settings::NEVER_PASSED {
        assert!(!env.iter().any(|(name, _)| name == never), "{never}");
    }
    assert!(!env
        .iter()
        .any(|(name, _)| name == "CLAUDE_CODE_MAX_OUTPUT_TOKENS"));
}

/// The audit's A1 and M1: a mode update to anything but the session's
/// mode stops the run; to that mode, it goes on.
#[test]
fn a_mode_update_off_the_default_stops_the_run() {
    let update =
        |mode: &str| json!({"sessionUpdate": "current_mode_update", "currentModeId": mode});
    assert!(mode_refused(&update("bypassPermissions"))
        .unwrap()
        .contains("bypassPermissions"));
    for mode in ["acceptEdits", "plan", "auto", "dontAsk", "something"] {
        assert!(mode_refused(&update(mode)).is_some(), "{mode}");
    }
    assert_eq!(mode_refused(&update("default")), None);
    // A mode update that says no mode is refused, never read as default.
    assert!(mode_refused(&json!({"sessionUpdate": "current_mode_update"})).is_some());
    // Other updates are not about the mode.
    assert_eq!(
        mode_refused(&json!({"sessionUpdate": "agent_message_chunk", "content": {"text": "plan"}})),
        None
    );
}

/// The watch takes a run's mark and nothing else.
#[test]
fn the_watch_takes_a_mark_and_a_folder() {
    assert_eq!(watch_main(&[]), super::super::run::EXIT_USAGE);
    assert_eq!(
        watch_main(&["../x".to_string(), "/d".to_string()]),
        super::super::run::EXIT_USAGE
    );
    assert_eq!(
        watch_main(&["jail-1;rm".to_string(), "/d".to_string()]),
        super::super::run::EXIT_USAGE
    );
}

/// Lot C4.4: each engine of a run has its own name, records and log; the
/// watch takes a name from the closed list only.
#[test]
fn each_engine_has_its_own_name_and_the_watch_takes_a_known_one() {
    assert_eq!(Flavor::of(Engine::Hermes), None);
    assert_eq!(Flavor::of(Engine::ClaudeCode), Some(Flavor::ClaudeCode));
    assert_eq!(Flavor::of(Engine::Opencode), Some(Flavor::Opencode));
    assert_eq!(Flavor::ClaudeCode.name(), "claude-code");
    assert_eq!(Flavor::Opencode.name(), "opencode");
    assert_eq!(Flavor::Opencode.engine(), Engine::Opencode);
    assert_eq!(engine_record("opencode"), "opencode.pid");
    assert_eq!(engine_mark_record("opencode"), "opencode.mark");
    // A name off the list is a usage error, before any wait or sweep.
    assert_eq!(
        watch_main(&[
            "jail-1".to_string(),
            "/d".to_string(),
            "../evil".to_string()
        ]),
        super::super::run::EXIT_USAGE
    );
}

/// Lot C7.1, the audit's M2: the code rules an ACP engine's call is judged
/// by (`judge`, through `rules_answer`) carry the team's role. An engine
/// cannot prove which runtime asks, so a team session there is refused,
/// even one bound to the builder, while a Solo session is ruled as before.
#[tokio::test]
async fn an_engines_call_from_a_team_session_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let home = std::path::PathBuf::from("/");
    let permission::Classified::Ruled(call) =
        permission::classify(Some("Bash"), &json!({"command": "ls"}), &root, &home)
    else {
        panic!("a shell call is ruled");
    };
    let roster = crate::code::team::guard::roles()
        .unwrap()
        .roster(
            "power",
            &Default::default(),
            &crate::code::team::roles::Catalog::default(),
        )
        .unwrap();
    let unique = |name: &str| format!("{name}-{}", uuid::Uuid::new_v4().simple());
    for role in ["builder", "lead"] {
        let session = unique(role);
        crate::code::team::guard::bind(&unique("spawn"), &session, role, &unique("run"), &roster)
            .unwrap();
        let ask = permission::ask_of(&call, &session, &root, "kimi-k2-7-code");
        let answer = rules_answer(ask, root.clone()).await.unwrap();
        assert_eq!(
            permission::action_of(&answer),
            Action::Deny,
            "{role}: {answer}"
        );
        assert!(
            answer["message"]
                .as_str()
                .unwrap()
                .contains("cannot carry a team session"),
            "{answer}"
        );
    }
    let solo = permission::ask_of(&call, &unique("solo"), &root, "kimi-k2-7-code");
    let answer = rules_answer(solo, root.clone()).await.unwrap();
    assert_ne!(answer["reason"], "role", "{answer}");
}

/// No watch on Windows (lot X1): starting one is an error that says so,
/// and the hidden command fails, never a watch that would not hold.
#[cfg(windows)]
#[test]
fn the_watch_is_refused_on_windows() {
    let data = tempfile::tempdir().unwrap();
    let error = start_watch(data.path(), "jail-x1", engine_proc::CLAUDE_CODE)
        .expect_err("no watch on Windows");
    assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
    let args = ["jail-x1".to_string(), data.path().display().to_string()];
    assert_eq!(watch_main(&args), super::super::run::EXIT_FAILED);
}
