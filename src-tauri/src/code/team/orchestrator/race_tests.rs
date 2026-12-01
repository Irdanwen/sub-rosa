//! Two things at once, and a busy database (pass 2 of C7.5: D1, D2, D3, E1,
//! and the indexes the first pass proved).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use sqlx::query::query;
use sqlx::row::Row as _;

use super::drive::{self, Drove};
use super::ledger::{self, Intent, Refusal};
use super::test_support::{
    file_pool, join, mandate_with_cards, pool, price_of, seats, started, Script, CHECKS, HANDOFF,
};
use super::turns::TurnReport;
use super::{Phase, Status};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_drives_of_one_mandate_make_one_turn_and_neither_kills_the_loop() {
    let dir = tempfile::tempdir().unwrap();
    let pool = file_pool(dir.path()).await;
    for round in 0..16 {
        let m = format!("m{round}");
        mandate_with_cards(&pool, &m, &["red_green"]).await;
        started(&pool, &m, &format!("/t{round}")).await;
        let fx = Arc::new(Script::default());
        let mut handles = Vec::new();
        for _ in 0..2 {
            let (pool, fx, m) = (pool.clone(), fx.clone(), m.clone());
            handles.push(tokio::spawn(
                async move { drive::drive(&pool, &*fx, &m).await },
            ));
        }
        let results = join(handles).await;
        let row = ledger::load(&pool, &m).await.unwrap().row;
        assert_eq!(fx.emitted().len(), 1, "round {round}: {results:?}");
        assert_eq!(row.status, Status::Running, "round {round}: {results:?}");
        assert!(
            results.iter().all(|r| matches!(r, Drove::Parked(_))),
            "{results:?}"
        );
    }
}

