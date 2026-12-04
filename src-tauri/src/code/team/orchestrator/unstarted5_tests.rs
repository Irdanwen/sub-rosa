//! Pass 5 of C7.6: the low defects the audit of pass 4 found, and its tests.
//! Tries are counted per cause (B1), the cause is read from the exact forms
//! the app's own refusals begin with (B2), the deadline reading is fixed on
//! its whole grid (B3), a runtime that never launches is bounded like a
//! refusal that does not pass (B4), a turn given up on is not "silent" (B5),
//! and a loop given up on forgets its roles (B6).

use super::causes;
use super::drive::{self, Drove};
use super::executor::{is_not_started, never_reached_the_model, read, run_claimed, Outcome};
use super::ledger;
use super::reader;
use super::test_support::{mandate_with_cards, pool, started, Script, HANDOFF};
use super::turns::TurnReport;
use super::unstarted_tests::{declared, quiet, report_of, the_line, Refuses};
use super::{Outcome as Ended, State, Status};

const FOLDER: &str = "The data folder /d is inside /tmp, a folder the agent's jail can write: the step timeline kept there would be the agent's to rewrite. Pass a --data-dir outside it.";
const LOCKED: &str = "Another code run is in progress in this data folder (process 4). Wait for it, or use another --data-dir.";
const RUNTIME: &str = "Hermes backend did not become ready: error sending request";

/// One refusal of the turn the loop last asked, reported: the report's own
/// answer comes back, and the loop is not driven again.
async fn refuse_once(pool: &sqlx_sqlite::SqlitePool, fx: &Script, said: &'static str) -> Drove {
    let asked = fx.last();
    let out = run_claimed(pool, &Refuses(said), &declared, &asked.line_id)
        .await
        .unwrap();
    drive::report_turn(pool, fx, &report_of(&asked.line_id, out))
        .await
        .unwrap()
}

/// [`refuse_once`], then the loop driven again (the turn is handed again).
async fn refuse(
    pool: &sqlx_sqlite::SqlitePool,
    fx: &Script,
    mandate: &str,
    said: &'static str,
) -> Drove {
    let drove = refuse_once(pool, fx, said).await;
    if !matches!(drove, Drove::Stopped(_)) {
        drive::drive(pool, fx, mandate).await;
    }
    drove
}

// --- B2: the cause is read from exact forms --------------------------------------------

#[test]
fn a_runtime_failure_that_mentions_resolution_is_not_a_folder_refusal() {
    let cause = causes::of("Hermes backend did not become ready: the host cannot be resolved");
    assert_eq!(cause.kind, causes::Kind::Runtime);
    assert!(!cause.permanent, "{cause:?}");
}

#[test]
fn a_word_met_anywhere_in_a_message_is_not_a_cause() {
    for said in [
        "Something said the agent writes, and a folder cannot be resolved.",
        "The folder the agent's jail can write is another one.",
        "x cannot be resolved",
        "Retry: Another code run is in progress in this data folder",
        "Retry: The run lock could not be taken: busy",
        "The data folder is fine. Hermes backend did not become ready: x",
        "Pass an absolute --data-dir: x cannot be resolved. Pass an absolute --data-dir.",
        "Nothing about the folder: it is inside x, a folder the agent's jail can write: the step timeline kept there.",
        "The data folder /d cannot be resolved by anything.",
    ] {
        let cause = causes::of(said);
        assert_eq!(cause.kind, causes::Kind::Unknown, "{said}: {cause:?}");
        assert!(!cause.kind.bounded() && !cause.permanent, "{said}");
    }
    // A folder refusal must say its own fixed phrase after the folder.
    assert_eq!(
        causes::of("The data folder /d is fine, and nothing is wrong.").kind,
        causes::Kind::Unknown
    );
    // The causes of the run come before the folder, whatever the path says.
    assert_eq!(
        causes::of("The run lock could not be taken: The data folder x cannot be resolved. Pass an absolute --data-dir.").kind,
        causes::Kind::Locked
    );
}

// --- B1: tries are counted by cause ----------------------------------------------------

