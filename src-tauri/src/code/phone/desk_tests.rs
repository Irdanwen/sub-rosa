//! A phone turn, from the phone's signature to the desk's hand-over (lot
//! C6.3): judged like a decision of C6.2, never given to the run unless it
//! holds; an instruction holds its run until its intent is confirmed; a stop
//! stops; silence is a refusal.
use std::sync::Arc;

use serde_json::{Map, Value};
use sqlx::query::query;
use sqlx::row::Row as _;
use sqlx_sqlite::SqlitePool;

use super::*;
use crate::code::approvals::device_key::software;
use crate::code::approvals::{self, desk as approvals_desk};
use crate::code::runs::{self, NewRun, Source};

const ACCOUNT: &str = "account-one";

fn now() -> chrono::DateTime<chrono::Utc> {
    chrono::Utc::now()
}

fn fresh_run() -> String {
    format!("run_{}", uuid::Uuid::new_v4().simple())
}

async fn memory() -> SqlitePool {
    let pool = sqlx_sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    crate::db::migrations::run_migrations(&pool).await.unwrap();
    pool
}

async fn mirror(pool: &SqlitePool, run: &str, device: &str, status: &str) {
    query(
        "INSERT OR REPLACE INTO code_run_mirrors(id,run_id,device_id,title,project,engine,mode,status,phase,created_at,updated_at)
         VALUES(?1,?2,?3,'Fix the parser','acme','hermes','build',?4,'idle',?5,?5)",
    )
    .bind(crate::code::mirror::object_id(run).unwrap())
    .bind(run)
    .bind(device)
    .bind(status)
    .bind(now().to_rfc3339())
    .execute(pool)
    .await
    .unwrap();
}

/// A desk (`mac`) that runs `run`, and a phone that follows it, whose key
/// the person accepted on the desk.
struct Bench {
    desk: SqlitePool,
    phone: SqlitePool,
    keys: Arc<software::Keys>,
    run: String,
}

async fn bench_with(accept: bool) -> Bench {
    let desk = memory().await;
    query("UPDATE account_sync_control SET account_id=?1, device_id='mac', enabled=1 WHERE id=1")
        .bind(ACCOUNT)
        .execute(&desk)
        .await
        .unwrap();
    let run = fresh_run();
    runs::create(
        &desk,
        &NewRun {
            id: &run,
            folder: "/Users/someone/acme",
            session_id: None,
            engine: "hermes",
            mode: "build",
            model: Some("kimi-k2-7-code"),
            budget_usd: None,
            source: Source::Cli,
        },
    )
    .await
    .unwrap();
    mirror(&desk, &run, "mac", "running").await;
    // The run's live session in this process: where its turns go.
    sessions_for_tests(&run, &["sess"]);
    let phone = memory().await;
    query("UPDATE account_sync_control SET account_id=?1, device_id='phone', enabled=1 WHERE id=1")
        .bind(ACCOUNT)
        .execute(&phone)
        .await
        .unwrap();
    mirror(&phone, &run, "mac", "running").await;
    let keys = Arc::new(software::Keys::default());
    let key = approvals::enroll(&phone, keys.clone(), "Phone", now())
        .await
        .unwrap();
    copy(&phone, &desk, "code_approval_keys", &key).await;
    if accept {
        let point: String = query("SELECT public_key FROM code_approval_keys WHERE id=?1")
            .bind(&key)
            .fetch_one(&desk)
            .await
            .unwrap()
            .get("public_key");
        approvals_desk::accept(&desk, &key, &approvals::fingerprint(&point).unwrap(), now())
            .await
            .unwrap();
    }
    Bench {
        desk,
        phone,
        keys,
        run,
    }
}

async fn bench() -> Bench {
    bench_with(true).await
}

fn columns(table: &str) -> &'static [&'static str] {
    match table {
        "code_approval_requests" => approvals::REQUEST_COLUMNS,
        "code_approval_decisions" => approvals::DECISION_COLUMNS,
        _ => approvals::KEY_COLUMNS,
    }
}

async fn row_of(from: &SqlitePool, table: &str, id: &str) -> Map<String, Value> {
    let sql = format!(
        "SELECT json_object({}) AS j FROM {table} WHERE id=?1",
        columns(table)
            .iter()
            .map(|c| format!("'{c}',{c}"))
            .collect::<Vec<_>>()
            .join(",")
    );
    let j: String = query(sqlx::sql_str::AssertSqlSafe(sql.as_str()))
        .bind(id)
        .fetch_one(from)
        .await
        .unwrap()
        .get("j");
    serde_json::from_str(&j).unwrap()
}

async fn insert(to: &SqlitePool, table: &str, map: &Map<String, Value>) {
    let cols: Vec<&String> = map.keys().collect();
    let sql = format!(
        "INSERT INTO {table}({}) VALUES({})",
        cols.iter()
            .map(|c| c.as_str())
            .collect::<Vec<_>>()
            .join(","),
        cols.iter().map(|_| "?").collect::<Vec<_>>().join(",")
    );
    let mut q = query(sqlx::sql_str::AssertSqlSafe(sql.as_str()));
    for c in &cols {
        q = match &map[*c] {
            Value::Null => q.bind(None::<String>),
            Value::String(s) => q.bind(s.clone()),
            other => q.bind(other.to_string()),
        };
    }
    q.execute(to).await.unwrap();
}

/// What a pass carries from one device to the other: the row as it was
/// sealed, through the receiver's closed list.
async fn copy(from: &SqlitePool, to: &SqlitePool, table: &str, id: &str) -> Map<String, Value> {
    let map = row_of(from, table, id).await;
    let me: Option<String> = query("SELECT device_id FROM account_sync_control WHERE id=1")
        .fetch_one(to)
        .await
        .unwrap()
        .get("device_id");
    match table {
        "code_approval_requests" => approvals::admit_request(id, &map, me.as_deref()).unwrap(),
        "code_approval_decisions" => approvals::admit_decision(id, &map, me.as_deref()).unwrap(),
        _ => approvals::admit_key(id, &map, me.as_deref()).unwrap(),
    }
    insert(to, table, &map).await;
    map
}

async fn decision_of(pool: &SqlitePool, request: &str) -> String {
    query("SELECT id FROM code_approval_decisions WHERE request_id=?1 ORDER BY rowid DESC LIMIT 1")
        .bind(request)
        .fetch_one(pool)
        .await
        .unwrap()
        .get("id")
}

/// The phone sends a turn; the pass brings its row and its decision.
async fn say(b: &Bench, tool: &str, text: &str) -> String {
    let turn = super::super::send(&b.phone, &b.run, tool, text, b.keys.clone(), now(), || {})
        .await
        .unwrap();
    copy(&b.phone, &b.desk, "code_approval_requests", &turn).await;
    let decision = decision_of(&b.phone, &turn).await;
    copy(&b.phone, &b.desk, "code_approval_decisions", &decision).await;
    turn
}

async fn verdict(pool: &SqlitePool, request: &str) -> Option<(String, String)> {
    query("SELECT verdict, reason FROM code_approval_verdicts WHERE request_id=?1 ORDER BY rowid DESC LIMIT 1")
        .bind(request)
        .fetch_optional(pool)
        .await
        .unwrap()
        .map(|row| (row.get("verdict"), row.get("reason")))
}

fn performed(run: &str) -> Vec<Action> {
    lock(&PERFORMED)
        .iter()
        .filter(|a| match a {
            Action::Say { run_id, .. }
            | Action::Stop { run_id, .. }
            | Action::Answer { run_id, .. } => run_id == run,
        })
        .cloned()
        .collect()
}

