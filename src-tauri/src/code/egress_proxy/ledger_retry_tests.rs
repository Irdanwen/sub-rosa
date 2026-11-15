//! The ledger's writes against a busy database (audit of C4.1): a reader
//! held a few seconds no longer fails the run, a database busy past the
//! bound still fails the run, closed, and the database's journal mode is
//! never changed (it is the app's file, which other readers open read
//! only: a WAL file would need them to write its `-shm`).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::{busy, write_with_retry, BoxFuture, LedgerSink, PoolLedger};
use crate::egress_ledger::EgressEntry;

fn row(host: &str) -> EgressEntry {
    EgressEntry {
        at: "2026-11-15T00:00:00Z".to_string(),
        host: host.to_string(),
        purpose: "code egress run_test allowed".to_string(),
        method: "CONNECT".to_string(),
        request_bytes: 0,
        response_bytes: 0,
        status: None,
        duration_ms: 0,
        model: None,
        note_id: None,
    }
}

/// A sink that says `error` for its first `failures` writes.
struct Flaky {
    failures: usize,
    error: &'static str,
    tries: AtomicUsize,
}

impl LedgerSink for Flaky {
    fn write<'a>(&'a self, _rows: &'a [EgressEntry]) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let tried = self.tries.fetch_add(1, Ordering::SeqCst);
            if tried < self.failures {
                Err(self.error.to_string())
            } else {
                Ok(())
            }
        })
    }
}

#[tokio::test]
async fn a_busy_database_is_tried_again_and_any_other_failure_is_final() {
    let locked = Flaky {
        failures: 3,
        error: "error returned from database: (code: 5) database is locked",
        tries: AtomicUsize::new(0),
    };
    assert!(write_with_retry(&locked, &[row("a.example")], Duration::from_secs(5)).await);
    assert_eq!(locked.tries.load(Ordering::SeqCst), 4);
    // Busy past the bound: lost, closed.
    let stuck = Flaky {
        failures: usize::MAX,
        error: "database is locked",
        tries: AtomicUsize::new(0),
    };
    let bounded = tokio::time::timeout(
        Duration::from_secs(10),
        write_with_retry(&stuck, &[row("a.example")], Duration::from_millis(300)),
    )
    .await;
    assert_eq!(
        bounded,
        Ok(false),
        "a busy database past the bound is lost, at once"
    );
    // Any other failure: not tried again.
    let broken = Flaky {
        failures: 1,
        error: "no such table: egress_ledger",
        tries: AtomicUsize::new(0),
    };
    assert!(!write_with_retry(&broken, &[row("a.example")], Duration::from_secs(5)).await);
    assert_eq!(broken.tries.load(Ordering::SeqCst), 1);
    assert!(busy("database is locked") && busy("Database table is locked"));
    assert!(!busy("disk I/O error") && !busy("no such table: egress_ledger"));
}

async fn file_pool(path: &std::path::Path) -> sqlx_sqlite::SqlitePool {
    use std::str::FromStr as _;
    let options =
        sqlx_sqlite::SqliteConnectOptions::from_str(&format!("sqlite://{}", path.display()))
            .unwrap()
            .create_if_missing(true);
    sqlx_sqlite::SqlitePoolOptions::new()
        .max_connections(2)
        .connect_with(options)
        .await
        .unwrap()
}

/// The auditor's case, on a real SQLite file in its old `delete` mode: a
/// reader holds a read transaction 6 s, past the pool's 5 s busy timeout.
/// The row is stored once the reader lets go, nothing is lost.
#[tokio::test]
async fn a_reader_held_for_a_few_seconds_no_longer_fails_the_run() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.sqlite3");
    let writer = file_pool(&path).await;
    crate::db::migrations::run_migrations(&writer)
        .await
        .unwrap();
    let reader = file_pool(&path).await;
    let mut held = reader.begin().await.unwrap();
    let _: (i64,) = sqlx::query_as::query_as("SELECT count(*) FROM egress_ledger")
        .fetch_one(&mut *held)
        .await
        .unwrap();
    let release = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(6)).await;
        held.commit().await.unwrap();
    });
    let ledger = PoolLedger(writer.clone());
    let stored = write_with_retry(&ledger, &[row("held.example")], super::LEDGER_RETRY_FOR).await;
    release.await.unwrap();
    assert!(stored, "the row was lost behind a reader");
    let (rows,): (i64,) =
        sqlx::query_as::query_as("SELECT count(*) FROM egress_ledger WHERE host = 'held.example'")
            .fetch_one(&writer)
            .await
            .unwrap();
    assert_eq!(rows, 1, "stored once");
}

/// The ledger never changes the database's journal mode: after the CLI's
/// own opening of it (`runs::open_pool`, migrations included) and rows
/// written behind a reader, the file is in the mode it had. And no source
/// of the egress proxy or of the CLI sets one (the pilot's decision of
/// 2026-11-15).
#[tokio::test]
async fn the_ledger_never_changes_the_databases_journal_mode() {
    let dir = tempfile::tempdir().unwrap();
    let pool = crate::code::runs::open_pool(dir.path()).await.unwrap();
    let mode = |pool: sqlx_sqlite::SqlitePool| async move {
        let (mode,): (String,) = sqlx::query_as::query_as("PRAGMA journal_mode")
            .fetch_one(&pool)
            .await
            .unwrap();
        mode.to_ascii_lowercase()
    };
    let before = mode(pool.clone()).await;
    assert_eq!(before, "delete");
    let ledger = PoolLedger(pool.clone());
    assert!(write_with_retry(&ledger, &[row("mode.example")], super::LEDGER_RETRY_FOR).await);
    let database = crate::app_paths::AppPaths::from_data_dir(dir.path().to_path_buf())
        .unwrap()
        .database_path;
    let fresh = file_pool(&database).await;
    assert_eq!(mode(fresh).await, before, "the file's journal mode changed");
    assert!(!database.with_extension("sqlite3-wal").exists());
    for source in [
        include_str!("mod.rs"),
        include_str!("server.rs"),
        include_str!("../cli/run.rs"),
        include_str!("../runs.rs"),
    ] {
        let code: String = source
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !code.to_ascii_lowercase().contains("journal_mode"),
            "a source sets a journal mode"
        );
    }
}