#[tokio::test]
async fn a_second_turn_refused_for_a_line_this_process_makes_is_a_wait_not_a_failure() {
    let dir = tempfile::tempdir().unwrap();
    let pool = file_pool(dir.path()).await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    drive::drive(&pool, &fx, "m1").await;
    let cards = crate::code::team::cards::list(&pool, "m1").await.unwrap();
    let live = fx.last().line_id;
    let parked = drive::refused(&pool, &cards[0], Refusal::Busy, "x").await;
    assert!(matches!(parked, drive::Flow::Parked(line) if line == live));
    // A line nobody here makes is said, and the loop stops on it.
    drive::forget_process_of(&pool).await;
    let said = drive::refused(&pool, &cards[0], Refusal::Busy, "x").await;
    assert!(matches!(said, drive::Flow::Stop(_)));
    // A busy database is neither: nothing happened, and the loop goes on later.
    let busy = drive::refused(&pool, &cards[0], Refusal::Transient("locked".into()), "x").await;
    assert!(matches!(busy, drive::Flow::Later(_)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_loop_a_folder_under_parallel_starts() {
    let dir = tempfile::tempdir().unwrap();
    let pool = file_pool(dir.path()).await;
    for n in 0..8 {
        mandate_with_cards(&pool, &format!("m{n}"), &["proof"]).await;
    }
    let mut handles = Vec::new();
    for n in 0..8 {
        let pool = pool.clone();
        handles.push(tokio::spawn(async move {
            drive::start(
                &pool,
                &price_of,
                &drive::Launch {
                    parallel: 0,
                    mandate_id: &format!("m{n}"),
                    composition: "power",
                    seats: &seats(),
                    tree: "/shared",
                    brief: "b",
                    confirmed: true,
                    surface_listening: true,
                },
            )
            .await
            .is_ok()
        }));
    }
    let started = join(handles).await.into_iter().filter(|ok| *ok).count();
    assert_eq!(started, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn parallel_reservations_hold_exactly_the_cap() {
    let dir = tempfile::tempdir().unwrap();
    let pool = file_pool(dir.path()).await;
    mandate_with_cards(&pool, "m1", &["red_green"; 12]).await;
    started(&pool, "m1", "/t1").await;
    let snapshot = ledger::load(&pool, "m1").await.unwrap();
    let cap = snapshot.row.caps["check_author"];
    let want = cap / 3.5; // three fit, a fourth would only fit in part
    let mut handles = Vec::new();
    for card in &snapshot.cards {
        let (pool, id) = (pool.clone(), card.id.clone());
        handles.push(tokio::spawn(async move {
            ledger::intend(
                &pool,
                &Intent {
                    mandate_id: "m1",
                    task_id: &id,
                    phase: Phase::Checks,
                    attempt: 0,
                    turn: 0,
                    role: "check_author",
                    tree: "/t1",
                    paid: true,
                    wanted_usd: want,
                    floor_usd: want,
                    detail: serde_json::json!({}),
                },
            )
            .await
            .map(|line| line.reserved_usd)
        }));
    }
    let results = join(handles).await;
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 3);
    let held: f64 = results.iter().filter_map(|r| r.as_ref().ok()).sum();
    assert!(held <= cap + 1e-9);
    assert!(results
        .iter()
        .filter(|r| r.is_err())
        .all(|r| matches!(r, Err(Refusal::NoBudget { .. }))));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_reports_of_one_turn_adopt_once() {
    let dir = tempfile::tempdir().unwrap();
    for round in 0..12 {
        let sub = dir.path().join(format!("r{round}"));
        std::fs::create_dir_all(&sub).unwrap();
        let pool = file_pool(&sub).await;
        mandate_with_cards(&pool, "m1", &["red_green"]).await;
        started(&pool, "m1", "/t1").await;
        let fx = Arc::new(Script::default());
        drive::drive(&pool, &*fx, "m1").await;
        let line = fx.last().line_id;
        let mut handles = Vec::new();
        for _ in 0..2 {
            let (pool, fx, line) = (pool.clone(), fx.clone(), line.clone());
            handles.push(tokio::spawn(async move {
                drive::report_turn(
                    &pool,
                    &*fx,
                    &TurnReport {
                        line_id: line,
                        reply: Some(CHECKS.into()),
                        cost_usd: Some(0.01),
                        ..Default::default()
                    },
                )
                .await
                .map(|_| ())
            }));
        }
        let results = join(handles).await;
        assert!(results.iter().all(Result::is_ok), "{results:?}");
        assert_eq!(
            *fx.adopt_calls.lock().unwrap(),
            1,
            "round {round}: adopted twice"
        );
        assert_eq!(
            fx.emitted().len(),
            2,
            "round {round}: the builder's turn once"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_second_answer_of_a_turn_is_refused_by_the_claim_itself() {
    // Without the mandate held, the conditional write alone decides.
    let dir = tempfile::tempdir().unwrap();
    let pool = file_pool(dir.path()).await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    drive::drive(&pool, &fx, "m1").await;
    let line = fx.last().line_id;
    let detail = serde_json::json!({});
    let (first, second) = tokio::join!(
        ledger::answer(&pool, &line, "a", 0.1, &detail),
        ledger::answer(&pool, &line, "b", 0.1, &detail)
    );
    assert_eq!(
        [first.unwrap(), second.unwrap()]
            .iter()
            .filter(|won| **won)
            .count(),
        1
    );
}

/// The app writes to its database all day: a write of another connection
/// that lands between two statements of the loop never fails the loop.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_busy_database_never_stops_a_loop() {
    for pace_ms in [0_u64, 2] {
        let dir = tempfile::tempdir().unwrap();
        let pool = file_pool(dir.path()).await;
        query("CREATE TABLE IF NOT EXISTS zz_noise (x INTEGER)")
            .execute(&pool)
            .await
            .unwrap();
        let rounds = 10;
        for round in 0..rounds {
            mandate_with_cards(&pool, &format!("m{round}"), &["red_green", "proof"]).await;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let noise = {
            let (pool, stop) = (pool.clone(), stop.clone());
            tokio::spawn(async move {
                let mut n = 0_i64;
                while !stop.load(Ordering::Relaxed) {
                    let _ = query("INSERT INTO zz_noise (x) VALUES (?)")
                        .bind(n)
                        .execute(&pool)
                        .await;
                    n += 1;
                    if pace_ms == 0 {
                        tokio::task::yield_now().await;
                    } else {
                        tokio::time::sleep(std::time::Duration::from_millis(pace_ms)).await;
                    }
                }
            })
        };
        let mut dead = Vec::new();
        for round in 0..rounds {
            let m = format!("m{round}");
            let began = drive::start(
                &pool,
                &price_of,
                &drive::Launch {
                    parallel: 0,
                    mandate_id: &m,
                    composition: "power",
                    seats: &seats(),
                    tree: &format!("/t{round}"),
                    brief: "b",
                    confirmed: true,
                    surface_listening: true,
                },
            )
            .await;
            if let Err(error) = began {
                dead.push(format!("start: {}", error.message));
                continue;
            }
            let fx = Script::default();
            let mut last = drive::drive(&pool, &fx, &m).await;
            for _ in 0..8 {
                if !matches!(last, Drove::Parked(_)) {
                    break;
                }
                let reply = if fx.last().role == "check_author" {
                    CHECKS
                } else {
                    HANDOFF
                };
                last = match drive::report_turn(
                    &pool,
                    &fx,
                    &TurnReport {
                        line_id: fx.last().line_id,
                        reply: Some(reply.into()),
                        cost_usd: Some(0.01),
                        ..Default::default()
                    },
                )
                .await
                {
                    Ok(drove) => drove,
                    // A busy database that outlasted the tries: the window would
                    // report again, and the sweep goes on from the rows.
                    Err(error) if ledger::transient(&error) => drive::drive(&pool, &fx, &m).await,
                    Err(error) => Drove::Stopped(format!("{}: {}", error.code, error.message)),
                };
            }
            let status = ledger::load_retrying(&pool, &m).await.unwrap().row.status;
            if status == Status::Failed || matches!(last, Drove::Stopped(_)) {
                dead.push(format!("{last:?}"));
            }
        }
        stop.store(true, Ordering::Relaxed);
        noise.await.unwrap();
        assert!(dead.is_empty(), "pace {pace_ms} ms: {dead:?}");
    }
}

#[tokio::test]
async fn an_unreadable_row_stops_that_loop_with_its_message_and_only_that_loop() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    mandate_with_cards(&pool, "m2", &["proof"]).await;
    started(&pool, "m1", "/t1").await;
    started(&pool, "m2", "/t2").await;
    query("UPDATE code_team_loops SET format = 2 WHERE mandate_id = 'm1'")
        .execute(&pool)
        .await
        .unwrap();
    let fx = Script::default();
    drive::resume_pool(&pool, &fx).await;
    let row = query("SELECT status, waiting FROM code_team_loops WHERE mandate_id = 'm1'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(row.get::<String, _>("status"), "failed");
    assert!(row.get::<String, _>("waiting").contains("cannot read"));
    assert!(fx.emitted().iter().any(|turn| turn.mandate_id == "m2"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_drive_never_loses_the_line_another_drive_has_just_written() {
    // A drive has written its line and is not yet known to be making the call:
    // another drive of the mandate does not read that line as dead and lose
    // it. It waits its turn, which here never comes (the first is held).
    let dir = tempfile::tempdir().unwrap();
    let pool = file_pool(dir.path()).await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Arc::new(Script::default());
    let (first, parked) = {
        let (pool, fx) = (pool.clone(), fx.clone());
        super::test_support::held("after_intend_commit", async move {
            drive::drive(&pool, &*fx, "m1").await
        })
    };
    super::test_support::until(|| async { parked.load(Ordering::SeqCst) }).await;
    let second = {
        let (pool, fx) = (pool.clone(), fx.clone());
        tokio::time::timeout(std::time::Duration::from_millis(300), async move {
            drive::drive(&pool, &*fx, "m1").await
        })
        .await
    };
    assert!(second.is_err(), "the second drive did not wait: {second:?}");
    let lines = ledger::load(&pool, "m1").await.unwrap().lines;
    assert!(
        lines.iter().all(|line| line.state != super::State::Lost),
        "a line another drive had just written was lost"
    );
    first.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_database_held_by_another_writer_leaves_the_loop_as_it_was() {
    // The database stays busy for longer than any try: the drive says it will
    // go on later, changes nothing and fails nothing. Released, it goes on.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("june.db");
    let pool = sqlx_sqlite::SqlitePoolOptions::new()
        .max_connections(4)
        .connect_with(
            crate::db::open::options(&path)
                .create_if_missing(true)
                .busy_timeout(std::time::Duration::from_millis(30)),
        )
        .await
        .unwrap();
    crate::db::migrations::run_migrations(&pool).await.unwrap();
    mandate_with_cards(&pool, "m1", &["proof"]).await;
    started(&pool, "m1", "/t1").await;
    let other = sqlx_sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(crate::db::open::options(&path))
        .await
        .unwrap();
    let writer = other.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let fx = Script::default();
    let drove = drive::drive(&pool, &fx, "m1").await;
    assert!(matches!(drove, Drove::Later(_)), "{drove:?}");
    assert_eq!(
        ledger::load(&pool, "m1").await.unwrap().row.status,
        Status::Running,
        "a busy database failed the loop"
    );
    writer.rollback().await.unwrap();
    let drove = drive::drive(&pool, &fx, "m1").await;
    assert!(matches!(drove, Drove::Parked(_)), "{drove:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_busy_database_that_clears_while_the_loop_gives_up_does_not_fail_it() {
    // The database is busy for longer than a write's tries, and clears while
    // the loop would be saying why it stopped: it was busy, not broken, so
    // nothing is said and the loop stays as it was.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("june.db");
    let pool = sqlx_sqlite::SqlitePoolOptions::new()
        .max_connections(4)
        .connect_with(
            crate::db::open::options(&path)
                .create_if_missing(true)
                .busy_timeout(std::time::Duration::from_millis(30)),
        )
        .await
        .unwrap();
    crate::db::migrations::run_migrations(&pool).await.unwrap();
    mandate_with_cards(&pool, "m1", &["proof"]).await;
    started(&pool, "m1", "/t1").await;
    let other = sqlx_sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(crate::db::open::options(&path))
        .await
        .unwrap();
    let writer = other.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let release = tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(3300)).await;
        writer.rollback().await.unwrap();
    });
    let fx = Script::default();
    let drove = drive::drive(&pool, &fx, "m1").await;
    release.await.unwrap();
    assert!(
        matches!(drove, Drove::Later(_) | Drove::Parked(_)),
        "{drove:?}"
    );
    assert_eq!(
        ledger::load(&pool, "m1").await.unwrap().row.status,
        Status::Running,
        "a busy database failed the loop"
    );
}
