//! The rows of the trees (migration 097): what the parallel loop reads and
//! writes, and nothing else does. Every move of a tree is a conditional
//! write on the phase it was read in, so two movers made together are never
//! both taken.

use sqlx::query::query;
use sqlx::row::Row as _;
use sqlx_sqlite::SqlitePool;

use super::Phase;
use crate::code::team::orchestrator::ledger;
use crate::domain::types::AppError;

/// A tree, as the database keeps it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeRow {
    pub id: String,
    pub mandate_id: String,
    pub task_id: String,
    pub root: String,
    pub rel: String,
    pub branch: String,
    pub base_commit: String,
    pub main_ref: String,
    pub dev: String,
    pub ino: String,
    pub phase: Phase,
    pub reason: String,
    pub branch_tip: String,
    pub merge_from: String,
    pub merge_tree: String,
    pub merge_commit: String,
}

impl TreeRow {
    /// The tree's folder.
    #[must_use]
    pub fn path(&self) -> std::path::PathBuf {
        std::path::Path::new(&self.root).join(&self.rel)
    }

    /// The identity of the folder, when it was recorded.
    #[must_use]
    pub fn identity(&self) -> Option<(u64, u64)> {
        Some((self.dev.parse().ok()?, self.ino.parse().ok()?))
    }
}

fn failed(error: impl std::fmt::Display) -> AppError {
    AppError::new("code_team_trees_failed", error.to_string())
}

fn storage(error: sqlx::error::Error) -> AppError {
    let text = error.to_string();
    if text.contains("UNIQUE") && text.contains("code_team_trees.root") {
        return AppError::new(
            "code_team_merge_busy",
            "A merge is already under way in this folder.",
        );
    }
    if text.contains("database is locked") || matches!(error, sqlx::error::Error::PoolTimedOut) {
        return AppError::new(ledger::BUSY, text);
    }
    failed(text)
}

fn read(row: &sqlx_sqlite::SqliteRow) -> Result<TreeRow, AppError> {
    let word: String = row.get("phase");
    let phase = Phase::parse(&word).ok_or_else(|| {
        AppError::new(
            "code_team_trees_illegible",
            "A tree is in a phase this build does not know.",
        )
    })?;
    Ok(TreeRow {
        id: row.get("id"),
        mandate_id: row.get("mandate_id"),
        task_id: row.get("task_id"),
        root: row.get("root"),
        rel: row.get("rel"),
        branch: row.get("branch"),
        base_commit: row.get("base_commit"),
        main_ref: row.get("main_ref"),
        dev: row.get("dev"),
        ino: row.get("ino"),
        phase,
        reason: row.get("reason"),
        branch_tip: row.get("branch_tip"),
        merge_from: row.get("merge_from"),
        merge_tree: row.get("merge_tree"),
        merge_commit: row.get("merge_commit"),
    })
}

fn now() -> String {
    crate::db::repositories::timestamp()
}

/// What the loop of a mandate is set to, in parallel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// The builders at most at once; 0 is the sequential loop.
    pub parallel: i64,
    pub main_ref: String,
    pub expected_head: String,
}

/// The parallel settings of a loop (`None` when it has no loop).
pub async fn settings(pool: &SqlitePool, mandate: &str) -> Result<Option<Settings>, AppError> {
    let row =
        query("SELECT parallel, main_ref, expected_head FROM code_team_loops WHERE mandate_id = ?")
            .bind(mandate)
            .fetch_optional(pool)
            .await
            .map_err(storage)?;
    Ok(row.map(|row| Settings {
        parallel: row.get("parallel"),
        main_ref: row.get("main_ref"),
        expected_head: row.get("expected_head"),
    }))
}

/// Where the branch stands for the loop: set by the first tree, moved by
/// each merge, from the commit the loop expects to the one it left.
pub async fn move_head(
    pool: &SqlitePool,
    mandate: &str,
    main_ref: &str,
    from: &str,
    to: &str,
) -> Result<bool, AppError> {
    let done = query("UPDATE code_team_loops SET main_ref = ?, expected_head = ?, updated_at = ? WHERE mandate_id = ? AND expected_head = ?")
        .bind(main_ref)
        .bind(to)
        .bind(now())
        .bind(mandate)
        .bind(from)
        .execute(pool)
        .await
        .map_err(storage)?;
    Ok(done.rows_affected() == 1)
}

/// The tree of a card.
pub async fn of_task(pool: &SqlitePool, task: &str) -> Result<Option<TreeRow>, AppError> {
    let row = query("SELECT * FROM code_team_trees WHERE task_id = ?")
        .bind(task)
        .fetch_optional(pool)
        .await
        .map_err(storage)?;
    row.as_ref().map(read).transpose()
}

/// The trees of a mandate, in the order they were made.
pub async fn of_mandate(pool: &SqlitePool, mandate: &str) -> Result<Vec<TreeRow>, AppError> {
    query("SELECT * FROM code_team_trees WHERE mandate_id = ? ORDER BY created_at, id")
        .bind(mandate)
        .fetch_all(pool)
        .await
        .map_err(storage)?
        .iter()
        .map(read)
        .collect()
}

