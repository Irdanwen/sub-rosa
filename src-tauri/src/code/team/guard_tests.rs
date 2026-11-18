//! The role guard alone (lot C7.1): standings and judgements, each test on
//! ids of its own (the registry is the process's).

use std::collections::BTreeMap;

use serde_json::json;

use super::*;
use crate::code::rules::Ask;

fn unique(name: &str) -> String {
    format!("{name}-{}", uuid::Uuid::new_v4().simple())
}

fn roster(composition: &str) -> Roster {
    roles()
        .unwrap()
        .roster(composition, &BTreeMap::new(), &[])
        .unwrap()
}

fn ask(session: &str, tool: &str, extra: serde_json::Value) -> Ask {
    let mut value = json!({"session_id": session, "tool_name": tool});
    if let (Some(base), Some(more)) = (value.as_object_mut(), extra.as_object()) {
        for (key, item) in more {
            base.insert(key.clone(), item.clone());
        }
    }
    serde_json::from_value(value).unwrap()
}

fn refused(standing: &Standing, ask: &Ask) -> bool {
    judge(standing, ask, None).is_some_and(|answer| answer["action"] == "deny")
}

#[test]
fn a_session_no_team_knows_is_solo() {
    let standing = standing(Some(&unique("spawn")), &unique("s"), &[unique("run")]);
    assert_eq!(standing, Standing::Solo);
    assert!(judge(&standing, &ask("s", "terminal", json!({})), None).is_none());
}

#[test]
fn a_bound_session_has_its_role_through_its_own_spawn_only() {
    let (spawn, other, session, run) =
        (unique("spawn"), unique("spawn"), unique("s"), unique("run"));
    let binding = bind(&spawn, &session, "lead", &run, &roster("confidential")).unwrap();
    assert_eq!(binding.model, "zai-org-glm-5-2");
    assert_eq!(
        standing(Some(&spawn), &session, &[]),
        Standing::Bound(binding)
    );
    // Through another runtime's token, or the service's own: the strictest.
    assert_eq!(standing(Some(&other), &session, &[]), Standing::Strictest);
    assert_eq!(standing(None, &session, &[]), Standing::Strictest);
}

#[test]
fn an_unbound_session_of_a_team_is_the_strictest_never_the_widest() {
    let (spawn, run) = (unique("spawn"), unique("run"));
    mark_spawn(&spawn);
    mark_run(&run);
    // A session the agent opened on the team's runtime.
    let stranger = standing(Some(&spawn), &unique("s"), &[]);
    assert_eq!(stranger, Standing::Strictest);
    // A child or a continuation the team's run follows through its lineage.
    let child = standing(
        Some(&unique("spawn")),
        &unique("s"),
        std::slice::from_ref(&run),
    );
    assert_eq!(child, Standing::Strictest);
    for tool in super::super::roles::KNOWN_TOOLS {
        assert!(refused(&stranger, &ask("x", tool, json!({}))), "{tool}");
        assert!(refused(&child, &ask("x", tool, json!({}))), "{tool}");
    }
    let answer = judge(&stranger, &ask("x", "read_file", json!({})), None).unwrap();
    assert!(
        answer["message"].as_str().unwrap().contains("no role"),
        "{answer}"
    );
}

#[test]
fn a_role_refuses_every_tool_off_its_list() {
    let (spawn, run) = (unique("spawn"), unique("run"));
    let roster = roster("power");
    let lead = unique("lead");
    let builder = unique("builder");
    let author = unique("author");
    bind(&spawn, &lead, "lead", &run, &roster).unwrap();
    bind(&spawn, &builder, "builder", &run, &roster).unwrap();
    bind(&spawn, &author, "check_author", &run, &roster).unwrap();
    let all = roles().unwrap();
    for (session, role) in [
        (&lead, "lead"),
        (&builder, "builder"),
        (&author, "check_author"),
    ] {
        let standing = standing(Some(&spawn), session, &[]);
        let role = all.role(role).unwrap();
        for tool in super::super::roles::KNOWN_TOOLS.iter().chain(
            [
                "memory",
                "delegate_task",
                "browser_navigate",
                "mcp_subrosa_code_symbols",
            ]
            .iter(),
        ) {
            let denied = refused(&standing, &ask(session, tool, json!({})));
            if !role.allows(tool) {
                assert!(denied, "{} may not call {tool}", role.id);
            } else if role.mode == RoleMode::Build {
                assert!(!denied, "{} may call {tool}", role.id);
            }
        }
    }
    // Refusals are journalled, without the call's arguments.
    assert!(refusals().iter().any(|refusal| refusal.session == lead
        && refusal.tool == "terminal"
        && refusal.reason == "tool"));
}

