//! The loop's rows (migration 095): what the loop reads and writes, and
//! nothing else does. A paid call's line carries its reservation, so the
//! intent, the hold on the role's cap and the card's budget, and the
//! "maybe billed" a restart reads are one write.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sqlx::query::query;
use sqlx::row::Row as _;
use sqlx_sqlite::SqlitePool;

use super::{Illegible, Outcome, Phase, State, Status, FORMAT, LINE_ROLES};
use crate::domain::types::AppError;

fn storage(error: sqlx::error::Error) -> AppError {
    AppError::new("code_team_loop_failed", error.to_string())
}

/// One seat of the roster the loop froze.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeatRow {
    pub role: String,
    pub model: String,
}

/// A loop, as the database keeps it.
#[derive(Clone, Debug)]
pub struct LoopRow {
    pub mandate_id: String,
    pub composition: String,
    pub seats: Vec<SeatRow>,
    pub tree: String,
    pub caps: BTreeMap<String, f64>,
    pub brief: String,
    pub builder_session: String,
    pub status: Status,
    pub waiting: String,
    pub updated_at: String,
}

impl LoopRow {
    /// The model of a role's first seat.
    #[must_use]
    pub fn model_of(&self, role: &str) -> Option<&str> {
        self.seats
            .iter()
            .find(|seat| seat.role == role)
            .map(|seat| seat.model.as_str())
    }

    /// Every model of a role (the verdict has several seats).
    #[must_use]
    pub fn models_of(&self, role: &str) -> Vec<&str> {
        self.seats
            .iter()
            .filter(|seat| seat.role == role)
            .map(|seat| seat.model.as_str())
            .collect()
    }
}

/// A card as the loop needs it.
#[derive(Clone, Debug)]
pub struct CardRow {
    pub id: String,
    pub position: i64,
    pub status: String,
    pub check_kind: String,
    pub budget_usd: f64,
    pub spent_usd: f64,
    pub title: String,
    /// The seqs of the log's questions that have an answer.
    pub answered: Vec<i64>,
}

/// A line.
#[derive(Clone, Debug)]
pub struct Line {
    pub id: String,
    pub mandate_id: String,
    pub n: i64,
    pub task_id: String,
    pub phase: Phase,
    pub attempt: i64,
    pub turn: i64,
    pub role: String,
    pub state: State,
    pub outcome: Option<Outcome>,
    pub paid: bool,
    pub reserved_usd: f64,
    pub cost_usd: f64,
    pub reply: String,
    pub detail: serde_json::Value,
}

impl Line {
    /// What the line counts against its role and its card.
    #[must_use]
    pub fn counted_usd(&self) -> f64 {
        match self.state {
            State::Settled | State::Answered => self.cost_usd,
            State::Intended | State::Lost => self.reserved_usd,
        }
    }
}

/// Everything the plan reads.
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub row: LoopRow,
    pub cards: Vec<CardRow>,
    pub lines: Vec<Line>,
}

impl Snapshot {
    /// A card's lines, in the order they were written.
    #[must_use]
    pub fn lines_of(&self, task: &str) -> Vec<&Line> {
        self.lines
            .iter()
            .filter(|line| line.task_id == task)
            .collect()
    }

    /// What `role` has spent or holds.
    #[must_use]
    pub fn counted_by_role(&self, role: &str) -> f64 {
        self.lines
            .iter()
            .filter(|line| line.role == role)
            .map(Line::counted_usd)
            .sum()
    }
}

/// Why a loop could not be loaded.
#[derive(Debug)]
pub enum LoadError {
    Missing,
    Illegible(Illegible),
    Db(AppError),
}

/// What a start writes.
pub struct Start<'a> {
    pub mandate_id: &'a str,
    pub composition: &'a str,
    pub seats: &'a [SeatRow],
    pub tree: &'a str,
    pub caps: &'a BTreeMap<String, f64>,
    pub brief: &'a str,
}

fn now() -> String {
    crate::db::repositories::timestamp()
}

