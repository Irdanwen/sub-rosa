//! Pass 3 of C7.6 (D1, D2): a turn that never started is not a silence of
//! its role, and a wait for a place is said. Every test goes through the
//! real executor (`run_claimed`, the real `AppOperator`, the real claim, the
//! real place count) and the real `report_turn`, and fails on the code of
//! pass 2, where such a turn was settled `Silent` as a reprise, billed at
//! the prudent floor, and the builder's kept session wiped.

use std::future::Future;

use serde_json::Value;
use sqlx_sqlite::SqlitePool;

use super::drive::{self, Drove, NO_RUNTIME_PLACE};
use super::executor::{make_turn, run_claimed, AppOperator, Call, Operator, Outcome, Policy};
use super::ledger;
use super::reader;
use super::test_support::{
    answer, mandate_with_cards, places, pool, started, Script, CHECKS, HANDOFF,
};
use super::turns::{TurnReport, TurnRequest};
use super::{Outcome as Ended, State, Status};
use crate::hermes_bridge::code_runtime::{take_team_place, MAX_TEAM_RUNTIMES};

pub(super) fn declared(_model: &str) -> Option<String> {
    None
}

/// What the window sends back to `code_team_loop_report`, from what the
/// command `code_team_turn` answered.
pub(super) fn report_of(line_id: &str, out: super::executor::TurnOutput) -> TurnReport {
    TurnReport {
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

/// Every place the team may hold, held.
pub(super) async fn hold_the_places() -> Vec<crate::hermes_bridge::code_runtime::TeamPlace> {
    let mut held = Vec::new();
    while let Some(place) = take_team_place().await {
        held.push(place);
    }
    assert_eq!(held.len(), MAX_TEAM_RUNTIMES);
    held
}

pub(super) async fn the_line(pool: &SqlitePool, id: &str) -> ledger::Line {
    ledger::line(pool, id).await.unwrap().unwrap()
}

async fn spent(pool: &SqlitePool, mandate: &str) -> f64 {
    ledger::load(pool, mandate).await.unwrap().cards[0].spent_usd
}

/// An operator that says the run never began, for a reason of its own.
pub(super) struct Refuses(pub(super) &'static str);

impl Operator for Refuses {
    async fn run(&self, _call: &Call) -> Outcome {
        Outcome {
            cost_usd: Some(0.0),
            error: Some(self.0.into()),
            not_started: true,
            ..Default::default()
        }
    }
}

async fn made_by<O: Operator>(
    pool: &SqlitePool,
    operator: &O,
    line_id: &str,
) -> super::executor::TurnOutput {
    run_claimed(pool, operator, &declared, line_id)
        .await
        .unwrap()
}

pub(super) async fn quiet<F: Future>(work: F) -> F::Output {
    let _alone = places().lock().await;
    work.await
}

/// The race the audit found: the place is free when the loop looks, and
/// taken when the window calls.
#[tokio::test]
async fn a_turn_that_loses_the_race_for_its_place_is_kept_and_not_settled_as_silence() {
    quiet(async {
        let pool = pool().await;
        mandate_with_cards(&pool, "u1", &["red_green"]).await;
        started(&pool, "u1", "/u1").await;
        let fx = Script::default();
        assert!(matches!(
            drive::drive(&pool, &fx, "u1").await,
            Drove::Parked(_)
        ));
        let asked = fx.last();
        // Between the loop's look and the window's call, a chat takes it.
        let held = hold_the_places().await;
        let operator = AppOperator::new("/data".into(), None);
        let out = made_by(&pool, &operator, &asked.line_id).await;
        assert!(out.not_started, "{out:?}");
        assert_eq!(out.cost_usd, Some(0.0));
        let drove = drive::report_turn(&pool, &fx, &report_of(&asked.line_id, out))
            .await
            .unwrap();
        assert_eq!(drove, Drove::Later(NO_RUNTIME_PLACE.into()));
        let line = the_line(&pool, &asked.line_id).await;
        assert_eq!(line.state, State::Intended, "it was settled");
        assert_eq!(line.outcome, None);
        assert_eq!(line.attempt, 0, "a reprise was counted");
        assert_eq!(spent(&pool, "u1").await, 0.0, "a cost was counted");
        assert!(drive::live(&line.id), "its turn is still held");
        let all = ledger::load(&pool, "u1").await.unwrap();
        assert_eq!(all.lines.iter().filter(|l| l.paid).count(), 1);
        // The place comes back: the SAME turn goes out again, on the same
        // line, once, and the window can claim it again.
        drop(held);
        let drove = drive::drive(&pool, &fx, "u1").await;
        assert_eq!(drove, Drove::Parked(asked.line_id.clone()));
        assert_eq!(fx.emitted().len(), 2);
        assert_eq!(fx.last().line_id, asked.line_id);
        assert_eq!(fx.last().attempt, 0);
        assert!(!the_line(&pool, &asked.line_id).await.detail["unstarted"].is_string());
        assert!(super::executor::claim(&pool, &asked.line_id).await.is_ok());
        // A third drive does not send it again.
        drive::drive(&pool, &fx, "u1").await;
        assert_eq!(fx.emitted().len(), 2);
    })
    .await;
}

#[tokio::test]
async fn a_turn_waits_for_a_place_without_being_handed_again_before_one_is_free() {
    quiet(async {
        let pool = pool().await;
        mandate_with_cards(&pool, "u2", &["red_green"]).await;
        started(&pool, "u2", "/u2").await;
        let fx = Script::default();
        drive::drive(&pool, &fx, "u2").await;
        let asked = fx.last();
        let out = {
            let _held = hold_the_places().await;
            made_by(
                &pool,
                &AppOperator::new("/data".into(), None),
                &asked.line_id,
            )
            .await
        };
        drive::report_turn(&pool, &fx, &report_of(&asked.line_id, out))
            .await
            .unwrap();
        *fx.no_runtime_place.lock().unwrap() = true;
        for _ in 0..3 {
            let drove = drive::drive(&pool, &fx, "u2").await;
            assert_eq!(drove, Drove::Later(NO_RUNTIME_PLACE.into()));
        }
        assert_eq!(fx.emitted().len(), 1, "handed again with no place free");
        assert_eq!(the_line(&pool, &asked.line_id).await.state, State::Intended);
    })
    .await;
}

/// The builder's kept session survives a turn that never started, and so
/// does its attempt.
#[tokio::test]
async fn a_builders_turn_that_never_started_keeps_its_session_and_its_attempt() {
    quiet(async {
        let pool = pool().await;
        mandate_with_cards(&pool, "u3", &["red_green"]).await;
        started(&pool, "u3", "/u3").await;
        let fx = Script::default();
        drive::drive(&pool, &fx, "u3").await;
        assert!(matches!(answer(&pool, &fx, CHECKS).await, Drove::Parked(_)));
        let builder = fx.last();
        assert_eq!(builder.role, "builder");
        let before = spent(&pool, "u3").await;
        ledger::set_builder_session(&pool, "u3", "run_kept")
            .await
            .unwrap();
        let out = made_by(
            &pool,
            &Refuses("The data folder is held by another run."),
            &builder.line_id,
        )
        .await;
        let drove = drive::report_turn(&pool, &fx, &report_of(&builder.line_id, out))
            .await
            .unwrap();
        assert!(matches!(drove, Drove::Later(_)), "{drove:?}");
        assert_eq!(spent(&pool, "u3").await, before, "a cost was counted");
        let snapshot = ledger::load(&pool, "u3").await.unwrap();
        assert_eq!(
            snapshot.row.builder_session, "run_kept",
            "the session was wiped"
        );
        let line = the_line(&pool, &builder.line_id).await;
        assert_eq!((line.state, line.attempt), (State::Intended, 0));
        assert_eq!(
            line.detail["unstarted"].as_str(),
            Some("The data folder is held by another run.")
        );
        // The turn goes out again, on the kept session, and finishes the card.
        let drove = drive::drive(&pool, &fx, "u3").await;
        assert_eq!(drove, Drove::Parked(builder.line_id.clone()));
        assert_eq!(fx.last().session.as_deref(), Some("run_kept"));
        assert_eq!(fx.last().attempt, 0);
        assert!(matches!(
            answer(&pool, &fx, HANDOFF).await,
            Drove::Parked(_) | Drove::Finished
        ));
        assert_eq!(
            the_line(&pool, &builder.line_id).await.cost_usd,
            0.2,
            "only the real turn is counted on its line"
        );
    })
    .await;
}

/// A refusal before the call (the data folder's lock, a folder that is not
/// admissible) is told, and the turn is tried again no sooner than the wake.
#[tokio::test]
async fn a_turn_refused_before_it_went_says_why_and_is_tried_again_later() {
    quiet(async {
        let pool = pool().await;
        mandate_with_cards(&pool, "u4", &["red_green"]).await;
        started(&pool, "u4", "/u4").await;
        let fx = Script::default();
        drive::drive(&pool, &fx, "u4").await;
        let asked = fx.last();
        let why = "The folder is not admissible.";
        let out = made_by(&pool, &Refuses(why), &asked.line_id).await;
        let drove = drive::report_turn(&pool, &fx, &report_of(&asked.line_id, out))
            .await
            .unwrap();
        assert_eq!(drove, Drove::Later(why.into()));
        let view = reader::view(&pool, "u4").await.unwrap();
        assert_eq!(view["waitsFor"]["kind"], "start");
        assert_eq!(view["waitsFor"]["why"], why);
        // No place wait is said for a refusal of another kind.
        assert!(!drive::waits_for_place("u4"));
        // Due only after the retry delay, never at once.
        let due = super::surface::WAKES.when("u4").unwrap();
        assert!(due > std::time::Instant::now() + drive::UNSTARTED_RETRY / 2);
        assert_eq!(spent(&pool, "u4").await, 0.0);
    })
    .await;
}

/// A restart reads the mark in the rows: the turn that never started is
/// handed again, not lost and counted as spent.
#[tokio::test]
async fn a_restart_hands_a_turn_that_never_started_again_and_loses_nothing() {
    quiet(async {
        let pool = pool().await;
        mandate_with_cards(&pool, "u5", &["red_green"]).await;
        started(&pool, "u5", "/u5").await;
        let fx = Script::default();
        drive::drive(&pool, &fx, "u5").await;
        let asked = fx.last();
        let out = made_by(
            &pool,
            &Refuses("A run holds the data folder."),
            &asked.line_id,
        )
        .await;
        drive::report_turn(&pool, &fx, &report_of(&asked.line_id, out))
            .await
            .unwrap();
        // The process dies: nothing is alive, the mark is in the rows.
        drive::forget_process_of(&pool).await;
        let swept = drive::resume_pool(&pool, &fx).await;
        assert_eq!(
            swept[0].1,
            Drove::Parked(asked.line_id.clone()),
            "{swept:?}"
        );
        assert_eq!(fx.emitted().len(), 2);
        assert_eq!(fx.last().line_id, asked.line_id);
        let line = the_line(&pool, &asked.line_id).await;
        assert_eq!(line.state, State::Intended, "the line was lost");
        assert_eq!(spent(&pool, "u5").await, 0.0);
    })
    .await;
}

/// A loop that ends while such a turn waits counts nothing for it.
#[tokio::test]
async fn a_loop_stopped_while_a_turn_waits_to_start_counts_nothing_for_it() {
    quiet(async {
        let pool = pool().await;
        mandate_with_cards(&pool, "u6", &["red_green"]).await;
        started(&pool, "u6", "/u6").await;
        let fx = Script::default();
        drive::drive(&pool, &fx, "u6").await;
        let asked = fx.last();
        let out = made_by(
            &pool,
            &Refuses("A run holds the data folder."),
            &asked.line_id,
        )
        .await;
        drive::report_turn(&pool, &fx, &report_of(&asked.line_id, out))
            .await
            .unwrap();
        ledger::set_status(&pool, "u6", Status::Stopped, "")
            .await
            .unwrap();
        let line = the_line(&pool, &asked.line_id).await;
        assert_eq!(line.state, State::Settled);
        assert_eq!(line.outcome, Some(Ended::Silent));
        assert_eq!(spent(&pool, "u6").await, 0.0, "it was counted as spent");
        // A turn that WAS handed and never came back is still counted.
        mandate_with_cards(&pool, "u6b", &["red_green"]).await;
        started(&pool, "u6b", "/u6b").await;
        drive::drive(&pool, &fx, "u6b").await;
        let out = fx.last().line_id;
        ledger::set_status(&pool, "u6b", Status::Stopped, "")
            .await
            .unwrap();
        assert_eq!(the_line(&pool, &out).await.state, State::Lost);
        assert!(spent(&pool, "u6b").await > 0.0);
    })
    .await;
}

/// What a window of an older build reports reads as before: a silence.
#[tokio::test]
async fn a_report_that_does_not_say_not_started_reads_as_before() {
    let report: TurnReport = serde_json::from_str(
        r#"{"lineId":"x","reply":null,"session":null,"costUsd":null,"inputTokens":null,"outputTokens":null,"error":"boom"}"#,
    )
    .unwrap();
    assert!(!report.not_started);
    let said: TurnReport = serde_json::from_str(
        r#"{"lineId":"x","reply":null,"session":null,"costUsd":0,"inputTokens":null,"outputTokens":null,"error":"boom","notStarted":true}"#,
    )
    .unwrap();
    assert!(said.not_started);
    quiet(async {
        let pool = pool().await;
        mandate_with_cards(&pool, "u7", &["red_green"]).await;
        started(&pool, "u7", "/u7").await;
        let fx = Script::default();
        drive::drive(&pool, &fx, "u7").await;
        let asked = fx.last();
        let mut old = report;
        old.line_id = asked.line_id.clone();
        drive::report_turn(&pool, &fx, &old).await.unwrap();
        // The older reading: the whole reservation counted, a reprise.
        assert!(spent(&pool, "u7").await > 0.0);
        assert_eq!(fx.last().attempt, 1);
    })
    .await;
}

/// A policy refusal (a model that is not the role's) is not "not started":
/// it keeps its old reading, settled and counted at no cost.
#[tokio::test]
async fn a_policy_refusal_is_not_a_turn_that_never_started() {
    let seats = super::test_support::seats();
    let policy = Policy {
        composition: "power",
        seats: &seats,
        privacy: &declared,
    };
    let request = TurnRequest {
        line_id: "l".into(),
        mandate_id: "m".into(),
        task_id: "t".into(),
        phase: super::Phase::Code,
        role: "builder".into(),
        model: "not-the-builders-model".into(),
        attempt: 0,
        turn: 0,
        session: None,
        tree: "/t".into(),
        prompt: "p".into(),
        reserved_usd: 0.5,
    };
    let report = make_turn(&Refuses("never reached"), &policy, &request).await;
    assert!(!report.not_started);
    assert!(report.error.unwrap().contains("not the model"));
}

// --- D2: the wait for a place is said -----------------------------------------------

/// The loop's own event carries the wait: the view says what it waits for,
/// who holds the places, and the change is told once.
#[tokio::test]
async fn the_wait_for_a_place_is_said_with_who_holds_it_and_told_once() {
    quiet(async {
        let pool = pool().await;
        mandate_with_cards(&pool, "u8", &["red_green"]).await;
        started(&pool, "u8", "/u8").await;
        let fx = Script::default();
        *fx.no_runtime_place.lock().unwrap() = true;
        let held = hold_the_places().await;
        let drove = drive::drive(&pool, &fx, "u8").await;
        assert_eq!(drove, Drove::Later(NO_RUNTIME_PLACE.into()));
        assert!(drive::waits_for_place("u8"));
        assert!(
            drive::take_place_wait_change("u8"),
            "the start of the wait is told"
        );
        assert!(!drive::take_place_wait_change("u8"), "and told once");
        let view: Value = reader::view(&pool, "u8").await.unwrap();
        let waits = &view["waitsFor"];
        assert_eq!(waits["kind"], "place");
        assert_eq!(waits["team"], held.len());
        let chats = crate::hermes_bridge::code_runtime::places().0;
        assert_eq!(waits["chats"], chats);
        // Driven again with the place still taken: nothing new to say.
        drive::drive(&pool, &fx, "u8").await;
        assert!(!drive::take_place_wait_change("u8"));
        // The place is free: the turn goes out, the wait ends and is told.
        drop(held);
        *fx.no_runtime_place.lock().unwrap() = false;
        let drove = drive::drive(&pool, &fx, "u8").await;
        assert!(matches!(drove, Drove::Parked(_)), "{drove:?}");
        assert!(!drive::waits_for_place("u8"));
        assert!(
            drive::take_place_wait_change("u8"),
            "the end of the wait is told"
        );
        let view = reader::view(&pool, "u8").await.unwrap();
        assert!(view["waitsFor"].is_null(), "{}", view["waitsFor"]);
    })
    .await;
}

/// The wait names a loop that is running and nothing else.
#[tokio::test]
async fn a_loop_that_is_not_running_waits_for_no_place() {
    quiet(async {
        let pool = pool().await;
        mandate_with_cards(&pool, "u9", &["red_green"]).await;
        started(&pool, "u9", "/u9").await;
        let fx = Script::default();
        *fx.no_runtime_place.lock().unwrap() = true;
        drive::drive(&pool, &fx, "u9").await;
        ledger::set_status(&pool, "u9", Status::Stopped, "")
            .await
            .unwrap();
        let view = reader::view(&pool, "u9").await.unwrap();
        assert!(view["waitsFor"].is_null());
    })
    .await;
}

// --- B5: the guard's registry follows the loop's life ------------------------------

/// The roles the guard bound to the runs of a loop are forgotten when the
/// loop ends, and not before: a run that is resumed finds its role bound.
#[tokio::test]
async fn the_roles_bound_to_a_loops_runs_are_forgotten_when_it_ends_and_not_before() {
    use crate::code::team::guard::{bind, standing, Standing};
    let pool = pool().await;
    mandate_with_cards(&pool, "b5", &["proof", "proof"]).await;
    started(&pool, "b5", "/b5").await;
    let fx = Script::default();
    let roster = crate::code::team::roles::Roster::frozen(
        "power",
        &[("builder".to_string(), "kimi-k2-7-code".to_string())],
    );
    let (spawn, session) = ("spawn-b5".to_string(), "stored-b5".to_string());
    let (first, second) = ("run-b5-1".to_string(), "run-b5-2".to_string());
    assert!(matches!(
        drive::drive(&pool, &fx, "b5").await,
        Drove::Parked(_)
    ));
    for (run, last) in [(&first, false), (&second, true)] {
        bind(&spawn, &format!("{session}-{run}"), "builder", run, &roster).unwrap();
        let drove = drive::report_turn(
            &pool,
            &fx,
            &TurnReport {
                line_id: fx.last().line_id,
                reply: Some(HANDOFF.into()),
                session: Some(run.clone()),
                cost_usd: Some(0.1),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        if last {
            assert_eq!(drove, Drove::Finished);
        } else {
            assert!(matches!(drove, Drove::Parked(_)), "{drove:?}");
            assert!(
                matches!(
                    standing(Some(&spawn), &format!("{session}-{run}"), &[]),
                    Standing::Bound(_)
                ),
                "a role was forgotten while the loop lives"
            );
        }
    }
    for run in [&first, &second] {
        assert_eq!(
            standing(Some(&spawn), &format!("{session}-{run}"), &[]),
            Standing::Strictest,
            "the role of {run} outlived its loop"
        );
        assert_eq!(
            standing(
                Some("another-spawn"),
                "another-session",
                std::slice::from_ref(run)
            ),
            Standing::Solo,
            "{run} is a team's run after its loop"
        );
    }
}

/// The pilot's stop ends the loop too: its runs' roles are forgotten then.
#[tokio::test]
async fn the_roles_of_a_loop_the_pilot_stops_are_forgotten_too() {
    use crate::code::team::guard::{bind, standing, Standing};
    let pool = pool().await;
    mandate_with_cards(&pool, "b5s", &["red_green"]).await;
    started(&pool, "b5s", "/b5s").await;
    let fx = Script::default();
    for _ in 0..3 {
        fx.controlled.lock().unwrap().push_back(Ended::Red);
    }
    let roster = crate::code::team::roles::Roster::frozen(
        "power",
        &[("builder".to_string(), "kimi-k2-7-code".to_string())],
    );
    let spawn = "spawn-b5s".to_string();
    let mut runs = Vec::new();
    drive::drive(&pool, &fx, "b5s").await;
    for (n, reply) in [CHECKS, HANDOFF, HANDOFF, HANDOFF].into_iter().enumerate() {
        let run = format!("run-b5s-{n}");
        bind(&spawn, &format!("stored-{run}"), "builder", &run, &roster).unwrap();
        drive::report_turn(
            &pool,
            &fx,
            &TurnReport {
                line_id: fx.last().line_id,
                reply: Some(reply.into()),
                session: Some(run.clone()),
                cost_usd: Some(0.1),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        runs.push(run);
    }
    assert_eq!(
        ledger::load(&pool, "b5s").await.unwrap().row.status,
        Status::Waiting
    );
    for run in &runs {
        assert!(matches!(
            standing(Some(&spawn), &format!("stored-{run}"), &[]),
            Standing::Bound(_)
        ));
    }
    let stopped = drive::decide(&pool, &fx, "b5s", drive::Decision::Stop)
        .await
        .unwrap();
    assert!(matches!(stopped, Drove::Stopped(_)), "{stopped:?}");
    for run in &runs {
        assert_eq!(
            standing(Some(&spawn), &format!("stored-{run}"), &[]),
            Standing::Strictest,
            "the role of {run} outlived the stopped loop"
        );
    }
}

// --- P5: what the app's own effects say of the places --------------------------------

/// The app's effects say a place is free only when the chats and the team's
/// own turns leave one: the loop reserves nothing while this says no. Built
/// without the app, so that what they answer by themselves is a test.
#[tokio::test]
async fn the_apps_effects_say_a_place_is_free_only_when_the_team_and_the_chats_leave_one() {
    use super::drive::Effects;
    quiet(async {
        let fx = super::effects::AppEffects::without_app();
        assert!(fx.runtime_place(), "no place is held");
        let held = hold_the_places().await;
        assert!(!fx.runtime_place(), "the team holds its one place");
        drop(held);
        assert!(fx.runtime_place(), "the place is given back");
        assert!(fx.price("a-model-with-no-price").is_none());
    })
    .await;
}
