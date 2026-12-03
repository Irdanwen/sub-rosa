//! Pass 3 of C7.5: the low defects of the confirmation audit (N-A to N-E, E3,
//! E6). Each test fails on the code of pass 2 and holds on the real layout of
//! the rows; the survivors of the audit's mutants (N12, N15, N16, N18, N27)
//! each have the test that kills them.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::json;
use sqlx::query::query;
use sqlx_sqlite::SqlitePool;

use super::drive::{self, Drove, Effects, Work};
use super::ledger::{self, LoadError};
use super::surface::{Hello, Relaunch, Surface, Wakes, ALL, LEASE, WAKES};
use super::test_support::{
    answer, card_id, file_pool, mandate_with_cards, paused, pool, seats, started, until, Script,
    CHECKS, HANDOFF,
};
use super::turns::{TurnReport, TurnRequest};
use super::verdict::{Case, Judged};
use super::{Outcome, State, Status, TURN_DEADLINE};
use crate::domain::types::AppError;

/// A database that answers "busy" at once, like the app's under a writer.
async fn busy_pool(dir: &std::path::Path) -> SqlitePool {
    let path = dir.join("june.db");
    let pool = sqlx_sqlite::SqlitePoolOptions::new()
        .max_connections(4)
        .connect_with(
            crate::db::open::options(&path)
                .create_if_missing(true)
                .busy_timeout(Duration::ZERO),
        )
        .await
        .unwrap();
    crate::db::migrations::run_migrations(&pool).await.unwrap();
    pool
}

fn busy() -> AppError {
    AppError::new("code_team_loop_busy", "database is locked")
}

async fn states_of(pool: &SqlitePool, mandate: &str, role: &str) -> Vec<(State, Option<Outcome>)> {
    ledger::load(pool, mandate)
        .await
        .unwrap()
        .lines
        .into_iter()
        .filter(|line| line.role == role)
        .map(|line| (line.state, line.outcome))
        .collect()
}

// --- N-A: the verdict waits for the surface too --------------------------------

#[tokio::test]
async fn a_surface_lost_while_the_builder_works_holds_the_verdict_back_until_it_listens() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["proof"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    drive::drive(&pool, &fx, "m1").await;
    // The window loses its lease while the builder works, then reports.
    *fx.no_surface.lock().unwrap() = true;
    let drove = answer(&pool, &fx, HANDOFF).await;
    assert!(matches!(drove, Drove::Later(_)), "{drove:?}");
    assert!(
        states_of(&pool, "m1", "verdict").await.is_empty(),
        "a verdict was reserved with no surface"
    );
    assert_eq!(*fx.judge_calls.lock().unwrap(), 0, "a verdict was paid");
    let snapshot = ledger::load(&pool, "m1").await.unwrap();
    assert_eq!(snapshot.row.status, Status::Running);
    assert_eq!(snapshot.cards[0].spent_usd, 0.2, "only the builder's turn");
    // A sweep with no surface changes nothing either.
    drive::forget_process_of(&pool).await;
    let swept = drive::resume_pool(&pool, &fx).await;
    assert!(matches!(swept[0].1, Drove::Later(_)), "{swept:?}");
    assert_eq!(*fx.judge_calls.lock().unwrap(), 0);
    // The surface comes back: the verdict is made, once.
    *fx.no_surface.lock().unwrap() = false;
    drive::drive(&pool, &fx, "m1").await;
    assert_eq!(*fx.judge_calls.lock().unwrap(), 1);
    assert_eq!(states_of(&pool, "m1", "verdict").await.len(), 1);
}

// --- N-B: a report that failed after its answer was kept -----------------------