/// Every tree of a folder that is not cleaned: what no mandate may make
/// twice.
pub async fn live_in(pool: &SqlitePool, root: &str) -> Result<Vec<TreeRow>, AppError> {
    query("SELECT * FROM code_team_trees WHERE root = ? AND phase <> 'cleaned'")
        .bind(root)
        .fetch_all(pool)
        .await
        .map_err(storage)?
        .iter()
        .map(read)
        .collect()
}

/// Writes the row of a tree about to be made, BEFORE git touches the disk.
/// A card has one tree: a second is refused by the table.
#[allow(clippy::too_many_arguments)]
pub async fn insert_creating(
    pool: &SqlitePool,
    mandate: &str,
    task: &str,
    root: &str,
    rel: &str,
    branch: &str,
    base_commit: &str,
    main_ref: &str,
) -> Result<TreeRow, AppError> {
    let id = format!("tree_{}", uuid::Uuid::new_v4().simple());
    let at = now();
    query(
        "INSERT INTO code_team_trees (id, mandate_id, task_id, root, rel, branch, base_commit, main_ref, phase, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'creating', ?, ?)",
    )
    .bind(&id)
    .bind(mandate)
    .bind(task)
    .bind(root)
    .bind(rel)
    .bind(branch)
    .bind(base_commit)
    .bind(main_ref)
    .bind(&at)
    .bind(&at)
    .execute(pool)
    .await
    .map_err(storage)?;
    of_task(pool, task)
        .await?
        .ok_or_else(|| failed("the tree just made cannot be read"))
}

/// Moves a tree from `from` to `to`, only if it is still in `from`.
pub async fn advance(
    pool: &SqlitePool,
    id: &str,
    from: Phase,
    to: Phase,
    reason: &str,
) -> Result<bool, AppError> {
    let done = query(
        "UPDATE code_team_trees SET phase = ?, reason = ?, updated_at = ? WHERE id = ? AND phase = ?",
    )
    .bind(to.as_str())
    .bind(reason)
    .bind(now())
    .bind(id)
    .bind(from.as_str())
    .execute(pool)
    .await
    .map_err(storage)?;
    Ok(done.rows_affected() == 1)
}

/// The tree is made: its identity is kept, and it is ready.
pub async fn ready(pool: &SqlitePool, id: &str, identity: (u64, u64)) -> Result<bool, AppError> {
    let done = query("UPDATE code_team_trees SET phase = 'ready', dev = ?, ino = ?, updated_at = ? WHERE id = ? AND phase = 'creating'")
        .bind(identity.0.to_string())
        .bind(identity.1.to_string())
        .bind(now())
        .bind(id)
        .execute(pool)
        .await
        .map_err(storage)?;
    Ok(done.rows_affected() == 1)
}

/// The commit of the tree's work, kept once made.
pub async fn keep_tip(pool: &SqlitePool, id: &str, tip: &str) -> Result<(), AppError> {
    query("UPDATE code_team_trees SET branch_tip = ?, updated_at = ? WHERE id = ?")
        .bind(tip)
        .bind(now())
        .bind(id)
        .execute(pool)
        .await
        .map_err(storage)?;
    Ok(())
}

/// Takes the folder's one merge: the row goes `ready` to `merging`, with
/// what the merge will write, in the same statement. A second merge in the
/// folder is refused by the index, a tree no longer ready by the phase.
pub async fn begin_merge(
    pool: &SqlitePool,
    id: &str,
    from: &str,
    tree: &str,
    commit: &str,
) -> Result<bool, AppError> {
    let done = query("UPDATE code_team_trees SET phase = 'merging', merge_from = ?, merge_tree = ?, merge_commit = ?, updated_at = ? WHERE id = ? AND phase = 'ready'")
        .bind(from)
        .bind(tree)
        .bind(commit)
        .bind(now())
        .bind(id)
        .execute(pool)
        .await
        .map_err(storage)?;
    Ok(done.rows_affected() == 1)
}

/// The card `task` waits for, if the pilot serialized it.
pub async fn after_of(pool: &SqlitePool, task: &str) -> Result<Option<String>, AppError> {
    Ok(
        query("SELECT after_task_id FROM code_team_serial WHERE task_id = ?")
            .bind(task)
            .fetch_optional(pool)
            .await
            .map_err(storage)?
            .map(|row| row.get("after_task_id")),
    )
}

/// Every serialization of a mandate, `(task, after)`.
pub async fn serials(pool: &SqlitePool, mandate: &str) -> Result<Vec<(String, String)>, AppError> {
    Ok(query(
        "SELECT s.task_id, s.after_task_id FROM code_team_serial s JOIN code_team_tasks t ON t.id = s.task_id WHERE t.mandate_id = ?",
    )
    .bind(mandate)
    .fetch_all(pool)
    .await
    .map_err(storage)?
    .into_iter()
    .map(|row| (row.get("task_id"), row.get("after_task_id")))
    .collect())
}
