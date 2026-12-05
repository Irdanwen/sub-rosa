//! Tests of the finishing pass of C8.2 (counter-audit of the third pass,
//! 2026-11-20, D1 to D6): each point, its test. A child of `tests`, whose
//! helpers it uses, beside `third_pass`, whose follower in another process
//! it starts.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

use super::third_pass::follower_child;
use super::*;

/// A folder of the folder the tests run in, removed with its guard.
struct Gone(std::path::PathBuf);

impl Drop for Gone {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn relative_folder(stem: &str) -> (std::path::PathBuf, Gone) {
    let rel = std::path::PathBuf::from(format!("{stem}-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&rel).unwrap();
    (rel.clone(), Gone(rel))
}

// ---------------------------------------------------------------------------
// D1: the data folder is canonical before anything uses it
// ---------------------------------------------------------------------------

/// The counter-audit's test (third pass, D1), in the suite: a relative
/// `--data-dir` (the CLI takes it as typed): a follower alive in another
/// process makes the seal wait and refuse, as with an absolute folder.
/// Failed when the live follower was counted dead (the seal passed, the
/// journal `incomplete` for ever).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn audit3_a_relative_data_dir_keeps_a_live_follower_alive() {
    let (rel, _gone) = relative_folder("audit3-rel");
    let run = "run_rel";
    let pool = runs::open_pool(&rel).await.unwrap();
    new_run(&pool, run, "/tmp/p").await;
    runs::set_sandboxed(&pool, run, true).await.unwrap();
    let mut child = follower_child(&rel, run);
    let got = journal::seal_within(
        &pool,
        run,
        &key(),
        &run_end(),
        std::time::Duration::from_millis(600),
    )
    .await;
    std::fs::write(rel.join("quit"), b"").unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while child.0.try_wait().unwrap().is_none() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let lines = journal::lines(&pool, run).await.unwrap();
    let verdict = verify::verify(&format::render_note(&lines), &trust(), &Expect::default());
    println!(
        "AUDIT3 relatif : sceau pendant que l'enfant suit = {:?} ; verdict = {:?}",
        got.as_ref()
            .map(|line| line.seq)
            .map_err(|e| e.code.clone()),
        verdict
            .as_ref()
            .map(|v| v.outcome().to_string())
            .map_err(|f| f.code)
    );
    assert_eq!(
        got.map(|line| line.seq).unwrap_err().code,
        journal::FOLLOWED_CODE,
        "un suiveur vivant compté mort"
    );
    // Once the child quit through the app's exit, the run seals complete.
    assert!(child.0.try_wait().unwrap().is_some(), "the follower quit");
    journal::seal(&pool, run, &key(), &run_end()).await.unwrap();
    let lines = journal::lines(&pool, run).await.unwrap();
    let verdict = verify::verify(&format::render_note(&lines), &trust(), &Expect::default());
    assert_eq!(verdict.unwrap().outcome(), "verified");
}

/// D1: `open_pool` opens the canonical file of the folder it is given,
/// relative or through a link: the same file, the same name.
#[cfg(unix)]
#[tokio::test]
async fn a_data_folder_opens_its_canonical_file_however_it_is_named() {
    let (rel, _gone) = relative_folder("finish-open");
    let canonical = std::fs::canonicalize(&rel).unwrap();
    let pool = runs::open_pool(&rel).await.unwrap();
    assert_eq!(
        pool.connect_options().get_filename(),
        canonical.join("notes.sqlite3")
    );
    let links = tempfile::tempdir().unwrap();
    let link = links.path().join("link");
    std::os::unix::fs::symlink(&canonical, &link).unwrap();
    let linked = runs::open_pool(&link).await.unwrap();
    assert_eq!(
        linked.connect_options().get_filename(),
        canonical.join("notes.sqlite3")
    );
    assert_eq!(
        journal::follow_dir(&pool),
        Some(canonical.join("code-provenance-follows"))
    );
    assert_eq!(journal::follow_dir(&linked), journal::follow_dir(&pool));
}

/// D1: the follow folder is named by the database file's canonical path,
/// whatever name the pool was opened by (one opened elsewhere than
/// `open_pool`, relative or through a link); an in-memory database's is
/// this process's own.
#[cfg(unix)]
#[tokio::test]
async fn the_follow_folder_is_named_by_the_canonical_database() {
    use std::str::FromStr as _;
    let (rel, _gone) = relative_folder("finish-follow");
    let canonical = std::fs::canonicalize(&rel).unwrap();
    let open = |name: String| async move {
        sqlx_sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                sqlx_sqlite::SqliteConnectOptions::from_str(&format!("sqlite://{name}"))
                    .unwrap()
                    .create_if_missing(true),
            )
            .await
            .unwrap()
    };
    let relative = open(format!("{}/notes.sqlite3", rel.display())).await;
    assert!(!relative.connect_options().get_filename().is_absolute());
    let links = tempfile::tempdir().unwrap();
    let link = links.path().join("link");
    std::os::unix::fs::symlink(&canonical, &link).unwrap();
    let linked = open(format!("{}/notes.sqlite3", link.display())).await;
    let expected = Some(canonical.join("code-provenance-follows"));
    assert_eq!(journal::follow_dir(&relative), expected);
    assert_eq!(journal::follow_dir(&linked), expected);
    let memory = pool().await;
    assert_eq!(
        journal::follow_dir(&memory).unwrap().parent(),
        Some(std::env::temp_dir().as_path())
    );
    assert_ne!(journal::follow_dir(&memory), expected);
}

/// D1: the in-memory names are a closed list: exactly `:memory:` and
/// sqlx's `file:sqlx-in-memory-<number>`; anything else is a file.
#[test]
fn only_sqlx_s_own_names_are_in_memory() {
    for name in [
        ":memory:",
        "file:sqlx-in-memory-0",
        "file:sqlx-in-memory-42",
    ] {
        assert!(journal::in_memory(Path::new(name)), "{name}");
    }
    for name in [
        "notes.sqlite3",
        "rel/notes.sqlite3",
        "/abs/notes.sqlite3",
        "./:memory:",
        ":memory:x",
        "file:sqlx-in-memory-",
        "file:sqlx-in-memory-3x",
        "file:sqlx-in-memory-3/notes.sqlite3",
        "sqlx-in-memory-3",
        "file:sqlx-in-memory--3",
    ] {
        assert!(!journal::in_memory(Path::new(name)), "{name}");
    }
}

// ---------------------------------------------------------------------------
// D2: a commit made from the app never waits for its note
// ---------------------------------------------------------------------------

/// D2: the git panel's commit hands its note to a task of its own and
/// returns; it never awaits the export (read in the sources: the command
/// needs a built app).
#[test]
fn the_app_s_commit_never_waits_for_its_note() {
    let panel = include_str!("../git_panel/mod.rs");
    let start = panel.find("pub async fn code_git_commit(").unwrap();
    let end = start + panel[start..].find("Ok(committed)").unwrap();
    let body = &panel[start..end];
    assert!(body.contains("crate::code::provenance::export_app_commit_in_background("));
    assert!(!body.contains("export_app_commit(&"), "{body}");
    let module = include_str!("mod.rs");
    let spawn = module
        .find("pub fn export_app_commit_in_background(")
        .unwrap();
    let end = spawn + module[spawn..].find("\n}\n").unwrap();
    assert!(module[spawn..end].contains("commit_note::write_in_background("));
    assert!(module[spawn..end].contains("commit_note::PROVENANCE_EVENT"));
}

// ---------------------------------------------------------------------------
// D3: a data folder that takes no lock is refused
// ---------------------------------------------------------------------------

/// D3: two locks on one file exclude each other only when the first is
/// held and the second refused as held.
#[test]
fn locks_hold_only_when_the_second_is_refused() {
    use std::fs::TryLockError::{Error, WouldBlock};
    let other = || Error(std::io::ErrorKind::Unsupported.into());
    assert!(journal::exclusive(Ok(()), Err(WouldBlock)));
    assert!(
        !journal::exclusive(Ok(()), Ok(())),
        "a lock that excludes nothing"
    );
    assert!(!journal::exclusive(Ok(()), Err(other())));
    assert!(!journal::exclusive(Err(other()), Err(WouldBlock)));
    assert!(!journal::exclusive(Err(WouldBlock), Err(WouldBlock)));
    assert!(!journal::exclusive(Err(other()), Ok(())));
}

/// D3: a folder on this disk takes locks; one that does not refuses every
/// seal with the sentence that says why (never an `incomplete`, never a
/// seal refused for a follower it cannot read), seals nothing, and the
/// run bar says it, never "not signed yet".
#[tokio::test]
async fn a_folder_without_locks_seals_nothing_and_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let pool = runs::open_pool(dir.path()).await.unwrap();
    journal::require_locks(&pool).await.unwrap();
    new_run(&pool, "run_lockless", "/tmp/p").await;
    journal::seal(&pool, "run_lockless", &key(), &run_end())
        .await
        .unwrap();
    journal::pretend_lockless_for_tests(&pool);
    let before = journal::lines(&pool, "run_lockless").await.unwrap().len();
    let refused = journal::seal(&pool, "run_lockless", &key(), &run_end())
        .await
        .unwrap_err();
    assert_eq!(refused.code, journal::NO_LOCKS_CODE);
    assert_eq!(journal::no_locks().code, journal::NO_LOCKS_CODE);
    assert!(
        refused.message.contains("does not take file locks")
            && refused.message.contains("Use a data folder"),
        "{}",
        refused.message
    );
    assert_eq!(
        journal::lines(&pool, "run_lockless").await.unwrap().len(),
        before,
        "nothing sealed"
    );
    let status = super::super::status_of(&pool, dir.path(), "run_lockless", dir.path()).await;
    assert_eq!(
        (status.state, status.code.as_deref()),
        ("unverified", Some("no_locks"))
    );
    assert!(status.reason.unwrap().contains("does not take file locks"));
    // Another folder keeps its own answer.
    let other = tempfile::tempdir().unwrap();
    let other = runs::open_pool(other.path()).await.unwrap();
    journal::require_locks(&other).await.unwrap();
}

