//! The rows: the start, the reservation made with the intent, the one turn
//! a card and the one writer a tree, the counted loss, and the rows that
//! cannot be read.

use sqlx::query::query;
use sqlx::row::Row as _;

use super::ledger::{self, Intent, LoadError, Refusal};
use super::test_support::{mandate_with_cards, pool, started};
use super::{Outcome, Phase, State, Status};

fn intent<'a>(
    mandate: &'a str,
    task: &'a str,
    role: &'a str,
    tree: &'a str,
    wanted: f64,
) -> Intent<'a> {
    Intent {
        mandate_id: mandate,
        task_id: task,
        phase: Phase::Code,
        attempt: 0,
        turn: 0,
        role,
        tree,
        paid: true,
        wanted_usd: wanted,
        floor_usd: 0.01,
        detail: serde_json::json!({}),
    }
}

async fn first_card(pool: &sqlx_sqlite::SqlitePool, mandate: &str) -> String {
    query("SELECT id FROM code_team_tasks WHERE mandate_id = ? ORDER BY position LIMIT 1")
        .bind(mandate)
        .fetch_one(pool)
        .await
        .unwrap()
        .get("id")
}

#[tokio::test]
async fn the_start_writes_the_two_phases_done_before_the_cards() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let snapshot = ledger::load(&pool, "m1").await.unwrap();
    let phases: Vec<Phase> = snapshot.lines.iter().map(|line| line.phase).collect();
    assert_eq!(phases, [Phase::Interview, Phase::Mandate]);
    assert!(snapshot
        .lines
        .iter()
        .all(|line| line.state == State::Settled && !line.paid));
    assert_eq!(snapshot.row.status, Status::Running);
    assert!(snapshot.row.caps["builder"] > 0.0);
}

#[tokio::test]
async fn no_cards_no_loop_and_one_loop_a_tree() {
    let pool = pool().await;
    super::test_support::mandate(&pool, "m0").await;
    let none = ledger::start(
        &pool,
        &ledger::Start {
            parallel: 0,
            mandate_id: "m0",
            composition: "power",
            seats: &super::test_support::seats(),
            tree: "/t0",
            caps: &Default::default(),
            brief: "",
        },
    )
    .await;
    assert_eq!(none.unwrap_err().code, "code_team_loop_no_cards");
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    mandate_with_cards(&pool, "m2", &["red_green"]).await;
    started(&pool, "m1", "/shared").await;
    let again = super::drive::start(
        &pool,
        &super::test_support::price_of,
        &super::drive::Launch {
            parallel: 0,
            mandate_id: "m2",
            composition: "power",
            seats: &super::test_support::seats(),
            tree: "/shared",
            brief: "",
            confirmed: true,
            surface_listening: true,
        },
    )
    .await;
    assert_eq!(again.unwrap_err().code, "code_team_loop_busy");
}

#[tokio::test]
async fn an_intent_reserves_and_a_second_turn_of_the_card_is_refused() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let card = first_card(&pool, "m1").await;
    let line = ledger::intend(&pool, &intent("m1", &card, "builder", "/t1", 2.0))
        .await
        .unwrap();
    assert!((line.reserved_usd - 2.0).abs() < 1e-9);
    let mut second = intent("m1", &card, "check_author", "/t1", 0.1);
    second.phase = Phase::Checks;
    assert_eq!(
        ledger::intend(&pool, &second).await.unwrap_err(),
        Refusal::Busy
    );
}