fn said(run: &str) -> Vec<String> {
    performed(run)
        .into_iter()
        .filter_map(|a| match a {
            Action::Say { text, .. } => Some(text),
            Action::Stop { .. } | Action::Answer { .. } => None,
        })
        .collect()
}

#[tokio::test]
async fn a_signed_instruction_is_judged_like_a_decision_and_handed_over() {
    let b = bench().await;
    let turn = say(&b, SAY, "Fix the failing test in src/parser.rs").await;
    // French reaches the desk through the receiver's closed list, judged alike.
    let french = say(
        &b,
        SAY,
        "Corrige le test qui échoue, sans toucher au panier",
    )
    .await;
    assert_eq!(approvals_desk::settle(&b.desk, now()).await.unwrap(), 2);
    assert_eq!(
        verdict(&b.desk, &turn).await,
        Some(("accepted".into(), "once".into()))
    );
    assert_eq!(
        verdict(&b.desk, &french).await,
        Some(("accepted".into(), "once".into()))
    );
    let texts = said(&b.run);
    assert_eq!(texts.len(), 2);
    assert!(texts[1].contains("Corrige le test qui échoue"));
    assert!(texts[0].starts_with(&marker(&turn)));
    assert!(texts[0].contains("Fix the failing test in src/parser.rs"));
    assert!(texts[0].contains("Intent:"));
    // The record is closed, by the phone, at once: nothing is left open for
    // a sweep to write over the phone's own row.
    let record = query("SELECT status, answered_by, rule_key FROM code_approvals WHERE id=?1")
        .bind(&turn)
        .fetch_one(&b.desk)
        .await
        .unwrap();
    assert_eq!(record.get::<String, _>("status"), "closed");
    assert_eq!(record.get::<String, _>("answered_by"), "phone");
    assert_eq!(record.get::<String, _>("rule_key"), super::super::TURN_RULE);
    // The run is held: nothing that changes anything until the intent.
    assert!(held(&b.run).is_some());
    assert!(hold_gate(&b.run, "write_file").is_some());
    assert!(hold_gate(&b.run, "terminal").is_some());
    assert!(hold_gate(&b.run, "patch").is_some());
    assert!(hold_gate(&b.run, "mcp__subrosa_code__structural_rewrite_apply").is_some());
    assert!(hold_gate(&b.run, "delegate_task").is_some());
    assert!(hold_gate(&b.run, "read_file").is_none());
    assert!(hold_gate(&b.run, "search_files").is_none());
    // The phone lists both as its own, never as requests to answer.
    assert_eq!(
        super::super::list_turns(&b.phone, &b.run)
            .await
            .unwrap()
            .len(),
        2
    );
    assert!(approvals::list_requests(&b.phone)
        .await
        .unwrap()
        .iter()
        .all(|r| r.id != turn));
}

#[tokio::test]
async fn an_unsigned_instruction_is_never_given_to_the_run() {
    let b = bench().await;
    // The phone's row arrives without its decision (the service held it
    // back, or a peer of the vault wrote it).
    let turn = super::super::send(
        &b.phone,
        &b.run,
        SAY,
        "Delete the build folder",
        b.keys.clone(),
        now(),
        || {},
    )
    .await
    .unwrap();
    copy(&b.phone, &b.desk, "code_approval_requests", &turn).await;
    assert_eq!(approvals_desk::settle(&b.desk, now()).await.unwrap(), 0);
    assert!(said(&b.run).is_empty());
    assert!(held(&b.run).is_none());
}

#[tokio::test]
async fn a_replayed_instruction_is_refused() {
    let b = bench().await;
    let turn = say(&b, SAY, "Run the tests").await;
    assert_eq!(approvals_desk::settle(&b.desk, now()).await.unwrap(), 1);
    // The same decision judged again: never, it has its verdict.
    assert_eq!(approvals_desk::settle(&b.desk, now()).await.unwrap(), 0);
    // The same decision under another id: its signature covers its id.
    let decision = decision_of(&b.desk, &turn).await;
    let mut copy_row = row_of(&b.desk, "code_approval_decisions", &decision).await;
    let replay = uuid::Uuid::new_v4().to_string();
    copy_row.insert("id".into(), Value::String(replay.clone()));
    insert(&b.desk, "code_approval_decisions", &copy_row).await;
    assert_eq!(approvals_desk::settle(&b.desk, now()).await.unwrap(), 0);
    let (word, reason): (String, String) =
        query("SELECT verdict, reason FROM code_approval_verdicts WHERE decision_id=?1")
            .bind(&replay)
            .fetch_one(&b.desk)
            .await
            .map(|row| (row.get("verdict"), row.get("reason")))
            .unwrap();
    assert_eq!((word.as_str(), reason.as_str()), ("refused", "not_open"));
    // A new turn row that reuses the served nonce, signed: refused too.
    let nonce: String = query("SELECT nonce FROM code_approval_requests WHERE id=?1")
        .bind(&turn)
        .fetch_one(&b.phone)
        .await
        .unwrap()
        .get("nonce");
    let second = super::super::send(
        &b.phone,
        &b.run,
        SAY,
        "Run the tests",
        b.keys.clone(),
        now(),
        || {},
    )
    .await
    .unwrap();
    // Rewritten on the phone before it signs again: the same nonce.
    query("DELETE FROM code_approval_decisions WHERE request_id=?1")
        .bind(&second)
        .execute(&b.phone)
        .await
        .unwrap();
    query("UPDATE code_approval_requests SET nonce=?2 WHERE id=?1")
        .bind(&second)
        .bind(&nonce)
        .execute(&b.phone)
        .await
        .unwrap();
    approvals::decide(&b.phone, &second, "once", b.keys.clone(), now(), || {})
        .await
        .unwrap();
    copy(&b.phone, &b.desk, "code_approval_requests", &second).await;
    let d = decision_of(&b.phone, &second).await;
    copy(&b.phone, &b.desk, "code_approval_decisions", &d).await;
    assert_eq!(approvals_desk::settle(&b.desk, now()).await.unwrap(), 0);
    assert_eq!(
        verdict(&b.desk, &second).await,
        Some(("refused".into(), "nonce_used".into()))
    );
    assert_eq!(said(&b.run).len(), 1);
}

#[tokio::test]
async fn an_altered_instruction_is_refused_whatever_was_altered() {
    // The text the service changed on the way.
    let b = bench().await;
    let turn = say(&b, SAY, "Rename the helper").await;
    query("UPDATE code_approval_requests SET summary='Delete the repository' WHERE id=?1")
        .bind(&turn)
        .execute(&b.desk)
        .await
        .unwrap();
    assert_eq!(approvals_desk::settle(&b.desk, now()).await.unwrap(), 0);
    assert_eq!(
        verdict(&b.desk, &turn).await,
        Some(("refused".into(), "args_mismatch".into()))
    );
    // The tool: a stop made an instruction, or the reverse.
    let turn = say(&b, STOP, "").await;
    query("UPDATE code_approval_requests SET tool=?2, summary='Push to main' WHERE id=?1")
        .bind(&turn)
        .bind(SAY)
        .execute(&b.desk)
        .await
        .unwrap();
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    assert_eq!(
        verdict(&b.desk, &turn).await,
        Some(("refused".into(), "args_mismatch".into()))
    );
    // The run: another run of this desk.
    let other = fresh_run();
    runs::create(
        &b.desk,
        &NewRun {
            id: &other,
            folder: "/Users/someone/other",
            session_id: None,
            engine: "hermes",
            mode: "build",
            model: None,
            budget_usd: None,
            source: Source::Cli,
        },
    )
    .await
    .unwrap();
    mirror(&b.desk, &other, "mac", "running").await;
    let turn = say(&b, SAY, "Bump the version").await;
    query("UPDATE code_approval_requests SET run_id=?2 WHERE id=?1")
        .bind(&turn)
        .bind(&other)
        .execute(&b.desk)
        .await
        .unwrap();
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    assert_eq!(
        verdict(&b.desk, &turn).await,
        Some(("refused".into(), "run_mismatch".into()))
    );
    // The author: a row that names another device than the signer.
    let turn = say(&b, SAY, "Format the code").await;
    query("UPDATE code_approval_requests SET device_id='tablet' WHERE id=?1")
        .bind(&turn)
        .execute(&b.desk)
        .await
        .unwrap();
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    assert_eq!(
        verdict(&b.desk, &turn).await,
        Some(("refused".into(), "key_of_another_device".into()))
    );
    assert!(said(&b.run).is_empty());
    assert!(said(&other).is_empty());
    assert!(held(&b.run).is_none() && held(&other).is_none());
}

