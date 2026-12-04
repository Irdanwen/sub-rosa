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
        .roster(
            composition,
            &BTreeMap::new(),
            &crate::code::team::roles::Catalog::default(),
        )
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

/// A call `tool` of a role as its session would send it: its own model, a
/// write on the plan for the file tools, `patch` replacing text.
fn own_call(session: &str, tool: &str, model: &str, plan: &str) -> Ask {
    let mut extra = json!({"model": model});
    if tool == "write_file" || tool == "patch" {
        extra["paths"] = json!([plan]);
        extra["patch_mode"] = json!("replace");
    }
    ask(session, tool, extra)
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
fn every_tool_a_role_allows_passes_and_every_other_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    let plan = root.join(".subrosa/plan.md").to_string_lossy().into_owned();
    let spawn = unique("spawn");
    let run = unique("run");
    let roster = roster("power");
    let all = roles().unwrap();
    for role in all.roles.iter().filter(|role| role.session) {
        let session = unique(&role.id);
        bind(&spawn, &session, &role.id, &run, &roster).unwrap();
        let model = roster.model_of(&role.id).unwrap();
        let standing = standing(Some(&spawn), &session, &[]);
        for tool in super::super::roles::KNOWN_TOOLS.iter().chain(
            [
                "memory",
                "delegate_task",
                "browser_navigate",
                "mcp_subrosa_code_symbols",
                "",
            ]
            .iter(),
        ) {
            let answer = judge(
                &standing,
                &own_call(&session, tool, model, &plan),
                Some(&root),
            );
            if role.allows(tool) {
                // A Plan role and a Build role alike (the audit's B1).
                assert!(answer.is_none(), "{} may call {tool}: {answer:?}", role.id);
            } else {
                assert!(
                    answer.is_some_and(|answer| answer["action"] == "deny"),
                    "{} may not call {tool}",
                    role.id
                );
            }
        }
    }
    // Refusals are journalled, without the call's arguments.
    assert!(refusals()
        .iter()
        .any(|refusal| refusal.tool == "terminal" && refusal.reason == "tool"));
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
    let write = |path: &str| {
        ask(
            &lead,
            "write_file",
            json!({"paths": [path], "model": "zai-org-glm-5-2"}),
        )
    };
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
        json!({"paths": [plan], "patch_mode": "patch", "model": "zai-org-glm-5-2"}),
    );
    assert!(judge(&standing, &patch, Some(&root)).is_some());
}

#[test]
fn a_session_answering_off_its_family_or_unreported_is_refused() {
    let (spawn, run, builder) = (unique("spawn"), unique("run"), unique("builder"));
    bind(&spawn, &builder, "builder", &run, &roster("confidential")).unwrap();
    let standing = standing(Some(&spawn), &builder, &[]);
    let on = |model: serde_json::Value| ask(&builder, "read_file", json!({"model": model}));
    // Its own family, under its id or a provider's prefix, or another
    // model of its weights.
    for model in [
        "kimi-k2-7-code",
        "provider/kimi-k2-7-code",
        "e2ee-kimi-k2-6",
    ] {
        assert!(
            judge(&standing, &on(json!(model)), None).is_none(),
            "{model}"
        );
    }
    // Another family, a model nobody placed, none reported (the audit's B2).
    for model in [
        json!("grok-build-0-1"),
        json!("kimi-k9-unknown"),
        json!("  "),
        serde_json::Value::Null,
    ] {
        let answer = judge(&standing, &on(model.clone()), None).unwrap();
        assert!(
            answer["message"]
                .as_str()
                .unwrap()
                .contains("fixed when the session was created"),
            "{model}: {answer}"
        );
    }
}

