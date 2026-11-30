//! The `code_runs` and `code_run_steps` rows (migrations 082 and 083,
//! ADR-0124). A file of its own, over the pool, rather than more methods on
//! `Repositories`.

use serde::Serialize;
use sqlx::query::query;
use sqlx::row::Row as _;
use sqlx_sqlite::SqlitePool;

use crate::code::timeline::{Attribution, Step};
use crate::domain::types::AppError;

/// Where a run comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    App,
    Cli,
}

impl Source {
    fn as_str(self) -> &'static str {
        match self {
            Self::App => "app",
            Self::Cli => "cli",
        }
    }
}

/// One run, as the database keeps it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeRun {
    pub id: String,
    pub folder: String,
    pub session_id: Option<String>,
    pub engine: String,
    pub mode: String,
    pub model: Option<String>,
    pub budget_usd: Option<f64>,
    pub spent_usd: f64,
    pub status: String,
    pub source: String,
    pub created_at: String,
    pub updated_at: String,
}

/// What a new run is.
pub struct NewRun<'a> {
    pub id: &'a str,
    pub folder: &'a str,
    pub session_id: Option<&'a str>,
    pub engine: &'a str,
    pub mode: &'a str,
    pub model: Option<&'a str>,
    pub budget_usd: Option<f64>,
    pub source: Source,
}

fn failed(error: sqlx::error::Error) -> AppError {
    AppError::new("code_runs_failed", error.to_string())
}

/// Rewrites the run's mirror after a change of its row or its steps (lot
/// C6.1). Best effort: a mirror that cannot be written leaves the run as it
/// is, and the next change writes it whole.
async fn mirrored(pool: &SqlitePool, id: &str) {
    if let Err(error) = crate::code::mirror::refresh(pool, id).await {
        tracing::warn!(code = %error.code, "a run mirror was not refreshed");
    }
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// What the process must know of a run wherever it meets it, created or
/// followed again after a restart (lot C8.6, third pass): the model its
/// verdicts must differ from, and the database its oracle questions are
/// counted in (the run's own row, so a restart never gives them back). One
/// function for both, so a run found live is never less known than one just
/// created.
pub fn adopt(pool: &SqlitePool, run_id: &str, model: Option<&str>) {
    if let Some(model) = model {
        crate::code::router::author::note(run_id, model);
    }
    crate::code::router::oracle::use_pool(pool.clone());
}

/// Inserts the run, or leaves an existing one as it is (a resumed run).
/// The `WHERE NOT EXISTS` keeps a resumed run's insert from reaching the
/// trigger of 086 that refuses to replace a run with a provenance journal
/// (a `BEFORE INSERT` trigger fires before `ON CONFLICT` is resolved).
pub async fn create(pool: &SqlitePool, run: &NewRun<'_>) -> Result<(), AppError> {
    let now = now();
    // A run a bundle drives names it as its source (lot C8.8, ADR-0143).
    let origin = crate::code::bundle::replay::origin_of(run.id);
    let source = origin.as_deref().unwrap_or(run.source.as_str());
    let inserted = query(
        "INSERT INTO code_runs (id, folder, session_id, engine, mode, model, budget_usd,
                                spent_usd, status, source, created_at, updated_at, temporary)
         SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, 'running', ?8, ?9, ?9,
                EXISTS(SELECT 1 FROM agent_tasks WHERE hermes_session_id = ?3 AND ephemeral = 1)
         WHERE NOT EXISTS (SELECT 1 FROM code_runs WHERE id = ?1)
         ON CONFLICT(id) DO NOTHING",
    )
    .bind(run.id)
    .bind(run.folder)
    .bind(run.session_id)
    .bind(run.engine)
    .bind(run.mode)
    .bind(run.model)
    .bind(run.budget_usd)
    .bind(source)
    .bind(&now)
    .execute(pool)
    .await
    .map_err(failed)?
    .rows_affected()
        > 0;
    adopt(pool, run.id, run.model);
    // A new run opens its provenance journal (lot C8.2, ADR-0131); a
    // resumed one goes on with its own.
    if inserted {
        let body =
            crate::code::provenance::journal::start_body(run.engine, run.mode, run.model, source);
        crate::code::provenance::journal::append_or_count(pool, run.id, "run.started", body).await;
    }
    // The code service learns the run's mode from its row (lot C2.5): a run
    // resumed keeps the mode it was left in.
    let mode: Option<String> = query("SELECT mode FROM code_runs WHERE id = ?1")
        .bind(run.id)
        .fetch_optional(pool)
        .await
        .map_err(failed)?
        .and_then(|row| row.try_get::<String, _>("mode").ok());
    crate::code::surface::modes::remember(
        run.id,
        crate::code::surface::modes::Mode::parse(mode.as_deref().unwrap_or("plan")),
    );
    mirrored(pool, run.id).await;
    Ok(())
}