#[tokio::test]
async fn a_report_whose_step_failed_after_its_answer_was_kept_takes_the_step_at_its_next_try() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    drive::drive(&pool, &fx, "m1").await;
    let turn = fx.last();
    // What a report leaves when its write after the claim failed: the answer
    // is kept (and counted), the app's step on it is not made.
    let line = ledger::line(&pool, &turn.line_id).await.unwrap().unwrap();
    assert!(
        ledger::answer(&pool, &turn.line_id, CHECKS, 0.2, &line.detail)
            .await
            .unwrap()
    );
    drive::forget_process_of(&pool).await;
    let report = TurnReport {
        line_id: turn.line_id.clone(),
        reply: Some(CHECKS.into()),
        cost_usd: Some(0.2),
        ..Default::default()
    };
    // The window tries again: the step is made now, not at the next launch.
    let drove = drive::report_turn(&pool, &fx, &report).await.unwrap();
    assert!(matches!(drove, Drove::Parked(_)), "{drove:?}");
    let kept = ledger::line(&pool, &turn.line_id).await.unwrap().unwrap();
    assert_eq!(kept.state, State::Settled);
    assert_eq!(kept.outcome, Some(Outcome::Adopted));
    assert_eq!(fx.emitted().len(), 2, "the builder's turn goes out");
    assert_eq!(fx.last().role, "builder");
    // Counted once, and a third try changes nothing.
    drive::report_turn(&pool, &fx, &report).await.unwrap();
    assert_eq!(fx.emitted().len(), 2);
    let spent = ledger::load(&pool, "m1").await.unwrap().cards[0].spent_usd;
    assert!((spent - 0.2).abs() < 1e-9, "{spent}");
}

#[tokio::test]
async fn a_report_for_an_answered_line_of_a_loop_that_is_not_running_makes_no_step() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    drive::drive(&pool, &fx, "m1").await;
    let turn = fx.last();
    let line = ledger::line(&pool, &turn.line_id).await.unwrap().unwrap();
    assert!(
        ledger::answer(&pool, &turn.line_id, CHECKS, 0.2, &line.detail)
            .await
            .unwrap()
    );
    drive::forget_process_of(&pool).await;
    query("UPDATE code_team_loops SET status = 'stopped' WHERE mandate_id = 'm1'")
        .execute(&pool)
        .await
        .unwrap();
    let drove = drive::report_turn(
        &pool,
        &fx,
        &TurnReport {
            line_id: turn.line_id.clone(),
            reply: Some(CHECKS.into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(drove, Drove::Parked(turn.line_id.clone()));
    let kept = ledger::line(&pool, &turn.line_id).await.unwrap().unwrap();
    assert_eq!(kept.state, State::Answered, "a stopped loop took a step");
    assert_eq!(fx.emitted().len(), 1);
}

#[tokio::test]
async fn a_report_whose_step_cannot_be_made_leaves_a_wake_for_the_next_hello() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    drive::drive(&pool, &fx, "m1").await;
    let turn = fx.last();
    // The cards' log cannot be read: the app's step on the answer fails.
    query("PRAGMA foreign_keys = OFF")
        .execute(&pool)
        .await
        .unwrap();
    query("DROP TABLE code_team_task_log")
        .execute(&pool)
        .await
        .unwrap();
    WAKES.forget("m1");
    let failed = drive::report_turn(
        &pool,
        &fx,
        &TurnReport {
            line_id: turn.line_id.clone(),
            reply: Some(CHECKS.into()),
            ..Default::default()
        },
    )
    .await;
    assert!(failed.is_err());
    let line = ledger::line(&pool, &turn.line_id).await.unwrap().unwrap();
    assert_eq!(line.state, State::Answered, "the answer is kept");
    let when = WAKES.when("m1").expect("a wake was left");
    assert!(when <= Instant::now());
    WAKES.forget("m1");
}

// --- N-D: the survivors of the audit's mutants ---------------------------------

/// N15: a read that is busy for a moment is waited out, a plain one is not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn load_retrying_waits_out_a_busy_read_and_load_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let pool = busy_pool(dir.path()).await;
    mandate_with_cards(&pool, "m1", &["proof"]).await;
    started(&pool, "m1", "/t1").await;
    let mut holder = pool.begin_with("BEGIN EXCLUSIVE").await.unwrap();
    query("UPDATE code_team_loops SET waiting = waiting WHERE mandate_id = 'm1'")
        .execute(&mut *holder)
        .await
        .unwrap();
    let plain = ledger::load(&pool, "m1").await;
    assert!(
        matches!(&plain, Err(LoadError::Db(error)) if ledger::transient(error)),
        "the plain read should be busy: {:?}",
        plain.as_ref().err()
    );
    let reading = {
        let pool = pool.clone();
        tokio::spawn(async move {
            ledger::load_retrying(&pool, "m1")
                .await
                .map(|snapshot| snapshot.lines.len())
                .map_err(|error| format!("{error:?}"))
        })
    };
    tokio::time::sleep(Duration::from_millis(300)).await;
    holder.commit().await.unwrap();
    let got = reading.await.unwrap();
    assert!(got.is_ok(), "{got:?}");
}