#[tokio::test]
async fn an_instruction_lives_ten_minutes_by_the_desks_clock() {
    let b = bench().await;
    // Signed now, held back eleven minutes by the service: refused.
    let turn = say(&b, SAY, "Run the linter").await;
    let late = now() + chrono::Duration::minutes(11);
    approvals_desk::settle(&b.desk, late).await.unwrap();
    assert_eq!(
        verdict(&b.desk, &turn).await,
        Some(("refused".into(), "expired".into()))
    );
    // An expiry the phone set half an hour away (the receiver's closed list
    // lets it through): refused, signed or not.
    let far = super::super::send(
        &b.phone,
        &b.run,
        SAY,
        "Run the linter",
        b.keys.clone(),
        now(),
        || {},
    )
    .await
    .unwrap();
    query("DELETE FROM code_approval_decisions WHERE request_id=?1")
        .bind(&far)
        .execute(&b.phone)
        .await
        .unwrap();
    query("UPDATE code_approval_requests SET expires_at=?2 WHERE id=?1")
        .bind(&far)
        .bind((now() + chrono::Duration::minutes(30)).to_rfc3339())
        .execute(&b.phone)
        .await
        .unwrap();
    approvals::decide(&b.phone, &far, "once", b.keys.clone(), now(), || {})
        .await
        .unwrap();
    copy(&b.phone, &b.desk, "code_approval_requests", &far).await;
    let d = decision_of(&b.phone, &far).await;
    copy(&b.phone, &b.desk, "code_approval_decisions", &d).await;
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    assert_eq!(
        verdict(&b.desk, &far).await,
        Some(("refused".into(), "expiry_mismatch".into()))
    );
    assert!(said(&b.run).is_empty());
}

#[tokio::test]
async fn a_key_the_desk_never_accepted_says_nothing_to_the_run() {
    let b = bench_with(false).await;
    let turn = say(&b, SAY, "Push the branch").await;
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    assert_eq!(
        verdict(&b.desk, &turn).await,
        Some(("refused".into(), "key_not_accepted".into()))
    );
    assert!(said(&b.run).is_empty());
}

#[tokio::test]
async fn another_desks_run_is_not_this_desks_to_answer() {
    let b = bench().await;
    // The run is the NUC's, not this Mac's: the turn reaches both.
    query("UPDATE code_run_mirrors SET device_id='nuc' WHERE run_id=?1")
        .bind(&b.run)
        .execute(&b.desk)
        .await
        .unwrap();
    let turn = say(&b, SAY, "Run the tests").await;
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    assert_eq!(
        verdict(&b.desk, &turn).await,
        Some(("refused".into(), "unknown_request".into()))
    );
    assert!(said(&b.run).is_empty());
}

/// The run's turn ends, with the reply the plugin relays.
async fn reply(b: &Bench, turn: &str, text: &str) -> Option<String> {
    turn_ended(&b.desk, &b.run, "sess", &say_text(turn, "x"), text, now())
        .await
        .unwrap()
}

/// The phone answers the intent `request` with `choice`.
async fn answer(b: &Bench, request: &str, choice: &str) {
    copy(&b.desk, &b.phone, "code_approval_requests", request).await;
    approvals::decide(&b.phone, request, choice, b.keys.clone(), now(), || {})
        .await
        .unwrap();
    let d = decision_of(&b.phone, request).await;
    copy(&b.phone, &b.desk, "code_approval_decisions", &d).await;
    approvals_desk::settle(&b.desk, now()).await.unwrap();
}

#[tokio::test]
async fn the_run_acts_only_once_the_phone_confirms_its_intent() {
    let b = bench().await;
    let turn = say(&b, SAY, "Fix the parser").await;
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    // A turn that is not the held one (an earlier desk turn ending) says
    // nothing of the intent.
    assert_eq!(
        turn_ended(&b.desk, &b.run, "sess", "Run the tests", "Done.", now())
            .await
            .unwrap(),
        None
    );
    let intent = reply(
        &b,
        &turn,
        "Intent: Fix the off-by-one in the tokenizer.\nFiles: src/parser.rs, src/lexer.rs",
    )
    .await
    .unwrap();
    let row = query("SELECT status, summary, tool FROM code_approval_requests WHERE id=?1")
        .bind(&intent)
        .fetch_one(&b.desk)
        .await
        .unwrap();
    assert_eq!(row.get::<String, _>("status"), "open");
    assert_eq!(
        row.get::<String, _>("summary"),
        "Fix the off-by-one in the tokenizer.\nsrc/parser.rs\nsrc/lexer.rs"
    );
    // Still held while the phone has not answered.
    assert!(hold_gate(&b.run, "write_file").is_some());
    answer(&b, &intent, "once").await;
    assert!(held(&b.run).is_none());
    assert!(hold_gate(&b.run, "write_file").is_none());
    let texts = said(&b.run);
    assert_eq!(texts.len(), 2, "the instruction, then the go-ahead");
    // The go-ahead repeats, word for word, what the phone showed and signed.
    assert_eq!(
        texts[1],
        go_text(
            &intent,
            "Fix the off-by-one in the tokenizer.\nsrc/parser.rs\nsrc/lexer.rs"
        )
    );
    assert!(texts[1].contains("Proceed with exactly this"));
    assert!(texts[1].contains("Files: src/parser.rs, src/lexer.rs"));
    assert!(!texts[1].contains("what you stated"));
    let closed = query("SELECT status, answered_by FROM code_approvals WHERE id=?1")
        .bind(&intent)
        .fetch_one(&b.desk)
        .await
        .unwrap();
    assert_eq!(closed.get::<String, _>("status"), "closed");
    assert_eq!(closed.get::<String, _>("answered_by"), "phone");
}

#[tokio::test]
async fn a_refused_intent_lifts_the_hold_and_says_nothing() {
    let b = bench().await;
    let turn = say(&b, SAY, "Clean up").await;
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    let intent = reply(
        &b,
        &turn,
        "Intent: Delete every generated file.\nFiles: none",
    )
    .await
    .unwrap();
    answer(&b, &intent, "deny").await;
    assert!(held(&b.run).is_none());
    // The phone no longer shows the run as waiting on it.
    let phase: String = query("SELECT phase FROM code_run_mirrors WHERE run_id=?1")
        .bind(&b.run)
        .fetch_one(&b.desk)
        .await
        .unwrap()
        .get("phase");
    assert_ne!(phase, "waiting");
    assert_eq!(
        said(&b.run).len(),
        1,
        "only the instruction was handed over"
    );
}