pub async fn set_session(pool: &SqlitePool, id: &str, session_id: &str) -> Result<(), AppError> {
    query("UPDATE code_runs SET session_id = ?2, updated_at = ?3 WHERE id = ?1")
        .bind(id)
        .bind(session_id)
        .bind(now())
        .execute(pool)
        .await
        .map_err(failed)?;
    mirrored(pool, id).await;
    Ok(())
}

pub async fn set_status(
    pool: &SqlitePool,
    id: &str,
    status: &str,
    spent_usd: Option<f64>,
) -> Result<(), AppError> {
    query(
        "UPDATE code_runs SET status = ?2, spent_usd = COALESCE(?3, spent_usd), updated_at = ?4
         WHERE id = ?1",
    )
    .bind(id)
    .bind(status)
    .bind(spent_usd)
    .bind(now())
    .execute(pool)
    .await
    .map_err(failed)?;
    mirrored(pool, id).await;
    Ok(())
}

/// Whether the run's agent works under an OS sandbox (lot C6.4): written
/// on the run's row and its mirror forced out at once (never held by the
/// mirror's interval), so a phone that follows a run without one is told
/// before its first tool. An error is the caller's to refuse the run on.
pub async fn set_sandboxed(pool: &SqlitePool, id: &str, sandboxed: bool) -> Result<(), AppError> {
    let before: Option<i64> = query("SELECT sandboxed FROM code_runs WHERE id = ?1")
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(failed)?
        .and_then(|row| row.try_get::<Option<i64>, _>("sandboxed").ok().flatten());
    let written = query("UPDATE code_runs SET sandboxed = ?2, updated_at = ?3 WHERE id = ?1")
        .bind(id)
        .bind(i64::from(sandboxed))
        .bind(now())
        .execute(pool)
        .await
        .map_err(failed)?
        .rows_affected();
    if written != 1 {
        return Err(AppError::new(
            "code_runs_failed",
            "The run's row is missing, so its sandbox could not be recorded.",
        ));
    }
    // The mark enters the provenance journal when it is new or changes
    // (lot C8.2, second pass, M2): written here, by the app or the CLI,
    // where a jailed run cannot write, so a verifier can tell a run that
    // worked in the jail from one that did not.
    if before != Some(i64::from(sandboxed)) {
        crate::code::provenance::journal::append_or_count(
            pool,
            id,
            "sandbox",
            serde_json::json!({ "sandboxed": sandboxed }),
        )
        .await;
    }
    crate::code::mirror::flush(pool, id).await
}

/// The run's budget (the run guards, C1.6).
pub async fn set_budget(pool: &SqlitePool, id: &str, budget_usd: f64) -> Result<(), AppError> {
    query("UPDATE code_runs SET budget_usd = ?2, updated_at = ?3 WHERE id = ?1")
        .bind(id)
        .bind(budget_usd)
        .bind(now())
        .execute(pool)
        .await
        .map_err(failed)?;
    mirrored(pool, id).await;
    Ok(())
}

/// The run's mode: `plan` or `build` (lot C2.5).
pub async fn set_mode(pool: &SqlitePool, id: &str, mode: &str) -> Result<(), AppError> {
    query("UPDATE code_runs SET mode = ?2, updated_at = ?3 WHERE id = ?1")
        .bind(id)
        .bind(mode)
        .bind(now())
        .execute(pool)
        .await
        .map_err(failed)?;
    mirrored(pool, id).await;
    Ok(())
}

/// What the run has spent so far, as its guard counted it (C1.6).
pub async fn set_spent(pool: &SqlitePool, id: &str, spent_usd: f64) -> Result<(), AppError> {
    query("UPDATE code_runs SET spent_usd = ?2, updated_at = ?3 WHERE id = ?1")
        .bind(id)
        .bind(spent_usd)
        .bind(now())
        .execute(pool)
        .await
        .map_err(failed)?;
    mirrored(pool, id).await;
    Ok(())
}

