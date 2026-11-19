//! Task cards (lot C7.2, migration 087): the request word for word, the log
//! appended to only, the budget per card, the proposal refused whole.

use sqlx::query::query;
use sqlx::row::Row as _;

use super::*;

async fn pool() -> SqlitePool {
    let pool = sqlx_sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    crate::db::migrations::run_migrations(&pool).await.unwrap();
    pool
}

/// A request no summary keeps: spaces at both ends, blank lines, tabs,
/// a combining accent, a right-to-left word, a long tail.
fn request() -> String {
    let mut text = String::from("  Ajoute un passe-plat /v1/messages\n\n\tpour que l'agent tourne, cafe\u{301} \u{5e9}\u{5dc}\u{5d5}\u{5dd} !  \n");
    for n in 0..400 {
        text.push_str(&format!(
            "Line {n}: keep every word of this, exactly as typed.\n"
        ));
    }
    text.push_str("   ");
    text
}

async fn mandate(pool: &SqlitePool, id: &str, status: &str, issued: bool) {
    let questions = serde_json::json!([
        {"id": "q1", "question": "Which route first?", "raisedBy": 2, "answer": "  /v1/messages, then nothing else.  "},
        {"id": "q2", "question": "Keep the old proxy?", "raisedBy": 3, "answer": null}
    ]);
    query(
        "INSERT INTO council_mandates (id, council_id, request, status, mandate_json, questions_json, created_at, updated_at)
         VALUES (?, 'mandate', ?, ?, ?, ?, '2026-11-18T00:00:00Z', '2026-11-18T00:00:00Z')",
    )
    .bind(id)
    .bind(request())
    .bind(status)
    .bind(issued.then_some(r#"{"objective":"x"}"#))
    .bind(questions.to_string())
    .execute(pool)
    .await
    .unwrap();
}

fn proposal() -> String {
    r#"Here is the plan.

```subrosa-cards
{"cards": [
  {"title": "Route /v1/messages", "objective": "Relay the route with the same counting.", "interface": "POST /v1/messages", "checkKind": "red_green", "scope": ["src/passthrough.rs"], "budgetUsd": 0.6},
  {"title": "Proxy clean-up", "objective": "Remove the dead branch.", "checkKind": "green_green", "budgetUsd": 0.3}
]}
```
"#
    .to_string()
}

#[tokio::test]
async fn a_card_holds_the_request_word_for_word() {
    let pool = pool().await;
    mandate(&pool, "m1", "ready", true).await;
    let cards = create(&pool, "m1", &parse_proposal(&proposal()).unwrap(), 100.0)
        .await
        .unwrap();
    assert_eq!(cards.len(), 2);
    for card in &cards {
        // Byte for byte, its ends and its blank lines kept, nothing cut.
        assert_eq!(card.request.as_bytes(), request().as_bytes());
        assert_eq!(card.request_sha256, sha256_hex(&request()));
        assert_eq!(card.request_sha256.len(), 64);
    }
    assert_eq!(cards[0].position, 0);
    assert_eq!(cards[0].check_kind, "red_green");
    assert_eq!(cards[0].scope, vec!["src/passthrough.rs"]);
    assert_eq!(cards[1].interface, "");
    assert!((cards[0].budget_usd - 0.6).abs() < 1e-9);
    // The sitting's questions open each card's log, the answer verbatim.
    let log = &cards[0].log;
    assert_eq!(log.len(), 3);
    assert_eq!(
        (log[0].seq, log[0].kind.as_str(), log[0].author.as_str()),
        (1, "question", "council")
    );
    assert_eq!(log[1].text, "  /v1/messages, then nothing else.  ");
    assert_eq!(
        (log[1].author.as_str(), log[1].answers),
        ("person", Some(1))
    );
    assert_eq!(log[2].text, "Keep the old proxy?");
}

#[tokio::test]
async fn a_proposal_cannot_carry_a_request_or_anything_unknown() {
    for bad in [
        r#"{"cards": [{"title": "t", "objective": "o", "checkKind": "none", "budgetUsd": 1, "request": "a summary"}]}"#,
        r#"{"cards": [{"title": "t", "objective": "o", "checkKind": "none", "budgetUsd": 1}], "request": "a summary"}"#,
        r#"{"cards": [{"title": "t", "objective": "o", "checkKind": "maybe", "budgetUsd": 1}]}"#,
        r#"{"cards": []}"#,
        r#"{"cards": [{"title": " ", "objective": "o", "checkKind": "none", "budgetUsd": 1}]}"#,
        r#"{"cards": [{"title": "t", "objective": "o", "checkKind": "none", "budgetUsd": 0}]}"#,
        r#"{"cards": [{"title": "t", "objective": "o", "checkKind": "none", "budgetUsd": 21}]}"#,
        r#"{"cards": [{"title": "t", "objective": "o", "checkKind": "none", "budgetUsd": 1, "scope": ["/etc/passwd"]}]}"#,
        r#"{"cards": [{"title": "t", "objective": "o", "checkKind": "none", "budgetUsd": 1, "scope": ["../x"]}]}"#,
        "no block here",
        "```subrosa-cards\n{\"cards\": []}\n",
    ] {
        assert!(parse_proposal(bad).is_err(), "{bad}");
    }
    let long = format!(
        r#"{{"cards": [{{"title": "{}", "objective": "o", "checkKind": "none", "budgetUsd": 1}}]}}"#,
        "t".repeat(MAX_TITLE_CHARS + 1)
    );
    assert!(parse_proposal(&long).is_err(), "refused, never cut");
    let two = format!("{}\n{}", proposal(), proposal());
    assert!(parse_proposal(&two).is_err());
}

#[tokio::test]
async fn cards_come_from_an_issued_mandate_once() {
    let pool = pool().await;
    let cards = parse_proposal(&proposal()).unwrap();
    assert_eq!(
        create(&pool, "none", &cards, 100.0).await.unwrap_err().code,
        "code_team_mandate_unknown"
    );
    mandate(&pool, "deliberating", "deliberating", false).await;
    assert_eq!(
        create(&pool, "deliberating", &cards, 100.0)
            .await
            .unwrap_err()
            .code,
        "code_team_mandate_not_issued"
    );
    mandate(&pool, "settled", "settled", true).await;
    assert!(create(&pool, "settled", &cards, 100.0).await.is_err());
    mandate(&pool, "m2", "executing", true).await;
    create(&pool, "m2", &cards, 100.0).await.unwrap();
    assert_eq!(
        create(&pool, "m2", &cards, 100.0).await.unwrap_err().code,
        "code_team_cards_exist"
    );
}

#[tokio::test]
async fn the_log_is_appended_to_only() {
    let pool = pool().await;
    mandate(&pool, "m3", "ready", true).await;
    let cards = create(&pool, "m3", &parse_proposal(&proposal()).unwrap(), 100.0)
        .await
        .unwrap();
    let task = cards[0].id.clone();
    let asked = append(
        &pool,
        &task,
        LogKind::Question,
        Author::Builder,
        "Which error text?",
        None,
    )
    .await
    .unwrap();
    assert_eq!(asked.seq, 4);
    let answered = append(
        &pool,
        &task,
        LogKind::Answer,
        Author::Lead,
        "The sidecar's.",
        Some(4),
    )
    .await
    .unwrap();
    assert_eq!(answered.seq, 5);
    // A question answered twice, an answer to an answer or to nothing.
    assert!(append(
        &pool,
        &task,
        LogKind::Answer,
        Author::Person,
        "Again",
        Some(4)
    )
    .await
    .is_err());
    assert!(
        append(&pool, &task, LogKind::Answer, Author::Person, "x", Some(5))
            .await
            .is_err()
    );
    assert!(
        append(&pool, &task, LogKind::Answer, Author::Person, "x", None)
            .await
            .is_err()
    );
    assert!(append(
        &pool,
        &task,
        LogKind::Question,
        Author::Person,
        "x",
        Some(1)
    )
    .await
    .is_err());
    assert!(
        append(&pool, &task, LogKind::Question, Author::Person, " ", None)
            .await
            .is_err()
    );
    assert!(append(
        &pool,
        "task_none",
        LogKind::Question,
        Author::Person,
        "x",
        None
    )
    .await
    .is_err());
    // The question the sitting left open is answered once.
    append(
        &pool,
        &task,
        LogKind::Answer,
        Author::Person,
        "No.",
        Some(3),
    )
    .await
    .unwrap();
    let before = list(&pool, "m3").await.unwrap()[0].log.clone();
    assert_eq!(
        before.iter().map(|entry| entry.seq).collect::<Vec<_>>(),
        vec![1, 2, 3, 4, 5, 6]
    );
    // Nothing else may rewrite or remove a row while its card stands.
    for statement in [
        "UPDATE code_team_task_log SET text = 'rewritten'",
        "UPDATE code_team_task_log SET seq = seq + 10",
        "DELETE FROM code_team_task_log",
        "INSERT OR REPLACE INTO code_team_task_log (task_id, seq, kind, author, text, created_at) SELECT task_id, 1, 'question', 'lead', 'replaced', created_at FROM code_team_task_log LIMIT 1",
        "INSERT INTO code_team_task_log (task_id, seq, kind, author, text, created_at) SELECT task_id, 9, 'question', 'lead', 'skipped ahead', created_at FROM code_team_task_log LIMIT 1",
        "INSERT OR REPLACE INTO code_team_tasks SELECT id, mandate_id, position, 'a summary', request_sha256, title, objective, interface, check_kind, scope_json, budget_usd, spent_usd, status, created_at, updated_at FROM code_team_tasks LIMIT 1",
        "UPDATE code_team_tasks SET request = 'a summary'",
        "UPDATE code_team_tasks SET request_sha256 = 'x'",
        "UPDATE code_team_tasks SET mandate_id = 'm1'",
        "DELETE FROM code_team_tasks",
    ] {
        assert!(query(statement).execute(&pool).await.is_err(), "{statement}");
    }
    assert_eq!(list(&pool, "m3").await.unwrap()[0].log, before);
    // The cancel is the mandate's deletion, and the cards and logs go with it.
    query("DELETE FROM council_mandates WHERE id = 'm3'")
        .execute(&pool)
        .await
        .unwrap();
    let left: i64 = query("SELECT COUNT(*) AS n FROM code_team_task_log")
        .fetch_one(&pool)
        .await
        .unwrap()
        .get("n");
    assert_eq!(left, 0);
}

#[tokio::test]
async fn each_card_counts_its_spend_against_its_budget() {
    let pool = pool().await;
    mandate(&pool, "m4", "ready", true).await;
    let cards = create(&pool, "m4", &parse_proposal(&proposal()).unwrap(), 100.0)
        .await
        .unwrap();
    let (spent, budget) = add_spend(&pool, &cards[1].id, 0.1).await.unwrap();
    assert!((spent - 0.1).abs() < 1e-9 && (budget - 0.3).abs() < 1e-9);
    let (spent, _) = add_spend(&pool, &cards[1].id, 0.25).await.unwrap();
    assert!((spent - 0.35).abs() < 1e-9);
    // The other card is untouched.
    assert!(list(&pool, "m4").await.unwrap()[0].spent_usd.abs() < 1e-9);
    assert!(add_spend(&pool, &cards[1].id, -1.0).await.is_err());
    assert!(add_spend(&pool, &cards[1].id, f64::NAN).await.is_err());
    assert!(add_spend(&pool, "task_none", 1.0).await.is_err());
}

fn card(budget: f64) -> NewCard {
    NewCard {
        title: "t".into(),
        objective: "o".into(),
        interface: String::new(),
        check_kind: CheckKind::None,
        scope: vec![],
        budget_usd: budget,
    }
}

#[tokio::test]
async fn the_cards_together_stay_within_what_the_run_has_left() {
    let pool = pool().await;
    mandate(&pool, "m5", "ready", true).await;
    // The audit's essai: twenty cards of $20, $400 against a run of $3.
    let twenty: Vec<NewCard> = (0..20).map(|_| card(20.0)).collect();
    let error = create(&pool, "m5", &twenty, 3.0).await.unwrap_err();
    assert_eq!(error.code, "code_team_budget_exceeded");
    assert!(
        list(&pool, "m5").await.unwrap().is_empty(),
        "nothing made, nothing cut"
    );
    // Past it by a cent, refused; at it exactly, made.
    assert!(create(&pool, "m5", &[card(1.5), card(1.51)], 3.0)
        .await
        .is_err());
    assert!(create(&pool, "m5", &[card(1.0)], 0.0).await.is_err());
    assert!(create(&pool, "m5", &[card(1.0)], f64::NAN).await.is_err());
    assert_eq!(
        create(&pool, "m5", &[card(1.5), card(1.5)], 3.0)
            .await
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn what_the_run_has_left_comes_from_its_row() {
    let pool = pool().await;
    mandate(&pool, "m6", "ready", true).await;
    // A mandate no run executes has no budget to split.
    assert_eq!(
        remaining_for_mandate(&pool, "m6").await.unwrap_err().code,
        "code_team_budget_unknown"
    );
    assert_eq!(
        remaining_for_mandate(&pool, "none").await.unwrap_err().code,
        "code_team_mandate_unknown"
    );
    query("UPDATE council_mandates SET session_id = 's6' WHERE id = 'm6'")
        .execute(&pool)
        .await
        .unwrap();
    let run = crate::code::runs::NewRun {
        id: "run_6",
        folder: "/tmp/p",
        session_id: Some("s6"),
        engine: "hermes",
        mode: "build",
        model: Some("kimi-k2-7-code"),
        budget_usd: None,
        source: crate::code::runs::Source::App,
    };
    crate::code::runs::create(&pool, &run).await.unwrap();
    assert!(
        remaining_for_mandate(&pool, "m6").await.is_err(),
        "a run without a budget"
    );
    crate::code::runs::set_budget(&pool, "run_6", 3.0)
        .await
        .unwrap();
    crate::code::runs::set_spent(&pool, "run_6", 1.25)
        .await
        .unwrap();
    let remaining = remaining_for_mandate(&pool, "m6").await.unwrap();
    assert!((remaining - 1.75).abs() < 1e-9, "{remaining}");
}

#[test]
fn the_cards_block_is_read_by_whole_lines() {
    // An interface that shows code, its fences inside a JSON string.
    let inner = "```subrosa-cards\n{\"cards\": [{\"title\": \"t\", \"objective\": \"o\", \"interface\": \"```rust\\nfn f()\\n```\", \"checkKind\": \"none\", \"budgetUsd\": 1}]}\n```\n";
    let cards = parse_proposal(inner).unwrap();
    assert_eq!(cards[0].interface, "```rust\nfn f()\n```");
    // A fence of four, or one with words after it, is not Sub Rosa's.
    let four = "````subrosa-cards\n{\"cards\": [{\"title\": \"t\", \"objective\": \"o\", \"checkKind\": \"none\", \"budgetUsd\": 1}]}\n````\n";
    assert!(parse_proposal(four).is_err());
    let tagged = "```subrosa-cards json\n{\"cards\": []}\n```\n";
    assert!(parse_proposal(tagged).is_err());
    // Too long to read, refused before any parsing.
    let mut big = String::from("```subrosa-cards\n{\"cards\": [");
    big.push_str(&" ".repeat(MAX_PROPOSAL_BYTES));
    big.push_str("]}\n```\n");
    let started = std::time::Instant::now();
    let error = parse_proposal(&big).unwrap_err();
    assert!(error.message.contains("too long"), "{}", error.message);
    assert!(started.elapsed() < std::time::Duration::from_millis(100));
}

#[test]
fn the_bounds_said_are_the_bounds_held() {
    // The refusals are fixed sentences (translated): their numbers are the
    // module's constants.
    let long = |n: usize| "x".repeat(n);
    let mut title = card(1.0);
    title.title = long(MAX_TITLE_CHARS + 1);
    assert!(check_cards(&[title])
        .unwrap_err()
        .message
        .contains(&MAX_TITLE_CHARS.to_string()));
    let mut objective = card(1.0);
    objective.objective = long(MAX_OBJECTIVE_CHARS + 1);
    assert!(check_cards(&[objective])
        .unwrap_err()
        .message
        .contains(&MAX_OBJECTIVE_CHARS.to_string()));
    let mut interface = card(1.0);
    interface.interface = long(MAX_INTERFACE_CHARS + 1);
    assert!(check_cards(&[interface])
        .unwrap_err()
        .message
        .contains(&MAX_INTERFACE_CHARS.to_string()));
    let mut scope = card(1.0);
    scope.scope = (0..=MAX_SCOPE).map(|n| format!("f{n}")).collect();
    assert!(check_cards(&[scope])
        .unwrap_err()
        .message
        .contains(&MAX_SCOPE.to_string()));
    let many: Vec<NewCard> = (0..=MAX_CARDS).map(|_| card(1.0)).collect();
    assert!(check_cards(&many)
        .unwrap_err()
        .message
        .contains(&MAX_CARDS.to_string()));
    assert!(check_cards(&[card(MAX_CARD_BUDGET_USD + 0.01)])
        .unwrap_err()
        .message
        .contains(&format!("${MAX_CARD_BUDGET_USD}")));
}

#[tokio::test]
async fn a_mandate_with_cards_is_never_replaced_and_a_status_is_one_of_a_list() {
    let pool = pool().await;
    mandate(&pool, "m7", "ready", true).await;
    create(&pool, "m7", &parse_proposal(&proposal()).unwrap(), 100.0)
        .await
        .unwrap();
    let replace = "INSERT OR REPLACE INTO council_mandates (id, council_id, request, status, created_at, updated_at) VALUES ('m7', 'mandate', 'another', 'ready', 't', 't')";
    assert!(query(replace).execute(&pool).await.is_err());
    assert_eq!(list(&pool, "m7").await.unwrap().len(), 2);
    assert!(query("UPDATE code_team_tasks SET status = 'whatever'")
        .execute(&pool)
        .await
        .is_err());
    query("UPDATE code_team_tasks SET status = 'building'")
        .execute(&pool)
        .await
        .unwrap();
}
