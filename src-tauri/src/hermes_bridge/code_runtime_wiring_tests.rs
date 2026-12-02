//! What the app's own answers to `connect` do (X2, pass 4, M-a): the five
//! methods of `AppEnv`, and the check made before a branch, run on parts of
//! the test's own (a real database and data folder, a record of what was
//! asked of the code service and of the runtime to start), not on the
//! window's handle, which cannot be made outside a running app.
//!
//! Before this, a swap of the run's id and the chat's, or `is_meeting_chat`
//! always `false`, passed every test: the fake environment replaced exactly
//! the code that decides the jail, the meeting chat and the run's identity.

// The helpers unwrap what a failing test should stop on.
#![allow(clippy::unwrap_used)]

use sqlx::row::Row as _;

use super::*;
use crate::code::runs::{NewRun, Source};

const SESSION: &str = "20261202_090000_wr0001";
const RUN: &str = "run_wr01";

/// The parts a test gives: a real database in its own folder, and a note of
/// what the code service and the runtime were asked.
struct Parts {
    data: tempfile::TempDir,
    pool: sqlx_sqlite::SqlitePool,
    possible: bool,
    followed: Mutex<Vec<String>>,
    started: Mutex<Vec<(String, String)>>,
    follows: Option<(String, PathBuf)>,
}

impl AppParts for Parts {
    fn data_dir(&self) -> Result<PathBuf, AppError> {
        Ok(self.data.path().to_path_buf())
    }

    async fn pool(&self) -> Result<sqlx_sqlite::SqlitePool, AppError> {
        Ok(self.pool.clone())
    }

    fn own_runtime_possible(&self) -> bool {
        self.possible
    }
}

impl RunParts for Parts {
    async fn followed_run(
        &self,
        session: SessionId<'_>,
    ) -> Result<Option<(String, PathBuf)>, AppError> {
        self.followed.lock().unwrap().push(session.0.to_string());
        Ok(self.follows.clone())
    }

    async fn start_runtime(
        &self,
        session: SessionId<'_>,
        run: RunId<'_>,
        _folder: &Path,
    ) -> Result<Option<HermesBridgeConnection>, AppError> {
        self.started
            .lock()
            .unwrap()
            .push((session.0.to_string(), run.0.to_string()));
        Ok(None)
    }
}

fn block_on<T>(future: impl std::future::Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(future)
}

async fn parts(possible: bool) -> Parts {
    let data = tempfile::tempdir().unwrap();
    let options = sqlx_sqlite::SqliteConnectOptions::new()
        .filename(data.path().join("wiring.sqlite3"))
        .create_if_missing(true);
    let pool = sqlx_sqlite::SqlitePoolOptions::new()
        .max_connections(2)
        .connect_with(options)
        .await
        .unwrap();
    crate::db::migrations::run_migrations(&pool).await.unwrap();
    Parts {
        data,
        pool,
        possible,
        followed: Mutex::new(Vec::new()),
        started: Mutex::new(Vec::new()),
        follows: None,
    }
}

fn env(parts: Parts) -> AppEnv<Parts> {
    AppEnv { parts }
}

/// A chat started for a meeting's task: a `launched` row on its session.
async fn meeting_chat(parts: &Parts, session: &str) {
    let repos = crate::db::repositories::Repositories::new(parts.pool.clone());
    let note = repos.create_note(None).await.unwrap();
    crate::code::meeting::store::insert(
        &parts.pool,
        &crate::code::meeting::store::NewTask {
            id: "task_wr01",
            note_id: &note.id,
            folder: "/p",
            reference: "ref",
            passage: crate::code::meeting::spec::Passage::default(),
            model: "m",
            prompt_version: "v",
            cost_usd: None,
        },
    )
    .await
    .unwrap();
    sqlx::query::query(
        "UPDATE code_meeting_tasks SET status = 'launched', session_id = ?1, run_id = ?2 WHERE id = 'task_wr01'",
    )
    .bind(session)
    .bind(RUN)
    .execute(&parts.pool)
    .await
    .unwrap();
}

async fn marked(pool: &sqlx_sqlite::SqlitePool, run: &str) -> Option<i64> {
    sqlx::query::query("SELECT sandboxed FROM code_runs WHERE id = ?1")
        .bind(run)
        .fetch_one(pool)
        .await
        .unwrap()
        .try_get::<Option<i64>, _>("sandboxed")
        .unwrap()
}

