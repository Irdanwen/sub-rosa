//! Answering the pilot from the phone (lot C7.6, pass 2): the whole way, by
//! the real code. The phone signs the gesture with a key of its own, a pass
//! carries it, this desk judges it in `approvals::desk::settle` and, once it
//! holds, records the answer on the card and resumes the loop through
//! `drive::resume_after_answer`.
use super::*;
use crate::code::phone::{answer_call_id, parse_answer_call};
use crate::code::team::cards::{self, Author, LogKind};
use crate::code::team::orchestrator::test_support::{waiting_for_the_pilot, Script};
use crate::code::team::orchestrator::{drive, drive::Decision, ledger, Status};

/// A bench whose desk has a loop that asked the person a question. The
/// phone's mirror of the run carries the digest the desk wrote.
struct Asking {
    b: Bench,
    card: String,
    n: i64,
    q: i64,
}

async fn asking() -> Asking {
    asking_after(false).await
}

/// `earlier`: the card already holds a question the person answered, so the
/// open one is its third entry and its number is not 1.
async fn asking_after(earlier: bool) -> Asking {
    let b = bench().await;
    let fx = Script::default();
    let card = waiting_for_the_pilot(&b.desk, &fx, "m1", "/t1").await;
    if earlier {
        cards::append(
            &b.desk,
            &card,
            LogKind::Question,
            Author::Lead,
            "First?",
            None,
        )
        .await
        .unwrap();
        cards::append(
            &b.desk,
            &card,
            LogKind::Answer,
            Author::Person,
            "Yes",
            Some(1),
        )
        .await
        .unwrap();
    }
    query("UPDATE council_mandates SET session_id='sess-1' WHERE id='m1'")
        .execute(&b.desk)
        .await
        .unwrap();
    query("UPDATE code_runs SET session_id='sess-1' WHERE id=?1")
        .bind(&b.run)
        .execute(&b.desk)
        .await
        .unwrap();
    let drove = drive::decide(
        &b.desk,
        &fx,
        "m1",
        Decision::Ask {
            task_id: card.clone(),
            question: "Which route do you want?".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(drove, drive::Drove::Waiting(format!("answer:{card}")));
    crate::code::mirror::refresh_team(&b.desk, "m1")
        .await
        .unwrap();
    // The pass brings the digest to the phone.
    let team: String = query("SELECT team FROM code_run_mirrors WHERE run_id=?1")
        .bind(&b.run)
        .fetch_one(&b.desk)
        .await
        .unwrap()
        .get("team");
    query("UPDATE code_run_mirrors SET team=?1 WHERE run_id=?2")
        .bind(&team)
        .bind(&b.run)
        .execute(&b.phone)
        .await
        .unwrap();
    let digest: Value = serde_json::from_str(&team).unwrap();
    let (n, q) = (
        digest["ask"]["n"].as_i64().unwrap(),
        digest["ask"]["q"].as_i64().unwrap(),
    );
    Asking { b, card, n, q }
}

/// The phone answers; the pass brings the row and its decision.
async fn answer_on_phone(a: &Asking, text: &str, at: chrono::DateTime<chrono::Utc>) -> String {
    let turn = crate::code::phone::send_answer(
        &a.b.phone,
        &a.b.run,
        a.n,
        a.q,
        text,
        a.b.keys.clone(),
        at,
        || {},
    )
    .await
    .unwrap();
    copy(&a.b.phone, &a.b.desk, "code_approval_requests", &turn).await;
    let decision = decision_of(&a.b.phone, &turn).await;
    copy(&a.b.phone, &a.b.desk, "code_approval_decisions", &decision).await;
    turn
}

async fn log_of(pool: &SqlitePool, card: &str) -> Vec<(String, String, Option<i64>)> {
    query("SELECT kind, author, answers FROM code_team_task_log WHERE task_id=?1 ORDER BY seq")
        .bind(card)
        .fetch_all(pool)
        .await
        .unwrap()
        .iter()
        .map(|r| (r.get("kind"), r.get("author"), r.get("answers")))
        .collect()
}

async fn outcome_of(pool: &SqlitePool, turn: &str) -> Option<String> {
    query("SELECT summary FROM code_approval_requests WHERE rule=?1 AND call_id=?2")
        .bind(OUTCOME_RULE)
        .bind(format!("outcome-{turn}"))
        .fetch_optional(pool)
        .await
        .unwrap()
        .map(|r| r.get("summary"))
}

async fn loop_waits_on(pool: &SqlitePool) -> (Status, String) {
    let row = ledger::load(pool, "m1").await.unwrap().row;
    (row.status, row.waiting)
}

fn is_prompt(log: &[(String, String, Option<i64>)]) -> bool {
    log == [("question".to_string(), "lead".to_string(), None)]
}

#[tokio::test]
async fn the_digest_names_the_question_and_the_phone_signs_exactly_it() {
    let a = asking().await;
    assert_eq!(a.q, 1);
    assert_eq!(a.n, 1);
    let turn = answer_on_phone(&a, "Use the messages route", now()).await;
    let request = row_of(&a.b.phone, "code_approval_requests", &turn).await;
    assert_eq!(request["tool"], ANSWER);
    assert_eq!(request["call_id"], answer_call_id(a.n, a.q));
    assert_eq!(
        request["args_sha256"],
        turn_hash(
            ANSWER,
            &a.b.run,
            &answer_call_id(a.n, a.q),
            "Use the messages route"
        )
    );
}

#[tokio::test]
async fn a_signed_answer_is_kept_and_the_team_goes_on_through_the_real_resume() {
    let a = asking().await;
    let turn = answer_on_phone(&a, "Use the messages route", now()).await;
    assert_eq!(approvals_desk::settle(&a.b.desk, now()).await.unwrap(), 1);
    // Kept on the card, written by the person, naming the question.
    assert_eq!(
        log_of(&a.b.desk, &a.card).await,
        vec![
            ("question".into(), "lead".into(), None),
            ("answer".into(), "person".into(), Some(a.q)),
        ]
    );
    // The words are the ones the phone signed, as the person said them.
    let said: String =
        query("SELECT text FROM code_team_task_log WHERE task_id=?1 AND kind='answer'")
            .bind(&a.card)
            .fetch_one(&a.b.desk)
            .await
            .unwrap()
            .get("text");
    assert_eq!(said, "Use the messages route");
    // The loop went on: the pilot is asked to decide again, as after an
    // answer from the desk.
    assert_eq!(
        loop_waits_on(&a.b.desk).await,
        (Status::Waiting, format!("decision:{}", a.card))
    );
    assert_eq!(
        outcome_of(&a.b.desk, &turn).await.as_deref(),
        Some("answered")
    );
    // The mirror no longer shows the question.
    let team: String = query("SELECT team FROM code_run_mirrors WHERE run_id=?1")
        .bind(&a.b.run)
        .fetch_one(&a.b.desk)
        .await
        .unwrap()
        .get("team");
    assert_eq!(
        serde_json::from_str::<Value>(&team).unwrap()["ask"],
        Value::Null
    );
}

#[tokio::test]
async fn a_second_pass_of_the_same_gesture_answers_nothing_more() {
    let a = asking().await;
    answer_on_phone(&a, "Use the messages route", now()).await;
    assert_eq!(approvals_desk::settle(&a.b.desk, now()).await.unwrap(), 1);
    // The same decision again, and the same row again: no new verdict.
    assert_eq!(approvals_desk::settle(&a.b.desk, now()).await.unwrap(), 0);
    assert_eq!(log_of(&a.b.desk, &a.card).await.len(), 2);
}

#[tokio::test]
async fn a_replayed_nonce_is_refused_and_leaves_the_first_outcome() {
    let a = asking().await;
    let turn = answer_on_phone(&a, "Use the messages route", now()).await;
    assert_eq!(approvals_desk::settle(&a.b.desk, now()).await.unwrap(), 1);
    // A second decision of the same request, carried by another pass.
    let again = approvals::decide(&a.b.phone, &turn, "once", a.b.keys.clone(), now(), || {}).await;
    if again.is_ok() {
        let decision = decision_of(&a.b.phone, &turn).await;
        copy(&a.b.phone, &a.b.desk, "code_approval_decisions", &decision).await;
        assert_eq!(approvals_desk::settle(&a.b.desk, now()).await.unwrap(), 0);
    }
    assert_eq!(log_of(&a.b.desk, &a.card).await.len(), 2);
    assert_eq!(
        outcome_of(&a.b.desk, &turn).await.as_deref(),
        Some("answered")
    );
}

#[tokio::test]
async fn an_expired_answer_is_refused_and_nothing_advances() {
    let a = asking().await;
    let signed_at = now() - chrono::Duration::minutes(40);
    let turn = answer_on_phone(&a, "Use the messages route", signed_at).await;
    assert_eq!(approvals_desk::settle(&a.b.desk, now()).await.unwrap(), 0);
    assert!(is_prompt(&log_of(&a.b.desk, &a.card).await));
    assert_eq!(
        loop_waits_on(&a.b.desk).await,
        (Status::Waiting, format!("answer:{}", a.card))
    );
    assert_eq!(
        outcome_of(&a.b.desk, &turn).await.as_deref(),
        Some("not_answered:refused")
    );
}

#[tokio::test]
async fn a_question_answered_at_the_desk_meanwhile_is_not_answered_again() {
    let a = asking().await;
    let turn = answer_on_phone(&a, "Use the messages route", now()).await;
    // The person answers on the computer before the pass.
    cards::append(
        &a.b.desk,
        &a.card,
        LogKind::Answer,
        Author::Person,
        "From the desk",
        Some(a.q),
    )
    .await
    .unwrap();
    assert_eq!(approvals_desk::settle(&a.b.desk, now()).await.unwrap(), 0);
    let log = log_of(&a.b.desk, &a.card).await;
    assert_eq!(log.len(), 2, "no second answer");
    assert_eq!(
        loop_waits_on(&a.b.desk).await,
        (Status::Waiting, format!("answer:{}", a.card)),
        "the phone's gesture does not resume the loop"
    );
    assert_eq!(
        outcome_of(&a.b.desk, &turn).await.as_deref(),
        Some("not_answered:closed")
    );
}

#[tokio::test]
async fn a_text_changed_on_the_way_is_refused() {
    let a = asking().await;
    let turn = answer_on_phone(&a, "Use the messages route", now()).await;
    query("UPDATE code_approval_requests SET summary='Delete everything' WHERE id=?1")
        .bind(&turn)
        .execute(&a.b.desk)
        .await
        .unwrap();
    assert_eq!(approvals_desk::settle(&a.b.desk, now()).await.unwrap(), 0);
    assert!(is_prompt(&log_of(&a.b.desk, &a.card).await));
    assert_eq!(loop_waits_on(&a.b.desk).await.0, Status::Waiting);
}

#[tokio::test]
async fn a_key_the_person_never_accepted_answers_nothing() {
    let a = asking().await;
    query("UPDATE code_approval_key_trust SET accepted_at=NULL")
        .execute(&a.b.desk)
        .await
        .unwrap();
    answer_on_phone(&a, "Use the messages route", now()).await;
    assert_eq!(approvals_desk::settle(&a.b.desk, now()).await.unwrap(), 0);
    assert!(is_prompt(&log_of(&a.b.desk, &a.card).await));
}

#[tokio::test]
async fn a_call_naming_another_question_or_card_is_refused_by_the_loop_itself() {
    let a = asking().await;
    let mut conn = a.b.desk.acquire().await.unwrap();
    let run = &a.b.run;
    let found = answer::target(&mut conn, run, a.n, a.q).await.unwrap();
    assert_eq!(found.unwrap().task_id, a.card);
    // Another question, another card, a run that is not this loop's.
    assert_eq!(
        answer::target(&mut conn, run, a.n, a.q + 1).await.unwrap(),
        Err(Refusal::CallMismatch)
    );
    assert_eq!(
        answer::target(&mut conn, run, a.n + 1, a.q).await.unwrap(),
        Err(Refusal::NotOpen)
    );
    assert_eq!(
        answer::target(&mut conn, "run_unknown", a.n, a.q)
            .await
            .unwrap(),
        Err(Refusal::NotOpen)
    );
}

#[tokio::test]
async fn the_phone_only_answers_the_question_its_digest_shows_open() {
    let a = asking().await;
    let sign = |card: i64, question: i64, text: &'static str| {
        let (pool, run, keys) = (a.b.phone.clone(), a.b.run.clone(), a.b.keys.clone());
        async move {
            crate::code::phone::send_answer(&pool, &run, card, question, text, keys, now(), || {})
                .await
        }
    };
    assert_eq!(
        sign(a.n, a.q + 1, "Use it").await.unwrap_err().code,
        "code_phone_question_closed"
    );
    assert_eq!(
        sign(a.n + 1, a.q, "Use it").await.unwrap_err().code,
        "code_phone_question_closed"
    );
    assert_eq!(
        sign(a.n, a.q, "Open /etc/passwd").await.unwrap_err().code,
        "code_phone_text_invalid"
    );
    assert_eq!(
        sign(a.n, a.q, "   ").await.unwrap_err().code,
        "code_phone_text_invalid"
    );
    // No digest, no question.
    query("UPDATE code_run_mirrors SET team=NULL WHERE run_id=?1")
        .bind(&a.b.run)
        .execute(&a.b.phone)
        .await
        .unwrap();
    assert_eq!(
        sign(a.n, a.q, "Use it").await.unwrap_err().code,
        "code_phone_question_closed"
    );
}

#[test]
fn the_call_id_of_an_answer_is_two_plain_numbers_and_nothing_else() {
    assert_eq!(answer_call_id(3, 7), "answer:3:7");
    assert_eq!(parse_answer_call("answer:3:7"), Some((3, 7)));
    for bad in [
        "answer:03:7",
        "answer:3:07",
        "answer:0:1",
        "answer:1:0",
        "answer:1001:1",
        "answer:1:10001",
        "answer:-1:1",
        "answer:1",
        "answer:1:1:1",
        "answer:a:1",
        "answer:1: 1",
        "phone-ab12",
        "",
    ] {
        assert_eq!(parse_answer_call(bad), None, "{bad}");
    }
}

#[test]
fn the_outcomes_of_an_answer_are_in_the_closed_list() {
    for word in [
        "answered",
        "not_answered:closed",
        "not_answered:refused",
        "not_answered:failed",
    ] {
        assert!(OUTCOMES.contains(&word), "{word}");
    }
    for refusal in [
        Refusal::NotOpen,
        Refusal::CallMismatch,
        Refusal::RunMismatch,
        Refusal::SignatureInvalid,
        Refusal::Expired,
    ] {
        assert!(OUTCOMES.contains(&answer::refused_word(refusal)));
    }
}

#[tokio::test]
async fn the_second_question_of_a_card_is_named_by_its_own_number_and_no_other() {
    let a = asking_after(true).await;
    assert_eq!(a.q, 3, "the digest names the open question, not the first");
    // The gesture for the first question, now answered, is refused whole.
    let mut conn = a.b.desk.acquire().await.unwrap();
    assert_eq!(
        answer::target(&mut conn, &a.b.run, a.n, 1).await.unwrap(),
        Err(Refusal::CallMismatch)
    );
    drop(conn);
    let turn = answer_on_phone(&a, "Use the messages route", now()).await;
    assert_eq!(approvals_desk::settle(&a.b.desk, now()).await.unwrap(), 1);
    let log = log_of(&a.b.desk, &a.card).await;
    assert_eq!(
        log.last().unwrap(),
        &("answer".to_string(), "person".to_string(), Some(3))
    );
    assert_eq!(
        outcome_of(&a.b.desk, &turn).await.as_deref(),
        Some("answered")
    );
}

#[tokio::test]
async fn a_signature_that_is_not_the_keys_answers_nothing() {
    let a = asking().await;
    let turn = answer_on_phone(&a, "Use the messages route", now()).await;
    let decision = decision_of(&a.b.desk, &turn).await;
    let genuine: String = query("SELECT signature FROM code_approval_decisions WHERE id=?1")
        .bind(&decision)
        .fetch_one(&a.b.desk)
        .await
        .unwrap()
        .get("signature");
    // The same length, other bytes: a signature of a message that was not this.
    let forged: String = genuine
        .chars()
        .enumerate()
        .map(|(i, c)| {
            if i == 20 {
                if c == 'A' {
                    'B'
                } else {
                    'A'
                }
            } else {
                c
            }
        })
        .collect();
    assert_ne!(genuine, forged);
    query("UPDATE code_approval_decisions SET signature=?2 WHERE id=?1")
        .bind(&decision)
        .bind(&forged)
        .execute(&a.b.desk)
        .await
        .unwrap();
    assert_eq!(approvals_desk::settle(&a.b.desk, now()).await.unwrap(), 0);
    assert!(is_prompt(&log_of(&a.b.desk, &a.card).await));
    assert_eq!(
        loop_waits_on(&a.b.desk).await,
        (Status::Waiting, format!("answer:{}", a.card))
    );
    assert_eq!(
        outcome_of(&a.b.desk, &turn).await.as_deref(),
        Some("not_answered:refused")
    );
}

#[tokio::test]
async fn an_answer_is_bounded_on_the_phone_and_again_at_the_desk() {
    let a = asking().await;
    // Twenty lines of 119 columns: every other rule holds, only the bound refuses.
    let line = "Use it, ".repeat(15).trim().to_string();
    let long = vec![line; approvals::MAX_SUMMARY_LINES].join("\n");
    assert!(long.chars().count() > approvals::MAX_SUMMARY_CHARS);
    let refused = crate::code::phone::send_answer(
        &a.b.phone,
        &a.b.run,
        a.n,
        a.q,
        &long,
        a.b.keys.clone(),
        now(),
        || {},
    )
    .await
    .unwrap_err();
    assert_eq!(refused.code, "code_phone_text_invalid");
    // The desk judges the text itself, whatever the phone sent.
    let turn = answer_on_phone(&a, "Use the messages route", now()).await;
    query("UPDATE code_approval_requests SET summary=?2 WHERE id=?1")
        .bind(&turn)
        .bind(&long)
        .execute(&a.b.desk)
        .await
        .unwrap();
    assert_eq!(approvals_desk::settle(&a.b.desk, now()).await.unwrap(), 0);
    assert!(is_prompt(&log_of(&a.b.desk, &a.card).await));
}

#[tokio::test]
async fn a_loop_that_no_longer_waits_for_that_answer_refuses_it() {
    let a = asking().await;
    for (status, waiting) in [
        (Status::Waiting, format!("decision:{}", a.card)),
        (Status::Waiting, "answer:another".to_string()),
        (Status::Running, String::new()),
        (Status::Stopped, String::new()),
    ] {
        ledger::set_status(&a.b.desk, "m1", status, &waiting)
            .await
            .unwrap();
        let mut conn = a.b.desk.acquire().await.unwrap();
        assert_eq!(
            answer::target(&mut conn, &a.b.run, a.n, a.q).await.unwrap(),
            Err(Refusal::NotOpen),
            "{status:?} {waiting}"
        );
    }
}

#[tokio::test]
async fn the_card_number_is_the_cards_position_and_no_other() {
    let a = asking().await;
    // A fixture only: the rows say a card's place never changes, so the
    // guard that says it is lifted to put this card second.
    query("DROP TRIGGER code_team_tasks_request_fixed")
        .execute(&a.b.desk)
        .await
        .unwrap();
    query("UPDATE code_team_tasks SET position=1 WHERE id=?1")
        .bind(&a.card)
        .execute(&a.b.desk)
        .await
        .unwrap();
    let mut conn = a.b.desk.acquire().await.unwrap();
    assert_eq!(
        answer::target(&mut conn, &a.b.run, 2, a.q)
            .await
            .unwrap()
            .unwrap()
            .task_id,
        a.card
    );
    for wrong in [1, 3] {
        assert_eq!(
            answer::target(&mut conn, &a.b.run, wrong, a.q)
                .await
                .unwrap(),
            Err(Refusal::NotOpen),
            "card {wrong}"
        );
    }
}

#[tokio::test]
async fn two_loops_of_one_run_waiting_for_the_same_number_are_never_guessed() {
    let a = asking().await;
    let fx = Script::default();
    let other = waiting_for_the_pilot(&a.b.desk, &fx, "m2", "/t2").await;
    query("UPDATE council_mandates SET session_id='sess-1' WHERE id='m2'")
        .execute(&a.b.desk)
        .await
        .unwrap();
    drive::decide(
        &a.b.desk,
        &fx,
        "m2",
        Decision::Ask {
            task_id: other,
            question: "And this one?".into(),
        },
    )
    .await
    .unwrap();
    let mut conn = a.b.desk.acquire().await.unwrap();
    assert_eq!(
        answer::target(&mut conn, &a.b.run, a.n, a.q).await.unwrap(),
        Err(Refusal::RunMismatch)
    );
}

#[tokio::test]
async fn the_phone_answers_only_another_devices_team_and_only_by_its_own_tool() {
    let a = asking().await;
    // The answer is listed with the phone's other turns.
    answer_on_phone(&a, "Use the messages route", now()).await;
    let turns = crate::code::phone::list_turns(&a.b.phone, &a.b.run)
        .await
        .unwrap();
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].kind, ANSWER);
    // The text path never sends an answer.
    let refused = crate::code::phone::send(
        &a.b.phone,
        &a.b.run,
        ANSWER,
        "Use it",
        a.b.keys.clone(),
        now(),
        || {},
    )
    .await
    .unwrap_err();
    assert_eq!(refused.code, "code_phone_kind_invalid");
    // A run this phone runs itself is not answered from here.
    query("UPDATE code_run_mirrors SET device_id='phone' WHERE run_id=?1")
        .bind(&a.b.run)
        .execute(&a.b.phone)
        .await
        .unwrap();
    let refused = crate::code::phone::send_answer(
        &a.b.phone,
        &a.b.run,
        a.n,
        a.q,
        "Use it",
        a.b.keys.clone(),
        now(),
        || {},
    )
    .await
    .unwrap_err();
    assert_eq!(refused.code, "code_phone_question_closed");
}

#[tokio::test]
async fn an_instruction_for_a_run_that_stopped_running_is_not_judged() {
    let b = bench().await;
    let turn = say(&b, SAY, "Run the tests").await;
    query("UPDATE code_run_mirrors SET status='completed' WHERE run_id=?1")
        .bind(&b.run)
        .execute(&b.desk)
        .await
        .unwrap();
    assert_eq!(approvals_desk::settle(&b.desk, now()).await.unwrap(), 0);
    let _ = turn;
}
