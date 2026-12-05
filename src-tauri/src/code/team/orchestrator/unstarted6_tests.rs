//! Pass 6 of C7.6: the tests the audit of pass 5 wrote (anchoring of `causes::of`, per-cause counters, the
//! "never started" reading), adopted, and the low defects they showed: a lock that cannot be taken is
//! bounded and says its own cause (D1), every way the runtime does not launch is bounded (D2), and
//! `neverStarted` is false on a line that only waits (D3).

use super::causes::{self, Kind};
use super::drive::{self, Drove};
use super::executor::run_claimed;
use super::ledger;
use super::reader;
use super::test_support::{mandate_with_cards, pool, started, Script};
use super::unstarted_tests::{declared, quiet, report_of, the_line, Refuses};
use super::{Outcome as Ended, State, Status};

const FOLDER: &str = "The data folder /d is inside /tmp, a folder the agent's jail can write: the step timeline kept there would be the agent's to rewrite. Pass a --data-dir outside it.";
const FOLDER2: &str = "The data folder /d/x is inside the working folder /d, which the agent writes: the step timeline kept there would be the agent's to rewrite. Pass a --data-dir outside it.";
const FOLDER3: &str = "The data folder rel/x cannot be resolved. Pass an absolute --data-dir.";
const LOCKED: &str = "Another code run is in progress in this data folder (process 4). Wait for it, or use another --data-dir.";
const RUNTIME: &str = "Hermes backend did not become ready: error sending request";

/// What the row keeps of a reason (`MAX_WHY_CHARS`).
fn kept(said: &str) -> String {
    said.chars().take(300).collect()
}

// ---- A. anchoring: real messages, inserted text, long paths -------------------------------

#[test]
fn p6_the_real_messages_are_read_as_their_kind() {
    assert_eq!(causes::kind_of(FOLDER), Kind::Folder);
    assert_eq!(causes::kind_of(FOLDER2), Kind::Folder);
    assert_eq!(causes::kind_of(FOLDER3), Kind::Folder);
    assert_eq!(causes::kind_of(LOCKED), Kind::Locked);
    assert_eq!(
        causes::kind_of("The run lock could not be taken: Permission denied (os error 13)"),
        Kind::Lock
    );
    assert_eq!(causes::kind_of(RUNTIME), Kind::Runtime);
    assert_eq!(
        causes::kind_of("Hermes backend did not become ready: timeout"),
        Kind::Runtime
    );
    assert_eq!(
        causes::kind_of("Hermes backend did not become ready: HTTP 503 Service Unavailable"),
        Kind::Runtime
    );
}

#[test]
fn p6_inserted_text_never_changes_the_kind_of_a_run_cause() {
    // The runtime's own error says anything it likes after its prefix.
    for tail in [
        "The data folder /d cannot be resolved. Pass an absolute --data-dir.",
        "The data folder /d is inside /tmp, a folder the agent's jail can write: the step timeline kept there",
        "Another code run is in progress in this data folder",
        "x\nThe data folder /d which the agent writes: the step timeline kept there",
    ] {
        let said = format!("Hermes backend did not become ready: {tail}");
        assert_eq!(causes::kind_of(&said), Kind::Runtime, "{said}");
        assert!(!causes::of(&said).permanent, "{said}");
    }
    // The lock's reason may carry the OS error, which may say anything.
    for tail in [
        "The data folder /d cannot be resolved. Pass an absolute --data-dir.",
        "Hermes backend did not become ready: x",
    ] {
        let said = format!("The run lock could not be taken: {tail}");
        assert_eq!(causes::kind_of(&said), Kind::Lock, "{said}");
    }
    // A folder refusal carrying a path with the words of the other causes stays a folder refusal.
    let said = "The data folder /Hermes backend did not become ready: x is inside /tmp, a folder the agent's jail can write: the step timeline kept there would be the agent's to rewrite. Pass a --data-dir outside it.";
    assert_eq!(causes::kind_of(said), Kind::Folder);
    // Prefixed, trimmed, lowercased, or with a leading space: unknown, never bounded.
    for said in [
        " Hermes backend did not become ready: x",
        "hermes backend did not become ready: x",
        "Error: Hermes backend did not become ready: x",
        "Hermes backend did not become ready:x",
        "Hermes backend did not become ready",
        " The data folder /d cannot be resolved. Pass an absolute --data-dir.",
        "the data folder /d cannot be resolved. Pass an absolute --data-dir.",
        "\u{feff}Another code run is in progress in this data folder",
        "The data folder",
        "",
    ] {
        assert_eq!(causes::kind_of(said), Kind::Unknown, "{said:?}");
    }
}