/// N16: a write is tried again a bounded number of times on a busy database,
/// and only on a busy one.
#[tokio::test]
async fn a_write_is_tried_again_while_the_database_is_busy_and_only_then() {
    let tries = AtomicU32::new(0);
    let got = ledger::retrying(|| async {
        let n = tries.fetch_add(1, Ordering::SeqCst) + 1;
        if n < 3 {
            Err(busy())
        } else {
            Ok(n)
        }
    })
    .await;
    assert_eq!(got.unwrap(), 3, "it went on through two busy answers");
    // Any other error is the end of it, at the first try.
    let tries = AtomicU32::new(0);
    let other: Result<u32, AppError> = ledger::retrying(|| async {
        tries.fetch_add(1, Ordering::SeqCst);
        Err(AppError::new("code_team_loop_failed", "no such table"))
    })
    .await;
    assert_eq!(other.unwrap_err().code, "code_team_loop_failed");
    assert_eq!(tries.load(Ordering::SeqCst), 1);
    // A database that stays busy is given up on, with the busy error.
    let tries = AtomicU32::new(0);
    let never: Result<u32, AppError> = ledger::retrying(|| async {
        tries.fetch_add(1, Ordering::SeqCst);
        Err(busy())
    })
    .await;
    assert!(ledger::transient(&never.unwrap_err()));
    let made = tries.load(Ordering::SeqCst);
    assert!((2..=10).contains(&made), "{made} tries");
}

/// N18, and the fix `e79607cb7`: a report whose answer is kept never fails on
/// a read that is busy for a moment, it waits the read out. The task is
/// paused between the claim and the read, the database held, then let go.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_report_goes_through_a_database_that_is_busy_when_it_reads_the_loop_again() {
    let dir = tempfile::tempdir().unwrap();
    let pool = busy_pool(dir.path()).await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Arc::new(Script::default());
    drive::drive(&pool, &*fx, "m1").await;
    let line = fx.last().line_id;
    let (handle, parked, resume) = {
        let (pool, fx) = (pool.clone(), fx.clone());
        paused("after_answer", async move {
            drive::report_turn(
                &pool,
                &*fx,
                &TurnReport {
                    line_id: line,
                    reply: Some(CHECKS.into()),
                    cost_usd: Some(0.2),
                    ..Default::default()
                },
            )
            .await
            .map_err(|error| error.code)
        })
    };
    until(|| async { parked.load(Ordering::SeqCst) }).await;
    // The answer is kept; the report is about to read the loop again.
    let mut holder = pool.begin_with("BEGIN EXCLUSIVE").await.unwrap();
    query("UPDATE code_team_loops SET waiting = waiting WHERE mandate_id = 'm1'")
        .execute(&mut *holder)
        .await
        .unwrap();
    resume.notify_one();
    tokio::time::sleep(Duration::from_millis(300)).await;
    holder.commit().await.unwrap();
    let got = handle.await.unwrap();
    assert!(got.is_ok(), "the report failed on a busy read: {got:?}");
    assert_eq!(fx.emitted().len(), 2, "the loop went on to the builder");
}

/// N27: a loop that ends settles the line it left `answered`, so that it
/// holds neither its card nor its folder.
#[tokio::test]
async fn a_loop_that_ends_settles_the_line_it_left_answered() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    drive::drive(&pool, &fx, "m1").await;
    let turn = fx.last();
    let line = ledger::line(&pool, &turn.line_id).await.unwrap().unwrap();
    assert!(
        ledger::answer(&pool, &turn.line_id, CHECKS, 0.2, &line.detail)
            .await
            .unwrap()
    );
    ledger::set_status(&pool, "m1", Status::Stopped, "stopped")
        .await
        .unwrap();
    let kept = ledger::line(&pool, &turn.line_id).await.unwrap().unwrap();
    assert_eq!(kept.state, State::Settled, "the answered line stayed open");
    assert_eq!(kept.outcome, Some(Outcome::Silent));
    let open = ledger::load(&pool, "m1")
        .await
        .unwrap()
        .lines
        .iter()
        .filter(|line| line.state.is_open())
        .count();
    assert_eq!(open, 0);
}

// --- N-E: one window holds the lease --------------------------------------------