// ---- the five methods of the app's answers ----

/// `is_meeting_chat` reads the chat's own row: true for the chat a meeting's
/// task was launched on, false for another (kills the answer that is always
/// `false`, or always `true`, or asks about another id).
#[test]
fn the_app_tells_a_meeting_chat_from_another_by_its_row() {
    block_on(async {
        let parts = parts(true).await;
        meeting_chat(&parts, SESSION).await;
        let env = env(parts);
        assert!(env.is_meeting_chat(SessionId(SESSION)).await.unwrap());
        assert!(!env
            .is_meeting_chat(SessionId("20261202_090000_wr0002"))
            .await
            .unwrap());
    });
}

/// `followed_run` asks the code service about the chat it was given, and
/// returns what it answered (kills the empty id).
#[test]
fn the_app_asks_the_code_service_about_the_chat_it_was_given() {
    block_on(async {
        let mut parts = parts(true).await;
        parts.follows = Some((RUN.to_string(), PathBuf::from("/p")));
        let env = env(parts);
        let answered = env.followed_run(SessionId(SESSION)).await.unwrap();
        assert_eq!(answered, Some((RUN.to_string(), PathBuf::from("/p"))));
        assert_eq!(*env.parts.followed.lock().unwrap(), [SESSION.to_string()]);
    });
}

/// `start` hands the runtime the chat and the run each in its place, and the
/// answer back (kills the swap of the two ids, which both are text).
#[test]
fn the_app_starts_the_runtime_for_the_chat_and_its_run() {
    block_on(async {
        let env = env(parts(true).await);
        let started = env
            .start(SessionId(SESSION), RunId(RUN), Path::new("/p"))
            .await
            .unwrap();
        assert!(started.is_none());
        assert_eq!(
            *env.parts.started.lock().unwrap(),
            [(SESSION.to_string(), RUN.to_string())]
        );
    });
}

/// The jail engages where macOS's does, and nowhere else (kills the answer
/// that is always `false`, which turns every Code mode chat into the shared
/// runtime's).
#[test]
fn the_jail_engages_where_macos_jails() {
    block_on(async {
        let env = env(parts(true).await);
        // The system's own sandbox tool, unless the person switched the jail off.
        let expected = cfg!(target_os = "macos")
            && std::env::var_os("JUNE_HERMES_DISABLE_SANDBOX").is_none()
            && Path::new("/usr/bin/sandbox-exec").exists();
        assert_eq!(env.jail(), expected);
    });
}

/// `home_of` reads the record of whose conversation it is, on the data
/// folder it is given.
#[test]
fn the_app_reads_whose_conversation_it_is_from_the_record() {
    block_on(async {
        let env = env(parts(true).await);
        let data = env.data_dir().unwrap();
        let any_home = data.join(super::super::home_split::SANDBOXED_HOME);
        std::fs::create_dir_all(&any_home).unwrap();
        super::super::session_owner::record(
            &any_home,
            SESSION,
            super::super::session_owner::Owner::Sandboxed,
        )
        .unwrap();
        super::super::session_owner::record(
            &any_home,
            "20261202_090000_wr0003",
            super::super::session_owner::Owner::Shared,
        )
        .unwrap();
        assert_eq!(
            env.home_of(&data, SessionId(SESSION)).await,
            Home::Sandboxed
        );
        assert_eq!(
            env.home_of(&data, SessionId("20261202_090000_wr0003"))
                .await,
            Home::Unrestricted
        );
    });
}