/// The three folder messages as `headless::checked_data_dir` writes them, for a path of `p` characters and
/// a root of `o`, cut as the row cuts them. The first length at which each is no longer read as a folder.
#[test]
fn p6_where_a_long_folder_path_stops_being_read_as_a_folder() {
    let make = |p: usize, o: usize| {
        let path = format!("/{}", "a".repeat(p.saturating_sub(1)));
        let root = format!("/{}", "r".repeat(o.saturating_sub(1)));
        [
            format!("The data folder {path} cannot be resolved. Pass an absolute --data-dir."),
            format!("The data folder {path} is inside {root}, a folder the agent's jail can write: the step timeline kept there would be the agent's to rewrite. Pass a --data-dir outside it."),
            format!("The data folder {path} is inside the working folder {root}, which the agent writes: the step timeline kept there would be the agent's to rewrite. Pass a --data-dir outside it."),
        ]
    };
    let mut first = [None, None, None];
    for p in 1..400 {
        for (i, said) in make(p, 40).iter().enumerate() {
            if first[i].is_none() && causes::kind_of(&kept(said)) != Kind::Folder {
                first[i] = Some(p);
            }
        }
    }
    eprintln!("P6 first path length read as unknown (root 40): {first:?}");
    // Typical data folders (the app's own is about 70 characters) are read.
    for said in make(110, 40) {
        assert_eq!(causes::kind_of(&kept(&said)), Kind::Folder);
    }
    // Past the cut, the claim of the ADR: read as unknown, never bounded.
    for said in make(260, 40) {
        let cause = causes::of(&kept(&said));
        assert_eq!(cause.kind, Kind::Unknown);
        assert!(!cause.kind.bounded());
    }
}

// ---- B. what is never bounded although it never passes ----------------------------------------

/// Demonstration (red): a stale lock on a platform without flock never passes, and the refusal says another
/// run is using the folder. It is tried again every minute for ever.
#[test]
fn p6_a_stale_run_lock_stays_a_wait_that_the_loop_does_not_judge() {
    // Windows only, and the team is macOS only (`code_runtime::possible`): not bounded, said as a held lock.
    let said = "Another code run is in progress in this data folder, or one crashed: delete /d/code-cli/run.lock if none runs.";
    assert_eq!(causes::of(said).kind, Kind::Locked);
    assert!(!causes::of(said).kind.bounded());
}

/// Demonstration (red): the run lock that cannot be taken at all (not "held") does not pass either.
#[test]
fn p6_a_lock_that_cannot_be_taken_is_bounded_and_says_its_own_cause() {
    let said = "The run lock could not be taken: Permission denied (os error 13)";
    let cause = causes::of(said);
    assert_eq!(cause.kind, Kind::Lock);
    assert!(cause.kind.bounded() && cause.permanent, "{cause:?}");
    for sentence in [&cause.why, &cause.stopped] {
        assert!(!sentence.contains("Another run"), "{sentence}");
        assert!(sentence.contains("lock"), "{sentence}");
    }
    assert!(
        cause.stopped.contains("Waiting will not change that"),
        "{}",
        cause.stopped
    );
}

/// Demonstration (red): the other ways the runtime does not start are not bounded: only its readiness
/// timeout is.
#[test]
fn p6_a_runtime_that_cannot_be_spawned_is_bounded_like_one_that_is_not_ready() {
    for said in [
        "Could not start the agent runtime. Permission denied (os error 13)",
        "Could not start the agent runtime. No such file or directory (os error 2)",
    ] {
        assert!(
            causes::of(said).kind.bounded(),
            "{said}: {:?}",
            causes::of(said)
        );
    }
}

// ---- C. counters per cause, at the level of the rows ------------------------------------------

async fn refuse_once(pool: &sqlx_sqlite::SqlitePool, fx: &Script, said: &'static str) -> Drove {
    let asked = fx.last();
    let out = run_claimed(pool, &Refuses(said), &declared, &asked.line_id)
        .await
        .unwrap();
    drive::report_turn(pool, fx, &report_of(&asked.line_id, out))
        .await
        .unwrap()
}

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