#[test]
fn a_role_is_never_read_from_what_the_plugin_sends() {
    // The fields the plugin really transmits (the audit's M5): a role's
    // name, a bound session's id, in each of them.
    let (spawn, run, builder) = (unique("spawn"), unique("run"), unique("builder"));
    let roster = roster("power");
    bind(&spawn, &builder, "builder", &run, &roster).unwrap();
    let lead = unique("lead");
    bind(&spawn, &lead, "lead", &run, &roster).unwrap();
    let forged = |session: &str, tool: &str| {
        ask(
            session,
            tool,
            json!({
                "workdir": "builder",
                "cwd": builder,
                "command": "builder",
                "text": "builder",
                "paths": ["builder", builder],
                "lineage": [builder],
                "process_command": "builder",
                "target": "builder",
                "patch_mode": "builder",
                "model": "builder",
            }),
        )
    };
    let stranger = unique("stranger");
    let unbound = standing(Some(&spawn), &stranger, &[]);
    for tool in [
        "terminal",
        "write_file",
        "execute_code",
        "read_file",
        "todo",
    ] {
        let answer = judge(&unbound, &forged(&stranger, tool), None).unwrap();
        assert!(
            answer["message"].as_str().unwrap().contains("no role"),
            "{tool}: {answer}"
        );
    }
    // The lead stays the lead (and its unknown "model" refuses on its own).
    let lead_standing = standing(Some(&spawn), &lead, &[]);
    let mut call = forged(&lead, "terminal");
    call.model = Some("claude-opus-5-5".into());
    let answer = judge(&lead_standing, &call, None).unwrap();
    assert_eq!(answer["role"], "lead", "{answer}");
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
    // Another runtime may serve the session (a resumed run), with its role.
    assert!(bind(&unique("spawn"), &session, "lead", &run, &roster).is_ok());
    assert!(bind(&unique("spawn"), &session, "lead", &unique("run"), &roster).is_err());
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

#[test]
fn off_the_route_a_team_session_is_refused_and_on_it_is_not_judged_again() {
    let (spawn, run, builder) = (unique("spawn"), unique("run"), unique("builder"));
    bind(&spawn, &builder, "builder", &run, &roster("power")).unwrap();
    let call = ask(
        &builder,
        "terminal",
        json!({"command": "ls", "model": "kimi-k2-7-code"}),
    );
    assert!(off_route(&call).is_some());
    assert!(judged(|| off_route(&call)).is_none());
    // The mark holds for its call only.
    assert!(off_route(&call).is_some());
    assert!(off_route(&ask(&unique("solo"), "terminal", json!({"command": "ls"}))).is_none());
}

/// A compaction forks the session: the runtime says so in a `session.info`
/// frame of the run's own session, and only then is the continuation the
/// same role's (lot C7.6, pass 2).
#[test]
fn a_continuation_is_read_only_from_its_own_sessions_info_frame() {
    let frame = |kind: &str, session: &str, stored: serde_json::Value| json!({"type": kind, "session_id": session, "payload": {"stored_session_id": stored}});
    assert_eq!(
        continuation_of(&frame("session.info", "live", json!("stored-2")), "live"),
        Some("stored-2".to_string())
    );
    // Another event, another session's frame, a name that is no id, none.
    assert_eq!(
        continuation_of(&frame("message.delta", "live", json!("x")), "live"),
        None
    );
    assert_eq!(
        continuation_of(&frame("session.info", "other", json!("x")), "live"),
        None
    );
    assert_eq!(
        continuation_of(&frame("session.info", "live", json!("")), "live"),
        None
    );
    assert_eq!(
        continuation_of(&frame("session.info", "live", json!(7)), "live"),
        None
    );
    assert_eq!(
        continuation_of(&frame("session.info", "live", json!("a\nb")), "live"),
        None
    );
}

/// A continuation bound to the role keeps its tools; one left unbound has
/// none.
#[test]
fn a_continuation_bound_to_its_role_keeps_it_and_an_unbound_one_is_the_strictest() {
    let (spawn, first, next) = (unique("spawn"), unique("s1"), unique("s2"));
    let run = unique("run");
    let roster = roster("power");
    bind(&spawn, &first, "builder", &run, &roster).unwrap();
    assert!(matches!(
        standing(Some(&spawn), &next, std::slice::from_ref(&run)),
        Standing::Strictest
    ));
    bind(&spawn, &next, "builder", &run, &roster).unwrap();
    assert!(matches!(
        standing(Some(&spawn), &next, std::slice::from_ref(&run)),
        Standing::Bound(binding) if binding.role == "builder"
    ));
    forget_run(&run);
}

#[test]
fn a_frozen_roster_names_each_seats_model_and_family() {
    let frozen = Roster::frozen(
        "power",
        &[("builder".to_string(), "kimi-k2-7-code".to_string())],
    );
    assert_eq!(frozen.model_of("builder"), Some("kimi-k2-7-code"));
    assert_eq!(frozen.model_of("lead"), None);
}

/// A resumed session is served by a new runtime: its role is the same, and
/// only the spawn changes. Its role never does.
#[test]
fn a_resumed_session_is_rebound_to_its_new_runtime_but_never_to_another_role() {
    let (first, second, session) = (unique("spawn"), unique("spawn"), unique("s"));
    let run = unique("run");
    let roster = roster("power");
    bind(&first, &session, "builder", &run, &roster).unwrap();
    let again = bind(&second, &session, "builder", &run, &roster).unwrap();
    assert_eq!(again.spawn, second);
    assert!(matches!(
        standing(Some(&second), &session, std::slice::from_ref(&run)),
        Standing::Bound(binding) if binding.spawn == second
    ));
    // The old runtime's token no longer speaks for it.
    assert!(matches!(
        standing(Some(&first), &session, std::slice::from_ref(&run)),
        Standing::Strictest
    ));
    assert_eq!(
        bind(&second, &session, "lead", &run, &roster)
            .unwrap_err()
            .code,
        "code_team_session_bound"
    );
    assert_eq!(
        bind(&second, &session, "builder", &unique("run"), &roster)
            .unwrap_err()
            .code,
        "code_team_session_bound"
    );
    forget_run(&run);
}

/// Two roles may sit on one model: a session of one role is never rebound to
/// the other because the models match (lot C7.6, pass 2).
#[test]
fn a_session_is_never_rebound_to_a_role_that_shares_its_model() {
    let (spawn, session, run) = (unique("spawn"), unique("s"), unique("run"));
    let one_model = Roster::frozen(
        "power",
        &[
            ("lead".to_string(), "kimi-k2-7-code".to_string()),
            ("builder".to_string(), "kimi-k2-7-code".to_string()),
        ],
    );
    bind(&spawn, &session, "lead", &run, &one_model).unwrap();
    assert_eq!(
        bind(&unique("spawn"), &session, "builder", &run, &one_model)
            .unwrap_err()
            .code,
        "code_team_session_bound"
    );
    forget_run(&run);
}

// --- Pass 3 of C7.6: the wiring of the mark, and the end of a team's run ---------------

/// The command of a team's runtime carries the mark the plugin reads: a
/// plugin that cannot read its coordinates refuses every call there. The
/// registry's mark of the spawn is not enough: the mark in the environment is
/// the plugin's own fail-closed signal.
#[test]
fn a_team_runtimes_command_carries_the_mark_the_plugin_reads_and_its_spawn_is_marked() {
    let mut unprepared = std::process::Command::new("/bin/true");
    assert_eq!(
        mark_team_command(&mut unprepared),
        None,
        "a command the service did not prepare is no team's runtime"
    );
    assert!(unprepared.get_envs().all(|(name, _)| name != TEAM_ENV));
    let spawn = unique("spawn");
    let mut command = std::process::Command::new("/bin/true");
    command.env(crate::code::service::SPAWN_ENV, &spawn);
    assert_eq!(mark_team_command(&mut command), Some(spawn.clone()));
    let marked = command
        .get_envs()
        .find(|(name, _)| *name == TEAM_ENV)
        .and_then(|(_, value)| value.map(|value| value.to_string_lossy().into_owned()));
    assert_eq!(marked.as_deref(), Some("1"), "the plugin's mark is not set");
    // And the spawn is a team's: a session it did not bind is the strictest.
    assert_eq!(
        standing(Some(&spawn), &unique("s"), &[]),
        Standing::Strictest
    );
}

/// A team's run that ends is forgotten: its sessions lose their roles and
/// the run is no team's, and another run's are left alone.
#[test]
fn the_end_of_a_teams_run_forgets_its_roles_and_only_its_own() {
    let (spawn, mine, theirs) = (unique("spawn"), unique("s"), unique("s"));
    let (run, other) = (unique("run"), unique("run"));
    let roster = roster("confidential");
    bind(&spawn, &mine, "lead", &run, &roster).unwrap();
    bind(&spawn, &theirs, "lead", &other, &roster).unwrap();
    assert!(matches!(
        standing(Some(&spawn), &mine, &[]),
        Standing::Bound(_)
    ));
    forget_run(&run);
    assert_eq!(
        standing(Some(&spawn), &mine, &[]),
        Standing::Strictest,
        "a forgotten session of a team's spawn is the strictest, never the widest"
    );
    assert_eq!(
        standing(
            Some(&unique("spawn")),
            &unique("s"),
            std::slice::from_ref(&run)
        ),
        Standing::Solo,
        "the run is no team's any more"
    );
    assert!(matches!(
        standing(Some(&spawn), &theirs, &[]),
        Standing::Bound(_)
    ));
}
