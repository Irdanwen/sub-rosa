//! The surface's reads, and the contract with the window: the names it
//! listens to and the shapes it reads and sends are the ones in the two
//! files `src/lib/code/team-events.json` and `src/lib/code/fixtures/`,
//! which the TypeScript tests read too. A name or a field that moves on one
//! side only fails here.

use serde_json::{json, Value};
use sqlx::query::query;

use super::drive;
use super::effects::TEAM_EVENT;
use super::ledger;
use super::reader::{self, LANE_MAX_BYTES, TEAM_CHANGED_EVENT};
use super::test_support::{
    answer, mandate_with_cards, pool, price_of, seats, started, Script, CHECKS,
};
use super::turns::{TurnReport, TurnRequest};
use super::Phase;

const EVENTS: &str = include_str!("../../../../../src/lib/code/team-events.json");
const REQUEST: &str =
    include_str!("../../../../../src/lib/code/fixtures/team-turn-request.v1.json");
const REPORT: &str = include_str!("../../../../../src/lib/code/fixtures/team-turn-report.v1.json");
const VIEW: &str = include_str!("../../../../../src/lib/code/fixtures/team-view.v1.json");

/// The shape of a value: leaves by their type, an array by its first element.
fn shape(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            Value::Object(map.iter().map(|(k, v)| (k.clone(), shape(v))).collect())
        }
        Value::Array(items) => Value::Array(items.first().map(shape).into_iter().collect()),
        Value::Null => json!("null"),
        Value::Bool(_) => json!("bool"),
        Value::Number(_) => json!("number"),
        Value::String(_) => json!("string"),
    }
}

#[test]
fn the_event_names_are_the_ones_the_surface_listens_to() {
    let names: Value = serde_json::from_str(EVENTS).unwrap();
    assert_eq!(names["turn"], TEAM_EVENT);
    assert_eq!(names["changed"], TEAM_CHANGED_EVENT);
    assert_eq!(names["maxReprises"], super::MAX_REPRISES);
    assert_eq!(names["leaseSeconds"], super::surface::LEASE.as_secs());
}

const COMMANDS: &str = include_str!("../commands.rs");
const LIB: &str = include_str!("../../../lib.rs");

/// Every command the surface sends is one the desktop defines and registers,
/// under the very name in the shared file (the lease's `code_team_loop_listen`
/// with them: a window that says it listens by another name is not heard).
#[test]
fn the_commands_the_surface_sends_are_the_ones_the_desktop_registers() {
    let names: Value = serde_json::from_str(EVENTS).unwrap();
    for (_, name) in names["commands"].as_object().unwrap() {
        let name = name.as_str().unwrap();
        let defined = COMMANDS.contains(&format!("pub async fn {name}("))
            || COMMANDS.contains(&format!("pub fn {name}("));
        assert!(defined, "{name} is not defined in commands.rs");
        assert_eq!(
            LIB.matches(&format!("code::team::commands::{name},"))
                .count(),
            1,
            "{name} is not registered once, in the desktop's list"
        );
    }
    assert_eq!(names["commands"]["listen"], "code_team_loop_listen");
}

#[test]
fn a_turn_request_serializes_as_the_surface_reads_it() {
    let sample = TurnRequest {
        line_id: "line-1".into(),
        mandate_id: "mandate-1".into(),
        task_id: "task-1".into(),
        phase: Phase::Code,
        role: "builder".into(),
        model: "kimi-k2-7-code".into(),
        attempt: 0,
        turn: 0,
        session: None,
        tree: "/work/acme".into(),
        prompt: "Repository brief.\n\nTask 1.".into(),
        reserved_usd: 0.8,
    };
    let sent = serde_json::to_value(&sample).unwrap();
    assert_eq!(sent, serde_json::from_str::<Value>(REQUEST).unwrap());
}