/// The effects of two windows: a turn goes out through the lease, to the
/// window that holds it, as the app's own `emit` does.
struct Windows {
    script: Script,
    surface: Surface,
    sent: Mutex<Vec<(String, String)>>,
}

impl Windows {
    fn new() -> Self {
        Self {
            script: Script::default(),
            surface: Surface::new(),
            sent: Mutex::new(Vec::new()),
        }
    }
}

impl Effects for Windows {
    fn price(&self, model: &str) -> Option<super::budget::Price> {
        self.script.price(model)
    }

    fn emit(&self, turn: &TurnRequest) -> Result<(), String> {
        self.surface.deliver_at(Instant::now(), |window| {
            self.sent
                .lock()
                .unwrap()
                .push((window.to_string(), turn.line_id.clone()));
            Ok(())
        })?;
        self.script.emit(turn)
    }

    async fn base_tree(&self, work: &Work<'_>) -> Result<String, String> {
        self.script.base_tree(work).await
    }

    async fn adopt(&self, work: &Work<'_>, reply: &str) -> drive::Adopted {
        self.script.adopt(work, reply).await
    }

    async fn visible_checks(&self, work: &Work<'_>) -> Vec<(String, String)> {
        self.script.visible_checks(work).await
    }

    async fn control(&self, work: &Work<'_>) -> drive::Controlled {
        self.script.control(work).await
    }

    fn surface_listening(&self) -> bool {
        self.surface.listening_at(Instant::now())
    }

    fn runtime_place(&self) -> bool {
        self.script.runtime_place()
    }

    async fn case(&self, work: &Work<'_>, control: &drive::Controlled) -> Result<Case, String> {
        self.script.case(work, control).await
    }

    async fn judge(&self, models: &[String], case: &Case) -> Judged {
        self.script.judge(models, case).await
    }

    async fn finish(&self, mandate_id: &str) -> Result<(), String> {
        self.script.finish(mandate_id).await
    }
}

#[test]
fn a_surface_listens_for_its_lease_and_a_second_hello_renews_it() {
    let surface = Surface::new();
    let t0 = Instant::now();
    assert!(!surface.listening_at(t0));
    assert_eq!(surface.hello_at("main", t0), Hello::Held);
    assert!(surface.listening_at(t0 + LEASE - Duration::from_millis(1)));
    assert!(!surface.listening_at(t0 + LEASE));
    // N12: heard at t0, again at t0 + 30 s, still listening at t0 + 60 s,
    // and not at t0 + 75 s.
    assert_eq!(
        surface.hello_at("main", t0 + Duration::from_secs(30)),
        Hello::Held
    );
    assert!(surface.listening_at(t0 + Duration::from_secs(60)));
    assert!(!surface.listening_at(t0 + Duration::from_secs(75)));
}

#[test]
fn only_the_window_that_listens_can_say_it_stops() {
    let surface = Surface::new();
    let t0 = Instant::now();
    surface.hello_at("main", t0);
    assert!(!surface.bye("second"), "another window freed the lease");
    assert!(surface.listening_at(t0));
    assert!(surface.bye("main"));
    assert!(!surface.listening_at(t0));
    // A bye with nobody listening frees nothing.
    assert!(!surface.bye("main"));
}

#[test]
fn a_second_window_is_refused_while_the_first_lease_runs_and_takes_it_when_it_ends() {
    let surface = Surface::new();
    let t0 = Instant::now();
    assert_eq!(surface.hello_at("main", t0), Hello::Held);
    assert_eq!(
        surface.hello_at("second", t0 + Duration::from_secs(10)),
        Hello::Taken { by: "main".into() }
    );
    assert_eq!(
        surface.holder_at(t0 + Duration::from_secs(10)).as_deref(),
        Some("main")
    );
    // The holder renews, the other is still refused past the first lease.
    surface.hello_at("main", t0 + Duration::from_secs(40));
    assert_eq!(
        surface.hello_at("second", t0 + Duration::from_secs(60)),
        Hello::Taken { by: "main".into() }
    );
    // The holder closes without a word: the lease runs out, the other takes it.
    assert_eq!(
        surface.hello_at("second", t0 + Duration::from_secs(40) + LEASE),
        Hello::Held
    );
    assert_eq!(
        surface
            .holder_at(t0 + Duration::from_secs(41) + LEASE)
            .as_deref(),
        Some("second")
    );
}

