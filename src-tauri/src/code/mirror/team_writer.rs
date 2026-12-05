//! The desktop's side of the team's queue on a run mirror (lot C7.6): the
//! digest a run's mirror carries, read from the loop's rows, and the write
//! that follows a change of the loop. Desktop only: the phone has no loop.

use serde_json::{json, Value};
use sqlx::query::query;
use sqlx::row::Row as _;
use sqlx_sqlite::SqlitePool;

use super::filters::{has_secret, safe_title};
use super::team::{check, MAX_ASK_CHARS};
use crate::code::team::orchestrator::reader;
use crate::domain::types::AppError;

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// The word a task's last turn ends with on the phone. A turn the loop gave up
/// on without starting it is `unstarted`, not the `silent` of its rows: the
/// phone reads the same thing as the desktop and not "nothing readable" (C7.6
/// pass 6, D4). It is a word of the closed `outcome` key, so no digest key is
/// added and an older phone shows the word as it is.
fn digest_outcome(line: &Value) -> Option<&str> {
    if line["neverStarted"] == true {
        return Some("unstarted");
    }
    line["outcome"].as_str()
}

/// The digest of the loop of `mandate_id`, or `None` when it has none, or
/// when what it would say fails its own check (nothing half-written).
pub async fn digest_of_mandate(pool: &SqlitePool, mandate_id: &str) -> Option<String> {
    let view = reader::view(pool, mandate_id).await.ok()?;
    let sum = |key: &str| -> f64 {
        view[key]
            .as_object()
            .map(|map| map.values().filter_map(Value::as_f64).sum())
            .unwrap_or(0.0)
    };
    let lines = view["lines"].as_array()?;
    let waiting_for = text(&view["waiting"]).to_string();
    let (kind, waiting_task) = match waiting_for.split_once(':') {
        Some((kind @ ("decision" | "answer"), task)) if view["status"] == "waiting" => (kind, task),
        _ => ("", ""),
    };
    let mut tasks = Vec::new();
    let mut ask = Value::Null;
    for card in view["cards"].as_array()? {
        let id = text(&card["id"]);
        let mine: Vec<&Value> = lines
            .iter()
            .filter(|line| text(&line["taskId"]) == id)
            .collect();
        let last = mine.last();
        let retry = mine
            .iter()
            .filter_map(|line| line["attempt"].as_i64())
            .max()
            .unwrap_or(0);
        let n = card["position"].as_i64().unwrap_or(0) + 1;
        tasks.push(json!({
            "n": n,
            "title": safe_title(text(&card["title"])),
            "kind": text(&card["checkKind"]),
            "status": text(&card["status"]),
            "phase": last.map_or("", |line| text(&line["phase"])),
            "outcome": last.and_then(|line| digest_outcome(line)),
            "retry": retry.clamp(0, 10),
            "spent": card["spentUsd"].as_f64().unwrap_or(0.0),
            "budget": card["budgetUsd"].as_f64().unwrap_or(0.0),
        }));
        if kind == "answer" && id == waiting_task {
            let question = card["log"]
                .as_array()
                .and_then(|log| log.iter().rev().find(|entry| entry["kind"] == "question"));
            if let Some(question) = question {
                let said: String = text(&question["text"])
                    .chars()
                    .take(MAX_ASK_CHARS)
                    .collect();
                if !has_secret(&said) {
                    ask = json!({"n": n, "q": question["seq"].as_i64().unwrap_or(0), "text": said});
                }
            }
        }
    }
    let digest = json!({
        "v": 1,
        "status": text(&view["status"]),
        "waiting": kind,
        "composition": text(&view["composition"]),
        "spent": (sum("spent") * 100.0).round() / 100.0,
        "cap": sum("caps"),
        "maybe": view["maybeBilledUsd"].as_f64().unwrap_or(0.0),
        "tasks": tasks,
        "ask": ask,
    })
    .to_string();
    check(&digest).ok().map(|()| digest)
}

/// Writes the team's queue on the mirror of the run a team works, now: the
/// loop moved. The run's own refresh never touches this column, so the two
/// writes cannot race each other. A mandate whose chat has no run does
/// nothing.
///
/// # Errors
///
/// A database that cannot be read or written.
pub async fn refresh_team(pool: &SqlitePool, mandate_id: &str) -> Result<(), AppError> {
    let failed = |error: sqlx::error::Error| AppError::new("code_mirror_failed", error.to_string());
    let run: Option<String> = query(
        "SELECT r.id FROM code_runs r JOIN council_mandates m ON m.session_id = r.session_id
         WHERE m.id = ?1 ORDER BY r.created_at DESC LIMIT 1",
    )
    .bind(mandate_id)
    .fetch_optional(pool)
    .await
    .map_err(failed)?
    .map(|row| row.get("id"));
    let Some(run) = run else {
        return Ok(());
    };
    // The mirror exists first (a run's refresh writes it, or does not for a
    // private run, and then there is nothing to say).
    super::super::mirror::flush(pool, &run).await?;
    let digest = digest_of_mandate(pool, mandate_id).await;
    let at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let written = query(
        "UPDATE code_run_mirrors SET team = ?1, updated_at = ?2 WHERE run_id = ?3 AND team IS NOT ?1",
    )
    .bind(digest)
    .bind(at)
    .bind(&run)
    .execute(pool)
    .await
    .map_err(failed)?
    .rows_affected();
    if written > 0 {
        crate::account::poke();
    }
    Ok(())
}