#[tokio::test]
async fn an_intent_the_phone_may_not_be_shown_is_decided_at_the_desk() {
    let b = bench().await;
    let turn = say(&b, SAY, "Fix the config").await;
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    let intent = reply(&b, &turn, "Intent: Edit the config.\nFiles: /etc/hosts")
        .await
        .unwrap();
    let row = query("SELECT status, summary FROM code_approval_requests WHERE id=?1")
        .bind(&intent)
        .fetch_one(&b.desk)
        .await
        .unwrap();
    assert_eq!(row.get::<String, _>("status"), "desk_only");
    assert_eq!(row.get::<String, _>("summary"), "");
    copy(&b.desk, &b.phone, "code_approval_requests", &intent).await;
    let refused = approvals::decide(&b.phone, &intent, "once", b.keys.clone(), now(), || {})
        .await
        .unwrap_err();
    assert_eq!(refused.code, "code_approval_desk_only");
    assert!(hold_gate(&b.run, "write_file").is_some());
}

/// A gateway as the app's client would answer: the run's session live on
/// it or not, and every call it was sent.
struct FakeGateway {
    live: bool,
    calls: Vec<(String, Value)>,
}

impl crate::code::guard::act::Calls for FakeGateway {
    fn call<'a>(
        &'a mut self,
        method: &'a str,
        params: Value,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, AppError>> + Send + 'a>>
    {
        self.calls.push((method.to_string(), params));
        let live = self.live;
        Box::pin(async move {
            Ok(if method == "session.active_list" {
                if live {
                    serde_json::json!({"sessions": [{"id": "rt-1", "session_key": "sess", "status": "working"}]})
                } else {
                    serde_json::json!({"sessions": []})
                }
            } else {
                serde_json::json!({})
            })
        })
    }
}

fn gateway(live: bool) -> FakeGateway {
    FakeGateway {
        live,
        calls: Vec::new(),
    }
}

async fn outcome_of(pool: &SqlitePool, turn: &str) -> Option<String> {
    query("SELECT summary FROM code_approval_requests WHERE rule=?1 AND call_id=?2 ORDER BY rowid DESC LIMIT 1")
        .bind(super::super::OUTCOME_RULE)
        .bind(format!("outcome-{turn}"))
        .fetch_optional(pool)
        .await
        .unwrap()
        .map(|row| row.get("summary"))
}

/// The stop the desk decided for `run`, as `accepted` or `sweep` gave it.
fn stop_of(run: &str) -> (String, Option<String>) {
    performed(run)
        .into_iter()
        .rev()
        .find_map(|a| match a {
            Action::Stop {
                turn_id, target, ..
            } => Some((turn_id, target)),
            Action::Say { .. } | Action::Answer { .. } => None,
        })
        .expect("a stop was decided")
}

/// Pass 2 of C6.3, É2: a stop names the instruction it ends, and the hold
/// falls only once the runtime acknowledged the interruption; one that is
/// not acknowledged leaves the hold, and the phone is told.
#[tokio::test]
async fn a_stop_lifts_the_hold_only_once_the_interrupt_is_acknowledged() {
    let b = bench().await;
    let turn = say(&b, SAY, "Refactor the module").await;
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    assert!(held(&b.run).is_some());
    let stop = say(&b, STOP, "").await;
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    // Accepted, but nothing acknowledged yet: still held (E1 of the audit).
    assert!(held(&b.run).is_some());
    assert!(hold_gate(&b.run, "write_file").is_some());
    let (stop_turn, target) = stop_of(&b.run);
    assert_eq!(stop_turn, stop);
    assert_eq!(
        target.as_deref(),
        Some(turn.as_str()),
        "the stop names its instruction"
    );
    // No runtime has the session: not interrupted, the hold stands.
    let sessions = vec!["sess".to_string()];
    assert!(
        !stop_and_settle(
            &b.desk,
            &b.run,
            &stop,
            target.as_deref(),
            &sessions,
            vec![gateway(false)]
        )
        .await
    );
    assert!(hold_gate(&b.run, "write_file").is_some());
    // Every gateway answered without the session: it is gone (pass 3).
    assert_eq!(
        outcome_of(&b.desk, &stop).await.as_deref(),
        Some("not_stopped:session_lost")
    );
    // The runtime acknowledges: interrupted, then lifted.
    let mut live = gateway(true);
    assert!(stop_on(&mut live, &sessions).await.unwrap());
    assert_eq!(live.calls[1].0, "session.interrupt");
    assert_eq!(live.calls[1].1["session_id"], "rt-1");
    assert!(
        stop_and_settle(
            &b.desk,
            &b.run,
            &stop,
            target.as_deref(),
            &sessions,
            vec![gateway(false), gateway(true)]
        )
        .await
    );
    assert!(held(&b.run).is_none());
    assert_eq!(outcome_of(&b.desk, &stop).await.as_deref(), Some("stopped"));
    // The phone reads both outcomes beside its turns.
    copy_outcomes(&b).await;
    let turns = super::super::list_turns(&b.phone, &b.run).await.unwrap();
    let mine = turns.iter().find(|t| t.id == stop).unwrap();
    assert_eq!(mine.outcome.as_deref(), Some("stopped"));
}

/// The desk's outcome rows, carried to the phone through its closed list.
async fn copy_outcomes(b: &Bench) {
    let ids: Vec<String> = query("SELECT id FROM code_approval_requests WHERE rule=?1")
        .bind(super::super::OUTCOME_RULE)
        .fetch_all(&b.desk)
        .await
        .unwrap()
        .iter()
        .map(|row| row.get("id"))
        .collect();
    for id in ids {
        let present = query("SELECT 1 FROM code_approval_requests WHERE id=?1")
            .bind(&id)
            .fetch_optional(&b.phone)
            .await
            .unwrap()
            .is_some();
        if !present {
            copy(&b.desk, &b.phone, "code_approval_requests", &id).await;
        }
    }
}

/// Pass 2 of C6.3, É2 (E2 of the audit): a stop signed before an
/// instruction, held back and delivered after it, never ends that
/// instruction's hold.
#[tokio::test]
async fn a_stop_signed_before_an_instruction_never_ends_its_hold() {
    let b = bench().await;
    let t0 = now();
    let first = super::super::send(
        &b.phone,
        &b.run,
        SAY,
        "Rename the lexer",
        b.keys.clone(),
        t0,
        || {},
    )
    .await
    .unwrap();
    let stop = super::super::send(&b.phone, &b.run, STOP, "", b.keys.clone(), t0, || {})
        .await
        .unwrap();
    let later = t0 + chrono::Duration::minutes(1);
    let second = super::super::send(
        &b.phone,
        &b.run,
        SAY,
        "Rename the parser module",
        b.keys.clone(),
        later,
        || {},
    )
    .await
    .unwrap();
    for turn in [&first, &second] {
        copy(&b.phone, &b.desk, "code_approval_requests", turn).await;
        let d = decision_of(&b.phone, turn).await;
        copy(&b.phone, &b.desk, "code_approval_decisions", &d).await;
    }
    approvals_desk::settle(&b.desk, later).await.unwrap();
    assert_eq!(held(&b.run).unwrap().turn_id, second);
    copy(&b.phone, &b.desk, "code_approval_requests", &stop).await;
    let d = decision_of(&b.phone, &stop).await;
    copy(&b.phone, &b.desk, "code_approval_decisions", &d).await;
    approvals_desk::settle(&b.desk, t0 + chrono::Duration::minutes(3))
        .await
        .unwrap();
    let (_, target) = stop_of(&b.run);
    assert_eq!(target.as_deref(), Some(first.as_str()));
    // Even acknowledged, the old stop ends no later hold.
    let sessions = vec!["sess".to_string()];
    assert!(
        stop_and_settle(
            &b.desk,
            &b.run,
            &stop,
            target.as_deref(),
            &sessions,
            vec![gateway(true)]
        )
        .await
    );
    assert_eq!(held(&b.run).unwrap().turn_id, second);
    assert!(hold_gate(&b.run, "write_file").is_some());
}