fn run_from(row: &sqlx_sqlite::SqliteRow) -> CodeRun {
    CodeRun {
        id: row.get("id"),
        folder: row.get("folder"),
        session_id: row.get("session_id"),
        engine: row.get("engine"),
        mode: row.get("mode"),
        model: row.get("model"),
        budget_usd: row.get("budget_usd"),
        spent_usd: row.get("spent_usd"),
        status: row.get("status"),
        source: row.get("source"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    }
}

pub async fn get(pool: &SqlitePool, id: &str) -> Result<Option<CodeRun>, AppError> {
    let row = query("SELECT * FROM code_runs WHERE id = ?1")
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(failed)?;
    Ok(row.as_ref().map(run_from))
}

/// The ids of every run of the chat `session_id`.
pub async fn ids_for_session(pool: &SqlitePool, session_id: &str) -> Result<Vec<String>, AppError> {
    let rows = query("SELECT id FROM code_runs WHERE session_id = ?1 ORDER BY created_at, id")
        .bind(session_id)
        .fetch_all(pool)
        .await
        .map_err(failed)?;
    Ok(rows.iter().map(|row| row.get("id")).collect())
}

/// The session's latest run.
pub async fn latest_for_session(
    pool: &SqlitePool,
    session_id: &str,
) -> Result<Option<CodeRun>, AppError> {
    let row = query(
        "SELECT * FROM code_runs WHERE session_id = ?1 ORDER BY created_at DESC, id DESC LIMIT 1",
    )
    .bind(session_id)
    .fetch_optional(pool)
    .await
    .map_err(failed)?;
    Ok(row.as_ref().map(run_from))
}

/// Writes a step. Writing the same step again only adds its cost; a
/// different step under the same number (another process recorded one) is
/// refused, never swallowed.
pub async fn put_step(pool: &SqlitePool, run_id: &str, step: &Step) -> Result<(), AppError> {
    let files = serde_json::to_string(&step.files).unwrap_or_else(|_| "[]".to_string());
    let uncertain = (!step.uncertain.is_empty())
        .then(|| serde_json::to_string(&step.uncertain).unwrap_or_else(|_| "[]".to_string()));
    let written = query(
        "INSERT INTO code_run_steps (run_id, n, attribution, tool_call_id, tool_name, args_digest,
                                     strategy, tree, before_tree, files, uncertain, rewound_to,
                                     cost_usd, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
         ON CONFLICT(run_id, n) DO UPDATE SET cost_usd = COALESCE(excluded.cost_usd, cost_usd)
         WHERE tree = excluded.tree AND attribution = excluded.attribution",
    )
    .bind(run_id)
    .bind(i64::from(step.n))
    .bind(step.attribution.as_str())
    .bind(&step.tool_call_id)
    .bind(&step.tool_name)
    .bind(&step.args_digest)
    .bind(&step.strategy)
    .bind(&step.tree)
    .bind(&step.before_tree)
    .bind(files)
    .bind(uncertain)
    .bind(step.rewound_to.map(i64::from))
    .bind(step.cost_usd)
    .bind(&step.at)
    .execute(pool)
    .await
    .map_err(failed)?;
    if written.rows_affected() == 0 {
        return Err(AppError::new(
            "code_timeline_conflict",
            "Another process recorded a different step under this number. Close the other run, then try again.",
        ));
    }
    query("UPDATE code_runs SET updated_at = ?2 WHERE id = ?1")
        .bind(run_id)
        .bind(now())
        .execute(pool)
        .await
        .map_err(failed)?;
    mirrored(pool, run_id).await;
    Ok(())
}

/// Every step of a run, in order.
pub async fn steps(pool: &SqlitePool, run_id: &str) -> Result<Vec<Step>, AppError> {
    let rows = query("SELECT * FROM code_run_steps WHERE run_id = ?1 ORDER BY n ASC")
        .bind(run_id)
        .fetch_all(pool)
        .await
        .map_err(failed)?;
    Ok(rows
        .iter()
        .filter_map(|row| {
            let attribution = Attribution::parse(&row.get::<String, _>("attribution"))?;
            let n = u32::try_from(row.get::<i64, _>("n")).ok()?;
            Some(Step {
                n,
                attribution,
                tool_call_id: row.get("tool_call_id"),
                tool_name: row.get("tool_name"),
                args_digest: row.get("args_digest"),
                strategy: row.get("strategy"),
                tree: row.get("tree"),
                before_tree: row.get("before_tree"),
                files: serde_json::from_str(&row.get::<String, _>("files")).unwrap_or_default(),
                uncertain: row
                    .try_get::<Option<String>, _>("uncertain")
                    .ok()
                    .flatten()
                    .and_then(|text| serde_json::from_str(&text).ok())
                    .unwrap_or_default(),
                rewound_to: row
                    .get::<Option<i64>, _>("rewound_to")
                    .and_then(|n| u32::try_from(n).ok()),
                cost_usd: row.get("cost_usd"),
                at: row.get("created_at"),
            })
        })
        .collect())
}

/// Opens the app's database under `data_dir` (migrated), for a process
/// without an app handle: the code CLI.
pub async fn open_pool(data_dir: &std::path::Path) -> Result<SqlitePool, AppError> {
    // The folder is made canonical before anything uses it (lot C8.2,
    // finishing, D1): two processes that name one folder differently (a
    // relative `--data-dir`, a link) open the same file and find the same
    // follow locks beside it.
    let data_dir = std::fs::create_dir_all(data_dir)
        .and_then(|()| std::fs::canonicalize(data_dir))
        .map_err(|error| AppError::new("storage_unavailable", error.to_string()))?;
    let paths = crate::app_paths::AppPaths::from_data_dir(data_dir)
        .map_err(|error| AppError::new("storage_unavailable", error.to_string()))?;
    // By its file name, never a URL made from the path: Windows' canonical
    // form (`\\?\C:\...`) holds a `?`, which a URL reads as its query (lot
    // X1, the run's record on the PC).
    let options = crate::db::open::options(&paths.database_path).create_if_missing(true);
    let pool = sqlx_sqlite::SqlitePoolOptions::new()
        .max_connections(2)
        .connect_with(options)
        .await
        .map_err(|error| AppError::new("storage_unavailable", error.to_string()))?;
    crate::db::migrations::run_migrations(&pool)
        .await
        .map_err(|error| AppError::new("migration_failed", error.to_string()))?;
    Ok(pool)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A data folder whose path holds what a URL would read as its query
    /// or its fragment opens all the same (lot X1): on Windows its
    /// canonical form (`\\?\C:\...`) does, whatever its name (a name
    /// cannot hold `?` there); elsewhere its name does.
    #[tokio::test]
    async fn a_data_folder_with_a_question_mark_in_its_path_opens() {
        let root = tempfile::tempdir().unwrap();
        let name = if cfg!(windows) {
            "x1-data"
        } else {
            "x1?query#part"
        };
        let data = root.path().join(name);
        let pool = open_pool(&data).await.expect("the run database opens");
        assert!(get(&pool, "run_none").await.unwrap().is_none());
        assert!(
            data.read_dir().unwrap().next().is_some(),
            "nothing made in the folder"
        );
    }

    #[tokio::test]
    async fn a_run_and_its_steps_round_trip() {
        let pool = sqlx_sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        crate::db::migrations::run_migrations(&pool).await.unwrap();
        let run = NewRun {
            id: "run_1",
            folder: "/tmp/p",
            session_id: None,
            engine: "hermes",
            mode: "build",
            model: Some("kimi-k2-7-code"),
            budget_usd: Some(0.15),
            source: Source::Cli,
        };
        create(&pool, &run).await.unwrap();
        create(&pool, &run).await.unwrap();
        set_session(&pool, "run_1", "s-1").await.unwrap();
        let step = Step {
            n: 1,
            attribution: Attribution::Tool,
            tool_call_id: Some("call_a".into()),
            tool_name: Some("patch".into()),
            args_digest: Some("abc".into()),
            strategy: Some("line_trimmed".into()),
            tree: "t1".into(),
            before_tree: Some("t0".into()),
            files: vec!["a.rs".into(), "gen.txt".into()],
            uncertain: vec!["gen.txt".into()],
            rewound_to: None,
            cost_usd: Some(0.01),
            at: "2026-10-24T00:00:00.000Z".into(),
        };
        put_step(&pool, "run_1", &step).await.unwrap();
        put_step(&pool, "run_1", &step).await.unwrap();
        assert_eq!(steps(&pool, "run_1").await.unwrap(), vec![step.clone()]);
        // Another process's step under the same number is refused.
        let other = Step {
            tree: "t9".into(),
            ..step.clone()
        };
        assert_eq!(
            put_step(&pool, "run_1", &other).await.unwrap_err().code,
            "code_timeline_conflict"
        );
        assert_eq!(steps(&pool, "run_1").await.unwrap(), vec![step]);
        set_status(&pool, "run_1", "completed", Some(0.02))
            .await
            .unwrap();
        let stored = latest_for_session(&pool, "s-1").await.unwrap().unwrap();
        assert_eq!(stored.status, "completed");
        assert_eq!(stored.source, "cli");
        assert!((stored.spent_usd - 0.02).abs() < 1e-9);
    }
}