/// The sha256 of the brief, as the loop row keeps it.
#[must_use]
pub fn print_of(text: &str) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Starts the loop of `mandate_id`: its row, and the two phases done before
/// the cards (the interview and the mandate) as settled lines. Refused when
/// the mandate has no cards, when a loop exists for it, or when another
/// loop owns the folder (one writer a tree).
pub async fn start(pool: &SqlitePool, start: &Start<'_>) -> Result<(), AppError> {
    let mut tx = pool.begin().await.map_err(storage)?;
    let cards: i64 = query("SELECT COUNT(*) AS n FROM code_team_tasks WHERE mandate_id = ?")
        .bind(start.mandate_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(storage)?
        .get("n");
    if cards == 0 {
        return Err(AppError::new(
            "code_team_loop_no_cards",
            "The team starts from the cards of a mandate the council issued.",
        ));
    }
    let at = now();
    let inserted = query(
        "INSERT INTO code_team_loops (mandate_id, format, composition, roster_json, tree, caps_json, brief, brief_sha256, status, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'running', ?, ?)",
    )
    .bind(start.mandate_id)
    .bind(FORMAT)
    .bind(start.composition)
    .bind(serde_json::to_string(start.seats).unwrap_or_default())
    .bind(start.tree)
    .bind(serde_json::to_string(start.caps).unwrap_or_default())
    .bind(start.brief)
    .bind(print_of(start.brief))
    .bind(&at)
    .bind(&at)
    .execute(&mut *tx)
    .await;
    if let Err(error) = inserted {
        let text = error.to_string();
        return Err(if text.contains("UNIQUE") {
            AppError::new(
                "code_team_loop_busy",
                "A loop already writes in this folder, or this mandate already has one.",
            )
        } else {
            storage(error)
        });
    }
    for (n, phase) in [(1_i64, Phase::Interview), (2, Phase::Mandate)] {
        insert_line(
            &mut tx,
            &Intent {
                mandate_id: start.mandate_id,
                task_id: "",
                phase,
                attempt: 0,
                turn: 0,
                role: "app",
                tree: start.tree,
                paid: false,
                wanted_usd: 0.0,
                floor_usd: 0.0,
                detail: serde_json::json!({}),
            },
            n,
            0.0,
            State::Settled,
            Some(Outcome::Ok),
        )
        .await?;
    }
    tx.commit().await.map_err(storage)
}

/// What a line is written with before its call.
pub struct Intent<'a> {
    pub mandate_id: &'a str,
    pub task_id: &'a str,
    pub phase: Phase,
    pub attempt: i64,
    pub turn: i64,
    pub role: &'a str,
    pub tree: &'a str,
    pub paid: bool,
    /// What the call would like held, and the least it can do with.
    pub wanted_usd: f64,
    pub floor_usd: f64,
    pub detail: serde_json::Value,
}

/// Why a line was not written.
#[derive(Debug, PartialEq)]
pub enum Refusal {
    /// The role's cap or the card's budget has less than the floor left.
    NoBudget {
        role: String,
    },
    /// A line of the card is open, or another builder writes in the tree.
    Busy,
    /// The loop is not running.
    NotRunning,
    Db(String),
}