#[test]
fn the_lead_writes_only_its_plan() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    let (spawn, run, lead) = (unique("spawn"), unique("run"), unique("lead"));
    bind(&spawn, &lead, "lead", &run, &roster("confidential")).unwrap();
    let standing = standing(Some(&spawn), &lead, &[]);
    let plan = root.join(".subrosa/plan.md").to_string_lossy().into_owned();
    let other = root.join("src/main.rs").to_string_lossy().into_owned();
    let write = |path: &str| ask(&lead, "write_file", json!({"paths": [path]}));
    assert!(judge(&standing, &write(&plan), Some(&root)).is_none());
    let answer = judge(&standing, &write(&other), Some(&root)).unwrap();
    assert_eq!(answer["action"], "deny");
    assert_eq!(answer["role"], "lead");
    // Without its folder, not even the plan.
    assert!(judge(&standing, &write(&plan), None).is_some());
    // A V4A patch, even on the plan.
    let patch = ask(
        &lead,
        "patch",
        json!({"paths": [plan], "patch_mode": "patch"}),
    );
    assert!(judge(&standing, &patch, Some(&root)).is_some());
}

#[test]
fn a_session_on_another_family_than_its_role_is_refused() {
    let (spawn, run, builder) = (unique("spawn"), unique("run"), unique("builder"));
    bind(&spawn, &builder, "builder", &run, &roster("confidential")).unwrap();
    let standing = standing(Some(&spawn), &builder, &[]);
    let on = |model: &str| ask(&builder, "read_file", json!({"model": model}));
    assert!(judge(&standing, &on("kimi-k2-7-code"), None).is_none());
    let answer = judge(&standing, &on("grok-build-0-1"), None).unwrap();
    assert!(answer["message"]
        .as_str()
        .unwrap()
        .contains("fixed when the session was created"));
}

#[test]
fn a_session_keeps_the_role_it_was_given() {
    let (spawn, run, session) = (unique("spawn"), unique("run"), unique("s"));
    let roster = roster("power");
    bind(&spawn, &session, "lead", &run, &roster).unwrap();
    // The same binding again is harmless; anything else is refused.
    bind(&spawn, &session, "lead", &run, &roster).unwrap();
    assert_eq!(
        bind(&spawn, &session, "builder", &run, &roster)
            .unwrap_err()
            .code,
        "code_team_session_bound"
    );
    assert!(bind(&unique("spawn"), &session, "lead", &run, &roster).is_err());
    // Council seats have no session, and empty ids are refused.
    assert!(bind(&spawn, &unique("s"), "verdict", &run, &roster).is_err());
    assert!(bind(&spawn, "", "lead", &run, &roster).is_err());
    assert!(bind("", &unique("s"), "lead", &run, &roster).is_err());
}

#[test]
fn the_model_is_fixed_at_session_create() {
    let roster = roster("power");
    let params = session_create_params(
        &roster,
        "check_author",
        "Checks",
        std::path::Path::new("/p"),
    )
    .unwrap();
    assert_eq!(params["model"], "openai-gpt-53-codex");
    assert!(session_create_params(&roster, "verdict", "x", std::path::Path::new("/p")).is_err());
}

#[test]
fn a_finished_team_forgets_its_roles_but_its_runtime_stays_strict() {
    let (spawn, run, session) = (unique("spawn"), unique("run"), unique("s"));
    bind(&spawn, &session, "builder", &run, &roster("power")).unwrap();
    forget_run(&run);
    assert_eq!(
        standing(Some(&spawn), &session, &[run]),
        Standing::Strictest
    );
}

#[test]
fn a_team_session_no_run_follows_is_refused() {
    let team = Standing::Strictest;
    assert!(unfollowed(&team, &ask("s", "read_file", json!({}))).is_some());
    assert!(unfollowed(&Standing::Solo, &ask("s", "read_file", json!({}))).is_none());
}
