//! The executor (lot C7.6): the policy before the call, the builder's run
//! kept, the report read from a run's lines, the run's arguments read by
//! the command line's own parser, and the loop carried by it across phases
//! at no cost. The run itself, on the real runtime, is `app_run_tests`.

use std::sync::Mutex;

use sqlx::query::query;

use super::drive;
use super::executor::{make_turn, mode_of, AppOperator, Call, Operator, Outcome, Policy};
use super::ledger;
use super::test_support::{mandate_with_cards, pool, seats, started, Script, CHECKS, HANDOFF};
use super::turns::TurnRequest;
use super::Phase;

/// An operator that records its calls and answers from a script.
#[derive(Default)]
struct Fake {
    calls: Mutex<Vec<Call>>,
    model_used: Mutex<Option<String>>,
    incomplete: bool,
}

impl Operator for Fake {
    async fn run(&self, call: &Call) -> Outcome {
        self.calls.lock().unwrap().push(call.clone());
        let reply = if call.mode == "plan" { CHECKS } else { HANDOFF };
        Outcome {
            reply: Some(reply.into()),
            session: Some("run-b".into()),
            cost_usd: Some(0.2),
            input_tokens: Some(1_000),
            output_tokens: Some(100),
            model: self
                .model_used
                .lock()
                .unwrap()
                .clone()
                .or_else(|| Some(call.model.clone())),
            incomplete: self.incomplete,
            error: None,
            not_started: false,
        }
    }
}

fn turn(role: &str, model: &str, session: Option<&str>) -> TurnRequest {
    TurnRequest {
        line_id: "line-1".into(),
        mandate_id: "m1".into(),
        task_id: "t1".into(),
        phase: Phase::Code,
        role: role.into(),
        model: model.into(),
        attempt: 0,
        turn: 0,
        session: session.map(str::to_string),
        tree: "/work/app".into(),
        prompt: "Brief. Task.".into(),
        reserved_usd: 0.8,
    }
}

fn declared(model: &str) -> Option<String> {
    match model {
        "kimi-k2-7-code" | "openai-gpt-53-codex" | "claude-opus-5-5" => Some("private".into()),
        "claude-sonnet-5-5" => Some("e2ee".into()),
        _ => None,
    }
}

fn policy<'a>(
    composition: &'a str,
    seats: &'a [super::ledger::SeatRow],
    privacy: &'a (dyn Fn(&str) -> Option<String> + Sync),
) -> Policy<'a> {
    Policy {
        composition,
        seats,
        privacy,
    }
}

#[tokio::test]
async fn a_turn_runs_on_the_roles_own_model_in_the_roles_own_mode() {
    let seats = seats();
    let fake = Fake::default();
    let p = policy("power", &seats, &declared);
    make_turn(&fake, &p, &turn("builder", "kimi-k2-7-code", None)).await;
    make_turn(
        &fake,
        &p,
        &turn("check_author", "openai-gpt-53-codex", None),
    )
    .await;
    make_turn(&fake, &p, &turn("lead", "claude-opus-5-5", None)).await;
    let calls = fake.calls.lock().unwrap();
    let seen: Vec<(&str, &str)> = calls.iter().map(|c| (c.model.as_str(), c.mode)).collect();
    assert_eq!(
        seen,
        [
            ("kimi-k2-7-code", "build"),
            ("openai-gpt-53-codex", "plan"),
            ("claude-opus-5-5", "plan")
        ]
    );
    assert_eq!(mode_of("builder"), "build");
    assert_eq!(calls[0].budget_usd, 0.8);
}

#[tokio::test]
async fn a_model_that_is_not_the_roles_is_refused_before_any_call() {
    let seats = seats();
    let fake = Fake::default();
    let p = policy("power", &seats, &declared);
    // The builder's turn asked on the lead's model: refused, nothing run.
    let report = make_turn(&fake, &p, &turn("builder", "claude-opus-5-5", None)).await;
    assert!(fake.calls.lock().unwrap().is_empty());
    assert!(report
        .error
        .unwrap()
        .contains("not the model of the builder"));
    assert_eq!(report.cost_usd, Some(0.0), "no call, nothing billed");
    assert!(report.reply.is_none());
}