#[test]
fn a_report_the_surface_sends_is_read_whole() {
    let report: TurnReport = serde_json::from_str(REPORT).unwrap();
    assert_eq!(report.line_id, "line-1");
    assert_eq!(report.reply.as_deref(), Some("Done."));
    assert_eq!(report.cost_usd, Some(0.2));
    assert_eq!(report.input_tokens, Some(1200));
    assert_eq!(report.output_tokens, Some(300));
    assert_eq!(report.session.as_deref(), Some("session-1"));
}

/// A loop with a lost call: what the surface must say may have been billed.
async fn lost_loop() -> (sqlx_sqlite::SqlitePool, Script) {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    drive::drive(&pool, &fx, "m1").await;
    answer(&pool, &fx, CHECKS).await;
    drive::forget_process_of(&pool).await;
    let fresh = Script::default();
    drive::resume_pool(&pool, &fresh).await;
    (pool, fresh)
}

#[tokio::test]
async fn the_view_has_the_shape_the_surface_reads_and_counts_what_may_have_been_billed() {
    let (pool, _) = lost_loop().await;
    let view = reader::view(&pool, "m1").await.unwrap();
    let fixture: Value = serde_json::from_str(VIEW).unwrap();
    assert_eq!(shape(&view), shape(&fixture));
    // Exactly what the lost lines reserved: not what settled ones did.
    let reserved_of = |state: &str| -> f64 {
        view["lines"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|line| line["state"] == state)
            .map(|line| line["reservedUsd"].as_f64().unwrap())
            .sum()
    };
    assert!(reserved_of("settled") > 0.0);
    assert_eq!(
        view["maybeBilledUsd"].as_f64().unwrap(),
        reserved_of("lost")
    );
    assert!(view["maybeBilledUsd"].as_f64().unwrap() > 0.0);
    assert!(view["lines"]
        .as_array()
        .unwrap()
        .iter()
        .any(|line| line["state"] == "lost"));
    assert_eq!(view["seats"].as_array().unwrap().len(), seats().len());
    // The call in flight holds its reservation, and an empty sum is not
    // negative zero (a screen would write "-0.00").
    assert!(reserved_of("intended") > 0.0);
    assert_eq!(
        view["reserved"]["builder"].as_f64().unwrap(),
        reserved_of("intended")
    );
    assert!(view["spent"]["lead"].as_f64().unwrap().is_sign_positive());
}

#[tokio::test]
async fn a_loop_with_no_lost_call_says_nothing_was_maybe_billed() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let fx = Script::default();
    drive::drive(&pool, &fx, "m1").await;
    let view = reader::view(&pool, "m1").await.unwrap();
    assert_eq!(view["maybeBilledUsd"], 0.0);
}

#[tokio::test]
async fn a_preview_quotes_every_role_and_starts_nothing() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green", "green_green"]).await;
    let shown = reader::preview(&pool, &price_of, "m1", &seats())
        .await
        .unwrap();
    assert_eq!(shown["cards"], 2);
    assert!(shown["quote"]["totalUsd"].as_f64().unwrap() > 0.0);
    assert!(shown["quote"]["perRole"]["builder"].as_f64().is_some());
    assert_eq!(shown["quote"]["toMeasure"], true);
    assert!(matches!(
        ledger::load(&pool, "m1").await,
        Err(ledger::LoadError::Missing)
    ));
}

#[tokio::test]
async fn a_preview_refuses_a_model_nobody_prices() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    let none = |_: &str| None;
    assert!(reader::preview(&pool, &none, "m1", &seats()).await.is_err());
}