/// D3: every launch that follows or seals a run asks the folder first,
/// before the run's row is written: the app's start and its follow again,
/// the CLI's attach and its `provenance attach` (read in the sources: the
/// app's commands need a built app; the CLI's start has its own test,
/// `a_data_folder_without_locks_refuses_the_run_at_its_launch`).
#[test]
fn every_launch_asks_the_folder_before_the_run_s_row() {
    const ASK: &str = "require_locks(&pool).await";
    for (file, source, function, before) in [
        (
            "commands.rs",
            include_str!("../commands.rs"),
            "pub(crate) async fn start_app_run(",
            "runs::create(",
        ),
        (
            "commands.rs",
            include_str!("../commands.rs"),
            "pub(crate) async fn ensure_live(",
            "followed_row(",
        ),
        (
            "cli/timeline.rs",
            include_str!("../cli/timeline.rs"),
            "pub(super) async fn register(",
            "runs::create(",
        ),
        (
            "cli/timeline.rs",
            include_str!("../cli/timeline.rs"),
            "pub(super) async fn attach_engine(",
            "runs::create(",
        ),
        (
            "cli/provenance.rs",
            include_str!("../cli/provenance.rs"),
            "async fn attach_command(",
            "export::export_commit(",
        ),
    ] {
        let start = source.find(function).unwrap();
        let body = &source[start..];
        let asked = body.find(ASK).unwrap_or(usize::MAX);
        let written = body.find(before).unwrap();
        assert!(asked < written, "{file}: {function} asks after {before}");
    }
}

