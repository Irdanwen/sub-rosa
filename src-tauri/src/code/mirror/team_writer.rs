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
            "outcome": last.and_then(|line| line["outcome"].as_str()),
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
                    ask = json!({"n": n, "text": said});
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

/// The digest of the team that works `run_id`: the mandate whose chat the
/// run belongs to. `None` for a run no team works.
pub async fn digest_of_run(pool: &SqlitePool, run_id: &str) -> Option<String> {
    let session: Option<String> = query("SELECT session_id FROM code_runs WHERE id = ?1")
        .bind(run_id)
        .fetch_optional(pool)
        .await
        .ok()??
        .get("session_id");
    let mandate: String = query(
        "SELECT m.id FROM council_mandates m JOIN code_team_loops l ON l.mandate_id = m.id
         WHERE m.session_id = ?1 ORDER BY m.created_at DESC LIMIT 1",
    )
    .bind(session?)
    .fetch_optional(pool)
    .await
    .ok()??
    .get("id");
    digest_of_mandate(pool, &mandate).await
}

/// Rewrites the mirror of the run a team works, now: the loop moved. A
/// mandate whose chat has no run, or no mirror to write, does nothing.
///
/// # Errors
///
/// A database that cannot be read or written.
pub async fn refresh_team(pool: &SqlitePool, mandate_id: &str) -> Result<(), AppError> {
    let run: Option<String> = query(
        "SELECT r.id FROM code_runs r JOIN council_mandates m ON m.session_id = r.session_id
         WHERE m.id = ?1 ORDER BY r.created_at DESC LIMIT 1",
    )
    .bind(mandate_id)
    .fetch_optional(pool)
    .await
    .map_err(|error| AppError::new("code_mirror_failed", error.to_string()))?
    .map(|row| row.get("id"));
    match run {
        Some(run) => super::super::mirror::flush(pool, &run).await,
        None => Ok(()),
    }
}