#[tokio::test]
async fn the_tries_of_a_refusal_that_does_not_pass_are_not_fed_by_refusals_that_pass() {
    quiet(async {
        let pool = pool().await;
        let fx = Script::default();
        mandate_with_cards(&pool, "p5a", &["red_green"]).await;
        started(&pool, "p5a", "/p5a").await;
        drive::drive(&pool, &fx, "p5a").await;
        for _ in 0..2 {
            let drove = refuse(&pool, &fx, "p5a", LOCKED).await;
            assert!(matches!(drove, Drove::Later(_)), "{drove:?}");
        }
        let line_id = fx.last().line_id;
        // The first try of the folder refusal is its first, not its third.
        let drove = refuse(&pool, &fx, "p5a", FOLDER).await;
        assert!(
            matches!(drove, Drove::Later(_)),
            "given up at its first try: {drove:?}"
        );
        let detail = the_line(&pool, &line_id).await.detail;
        assert_eq!(detail["tries_locked"], 2, "{detail}");
        assert_eq!(detail["tries_folder"], 1, "{detail}");
        // And it is given up on at its own third.
        refuse(&pool, &fx, "p5a", FOLDER).await;
        let drove = refuse(&pool, &fx, "p5a", FOLDER).await;
        assert!(matches!(drove, Drove::Stopped(_)), "{drove:?}");
    })
    .await;
}

#[test]
fn each_cause_has_its_own_key() {
    let keys = [
        causes::Kind::Folder,
        causes::Kind::Locked,
        causes::Kind::Runtime,
        causes::Kind::Unknown,
    ]
    .map(causes::Kind::key);
    for (i, a) in keys.iter().enumerate() {
        for b in &keys[i + 1..] {
            assert_ne!(a, b);
        }
    }
}

// --- B4: a runtime that never launches is bounded ---------------------------------------

#[tokio::test]
async fn a_runtime_that_never_launches_stops_the_loop_after_a_few_tries_and_says_so() {
    quiet(async {
        let pool = pool().await;
        let fx = Script::default();
        mandate_with_cards(&pool, "p5r", &["red_green"]).await;
        started(&pool, "p5r", "/p5r").await;
        drive::drive(&pool, &fx, "p5r").await;
        let asked = fx.last();
        for attempt in 1..causes::MAX_REFUSED_TRIES {
            let drove = refuse_once(&pool, &fx, RUNTIME).await;
            assert!(matches!(drove, Drove::Later(_)), "try {attempt}: {drove:?}");
            let wait = reader::view(&pool, "p5r").await.unwrap()["waitsFor"].clone();
            assert_eq!(wait["kind"], "runtime", "{wait}");
            assert_eq!(
                wait["why"],
                "The agent runtime did not answer when it was started."
            );
            drive::drive(&pool, &fx, "p5r").await;
        }
        let drove = refuse(&pool, &fx, "p5r", RUNTIME).await;
        let Drove::Stopped(why) = drove else {
            panic!("a runtime that never launches was retried for ever: {drove:?}");
        };
        assert_eq!(
            why,
            "The agent runtime does not start. The team stopped after a few tries, and nothing was billed."
        );
        let snapshot = ledger::load(&pool, "p5r").await.unwrap();
        assert_eq!(snapshot.row.status, Status::Failed);
        assert_eq!(snapshot.cards[0].spent_usd, 0.0, "nothing was billed");
        let line = the_line(&pool, &asked.line_id).await;
        assert_eq!(line.state, State::Settled);
        assert_eq!(line.cost_usd, 0.0);
    })
    .await;
}