#[tokio::test]
async fn a_confidential_team_runs_only_on_models_the_operator_declares_private() {
    let seats = seats();
    let fake = Fake::default();
    // The seats are the power composition's: deepseek is not declared.
    let confidential = policy("confidential", &seats, &declared);
    let undeclared = turn("lead", "claude-opus-5-5", None);
    let mut other = seats.clone();
    other.push(super::ledger::SeatRow {
        role: "check_author".into(),
        model: "mystery".into(),
    });
    let p = policy("confidential", &other, &declared);
    let report = make_turn(&fake, &p, &turn("check_author", "mystery", None)).await;
    assert!(fake.calls.lock().unwrap().is_empty());
    assert!(report.error.unwrap().contains("not declared private"));
    // A declared one runs, and the same model runs in the power composition.
    make_turn(&fake, &confidential, &undeclared).await;
    assert_eq!(fake.calls.lock().unwrap().len(), 1);
    let power = policy("power", &other, &declared);
    make_turn(&fake, &power, &turn("check_author", "mystery", None)).await;
    assert_eq!(fake.calls.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn the_builders_run_is_resumed_from_one_task_to_the_next_and_no_other() {
    let seats = seats();
    let fake = Fake::default();
    let p = policy("power", &seats, &declared);
    make_turn(
        &fake,
        &p,
        &turn("builder", "kimi-k2-7-code", Some("run-kept")),
    )
    .await;
    make_turn(&fake, &p, &turn("builder", "kimi-k2-7-code", None)).await;
    make_turn(&fake, &p, &turn("builder", "kimi-k2-7-code", Some(""))).await;
    make_turn(
        &fake,
        &p,
        &turn("lead", "claude-opus-5-5", Some("run-kept")),
    )
    .await;
    let calls = fake.calls.lock().unwrap();
    assert_eq!(calls[0].resume.as_deref(), Some("run-kept"));
    assert_eq!(calls[1].resume, None, "a first turn starts a run");
    assert_eq!(calls[2].resume, None, "an empty session is none");
    assert_eq!(
        calls[3].resume, None,
        "a role other than the builder never resumes"
    );
}

#[tokio::test]
async fn a_run_that_used_another_model_is_an_error_and_never_a_reply() {
    let seats = seats();
    let fake = Fake::default();
    *fake.model_used.lock().unwrap() = Some("some-cheaper-model".into());
    let p = policy("power", &seats, &declared);
    let report = make_turn(&fake, &p, &turn("builder", "kimi-k2-7-code", None)).await;
    assert!(report.reply.is_none());
    assert!(report.error.unwrap().contains("used some-cheaper-model"));
    // Nothing said of its cost: the loop counts the whole reservation.
    assert_eq!(report.cost_usd, None);
}

#[tokio::test]
async fn a_cost_the_run_leaves_incomplete_is_reported_as_unknown() {
    let seats = seats();
    let p = policy("power", &seats, &declared);
    let whole = make_turn(
        &Fake::default(),
        &p,
        &turn("builder", "kimi-k2-7-code", None),
    )
    .await;
    assert_eq!(whole.cost_usd, Some(0.2));
    assert_eq!(whole.session.as_deref(), Some("run-b"));
    assert_eq!(whole.input_tokens, Some(1_000));
    let cut = Fake {
        incomplete: true,
        ..Default::default()
    };
    let report = make_turn(&cut, &p, &turn("builder", "kimi-k2-7-code", None)).await;
    assert_eq!(report.cost_usd, None, "maybe billed");
    assert_eq!(report.input_tokens, None);
    assert!(report.reply.is_some(), "what came back is kept");
}

fn line(seq: u32, body: &str) -> String {
    format!(r#"{{"schema":1,"run_id":"run-9","seq":{seq},"at":"2026-11-30T10:00:00.000Z",{body}}}"#)
}

/// The lines a run writes: it started (resumed, or not), said its answer,
/// metered 0.55, and (when it `finished`) ended.
fn run_lines(model: &str, resumed: bool, finished: bool) -> Vec<String> {
    let spent = if resumed { r#","spent_usd":0.35"# } else { "" };
    let mut lines = vec![
        line(
            1,
            &format!(
                r#""type":"run.started","engine":"hermes","model":"{model}","mode":"build","dir":"/w","resumed":{resumed},"sandboxed":true,"session_id":"s"{spent}"#
            ),
        ),
        line(
            2,
            r#""type":"message.completed","text":"Done, see the note.","interim":false"#,
        ),
        line(
            3,
            r#""type":"usage","input_tokens":900,"output_tokens":90,"cached_tokens":0,"cost_usd":0.55"#,
        ),
    ];
    if finished {
        lines.push(line(
            5,
            r#""type":"run.finished","status":"completed","cost_usd":0.55,"turns":1"#,
        ));
    }
    lines
}

fn call(role: &str, model: &str, resume: Option<&str>) -> Call {
    Call {
        role: role.into(),
        composition: "power".into(),
        seats: seats()
            .iter()
            .map(|seat| (seat.role.clone(), seat.model.clone()))
            .collect(),
        model: model.into(),
        mode: mode_of(role),
        tree: "/work/app".into(),
        prompt: "Brief. Task.".into(),
        budget_usd: 0.8,
        resume: resume.map(str::to_string),
    }
}

#[test]
fn the_run_is_asked_the_model_the_mode_the_budget_the_prompt_and_the_kept_run() {
    let operator = AppOperator::new("/data".into(), None);
    let args = operator
        .invocation(&call("builder", "kimi-k2-7-code", Some("run-kept")))
        .unwrap();
    assert_eq!(args.dir, Some("/work/app".into()));
    assert_eq!(args.model.as_deref(), Some("kimi-k2-7-code"));
    assert_eq!(args.mode, Some(crate::code::event::RunMode::Build));
    assert_eq!(args.budget_usd, Some(0.8));
    assert_eq!(
        args.prompt,
        crate::code::cli::args::PromptSource::Text("Brief. Task.".into())
    );
    assert_eq!(args.resume.as_deref(), Some("run-kept"));
    assert!(
        args.data_dir
            .as_deref()
            .is_some_and(|dir| dir.ends_with("data")),
        "{:?}",
        args.data_dir
    );
    // A role that only reads runs in Plan, and starts a run of its own.
    let reading = operator
        .invocation(&call("check_author", "openai-gpt-53-codex", None))
        .unwrap();
    assert_eq!(reading.mode, Some(crate::code::event::RunMode::Plan));
    assert_eq!(reading.resume, None);
    // What the parser refuses is a turn that does not start, never a guess.
    let mut odd = call("lead", "claude-opus-5-5", None);
    odd.prompt = "  ".into();
    assert!(operator.invocation(&odd).is_err());
}

#[test]
fn a_runs_cost_is_what_it_added_to_the_run_and_its_tokens_are_kept() {
    // The run's cost is cumulative: this turn cost what it added.
    let out = super::executor::read(&run_lines("kimi-k2-7-code", true, true));
    assert!(
        (out.cost_usd.unwrap() - 0.20).abs() < 1e-9,
        "{:?}",
        out.cost_usd
    );
    assert_eq!(out.reply.as_deref(), Some("Done, see the note."));
    assert_eq!(out.session.as_deref(), Some("run-9"));
    assert_eq!(out.input_tokens, Some(900));
    assert_eq!(out.model.as_deref(), Some("kimi-k2-7-code"));
    assert!(!out.incomplete);
    let first = super::executor::read(&run_lines("kimi-k2-7-code", false, true));
    assert!((first.cost_usd.unwrap() - 0.55).abs() < 1e-9);
}

#[test]
fn a_run_that_never_says_how_it_ended_may_have_been_billed() {
    let out = super::executor::read(&run_lines("claude-opus-5-5", false, false));
    assert_eq!(out.cost_usd, None);
    assert!(out.incomplete);
    assert!(out.error.unwrap().contains("without saying how"));
}

#[tokio::test]
async fn a_run_whose_ledger_was_shared_with_the_app_says_its_cost_is_not_known() {
    let mut lines = run_lines("claude-opus-5-5", false, false);
    lines.push(line(
        5,
        r#""type":"run.finished","status":"completed","cost_usd":0.55,"cost_incomplete":true,"turns":1"#,
    ));
    let out = super::executor::read(&lines);
    assert!(out.incomplete);
    let seats = seats();
    let p = policy("power", &seats, &declared);
    struct Said(Outcome);
    impl Operator for Said {
        async fn run(&self, _call: &Call) -> Outcome {
            self.0.clone()
        }
    }
    let reported = make_turn(&Said(out), &p, &turn("lead", "claude-opus-5-5", None)).await;
    assert_eq!(reported.cost_usd, None, "maybe billed");
}

/// A turn in the app takes a runtime place for its length, and the team
/// never takes the chats' last one.
#[tokio::test]
async fn a_turn_without_a_runtime_place_makes_no_run_and_bills_nothing() {
    use crate::hermes_bridge::code_runtime::{take_team_place, team_runtimes, MAX_TEAM_RUNTIMES};
    let _places = super::test_support::places().lock().await;
    let mut held = Vec::new();
    while let Some(place) = take_team_place().await {
        held.push(place);
    }
    assert_eq!(held.len(), MAX_TEAM_RUNTIMES, "the team holds no more");
    assert_eq!(team_runtimes(), MAX_TEAM_RUNTIMES);
    let operator = AppOperator::new("/data".into(), None);
    let out = operator.run(&call("lead", "claude-opus-5-5", None)).await;
    assert_eq!(out.cost_usd, Some(0.0), "nothing ran, nothing billed");
    assert_eq!(out.error.as_deref(), Some(drive::NO_RUNTIME_PLACE));
    drop(held);
    assert_eq!(team_runtimes(), 0, "the places are given back");
}

fn reported(line_id: &str, out: super::executor::TurnOutput) -> super::turns::TurnReport {
    super::turns::TurnReport {
        line_id: line_id.into(),
        reply: out.reply,
        session: out.session,
        cost_usd: out.cost_usd,
        input_tokens: out.input_tokens,
        output_tokens: out.output_tokens,
        error: out.error,
        not_started: out.not_started,
    }
}

/// The window's side, through the command's own body: the loop's turn is
/// made and reported until the loop stops asking.
#[tokio::test]
async fn the_loop_advances_through_its_phases_on_the_executor_at_no_cost() {
    use super::executor::run_claimed;
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    let fake = Fake::default();
    drive::drive(&pool, &fx, "m1").await;
    let mut made = Vec::new();
    for _ in 0..2 {
        let asked = fx.last();
        let out = run_claimed(&pool, &fake, &declared, &asked.line_id)
            .await
            .unwrap();
        assert!(out.error.is_none(), "{out:?}");
        made.push(asked.role.clone());
        drive::report_turn(&pool, &fx, &reported(&asked.line_id, out))
            .await
            .unwrap();
    }
    // The check author's turn, then the builder's: two phases carried.
    assert_eq!(made, ["check_author", "builder"]);
    let snapshot = ledger::load(&pool, "m1").await.unwrap();
    let settled = |phase: Phase| {
        snapshot
            .lines
            .iter()
            .any(|line| line.phase == phase && line.state == super::State::Settled)
    };
    assert!(settled(Phase::Checks) && settled(Phase::Code) && settled(Phase::Control));
    let counted: f64 = snapshot.lines.iter().map(ledger::Line::counted_usd).sum();
    assert!(counted > 0.0 && counted < 1.0, "{counted}");
}

#[tokio::test]
async fn the_turn_is_rebuilt_from_the_registry_field_for_field() {
    use super::executor::claim;
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    drive::drive(&pool, &fx, "m1").await;
    let asked = fx.last();
    assert_eq!(claim(&pool, &asked.line_id).await.unwrap(), asked);
}

#[tokio::test]
async fn a_line_of_another_mandate_is_made_on_its_own_registry_never_on_this_ones() {
    use super::executor::run_claimed;
    let pool = pool().await;
    for (mandate, tree) in [("m1", "/t1"), ("m2", "/t2")] {
        mandate_with_cards(&pool, mandate, &["red_green"]).await;
        started(&pool, mandate, tree).await;
    }
    let fx = Script::default();
    drive::drive(&pool, &fx, "m1").await;
    drive::drive(&pool, &fx, "m2").await;
    let (first, second) = (fx.emitted()[0].clone(), fx.emitted()[1].clone());
    let fake = Fake::default();
    run_claimed(&pool, &fake, &declared, &second.line_id)
        .await
        .unwrap();
    let calls = fake.calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].tree, "/t2", "the line's own tree, not m1's");
    assert_ne!(first.line_id, second.line_id);
}

#[tokio::test]
async fn a_line_that_is_not_open_or_not_asked_or_unknown_runs_nothing() {
    use super::executor::run_claimed;
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    drive::drive(&pool, &fx, "m1").await;
    let asked = fx.last();
    let fake = Fake::default();
    // Unknown.
    assert!(run_claimed(&pool, &fake, &declared, "line_nope")
        .await
        .is_err());
    // Not asked of this process (a restart forgot it, or another process).
    drive::forget_process_of(&pool).await;
    let error = run_claimed(&pool, &fake, &declared, &asked.line_id)
        .await
        .unwrap_err();
    assert_eq!(error.code, "code_team_turn_not_asked");
    // Settled: reported, so no longer open.
    let fresh = Script::default();
    drive::resume_pool(&pool, &fresh).await;
    let again = fresh.last();
    run_claimed(&pool, &fake, &declared, &again.line_id)
        .await
        .unwrap();
    drive::report_turn(
        &pool,
        &fresh,
        &super::turns::TurnReport {
            line_id: again.line_id.clone(),
            reply: Some(CHECKS.into()),
            cost_usd: Some(0.1),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let before = fake.calls.lock().unwrap().len();
    let error = run_claimed(&pool, &fake, &declared, &again.line_id)
        .await
        .unwrap_err();
    assert_eq!(error.code, "code_team_turn_not_open");
    assert_eq!(fake.calls.lock().unwrap().len(), before, "nothing ran");
}

#[tokio::test]
async fn two_calls_on_one_line_make_one_turn() {
    use super::executor::run_claimed;
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    drive::drive(&pool, &fx, "m1").await;
    let asked = fx.last();
    let fake = Fake::default();
    let (one, two) = tokio::join!(
        run_claimed(&pool, &fake, &declared, &asked.line_id),
        run_claimed(&pool, &fake, &declared, &asked.line_id)
    );
    assert_eq!(
        [one.is_ok(), two.is_ok()].iter().filter(|ok| **ok).count(),
        1
    );
    assert_eq!(fake.calls.lock().unwrap().len(), 1);
    let refused = one.err().or(two.err()).unwrap();
    assert_eq!(refused.code, "code_team_turn_taken");
}

#[tokio::test]
async fn a_loop_that_is_not_running_makes_no_turn() {
    use super::executor::run_claimed;
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    drive::drive(&pool, &fx, "m1").await;
    let asked = fx.last();
    // The loop alone is stopped: its line is still the open one asked.
    query("UPDATE code_team_loops SET status = 'stopped' WHERE mandate_id = 'm1'")
        .execute(&pool)
        .await
        .unwrap();
    let fake = Fake::default();
    let error = run_claimed(&pool, &fake, &declared, &asked.line_id)
        .await
        .unwrap_err();
    assert_eq!(error.code, "code_team_turn_not_running");
    assert!(fake.calls.lock().unwrap().is_empty());
}

/// The chats and the team's turns are counted together, in both directions:
/// a chat never starts on the place a team's turn holds (lot C7.6, pass 2).
#[test]
fn a_chat_never_starts_on_the_place_a_teams_turn_holds() {
    use crate::hermes_bridge::code_runtime::{
        chat_admits, team_admits, MAX_CODE_RUNTIMES, MAX_TEAM_RUNTIMES,
    };
    assert!(chat_admits(0, 0));
    assert!(!chat_admits(
        MAX_CODE_RUNTIMES - MAX_TEAM_RUNTIMES,
        MAX_TEAM_RUNTIMES
    ));
    assert!(!chat_admits(MAX_CODE_RUNTIMES, 0));
    assert!(!team_admits(0, MAX_TEAM_RUNTIMES), "the team's own limit");
    assert!(
        !team_admits(MAX_CODE_RUNTIMES, 0),
        "the chats hold every place"
    );
}

/// A turn's deadline is forty-five minutes, and what it does at the deadline
/// is stop the run as a second Ctrl-C would: twice (pass 3).
#[tokio::test]
async fn a_turns_deadline_is_forty_five_minutes_and_stops_the_run_twice() {
    use std::time::Duration;
    assert_eq!(
        AppOperator::new("/data".into(), None).deadline(),
        Duration::from_secs(45 * 60)
    );
    let (stop, mut stops) = tokio::sync::watch::channel(0_u32);
    let armed = super::executor::arm_deadline(Duration::from_millis(20), stop);
    stops.changed().await.unwrap();
    assert_eq!(*stops.borrow(), 2, "one stop is a polite one");
    drop(armed);
    // Disarmed in time, it stops nothing.
    let (stop, stops) = tokio::sync::watch::channel(0_u32);
    let armed = super::executor::arm_deadline(Duration::from_millis(200), stop);
    armed.abort();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(*stops.borrow(), 0);
}