#[tokio::test]
async fn a_lane_is_bounded_and_a_missing_line_is_refused() {
    let (pool, fx) = lost_loop().await;
    let id = fx.last().line_id;
    let long = "x".repeat(LANE_MAX_BYTES * 2);
    let written = query("UPDATE code_team_lines SET reply = ? WHERE id = ?")
        .bind(&long)
        .bind(&id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(written.rows_affected(), 1);
    let lane = reader::lane(&pool, &id).await.unwrap();
    assert!(lane["reply"].as_str().unwrap().len() <= LANE_MAX_BYTES);
    assert!(lane["reply"].as_str().unwrap().len() >= LANE_MAX_BYTES - 4);
    assert!(reader::lane(&pool, "nope").await.is_err());
}

#[tokio::test]
async fn a_preview_says_when_the_estimate_is_above_the_cards_budgets() {
    use crate::code::team::cards;
    let pool = pool().await;
    super::test_support::mandate(&pool, "m1").await;
    let tiny = super::test_support::new_card("tiny", "red_green", 0.05);
    cards::create(&pool, "m1", &[tiny], 100.0).await.unwrap();
    let shown = reader::preview(&pool, &price_of, "m1", &seats())
        .await
        .unwrap();
    assert_eq!(shown["overBudget"], true);
    assert_eq!(shown["budgetUsd"], 0.05);
    let ample = pool_with_ample().await;
    let shown = reader::preview(&ample, &price_of, "m2", &seats())
        .await
        .unwrap();
    assert_eq!(shown["overBudget"], false);
}

async fn pool_with_ample() -> sqlx_sqlite::SqlitePool {
    let pool = pool().await;
    mandate_with_cards(&pool, "m2", &["red_green"]).await;
    pool
}

/// A run of the chat the mandate belongs to, in the table the mirror reads.
async fn run_of_chat(pool: &sqlx_sqlite::SqlitePool, mandate: &str) -> &'static str {
    const RUN: &str = "run_0192f4a1b2c37d4e8f9a0b1c2d3e4f50";
    query("UPDATE council_mandates SET session_id = 's1' WHERE id = ?")
        .bind(mandate)
        .execute(pool)
        .await
        .unwrap();
    query(
        "INSERT INTO code_runs (id, folder, session_id, engine, mode, model, budget_usd, spent_usd, status, source, created_at, updated_at)
         VALUES (?, '/w/app', 's1', 'hermes', 'build', NULL, 3.0, 0.0, 'running', 'cli', '2026-11-30T10:00:00Z', '2026-11-30T10:00:00Z')",
    )
    .bind(RUN)
    .execute(pool)
    .await
    .unwrap();
    RUN
}

#[tokio::test]
async fn the_digest_names_the_queue_and_nothing_a_phone_may_not_read() {
    use crate::code::mirror::{team, team_writer};
    let (pool, _) = lost_loop().await;
    let text = team_writer::digest_of_mandate(&pool, "m1").await.unwrap();
    team::check(&text).unwrap();
    let digest: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(digest["status"], "running");
    assert_eq!(digest["maybe"].as_f64().unwrap(), 1.92);
    assert_eq!(digest["tasks"][0]["retry"], 1);
    // No model, no reply, no prompt, no folder.
    for seat in seats() {
        assert!(!text.contains(&seat.model), "{}", seat.model);
    }
    assert!(!text.contains("/t1") && !text.contains("word for word"));
}

#[tokio::test]
async fn a_loop_that_moves_is_written_on_the_mirror_of_its_run() {
    use sqlx::row::Row as _;
    let (pool, _) = lost_loop().await;
    let run = run_of_chat(&pool, "m1").await;
    crate::code::mirror::refresh_team(&pool, "m1")
        .await
        .unwrap();
    let held: Option<String> = query("SELECT team FROM code_run_mirrors WHERE run_id = ?")
        .bind(run)
        .fetch_one(&pool)
        .await
        .unwrap()
        .get("team");
    let held = held.expect("the mirror carries the team");
    crate::code::mirror::team::check(&held).unwrap();
    assert!(held.contains("\"maybe\":1.92"));
    // A run no team works carries none.
    query("UPDATE code_team_loops SET status = 'stopped' WHERE mandate_id = 'm1'")
        .execute(&pool)
        .await
        .unwrap();
    crate::code::mirror::refresh_team(&pool, "m1")
        .await
        .unwrap();
    let after: Option<String> = query("SELECT team FROM code_run_mirrors WHERE run_id = ?")
        .bind(run)
        .fetch_one(&pool)
        .await
        .unwrap()
        .get("team");
    assert!(after.unwrap().contains("\"status\":\"stopped\""));
}