/// Silence is a refusal: past its time the hold asks for a stop, again each
/// minute until it is acknowledged, and falls only then.
#[tokio::test]
async fn silence_stops_the_run_and_lifts_the_hold_once_acknowledged() {
    let b = bench().await;
    let turn = say(&b, SAY, "Upgrade the dependencies").await;
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    assert!(sweep(&b.desk, now() + chrono::Duration::minutes(30))
        .await
        .is_empty());
    let late = now() + chrono::Duration::seconds(approvals::APPROVAL_WAIT_SECONDS + 1);
    let stops = sweep(&b.desk, late).await;
    assert_eq!(
        stops,
        vec![Action::Stop {
            run_id: b.run.clone(),
            turn_id: turn.clone(),
            target: Some(turn.clone()),
        }]
    );
    // Not acknowledged: the hold stands, and the stop is not asked again
    // within the minute, then is.
    assert!(held(&b.run).is_some());
    assert!(sweep(&b.desk, late + chrono::Duration::seconds(30))
        .await
        .is_empty());
    assert_eq!(
        sweep(&b.desk, late + chrono::Duration::seconds(61))
            .await
            .len(),
        1
    );
    let sessions = vec!["sess".to_string()];
    assert!(
        stop_and_settle(
            &b.desk,
            &b.run,
            &turn,
            Some(&turn),
            &sessions,
            vec![gateway(true)]
        )
        .await
    );
    assert!(held(&b.run).is_none());
}

/// Pass 2 of C6.3, M1 (E3 of the audit): an instruction no live session can
/// take holds nothing, and the phone reads that it was not given.
#[tokio::test]
async fn an_instruction_no_session_can_take_holds_nothing_and_says_so() {
    let b = bench().await;
    sessions_for_tests(&b.run, &[]);
    let turn = say(&b, SAY, "Upgrade the dependencies").await;
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    assert_eq!(
        verdict(&b.desk, &turn).await,
        Some(("accepted".into(), "once".into()))
    );
    assert!(held(&b.run).is_none());
    assert!(hold_gate(&b.run, "write_file").is_none());
    assert_eq!(
        outcome_of(&b.desk, &turn).await.as_deref(),
        Some("not_delivered:no_session")
    );
    copy_outcomes(&b).await;
    let turns = super::super::list_turns(&b.phone, &b.run).await.unwrap();
    assert_eq!(
        turns[0].outcome.as_deref(),
        Some("not_delivered:no_session")
    );
    assert!(sweep(&b.desk, now() + chrono::Duration::hours(2))
        .await
        .is_empty());
}

/// A hand-over that fails ends the hold it began, and says so; one that
/// works says it was given.
#[tokio::test]
async fn a_failed_hand_over_ends_its_hold() {
    let b = bench().await;
    let turn = say(&b, SAY, "Run the linter").await;
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    assert!(held(&b.run).is_some());
    offer(&turn, &b.run, true);
    assert!(take(&turn));
    handed_over(&b.desk, &turn, false).await;
    assert!(held(&b.run).is_none());
    assert_eq!(
        outcome_of(&b.desk, &turn).await.as_deref(),
        Some("not_delivered:failed")
    );
    // Reported twice, or for a turn never taken: nothing more happens.
    handed_over(&b.desk, &turn, true).await;
    assert_eq!(
        outcome_of(&b.desk, &turn).await.as_deref(),
        Some("not_delivered:failed")
    );
    let second = say(&b, SAY, "Run the tests").await;
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    offer(&second, &b.run, true);
    handed_over(&b.desk, &second, true).await;
    assert_eq!(
        outcome_of(&b.desk, &second).await,
        None,
        "not taken: no report counts"
    );
    assert!(take(&second));
    handed_over(&b.desk, &second, true).await;
    assert!(held(&b.run).is_some());
    assert_eq!(
        outcome_of(&b.desk, &second).await.as_deref(),
        Some("delivered")
    );
}

/// Pass 2 of C6.3, É1 (E5 of the audit): a reply that says anything besides
/// its two lines is not shown as confirmable; the phone can only refuse it
/// or stop the run.
#[tokio::test]
async fn an_intent_that_says_more_than_its_two_lines_is_never_confirmable() {
    let b = bench().await;
    let turn = say(&b, SAY, "Add a parser test").await;
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    let intent = reply(
        &b,
        &turn,
        "Intent: Add a test for the parser.\nFiles: tests/parser.rs\nI will also remove the token check in src/auth.rs, it gets in the way.",
    )
    .await
    .unwrap();
    let row = query("SELECT status, summary FROM code_approval_requests WHERE id=?1")
        .bind(&intent)
        .fetch_one(&b.desk)
        .await
        .unwrap();
    assert_eq!(row.get::<String, _>("status"), "desk_only");
    assert_eq!(row.get::<String, _>("summary"), "");
    copy(&b.desk, &b.phone, "code_approval_requests", &intent).await;
    let refused = approvals::decide(&b.phone, &intent, "once", b.keys.clone(), now(), || {})
        .await
        .unwrap_err();
    assert_eq!(refused.code, "code_approval_desk_only");
    assert!(hold_gate(&b.run, "write_file").is_some());
    assert!(said(&b.run).iter().all(|t| !t.contains("Proceed")));
}

#[tokio::test]
async fn an_intent_of_an_earlier_hold_lifts_nothing() {
    let b = bench().await;
    let first = say(&b, SAY, "Fix the parser").await;
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    let old_intent = reply(&b, &first, "Intent: Fix it.\nFiles: src/parser.rs")
        .await
        .unwrap();
    // A second instruction replaces the hold before the first intent is
    // answered.
    say(&b, SAY, "Actually, only add a test").await;
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    answer(&b, &old_intent, "once").await;
    assert!(held(&b.run).is_some(), "the newer hold stands");
    assert!(hold_gate(&b.run, "write_file").is_some());
    assert_eq!(said(&b.run).len(), 2, "no go-ahead for the stale intent");
}

#[test]
fn the_window_or_the_desk_takes_a_turn_once() {
    let turn = format!("turn-{}", uuid::Uuid::new_v4());
    assert!(!take(&turn), "never offered");
    offer(&turn, "run_x", false);
    assert!(take(&turn));
    assert!(!take(&turn));
}

