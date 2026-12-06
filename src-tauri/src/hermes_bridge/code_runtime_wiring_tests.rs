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

/// The run's row, so a mark written for it can be read back.
async fn run_row(parts: &Parts) {
    crate::code::runs::create(
        &parts.pool,
        &NewRun {
            id: RUN,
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

/// A chat in Code mode, followed on the run `RUN`, whose conversation the app
/// recorded in `owner` (or in no home), connected on the app's own answers.
async fn connected_in(
    owner: Option<super::super::session_owner::Owner>,
) -> (Result<CodeRuntimeConnection, AppError>, AppEnv<Parts>) {
    let mut parts = parts(true).await;
    let data = parts.data.path().to_path_buf();
    crate::code_review::write_timeline_record_for_tests(&data, SESSION, RUN, Path::new("/p"));
    run_row(&parts).await;
    if let Some(owner) = owner {
        let any_home = data.join(super::super::home_split::SANDBOXED_HOME);
        std::fs::create_dir_all(&any_home).unwrap();
        super::super::session_owner::record(&any_home, SESSION, owner).unwrap();
    }
    parts.follows = Some((RUN.to_string(), PathBuf::from("/p")));
    let env = env(parts);
    let connected = connect_with(&env, SESSION).await;
    (connected, env)
}

/// A chat in Code mode, connected on the app's own answers, takes the route
/// its home gives it, and the mark is written on ITS run (X2, pass 5, B-b).
/// Where no jail engages (the NUC, Windows) nothing is asked of the code
/// service and the shared runtime serves it, marked unrestricted. Where one
/// does (macOS): an unrecorded home is the sandboxed one, a shared one is
/// served by the shared runtime and marked, a sandboxed one has the chat's
/// runtime started for its run. Kills the mark written under the chat's id,
/// the runtime that is not started, and the swap of the two ids.
#[test]
fn connect_on_the_apps_answers_takes_the_route_of_its_home() {
    use super::super::session_owner::Owner;
    block_on(async {
        let (none, env) = connected_in(None).await;
        if !env.jail() {
            // Nothing is asked of the code service where no jail engages.
            assert!(env.parts.followed.lock().unwrap().is_empty());
            let connection = none.unwrap();
            assert!(connection.connection.is_none() && connection.run_id.is_none());
            assert_eq!(marked(&env.parts.pool, RUN).await, Some(0));
            assert!(env.parts.started.lock().unwrap().is_empty());
            return;
        }
        // Followed, jailed, its home not recorded and no shared database to
        // hold it: the sandboxed home's, so its own runtime starts for its run.
        assert_eq!(*env.parts.followed.lock().unwrap(), [SESSION.to_string()]);
        none.unwrap();
        assert_eq!(
            *env.parts.started.lock().unwrap(),
            [(SESSION.to_string(), RUN.to_string())]
        );
        assert_eq!(marked(&env.parts.pool, RUN).await, None);
        // Recorded in the shared home: the mode's runtime, marked unrestricted.
        let (shared, env) = connected_in(Some(Owner::Shared)).await;
        let shared = shared.unwrap();
        assert!(shared.connection.is_none() && shared.run_id.is_none());
        assert_eq!(marked(&env.parts.pool, RUN).await, Some(0));
        assert!(env.parts.started.lock().unwrap().is_empty());
        // Recorded in the sandboxed home: the chat's own runtime, for its run.
        let (own, env) = connected_in(Some(Owner::Sandboxed)).await;
        own.unwrap();
        assert_eq!(
            *env.parts.started.lock().unwrap(),
            [(SESSION.to_string(), RUN.to_string())]
        );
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

/// A hand over and a give back build their table through `Homes::readers`:
/// the sandboxed home's reader is asked for the SANDBOXED home (not the
/// run's), and goes with it; the run's reader stays with the run's home; a
/// reader that cannot be made fails the table instead of leaving it
/// half-built (kills the reader asked for the run's home, and the swap).
#[test]
fn the_table_of_readers_asks_for_the_sandboxed_homes_reader_for_that_home() {
    let homes = Homes {
        sandboxed: Path::new("/data/hermes-sandboxed"),
        home: Path::new("/data/hermes-code-run_wr01"),
        reader: Path::new("/data/run-reader.sb"),
    };
    let asked = Mutex::new(Vec::new());
    let table = homes
        .readers(|home| {
            asked.lock().unwrap().push(home.to_path_buf());
            Ok(PathBuf::from("/data/sandboxed-reader.sb"))
        })
        .unwrap();
    assert_eq!(
        *asked.lock().unwrap(),
        [PathBuf::from("/data/hermes-sandboxed")]
    );
    assert_eq!(
        table,
        [
            (
                PathBuf::from("/data/hermes-sandboxed"),
                PathBuf::from("/data/sandboxed-reader.sb")
            ),
            (
                PathBuf::from("/data/hermes-code-run_wr01"),
                PathBuf::from("/data/run-reader.sb")
            ),
        ]
    );
    let refused = homes.readers(|_| Err(AppError::new("hermes_sandboxed_reader_unavailable", "x")));
    assert_eq!(
        refused.unwrap_err().code,
        "hermes_sandboxed_reader_unavailable"
    );
}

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

// ---- the glue that only a running app can run ----

/// The lines that take the app's handle (`Live`, the stop of a hand over, the
/// check before a branch) cannot run in a test: no `AppHandle` exists outside
/// a running app, and the mutants on them survived the three passes before.
/// What a test CAN hold is what each line says, so each is read in the source
/// of the file, with its whitespace removed, once (X2, pass 5, B-a and the
/// survivors R1, R2, R10, R11, MN1, MN2, MC2). A rename or a reorder trips it
/// on purpose: the person who changes the line reads why it is held.
#[test]
fn the_glue_of_the_running_app_says_what_it_is_held_to_say() {
    fn squeezed(text: &str) -> String {
        text.chars().filter(|c| !c.is_whitespace()).collect()
    }
    // The runtime's own file, and the one holding what a hand over takes
    // from the app (`Seam::of`, the give back's guard): one text.
    let runtime =
        squeezed(include_str!("code_runtime.rs")) + &squeezed(include_str!("code_runtime_seam.rs"));
    let commands = squeezed(include_str!("../code/meeting/commands.rs"));
    let held = |source: &str, line: &str, what: &str| {
        assert_eq!(source.matches(&squeezed(line)).count(), 1, "{what}");
    };
    // `Live` asks the code service about the chat it was given, and answers
    // for the chat's runtime as `Plain` does.
    held(
        &runtime,
        "crate::code_review::followed_run(self.app, session.0).await",
        "Live::followed_run asks about the chat's own id",
    );
    held(
        &runtime,
        "fn own_runtime_possible(&self) -> bool {\n Plain(self.app).own_runtime_possible()\n }",
        "Live::own_runtime_possible is Plain's answer",
    );
    held(
        &runtime,
        "fn own_runtime_possible(&self) -> bool {\n possible()\n }",
        "Plain::own_runtime_possible is the platform's answer",
    );
    // The two homes of a hand over, each named once and in its place; the
    // sandboxed home's reader is made for the sandboxed home.
    held(
        &runtime,
        "sandboxed: &sandboxed,\n home: &home,\n reader: &reader,\n };\n take_in(",
        "start hands over from the sandboxed home into the run's home",
    );
    held(
        &runtime,
        "let homes = Homes {\n sandboxed: &sandboxed,\n home,\n reader: &reader,\n };\n let admin = (seam.admin)(&python, (seam.readers)(&homes)?);",
        "give_back returns from the run's home into the sandboxed home",
    );
    held(
        &runtime,
        "homes.readers(|sandboxed| sandboxed_reader(app, sandboxed))",
        "the table of readers is built by the one function",
    );
    // The app's own seam is built once for a hand over and once for a give
    // back, and its readers come from the one function.
    // The admin script is made over the table it is given, never an emptier
    // one, and a give back reads the sandboxed home (not the run's) and the
    // reader of the run's home.
    held(
        &runtime,
        "Arc::new(move |home, request| admin_with(&python, &readers, home, request))",
        "the seam's admin script runs over the readers it was made with",
    );
    held(
        &runtime,
        "let sandboxed = super::home_split::home_for_mode(app, false)?;\n let command = super::resolve_hermes_command(app, &sandboxed)\n .await?\n .command;\n let python = PathBuf::from(super::hermes_python_command(&command)?);\n let reader =\n super::sandbox_profile::prepare_code_reader(app, home, &reader_file(session_id))",
        "a give back returns into the sandboxed home",
    );
    held(
        &runtime,
        "super::sandbox_profile::prepare_code_reader(app, home, &reader_file(session_id))",
        "a give back reads the run's home under the reader made for the run's home",
    );
    assert_eq!(runtime.matches("&Seam::of(app)").count(), 2);
    assert_eq!(runtime.matches("readers_on(app,").count(), 1);
    // The check before a branch is answered, for the chat asked about.
    held(
        &commands,
        "Branched::Check => return may_branch_check(&app, &request.source_session_id).await,",
        "the check is returned, not allowed",
    );
    held(
        &commands,
        "may_branch_with(\n &crate::hermes_bridge::code_runtime::Plain(app),\n source_session_id,\n )",
        "the check asks about the chat's own id",
    );
}
