//! Pass 4 of C7.6: what the audit of pass 3 found and the tests that close
//! it. A run that failed before any completion is a turn that never started
//! (M1), the real operator says so for every refusal before the departure
//! (T2), the roles bound to a loop's runs live through a wait (T1), a
//! duplicate report does not re-arm a running line (B1), a refusal that does
//! not pass is said as such and stops the loop after a few tries (B2), and
//! the cause is a sentence of the catalog (B4).

use super::causes;
use super::drive::{self, Drove};
use super::executor::{
    make_turn, never_reached_the_model, read, run_claimed, AppOperator, Call, Operator, Outcome,
    Policy,
};
use super::ledger;
use super::reader;
#[cfg(unix)]
use super::test_support::places;
use super::test_support::{mandate_with_cards, pool, seats, started, Script, HANDOFF};
use super::turns::TurnReport;
use super::unstarted_tests::{declared, quiet, report_of, the_line, Refuses};
use super::{Outcome as Ended, State, Status};

fn line(seq: u32, body: &str) -> String {
    format!(r#"{{"schema":1,"run_id":"run-4","seq":{seq},"at":"2026-12-03T10:00:00.000Z",{body}}}"#)
}

/// What a run writes when its runtime does not start: it began, said why it
/// could not go on, and failed. No usage, no reply.
fn failed_start_lines() -> Vec<String> {
    vec![
        line(
            1,
            r#""type":"run.started","engine":"hermes","model":"kimi-k3","mode":"build","dir":"/w","resumed":false,"sandboxed":true,"session_id":"s""#,
        ),
        line(
            2,
            r#""type":"error","message":"Hermes backend did not become ready: connection refused","recoverable":false"#,
        ),
        line(
            3,
            r#""type":"run.finished","status":"failed","reason":"Hermes backend did not become ready: connection refused","turns":0"#,
        ),
    ]
}

// --- M1 ---------------------------------------------------------------------------

#[test]
fn a_run_that_failed_before_any_completion_never_reached_the_model() {
    let out = read(&failed_start_lines());
    assert!(out.error.is_some(), "{out:?}");
    assert!(never_reached_the_model(&out, 0));
}

/// The rule is closed: ONE request sent and the turn is never "not started",
/// however it ended, or the loop would stop counting what it paid for.
#[test]
fn a_run_that_sent_one_request_is_never_a_turn_that_did_not_start() {
    let failed = read(&failed_start_lines());
    assert!(!never_reached_the_model(&failed, 1));
    assert!(!never_reached_the_model(&failed, 7));
}

#[test]
fn a_run_with_a_reply_a_usage_or_no_failure_is_not_one_that_never_reached_the_model() {
    let said = Outcome {
        error: Some("failed".into()),
        ..Default::default()
    };
    assert!(never_reached_the_model(&said, 0));
    for out in [
        Outcome {
            reply: Some("Done.".into()),
            ..said.clone()
        },
        Outcome {
            input_tokens: Some(10),
            ..said.clone()
        },
        Outcome {
            output_tokens: Some(1),
            ..said.clone()
        },
        Outcome {
            error: None,
            ..said.clone()
        },
    ] {
        assert!(!never_reached_the_model(&out, 0), "{out:?}");
    }
}

/// A run cut with no last line, with nothing sent: nothing was billed either.
#[test]
fn a_run_that_ended_without_saying_how_and_sent_nothing_did_not_start() {
    let mut lines = failed_start_lines();
    lines.truncate(1);
    let out = read(&lines);
    assert!(out.incomplete, "read says the cost is unknown");
    assert!(never_reached_the_model(&out, 0));
    assert!(!never_reached_the_model(&out, 1));
}

/// The turn that comes of it is the one of a refusal: no cost, no reply, the
/// reason, and the builder's session is not kept from the failed run.
#[tokio::test]
async fn the_report_of_a_run_that_never_reached_the_model_says_not_started_at_no_cost() {
    struct Failed;
    impl Operator for Failed {
        async fn run(&self, _call: &Call) -> Outcome {
            let out = read(&failed_start_lines());
            assert!(never_reached_the_model(&out, 0));
            super::executor::not_started_run(out)
        }
    }
    let seats = seats();
    let policy = Policy {
        composition: "power",
        seats: &seats,
        privacy: &declared,
    };
    let request = super::turns::TurnRequest {
        line_id: "line-m1".into(),
        mandate_id: "m1".into(),
        task_id: "t1".into(),
        phase: super::Phase::Code,
        role: "builder".into(),
        model: "kimi-k3".into(),
        attempt: 0,
        turn: 0,
        session: Some("run-kept".into()),
        tree: "/work/app".into(),
        prompt: "Brief. Task.".into(),
        reserved_usd: 0.8,
    };
    let report = make_turn(&Failed, &policy, &request).await;
    assert!(report.not_started, "{report:?}");
    assert_eq!(report.cost_usd, Some(0.0));
    assert_eq!(report.session, None, "the failed run is not the builder's");
    assert!(report
        .error
        .as_deref()
        .is_some_and(|e| e.contains("did not become ready")));
}

// --- T2: the real operator refuses before the departure -----------------------------------

fn refusal_call(mode: &'static str) -> Call {
    Call {
        role: "builder".into(),
        composition: "power".into(),
        seats: seats()
            .iter()
            .map(|seat| (seat.role.clone(), seat.model.clone()))
            .collect(),
        model: "kimi-k3".into(),
        mode,
        tree: "/work/app".into(),
        prompt: "Brief. Task.".into(),
        budget_usd: 1.0,
        resume: None,
    }
}

/// X13: a turn whose invocation the command line's parser refuses is a turn
/// that never started, said by the real operator, and its place is given back.
#[tokio::test]
async fn the_real_operator_says_not_started_for_an_invocation_the_parser_refuses() {
    quiet(async {
        let operator = AppOperator::new("/data".into(), None);
        let out = operator.run(&refusal_call("sideways")).await;
        assert!(out.not_started, "{out:?}");
        assert_eq!(out.cost_usd, Some(0.0));
        assert!(out.error.is_some());
        assert_eq!(crate::hermes_bridge::code_runtime::places().1, 0);
    })
    .await;
}

#[cfg(unix)]
fn caches_dir() -> std::path::PathBuf {
    let caches = std::path::Path::new(&std::env::var("HOME").unwrap()).join("Library/Caches");
    std::fs::create_dir_all(&caches).unwrap();
    caches
}

/// X12, the lock: another run holds the data folder. The real operator and
/// the real `run_in_app` say it never started.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_real_operator_says_not_started_when_the_data_folder_is_locked() {
    let _alone = places().lock().await;
    let caches = caches_dir();
    let tree = tempfile::Builder::new().tempdir_in(&caches).unwrap();
    let data = tempfile::Builder::new().tempdir_in(&caches).unwrap();
    let checked =
        crate::hermes_bridge::headless::checked_data_dir(data.path(), Some(tree.path())).unwrap();
    let _held = crate::code::cli::state::RunLock::acquire(&checked).unwrap();
    let mut call = refusal_call("build");
    call.tree = tree
        .path()
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let out = AppOperator::new(data.path().to_path_buf(), None)
        .run(&call)
        .await;
    assert!(out.not_started, "{out:?}");
    assert_eq!(out.cost_usd, Some(0.0));
    assert_eq!(crate::hermes_bridge::code_runtime::places().1, 0);
}