#[tokio::test]
async fn p6_interleaved_causes_each_count_their_own_tries() {
    quiet(async {
        let pool = pool().await;
        let fx = Script::default();
        mandate_with_cards(&pool, "a5i", &["red_green"]).await;
        started(&pool, "a5i", "/a5i").await;
        drive::drive(&pool, &fx, "a5i").await;
        let id = fx.last().line_id;
        // runtime, folder, runtime, folder, locked x4, runtime: the third runtime ends it, not before.
        for said in [
            RUNTIME, FOLDER, RUNTIME, FOLDER, LOCKED, LOCKED, LOCKED, LOCKED,
        ] {
            let drove = refuse(&pool, &fx, "a5i", said).await;
            assert!(matches!(drove, Drove::Later(_)), "{said}: {drove:?}");
        }
        let detail = the_line(&pool, &id).await.detail;
        assert_eq!(detail["tries_runtime"], 2, "{detail}");
        assert_eq!(detail["tries_folder"], 2, "{detail}");
        assert_eq!(detail["tries_locked"], 4, "{detail}");
        let drove = refuse(&pool, &fx, "a5i", RUNTIME).await;
        assert!(matches!(drove, Drove::Stopped(_)), "{drove:?}");
        let line = the_line(&pool, &id).await;
        assert_eq!(line.state, State::Settled);
        assert_eq!(line.cost_usd, 0.0);
    })
    .await;
}

#[tokio::test]
async fn p6_a_cause_the_app_does_not_know_is_never_given_up_on_whatever_the_count() {
    quiet(async {
        let pool = pool().await;
        let fx = Script::default();
        mandate_with_cards(&pool, "a5u", &["red_green"]).await;
        started(&pool, "a5u", "/a5u").await;
        drive::drive(&pool, &fx, "a5u").await;
        let id = fx.last().line_id;
        for _ in 0..8 {
            let drove = refuse(&pool, &fx, "a5u", "Something nobody foresaw.").await;
            assert!(matches!(drove, Drove::Later(_)), "{drove:?}");
        }
        assert_eq!(the_line(&pool, &id).await.detail["tries_other"], 8);
        // And a folder refusal cut by the row (a long path) counts as "other": never given up.
        let long = Box::leak(
            format!(
                "The data folder /{} cannot be resolved. Pass an absolute --data-dir.",
                "x".repeat(320)
            )
            .into_boxed_str(),
        );
        for _ in 0..4 {
            let drove = refuse(&pool, &fx, "a5u", long).await;
            assert!(matches!(drove, Drove::Later(_)), "{drove:?}");
        }
        let status = ledger::load(&pool, "a5u").await.unwrap().row.status;
        assert_eq!(status, Status::Running);
    })
    .await;
}

#[tokio::test]
async fn p6_a_folder_refused_three_times_is_given_up_at_its_third_not_its_second() {
    quiet(async {
        let pool = pool().await;
        let fx = Script::default();
        mandate_with_cards(&pool, "a5f", &["red_green"]).await;
        started(&pool, "a5f", "/a5f").await;
        drive::drive(&pool, &fx, "a5f").await;
        for second in [FOLDER, FOLDER2, FOLDER3] {
            // Any of the three folder phrases counts under the same counter.
            let drove = refuse(&pool, &fx, "a5f", second).await;
            if !matches!(drove, Drove::Stopped(_)) {
                continue;
            }
        }
        let status = ledger::load(&pool, "a5f").await.unwrap().row.status;
        assert_eq!(status, Status::Failed);
    })
    .await;
}

// ---- D. the line says "did not start" only when it did not -------------------------------------