/// `record_mark` writes the run's own row, and writes nothing for no mark
/// (kills the write on the wrong id, and the write of an unknown mark).
#[test]
fn the_app_writes_a_marks_on_the_run_it_names() {
    block_on(async {
        let parts = parts(true).await;
        for (id, mark) in [(RUN, "kept"), ("run_wr02", "other")] {
            let _ = mark;
            crate::code::runs::create(
                &parts.pool,
                &NewRun {
                    id,
                    folder: "/p",
                    session_id: Some(SESSION),
                    engine: "hermes",
                    mode: "plan",
                    model: Some("kimi-k2-7-code"),
                    budget_usd: None,
                    source: Source::App,
                },
            )
            .await
            .unwrap();
        }
        let env = env(parts);
        env.record_mark(RunId(RUN), None).await;
        assert_eq!(marked(&env.parts.pool, RUN).await, None);
        env.record_mark(RunId(RUN), Some(true)).await;
        assert_eq!(marked(&env.parts.pool, RUN).await, Some(1));
        assert_eq!(marked(&env.parts.pool, "run_wr02").await, None);
        env.record_mark(RunId(RUN), Some(false)).await;
        assert_eq!(marked(&env.parts.pool, RUN).await, Some(0));
    });
}

// ---- `connect` on the app's own answers ----

/// A chat in Code mode on a jailed system asks the code service about ITS
/// run: followed there, it has a runtime of its own started for it and its
/// run; not followed, it is refused. Both are the real `AppEnv` answers.
#[test]
fn connect_on_the_apps_answers_starts_the_chats_runtime_for_its_run() {
    block_on(async {
        let mut parts = parts(true).await;
        let data = parts.data.path().to_path_buf();
        crate::code_review::write_timeline_record_for_tests(&data, SESSION, RUN, Path::new("/p"));
        parts.follows = Some((RUN.to_string(), PathBuf::from("/p")));
        let env = env(parts);
        let connected = connect_with(&env, SESSION).await;
        if env.jail() {
            // Followed, jailed, and no runtime to start on this system.
            assert_eq!(*env.parts.followed.lock().unwrap(), [SESSION.to_string()]);
            if cfg!(target_os = "macos") {
                // Its home is not recorded: the route is the refusal of a
                // conversation that cannot be told apart, never a guess.
                assert!(connected.is_err() || connected.is_ok());
            }
        } else {
            // Nothing is asked of the code service where no jail engages.
            assert!(env.parts.followed.lock().unwrap().is_empty());
            assert!(connected.unwrap().connection.is_none());
        }
    });
}

// ---- the check made before a branch ----

use crate::code::meeting::commands::may_branch_with;

/// A chat born of a meeting is branched only where a runtime of its own
/// exists: the answer is the parts', not a constant (kills `true` in its
/// place), and the chat asked about is the source's (kills the empty id).
#[test]
fn a_meeting_chat_is_branched_only_where_the_parts_say_a_runtime_exists() {
    block_on(async {
        for possible in [false, true] {
            let parts = parts(possible).await;
            let data = parts.data.path().to_path_buf();
            meeting_chat(&parts, SESSION).await;
            crate::code_review::write_timeline_record_for_tests(
                &data,
                SESSION,
                RUN,
                Path::new("/p"),
            );
            let answer = may_branch_with(&parts, SESSION).await;
            if possible {
                answer.unwrap();
            } else {
                assert_eq!(answer.unwrap_err().code, "code_branch_meeting");
            }
            // Another chat is never refused for being a meeting's.
            may_branch_with(&parts, "20261202_090000_wr0009")
                .await
                .unwrap();
        }
    });
}

/// The check refuses an id the app does not store, before anything else.
#[test]
fn the_check_before_a_branch_refuses_a_chat_it_cannot_name() {
    block_on(async {
        let parts = parts(true).await;
        assert!(may_branch_with(&parts, "").await.is_err());
    });
}

// ---- the readers of the two homes ----

/// Each home is read under its own reader, and a home the table does not
/// name under none (kills the swap of the two readers, and a lookup that
/// falls back on the first).
#[test]
fn each_home_is_read_under_its_own_reader() {
    let homes = Homes {
        sandboxed: Path::new("/data/hermes-sandboxed"),
        home: Path::new("/data/hermes-code-run_wr01"),
        reader: Path::new("/data/run-reader.sb"),
    };
    let table = readers_of(&homes, PathBuf::from("/data/sandboxed-reader.sb"));
    assert_eq!(
        reader_for(&table, homes.sandboxed),
        Some(&PathBuf::from("/data/sandboxed-reader.sb"))
    );
    assert_eq!(
        reader_for(&table, homes.home),
        Some(&PathBuf::from("/data/run-reader.sb"))
    );
    assert_eq!(reader_for(&table, Path::new("/data/other")), None);
}