// ---------------------------------------------------------------------------
// D5: 086 keeps a count whole and a mark unwritten over
// ---------------------------------------------------------------------------

/// D5: a count of losses is a whole number, and a follow mark is never
/// written over, on a library made by this form of 086.
#[tokio::test]
async fn a_loss_is_a_whole_number_and_a_mark_is_never_written_over() {
    let pool = pool().await;
    new_run(&pool, "run_whole", "/tmp/p").await;
    new_run(&pool, "run_text", "/tmp/p").await;
    journal::lost_durably(&pool, "run_whole", 5).await;
    assert_whole_and_unwritten_over(&pool, "run_whole", "run_text", 5).await;
}

/// What D5 refuses and admits, on `pool` whose `run` has `lost` losses
/// and whose `fresh` has none.
async fn assert_whole_and_unwritten_over(pool: &SqlitePool, run: &str, fresh: &str, lost: i64) {
    let read = |pool: SqlitePool, run: String| async move {
        sqlx::query_scalar::query_scalar::<_, String>(
            "SELECT quote(lost) || ':' || typeof(lost) FROM code_run_event_losses WHERE run_id = ?1",
        )
        .bind(run)
        .fetch_one(&pool)
        .await
        .unwrap()
    };
    let exec = |sql: String| {
        let pool = pool.clone();
        async move {
            sqlx::query::query(sqlx::sql_str::AssertSqlSafe(sql.as_str()))
                .execute(&pool)
                .await
        }
    };
    for refused in [
        format!("UPDATE code_run_event_losses SET lost = 'zéro' WHERE run_id = '{run}'"),
        format!("UPDATE code_run_event_losses SET lost = 'x' || lost WHERE run_id = '{run}'"),
        format!("UPDATE code_run_event_losses SET lost = lost + 0.5 WHERE run_id = '{run}'"),
        format!("UPDATE code_run_event_losses SET lost = NULL WHERE run_id = '{run}'"),
        format!("UPDATE code_run_event_losses SET lost = 0 WHERE run_id = '{run}'"),
        format!("INSERT OR REPLACE INTO code_run_event_losses VALUES ('{run}', 0)"),
        format!("INSERT INTO code_run_event_losses VALUES ('{fresh}', 'zéro')"),
        format!("INSERT INTO code_run_event_losses VALUES ('{fresh}', 1.5)"),
        format!("INSERT INTO code_run_event_losses VALUES ('{fresh}', -1)"),
    ] {
        assert!(exec(refused.clone()).await.is_err(), "{refused}");
        assert_eq!(
            read(pool.clone(), run.to_string()).await,
            format!("{lost}:integer"),
            "{refused}"
        );
    }
    // A number written as text that SQLite reads as a whole one is one.
    exec(format!(
        "UPDATE code_run_event_losses SET lost = '{}' WHERE run_id = '{run}'",
        lost + 1
    ))
    .await
    .unwrap();
    assert_eq!(
        read(pool.clone(), run.to_string()).await,
        format!("{}:integer", lost + 1)
    );
    exec(format!(
        "INSERT INTO code_run_event_follows VALUES ('{run}', 'mark', 'then')"
    ))
    .await
    .unwrap();
    for refused in [
        format!("INSERT OR REPLACE INTO code_run_event_follows VALUES ('{run}', 'mark', 'now')"),
        format!("REPLACE INTO code_run_event_follows VALUES ('{run}', 'mark', 'now')"),
        format!("INSERT OR IGNORE INTO code_run_event_follows VALUES ('{run}', 'mark', 'now')"),
        format!("UPDATE code_run_event_follows SET since = 'now' WHERE run_id = '{run}'"),
    ] {
        assert!(exec(refused.clone()).await.is_err(), "{refused}");
    }
    let since: String = sqlx::query_scalar::query_scalar(
        "SELECT since FROM code_run_event_follows WHERE run_id = ?1 AND follower = 'mark'",
    )
    .bind(run)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(since, "then", "the mark kept its moment");
    // Its removal (a follower that settled), then a new mark, pass.
    exec(format!(
        "DELETE FROM code_run_event_follows WHERE run_id = '{run}' AND follower = 'mark'"
    ))
    .await
    .unwrap();
    exec(format!(
        "INSERT INTO code_run_event_follows VALUES ('{run}', 'mark', 'later')"
    ))
    .await
    .unwrap();
}