#[tokio::test]
async fn a_role_without_a_cap_reserves_nothing_and_a_cap_is_never_passed() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let card = first_card(&pool, "m1").await;
    // The lead has a cap in the roster, but 'objection' is not asked of a
    // role the loop was not given: ask for a role with none.
    query("UPDATE code_team_loops SET caps_json = '{}' WHERE mandate_id = 'm1'")
        .execute(&pool)
        .await
        .unwrap();
    let none = ledger::intend(&pool, &intent("m1", &card, "builder", "/t1", 1.0)).await;
    assert_eq!(
        none.unwrap_err(),
        Refusal::NoBudget {
            role: "builder".into()
        }
    );
    query("UPDATE code_team_loops SET caps_json = '{\"builder\": 1.0}' WHERE mandate_id = 'm1'")
        .execute(&pool)
        .await
        .unwrap();
    let held = ledger::intend(&pool, &intent("m1", &card, "builder", "/t1", 3.0))
        .await
        .unwrap();
    assert!(
        (held.reserved_usd - 1.0).abs() < 1e-9,
        "held only what the cap has"
    );
    assert!(ledger::lose(&pool, &held.id).await.unwrap());
    // The lost reservation counts as spent: the cap is used up.
    let more = ledger::intend(&pool, &intent("m1", &card, "builder", "/t1", 0.5)).await;
    assert_eq!(
        more.unwrap_err(),
        Refusal::NoBudget {
            role: "builder".into()
        }
    );
}

#[tokio::test]
async fn a_lost_line_counts_its_reservation_on_its_card() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let card = first_card(&pool, "m1").await;
    let line = ledger::intend(&pool, &intent("m1", &card, "builder", "/t1", 2.0))
        .await
        .unwrap();
    assert!(ledger::lose(&pool, &line.id).await.unwrap());
    let spent: f64 = query("SELECT spent_usd FROM code_team_tasks WHERE id = ?")
        .bind(&card)
        .fetch_one(&pool)
        .await
        .unwrap()
        .get("spent_usd");
    assert!((spent - 2.0).abs() < 1e-9);
    // The loop's own count agrees: a lost line counts its whole reservation,
    // for its role too.
    let snapshot = ledger::load(&pool, "m1").await.unwrap();
    let lost = snapshot.lines.iter().find(|l| l.id == line.id).unwrap();
    assert!((lost.counted_usd() - 2.0).abs() < 1e-9);
    assert!((snapshot.counted_by_role("builder") - 2.0).abs() < 1e-9);
    // Lost is final: the line can neither be answered nor settled again.
    assert!(
        !ledger::answer(&pool, &line.id, "x", 0.1, &serde_json::json!({}))
            .await
            .unwrap()
    );
    assert!(
        !ledger::settle(&pool, &line.id, Outcome::Handoff, &serde_json::json!({}))
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn an_answer_counts_what_was_spent_and_gives_the_reservation_back() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let card = first_card(&pool, "m1").await;
    let line = ledger::intend(&pool, &intent("m1", &card, "builder", "/t1", 2.0))
        .await
        .unwrap();
    assert!(
        ledger::answer(&pool, &line.id, "reply", 0.7, &serde_json::json!({}))
            .await
            .unwrap()
    );
    let snapshot = ledger::load(&pool, "m1").await.unwrap();
    assert!((snapshot.counted_by_role("builder") - 0.7).abs() < 1e-9);
    assert!((snapshot.cards[0].spent_usd - 0.7).abs() < 1e-9);
    // Answered once only.
    assert!(
        !ledger::answer(&pool, &line.id, "again", 5.0, &serde_json::json!({}))
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn a_settled_line_cannot_be_rewritten_nor_removed() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let changed = query("UPDATE code_team_lines SET outcome = 'done' WHERE phase = 'interview'")
        .execute(&pool)
        .await;
    assert!(changed.is_err());
    let removed = query("DELETE FROM code_team_lines").execute(&pool).await;
    assert!(removed.is_err());
    let replaced = query("INSERT OR REPLACE INTO code_team_lines SELECT * FROM code_team_lines WHERE phase = 'mandate'")
        .execute(&pool)
        .await;
    assert!(replaced.is_err());
    let third = query("UPDATE code_team_loops SET format = 1")
        .execute(&pool)
        .await;
    assert!(third.is_ok());
}

#[tokio::test]
async fn one_builder_a_tree_even_across_mandates() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    mandate_with_cards(&pool, "m2", &["red_green"]).await;
    started(&pool, "m1", "/shared").await;
    started(&pool, "m2", "/other").await;
    let card1 = first_card(&pool, "m1").await;
    let card2 = first_card(&pool, "m2").await;
    ledger::intend(&pool, &intent("m1", &card1, "builder", "/shared", 1.0))
        .await
        .unwrap();
    // A second builder in the same folder is refused, whatever its mandate.
    let second = ledger::intend(&pool, &intent("m2", &card2, "builder", "/shared", 1.0)).await;
    assert_eq!(second.unwrap_err(), Refusal::Busy);
}