#[tokio::test]
async fn with_two_windows_listening_one_paid_turn_goes_out_to_one_window() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Windows::new();
    let now = Instant::now();
    fx.surface.hello_at("main", now);
    // The second window says hello too, and is refused.
    assert!(matches!(
        fx.surface.hello_at("second", now),
        Hello::Taken { .. }
    ));
    drive::drive(&pool, &fx, "m1").await;
    let sent = fx.sent.lock().unwrap().clone();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].0, "main");
    assert_eq!(fx.script.emitted().len(), 1);
    // Driven again by both windows' renewals: still one turn for the line.
    drive::drive(&pool, &fx, "m1").await;
    drive::drive(&pool, &fx, "m1").await;
    assert_eq!(fx.sent.lock().unwrap().len(), 1);
    // No window listens: no turn is sent anywhere.
    fx.surface.bye("main");
    let nowhere = fx.emit(&fx.script.last());
    assert!(nowhere.is_err());
}

#[test]
fn the_answer_of_a_hello_names_the_window_that_holds_the_lease() {
    let surface = Surface::new();
    let wakes = Wakes::new();
    let now = Instant::now();
    let first = surface.listen("main", true, now, &wakes);
    assert_eq!(first.answer["listening"], json!(true));
    assert_eq!(first.answer["leaseSeconds"], json!(45));
    assert_eq!(first.answer["window"], json!("main"));
    let second = surface.listen("second", true, now, &wakes);
    assert_eq!(second.answer["listening"], json!(false));
    assert_eq!(second.answer["heldBy"], json!("main"));
    assert_eq!(second.relaunch, Relaunch::Nothing);
    // A bye of the window that is not the holder frees nothing.
    let stray = surface.listen("second", false, now, &wakes);
    assert_eq!(stray.answer, json!({"listening": false}));
    assert!(!stray.freed);
    assert!(surface.listening_at(now));
    let bye = surface.listen("main", false, now, &wakes);
    assert!(bye.freed);
    assert!(!surface.listening_at(now));
}

// --- N-E: who goes on after a wait ------------------------------------------------

#[test]
fn a_wake_keeps_the_earliest_hour_and_is_taken_once_it_is_due() {
    let wakes = Wakes::new();
    let t0 = Instant::now();
    wakes.at("m1", t0 + Duration::from_secs(100));
    wakes.at("m1", t0 + Duration::from_secs(10));
    wakes.at("m1", t0 + Duration::from_secs(50));
    wakes.at("m2", t0 + Duration::from_secs(200));
    assert_eq!(wakes.when("m1"), Some(t0 + Duration::from_secs(10)));
    assert!(wakes.take_due(t0 + Duration::from_secs(9)).is_empty());
    assert_eq!(wakes.take_due(t0 + Duration::from_secs(10)), vec!["m1"]);
    assert_eq!(wakes.when("m1"), None, "taken once");
    assert_eq!(wakes.when("m2"), Some(t0 + Duration::from_secs(200)));
    wakes.forget("m2");
    assert!(wakes.take_due(t0 + Duration::from_secs(10_000)).is_empty());
}