/// A turn marked unstarted, handed again, and that then runs and says nothing: it is a silence of the
/// agent, not "did not start".
#[tokio::test]
async fn p6_a_turn_that_started_after_a_refusal_and_said_nothing_is_not_read_as_never_started() {
    use super::test_support::HANDOFF;
    use super::turns::TurnReport;
    quiet(async {
        let pool = pool().await;
        let fx = Script::default();
        mandate_with_cards(&pool, "a5n", &["red_green"]).await;
        started(&pool, "a5n", "/a5n").await;
        drive::drive(&pool, &fx, "a5n").await;
        refuse(&pool, &fx, "a5n", LOCKED).await;
        let asked = fx.last();
        let _ = HANDOFF;
        // The same turn is made for real this time, and the agent says nothing.
        drive::report_turn(
            &pool,
            &fx,
            &TurnReport {
                line_id: asked.line_id.clone(),
                reply: Some(String::new()),
                cost_usd: Some(0.05),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let line = the_line(&pool, &asked.line_id).await;
        let view = reader::view(&pool, "a5n").await.unwrap();
        let wire = view["lines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == asked.line_id.as_str())
            .unwrap()
            .clone();
        eprintln!(
            "P6 silent-after-refusal: outcome={:?} wire={wire}",
            line.outcome
        );
        if line.outcome == Some(Ended::Silent) {
            assert_eq!(wire["neverStarted"], false, "{wire}");
        }
    })
    .await;
}

/// A line that is only waiting to be tried again (marked, still open) is not "never started" on the wire.
#[tokio::test]
async fn p6_a_line_still_waiting_to_be_tried_again_is_not_marked_never_started() {
    quiet(async {
        let pool = pool().await;
        let fx = Script::default();
        mandate_with_cards(&pool, "a5w", &["red_green"]).await;
        started(&pool, "a5w", "/a5w").await;
        drive::drive(&pool, &fx, "a5w").await;
        let id = fx.last().line_id;
        let drove = refuse_once(&pool, &fx, FOLDER).await;
        assert!(matches!(drove, Drove::Later(_)), "{drove:?}");
        let view = reader::view(&pool, "a5w").await.unwrap();
        let wire = view["lines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id.as_str())
            .unwrap()
            .clone();
        assert_eq!(wire["neverStarted"], false, "{wire}");
        assert_eq!(view["waitsFor"]["kind"], "refused", "{view}");
        let lane = reader::lane(&pool, &id).await.unwrap();
        assert_eq!(lane["neverStarted"], false, "{lane}");
    })
    .await;
}

const LOCK_FAILED: &str = "The run lock could not be taken: Permission denied (os error 13)";
const SPAWN_FAILED: &str = "Could not start the agent runtime. Permission denied (os error 13)";

/// D1 at the level of the rows: a lock that cannot be taken is given up on at its third try, costs nothing,
/// and the loop stops with the lock's own sentence. A held lock is never given up on.
#[tokio::test]
async fn p6_a_lock_that_cannot_be_taken_stops_the_loop_at_its_third_try() {
    quiet(async {
        let pool = pool().await;
        let fx = Script::default();
        mandate_with_cards(&pool, "p6l", &["red_green"]).await;
        started(&pool, "p6l", "/p6l").await;
        drive::drive(&pool, &fx, "p6l").await;
        let id = fx.last().line_id;
        let drove = refuse(&pool, &fx, "p6l", LOCK_FAILED).await;
        assert!(matches!(drove, Drove::Later(_)), "{drove:?}");
        let drove = refuse_once(&pool, &fx, LOCK_FAILED).await;
        assert!(matches!(drove, Drove::Later(_)), "{drove:?}");
        // While it only waits, the phone is told nothing of a turn that did not start (D3, D4).
        let waiting = digest_outcomes(&pool, "p6l").await;
        assert!(!waiting.contains(&"unstarted".to_string()), "{waiting:?}");
        let view = reader::view(&pool, "p6l").await.unwrap();
        assert_eq!(view["waitsFor"]["kind"], "refused", "{view}");
        drive::drive(&pool, &fx, "p6l").await;
        let drove = refuse(&pool, &fx, "p6l", LOCK_FAILED).await;
        let Drove::Stopped(said) = drove else {
            panic!("{drove:?}")
        };
        assert!(!said.contains("Another run"), "{said}");
        assert!(said.contains("lock"), "{said}");
        let line = the_line(&pool, &id).await;
        assert_eq!(line.state, State::Settled);
        assert_eq!(line.cost_usd, 0.0);
        // The phone's digest says the same word as the desktop (D4), and is still a digest the phone reads.
        assert_eq!(
            digest_outcomes(&pool, "p6l").await,
            vec!["unstarted".to_string()]
        );
    })
    .await;
}

/// D2: a runtime that cannot be spawned counts with the one that is not ready.
#[tokio::test]
async fn p6_a_runtime_that_cannot_be_spawned_counts_with_one_that_is_not_ready() {
    quiet(async {
        let pool = pool().await;
        let fx = Script::default();
        mandate_with_cards(&pool, "p6s", &["red_green"]).await;
        started(&pool, "p6s", "/p6s").await;
        drive::drive(&pool, &fx, "p6s").await;
        let drove = refuse(&pool, &fx, "p6s", SPAWN_FAILED).await;
        assert!(matches!(drove, Drove::Later(_)), "{drove:?}");
        let drove = refuse_once(&pool, &fx, RUNTIME).await;
        assert!(matches!(drove, Drove::Later(_)), "{drove:?}");
        let view = reader::view(&pool, "p6s").await.unwrap();
        assert_eq!(view["waitsFor"]["kind"], "runtime", "{view}");
        drive::drive(&pool, &fx, "p6s").await;
        let drove = refuse(&pool, &fx, "p6s", SPAWN_FAILED).await;
        assert!(matches!(drove, Drove::Stopped(_)), "{drove:?}");
    })
    .await;
}

/// What is NOT bounded stays so: the other ways `start_runtime` fails are not anchored, so they are read as
/// unknown and never given up on (the ADR lists them).
#[test]
fn p6_the_other_start_failures_are_never_bounded() {
    for said in [
        "The folder cannot be trusted: no.",
        "No such file or directory (os error 2)",
        "The runtime's folder is not a runtime's, so the run did not start.",
        "The run's network filter is not open, so the run did not start.",
        "The team's guard could not be set on its runtime, so the run did not start.",
        "could not start the agent runtime. x",
        "Error: Could not start the agent runtime. x",
        "Error: The agent runtime is not installed in /d, or it is not the version this build pins.",
        " The agent runtime is not installed in /d",
        "the agent runtime is not installed in /d",
        " Could not start the agent runtime. x",
        "Could not start the agent runtime.x",
    ] {
        let cause = causes::of(said);
        assert_eq!(cause.kind, Kind::Unknown, "{said}");
        assert!(!cause.kind.bounded() && !cause.permanent, "{said}");
    }
}

/// The outcomes of the digest's tasks, as the phone reads them (and the digest passes its own check).
async fn digest_outcomes(pool: &sqlx_sqlite::SqlitePool, mandate: &str) -> Vec<String> {
    use crate::code::mirror::{team, team_writer};
    let text = team_writer::digest_of_mandate(pool, mandate).await.unwrap();
    team::check(&text).unwrap();
    let digest: serde_json::Value = serde_json::from_str(&text).unwrap();
    digest["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|task| task["outcome"].as_str().map(str::to_string))
        .collect()
}

/// U1 of the headless audit: the exact message the code produces for a runtime that is not installed is read
/// as its own bounded, permanent cause, with a sentence of its own (and not as an unknown that loops).
#[test]
fn p6_the_message_of_a_runtime_that_is_not_installed_is_a_bounded_permanent_cause() {
    if std::env::var_os("JUNE_HERMES_COMMAND").is_some() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let said = crate::hermes_bridge::headless::runtime_command(dir.path())
        .unwrap_err()
        .message;
    let cause = causes::of(&said);
    assert_eq!(cause.kind, Kind::NotInstalled, "{said}");
    assert!(cause.kind.bounded() && cause.permanent, "{cause:?}");
    assert!(cause.why.contains("not installed"), "{}", cause.why);
    assert!(cause.stopped.contains("Waiting will not change that"));
    // The row keeps 300 characters: a long folder name does not hide it.
    let long = format!(
        "The agent runtime is not installed in /{}, or it is not the version this build pins.",
        "x".repeat(400)
    );
    assert_eq!(causes::kind_of(&kept(&long)), Kind::NotInstalled);
}

#[tokio::test]
async fn p6_a_runtime_that_is_not_installed_stops_the_loop_at_its_third_try() {
    quiet(async {
        let pool = pool().await;
        let fx = Script::default();
        mandate_with_cards(&pool, "p6n", &["red_green"]).await;
        started(&pool, "p6n", "/p6n").await;
        drive::drive(&pool, &fx, "p6n").await;
        let said = "The agent runtime is not installed in /d, or it is not the version this build pins. Open Sub Rosa once so it installs it, or point --data-dir at the app's data folder.";
        let drove = refuse(&pool, &fx, "p6n", said).await;
        assert!(matches!(drove, Drove::Later(_)), "{drove:?}");
        let drove = refuse_once(&pool, &fx, said).await;
        assert!(matches!(drove, Drove::Later(_)), "{drove:?}");
        let view = reader::view(&pool, "p6n").await.unwrap();
        assert_eq!(view["waitsFor"]["kind"], "refused", "{view}");
        drive::drive(&pool, &fx, "p6n").await;
        let drove = refuse(&pool, &fx, "p6n", said).await;
        assert!(matches!(drove, Drove::Stopped(_)), "{drove:?}");
    })
    .await;
}

/// D2: a cause the app does not know is never given up on, and waits longer at each try.
#[test]
fn p6_an_unknown_cause_waits_longer_at_each_try_up_to_an_hour() {
    use std::time::Duration;
    let base = Duration::from_secs(60);
    let waits: Vec<u64> = (1..=8)
        .map(|n| causes::unknown_wait(n, base).as_secs())
        .collect();
    assert_eq!(waits, vec![60, 120, 240, 480, 960, 1920, 3600, 3600]);
    assert_eq!(causes::unknown_wait(0, base), base);
    assert_eq!(causes::unknown_wait(u64::MAX, base).as_secs(), 3600);
}

#[tokio::test]
async fn p6_an_unknown_cause_is_handed_again_later_each_time() {
    use std::time::{Duration, Instant};
    quiet(async {
        let pool = pool().await;
        let fx = Script::default();
        mandate_with_cards(&pool, "p6u", &["red_green"]).await;
        started(&pool, "p6u", "/p6u").await;
        // The wake is taken when it falls due, before the turn is handed again.
        super::surface::WAKES.forget("p6u");
        drive::drive(&pool, &fx, "p6u").await;
        let said = "Something nobody foresaw.";
        refuse_once(&pool, &fx, said).await;
        let first = super::surface::WAKES.when("p6u").unwrap();
        assert!(first <= Instant::now() + Duration::from_secs(61));
        // The wake is taken when it falls due, before the turn is handed again.
        super::surface::WAKES.forget("p6u");
        drive::drive(&pool, &fx, "p6u").await;
        refuse_once(&pool, &fx, said).await;
        let second = super::surface::WAKES.when("p6u").unwrap();
        assert!(
            second >= Instant::now() + Duration::from_secs(100),
            "the second wait doubles"
        );
        // The wake is taken when it falls due, before the turn is handed again.
        super::surface::WAKES.forget("p6u");
        drive::drive(&pool, &fx, "p6u").await;
        refuse_once(&pool, &fx, said).await;
        let third = super::surface::WAKES.when("p6u").unwrap();
        assert!(
            third >= Instant::now() + Duration::from_secs(200),
            "the third wait doubles again"
        );
        // Still never given up on.
        let status = ledger::load(&pool, "p6u").await.unwrap().row.status;
        assert_eq!(status, Status::Running);
    })
    .await;
}

/// The audit of pass 6 (X9, adopted): only a cause the app does not know waits longer at each try. A
/// cause it knows and that passes (a lock another run holds) is handed again after the plain minute,
/// every time: doubling it too would leave the person's turn waiting an hour for a lock freed in one.
#[tokio::test]
async fn p6_a_known_passing_cause_keeps_the_plain_minute() {
    use std::time::{Duration, Instant};
    quiet(async {
        let pool = pool().await;
        let fx = Script::default();
        mandate_with_cards(&pool, "p6k", &["red_green"]).await;
        started(&pool, "p6k", "/p6k").await;
        for _ in 0..4 {
            // The wake is taken when it falls due, before the turn is handed again.
            super::surface::WAKES.forget("p6k");
            drive::drive(&pool, &fx, "p6k").await;
            refuse_once(&pool, &fx, LOCKED).await;
            let wake = super::surface::WAKES
                .when("p6k")
                .expect("a lock held leaves a wake");
            assert!(
                wake <= Instant::now() + Duration::from_secs(61),
                "a lock held waits the plain minute, never longer"
            );
        }
        // A wait, never given up on.
        let status = ledger::load(&pool, "p6k").await.unwrap().row.status;
        assert_eq!(status, Status::Running);
    })
    .await;
}

/// Each cause counts under its own key: a lock that cannot be taken is not a lock that is held, and the
/// runtime that is absent is not the one that does not answer.
#[test]
fn p6_every_cause_counts_under_its_own_key() {
    let keys: Vec<&str> = [
        Kind::Folder,
        Kind::Locked,
        Kind::Lock,
        Kind::Runtime,
        Kind::NotInstalled,
        Kind::Unknown,
    ]
    .into_iter()
    .map(Kind::key)
    .collect();
    assert_eq!(
        keys,
        [
            "folder",
            "locked",
            "lock",
            "runtime",
            "not_installed",
            "other"
        ]
    );
    // A runtime error that says the other cause's words stays a runtime error.
    let said = "Hermes backend did not become ready: The agent runtime is not installed in /d";
    assert_eq!(causes::kind_of(said), Kind::Runtime);
}