#[tokio::test]
async fn a_loop_given_up_with_its_builder_at_work_frees_its_folder() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    mandate_with_cards(&pool, "m2", &["red_green"]).await;
    started(&pool, "m1", "/shared").await;
    let card1 = first_card(&pool, "m1").await;
    ledger::intend(&pool, &intent("m1", &card1, "builder", "/shared", 1.0))
        .await
        .unwrap();
    ledger::set_status(&pool, "m1", Status::Stopped, "")
        .await
        .unwrap();
    started(&pool, "m2", "/shared").await;
    let card2 = first_card(&pool, "m2").await;
    assert!(
        ledger::intend(&pool, &intent("m2", &card2, "builder", "/shared", 1.0))
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn a_loop_of_a_later_version_or_an_unknown_word_is_not_read() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    query("UPDATE code_team_loops SET format = 2")
        .execute(&pool)
        .await
        .unwrap();
    assert!(matches!(
        ledger::load(&pool, "m1").await,
        Err(LoadError::Illegible(_))
    ));
    query("UPDATE code_team_loops SET format = 1")
        .execute(&pool)
        .await
        .unwrap();
    // A line with an outcome this build does not know: written by a later one.
    let card = first_card(&pool, "m1").await;
    query("INSERT INTO code_team_lines (id, mandate_id, n, task_id, phase, attempt, turn, role, tree, state, outcome, paid, created_at, updated_at) VALUES ('x', 'm1', 3, ?, 'checks', 0, 0, 'app', '/t1', 'settled', 'from_the_future', 0, 'a', 'a')")
        .bind(card)
        .execute(&pool)
        .await
        .unwrap();
    assert!(matches!(
        ledger::load(&pool, "m1").await,
        Err(LoadError::Illegible(_))
    ));
}

#[tokio::test]
async fn a_third_reprise_cannot_be_written_at_all() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let card = first_card(&pool, "m1").await;
    let mut third = intent("m1", &card, "builder", "/t1", 1.0);
    third.attempt = 3;
    assert!(matches!(
        ledger::intend(&pool, &third).await,
        Err(Refusal::Db(_))
    ));
}

#[tokio::test]
async fn a_card_budget_holds_a_call_below_the_roles_cap() {
    let pool = pool().await;
    mandate_with_cards(&pool, "m1", &["red_green"]).await;
    started(&pool, "m1", "/t1").await;
    let card = first_card(&pool, "m1").await;
    query("UPDATE code_team_loops SET caps_json = '{\"builder\": 10.0}'")
        .execute(&pool)
        .await
        .unwrap();
    query("UPDATE code_team_tasks SET budget_usd = 1.0")
        .execute(&pool)
        .await
        .unwrap();
    let held = ledger::intend(&pool, &intent("m1", &card, "builder", "/t1", 3.0))
        .await
        .unwrap();
    assert!(
        (held.reserved_usd - 1.0).abs() < 1e-9,
        "the card has 1.0, not the cap's 10"
    );
    // What the open reservation holds is not available to a second call.
    ledger::answer(&pool, &held.id, "r", 0.0, &serde_json::json!({}))
        .await
        .unwrap();
    ledger::settle(&pool, &held.id, Outcome::Handoff, &serde_json::json!({}))
        .await
        .unwrap();
    query("UPDATE code_team_tasks SET spent_usd = 1.0")
        .execute(&pool)
        .await
        .unwrap();
    let none = ledger::intend(&pool, &intent("m1", &card, "builder", "/t1", 0.5)).await;
    assert_eq!(
        none.unwrap_err(),
        Refusal::NoBudget {
            role: "builder".into()
        }
    );
}