#[test]
fn the_first_hello_drives_every_loop_and_a_renewal_only_those_whose_wake_is_due() {
    let surface = Surface::new();
    let wakes = Wakes::new();
    let t0 = Instant::now();
    wakes.at("old", t0);
    // The first hello after a launch: every running loop, the wakes folded in.
    assert_eq!(
        surface.listen("main", true, t0, &wakes).relaunch,
        Relaunch::All
    );
    assert_eq!(wakes.when("old"), None);
    // A renewal with nothing due drives nothing.
    let at = t0 + Duration::from_secs(15);
    assert_eq!(
        surface.listen("main", true, at, &wakes).relaunch,
        Relaunch::Nothing
    );
    // A busy database left a wake, due now; a turn out has one for later.
    wakes.at("busy", at);
    wakes.at("out", at + TURN_DEADLINE);
    assert_eq!(
        surface
            .listen("main", true, at + Duration::from_secs(15), &wakes)
            .relaunch,
        Relaunch::Some(vec!["busy".into()])
    );
    // At the deadline the turn's loop is looked at again (the window renewed).
    surface.hello_at("main", at + TURN_DEADLINE - Duration::from_secs(5));
    assert_eq!(
        surface
            .listen("main", true, at + TURN_DEADLINE, &wakes)
            .relaunch,
        Relaunch::Some(vec!["out".into()])
    );
    // A sweep that could not read the running loops asks for all of them.
    wakes.at(ALL, at + TURN_DEADLINE);
    surface.hello_at("main", at + TURN_DEADLINE - Duration::from_secs(5));
    assert_eq!(
        surface
            .listen("main", true, at + TURN_DEADLINE, &wakes)
            .relaunch,
        Relaunch::All
    );
    // A lease that ran out: the next hello is a first one again.
    let later = at + TURN_DEADLINE + LEASE + Duration::from_secs(1);
    assert_eq!(
        surface.listen("main", true, later, &wakes).relaunch,
        Relaunch::All
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_drive_that_waited_on_a_busy_database_leaves_a_wake_and_the_next_one_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let pool = busy_pool(dir.path()).await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    WAKES.forget("m1");
    let mut holder = pool.begin_with("BEGIN EXCLUSIVE").await.unwrap();
    query("UPDATE code_team_loops SET waiting = waiting WHERE mandate_id = 'm1'")
        .execute(&mut *holder)
        .await
        .unwrap();
    let drove = drive::drive(&pool, &fx, "m1").await;
    assert!(matches!(drove, Drove::Later(_)), "{drove:?}");
    let when = WAKES.when("m1").expect("a busy drive leaves a wake");
    assert!(when <= Instant::now());
    holder.commit().await.unwrap();
    // The wake is what the next hello drives: the loop goes on.
    WAKES.forget("m1");
    let swept = drive::resume_some(&pool, &fx, Some(&["m1".to_string()])).await;
    assert!(matches!(swept[0].1, Drove::Parked(_)), "{swept:?}");
    assert_eq!(fx.emitted().len(), 1);
    // A turn out leaves its deadline as the wake.
    let at = WAKES.when("m1").expect("a turn out has a wake");
    assert!(at > Instant::now() + TURN_DEADLINE - Duration::from_secs(60));
    WAKES.forget("m1");
}

#[tokio::test]
async fn a_sweep_that_cannot_read_the_running_loops_leaves_a_wake_for_all_of_them() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    WAKES.forget(ALL);
    query("PRAGMA foreign_keys = OFF")
        .execute(&pool)
        .await
        .unwrap();
    query("DROP TABLE code_team_lines")
        .execute(&pool)
        .await
        .unwrap();
    query("ALTER TABLE code_team_loops RENAME TO code_team_loops_gone")
        .execute(&pool)
        .await
        .unwrap();
    let swept = drive::resume_pool(&pool, &Script::default()).await;
    assert!(swept.is_empty());
    assert!(WAKES.when(ALL).is_some(), "the next hello sweeps again");
    WAKES.forget(ALL);
}

#[tokio::test]
async fn a_turn_out_past_its_deadline_is_looked_at_again_by_the_wake() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    mandate_with_cards(&pool, "m2", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    started(&pool, "m2", "/t2").await;
    let fx = Script::default();
    drive::drive(&pool, &fx, "m1").await;
    drive::drive(&pool, &fx, "m2").await;
    let first = fx.emitted()[0].clone();
    // The window was reloaded: nobody will report. The deadline is short here.
    drive::mark_live_for(&first.line_id, Duration::from_secs(2));
    drive::drive(&pool, &fx, "m1").await;
    let due = WAKES.when("m1").expect("a wake at the deadline");
    assert!(due < Instant::now() + Duration::from_secs(10), "{due:?}");
    tokio::time::sleep(Duration::from_millis(2200)).await;
    // The wake names m1 alone: m2's loop is not driven.
    let fresh = Script::default();
    let swept = drive::resume_some(&pool, &fresh, Some(&["m1".to_string()])).await;
    assert_eq!(swept.len(), 1);
    assert_eq!(swept[0].0, "m1");
    assert!(matches!(swept[0].1, Drove::Parked(_)), "{swept:?}");
    let lost = ledger::line(&pool, &first.line_id).await.unwrap().unwrap();
    assert_eq!(lost.state, State::Lost);
    assert_eq!(fresh.emitted().len(), 1, "the turn is asked again");
    // A loop that is over needs no wake.
    drive::drive(&pool, &fresh, "m1").await;
    ledger::set_status(&pool, "m1", Status::Stopped, "stopped")
        .await
        .unwrap();
    drive::drive(&pool, &fresh, "m1").await;
    assert_eq!(WAKES.when("m1"), None);
    WAKES.forget("m2");
}

