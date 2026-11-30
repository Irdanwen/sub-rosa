//! The executor (lot C7.6): the policy before the call, the builder's run
//! kept, the report read from a run's lines, the command line against a
//! stand-in program, and the loop carried by it across phases at no cost.

use std::sync::Mutex;

use sqlx::query::query;

use super::drive;
use super::executor::{make_turn, mode_of, Call, CliOperator, Operator, Outcome, Policy};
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

/// A stand-in for the code command line: it records its arguments and
/// writes the lines a run writes.
fn stand_in(dir: &std::path::Path, finished: bool) -> std::path::PathBuf {
    let program = dir.join("subrosa-code");
    let end = if finished {
        r#"echo '{"schema":1,"run_id":"run-9","seq":5,"at":"2026-11-30T10:00:00.000Z","type":"run.finished","status":"completed","cost_usd":0.55,"turns":1}'"#
    } else {
        ""
    };
    let script = format!(
        r#"#!/bin/sh
echo "$@" > "{args}"
cat > "{prompt}"
MODEL=""; SPENT=""
while [ $# -gt 0 ]; do
  if [ "$1" = "--model" ]; then MODEL="$2"; fi
  if [ "$1" = "--resume" ]; then SPENT=',"spent_usd":0.35'; fi
  shift
done
echo '{{"schema":1,"run_id":"run-9","seq":1,"at":"2026-11-30T10:00:00.000Z","type":"run.started","engine":"hermes","model":"'"$MODEL"'","mode":"build","dir":"/w","resumed":false,"sandboxed":true,"session_id":"s"'"$SPENT"'}}'
echo '{{"schema":1,"run_id":"run-9","seq":2,"at":"2026-11-30T10:00:00.000Z","type":"message.completed","text":"Done, see the note.","interim":false}}'
echo '{{"schema":1,"run_id":"run-9","seq":3,"at":"2026-11-30T10:00:00.000Z","type":"usage","input_tokens":900,"output_tokens":90,"cached_tokens":0,"cost_usd":0.55}}'
{end}
"#,
        args = dir.join("args.txt").display(),
        prompt = dir.join("prompt.txt").display(),
    );
    std::fs::write(&program, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    program
}

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("subrosa-c76-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(unix)]
#[tokio::test]
async fn the_command_line_gets_the_model_the_mode_the_budget_the_prompt_and_the_kept_run() {
    let dir = scratch("cli");
    let operator = CliOperator::at(&stand_in(&dir, true), Some("/data".into()));
    let seats = seats();
    let p = policy("power", &seats, &declared);
    let report = make_turn(
        &operator,
        &p,
        &turn("builder", "kimi-k2-7-code", Some("run-kept")),
    )
    .await;
    let args = std::fs::read_to_string(dir.join("args.txt")).unwrap();
    for wanted in [
        "run --dir /work/app",
        "--model kimi-k2-7-code",
        "--mode build",
        "--budget 0.8000",
        "--prompt-file -",
        "--resume run-kept",
        "--data-dir /data",
    ] {
        assert!(args.contains(wanted), "{wanted} in {args}");
    }
    assert_eq!(
        std::fs::read_to_string(dir.join("prompt.txt")).unwrap(),
        "Brief. Task."
    );
    assert_eq!(report.reply.as_deref(), Some("Done, see the note."));
    assert_eq!(report.session.as_deref(), Some("run-9"));
    // The run's cost is cumulative: this turn cost what it added.
    assert!(
        (report.cost_usd.unwrap() - 0.20).abs() < 1e-9,
        "{:?}",
        report.cost_usd
    );
    assert_eq!(report.input_tokens, Some(900));
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[tokio::test]
async fn a_run_that_never_says_how_it_ended_may_have_been_billed() {
    let dir = scratch("cut");
    let operator = CliOperator::at(&stand_in(&dir, false), None);
    let seats = seats();
    let p = policy("power", &seats, &declared);
    let report = make_turn(&operator, &p, &turn("lead", "claude-opus-5-5", None)).await;
    assert_eq!(report.cost_usd, None);
    assert!(report.error.unwrap().contains("without saying how"));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_program_that_does_not_start_bills_nothing_and_says_so() {
    let operator = CliOperator::at(std::path::Path::new("/nonexistent/subrosa-code"), None);
    let seats = seats();
    let p = policy("power", &seats, &declared);
    let report = make_turn(&operator, &p, &turn("lead", "claude-opus-5-5", None)).await;
    assert_eq!(report.cost_usd, Some(0.0));
    assert!(report.error.unwrap().contains("did not start"));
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