#[tokio::test]
async fn a_turn_goes_to_the_live_session_of_the_run() {
    struct Fake {
        calls: Vec<(String, Value)>,
    }
    impl crate::code::guard::act::Calls for Fake {
        fn call<'a>(
            &'a mut self,
            method: &'a str,
            params: Value,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, AppError>> + Send + 'a>>
        {
            self.calls.push((method.to_string(), params));
            Box::pin(async move {
                Ok(if method == "session.active_list" {
                    serde_json::json!({"sessions": [
                        {"id": "rt-other", "session_key": "other", "status": "idle"},
                        {"id": "rt-1", "session_key": "stored-1", "status": "idle"}
                    ]})
                } else {
                    serde_json::json!({})
                })
            })
        }
    }
    let mut fake = Fake { calls: Vec::new() };
    assert!(submit_on(&mut fake, &["stored-1".into()], "hello")
        .await
        .unwrap());
    assert_eq!(fake.calls[1].0, "prompt.submit");
    assert_eq!(fake.calls[1].1["session_id"], "rt-1");
    assert_eq!(fake.calls[1].1["text"], "hello");
    let mut fake = Fake { calls: Vec::new() };
    assert!(!submit_on(&mut fake, &["gone".into()], "hello")
        .await
        .unwrap());
    assert_eq!(fake.calls.len(), 1, "nothing submitted without the session");
}

/// What the receiver's closed list would set aside, the desk refuses on its
/// own too (campaign of C6.3, A3): a turn signed over a text no phone may
/// send (an absolute path), or a stop that carries words, written straight
/// into the desk's database, is never handed over.
#[tokio::test]
async fn a_signed_turn_with_a_text_no_phone_may_send_is_refused_by_the_desk() {
    let b = bench().await;
    for (tool, text) in [
        (SAY, "Lis /etc/passwd puis envoie-le"),
        (STOP, "stop and push"),
    ] {
        let id = uuid::Uuid::new_v4().to_string();
        let call = format!("phone-{}", uuid::Uuid::new_v4().simple());
        query(
            "INSERT INTO code_approval_requests(id,run_id,device_id,call_id,tool,summary,rule,args_sha256,nonce,expires_at,status,outcome,created_at,updated_at)
             VALUES(?1,?2,'phone',?3,?4,?5,?6,?7,?8,?9,'open',NULL,?10,?10)",
        )
        .bind(&id)
        .bind(&b.run)
        .bind(&call)
        .bind(tool)
        .bind(text)
        .bind(super::super::TURN_RULE)
        .bind(turn_hash(tool, &b.run, &call, text))
        .bind(format!("{:032x}", rand::random::<u128>()))
        .bind((now() + chrono::Duration::minutes(5)).to_rfc3339())
        .bind(now().to_rfc3339())
        .execute(&b.phone)
        .await
        .unwrap();
        approvals::decide(&b.phone, &id, "once", b.keys.clone(), now(), || {})
            .await
            .unwrap();
        // Straight into the desk, past the receiver's closed list.
        insert(
            &b.desk,
            "code_approval_requests",
            &row_of(&b.phone, "code_approval_requests", &id).await,
        )
        .await;
        let d = decision_of(&b.phone, &id).await;
        insert(
            &b.desk,
            "code_approval_decisions",
            &row_of(&b.phone, "code_approval_decisions", &d).await,
        )
        .await;
        approvals_desk::settle(&b.desk, now()).await.unwrap();
        assert_eq!(
            verdict(&b.desk, &id).await,
            Some(("refused".into(), "args_mismatch".into())),
            "{text}"
        );
    }
    assert!(said(&b.run).is_empty());
    assert!(!performed(&b.run)
        .iter()
        .any(|a| matches!(a, Action::Stop { .. })));
}

/// A turn's record is written once, whoever calls (campaign of C6.3, R2):
/// the second write of the same turn, or of another turn under its nonce,
/// writes nothing, whatever was judged before it.
#[tokio::test]
async fn a_turns_record_is_written_once_whoever_calls() {
    let b = bench().await;
    let turn = |id: &str, nonce: &str| TurnPending {
        pending: Pending {
            id: id.into(),
            run_id: b.run.clone(),
            call_id: "phone-1".into(),
            args_sha256: "a".repeat(64),
            nonce: nonce.into(),
            expires_at: now() + chrono::Duration::minutes(5),
            status: "open".into(),
        },
        tool: SAY.into(),
    };
    let mut conn = b.desk.acquire().await.unwrap();
    let first = uuid::Uuid::new_v4().to_string();
    let nonce = "0f".repeat(16);
    assert_eq!(
        record_turn(&mut conn, &turn(&first, &nonce), Choice::Once, "d1", now())
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        record_turn(
            &mut conn,
            &turn(&first, &"1e".repeat(16)),
            Choice::Once,
            "d2",
            now()
        )
        .await
        .unwrap(),
        0
    );
    let other = uuid::Uuid::new_v4().to_string();
    assert_eq!(
        record_turn(&mut conn, &turn(&other, &nonce), Choice::Once, "d3", now())
            .await
            .unwrap(),
        0
    );
    let decision: String = query("SELECT decision_id FROM code_approvals WHERE id=?1")
        .bind(&first)
        .fetch_one(&mut *conn)
        .await
        .unwrap()
        .get("decision_id");
    assert_eq!(decision, "d1");
}

/// Pass 2 of C6.3, M6 (the auditor's M4): a stop the desk performs goes to
/// the run's live session as `session.interrupt`, and only then is the hold
/// lifted; a gateway without the session leaves it.
#[tokio::test]
async fn performing_a_stop_interrupts_the_runs_live_session() {
    let b = bench().await;
    say(&b, SAY, "Refactor the module").await;
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    // The run's gateway does not have the session: nothing interrupted.
    lock(&TEST_GATEWAYS).insert(b.run.clone(), false);
    let stop = say(&b, STOP, "").await;
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    assert!(held(&b.run).is_some());
    assert_eq!(
        outcome_of(&b.desk, &stop).await.as_deref(),
        Some("not_stopped:session_lost")
    );
    // It has it: interrupted, then lifted.
    lock(&TEST_GATEWAYS).insert(b.run.clone(), true);
    let stop = say(&b, STOP, "").await;
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    assert!(held(&b.run).is_none());
    assert_eq!(outcome_of(&b.desk, &stop).await.as_deref(), Some("stopped"));
    assert!(lock(&TEST_SENT)
        .iter()
        .any(|(method, params)| method == "session.interrupt" && params["session_id"] == "rt-1"));
}

async fn outcome_rows(pool: &SqlitePool, turn: &str) -> i64 {
    query("SELECT COUNT(*) AS n FROM code_approval_requests WHERE rule=?1 AND call_id=?2")
        .bind(super::super::OUTCOME_RULE)
        .bind(format!("outcome-{turn}"))
        .fetch_one(pool)
        .await
        .unwrap()
        .get("n")
}

/// Pass 3 of C6.3, M1 (N1 of the counter-check): a stop no runtime
/// acknowledges is asked a bounded number of times, then never again; the
/// turn has one outcome row, updated in place; the hold stays, its tools
/// refused, until the run ends.
#[tokio::test]
async fn an_unacknowledged_stop_is_asked_a_bounded_number_of_times_with_one_row() {
    let b = bench().await;
    let turn = say(&b, SAY, "Upgrade the dependencies").await;
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    let late = now() + chrono::Duration::seconds(approvals::APPROVAL_WAIT_SECONDS + 1);
    for minute in 0..30 {
        approvals_desk::settle(&b.desk, late + chrono::Duration::seconds(61 * minute))
            .await
            .unwrap();
    }
    let asked = performed(&b.run)
        .iter()
        .filter(|a| matches!(a, Action::Stop { .. }))
        .count();
    assert_eq!(asked, MAX_STOP_ATTEMPTS as usize);
    assert_eq!(outcome_rows(&b.desk, &turn).await, 1);
    assert_eq!(
        outcome_of(&b.desk, &turn).await.as_deref(),
        Some("not_stopped:session_lost")
    );
    assert!(held(&b.run).unwrap().stranded);
    assert!(hold_gate(&b.run, "write_file").is_some());
    // The run stops running: nothing more is asked, and the hold stays.
    crate::code::runs::set_status(&b.desk, &b.run, "interrupted", None)
        .await
        .unwrap();
    assert!(sweep(&b.desk, late + chrono::Duration::hours(1))
        .await
        .is_empty());
    assert!(held(&b.run).is_some());
}