// --- E3: the quote, E6: finish replayed -------------------------------------------

/// E6: `finish` cut after its event and made again does nothing but say it
/// again: nothing is paid for it, nothing is counted twice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_finish_cut_after_its_event_is_made_again_for_nothing() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["none"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Arc::new(Script::default());
    drive::drive(&pool, &*fx, "m1").await;
    // The window's report carries the loop to its finish, cut right after the
    // event of the finish went out.
    let (handle, parked) = {
        let (pool, fx) = (pool.clone(), fx.clone());
        super::test_support::held("finish_after_fx", async move {
            answer(&pool, &fx, HANDOFF).await
        })
    };
    super::test_support::die(&pool, handle, &parked).await;
    assert_eq!(*fx.finished.lock().unwrap(), 1, "the event went out");
    let before = ledger::load(&pool, "m1").await.unwrap();
    assert_eq!(before.row.status, Status::Running, "cut before the end");
    let paid_before = before.lines.iter().filter(|line| line.paid).count();
    let spent_before = before.cards[0].spent_usd;
    // A restart: the loop finishes, the event is said again.
    let again = Script::default();
    let swept = drive::resume_pool(&pool, &again).await;
    assert_eq!(swept[0].1, Drove::Finished, "{swept:?}");
    assert_eq!(*again.finished.lock().unwrap(), 1);
    assert!(again.emitted().is_empty(), "no turn is asked again");
    assert_eq!(*again.judge_calls.lock().unwrap(), 0, "nothing is paid");
    let after = ledger::load(&pool, "m1").await.unwrap();
    assert_eq!(after.row.status, Status::Finished);
    assert_eq!(
        after.lines.iter().filter(|line| line.paid).count(),
        paid_before
    );
    assert!((after.cards[0].spent_usd - spent_before).abs() < 1e-12);
    // A third time changes nothing.
    let third = drive::resume_pool(&pool, &again).await;
    assert!(third.is_empty(), "a finished loop is not swept: {third:?}");
}

// --- N-C: the bench's verifier counts the verdict's calls against the lines ----------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_bench_counts_the_verdict_calls_against_the_verdict_lines() {
    use super::cuts::{verify, worker};
    use rand::SeedableRng as _;
    // A run to its end, no cut: the ledger holds, and every judgement kept was asked.
    let mut judged_one = None;
    for seed in 0..40_u64 {
        let dir = tempfile::tempdir().unwrap();
        worker(dir.path(), rand::rngs::StdRng::seed_from_u64(seed)).await;
        assert_eq!(
            verify(dir.path()).await,
            Vec::<String>::new(),
            "seed {seed}"
        );
        let log = std::fs::read_to_string(dir.path().join("calls.log")).unwrap();
        if log.lines().any(|line| line.starts_with("JUDGE ")) {
            judged_one = Some((dir, log));
            break;
        }
    }
    let (dir, log) = judged_one.expect("no seed reaches a verdict");
    let first = log
        .lines()
        .find(|line| line.starts_with("JUDGE "))
        .unwrap()
        .to_string();
    assert!(
        first.split(' ').nth(1).is_some_and(|id| id.len() > 8),
        "the call names its line: {first}"
    );
    let path = dir.path().join("calls.log");
    // A verdict asked twice for a line.
    std::fs::write(&path, format!("{log}{first}\n")).unwrap();
    let twice = verify(dir.path()).await;
    assert!(twice.iter().any(|v| v.starts_with("I13")), "{twice:?}");
    // A judgement kept that nobody asked for.
    let without: String = log
        .lines()
        .filter(|line| !line.starts_with("JUDGE "))
        .map(|line| format!("{line}\n"))
        .collect();
    std::fs::write(&path, without).unwrap();
    let unasked = verify(dir.path()).await;
    assert!(unasked.iter().any(|v| v.starts_with("I13")), "{unasked:?}");
    // A verdict asked for a line that is not a verdict line.
    std::fs::write(&path, format!("{log}JUDGE nowhere 0.01\n")).unwrap();
    let stray = verify(dir.path()).await;
    assert!(stray.iter().any(|v| v.starts_with("I13")), "{stray:?}");
    let _ = (card_id, file_pool, seats);
}