#[tokio::test]
async fn a_turn_given_up_on_is_not_read_as_an_agent_that_said_nothing() {
    quiet(async {
        let pool = pool().await;
        let fx = Script::default();
        mandate_with_cards(&pool, "p5s", &["red_green"]).await;
        started(&pool, "p5s", "/p5s").await;
        drive::drive(&pool, &fx, "p5s").await;
        let asked = fx.last();
        for _ in 0..causes::MAX_REFUSED_TRIES {
            refuse(&pool, &fx, "p5s", FOLDER).await;
        }
        let line = the_line(&pool, &asked.line_id).await;
        assert_eq!(line.outcome, Some(Ended::Silent));
        let view = reader::view(&pool, "p5s").await.unwrap();
        let wire = view["lines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == asked.line_id.as_str())
            .unwrap()
            .clone();
        assert_eq!(wire["neverStarted"], true, "{wire}");
        let lane = reader::lane(&pool, &asked.line_id).await.unwrap();
        assert_eq!(lane["neverStarted"], true, "{lane}");
    })
    .await;
}

// --- B3: the deadline reading, on its whole grid ----------------------------------------

#[test]
fn the_rule_of_m1_is_exactly_one_corner_of_its_grid() {
    for forwarded in [0_u64, 1, 2, u64::MAX] {
        for error in [false, true] {
            for reply in [false, true] {
                for input in [false, true] {
                    for output in [false, true] {
                        for deadline in [false, true] {
                            let out = Outcome {
                                error: error.then(|| "x".to_string()),
                                reply: reply.then(|| "r".to_string()),
                                input_tokens: input.then_some(1),
                                output_tokens: output.then_some(1),
                                ..Default::default()
                            };
                            let free =
                                forwarded == 0 && error && !reply && !input && !output && !deadline;
                            assert_eq!(is_not_started(&out, forwarded, deadline), free);
                            assert_eq!(
                                never_reached_the_model(&out, forwarded),
                                forwarded == 0 && error && !reply && !input && !output
                            );
                        }
                    }
                }
            }
        }
    }
}

fn line(seq: u32, body: &str) -> String {
    format!(
        r#"{{"schema":1,"run_id":"run-a5","seq":{seq},"at":"2026-12-04T10:00:00.000Z",{body}}}"#
    )
}

#[test]
fn a_run_that_billed_then_failed_is_never_free_even_if_the_count_were_lost() {
    let lines = vec![
        line(
            1,
            r#""type":"run.started","engine":"hermes","model":"m","mode":"build","dir":"/w","resumed":false,"sandboxed":true,"session_id":"s""#,
        ),
        line(
            2,
            r#""type":"usage","input_tokens":100,"output_tokens":10,"cached_tokens":0,"cost_usd":0.01,"estimated":false"#,
        ),
        line(
            3,
            r#""type":"run.finished","status":"failed","reason":"boom","turns":1"#,
        ),
    ];
    let out = read(&lines);
    assert!(out.input_tokens.is_some(), "{out:?}");
    assert!(!is_not_started(&out, 0, false), "{out:?}");
}

// --- B6: a loop given up on forgets its roles -------------------------------------------

#[tokio::test]
async fn a_loop_given_up_on_forgets_the_roles_bound_to_its_runs() {
    use crate::code::team::guard::{bind, standing, Standing};
    quiet(async {
        let pool = pool().await;
        let fx = Script::default();
        mandate_with_cards(&pool, "p5g", &["proof", "proof"]).await;
        started(&pool, "p5g", "/p5g").await;
        assert!(matches!(
            drive::drive(&pool, &fx, "p5g").await,
            Drove::Parked(_)
        ));
        let roster = crate::code::team::roles::Roster::frozen(
            "power",
            &[("builder".to_string(), "kimi-k2-7-code".to_string())],
        );
        let (spawn, stored, run) = ("spawn-p5g", "stored-p5g", "run-p5g");
        bind(spawn, stored, "builder", run, &roster).unwrap();
        let bound = || matches!(standing(Some(spawn), stored, &[]), Standing::Bound(_));
        drive::report_turn(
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
        assert!(bound());
        let mut last = None;
        for _ in 0..causes::MAX_REFUSED_TRIES {
            last = Some(refuse(&pool, &fx, "p5g", FOLDER).await);
        }
        assert!(matches!(last, Some(Drove::Stopped(_))), "{last:?}");
        assert!(
            !bound(),
            "the loop was given up on and its role stays bound"
        );
    })
    .await;
}