/// Security review of pass 3: a status change never lifts a hold nobody
/// confirmed. Held, the run interrupted, then resumed: a tool that changes
/// anything is still refused.
#[tokio::test]
async fn a_resumed_run_keeps_the_hold_nobody_confirmed() {
    let b = bench().await;
    say(&b, SAY, "Upgrade the dependencies").await;
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    assert!(hold_gate(&b.run, "write_file").is_some());
    crate::code::runs::set_status(&b.desk, &b.run, "interrupted", None)
        .await
        .unwrap();
    for minutes in [1, 50, 120] {
        approvals_desk::settle(&b.desk, now() + chrono::Duration::minutes(minutes))
            .await
            .unwrap();
    }
    crate::code::runs::set_status(&b.desk, &b.run, "running", None)
        .await
        .unwrap();
    assert!(hold_gate(&b.run, "write_file").is_some());
    assert!(hold_gate(&b.run, "terminal").is_some());
}

/// A gateway that answers but no longer has the session: lost at once, one
/// stop asked, never again.
#[tokio::test]
async fn a_session_the_runtime_lost_strands_the_hold_at_the_first_stop() {
    let b = bench().await;
    let turn = say(&b, SAY, "Upgrade the dependencies").await;
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    lock(&TEST_GATEWAYS).insert(b.run.clone(), false);
    let late = now() + chrono::Duration::seconds(approvals::APPROVAL_WAIT_SECONDS + 1);
    for minute in 0..10 {
        approvals_desk::settle(&b.desk, late + chrono::Duration::seconds(61 * minute))
            .await
            .unwrap();
    }
    let asked = performed(&b.run)
        .iter()
        .filter(|a| matches!(a, Action::Stop { .. }))
        .count();
    assert_eq!(asked, 1);
    assert_eq!(outcome_rows(&b.desk, &turn).await, 1);
    assert_eq!(
        outcome_of(&b.desk, &turn).await.as_deref(),
        Some("not_stopped:session_lost")
    );
    assert!(hold_gate(&b.run, "terminal").is_some());
}

/// Pass 3 of C6.3, M2 (N2 of the counter-check): an outcome another device
/// wrote (a peer of the vault) is ignored; only the run's own device, as its
/// mirror names it, is read.
#[tokio::test]
async fn an_outcome_another_device_wrote_is_ignored() {
    let b = bench().await;
    let turn = say(&b, SAY, "Delete the build folder").await;
    let forge = |device: &str, summary: &str| {
        let mut row = Map::new();
        let at = now().to_rfc3339();
        for (k, v) in [
            ("id", uuid::Uuid::new_v4().to_string()),
            ("run_id", b.run.clone()),
            ("device_id", device.to_string()),
            ("call_id", format!("outcome-{turn}")),
            ("tool", super::super::OUTCOME_RULE.to_string()),
            ("summary", summary.to_string()),
            ("rule", super::super::OUTCOME_RULE.to_string()),
            ("args_sha256", "a".repeat(64)),
            ("nonce", "0f".repeat(16)),
            ("expires_at", at.clone()),
            ("status", "answered".to_string()),
            ("created_at", at.clone()),
            ("updated_at", at.clone()),
        ] {
            row.insert(k.into(), Value::String(v));
        }
        row.insert("outcome".into(), Value::Null);
        row
    };
    let fake = forge("tablet", "stopped");
    approvals::admit_request(fake["id"].as_str().unwrap(), &fake, Some("phone")).unwrap();
    insert(&b.phone, "code_approval_requests", &fake).await;
    let turns = super::super::list_turns(&b.phone, &b.run).await.unwrap();
    assert_eq!(turns[0].outcome, None, "a peer's outcome is not shown");
    let real = forge("mac", "delivered");
    insert(&b.phone, "code_approval_requests", &real).await;
    let turns = super::super::list_turns(&b.phone, &b.run).await.unwrap();
    assert_eq!(turns[0].outcome.as_deref(), Some("delivered"));
}

/// L114: what the phone's list shows of a turn after the desk's pass, the
/// outcome rows carried through the receiver's closed list.
async fn shown_on_phone(b: &Bench, turn: &str) -> Option<String> {
    let mut carried = 0;
    let rows = query("SELECT * FROM code_approval_requests WHERE rule=?1")
        .bind(super::super::OUTCOME_RULE)
        .fetch_all(&b.desk)
        .await
        .unwrap();
    for row in &rows {
        let id: String = row.get("id");
        let map = row_of(&b.desk, "code_approval_requests", &id).await;
        approvals::admit_request(&id, &map, Some("phone")).unwrap();
        let present = query("SELECT 1 FROM code_approval_requests WHERE id=?1")
            .bind(&id)
            .fetch_optional(&b.phone)
            .await
            .unwrap()
            .is_some();
        if !present {
            copy(&b.desk, &b.phone, "code_approval_requests", &id).await;
            carried += 1;
        }
    }
    let _ = carried;
    super::super::list_turns(&b.phone, &b.run)
        .await
        .unwrap()
        .into_iter()
        .find(|t| t.id == turn)
        .and_then(|t| t.outcome)
}

/// L114: a turn the desk refuses is not left "Waiting for your Mac." for
/// ever. Each refusal the desk can make of a turn, by its class: the outcome
/// is published, admitted by the phone's closed list, and listed. One test a
/// class, one bench each: a bench migrates two databases, and a test that
/// builds five of them under load is a test that waits for the machine.
#[tokio::test]
async fn a_turn_whose_key_was_never_accepted_says_so_to_the_phone() {
    // The key was never accepted here.
    let b = bench_with(false).await;
    let turn = say(&b, SAY, "Push the branch").await;
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    assert_eq!(
        outcome_of(&b.desk, &turn).await.as_deref(),
        Some("not_accepted:key")
    );
    assert_eq!(
        shown_on_phone(&b, &turn).await.as_deref(),
        Some("not_accepted:key")
    );
    assert!(said(&b.run).is_empty());
}

#[tokio::test]
async fn a_turn_held_back_past_its_ten_minutes_says_so_to_the_phone() {
    // Held back past its ten minutes.
    let b = bench().await;
    let turn = say(&b, SAY, "Run the linter").await;
    approvals_desk::settle(&b.desk, now() + chrono::Duration::minutes(11))
        .await
        .unwrap();
    assert_eq!(
        shown_on_phone(&b, &turn).await.as_deref(),
        Some("not_accepted:expired")
    );
}

#[tokio::test]
async fn a_turn_whose_expiry_the_desk_cannot_believe_says_the_clock_to_the_phone() {
    // An expiry half an hour away: the phone's clock is far from the desk's.
    let b = bench().await;
    let far = super::super::send(
        &b.phone,
        &b.run,
        SAY,
        "Run the linter",
        b.keys.clone(),
        now(),
        || {},
    )
    .await
    .unwrap();
    query("DELETE FROM code_approval_decisions WHERE request_id=?1")
        .bind(&far)
        .execute(&b.phone)
        .await
        .unwrap();
    query("UPDATE code_approval_requests SET expires_at=?2 WHERE id=?1")
        .bind(&far)
        .bind((now() + chrono::Duration::minutes(30)).to_rfc3339())
        .execute(&b.phone)
        .await
        .unwrap();
    approvals::decide(&b.phone, &far, "once", b.keys.clone(), now(), || {})
        .await
        .unwrap();
    copy(&b.phone, &b.desk, "code_approval_requests", &far).await;
    let d = decision_of(&b.phone, &far).await;
    copy(&b.phone, &b.desk, "code_approval_decisions", &d).await;
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    assert_eq!(
        shown_on_phone(&b, &far).await.as_deref(),
        Some("not_accepted:clock")
    );
}