/// Serialises reservations: one at a time in this process, so two calls made
/// together never hold the same remainder.
static RESERVE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn insert_line(
    tx: &mut sqlx::transaction::Transaction<'_, sqlx_sqlite::Sqlite>,
    intent: &Intent<'_>,
    n: i64,
    reserved: f64,
    state: State,
    outcome: Option<Outcome>,
) -> Result<String, AppError> {
    let id = format!("line_{}", uuid::Uuid::new_v4().simple());
    let at = now();
    query(
        "INSERT INTO code_team_lines (id, mandate_id, n, task_id, phase, attempt, turn, role, tree, state, outcome, paid, reserved_usd, detail_json, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(intent.mandate_id)
    .bind(n)
    .bind(intent.task_id)
    .bind(intent.phase.as_str())
    .bind(intent.attempt)
    .bind(intent.turn)
    .bind(intent.role)
    .bind(intent.tree)
    .bind(state.as_str())
    .bind(outcome.map_or("", Outcome::as_str))
    .bind(i64::from(intent.paid))
    .bind(reserved)
    .bind(intent.detail.to_string())
    .bind(&at)
    .bind(&at)
    .execute(&mut **tx)
    .await
    .map_err(storage)?;
    Ok(id)
}

/// Writes the line of a call about to be made, holding its reservation. A
/// call that is not paid holds nothing. The write is refused, and so is the
/// call, when the loop is not running, when the role or the card cannot
/// hold the floor, or when the card already has an open line or the tree
/// already has a builder at work.
pub async fn intend(pool: &SqlitePool, intent: &Intent<'_>) -> Result<Line, Refusal> {
    let _one_at_a_time = RESERVE.lock().await;
    let db = |error: sqlx::error::Error| Refusal::Db(error.to_string());
    let mut tx = pool.begin().await.map_err(db)?;
    let status: Option<String> = query("SELECT status FROM code_team_loops WHERE mandate_id = ?")
        .bind(intent.mandate_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?
        .map(|row| row.get("status"));
    if status.as_deref() != Some(Status::Running.as_str()) {
        return Err(Refusal::NotRunning);
    }
    let mut reserved = 0.0;
    if intent.paid {
        let caps: String = query("SELECT caps_json FROM code_team_loops WHERE mandate_id = ?")
            .bind(intent.mandate_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?
            .get("caps_json");
        let caps: BTreeMap<String, f64> = serde_json::from_str(&caps).unwrap_or_default();
        // No cap for the role: nothing to spend (a run without a budget
        // spends nothing).
        let cap = caps.get(intent.role).copied().unwrap_or(0.0);
        let held: f64 = query(
            "SELECT COALESCE(SUM(CASE WHEN state IN ('settled', 'answered') THEN cost_usd ELSE reserved_usd END), 0.0) AS held
             FROM code_team_lines WHERE mandate_id = ? AND role = ?",
        )
        .bind(intent.mandate_id)
        .bind(intent.role)
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?
        .get("held");
        let mut left = cap - held;
        if !intent.task_id.is_empty() {
            let card = query("SELECT budget_usd, spent_usd FROM code_team_tasks WHERE id = ?")
                .bind(intent.task_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db)?;
            let Some(card) = card else {
                return Err(Refusal::NoBudget {
                    role: intent.role.to_string(),
                });
            };
            let open: f64 = query(
                "SELECT COALESCE(SUM(reserved_usd), 0.0) AS open FROM code_team_lines WHERE task_id = ? AND state = 'intended'",
            )
            .bind(intent.task_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?
            .get("open");
            let card_left =
                card.get::<f64, _>("budget_usd") - card.get::<f64, _>("spent_usd") - open;
            left = left.min(card_left);
        }
        let floor = intent.floor_usd.max(0.0);
        if !left.is_finite() || !intent.wanted_usd.is_finite() || left < floor || left <= 0.0 {
            return Err(Refusal::NoBudget {
                role: intent.role.to_string(),
            });
        }
        reserved = intent.wanted_usd.min(left);
    }
    let n: i64 =
        query("SELECT COALESCE(MAX(n), 0) + 1 AS n FROM code_team_lines WHERE mandate_id = ?")
            .bind(intent.mandate_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?
            .get("n");
    let id = match insert_line(&mut tx, intent, n, reserved, State::Intended, None).await {
        Ok(id) => id,
        Err(error) => {
            return Err(if error.message.contains("UNIQUE") {
                Refusal::Busy
            } else {
                Refusal::Db(error.message)
            })
        }
    };
    tx.commit().await.map_err(db)?;
    drop(_one_at_a_time);
    match line(pool, &id).await {
        Ok(Some(line)) => Ok(line),
        _ => Err(Refusal::Db("the line just written cannot be read".into())),
    }
}

fn read_line(row: &sqlx_sqlite::SqliteRow) -> Result<Line, Illegible> {
    let id: String = row.get("id");
    let word = |column: &str| row.get::<String, _>(column);
    let phase = Phase::parse(&word("phase"))
        .ok_or_else(|| Illegible::new(format!("the phase {:?} of a line", word("phase"))))?;
    let state = State::parse(&word("state"))
        .ok_or_else(|| Illegible::new(format!("the state {:?} of a line", word("state"))))?;
    let outcome = match word("outcome").as_str() {
        "" => None,
        other => Some(
            Outcome::parse(other)
                .ok_or_else(|| Illegible::new(format!("the outcome {other:?} of a line")))?,
        ),
    };
    let role = word("role");
    if !LINE_ROLES.contains(&role.as_str()) {
        return Err(Illegible::new(format!("the role {role:?} of a line")));
    }
    let detail = serde_json::from_str(&word("detail_json"))
        .map_err(|_| Illegible::new(format!("the detail of the line {id}")))?;
    Ok(Line {
        id,
        mandate_id: word("mandate_id"),
        n: row.get("n"),
        task_id: word("task_id"),
        phase,
        attempt: row.get("attempt"),
        turn: row.get("turn"),
        role,
        state,
        outcome,
        paid: row.get::<i64, _>("paid") == 1,
        reserved_usd: row.get("reserved_usd"),
        cost_usd: row.get("cost_usd"),
        reply: word("reply"),
        detail,
    })
}

/// One line by id.
pub async fn line(pool: &SqlitePool, id: &str) -> Result<Option<Line>, AppError> {
    let row = query("SELECT * FROM code_team_lines WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(storage)?;
    match row {
        Some(row) => read_line(&row)
            .map(Some)
            .map_err(|bad| AppError::new("code_team_loop_illegible", bad.sentence())),
        None => Ok(None),
    }
}

/// The loop, its cards and its lines, read whole. A row of a later version,
/// or with a word this build does not know, is [`LoadError::Illegible`].
pub async fn load(pool: &SqlitePool, mandate_id: &str) -> Result<Snapshot, LoadError> {
    let row = query("SELECT * FROM code_team_loops WHERE mandate_id = ?")
        .bind(mandate_id)
        .fetch_optional(pool)
        .await
        .map_err(|error| LoadError::Db(storage(error)))?
        .ok_or(LoadError::Missing)?;
    let bad = |what: String| LoadError::Illegible(Illegible::new(what));
    let format: i64 = row.get("format");
    if format != FORMAT {
        return Err(bad(format!("a loop of format {format}")));
    }
    let status = Status::parse(&row.get::<String, _>("status"))
        .ok_or_else(|| bad("the status of the loop".into()))?;
    let seats: Vec<SeatRow> = serde_json::from_str(&row.get::<String, _>("roster_json"))
        .map_err(|_| bad("the roster of the loop".into()))?;
    let caps: BTreeMap<String, f64> = serde_json::from_str(&row.get::<String, _>("caps_json"))
        .map_err(|_| bad("the caps of the loop".into()))?;
    let loop_row = LoopRow {
        mandate_id: mandate_id.to_string(),
        composition: row.get("composition"),
        seats,
        tree: row.get("tree"),
        caps,
        brief: row.get("brief"),
        builder_session: row.get("builder_session"),
        status,
        waiting: row.get("waiting"),
        updated_at: row.get("updated_at"),
    };
    let mut cards = Vec::new();
    for card in query("SELECT id, position, status, check_kind, budget_usd, spent_usd, title FROM code_team_tasks WHERE mandate_id = ? ORDER BY position")
        .bind(mandate_id)
        .fetch_all(pool)
        .await
        .map_err(|error| LoadError::Db(storage(error)))?
    {
        let id: String = card.get("id");
        let answered = query("SELECT answers FROM code_team_task_log WHERE task_id = ? AND kind = 'answer' AND answers IS NOT NULL")
            .bind(&id)
            .fetch_all(pool)
            .await
            .map_err(|error| LoadError::Db(storage(error)))?
            .into_iter()
            .map(|row| row.get("answers"))
            .collect();
        cards.push(CardRow {
            id,
            position: card.get("position"),
            status: card.get("status"),
            check_kind: card.get("check_kind"),
            budget_usd: card.get("budget_usd"),
            spent_usd: card.get("spent_usd"),
            title: card.get("title"),
            answered,
        });
    }
    let mut lines = Vec::new();
    for line in query("SELECT * FROM code_team_lines WHERE mandate_id = ? ORDER BY n")
        .bind(mandate_id)
        .fetch_all(pool)
        .await
        .map_err(|error| LoadError::Db(storage(error)))?
    {
        lines.push(read_line(&line).map_err(LoadError::Illegible)?);
    }
    Ok(Snapshot {
        row: loop_row,
        cards,
        lines,
    })
}

/// The mandates whose loop is running.
pub async fn running(pool: &SqlitePool) -> Result<Vec<String>, AppError> {
    Ok(
        query(
            "SELECT mandate_id FROM code_team_loops WHERE status = 'running' ORDER BY updated_at",
        )
        .fetch_all(pool)
        .await
        .map_err(storage)?
        .into_iter()
        .map(|row| row.get("mandate_id"))
        .collect(),
    )
}

async fn add_card_spend(
    tx: &mut sqlx::transaction::Transaction<'_, sqlx_sqlite::Sqlite>,
    task: &str,
    usd: f64,
) -> Result<(), AppError> {
    if task.is_empty() || usd <= 0.0 {
        return Ok(());
    }
    query("UPDATE code_team_tasks SET spent_usd = spent_usd + ?, updated_at = ? WHERE id = ?")
        .bind(usd)
        .bind(now())
        .bind(task)
        .execute(&mut **tx)
        .await
        .map_err(storage)?;
    Ok(())
}

/// The paid call is over: its reply is kept and its cost counted (the card's
/// spend moves with it), the reservation given back. The app's step on the
/// reply is still to make, and may be made again.
pub async fn answer(
    pool: &SqlitePool,
    id: &str,
    reply: &str,
    cost_usd: f64,
    detail: &serde_json::Value,
) -> Result<bool, AppError> {
    if !cost_usd.is_finite() || cost_usd < 0.0 {
        return Err(AppError::new(
            "code_team_spend_invalid",
            "A cost is a positive amount.",
        ));
    }
    let mut tx = pool.begin().await.map_err(storage)?;
    let task: Option<String> =
        query("SELECT task_id FROM code_team_lines WHERE id = ? AND state = 'intended'")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(storage)?
            .map(|row| row.get("task_id"));
    let Some(task) = task else {
        return Ok(false);
    };
    query("UPDATE code_team_lines SET state = 'answered', reply = ?, cost_usd = ?, detail_json = ?, updated_at = ? WHERE id = ?")
        .bind(reply)
        .bind(cost_usd)
        .bind(detail.to_string())
        .bind(now())
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(storage)?;
    add_card_spend(&mut tx, &task, cost_usd).await?;
    tx.commit().await.map_err(storage)?;
    Ok(true)
}

/// The app's step on a line is done: it ends with `outcome`. A line not yet
/// answered (an app line) is settled from `intended` directly; one already
/// settled or lost stays as it is and says so.
pub async fn settle(
    pool: &SqlitePool,
    id: &str,
    outcome: Outcome,
    detail: &serde_json::Value,
) -> Result<bool, AppError> {
    let done = query("UPDATE code_team_lines SET state = 'settled', outcome = ?, detail_json = ?, updated_at = ? WHERE id = ? AND state IN ('intended', 'answered')")
        .bind(outcome.as_str())
        .bind(detail.to_string())
        .bind(now())
        .bind(id)
        .execute(pool)
        .await
        .map_err(storage)?;
    Ok(done.rows_affected() == 1)
}

/// A line left `intended` by a process that did not make its call: lost,
/// its reservation counted as spent on its card.
pub async fn lose(pool: &SqlitePool, id: &str) -> Result<bool, AppError> {
    let mut tx = pool.begin().await.map_err(storage)?;
    let row = query(
        "SELECT task_id, reserved_usd FROM code_team_lines WHERE id = ? AND state = 'intended'",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(storage)?;
    let Some(row) = row else {
        return Ok(false);
    };
    let reserved: f64 = row.get("reserved_usd");
    query(
        "UPDATE code_team_lines SET state = 'lost', outcome = 'lost', updated_at = ? WHERE id = ?",
    )
    .bind(now())
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(storage)?;
    add_card_spend(&mut tx, &row.get::<String, _>("task_id"), reserved).await?;
    tx.commit().await.map_err(storage)?;
    Ok(true)
}

/// Moves the loop to `status`, `waiting` saying why it waits.
pub async fn set_status(
    pool: &SqlitePool,
    mandate_id: &str,
    status: Status,
    waiting: &str,
) -> Result<(), AppError> {
    query(
        "UPDATE code_team_loops SET status = ?, waiting = ?, updated_at = ? WHERE mandate_id = ?",
    )
    .bind(status.as_str())
    .bind(waiting)
    .bind(now())
    .bind(mandate_id)
    .execute(pool)
    .await
    .map_err(|error| {
        let text = error.to_string();
        if text.contains("UNIQUE") {
            AppError::new(
                "code_team_loop_busy",
                "Another loop writes in this folder now.",
            )
        } else {
            storage(error)
        }
    })?;
    Ok(())
}

/// Moves a card to a status of 087's closed list.
pub async fn set_card_status(pool: &SqlitePool, task: &str, status: &str) -> Result<(), AppError> {
    query("UPDATE code_team_tasks SET status = ?, updated_at = ? WHERE id = ?")
        .bind(status)
        .bind(now())
        .bind(task)
        .execute(pool)
        .await
        .map_err(storage)?;
    Ok(())
}

/// The builder's session kept for the next task (empty: made new).
pub async fn set_builder_session(
    pool: &SqlitePool,
    mandate_id: &str,
    session: &str,
) -> Result<(), AppError> {
    query("UPDATE code_team_loops SET builder_session = ?, updated_at = ? WHERE mandate_id = ?")
        .bind(session)
        .bind(now())
        .bind(mandate_id)
        .execute(pool)
        .await
        .map_err(storage)?;
    Ok(())
}

/// Writes the line of an app step that was made, settled at once: an app
/// step holds nothing and calls nobody, so it has no intent to leave open
/// (a step cut short leaves no line, and the plan asks for it again).
pub async fn note(
    pool: &SqlitePool,
    intent: &Intent<'_>,
    outcome: Outcome,
) -> Result<Line, AppError> {
    let _one_at_a_time = RESERVE.lock().await;
    let mut tx = pool.begin().await.map_err(storage)?;
    let n: i64 =
        query("SELECT COALESCE(MAX(n), 0) + 1 AS n FROM code_team_lines WHERE mandate_id = ?")
            .bind(intent.mandate_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(storage)?
            .get("n");
    let id = insert_line(&mut tx, intent, n, 0.0, State::Settled, Some(outcome)).await?;
    tx.commit().await.map_err(storage)?;
    line(pool, &id)
        .await?
        .ok_or_else(|| AppError::new("code_team_loop_failed", "The line just written is gone."))
}

/// Moves a loop from waiting to running, only if it still waits for exactly
/// `waiting`: one conditional write, so that of two callers one wins.
pub async fn resume_waiting(
    pool: &SqlitePool,
    mandate_id: &str,
    waiting: &str,
) -> Result<bool, AppError> {
    let done = query("UPDATE code_team_loops SET status = 'running', waiting = '', updated_at = ? WHERE mandate_id = ? AND status = 'waiting' AND waiting = ?")
        .bind(now())
        .bind(mandate_id)
        .bind(waiting)
        .execute(pool)
        .await
        .map_err(storage)?;
    Ok(done.rows_affected() == 1)
}