/// X12, the folder: a data folder where the agent can write is refused
/// before anything runs, and the real operator says it never started.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_real_operator_says_not_started_for_a_data_folder_that_is_not_admissible() {
    let _alone = places().lock().await;
    let tree = tempfile::Builder::new().tempdir_in(caches_dir()).unwrap();
    let mut call = refusal_call("build");
    call.tree = tree
        .path()
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let data = std::env::temp_dir().join("c76-p4-refused-data");
    let out = AppOperator::new(data, None).run(&call).await;
    assert!(out.not_started, "{out:?}");
    assert_eq!(out.cost_usd, Some(0.0));
    assert!(causes::of(out.error.as_deref().unwrap_or_default()).permanent);
    assert_eq!(crate::hermes_bridge::code_runtime::places().1, 0);
}

// --- T1: the roles live through a wait ---------------------------------------------------

/// X9: a wait for a place and a turn that did not start end no loop: the
/// roles the guard bound to its runs are still bound.
#[tokio::test]
async fn the_roles_bound_to_a_loops_runs_survive_a_wait_for_a_place_and_a_turn_that_did_not_start()
{
    use crate::code::team::guard::{bind, standing, Standing};
    quiet(async {
        let pool = pool().await;
        mandate_with_cards(&pool, "t1", &["proof", "proof"]).await;
        started(&pool, "t1", "/t1").await;
        let fx = Script::default();
        let roster = crate::code::team::roles::Roster::frozen(
            "power",
            &[("builder".to_string(), "kimi-k3".to_string())],
        );
        let (spawn, stored, run) = ("spawn-t1", "stored-t1", "run-t1");
        assert!(matches!(
            drive::drive(&pool, &fx, "t1").await,
            Drove::Parked(_)
        ));
        bind(spawn, stored, "builder", run, &roster).unwrap();
        let bound = || matches!(standing(Some(spawn), stored, &[]), Standing::Bound(_));
        // The next turn finds no place: the loop waits, and ends nothing.
        *fx.no_runtime_place.lock().unwrap() = true;
        let drove = drive::report_turn(
            &pool,
            &fx,
            &TurnReport {
                line_id: fx.last().line_id,
                reply: Some(HANDOFF.into()),
                session: Some(run.into()),
                cost_usd: Some(0.1),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(drove, Drove::Later(drive::NO_RUNTIME_PLACE.into()));
        assert!(bound(), "a wait for a place forgot the role");
        assert!(
            matches!(drive::drive(&pool, &fx, "t1").await, Drove::Later(_)),
            "still waiting"
        );
        assert!(bound());
        // The place comes back, the turn goes out, and does not start.
        *fx.no_runtime_place.lock().unwrap() = false;
        assert!(matches!(
            drive::drive(&pool, &fx, "t1").await,
            Drove::Parked(_)
        ));
        let asked = fx.last();
        let out = run_claimed(
            &pool,
            &Refuses("A run holds the data folder."),
            &declared,
            &asked.line_id,
        )
        .await
        .unwrap();
        let drove = drive::report_turn(&pool, &fx, &report_of(&asked.line_id, out))
            .await
            .unwrap();
        assert!(matches!(drove, Drove::Later(_)), "{drove:?}");
        assert!(bound(), "a turn that did not start forgot the role");
        drive::forget_roles_of(&pool, "t1").await;
        assert_eq!(standing(Some(spawn), stored, &[]), Standing::Strictest);
    })
    .await;
}

// --- B1: a duplicate report does not re-arm a running line --------------------------------

async fn first_refusal(pool: &sqlx_sqlite::SqlitePool, fx: &Script, id: &str) -> TurnReport {
    mandate_with_cards(pool, id, &["red_green"]).await;
    started(pool, id, &format!("/{id}")).await;
    drive::drive(pool, fx, id).await;
    let asked = fx.last();
    let out = run_claimed(
        pool,
        &Refuses("A run holds the data folder."),
        &declared,
        &asked.line_id,
    )
    .await
    .unwrap();
    let first = report_of(&asked.line_id, out);
    drive::report_turn(pool, fx, &first).await.unwrap();
    first
}

/// A2/A3 of the audit: the same report arrives a second time, after the line
/// was handed again and a window claimed it. Nothing is re-armed.
#[tokio::test]
async fn a_duplicate_not_started_report_does_not_re_arm_a_line_that_was_claimed_again() {
    quiet(async {
        let pool = pool().await;
        let fx = Script::default();
        let first = first_refusal(&pool, &fx, "b1").await;
        drive::drive(&pool, &fx, "b1").await;
        assert_eq!(fx.emitted().len(), 2, "handed again once");
        assert!(super::executor::claim(&pool, &first.line_id).await.is_ok());
        let again = drive::report_turn(&pool, &fx, &first).await.unwrap();
        assert_eq!(again, Drove::Parked(first.line_id.clone()));
        for _ in 0..3 {
            drive::drive(&pool, &fx, "b1").await;
        }
        assert_eq!(
            fx.emitted().len(),
            2,
            "a running paid turn was handed again"
        );
        assert!(
            !the_line(&pool, &first.line_id).await.detail["unstarted"].is_string(),
            "the running line was marked again"
        );
        assert!(
            super::executor::claim(&pool, &first.line_id).await.is_err(),
            "the same paid line was claimed twice"
        );
    })
    .await;
}

/// A report of "not started" for a turn nobody made and handed back is not
/// believed: the line is as it was.
#[tokio::test]
async fn a_not_started_report_for_a_claim_that_was_not_handed_back_changes_nothing() {
    quiet(async {
        let pool = pool().await;
        let fx = Script::default();
        mandate_with_cards(&pool, "b1c", &["red_green"]).await;
        started(&pool, "b1c", "/b1c").await;
        drive::drive(&pool, &fx, "b1c").await;
        let asked = fx.last();
        let made_up = TurnReport {
            line_id: asked.line_id.clone(),
            error: Some("Nothing ran.".into()),
            cost_usd: Some(0.0),
            not_started: true,
            ..Default::default()
        };
        let drove = drive::report_turn(&pool, &fx, &made_up).await.unwrap();
        assert_eq!(drove, Drove::Parked(asked.line_id.clone()));
        assert!(!the_line(&pool, &asked.line_id).await.detail["unstarted"].is_string());
    })
    .await;
}

/// A second honest refusal, of a claim that was handed back again, is believed.
#[tokio::test]
async fn a_second_refusal_of_a_new_claim_is_believed() {
    quiet(async {
        let pool = pool().await;
        let fx = Script::default();
        let first = first_refusal(&pool, &fx, "b1d").await;
        drive::drive(&pool, &fx, "b1d").await;
        let out = run_claimed(
            &pool,
            &Refuses("A run holds the data folder."),
            &declared,
            &first.line_id,
        )
        .await
        .unwrap();
        let second = report_of(&first.line_id, out);
        let drove = drive::report_turn(&pool, &fx, &second).await.unwrap();
        assert!(matches!(drove, Drove::Later(_)), "{drove:?}");
        assert!(the_line(&pool, &first.line_id).await.detail["unstarted"].is_string());
        // And its duplicate is not.
        assert_eq!(
            drive::report_turn(&pool, &fx, &second).await.unwrap(),
            Drove::Parked(first.line_id.clone()),
        );
    })
    .await;
}

// --- B2 and B4: a refusal that does not pass, and the cause in the catalog ---------------

const FOLDER_REFUSAL: &str = "The data folder /d is inside /tmp, a folder the agent's jail can write: the step timeline kept there would be the agent's to rewrite. Pass a --data-dir outside it.";

#[test]
fn the_causes_the_app_knows_are_catalog_sentences_and_only_the_folder_does_not_pass() {
    let folder = causes::of(FOLDER_REFUSAL);
    assert!(folder.permanent);
    assert_eq!(folder.kind, causes::Kind::Folder);
    assert_eq!(
        folder.why,
        "The team cannot keep its data in this folder, because the agent could rewrite what is kept there."
    );
    // What the loop stops with says what the wait does not (B5).
    assert_eq!(
        folder.stopped,
        "The team cannot keep its data in this folder, because the agent could rewrite what is kept there. Waiting will not change that."
    );
    assert!(
        causes::of(
            "The data folder /d is inside the working folder /w, which the agent writes: the step timeline kept there would be the agent's to rewrite. Pass a --data-dir outside it."
        )
        .permanent
    );
    assert!(
        causes::of("The data folder /d cannot be resolved. Pass an absolute --data-dir.").permanent
    );
    let locked =
        causes::of("Another code run is in progress in this data folder (process 4). Wait for it, or use another --data-dir.");
    assert!(!locked.permanent);
    assert!(!locked.kind.bounded());
    assert_eq!(locked.why, "Another run is using the team's data folder.");
    // A lock that cannot be taken at all is no wait (pass 6, D1).
    assert!(causes::of("The run lock could not be taken: busy").permanent);
    let runtime = causes::of("Hermes backend did not become ready: refused");
    assert!(!runtime.permanent);
    // B4: a runtime that never launches is bounded like a refusal.
    assert_eq!(runtime.kind, causes::Kind::Runtime);
    assert!(runtime.kind.bounded());
    assert_eq!(
        runtime.why,
        "The agent runtime did not answer when it was started."
    );
    assert_eq!(
        runtime.stopped,
        "The agent runtime does not start. The team stopped after a few tries, and nothing was billed."
    );
    // What it does not know is not permanent, and is said as it came.
    let unknown = causes::of("Something nobody foresaw.");
    assert!(!unknown.permanent);
    assert!(!unknown.kind.bounded());
    assert_eq!(unknown.why, "Something nobody foresaw.");
}

async fn refuse_again(
    pool: &sqlx_sqlite::SqlitePool,
    fx: &Script,
    mandate: &str,
    said: &'static str,
) -> Drove {
    let asked = fx.last();
    let out = run_claimed(pool, &Refuses(said), &declared, &asked.line_id)
        .await
        .unwrap();
    drive::report_turn(pool, fx, &report_of(&asked.line_id, out))
        .await
        .unwrap();
    let _ = mandate;
    drive::drive(pool, fx, mandate).await
}

#[tokio::test]
async fn a_refusal_that_does_not_pass_is_said_as_such_and_stops_the_loop_after_a_few_tries() {
    quiet(async {
        let pool = pool().await;
        let fx = Script::default();
        mandate_with_cards(&pool, "b2", &["red_green"]).await;
        started(&pool, "b2", "/b2").await;
        drive::drive(&pool, &fx, "b2").await;
        let asked = fx.last();
        for attempt in 1..causes::MAX_REFUSED_TRIES {
            let drove = refuse_again(&pool, &fx, "b2", FOLDER_REFUSAL).await;
            assert!(
                matches!(drove, Drove::Parked(_)),
                "try {attempt}: {drove:?}"
            );
        }
        // The last try: the loop stops, and says why.
        let out = run_claimed(&pool, &Refuses(FOLDER_REFUSAL), &declared, &asked.line_id)
            .await
            .unwrap();
        let drove = drive::report_turn(&pool, &fx, &report_of(&asked.line_id, out))
            .await
            .unwrap();
        let Drove::Stopped(why) = drove else {
            panic!("the loop kept trying a refusal that does not pass: {drove:?}");
        };
        assert!(why.contains("Waiting will not change that"), "{why}");
        let snapshot = ledger::load(&pool, "b2").await.unwrap();
        assert_eq!(snapshot.row.status, Status::Failed);
        let line = the_line(&pool, &asked.line_id).await;
        assert_eq!(line.state, State::Settled);
        assert_eq!(line.outcome, Some(Ended::Silent));
        assert_eq!(snapshot.cards[0].spent_usd, 0.0, "nothing was billed");
        assert!(reader::view(&pool, "b2").await.unwrap()["waitsFor"].is_null());
        assert!(!drive::live(&asked.line_id));
    })
    .await;
}

#[tokio::test]
async fn the_view_says_a_refusal_that_does_not_pass_as_refused_and_a_wait_as_a_start() {
    quiet(async {
        let pool = pool().await;
        let fx = Script::default();
        mandate_with_cards(&pool, "b2v", &["red_green"]).await;
        started(&pool, "b2v", "/b2v").await;
        drive::drive(&pool, &fx, "b2v").await;
        let asked = fx.last();
        let out = run_claimed(&pool, &Refuses(FOLDER_REFUSAL), &declared, &asked.line_id)
            .await
            .unwrap();
        drive::report_turn(&pool, &fx, &report_of(&asked.line_id, out))
            .await
            .unwrap();
        let wait = reader::view(&pool, "b2v").await.unwrap()["waitsFor"].clone();
        assert_eq!(wait["kind"], "refused", "{wait}");
        assert_eq!(
            wait["why"],
            "The team cannot keep its data in this folder, because the agent could rewrite what is kept there."
        );
        // A refusal that passes, whose cause the app knows.
        mandate_with_cards(&pool, "b2w", &["red_green"]).await;
        started(&pool, "b2w", "/b2w").await;
        drive::drive(&pool, &fx, "b2w").await;
        let asked = fx.last();
        let out = run_claimed(
            &pool,
            &Refuses("Another code run is in progress in this data folder (process 4). Wait for it."),
            &declared,
            &asked.line_id,
        )
        .await
        .unwrap();
        drive::report_turn(&pool, &fx, &report_of(&asked.line_id, out))
            .await
            .unwrap();
        let wait = reader::view(&pool, "b2w").await.unwrap()["waitsFor"].clone();
        assert_eq!(wait["kind"], "start", "{wait}");
        assert_eq!(
            wait["why"],
            "Another run is using the team's data folder."
        );
    })
    .await;
}

/// A refusal the app does not know is not given up on, however often it
/// comes back: the closed side of the reading.
#[tokio::test]
async fn a_refusal_the_app_does_not_know_is_never_given_up_on() {
    quiet(async {
        let pool = pool().await;
        let fx = Script::default();
        mandate_with_cards(&pool, "b2u", &["red_green"]).await;
        started(&pool, "b2u", "/b2u").await;
        drive::drive(&pool, &fx, "b2u").await;
        for _ in 0..(causes::MAX_REFUSED_TRIES + 3) {
            let drove = refuse_again(&pool, &fx, "b2u", "Something nobody foresaw.").await;
            assert!(matches!(drove, Drove::Parked(_)), "{drove:?}");
        }
        assert_eq!(
            ledger::load(&pool, "b2u").await.unwrap().row.status,
            Status::Running
        );
        // Refused once more and read before it is handed again.
        let asked = fx.last();
        let out = run_claimed(
            &pool,
            &Refuses("Something nobody foresaw."),
            &declared,
            &asked.line_id,
        )
        .await
        .unwrap();
        drive::report_turn(&pool, &fx, &report_of(&asked.line_id, out))
            .await
            .unwrap();
        let wait = reader::view(&pool, "b2u").await.unwrap()["waitsFor"].clone();
        assert_eq!(wait["kind"], "start");
        assert_eq!(wait["why"], "Something nobody foresaw.");
    })
    .await;
}

/// A new claim clears what an earlier one handed back: a report of the old
/// claim, late, is not the new claim's.
#[tokio::test]
async fn a_new_claim_clears_what_an_earlier_one_handed_back() {
    quiet(async {
        let pool = pool().await;
        let fx = Script::default();
        mandate_with_cards(&pool, "b1e", &["red_green"]).await;
        started(&pool, "b1e", "/b1e").await;
        drive::drive(&pool, &fx, "b1e").await;
        let asked = fx.last();
        // A claim of an earlier life of this line was handed back and never
        // reported: its mark is stale.
        drive::claim_handed_back(&asked.line_id);
        assert!(super::executor::claim(&pool, &asked.line_id).await.is_ok());
        let late = TurnReport {
            line_id: asked.line_id.clone(),
            error: Some("Nothing ran.".into()),
            cost_usd: Some(0.0),
            not_started: true,
            ..Default::default()
        };
        assert_eq!(
            drive::report_turn(&pool, &fx, &late).await.unwrap(),
            Drove::Parked(asked.line_id.clone())
        );
        assert!(!the_line(&pool, &asked.line_id).await.detail["unstarted"].is_string());
    })
    .await;
}

/// "A few tries" is three: said in the surface and the ADR.
#[test]
fn a_few_tries_is_three() {
    assert_eq!(causes::MAX_REFUSED_TRIES, 3);
}

/// A run that hung until its deadline keeps the prudent reading, counted,
/// even when nothing was sent.
#[test]
fn a_run_that_hung_until_its_deadline_is_not_read_as_one_that_did_not_start() {
    let out = read(&failed_start_lines());
    assert!(super::executor::is_not_started(&out, 0, false));
    assert!(!super::executor::is_not_started(&out, 0, true));
    assert!(!super::executor::is_not_started(&out, 1, false));
}