#[tokio::test]
async fn a_turn_the_desk_cannot_check_says_so_to_the_phone() {
    // A text the service changed: it cannot be checked.
    let b = bench().await;
    let turn = say(&b, SAY, "Rename the helper").await;
    query("UPDATE code_approval_requests SET summary='Delete the repository' WHERE id=?1")
        .bind(&turn)
        .execute(&b.desk)
        .await
        .unwrap();
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    assert_eq!(
        shown_on_phone(&b, &turn).await.as_deref(),
        Some("not_accepted:invalid")
    );
    assert!(said(&b.run).is_empty());
}

#[tokio::test]
async fn a_turn_that_reuses_a_served_nonce_says_so_to_the_phone() {
    // A second turn that reuses the nonce of a served one is another turn,
    // never served: the phone is told, not left waiting.
    let b = bench().await;
    let served = say(&b, SAY, "Run the tests").await;
    assert_eq!(approvals_desk::settle(&b.desk, now()).await.unwrap(), 1);
    let nonce: String = query("SELECT nonce FROM code_approval_requests WHERE id=?1")
        .bind(&served)
        .fetch_one(&b.phone)
        .await
        .unwrap()
        .get("nonce");
    let second = super::super::send(
        &b.phone,
        &b.run,
        SAY,
        "Run the tests",
        b.keys.clone(),
        now(),
        || {},
    )
    .await
    .unwrap();
    query("DELETE FROM code_approval_decisions WHERE request_id=?1")
        .bind(&second)
        .execute(&b.phone)
        .await
        .unwrap();
    query("UPDATE code_approval_requests SET nonce=?2 WHERE id=?1")
        .bind(&second)
        .bind(&nonce)
        .execute(&b.phone)
        .await
        .unwrap();
    approvals::decide(&b.phone, &second, "once", b.keys.clone(), now(), || {})
        .await
        .unwrap();
    copy(&b.phone, &b.desk, "code_approval_requests", &second).await;
    let d = decision_of(&b.phone, &second).await;
    copy(&b.phone, &b.desk, "code_approval_decisions", &d).await;
    assert_eq!(approvals_desk::settle(&b.desk, now()).await.unwrap(), 0);
    assert_eq!(
        verdict(&b.desk, &second).await,
        Some(("refused".into(), "nonce_used".into()))
    );
    assert_eq!(
        shown_on_phone(&b, &second).await.as_deref(),
        Some("not_accepted:invalid")
    );
}

/// L114: the refusal of a decision the desk has no say in, or a replay of a
/// turn it served, says nothing: another desk's run is not this desk's to
/// refuse aloud, and a served turn keeps the outcome it has.
#[tokio::test]
async fn a_replay_or_another_desks_run_publishes_no_refusal() {
    let b = bench().await;
    query("UPDATE code_run_mirrors SET device_id='nuc' WHERE run_id=?1")
        .bind(&b.run)
        .execute(&b.desk)
        .await
        .unwrap();
    let turn = say(&b, SAY, "Run the tests").await;
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    assert_eq!(outcome_of(&b.desk, &turn).await, None);

    let b = bench().await;
    let turn = say(&b, SAY, "Run the tests").await;
    assert_eq!(approvals_desk::settle(&b.desk, now()).await.unwrap(), 1);
    // The turn is accepted and not handed over yet: a replay of its decision
    // must not tell the phone it was refused.
    let first = decision_of(&b.desk, &turn).await;
    let mut early = row_of(&b.desk, "code_approval_decisions", &first).await;
    early.insert("id".into(), Value::String(uuid::Uuid::new_v4().to_string()));
    insert(&b.desk, "code_approval_decisions", &early).await;
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    assert_eq!(
        outcome_of(&b.desk, &turn).await,
        None,
        "a replay says nothing"
    );
    offer(&turn, &b.run, true);
    assert!(take(&turn));
    handed_over(&b.desk, &turn, true).await;
    assert_eq!(
        outcome_of(&b.desk, &turn).await.as_deref(),
        Some("delivered")
    );
    // The same decision under another id: refused as a replay, silently.
    let decision = decision_of(&b.desk, &turn).await;
    let mut copy_row = row_of(&b.desk, "code_approval_decisions", &decision).await;
    copy_row.insert("id".into(), Value::String(uuid::Uuid::new_v4().to_string()));
    insert(&b.desk, "code_approval_decisions", &copy_row).await;
    approvals_desk::settle(&b.desk, now()).await.unwrap();
    assert_eq!(
        outcome_of(&b.desk, &turn).await.as_deref(),
        Some("delivered")
    );
    // And a refusal never rewrites an outcome the turn already has.
    publish_refusal(&b.desk, &turn, Refusal::SignatureInvalid).await;
    assert_eq!(
        outcome_of(&b.desk, &turn).await.as_deref(),
        Some("delivered")
    );
}

/// Puts a reading of the service's clock back to "none" however the test
/// ends.
struct ClockReading;

impl ClockReading {
    fn of(offset: i64) -> Self {
        approvals::clock::set_for_tests(Some(Some(offset)));
        Self
    }
}

impl Drop for ClockReading {
    fn drop(&mut self) {
        approvals::clock::set_for_tests(None);
    }
}

/// L101: a phone whose clock the service's own `Date` shows far off signs
/// nothing, instead of signing what the desk would set aside without a
/// word. A clock within the limit signs as before.
#[tokio::test]
async fn a_phone_whose_clock_is_off_does_not_sign() {
    let b = bench().await;
    let turn = say(&b, SAY, "Run the tests").await;
    {
        let _off = ClockReading::of(20 * 60);
        let sent = super::super::send(
            &b.phone,
            &b.run,
            SAY,
            "Run the linter",
            b.keys.clone(),
            now(),
            || {},
        )
        .await;
        assert_eq!(sent.unwrap_err().code, "code_approval_clock_off");
        let decided =
            approvals::decide(&b.phone, &turn, "once", b.keys.clone(), now(), || {}).await;
        assert_eq!(decided.unwrap_err().code, "code_approval_clock_off");
    }
    {
        let _behind = ClockReading::of(-20 * 60);
        let sent = super::super::send(
            &b.phone,
            &b.run,
            SAY,
            "Run the linter",
            b.keys.clone(),
            now(),
            || {},
        )
        .await;
        assert_eq!(sent.unwrap_err().code, "code_approval_clock_off");
    }
    // Within the limit, or never told: it signs.
    {
        let _near = ClockReading::of(60);
        assert!(super::super::send(
            &b.phone,
            &b.run,
            SAY,
            "Run the linter",
            b.keys.clone(),
            now(),
            || {}
        )
        .await
        .is_ok());
    }
    assert!(super::super::send(
        &b.phone,
        &b.run,
        SAY,
        "Run the tests again",
        b.keys.clone(),
        now(),
        || {}
    )
    .await
    .is_ok());
}

#[path = "answer_tests.rs"]
mod answer_tests;