/// D5: a library that took an earlier form of 086 (v0 `1e0d3039a`, v1
/// `5bd126860`, v2 `6821cc65b`, kept as they were in `fixtures/`) replays
/// this one at its next launch: its lines and its losses kept, its
/// triggers gained (the whole number among them, which a CHECK could not
/// add to its table), and a second launch changes nothing.
#[tokio::test]
async fn a_library_with_an_earlier_086_replays_this_one_and_keeps_its_losses() {
    for (form, sql) in [
        ("v0", include_str!("fixtures/086-v0.sql")),
        ("v1", include_str!("fixtures/086-v1.sql")),
        ("v2", include_str!("fixtures/086-v2.sql")),
    ] {
        let pool = pool().await;
        // Back to a library that took that form: 086's objects gone, then
        // the form's statements, its checksum in the ledger.
        let triggers: Vec<String> = sqlx::query_scalar::query_scalar(
            "SELECT name FROM sqlite_master WHERE type = 'trigger' AND name LIKE 'code_run_event%'",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert!(!triggers.is_empty());
        for trigger in triggers {
            sqlx::query::query(sqlx::sql_str::AssertSqlSafe(format!(
                "DROP TRIGGER {trigger}"
            )))
            .execute(&pool)
            .await
            .unwrap();
        }
        for table in [
            "code_run_event_follows",
            "code_run_event_losses",
            "code_run_event_keys",
            "code_run_events",
        ] {
            sqlx::query::query(sqlx::sql_str::AssertSqlSafe(format!("DROP TABLE {table}")))
                .execute(&pool)
                .await
                .unwrap();
        }
        for statement in crate::db::migrations::split_sql_statements(sql) {
            sqlx::query::query(sqlx::sql_str::AssertSqlSafe(statement.as_str()))
                .execute(&pool)
                .await
                .unwrap_or_else(|error| panic!("{form}: {statement}: {error}"));
        }
        sqlx::query::query(
            "UPDATE schema_migrations SET checksum = ?1 WHERE name = '086_code_run_events.sql'",
        )
        .bind(format!("earlier-{form}"))
        .execute(&pool)
        .await
        .unwrap();
        let (old, fresh) = (format!("run_old_{form}"), format!("run_fresh_{form}"));
        new_run(&pool, &old, "/tmp/p").await;
        new_run(&pool, &fresh, "/tmp/p").await;
        let had_losses: i64 = sqlx::query_scalar::query_scalar(
            "SELECT COUNT(*) FROM sqlite_master WHERE name = 'code_run_event_losses'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        if had_losses == 1 {
            sqlx::query::query("INSERT INTO code_run_event_losses VALUES (?1, 3)")
                .bind(&old)
                .execute(&pool)
                .await
                .unwrap();
        }
        let lines = journal::lines(&pool, &old).await.unwrap().len();
        crate::db::migrations::run_migrations(&pool)
            .await
            .unwrap_or_else(|error| panic!("{form}: {error}"));
        assert_eq!(
            journal::lines(&pool, &old).await.unwrap().len(),
            lines,
            "{form}: its lines kept"
        );
        if had_losses == 0 {
            journal::lost_durably(&pool, &old, 3).await;
        }
        assert_whole_and_unwritten_over(&pool, &old, &fresh, 3).await;
        let ledger = crate::db::migrations::applied_migrations(&pool)
            .await
            .unwrap();
        crate::db::migrations::run_migrations(&pool)
            .await
            .unwrap_or_else(|error| panic!("{form}, again: {error}"));
        assert_eq!(
            crate::db::migrations::applied_migrations(&pool)
                .await
                .unwrap(),
            ledger,
            "{form}: a second launch changes nothing"
        );
    }
}

// ---------------------------------------------------------------------------
// D6: the mechanism's bounds (K1, K2, K4)
// ---------------------------------------------------------------------------

/// The child the next test starts, killed by its exact pid when it ends.
struct Tool(std::process::Child);

impl Drop for Tool {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

/// D6 (K1): a tool the follower starts (as the app starts its runtime and
/// its tools) does not inherit the follow lock: once the follower is gone,
/// its run reads dead while the tool lives on.
#[cfg(unix)]
#[tokio::test]
async fn a_tool_the_follower_starts_does_not_keep_the_run_alive() {
    let _turn = FOLLOWING.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let pool = runs::open_pool(dir.path()).await.unwrap();
    new_run(&pool, "run_tool", "/tmp/p").await;
    journal::follow(pool.clone(), "run_tool".into()).await;
    let mark: String = sqlx::query_scalar::query_scalar(
        "SELECT follower FROM code_run_event_follows WHERE run_id = 'run_tool'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    // This test's own child, killed by its exact pid by its guard.
    let mut tool = Tool(
        std::process::Command::new("/bin/sleep")
            .arg("30")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap(),
    );
    assert_eq!(
        journal::probe(&pool, "run_tool", &mark).await,
        journal::Follower::Alive
    );
    // The follower dies; its tool lives.
    journal::die_for_tests("run_tool");
    assert!(tool.0.try_wait().unwrap().is_none(), "the tool lives");
    // A dead process's lock goes with the close of its file, not by an
    // unlock (`die_for_tests` closes it so): a child another test spawns at
    // this instant carries a copy of the descriptor until its `exec`, and
    // is waited for (less than the tool lives, so a tool that kept the lock
    // still fails here).
    let seen = std::cell::Cell::new(journal::Follower::Alive);
    crate::test_settle::until_async("the follower's lock to read as free", || async {
        seen.set(journal::probe(&pool, "run_tool", &mark).await);
        seen.get() != journal::Follower::Alive
    })
    .await;
    assert_eq!(
        seen.get(),
        journal::Follower::Dead,
        "the tool kept the follower's lock"
    );
    drop(tool);
}

/// D6 (K2): a seal waits for a live follower; one that settles during the
/// wait lets it pass, complete (the default patience, so a refusal at
/// once, or no patience, fails here), and a refusal comes only once the
/// patience is spent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_follower_that_settles_during_the_wait_lets_the_seal_pass() {
    let _turn = FOLLOWING.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let pool = runs::open_pool(dir.path()).await.unwrap();
    new_run(&pool, "run_wait", "/tmp/p").await;
    runs::set_sandboxed(&pool, "run_wait", true).await.unwrap();
    journal::follow(pool.clone(), "run_wait".into()).await;
    for event in sample_events() {
        journal::observe("run_wait", &event);
    }
    journal::drained("run_wait", std::time::Duration::from_secs(5)).await;
    // Refused only once its patience is spent.
    let since = std::time::Instant::now();
    let refused = journal::seal_as_within(
        &pool,
        "run_wait",
        &key(),
        &run_end(),
        "another-process",
        std::time::Duration::from_millis(600),
    )
    .await
    .unwrap_err();
    assert_eq!(refused.code, journal::FOLLOWED_CODE);
    assert!(
        since.elapsed() >= std::time::Duration::from_millis(600),
        "refused before its patience: {:?}",
        since.elapsed()
    );
    // The follower settles one second into the wait.
    let settler = tokio::spawn(async {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        journal::settle("run_wait").await;
    });
    let since = std::time::Instant::now();
    journal::seal_as(&pool, "run_wait", &key(), &run_end(), "another-process")
        .await
        .unwrap();
    let waited = since.elapsed();
    settler.await.unwrap();
    assert!(
        waited >= std::time::Duration::from_millis(900) && waited < journal::FOLLOWED_PATIENCE,
        "{waited:?}"
    );
    let note = format::render_note(&journal::lines(&pool, "run_wait").await.unwrap());
    assert_eq!(
        verify::verify(&note, &trust(), &Expect::default())
            .unwrap()
            .outcome(),
        "verified"
    );
}

/// D6 (K4): the app's exit waits, within its patience, for a writer that
/// still has lines in its queue: they are written, the mark goes, and the
/// next launch seals the run complete. A patience of nothing leaves the
/// mark, and the run incomplete.
#[test]
fn the_app_s_exit_waits_for_a_writer_with_lines_in_its_queue() {
    let _turn = FOLLOWING.blocking_lock();
    let dir = tempfile::tempdir().unwrap();
    let run = "run_exit";
    let (pool, held) = tauri::async_runtime::block_on(async {
        let pool = runs::open_pool(dir.path()).await.unwrap();
        new_run(&pool, run, "/tmp/p").await;
        runs::set_sandboxed(&pool, run, true).await.unwrap();
        journal::follow(pool.clone(), run.into()).await;
        // The writer's appends held: what is queued now stays queued.
        let held = journal::hold_appends_for_tests(run).await;
        for event in sample_events() {
            journal::observe(run, &event);
        }
        (pool, held)
    });
    let before = tauri::async_runtime::block_on(journal::lines(&pool, run))
        .unwrap()
        .len();
    // The appends go again one second into the exit.
    let release = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(1));
        drop(held);
    });
    let since = std::time::Instant::now();
    super::super::settle_on_exit();
    let took = since.elapsed();
    release.join().unwrap();
    assert!(took >= std::time::Duration::from_millis(900), "{took:?}");
    tauri::async_runtime::block_on(async {
        let marks: i64 = sqlx::query_scalar::query_scalar(
            "SELECT COUNT(*) FROM code_run_event_follows WHERE run_id = 'run_exit'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(marks, 0, "the exit settled the run within its patience");
        let lines = journal::lines(&pool, run).await.unwrap();
        assert!(lines.len() > before, "the queued lines were written");
        journal::seal_as(&pool, run, &key(), &run_end(), "next-launch")
            .await
            .unwrap();
        let note = format::render_note(&journal::lines(&pool, run).await.unwrap());
        assert_eq!(
            verify::verify(&note, &trust(), &Expect::default())
                .unwrap()
                .outcome(),
            "verified"
        );
    });
}
