use super::*;
use sqlx_sqlite::SqlitePoolOptions;

async fn database() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    crate::db::migrations::run_migrations(&pool).await.unwrap();
    query("UPDATE account_sync_control SET account_id='account-one' WHERE id=1")
        .execute(&pool)
        .await
        .unwrap();
    pool
}
async fn insert_note(conn: &mut SqliteConnection, id: &str, title: &str) {
    query("INSERT INTO notes(id,title,created_at,updated_at) VALUES(?,?,?,?)")
        .bind(id)
        .bind(title)
        .bind("2026-09-14T12:00:00Z")
        .bind("2026-09-14T12:00:00Z")
        .execute(conn)
        .await
        .unwrap();
}
fn session_fixture() -> Session {
    Session {
        base: "https://localhost".into(),
        account: Account {
            id: "account-one".into(),
            email: "one@example.test".into(),
            created_at: "now".into(),
        },
        token: Redacted::new("opaque-test-session".into()),
    }
}
#[test]
fn note_merge_keeps_independent_text_edits_and_rejects_overlap() {
    let base = json!({"table":"notes","row":{"id":"note","title":"Title","edited_content":"Alpha\nBeta\nGamma\nDelta\n","updated_at":"2026-09-14T09:00:00Z"},"summary":null});
    let mut local = base.clone();
    local["row"]["edited_content"] = json!("Alpha local\nBeta\nGamma\nDelta\n");
    local["row"]["updated_at"] = json!("2026-09-14T09:01:00Z");
    let mut remote = base.clone();
    remote["row"]["edited_content"] = json!("Alpha\nBeta\nGamma\nDelta remote\n");
    remote["row"]["updated_at"] = json!("2026-09-14T09:02:00Z");
    let merged = merge_note_body(&base, &local, &remote).expect("independent lines merge");
    assert_eq!(
        merged["row"]["edited_content"],
        "Alpha local\nBeta\nGamma\nDelta remote\n"
    );
    remote["row"]["edited_content"] = json!("Alpha remote\nBeta\nGamma\nDelta\n");
    assert!(merge_note_body(&base, &local, &remote).is_none());
}

#[test]
fn note_merge_keeps_independent_fields_but_refuses_competing_titles() {
    let base = json!({"table":"notes","row":{"id":"note","title":"Title","edited_content":"Body\n","updated_at":"2026-09-14T09:00:00Z"},"summary":null});
    let mut local = base.clone();
    local["row"]["title"] = json!("New title");
    let mut remote = base.clone();
    remote["row"]["edited_content"] = json!("New body\n");
    let merged = merge_note_body(&base, &local, &remote).expect("independent fields merge");
    assert_eq!(merged["row"]["title"], "New title");
    assert_eq!(merged["row"]["edited_content"], "New body\n");
    remote["row"]["title"] = json!("Different title");
    assert!(merge_note_body(&base, &local, &remote).is_none());
}

#[test]
fn a_protocol_conflict_or_invalid_server_response_stops_the_run() {
    assert!(isolatable_outbox_error("sync_object_too_large"));
    assert!(isolatable_outbox_error("sync_local_object_invalid"));
    assert!(!isolatable_outbox_error("account_conflict"));
    assert!(!isolatable_outbox_error("sync_format_invalid"));
}
#[tokio::test]
async fn automatic_note_merge_applies_and_journals_a_new_revision() {
    let pool = database().await;
    let s = session_fixture();
    let key = [3; 32];
    let id = uuid::Uuid::new_v4().to_string();
    let base_revision = uuid::Uuid::new_v4().to_string();
    let local_revision = uuid::Uuid::new_v4().to_string();
    let remote_revision = uuid::Uuid::new_v4().to_string();
    let mut conn = pool.acquire().await.unwrap();
    insert_note(&mut conn, &id, "Title").await;
    drop(conn);
    query("UPDATE notes SET edited_content='Alpha\nBeta\nGamma\nDelta\n' WHERE id=?")
        .bind(&id)
        .execute(&pool)
        .await
        .unwrap();
    let snapshot = || async {
        let notes = table("notes").unwrap();
        let row = query(sqlx::sql_str::AssertSqlSafe(format!(
            "SELECT {} AS body FROM notes WHERE id=?",
            snapshot_body(notes, "notes.")
        )))
        .bind(&id)
        .fetch_one(&pool)
        .await
        .unwrap();
        serde_json::from_str::<Value>(&row.get::<String, _>("body")).unwrap()
    };
    let base = snapshot().await;
    query("UPDATE notes SET edited_content='Alpha local\nBeta\nGamma\nDelta\n' WHERE id=?")
        .bind(&id)
        .execute(&pool)
        .await
        .unwrap();
    query("DELETE FROM account_sync_outbox")
        .execute(&pool)
        .await
        .unwrap();
    let local = snapshot().await;
    let mut remote = base.clone();
    remote["row"]["edited_content"] = json!("Alpha\nBeta\nGamma\nDelta remote\n");
    let operation = uuid::Uuid::new_v4().to_string();
    remote["v"] = json!(1);
    remote["operation_id"] = json!(operation);
    remote["parent_revision"] = json!(base_revision);
    remote["resolved_revisions"] = json!([]);
    remote["deleted"] = json!(false);
    let cipher = crypto::seal(
        &key,
        &aad(&s, "note", &id),
        &serde_json::to_vec(&remote).unwrap(),
    )
    .unwrap();
    let base_cipher = crypto::seal(
        &key,
        &aad(&s, "note", &id),
        &serde_json::to_vec(&base).unwrap(),
    )
    .unwrap();
    query("INSERT INTO account_sync_inbox(revision,object_id,kind,ciphertext,deleted,sequence,applied) VALUES(?,?,'note',?,0,1,1)")
            .bind(&base_revision).bind(&id).bind(base_cipher).execute(&pool).await.unwrap();
    query("INSERT INTO account_sync_inbox(revision,object_id,kind,ciphertext,parent_revision,deleted,sequence,applied) VALUES(?,?,'note','',?,0,2,1)")
            .bind(&local_revision).bind(&id).bind(&base_revision).execute(&pool).await.unwrap();
    query("INSERT INTO account_sync_heads(object_id,revision,kind) VALUES(?,?,'note')")
        .bind(&id)
        .bind(&local_revision)
        .execute(&pool)
        .await
        .unwrap();
    query("INSERT INTO account_sync_conflicts(id,object_id,kind,ciphertext,parent_revision,operation_id,deleted,created_at) VALUES(?,?,'note',?,?,?,0,'now')")
            .bind(&remote_revision).bind(&id).bind(cipher).bind(&base_revision).bind(&operation).execute(&pool).await.unwrap();
    resolve_in_store(&pool, &s, &key, &remote_revision, "merge")
        .await
        .unwrap();
    let row = query("SELECT edited_content FROM notes WHERE id=?")
        .bind(&id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        row.get::<String, _>("edited_content"),
        "Alpha local\nBeta\nGamma\nDelta remote\n"
    );
    let outbound = next_outbox(&pool, None).await.unwrap().unwrap();
    let resolved: Vec<String> =
        serde_json::from_str(&outbound.get::<String, _>("resolved_revisions")).unwrap();
    assert_eq!(resolved, vec![remote_revision.clone()]);
    assert_eq!(
        outbound.get::<Option<String>, _>("parent_revision"),
        Some(local_revision)
    );
    assert_eq!(
        query("SELECT resolved FROM account_sync_conflicts WHERE id=?")
            .bind(remote_revision)
            .fetch_one(&pool)
            .await
            .unwrap()
            .get::<i64, _>("resolved"),
        1
    );
    assert_eq!(
        local["row"]["edited_content"],
        "Alpha local\nBeta\nGamma\nDelta\n"
    );
}
fn change(s: &Session, key: &[u8; 32], id: &str, parent: Option<String>, row: Value) -> Change {
    let op = uuid::Uuid::new_v4().to_string();
    let body = json!({"v":1,"operation_id":op,"parent_revision":parent,"deleted":false,"table":"notes","row":row});
    Change {
        sequence: 1,
        resolved_revisions: Vec::new(),
        object_id: id.into(),
        revision: uuid::Uuid::new_v4().to_string(),
        parent_revision: parent,
        kind: "note".into(),
        ciphertext: crypto::seal(
            key,
            &aad(s, "note", id),
            &serde_json::to_vec(&body).unwrap(),
        )
        .unwrap(),
        deleted: false,
        operation_id: Some(op),
    }
}
#[tokio::test]
async fn portable_assistant_snapshot_is_journaled_and_applied_without_execution() {
    let pool = database().await;
    let definition = crate::assistants::save(
        &pool,
        crate::assistants::AssistantDefinition {
            name: "Writer".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let task = uuid::Uuid::new_v4().to_string();
    query("INSERT INTO agent_tasks(id,title,prompt,status,safety_profile,created_at,updated_at) VALUES(?,'Writer','Hello','running','custom_assistant','now','now')").bind(&task).execute(&pool).await.unwrap();
    let reference_id = uuid::Uuid::new_v4().to_string();
    let snapshot = json!({"definition":definition,"references":[{"id":reference_id,"assistant_id":definition.id,"name":"Cover","format":"png","text":"","status":"ready","error":null,"note_id":null,"file_name":format!("{reference_id}.png"),"created_at":"now","updated_at":"now"}]});
    query("INSERT INTO assistant_conversations(task_id,assistant_id,snapshot_json,created_at) VALUES(?,?,?,'now')").bind(&task).bind(&definition.id).bind(snapshot.to_string()).execute(&pool).await.unwrap();
    let body: String =
        query("SELECT body FROM account_sync_outbox WHERE object_id=? ORDER BY rowid DESC LIMIT 1")
            .bind(&task)
            .fetch_one(&pool)
            .await
            .unwrap()
            .get("body");
    let body: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        body["table"], "assistant_conversations",
        "old clients must reject this unknown codec rather than drop permissions"
    );
    assert_eq!(body["assistant_snapshot"], snapshot);
    let destination = database().await;
    let c = Change {
        sequence: 1,
        resolved_revisions: vec![],
        object_id: task.clone(),
        revision: uuid::Uuid::new_v4().to_string(),
        parent_revision: None,
        kind: "conversation".into(),
        ciphertext: String::new(),
        deleted: false,
        operation_id: Some(uuid::Uuid::new_v4().to_string()),
    };
    let mut tx = destination.begin().await.unwrap();
    assert!(apply(&mut tx, &c, &body).await.unwrap());
    tx.commit().await.unwrap();
    let actual = crate::assistants::runtime::snapshot_for_task(&destination, &task)
        .await
        .unwrap()
        .unwrap();
    assert!(!actual.definition.allow_notes && !actual.definition.allow_memory);
    assert_eq!(actual.definition.name, "Writer");
    let row = query("SELECT status,safety_profile FROM agent_tasks WHERE id=?")
        .bind(task)
        .fetch_one(&destination)
        .await
        .unwrap();
    assert_eq!(row.get::<String, _>("status"), "completed");
    assert_eq!(row.get::<String, _>("safety_profile"), "custom_assistant");
    // A conversation's images still transfer after deleting its original
    // profile: the snapshot itself owns the authenticated file dependency.
    let manifest_id = uuid::Uuid::new_v4().to_string();
    let manifest = Change {
        object_id: manifest_id.clone(),
        kind: "artifact".into(),
        ..c
    };
    let body = json!({"table":"account_file_manifests","row":{"id":manifest_id,"artifact_id":reference_id,"bytes":10,"format":"png","chunks_json":"[]","created_at":"now","source_kind":"assistant"}});
    let mut tx = destination.begin().await.unwrap();
    assert!(apply(&mut tx, &manifest, &body).await.unwrap());
    tx.commit().await.unwrap();
    assert_eq!(
        query("SELECT count(*) AS n FROM account_sync_outbox")
            .fetch_one(&destination)
            .await
            .unwrap()
            .get::<i64, _>("n"),
        0
    );
}
#[tokio::test]
async fn oversized_object_is_retained_and_reported_before_network() {
    let pool = database().await;
    let id = uuid::Uuid::new_v4().to_string();
    query("INSERT INTO notes(id,title,created_at,updated_at) VALUES(?,?,'now','now')")
        .bind(&id)
        .bind("x".repeat(800_000))
        .execute(&pool)
        .await
        .unwrap();
    let error = push_one(&pool, &session_fixture(), &[3; 32], None)
        .await
        .unwrap_err();
    assert_eq!(error.code, "sync_object_too_large");
    let row = query("SELECT ciphertext FROM account_sync_outbox WHERE object_id=?")
        .bind(id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(row.get::<String, _>("ciphertext").len() > 1024 * 1024);
}

#[tokio::test]
async fn blocked_outbox_operation_does_not_starve_other_objects_or_reorder_its_own() {
    let pool = database().await;
    let blocked = uuid::Uuid::new_v4().to_string();
    let independent = uuid::Uuid::new_v4().to_string();
    let mut conn = pool.acquire().await.unwrap();
    insert_note(&mut conn, &blocked, "First").await;
    insert_note(&mut conn, &independent, "Second").await;
    drop(conn);
    query("UPDATE notes SET title='First edit' WHERE id=?")
        .bind(&blocked)
        .execute(&pool)
        .await
        .unwrap();
    let first = next_outbox(&pool, None).await.unwrap().unwrap();
    assert_eq!(first.get::<String, _>("object_id"), blocked);
    record_issue(
        &pool,
        "outbox",
        &first.get::<String, _>("operation_id"),
        "sync_object_too_large",
    )
    .await
    .unwrap();
    let next = next_outbox(&pool, None).await.unwrap().unwrap();
    assert_eq!(next.get::<String, _>("object_id"), independent);
    let visible = issues(&pool).await.unwrap();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].label.as_deref(), Some("First edit"));
    query("DELETE FROM account_sync_outbox WHERE object_id=?")
        .bind(independent)
        .execute(&pool)
        .await
        .unwrap();
    assert!(next_outbox(&pool, None).await.unwrap().is_none());
}

#[tokio::test]
async fn retry_retires_only_a_never_sent_oversized_snapshot_with_a_newer_edit() {
    let pool = database().await;
    let id = uuid::Uuid::new_v4().to_string();
    let mut conn = pool.acquire().await.unwrap();
    insert_note(&mut conn, &id, "First").await;
    drop(conn);
    let old = next_outbox(&pool, None).await.unwrap().unwrap();
    let operation: String = old.get("operation_id");
    record_issue(&pool, "outbox", &operation, "sync_object_too_large")
        .await
        .unwrap();
    query("UPDATE notes SET title='Revised' WHERE id=?")
        .bind(&id)
        .execute(&pool)
        .await
        .unwrap();
    retry_issues(&pool).await.unwrap();
    assert!(issues(&pool).await.unwrap().is_empty());
    let next = next_outbox(&pool, None).await.unwrap().unwrap();
    assert_ne!(next.get::<String, _>("operation_id"), operation);
    assert_eq!(next.get::<String, _>("object_id"), id);
    assert_eq!(
        query("SELECT count(*) AS n FROM account_sync_outbox WHERE object_id=?")
            .bind(&id)
            .fetch_one(&pool)
            .await
            .unwrap()
            .get::<i64, _>("n"),
        1
    );
}

#[tokio::test]
async fn edit_and_outbox_are_atomic_and_disabled_sync_retains_edits() {
    let pool = database().await;
    let id = uuid::Uuid::new_v4().to_string();
    let mut tx = pool.begin().await.unwrap();
    insert_note(&mut tx, &id, "Local draft").await;
    tx.rollback().await.unwrap();
    assert_eq!(
        query("SELECT count(*) AS n FROM account_sync_outbox")
            .fetch_one(&pool)
            .await
            .unwrap()
            .get::<i64, _>("n"),
        0
    );
    let mut conn = pool.acquire().await.unwrap();
    insert_note(&mut conn, &id, "Private draft").await;
    drop(conn);
    let r = query("SELECT object_id,body,ciphertext FROM account_sync_outbox")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(r.get::<String, _>("object_id"), id);
    assert!(r.get::<String, _>("body").contains("Private draft"));
    assert!(r.get::<Option<String>, _>("ciphertext").is_none());
    query("UPDATE notes SET title='Changed while offline' WHERE id=?")
        .bind(&id)
        .execute(&pool)
        .await
        .unwrap();
    // The newer snapshot supersedes the unsent one: the edit is retained, once.
    let r = query("SELECT body FROM account_sync_outbox")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(r.len(), 1);
    assert!(r[0]
        .get::<String, _>("body")
        .contains("Changed while offline"));
}
#[tokio::test]
async fn inbound_apply_does_not_echo_and_never_starts_processing() {
    let pool = database().await;
    let s = session_fixture();
    let key = crypto::random_key();
    let id = uuid::Uuid::new_v4().to_string();
    let c = change(
        &s,
        &key,
        &id,
        None,
        json!({"id":id,"title":"Remote work","processing_status":"transcribing","created_at":"now","updated_at":"now"}),
    );
    let body = verify(&s, &key, &c).unwrap();
    let mut tx = pool.begin().await.unwrap();
    assert!(apply(&mut tx, &c, &body).await.unwrap());
    tx.commit().await.unwrap();
    let r = query("SELECT title,processing_status FROM notes WHERE id=?")
        .bind(&id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(r.get::<String, _>("title"), "Remote work");
    assert_eq!(r.get::<String, _>("processing_status"), "ready");
    assert_eq!(
        query("SELECT count(*) AS n FROM account_sync_outbox")
            .fetch_one(&pool)
            .await
            .unwrap()
            .get::<i64, _>("n"),
        0
    );
}
#[test]
fn ciphertext_authenticates_account_object_kind_and_operation_metadata() {
    let s = session_fixture();
    let key = crypto::random_key();
    let id = uuid::Uuid::new_v4().to_string();
    let mut c = change(&s, &key, &id, None, json!({"id":id}));
    assert!(verify(&s, &key, &c).is_ok());
    c.parent_revision = Some(uuid::Uuid::new_v4().to_string());
    assert!(verify(&s, &key, &c).is_err());
    c.parent_revision = None;
    c.operation_id = Some(uuid::Uuid::new_v4().to_string());
    assert!(verify(&s, &key, &c).is_err());
    c.kind = "memory".into();
    assert!(verify(&s, &key, &c).is_err());
}
#[tokio::test]
async fn sibling_conflicts_are_preserved_without_replacing_local_content() {
    let pool = database().await;
    let s = session_fixture();
    let key = crypto::random_key();
    let id = uuid::Uuid::new_v4().to_string();
    let mut conn = pool.acquire().await.unwrap();
    insert_note(&mut conn, &id, "Local variant").await;
    drop(conn);
    let c = change(
        &s,
        &key,
        &id,
        None,
        json!({"id":id,"title":"Remote variant"}),
    );
    let mut tx = pool.begin().await.unwrap();
    preserve(&mut tx, &c).await.unwrap();
    preserve(&mut tx, &c).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        query("SELECT count(*) AS n FROM account_sync_conflicts")
            .fetch_one(&pool)
            .await
            .unwrap()
            .get::<i64, _>("n"),
        1
    );
    assert_eq!(
        query("SELECT title FROM notes WHERE id=?")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap()
            .get::<String, _>("title"),
        "Local variant"
    );
    let stored: String = query("SELECT ciphertext FROM account_sync_conflicts")
        .fetch_one(&pool)
        .await
        .unwrap()
        .get("ciphertext");
    assert!(!stored.contains("Remote variant"));
}
#[tokio::test]
async fn rolled_back_inbound_apply_cannot_suppress_future_local_edits() {
    let pool = database().await;
    let id = uuid::Uuid::new_v4().to_string();
    let mut tx = pool.begin().await.unwrap();
    query("UPDATE account_sync_control SET applying=1 WHERE id=1")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    let mut conn = pool.acquire().await.unwrap();
    insert_note(&mut conn, &id, "Survives interruption").await;
    drop(conn);
    assert_eq!(
        query("SELECT count(*) AS n FROM account_sync_outbox")
            .fetch_one(&pool)
            .await
            .unwrap()
            .get::<i64, _>("n"),
        1
    );
}
#[tokio::test]
async fn imported_unfinished_conversation_is_history_not_paid_work() {
    let pool = database().await;
    let s = session_fixture();
    let key = crypto::random_key();
    let id = uuid::Uuid::new_v4().to_string();
    let op = uuid::Uuid::new_v4().to_string();
    let body = json!({"v":1,"operation_id":op,"parent_revision":null,"deleted":false,"table":"agent_tasks","row":{"id":id,"title":"Conversation","prompt":"Continue","status":"running","safety_profile":"balanced","created_at":"now","updated_at":"now"}});
    let c = Change {
        sequence: 1,
        resolved_revisions: Vec::new(),
        object_id: id.clone(),
        revision: uuid::Uuid::new_v4().to_string(),
        parent_revision: None,
        kind: "conversation".into(),
        ciphertext: crypto::seal(
            &key,
            &aad(&s, "conversation", &id),
            &serde_json::to_vec(&body).unwrap(),
        )
        .unwrap(),
        deleted: false,
        operation_id: Some(op),
    };
    let mut tx = pool.begin().await.unwrap();
    assert!(apply(&mut tx, &c, &verify(&s, &key, &c).unwrap())
        .await
        .unwrap());
    tx.commit().await.unwrap();
    query("INSERT INTO agent_messages(id,task_id,role,content,created_at) VALUES(?,?,'user','Waiting for paid reply','now')").bind(uuid::Uuid::new_v4().to_string()).bind(&id).execute(&pool).await.unwrap();
    let repos = crate::db::repositories::Repositories::new(pool);
    assert!(repos.agent_tasks_awaiting_reply().await.unwrap().is_empty());
}
#[tokio::test]
async fn keeping_local_note_preserves_its_own_summary_in_encrypted_merge() {
    let pool = database().await;
    let s = session_fixture();
    let key = crypto::random_key();
    let id = uuid::Uuid::new_v4().to_string();
    let mut conn = pool.acquire().await.unwrap();
    insert_note(&mut conn, &id, "Local title").await;
    drop(conn);
    query("INSERT INTO note_summaries(note_id,status,short_summary,model,prompt_version,created_at,updated_at) VALUES(?,'ready','Local summary','model','v1','now','now')").bind(&id).execute(&pool).await.unwrap();
    query("DELETE FROM account_sync_outbox")
        .execute(&pool)
        .await
        .unwrap();
    query("INSERT INTO account_sync_heads(object_id,revision,kind) VALUES(?,?,'note')")
        .bind(&id)
        .bind(uuid::Uuid::new_v4().to_string())
        .execute(&pool)
        .await
        .unwrap();
    let mut c = change(
        &s,
        &key,
        &id,
        None,
        json!({"id":id,"title":"Remote title","created_at":"now","updated_at":"now"}),
    );
    let mut body = verify(&s, &key, &c).unwrap();
    body["summary"] = json!({"short_summary":"Remote summary"});
    c.ciphertext = crypto::seal(
        &key,
        &aad(&s, "note", &id),
        &serde_json::to_vec(&body).unwrap(),
    )
    .unwrap();
    let mut tx = pool.begin().await.unwrap();
    preserve(&mut tx, &c).await.unwrap();
    tx.commit().await.unwrap();
    resolve_in_store(&pool, &s, &key, &c.revision, "keep_local")
        .await
        .unwrap();
    let encrypted: String = query("SELECT ciphertext FROM account_sync_outbox WHERE object_id=?")
        .bind(&id)
        .fetch_one(&pool)
        .await
        .unwrap()
        .get("ciphertext");
    let clear = crypto::open(&key, &aad(&s, "note", &id), &encrypted).unwrap();
    let merged: Value = serde_json::from_slice(&clear).unwrap();
    assert_eq!(merged["row"]["title"], "Local title");
    assert_eq!(merged["summary"]["short_summary"], "Local summary");
    assert_eq!(merged["resolved_revisions"], json!([c.revision]));
}
#[tokio::test]
async fn usage_ignores_account_network_and_counts_only_inference_attempts() {
    let pool = database().await;
    query("UPDATE account_sync_control SET device_id='device-one' WHERE id=1")
        .execute(&pool)
        .await
        .unwrap();
    for (purpose, method) in [
        ("account sync", "POST"),
        ("models", "GET"),
        ("chat", "POST"),
    ] {
        query("INSERT INTO egress_ledger(at,host,purpose,method,request_bytes,response_bytes) VALUES('2026-09-14T12:00:00Z','carpe-diem.xyz',?,?,20,30)").bind(purpose).bind(method).execute(&pool).await.unwrap();
    }
    let row = query("SELECT request_count,request_bytes FROM account_usage")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(row.get::<i64, _>("request_count"), 1);
    assert_eq!(row.get::<i64, _>("request_bytes"), 20);
}
#[tokio::test]
async fn encrypted_input_cannot_write_unknown_columns_or_tables() {
    let pool = database().await;
    let s = session_fixture();
    let key = crypto::random_key();
    let id = uuid::Uuid::new_v4().to_string();
    let c = change(
        &s,
        &key,
        &id,
        None,
        json!({"id":id,"title":"x","created_at":"now","updated_at":"now","malicious_column":"x"}),
    );
    let body = verify(&s, &key, &c).unwrap();
    let mut tx = pool.begin().await.unwrap();
    assert!(apply(&mut tx, &c, &body).await.is_err());
}

async fn outbox_rows(pool: &SqlitePool, id: &str) -> Vec<sqlx_sqlite::SqliteRow> {
    query("SELECT * FROM account_sync_outbox WHERE object_id=? ORDER BY sequence")
        .bind(id)
        .fetch_all(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_local_only_or_empty_update_sends_nothing() {
    let pool = database().await;
    let id = uuid::Uuid::new_v4().to_string();
    query("INSERT INTO memories(id,text,created_at,updated_at) VALUES(?,'Likes tea','2026-07-01','2026-07-01')")
        .bind(&id)
        .execute(&pool)
        .await
        .unwrap();
    query("DELETE FROM account_sync_outbox")
        .execute(&pool)
        .await
        .unwrap();
    // The embedding backfill: a column that never travels.
    query("UPDATE memories SET embedding=x'00000000' WHERE id=?")
        .bind(&id)
        .execute(&pool)
        .await
        .unwrap();
    query("UPDATE memories SET text=text WHERE id=?")
        .bind(&id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(outbox_rows(&pool, &id).await.is_empty());
    query("UPDATE memories SET text='Likes green tea' WHERE id=?")
        .bind(&id)
        .execute(&pool)
        .await
        .unwrap();
    let rows = outbox_rows(&pool, &id).await;
    assert_eq!(rows.len(), 1);
    assert!(rows[0].get::<String, _>("body").contains("Likes green tea"));
}

#[tokio::test]
async fn checkpoints_leave_one_unsent_snapshot_but_never_drop_a_sealed_one() {
    let pool = database().await;
    let id = uuid::Uuid::new_v4().to_string();
    let mut conn = pool.acquire().await.unwrap();
    insert_note(&mut conn, &id, "Draft").await;
    drop(conn);
    for n in 0..10 {
        query("UPDATE notes SET title=? WHERE id=?")
            .bind(format!("Draft {n}"))
            .bind(&id)
            .execute(&pool)
            .await
            .unwrap();
    }
    let rows = outbox_rows(&pool, &id).await;
    assert_eq!(rows.len(), 1);
    assert!(rows[0].get::<String, _>("body").contains("Draft 9"));
    // Sealed: it may already be on the server under its operation id.
    query("UPDATE account_sync_outbox SET ciphertext='sealed' WHERE object_id=?")
        .bind(&id)
        .execute(&pool)
        .await
        .unwrap();
    // A resolution names the siblings someone acknowledged.
    query("UPDATE notes SET title='Resolved' WHERE id=?")
        .bind(&id)
        .execute(&pool)
        .await
        .unwrap();
    query("UPDATE account_sync_outbox SET resolved_revisions='[\"sibling\"]' WHERE object_id=? AND ciphertext IS NULL")
        .bind(&id)
        .execute(&pool)
        .await
        .unwrap();
    query("UPDATE notes SET title='After' WHERE id=?")
        .bind(&id)
        .execute(&pool)
        .await
        .unwrap();
    let rows = outbox_rows(&pool, &id).await;
    assert_eq!(rows.len(), 3);
    assert_eq!(
        rows[0].get::<Option<String>, _>("ciphertext").as_deref(),
        Some("sealed")
    );
    assert_eq!(
        rows[1].get::<String, _>("resolved_revisions"),
        "[\"sibling\"]"
    );
    assert!(rows[2].get::<String, _>("body").contains("After"));
}

#[tokio::test]
async fn outbox_compaction_keeps_the_last_unsent_snapshot_per_object() {
    let pool = database().await;
    let insert = |sequence: i64, object: &'static str, sealed: bool, resolved: &'static str| {
        let pool = pool.clone();
        async move {
            query("INSERT INTO account_sync_outbox(sequence,operation_id,object_id,kind,body,ciphertext,resolved_revisions) VALUES(?,?,?,'artifact','{}',?,?)")
                .bind(sequence)
                .bind(uuid::Uuid::new_v4().to_string())
                .bind(object)
                .bind(sealed.then_some("sealed"))
                .bind(resolved)
                .execute(&pool)
                .await
                .unwrap();
        }
    };
    insert(1, "a", true, "[]").await;
    insert(2, "a", false, "[]").await;
    insert(3, "a", false, "[\"r\"]").await;
    insert(4, "a", false, "[]").await;
    insert(5, "a", false, "[]").await;
    insert(6, "b", false, "[]").await;
    for statement in include_str!("../../migrations/036_outbox_compaction.sql")
        .split(';')
        .map(str::trim)
        .filter(|statement| !statement.is_empty())
    {
        query(statement).execute(&pool).await.unwrap();
    }
    let left: Vec<i64> = query("SELECT sequence FROM account_sync_outbox ORDER BY sequence")
        .fetch_all(&pool)
        .await
        .unwrap()
        .iter()
        .map(|row| row.get("sequence"))
        .collect();
    assert_eq!(left, vec![1, 3, 5, 6]);
}

#[tokio::test]
async fn an_identical_sibling_resolves_itself_and_a_different_one_waits() {
    let pool = database().await;
    let s = session_fixture();
    let key = [5; 32];
    let base_revision = uuid::Uuid::new_v4().to_string();
    let mut revisions = Vec::new();
    for title in ["Same", "Different"] {
        let id = uuid::Uuid::new_v4().to_string();
        let mut conn = pool.acquire().await.unwrap();
        insert_note(&mut conn, &id, title).await;
        drop(conn);
        let notes = table("notes").unwrap();
        let body = query(sqlx::sql_str::AssertSqlSafe(format!(
            "SELECT {} AS body FROM notes WHERE id=?",
            snapshot_body(notes, "notes.")
        )))
        .bind(&id)
        .fetch_one(&pool)
        .await
        .unwrap();
        let mut remote: Value = serde_json::from_str(&body.get::<String, _>("body")).unwrap();
        if title == "Different" {
            remote["row"]["title"] = json!("Edited elsewhere");
        }
        let operation = uuid::Uuid::new_v4().to_string();
        remote["v"] = json!(1);
        remote["operation_id"] = json!(operation);
        remote["parent_revision"] = json!(base_revision);
        remote["resolved_revisions"] = json!([]);
        remote["deleted"] = json!(false);
        let cipher = crypto::seal(
            &key,
            &aad(&s, "note", &id),
            &serde_json::to_vec(&remote).unwrap(),
        )
        .unwrap();
        let local_revision = uuid::Uuid::new_v4().to_string();
        query("INSERT INTO account_sync_heads(object_id,revision,kind) VALUES(?,?,'note')")
            .bind(&id)
            .bind(&local_revision)
            .execute(&pool)
            .await
            .unwrap();
        let remote_revision = uuid::Uuid::new_v4().to_string();
        query("INSERT INTO account_sync_conflicts(id,object_id,kind,ciphertext,parent_revision,operation_id,deleted,created_at) VALUES(?,?,'note',?,?,?,0,'now')")
            .bind(&remote_revision).bind(&id).bind(cipher).bind(&base_revision).bind(&operation).execute(&pool).await.unwrap();
        revisions.push(remote_revision);
    }
    query("DELETE FROM account_sync_outbox")
        .execute(&pool)
        .await
        .unwrap();
    auto_resolve_identical_conflicts(&pool, &s, &key).await;
    let resolved = |id: String| {
        let pool = pool.clone();
        async move {
            query("SELECT resolved FROM account_sync_conflicts WHERE id=?")
                .bind(id)
                .fetch_one(&pool)
                .await
                .unwrap()
                .get::<i64, _>("resolved")
        }
    };
    assert_eq!(resolved(revisions[0].clone()).await, 1);
    assert_eq!(resolved(revisions[1].clone()).await, 0);
    // The acknowledgement travels, so the other devices converge too.
    let outbound = next_outbox(&pool, None).await.unwrap().unwrap();
    let acknowledged: Vec<String> =
        serde_json::from_str(&outbound.get::<String, _>("resolved_revisions")).unwrap();
    assert_eq!(acknowledged, vec![revisions[0].clone()]);
}

// --- Remote deletions (ADR-0072) -------------------------------------------

/// A tombstone sealed the way another device seals its own delete: the
/// snapshot of the row it removed, with `deleted` set.
fn tombstone(
    s: &Session,
    key: &[u8; 32],
    table_name: &str,
    kind: &str,
    id: &str,
    parent: Option<String>,
    row: Value,
) -> Change {
    let op = uuid::Uuid::new_v4().to_string();
    let body = json!({"v":1,"operation_id":op,"parent_revision":parent,"deleted":true,"table":table_name,"row":row});
    Change {
        sequence: 1,
        resolved_revisions: Vec::new(),
        object_id: id.into(),
        revision: uuid::Uuid::now_v7().to_string(),
        parent_revision: parent,
        kind: kind.into(),
        ciphertext: crypto::seal(key, &aad(s, kind, id), &serde_json::to_vec(&body).unwrap())
            .unwrap(),
        deleted: true,
        operation_id: Some(op),
    }
}
async fn set_head(pool: &SqlitePool, id: &str, revision: &str, kind: &str) {
    query("INSERT INTO account_sync_heads(object_id,revision,kind) VALUES(?,?,?) ON CONFLICT(object_id) DO UPDATE SET revision=excluded.revision")
        .bind(id).bind(revision).bind(kind).execute(pool).await.unwrap();
}
async fn count(pool: &SqlitePool, sql: &str, id: &str) -> i64 {
    query(sqlx::sql_str::AssertSqlSafe(sql))
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
        .get::<i64, _>("n")
}
async fn insert_note_with_recording(pool: &SqlitePool, id: &str) -> (String, String) {
    let mut conn = pool.acquire().await.unwrap();
    insert_note(&mut conn, id, "Deleted elsewhere").await;
    drop(conn);
    let session = uuid::Uuid::new_v4().to_string();
    let artifact = uuid::Uuid::new_v4().to_string();
    query("INSERT INTO recording_sessions(id,note_id,status,started_at) VALUES(?,?,'completed','now')")
        .bind(&session).bind(id).execute(pool).await.unwrap();
    query("INSERT INTO audio_artifacts(id,note_id,recording_session_id,path,format,duration_ms,size_bytes,checksum,created_at) VALUES(?,?,?,'synced/take.audio','wav',1000,10,'sum','now')")
        .bind(&artifact).bind(id).bind(&session).execute(pool).await.unwrap();
    query("INSERT INTO transcripts(id,note_id,audio_artifact_id,text,provider,status,created_at,updated_at) VALUES(?,?,?,'Words','test','completed','now','now')")
        .bind(uuid::Uuid::new_v4().to_string()).bind(id).bind(&artifact).execute(pool).await.unwrap();
    query("DELETE FROM account_sync_outbox")
        .execute(pool)
        .await
        .unwrap();
    (session, artifact)
}
#[tokio::test]
async fn a_clean_remote_deletion_removes_the_note_and_its_children_without_a_card() {
    let pool = database().await;
    let s = session_fixture();
    let key = crypto::random_key();
    let id = uuid::Uuid::new_v4().to_string();
    let (_session, artifact) = insert_note_with_recording(&pool, &id).await;
    let head = uuid::Uuid::now_v7().to_string();
    set_head(&pool, &id, &head, "note").await;
    set_head(
        &pool,
        &artifact,
        &uuid::Uuid::now_v7().to_string(),
        "artifact",
    )
    .await;
    let c = tombstone(&s, &key, "notes", "note", &id, Some(head), json!({"id":id}));
    let mut tx = pool.begin().await.unwrap();
    assert!(apply(&mut tx, &c, &verify(&s, &key, &c).unwrap())
        .await
        .unwrap());
    head_and_applied(&mut tx, &c).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        count(&pool, "SELECT count(*) AS n FROM notes WHERE id=?", &id).await,
        0
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) AS n FROM transcripts WHERE note_id=?",
            &id
        )
        .await,
        0
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) AS n FROM audio_artifacts WHERE note_id=?",
            &id
        )
        .await,
        0
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) AS n FROM account_sync_conflicts WHERE object_id=?",
            &id
        )
        .await,
        0
    );
    // The apply ran under `applying=1`: nothing echoes back to the service.
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) AS n FROM account_sync_outbox WHERE object_id=?",
            &id
        )
        .await,
        0
    );
    // The recording file is left for the lane that knows the directories.
    assert_eq!(count(&pool, "SELECT count(*) AS n FROM account_sync_removed_files WHERE lane='recording' AND path=?", "synced/take.audio").await, 1);
    let head: String = query("SELECT revision FROM account_sync_heads WHERE object_id=?")
        .bind(&id)
        .fetch_one(&pool)
        .await
        .unwrap()
        .get("revision");
    assert_eq!(head, c.revision);
}
#[tokio::test]
async fn a_remote_deletion_over_a_child_revised_since_is_kept_for_review() {
    let pool = database().await;
    let s = session_fixture();
    let key = crypto::random_key();
    let id = uuid::Uuid::new_v4().to_string();
    let (_session, artifact) = insert_note_with_recording(&pool, &id).await;
    let head = uuid::Uuid::now_v7().to_string();
    set_head(&pool, &id, &head, "note").await;
    let c = tombstone(&s, &key, "notes", "note", &id, Some(head), json!({"id":id}));
    // A third device revised the recording after the deletion was decided.
    set_head(
        &pool,
        &artifact,
        &uuid::Uuid::now_v7().to_string(),
        "artifact",
    )
    .await;
    let mut tx = pool.begin().await.unwrap();
    assert!(apply(&mut tx, &c, &verify(&s, &key, &c).unwrap())
        .await
        .unwrap());
    tx.commit().await.unwrap();
    assert_eq!(
        count(&pool, "SELECT count(*) AS n FROM notes WHERE id=?", &id).await,
        1
    );
    assert_eq!(count(&pool, "SELECT count(*) AS n FROM account_sync_conflicts WHERE object_id=? AND deleted=1 AND resolved=0", &id).await, 1);
}
#[tokio::test]
async fn a_remote_deletion_over_an_unsent_child_edit_is_kept_for_review() {
    let pool = database().await;
    let s = session_fixture();
    let key = crypto::random_key();
    let id = uuid::Uuid::new_v4().to_string();
    let _ = insert_note_with_recording(&pool, &id).await;
    let head = uuid::Uuid::now_v7().to_string();
    set_head(&pool, &id, &head, "note").await;
    // Editing the transcript here queues it; the sync triggers are live.
    query("UPDATE transcripts SET text='Corrected here' WHERE note_id=?")
        .bind(&id)
        .execute(&pool)
        .await
        .unwrap();
    let c = tombstone(&s, &key, "notes", "note", &id, Some(head), json!({"id":id}));
    let mut tx = pool.begin().await.unwrap();
    assert!(apply(&mut tx, &c, &verify(&s, &key, &c).unwrap())
        .await
        .unwrap());
    tx.commit().await.unwrap();
    assert_eq!(
        count(&pool, "SELECT count(*) AS n FROM notes WHERE id=?", &id).await,
        1
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) AS n FROM account_sync_conflicts WHERE object_id=? AND deleted=1",
            &id
        )
        .await,
        1
    );
}
#[tokio::test]
async fn a_tombstone_for_an_object_this_device_never_held_leaves_no_card() {
    let pool = database().await;
    let s = session_fixture();
    let key = crypto::random_key();
    let id = uuid::Uuid::new_v4().to_string();
    let c = tombstone(&s, &key, "memories", "memory", &id, None, json!({"id":id}));
    let mut tx = pool.begin().await.unwrap();
    assert!(apply(&mut tx, &c, &verify(&s, &key, &c).unwrap())
        .await
        .unwrap());
    head_and_applied(&mut tx, &c).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) AS n FROM account_sync_conflicts WHERE object_id=?",
            &id
        )
        .await,
        0
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) AS n FROM account_sync_heads WHERE object_id=?",
            &id
        )
        .await,
        1
    );
}
#[tokio::test]
async fn a_tombstone_for_a_transcript_whose_note_is_already_gone_still_applies() {
    let pool = database().await;
    let s = session_fixture();
    let key = crypto::random_key();
    let id = uuid::Uuid::new_v4().to_string();
    let note = uuid::Uuid::new_v4().to_string();
    let c = tombstone(
        &s,
        &key,
        "transcripts",
        "transcript",
        &id,
        None,
        json!({"id":id,"note_id":note}),
    );
    let mut tx = pool.begin().await.unwrap();
    // Before, the missing parent note parked this row in the inbox forever.
    assert!(apply(&mut tx, &c, &verify(&s, &key, &c).unwrap())
        .await
        .unwrap());
    tx.commit().await.unwrap();
}
/// A card for a deletion whose tombstone is already this device's head: the
/// shape every card took before ADR-0072, and the shape a full replay after a
/// reconnection leaves behind (upsert, then tombstone, both applied).
async fn card_with_tombstone_as_head(
    pool: &SqlitePool,
    s: &Session,
    key: &[u8; 32],
    id: &str,
) -> Change {
    let mut conn = pool.acquire().await.unwrap();
    insert_note(&mut conn, id, "Resurrected by a replay").await;
    drop(conn);
    query("DELETE FROM account_sync_outbox")
        .execute(pool)
        .await
        .unwrap();
    let parent = uuid::Uuid::now_v7().to_string();
    let c = tombstone(s, key, "notes", "note", id, Some(parent), json!({"id":id}));
    let mut tx = pool.begin().await.unwrap();
    preserve(&mut tx, &c).await.unwrap();
    head_and_applied(&mut tx, &c).await.unwrap();
    tx.commit().await.unwrap();
    c
}
#[tokio::test]
async fn accepting_a_deletion_whose_tombstone_is_head_removes_locally_and_sends_nothing() {
    let pool = database().await;
    let s = session_fixture();
    let key = crypto::random_key();
    let id = uuid::Uuid::new_v4().to_string();
    let c = card_with_tombstone_as_head(&pool, &s, &key, &id).await;
    resolve_in_store(&pool, &s, &key, &c.revision, "use_remote")
        .await
        .unwrap();
    assert_eq!(
        count(&pool, "SELECT count(*) AS n FROM notes WHERE id=?", &id).await,
        0
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) AS n FROM account_sync_conflicts WHERE object_id=? AND resolved=0",
            &id
        )
        .await,
        0
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) AS n FROM account_sync_outbox WHERE object_id=?",
            &id
        )
        .await,
        0
    );
}
#[tokio::test]
async fn keeping_a_local_version_that_no_longer_exists_sends_nothing_either() {
    let pool = database().await;
    let s = session_fixture();
    let key = crypto::random_key();
    let id = uuid::Uuid::new_v4().to_string();
    let c = card_with_tombstone_as_head(&pool, &s, &key, &id).await;
    query("UPDATE account_sync_control SET applying=1 WHERE id=1")
        .execute(&pool)
        .await
        .unwrap();
    query("DELETE FROM notes WHERE id=?")
        .bind(&id)
        .execute(&pool)
        .await
        .unwrap();
    query("UPDATE account_sync_control SET applying=0 WHERE id=1")
        .execute(&pool)
        .await
        .unwrap();
    resolve_in_store(&pool, &s, &key, &c.revision, "keep_local")
        .await
        .unwrap();
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) AS n FROM account_sync_conflicts WHERE object_id=? AND resolved=0",
            &id
        )
        .await,
        0
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) AS n FROM account_sync_outbox WHERE object_id=?",
            &id
        )
        .await,
        0
    );
}
#[tokio::test]
async fn keeping_a_local_version_that_exists_still_restores_it_everywhere() {
    let pool = database().await;
    let s = session_fixture();
    let key = crypto::random_key();
    let id = uuid::Uuid::new_v4().to_string();
    let c = card_with_tombstone_as_head(&pool, &s, &key, &id).await;
    resolve_in_store(&pool, &s, &key, &c.revision, "keep_local")
        .await
        .unwrap();
    assert_eq!(
        count(&pool, "SELECT count(*) AS n FROM notes WHERE id=?", &id).await,
        1
    );
    let outbound = next_outbox(&pool, None).await.unwrap().unwrap();
    assert_eq!(outbound.get::<i64, _>("deleted"), 0);
    assert_eq!(
        outbound.get::<Option<String>, _>("parent_revision"),
        Some(c.revision)
    );
}
#[tokio::test]
async fn settling_clean_deletion_cards_removes_rows_and_sends_nothing() {
    let pool = database().await;
    let s = session_fixture();
    let key = crypto::random_key();
    let clean = uuid::Uuid::new_v4().to_string();
    let divergent = uuid::Uuid::new_v4().to_string();
    let _ = card_with_tombstone_as_head(&pool, &s, &key, &clean).await;
    let c = card_with_tombstone_as_head(&pool, &s, &key, &divergent).await;
    // A live local head is a real disagreement, and stays for a person.
    set_head(&pool, &divergent, &uuid::Uuid::now_v7().to_string(), "note").await;
    settle_clean_deletions(&pool, &s, &key).await.unwrap();
    assert_eq!(
        count(&pool, "SELECT count(*) AS n FROM notes WHERE id=?", &clean).await,
        0
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) AS n FROM account_sync_conflicts WHERE object_id=? AND resolved=0",
            &clean
        )
        .await,
        0
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) AS n FROM notes WHERE id=?",
            &divergent
        )
        .await,
        1
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) AS n FROM account_sync_conflicts WHERE object_id=? AND resolved=0",
            &divergent
        )
        .await,
        1
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) AS n FROM account_sync_outbox WHERE object_id=?",
            &c.object_id
        )
        .await,
        0
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) AS n FROM account_sync_outbox WHERE object_id=?",
            &clean
        )
        .await,
        0
    );
}
#[tokio::test]
async fn a_chunk_the_service_would_not_serve_steps_aside_and_comes_back_later() {
    let pool = database().await;
    assert!(isolatable_file_error("sync_storage_limited"));
    assert!(isolatable_file_error("sync_blob_missing"));
    assert!(isolatable_file_error("account_network"));
    assert!(!isolatable_file_error("vault_locked"));
    let manifest = uuid::Uuid::new_v4().to_string();
    record_issue(&pool, "download", &manifest, "sync_storage_limited")
        .await
        .unwrap();
    query("INSERT INTO account_file_manifests(id,artifact_id,bytes,format,chunks_json,created_at) VALUES(?,?,1,'wav','[]','now')")
        .bind(&manifest).bind(uuid::Uuid::new_v4().to_string()).execute(&pool).await.unwrap();
    reconcile_issues(&pool).await.unwrap();
    assert_eq!(issue_count(&pool).await.unwrap(), 1);
    query("UPDATE account_sync_issues SET created_at=? WHERE item_id=?")
        .bind((chrono::Utc::now() - chrono::Duration::minutes(11)).to_rfc3339())
        .bind(&manifest)
        .execute(&pool)
        .await
        .unwrap();
    reconcile_issues(&pool).await.unwrap();
    assert_eq!(issue_count(&pool).await.unwrap(), 0);
}

/// The gallery's organisation travels (ADR-0073): a mark leaves as an
/// artifact, a collection as a folder, and one received from another device
/// lands without being sent back.
#[tokio::test]
async fn gallery_marks_and_collections_travel_and_arrive_without_echo() {
    let pool = database().await;
    let album = crate::studio_library::save_collection(&pool, None, "Storyboard")
        .await
        .unwrap();
    let clip = "0192f1a0-7c3e-7d4b-9a10-2f9f5b8e4c11";
    crate::studio_library::mark(
        &pool,
        serde_json::from_value(
            json!({ "ids": [format!("{clip}.mp4")], "favorite": true, "collectionId": album.id }),
        )
        .unwrap(),
    )
    .await
    .unwrap();
    let collection_rows = outbox_rows(&pool, &album.id).await;
    assert_eq!(collection_rows.len(), 1);
    assert_eq!(collection_rows[0].get::<String, _>("kind"), "folder");
    // The mark travels under its own id, never the file's: the file's record
    // (`account_studio_files`) is an object of the same kind under the stem,
    // and the outbox keeps one unsent row per object.
    query(
        "INSERT INTO account_studio_files(id,file_name,format,bytes,created_at) VALUES(?,?,?,?,?)",
    )
    .bind(clip)
    .bind(format!("{clip}.mp4"))
    .bind("mp4")
    .bind(10)
    .bind("now")
    .execute(&pool)
    .await
    .unwrap();
    let file_rows = outbox_rows(&pool, clip).await;
    assert_eq!(file_rows.len(), 1);
    let file_body: Value = serde_json::from_str(&file_rows[0].get::<String, _>("body")).unwrap();
    assert_eq!(file_body["table"], "account_studio_files");
    let mark_object = crate::studio_library::mark_id(clip);
    assert_ne!(mark_object, clip);
    let mark_rows = outbox_rows(&pool, &mark_object).await;
    assert!(!mark_rows.is_empty());
    assert_eq!(mark_rows[0].get::<String, _>("kind"), "artifact");
    let body: Value =
        serde_json::from_str(&mark_rows.last().unwrap().get::<String, _>("body")).unwrap();
    assert_eq!(body["table"], "studio_marks");
    assert_eq!(body["row"]["file_id"], clip);
    assert_eq!(body["row"]["favorite"], 1);
    assert_eq!(body["row"]["collection_id"], album.id.as_str());

    // One arriving from another device.
    let s = session_fixture();
    let key = crypto::random_key();
    let other_file = "0192f1a0-7c3e-7d4b-9a10-2f9f5b8e4c99";
    let other = crate::studio_library::mark_id(other_file);
    let op = uuid::Uuid::new_v4().to_string();
    let payload = json!({"v":1,"operation_id":op,"parent_revision":null,"deleted":false,"table":"studio_marks","row":{"id":other,"file_id":other_file,"collection_id":null,"favorite":0,"hidden":1,"updated_at":"now"}});
    let c = Change {
        sequence: 1,
        resolved_revisions: Vec::new(),
        object_id: other.clone(),
        revision: uuid::Uuid::new_v4().to_string(),
        parent_revision: None,
        kind: "artifact".into(),
        ciphertext: crypto::seal(
            &key,
            &aad(&s, "artifact", &other),
            &serde_json::to_vec(&payload).unwrap(),
        )
        .unwrap(),
        deleted: false,
        operation_id: Some(op),
    };
    let body = verify(&s, &key, &c).unwrap();
    let mut tx = pool.begin().await.unwrap();
    assert!(apply(&mut tx, &c, &body).await.unwrap());
    tx.commit().await.unwrap();
    let library = crate::studio_library::list(&pool).await.unwrap();
    assert!(library
        .marks
        .iter()
        .any(|mark| mark.file_id == other_file && mark.hidden));
    assert!(outbox_rows(&pool, &other).await.is_empty());
}

/// Deleting a gallery file here removes it everywhere, and nothing brings it
/// back: its record and manifest are tombstoned, and a download of it under
/// way is dropped.
#[tokio::test]
async fn deleting_a_gallery_file_tombstones_its_record_and_manifest_and_cancels_downloads() {
    let pool = database().await;
    let clip = "0192f1a0-7c3e-7d4b-9a10-2f9f5b8e4c11";
    query(
        "INSERT INTO account_studio_files(id,file_name,format,bytes,created_at) VALUES(?,?,?,?,?)",
    )
    .bind(clip)
    .bind(format!("{clip}.mp4"))
    .bind("mp4")
    .bind(10)
    .bind("now")
    .execute(&pool)
    .await
    .unwrap();
    let manifest = uuid::Uuid::new_v4().to_string();
    query("INSERT INTO account_file_manifests(id,artifact_id,bytes,format,chunks_json,created_at,source_kind) VALUES(?,?,?,?,?,?,'studio')")
        .bind(&manifest).bind(clip).bind(10).bind("mp4").bind("[]").bind("now")
        .execute(&pool).await.unwrap();
    query("INSERT INTO account_file_downloads(manifest_id,next_chunk,completed) VALUES(?,0,0)")
        .bind(&manifest)
        .execute(&pool)
        .await
        .unwrap();
    crate::studio_library::mark(
        &pool,
        serde_json::from_value(json!({ "ids": [format!("{clip}.mp4")], "favorite": true }))
            .unwrap(),
    )
    .await
    .unwrap();

    crate::studio_library::forget_in(&pool, clip).await.unwrap();

    for (table, column) in [
        ("account_studio_files", "id"),
        ("account_file_manifests", "artifact_id"),
        ("studio_marks", "file_id"),
    ] {
        assert_eq!(
            count(
                &pool,
                &format!("SELECT count(*) AS n FROM {table} WHERE {column}=?"),
                clip
            )
            .await,
            0,
            "{table}"
        );
    }
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) AS n FROM account_file_downloads WHERE manifest_id=?",
            &manifest
        )
        .await,
        0
    );
    let file_tombstone = outbox_rows(&pool, clip).await;
    assert!(file_tombstone
        .iter()
        .any(|row| row.get::<i64, _>("deleted") == 1));
    let manifest_tombstone = outbox_rows(&pool, &manifest).await;
    assert!(manifest_tombstone
        .iter()
        .any(|row| row.get::<i64, _>("deleted") == 1));
}

// --- Rewritten conversation tails (ADR-0079) --------------------------------

/// Regenerating a reply deletes its row and editing a question updates one.
/// Both leave this device the way any other write does: the deletion as a
/// tombstone, the edit as a new snapshot, so the other devices converge on
/// the rewritten thread instead of keeping the reply that was replaced.
#[tokio::test]
async fn a_rewritten_conversation_tail_leaves_as_a_tombstone_and_an_edit() {
    use crate::domain::types::AgentMessageRole;
    let pool = database().await;
    let repos = crate::db::repositories::Repositories::new(pool.clone());
    let task = repos
        .create_agent_task("Question", None, Default::default(), None)
        .await
        .unwrap();
    let question = task.messages[0].id.clone();
    tokio::time::sleep(std::time::Duration::from_millis(3)).await;
    let reply = repos
        .add_agent_message(&task.id, AgentMessageRole::Assistant, "First answer")
        .await
        .unwrap();
    query("DELETE FROM account_sync_outbox")
        .execute(&pool)
        .await
        .unwrap();

    repos.rewind_to_last_user_message(&task.id).await.unwrap();
    assert_eq!(count(&pool, "SELECT count(*) AS n FROM account_sync_outbox WHERE object_id=? AND kind='conversation' AND deleted=1", &reply.id).await, 1);

    assert!(repos
        .rewrite_last_user_message(&task.id, &question, "Question, edited")
        .await
        .unwrap());
    let body: String =
        query("SELECT body FROM account_sync_outbox WHERE object_id=? AND deleted=0")
            .bind(&question)
            .fetch_one(&pool)
            .await
            .unwrap()
            .get("body");
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["row"]["content"],
        "Question, edited"
    );
}

/// The other end: a device that receives the tombstone of a regenerated
/// reply removes that message, and nothing else, without asking anyone.
#[tokio::test]
async fn a_reply_regenerated_elsewhere_disappears_here() {
    let pool = database().await;
    let s = session_fixture();
    let key = crypto::random_key();
    let task = uuid::Uuid::new_v4().to_string();
    let question = uuid::Uuid::new_v4().to_string();
    let reply = uuid::Uuid::new_v4().to_string();
    query("INSERT INTO agent_tasks(id,title,prompt,status,safety_profile,created_at,updated_at) VALUES(?,'Chat','Question','completed','autonomous_private','now','now')")
        .bind(&task).execute(&pool).await.unwrap();
    for (id, role, content) in [
        (&question, "user", "Question"),
        (&reply, "assistant", "Old answer"),
    ] {
        query(
            "INSERT INTO agent_messages(id,task_id,role,content,created_at) VALUES(?,?,?,?,'now')",
        )
        .bind(id)
        .bind(&task)
        .bind(role)
        .bind(content)
        .execute(&pool)
        .await
        .unwrap();
    }
    query("DELETE FROM account_sync_outbox")
        .execute(&pool)
        .await
        .unwrap();
    let head = uuid::Uuid::now_v7().to_string();
    set_head(&pool, &reply, &head, "conversation").await;
    let c = tombstone(
        &s,
        &key,
        "agent_messages",
        "conversation",
        &reply,
        Some(head),
        json!({"id":reply,"task_id":task}),
    );
    let mut tx = pool.begin().await.unwrap();
    assert!(apply(&mut tx, &c, &verify(&s, &key, &c).unwrap())
        .await
        .unwrap());
    head_and_applied(&mut tx, &c).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) AS n FROM agent_messages WHERE task_id=?",
            &task
        )
        .await,
        1
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) AS n FROM agent_messages WHERE id=?",
            &question
        )
        .await,
        1
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) AS n FROM account_sync_conflicts WHERE object_id=?",
            &reply
        )
        .await,
        0
    );
}

/// A chat's archive travels (ADR-0080): the desktop files a Hermes session,
/// the membership leaves under the conversation's task id every device knows,
/// and one arriving from the phone lands under that id, is found by the
/// desktop under its session id, and leaves again on a restore.
#[tokio::test]
async fn a_chat_archive_travels_under_the_conversation_id_both_ways() {
    let pool = database().await;
    query("INSERT INTO folders(id,name,created_at,updated_at) VALUES('archive','Archive','now','now')")
        .execute(&pool)
        .await
        .unwrap();
    let task = uuid::Uuid::new_v4().to_string();
    query("INSERT INTO agent_tasks(id,title,prompt,status,safety_profile,created_at,updated_at,hermes_session_id) VALUES(?,'T','P','completed','autonomous_private','now','now','h1')")
        .bind(&task)
        .execute(&pool)
        .await
        .unwrap();
    let repos = crate::db::repositories::Repositories::new(pool.clone());

    // Archived on the desktop, under the Hermes session id.
    repos
        .assign_session_to_folder("h1", "archive")
        .await
        .unwrap();
    let membership: (String, String) = {
        let row = query("SELECT id,session_id FROM account_session_folders WHERE deleted=0")
            .fetch_one(&pool)
            .await
            .unwrap();
        (row.get("id"), row.get("session_id"))
    };
    assert_eq!(membership.1, task, "the wire carries the conversation id");
    let rows = outbox_rows(&pool, &membership.0).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].get::<String, _>("kind"), "folder");
    let body: Value = serde_json::from_str(&rows[0].get::<String, _>("body")).unwrap();
    assert_eq!(body["table"], "account_session_folders");

    // Restored on the desktop: the same object leaves again, flagged.
    repos
        .remove_session_from_folder("h1", "archive")
        .await
        .unwrap();
    let flagged: i64 = query("SELECT deleted FROM account_session_folders WHERE id=?")
        .bind(&membership.0)
        .fetch_one(&pool)
        .await
        .unwrap()
        .get("deleted");
    assert_eq!(flagged, 1);

    // Archived on the phone and received here.
    let s = session_fixture();
    let key = crypto::random_key();
    let object = uuid::Uuid::new_v4().to_string();
    let receive = |deleted: i64| {
        let op = uuid::Uuid::new_v4().to_string();
        let payload = json!({"v":1,"operation_id":op,"parent_revision":null,"deleted":false,"table":"account_session_folders","row":{"id":object,"session_id":task,"folder_id":"archive","assigned_at":"now","deleted":deleted}});
        Change {
            sequence: 1,
            resolved_revisions: Vec::new(),
            object_id: object.clone(),
            revision: uuid::Uuid::new_v4().to_string(),
            parent_revision: None,
            kind: "folder".into(),
            ciphertext: crypto::seal(
                &key,
                &aad(&s, "folder", &object),
                &serde_json::to_vec(&payload).unwrap(),
            )
            .unwrap(),
            deleted: false,
            operation_id: Some(op),
        }
    };
    let archived = receive(0);
    let body = verify(&s, &key, &archived).unwrap();
    let mut tx = pool.begin().await.unwrap();
    assert!(apply(&mut tx, &archived, &body).await.unwrap());
    tx.commit().await.unwrap();
    let listed = repos.list_session_folders().await.unwrap();
    assert!(listed
        .iter()
        .any(|row| row.session_id == "h1" && row.folder_id == "archive"));
    assert!(outbox_rows(&pool, &object).await.is_empty(), "no echo");

    let restored = receive(1);
    let body = verify(&s, &key, &restored).unwrap();
    let mut tx = pool.begin().await.unwrap();
    assert!(apply(&mut tx, &restored, &body).await.unwrap());
    tx.commit().await.unwrap();
    assert!(repos.list_session_folders().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_chat_deleted_elsewhere_takes_its_reply_ratings_here() {
    let pool = database().await;
    let task = uuid::Uuid::new_v4().to_string();
    query("INSERT INTO agent_tasks(id,title,prompt,status,safety_profile,created_at,updated_at) VALUES(?,'Chat','Question','completed','autonomous_private','now','now')")
        .bind(&task).execute(&pool).await.unwrap();
    crate::reply_ratings::set_rating(
        &pool,
        &crate::reply_ratings::SetReplyRatingRequest {
            conversation_id: task.clone(),
            message_id: "reply".into(),
            rating: Some("up".into()),
            reason: None,
            note: None,
        },
    )
    .await
    .unwrap();

    let mut conn = pool.acquire().await.unwrap();
    delete_locally(&mut conn, "agent_tasks", &task)
        .await
        .unwrap();
    drop(conn);

    assert!(crate::reply_ratings::ratings_for(&pool, &task)
        .await
        .unwrap()
        .is_empty());
}

// --- Saved items (ADR-0088 addendum) ---------------------------------------

fn saved_link(url: &str, conversation: &str) -> crate::saved_items::SaveItemRequest {
    serde_json::from_value(json!({
        "kind": "link",
        "sourceKey": format!("link:{url}"),
        "title": "The docs",
        "payload": { "url": url, "domain": "example.com" },
        "conversationId": conversation,
    }))
    .unwrap()
}

/// A saved item sealed the way another device seals its own.
fn saved_item_change(
    s: &Session,
    key: &[u8; 32],
    row: Value,
    parent: Option<String>,
    deleted: bool,
) -> Change {
    let id = row["id"].as_str().unwrap().to_string();
    let op = uuid::Uuid::new_v4().to_string();
    let body = json!({"v":1,"operation_id":op,"parent_revision":parent,"deleted":deleted,"table":"saved_items","row":row});
    Change {
        sequence: 1,
        resolved_revisions: Vec::new(),
        object_id: id.clone(),
        revision: uuid::Uuid::now_v7().to_string(),
        parent_revision: parent,
        kind: "artifact".into(),
        ciphertext: crypto::seal(
            key,
            &aad(s, "artifact", &id),
            &serde_json::to_vec(&body).unwrap(),
        )
        .unwrap(),
        deleted,
        operation_id: Some(op),
    }
}

async fn apply_change(pool: &SqlitePool, s: &Session, key: &[u8; 32], c: &Change) {
    let body = verify(s, key, c).unwrap();
    let mut tx = pool.begin().await.unwrap();
    assert!(apply(&mut tx, c, &body).await.unwrap());
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn a_saved_item_leaves_under_the_id_of_what_was_saved_and_its_removal_as_a_tombstone() {
    let pool = database().await;
    let saved = crate::saved_items::save(&pool, &saved_link("https://example.com/a", "chat-1"))
        .await
        .unwrap();
    assert_eq!(
        saved.id,
        crate::saved_items::item_id("link:https://example.com/a")
    );
    let rows = outbox_rows(&pool, &saved.id).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].get::<String, _>("kind"), "artifact");
    let body: Value = serde_json::from_str(&rows[0].get::<String, _>("body")).unwrap();
    assert_eq!(body["table"], "saved_items");
    assert_eq!(body["row"]["source_key"], "link:https://example.com/a");
    assert_eq!(body["row"]["kind"], "link");
    assert!(body["row"]["payload"]
        .as_str()
        .unwrap()
        .contains("https://example.com/a"));

    // Saved and removed before anything was sent: the unsent row is rewritten
    // in place into the tombstone.
    crate::saved_items::remove(&pool, &saved.id).await.unwrap();
    let rows = outbox_rows(&pool, &saved.id).await;
    assert_eq!(rows.len(), 1);
    assert!(rows[0].get::<bool, _>("deleted"));
}

#[tokio::test]
async fn a_temporary_chats_saved_item_never_leaves_even_written_past_the_command() {
    let pool = database().await;
    let task = crate::temporary_chat::create(&pool, "a temporary chat", None)
        .await
        .unwrap();
    crate::temporary_chat::register_session(&pool, "temp-session")
        .await
        .unwrap();
    for conversation in [task.as_str(), "temp-session"] {
        let id = uuid::Uuid::new_v4().to_string();
        query("INSERT INTO saved_items(id,kind,source_key,title,payload,conversation_id,created_at) VALUES(?,'reply',?,'Kept','{}',?,'now')")
            .bind(&id)
            .bind(format!("reply:{conversation}:m1"))
            .bind(conversation)
            .execute(&pool)
            .await
            .unwrap();
        query("DELETE FROM saved_items WHERE id=?")
            .bind(&id)
            .execute(&pool)
            .await
            .unwrap();
        assert!(outbox_rows(&pool, &id).await.is_empty(), "{conversation}");
    }
}

#[tokio::test]
async fn a_saved_item_from_another_device_arrives_without_echo_and_its_tombstone_removes_it() {
    let pool = database().await;
    let s = session_fixture();
    let key = crypto::random_key();
    let source_key = "place:46.20440,6.14320:Café du Marché";
    let id = crate::saved_items::item_id(source_key);
    // This device saved the same place under a random id, as builds before
    // derived ids did: the arrival takes its place instead of being refused.
    query("INSERT INTO saved_items(id,kind,source_key,title,payload,created_at) VALUES('legacy','place',?,'Café','{}','earlier')")
        .bind(source_key)
        .execute(&pool)
        .await
        .unwrap();
    query("DELETE FROM account_sync_outbox")
        .execute(&pool)
        .await
        .unwrap();
    let row = json!({"id":id,"kind":"place","source_key":source_key,"title":"Café du Marché","payload":"{\"lat\":46.2044,\"lng\":6.1432}","conversation_id":"chat-9","created_at":"2026-10-08T09:00:00Z"});
    let arrival = saved_item_change(&s, &key, row.clone(), None, false);
    apply_change(&pool, &s, &key, &arrival).await;

    let items = crate::saved_items::list(&pool).await.unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, id);
    assert_eq!(items[0].payload["lat"], 46.2044);
    assert!(outbox_rows(&pool, &id).await.is_empty());
    assert!(outbox_rows(&pool, "legacy").await.is_empty());

    set_head(&pool, &id, &arrival.revision, "artifact").await;
    let removal = saved_item_change(&s, &key, row, Some(arrival.revision.clone()), true);
    apply_change(&pool, &s, &key, &removal).await;
    assert!(crate::saved_items::list(&pool).await.unwrap().is_empty());
    assert!(outbox_rows(&pool, &id).await.is_empty());
}

#[tokio::test]
async fn the_same_item_saved_on_two_devices_settles_without_review() {
    let pool = database().await;
    let s = session_fixture();
    let key = crypto::random_key();
    let saved = crate::saved_items::save(&pool, &saved_link("https://example.com/a", "chat-1"))
        .await
        .unwrap();
    query("DELETE FROM account_sync_outbox")
        .execute(&pool)
        .await
        .unwrap();
    // The other device saved it a minute later, from another chat, under
    // another title: one item all the same.
    let sibling = saved_item_change(
        &s,
        &key,
        json!({"id":saved.id,"kind":"link","source_key":saved.source_key,"title":"Docs","payload":"{\"url\":\"https://example.com/a\"}","conversation_id":"chat-2","created_at":"2026-10-08T09:01:00Z"}),
        None,
        false,
    );
    query("INSERT INTO account_sync_conflicts(id,object_id,kind,ciphertext,parent_revision,operation_id,deleted,created_at) VALUES(?,?,?,?,NULL,?,0,'now')")
        .bind(&sibling.revision)
        .bind(&sibling.object_id)
        .bind("artifact")
        .bind(&sibling.ciphertext)
        .bind(&sibling.operation_id)
        .execute(&pool)
        .await
        .unwrap();
    let row = query("SELECT * FROM account_sync_conflicts WHERE id=?")
        .bind(&sibling.revision)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(conflict_matches_local(&pool, &s, &key, &row).await.unwrap());
}

#[tokio::test]
async fn items_saved_before_the_account_was_bound_leave_when_sync_turns_on() {
    let pool = database().await;
    query("UPDATE account_sync_control SET account_id=NULL WHERE id=1")
        .execute(&pool)
        .await
        .unwrap();
    let saved = crate::saved_items::save(&pool, &saved_link("https://example.com/a", "chat-1"))
        .await
        .unwrap();
    assert!(outbox_rows(&pool, &saved.id).await.is_empty());
    query("UPDATE account_sync_control SET account_id='account-one' WHERE id=1")
        .execute(&pool)
        .await
        .unwrap();
    // An account that took its first inventory long ago.
    set_head(&pool, "earlier-object", "earlier-revision", "note").await;
    set_enabled(&pool, true).await.unwrap();
    let rows = outbox_rows(&pool, &saved.id).await;
    assert_eq!(rows.len(), 1);
    // Turning sync on again queues nothing twice.
    set_enabled(&pool, true).await.unwrap();
    assert_eq!(outbox_rows(&pool, &saved.id).await.len(), 1);
}

/// What a browser device writes (WP19, ADR-0096) is what the app applies: the
/// fixture is written by the web client's TypeScript sync writer
/// (`src/test/website-sync.test.ts`), sealed with WebCrypto, and must pass
/// this device's authentication and codec before it lands as ordinary rows.
#[tokio::test]
async fn a_browser_devices_writes_apply_as_ordinary_rows() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/web-client-objects-v1.json"
    ))
    .unwrap();
    let pool = database().await;
    let mut s = session_fixture();
    s.account.id = fixture["account"].as_str().unwrap().to_string();
    let key = crypto::decode_key(fixture["key"].as_str().unwrap()).unwrap();
    let mut tx = pool.begin().await.unwrap();
    for raw in fixture["changes"].as_array().unwrap() {
        let mut raw = raw.clone();
        raw.as_object_mut().unwrap().remove("device_id");
        let c: Change = serde_json::from_value(raw).unwrap();
        let body = verify(&s, &key, &c).expect("a browser's revision authenticates");
        assert!(apply(&mut tx, &c, &body).await.unwrap(), "{}", c.kind);
    }
    tx.commit().await.unwrap();
    let task = query("SELECT id,title,status,model FROM agent_tasks")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(task.get::<String, _>("title"), "From the browser");
    assert_eq!(task.get::<String, _>("status"), "completed");
    let task_id: String = task.get("id");
    let messages: Vec<String> =
        query("SELECT role FROM agent_messages WHERE task_id=? ORDER BY created_at,id")
            .bind(&task_id)
            .fetch_all(&pool)
            .await
            .unwrap()
            .iter()
            .map(|row| row.get("role"))
            .collect();
    assert_eq!(messages, ["user", "assistant"]);
    let note = query("SELECT title,edited_content FROM notes")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        note.get::<String, _>("edited_content"),
        "Written in a browser."
    );
    let memory: String = query("SELECT text FROM memories")
        .fetch_one(&pool)
        .await
        .unwrap()
        .get("text");
    assert_eq!(memory, "Writes from a browser.");
    let archived = query("SELECT 1 FROM session_folders sf JOIN folders f ON f.id=sf.folder_id WHERE sf.session_id=? AND f.name='Archive'")
        .bind(&task_id)
        .fetch_optional(&pool)
        .await
        .unwrap();
    assert!(
        archived.is_some(),
        "the archive travels as the app's folder membership"
    );
}

// ---- REAL numbers across SQLite versions (SQLite 3.46 -> 3.54, sqlx 0.9) ----
//
// SQLite 3.46 (the engine of 1.97.x) renders a REAL in `json_object` with
// fifteen significant digits (`0.1+0.2` -> `0.3`). SQLite 3.54 renders every
// digit (`0.30000000000000004`). The outbox body of a row with a REAL column
// therefore changes form for non-trivial values. These tests pin what that
// does and does not do between a 1.97.x device and a current one: nothing is
// sent twice, nothing echoes, and an identical row is still recognised.

/// A body as a 1.97.x device writes it (SQLite 3.46, fifteen digits, checked
/// against the 3.45 `json_object` of Python on the audit machine).
fn as_written_by_1_97(body: &Value) -> Value {
    fn walk(v: &Value) -> Value {
        match v {
            Value::Number(n) if n.is_f64() => {
                let f: f64 = format!("{:.14e}", n.as_f64().unwrap()).parse().unwrap();
                json!(f)
            }
            Value::Array(a) => Value::Array(a.iter().map(walk).collect()),
            Value::Object(o) => {
                Value::Object(o.iter().map(|(k, x)| (k.clone(), walk(x))).collect())
            }
            other => other.clone(),
        }
    }
    walk(body)
}

async fn health_device() -> SqlitePool {
    let pool = database().await;
    query("INSERT INTO health_metrics(metric,enabled,sync,updated_at) VALUES('weight',1,1,'now') ON CONFLICT(metric) DO UPDATE SET enabled=1,sync=1")
        .execute(&pool)
        .await
        .unwrap();
    pool
}

const HID: &str = "0b9d5a52-3f0e-4c7a-9a55-2b6e2a1c8d11";
const THIRD: f64 = 0.1 + 0.2;

async fn insert_weight(pool: &SqlitePool, id: &str, value: f64) {
    query("INSERT INTO health_days(id,metric,day,value,low,high,samples,source,updated_at) VALUES(?,'weight','2026-12-01',?,?,?,3,'test','2026-12-01T08:00:00Z')")
        .bind(id)
        .bind(value)
        .bind(value / 3.0)
        .bind(value * 3.0)
        .execute(pool)
        .await
        .unwrap();
}

fn health_change(s: &Session, key: &[u8; 32], row: Value, parent: Option<String>) -> Change {
    let id = row["id"].as_str().unwrap().to_string();
    let op = uuid::Uuid::new_v4().to_string();
    let body = json!({"v":1,"operation_id":op,"parent_revision":parent,"deleted":false,"table":"health_days","row":row});
    Change {
        sequence: 1,
        resolved_revisions: Vec::new(),
        object_id: id.clone(),
        revision: uuid::Uuid::now_v7().to_string(),
        parent_revision: parent,
        kind: "artifact".into(),
        ciphertext: crypto::seal(
            key,
            &aad(s, "artifact", &id),
            &serde_json::to_vec(&body).unwrap(),
        )
        .unwrap(),
        deleted: false,
        operation_id: Some(op),
    }
}

/// A REAL number a person's device holds, in the ranges a library really has
/// (credits, weights, durations, tiny and huge ones), from a fixed seed.
fn random_reals(count: usize) -> Vec<f64> {
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    (0..count)
        .map(|_| {
            let bits = next();
            let exponent = 1023 - 100 + (next() % 200);
            let sign = (next() & 1) << 63;
            f64::from_bits(sign | (exponent << 52) | (bits & 0x000F_FFFF_FFFF_FFFF))
        })
        .collect()
}

/// What a 1.97.x device writes and reads: fifteen significant digits.
fn at_fifteen(value: f64) -> f64 {
    format!("{value:.14e}").parse().unwrap()
}

/// The same, as SQLite rounds it: an exact tie (`1141824462465.625`) goes away
/// from zero, where Rust rounds it to even.
fn sqlite_fifteen(value: f64) -> f64 {
    let exact = format!("{value:.30e}");
    let mantissa: String = exact
        .split_once('e')
        .unwrap()
        .0
        .chars()
        .filter(char::is_ascii_digit)
        .collect();
    let tail = &mantissa[15..];
    if tail.starts_with('5') && tail[1..].chars().all(|c| c == '0') {
        at_fifteen(f64::from_bits(value.to_bits() + 1))
    } else {
        at_fifteen(value)
    }
}

/// While 1.97.x devices sync, a REAL leaves in the form they write
/// (`fifteen_digits_sql`): the same bytes, so the older device never sees a
/// body it holds as a conflict.
#[tokio::test]
async fn a_real_number_leaves_the_outbox_in_the_form_1_97_writes() {
    let pool = health_device().await;
    insert_weight(&pool, HID, THIRD).await;
    let rows = outbox_rows(&pool, HID).await;
    assert_eq!(rows.len(), 1);
    let text: String = rows[0].get("body");
    assert!(text.contains("\"value\":0.3,"), "{text}");
    let body: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        body["row"]["value"].as_f64().unwrap().to_bits(),
        0.3f64.to_bits()
    );
    assert_eq!(
        body["row"]["high"].as_f64().unwrap().to_bits(),
        at_fifteen(THIRD * 3.0).to_bits()
    );
    // A whole number stays a REAL, as both engines write it.
    query("INSERT INTO health_days(id,metric,day,value,low,high,samples,source,updated_at) VALUES('0b9d5a52-3f0e-4c7a-9a55-2b6e2a1c8d12','weight','2026-12-02',2.0,2.0,2.0,1,'test','2026-12-02T08:00:00Z')")
        .execute(&pool)
        .await
        .unwrap();
    let whole: String =
        outbox_rows(&pool, "0b9d5a52-3f0e-4c7a-9a55-2b6e2a1c8d12").await[0].get("body");
    assert!(whole.contains("\"value\":2.0,"), "{whole}");
}

/// 10 000 random REAL numbers and the worst-formed one, through the real
/// triggers and the real outbox: what leaves is, bit for bit, the number a
/// 1.97.x device writes and a current one reads back. `float_roundtrip` is
/// what makes the reading exact (without it `serde_json` is off by an ulp).
#[tokio::test]
async fn ten_thousand_real_numbers_cross_the_outbox_bit_for_bit() {
    let pool = health_device().await;
    let mut values = random_reals(10_000);
    values.push(0.210_000_000_000_000_02);
    values.push(3_859.577_166_952_984_5);
    query("INSERT INTO health_days(id,metric,day,value,low,high,samples,source,updated_at) VALUES(?,?,?,?,?,?,1,'test','2026-12-01T08:00:00Z')")
        .bind("seed")
        .bind("weight")
        .bind("seed")
        .bind(1.0)
        .bind(1.0)
        .bind(1.0)
        .execute(&pool)
        .await
        .unwrap();
    for (i, v) in values.iter().enumerate() {
        query("INSERT INTO health_days(id,metric,day,value,low,high,samples,source,updated_at) VALUES(?,?,?,?,?,?,1,'test','2026-12-01T08:00:00Z')")
            .bind(format!("id-{i}"))
            .bind("weight")
            .bind(format!("day-{i}"))
            .bind(*v)
            .bind(*v / 3.0)
            .bind(*v * 3.0)
            .execute(&pool)
            .await
            .unwrap();
    }
    for (i, v) in values.iter().enumerate() {
        let rows = outbox_rows(&pool, &format!("id-{i}")).await;
        assert_eq!(rows.len(), 1, "row {i}");
        let body: Value = serde_json::from_str(&rows[0].get::<String, _>("body")).unwrap();
        for (column, stored) in [("value", *v), ("low", *v / 3.0), ("high", *v * 3.0)] {
            assert_eq!(
                body["row"][column].as_f64().unwrap().to_bits(),
                sqlite_fifteen(stored).to_bits(),
                "row {i} {column} {stored:e}"
            );
        }
    }
    let tricky: Value = serde_json::from_str(
        &outbox_rows(&pool, &format!("id-{}", values.len() - 2)).await[0].get::<String, _>("body"),
    )
    .unwrap();
    assert_eq!(tricky["row"]["value"].as_f64().unwrap(), 0.21);
}

/// A REAL of 1e308 or more is not rounded to fifteen digits: the rounded text
/// would overflow to `inf` and `json()` would refuse it. It leaves with every
/// digit, bit for bit (pins the `abs < 1e308` guard of `fifteen_digits_sql`).
#[tokio::test]
async fn a_real_number_of_1e308_or_more_leaves_the_outbox_unrounded() {
    let pool = health_device().await;
    for (i, v) in [1e308_f64, 1.5e308, f64::MAX, -f64::MAX]
        .into_iter()
        .enumerate()
    {
        let id = format!("big-{i}");
        query("INSERT INTO health_days(id,metric,day,value,low,high,samples,source,updated_at) VALUES(?,?,?,?,?,?,1,'test','2026-12-04T08:00:00Z')")
            .bind(&id)
            .bind("weight")
            .bind(format!("big-day-{i}"))
            .bind(v)
            .bind(v)
            .bind(v)
            .execute(&pool)
            .await
            .unwrap();
        let rows = outbox_rows(&pool, &id).await;
        assert_eq!(rows.len(), 1, "{v:e}");
        let body: Value = serde_json::from_str(&rows[0].get::<String, _>("body")).unwrap();
        for column in ["value", "low", "high"] {
            assert_eq!(
                body["row"][column].as_f64().unwrap().to_bits(),
                v.to_bits(),
                "{column} {v:e}"
            );
        }
    }
}

/// The other direction: a body that carries every digit (what SQLite 3.54
/// writes on its own, and what a later version will send once no 1.97.x
/// device is left) is read back exactly.
#[tokio::test]
async fn every_digit_sqlite_writes_is_read_back_exactly() {
    let pool = database().await;
    let mut values = random_reals(10_000);
    values.extend([
        0.210_000_000_000_000_02,
        3_859.577_166_952_984_5,
        THIRD,
        5e-324,
        1e23,
    ]);
    for v in values {
        let text: String = query("SELECT json_object('x',?) AS j")
            .bind(v)
            .fetch_one(&pool)
            .await
            .unwrap()
            .get("j");
        let read: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(read["x"].as_f64().unwrap().to_bits(), v.to_bits(), "{text}");
    }
}

/// The exact shape of the fifteen-digit comparison, one assertion per way it
/// could be loosened or tightened.
#[test]
fn the_fifteen_digit_comparison_has_its_exact_shape() {
    let same = |a: Value, b: Value| same_content(&a, &b);
    // Fifteen digits, not thirteen and not sixteen: 14 and 15 digits tell
    // two numbers apart, the 16th does not.
    assert!(!same(json!({"x":1.0}), json!({"x":1.000_000_000_000_01})));
    assert!(!same(json!({"x":1.0}), json!({"x":1.000_000_000_000_1})));
    assert!(!same(json!({"x":1.5}), json!({"x":1.500_000_000_000_01})));
    assert!(same(json!({"x":1.0}), json!({"x":1.000_000_000_000_001})));
    assert!(same(json!({"x":THIRD}), json!({"x":0.3})));
    // A number inside an array is read the same way.
    assert!(same(json!({"x":[THIRD, 1.0]}), json!({"x":[0.3, 1.0]})));
    assert!(!same(json!({"x":[THIRD, 1.0]}), json!({"x":[0.31, 1.0]})));
    // And inside nested objects.
    assert!(same(
        json!({"a":{"b":[{"c":THIRD}]}}),
        json!({"a":{"b":[{"c":0.3}]}})
    ));
    // An integer is never rounded through a float: two ids beyond 2^53 differ.
    assert!(!same(
        json!({"x": 9_007_199_254_740_993_i64}),
        json!({"x": 9_007_199_254_740_992_i64})
    ));
    assert!(!same(
        json!({"x": 1_234_567_890_123_456_789_i64}),
        json!({"x": 1_234_567_890_123_456_790_i64})
    ));
    assert!(same(json!({"x": 7}), json!({"x": 7})));
    // The envelope never counts.
    assert!(same(
        json!({"v":1,"operation_id":"a","deleted":false,"x":1}),
        json!({"v":2,"operation_id":"b","deleted":false,"x":1})
    ));
}

/// A column the table does not have is refused with its own code, not with
/// whatever the SQL would have said, and never reaches a statement. A name
/// that only starts like a column, or differs by case, is not a column.
#[tokio::test]
async fn a_column_the_table_does_not_have_is_refused_with_its_code() {
    let pool = health_device().await;
    let s = session_fixture();
    let key = [3; 32];
    for hostile in [
        "VALUE",
        "Value",
        "value_extra",
        "valuex",
        "value) VALUES(1);--",
        "id ,x",
        "",
    ] {
        let mut row = json!({"id":HID,"metric":"weight","day":"2026-12-01","value":1.5});
        row[hostile] = json!(2.5);
        let change = health_change(&s, &key, row.clone(), None);
        let body = json!({"v":1,"table":"health_days","row":row});
        let mut tx = pool.begin().await.unwrap();
        let refused = apply(&mut tx, &change, &body).await.unwrap_err();
        assert_eq!(refused.code, "sync_format_invalid", "{hostile:?}");
        tx.rollback().await.unwrap();
        let held: i64 = query("SELECT count(*) AS n FROM health_days")
            .fetch_one(&pool)
            .await
            .unwrap()
            .get("n");
        assert_eq!(held, 0, "{hostile:?} reached the table");
    }
}

/// A row 1.97.x already sent, a trigger reinstalled by the new version, an
/// update that changes nothing: no second revision leaves.
#[tokio::test]
async fn updating_to_the_new_engine_resends_no_row_already_sent() {
    let pool = health_device().await;
    insert_weight(&pool, HID, THIRD).await;
    query("DELETE FROM account_sync_outbox")
        .execute(&pool)
        .await
        .unwrap();
    set_head(&pool, HID, &uuid::Uuid::new_v4().to_string(), "artifact").await;
    // The version change replaces every trigger (their text changed).
    query("DELETE FROM schema_migrations WHERE name='account_sync_triggers'")
        .execute(&pool)
        .await
        .unwrap();
    install(&pool).await.unwrap();
    // The sweep that queues what never left skips what has a head.
    enqueue_existing(&pool, "health_days", "1=1").await.unwrap();
    // A write that changes no column that travels.
    query("UPDATE health_days SET value=value, source=source WHERE id=?")
        .bind(HID)
        .execute(&pool)
        .await
        .unwrap();
    assert!(outbox_rows(&pool, HID).await.is_empty());
}

/// Two devices on two versions, the row travelling both ways: each applies
/// the other's form, nothing echoes back, and the pair settles.
#[tokio::test]
async fn two_devices_on_two_versions_do_not_send_a_row_back_and_forth() {
    let head = health_device().await;
    let old = health_device().await;
    let s = session_fixture();
    let key = [9; 32];
    insert_weight(&head, HID, THIRD).await;
    let sent: Value =
        serde_json::from_str(&outbox_rows(&head, HID).await[0].get::<String, _>("body")).unwrap();
    // The head device's row reaches the 1.97.x device (whole digits).
    let first = health_change(&s, &key, sent["row"].clone(), None);
    apply_change(&old, &s, &key, &first).await;
    // The 1.97.x device edits, and writes its own form: fifteen digits.
    query("UPDATE health_days SET samples=4 WHERE id=?")
        .bind(HID)
        .execute(&old)
        .await
        .unwrap();
    let answered: Value = serde_json::from_str(
        &outbox_rows(&old, HID)
            .await
            .last()
            .unwrap()
            .get::<String, _>("body"),
    )
    .unwrap();
    let answer = health_change(
        &s,
        &key,
        as_written_by_1_97(&answered)["row"].clone(),
        Some(first.revision.clone()),
    );
    query("DELETE FROM account_sync_outbox")
        .execute(&head)
        .await
        .unwrap();
    apply_change(&head, &s, &key, &answer).await;
    // Nothing the head device applied queued itself again.
    assert!(outbox_rows(&head, HID).await.is_empty());
    let (value, samples): (f64, i64) = query("SELECT value,samples FROM health_days WHERE id=?")
        .bind(HID)
        .fetch_one(&head)
        .await
        .map(|r| (r.get("value"), r.get("samples")))
        .unwrap();
    assert_eq!(samples, 4);
    assert!((value - THIRD).abs() < 1e-15);
}

/// The one place the form could matter: two devices changed the row at the
/// same time to the same thing. The head device holds every digit, the other
/// sent fifteen. It is one row, and it settles without a person.
#[tokio::test]
async fn an_identical_row_in_two_forms_settles_without_review() {
    let pool = health_device().await;
    let s = session_fixture();
    let key = [5; 32];
    insert_weight(&pool, HID, THIRD).await;
    let local: Value =
        serde_json::from_str(&outbox_rows(&pool, HID).await[0].get::<String, _>("body")).unwrap();
    query("DELETE FROM account_sync_outbox")
        .execute(&pool)
        .await
        .unwrap();
    let conflict = |row: Value| {
        let change = health_change(&s, &key, row, None);
        let pool = pool.clone();
        async move {
            query("INSERT INTO account_sync_conflicts(id,object_id,kind,ciphertext,parent_revision,operation_id,deleted,created_at) VALUES(?,?,?,?,NULL,?,0,'now')")
                .bind(&change.revision)
                .bind(&change.object_id)
                .bind("artifact")
                .bind(&change.ciphertext)
                .bind(&change.operation_id)
                .execute(&pool)
                .await
                .unwrap();
            query("SELECT * FROM account_sync_conflicts WHERE id=?")
                .bind(&change.revision)
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    let same_old_form = conflict(as_written_by_1_97(&local)["row"].clone()).await;
    assert!(conflict_matches_local(&pool, &s, &key, &same_old_form)
        .await
        .unwrap());
    let same_new_form = conflict(local["row"].clone()).await;
    assert!(conflict_matches_local(&pool, &s, &key, &same_new_form)
        .await
        .unwrap());
    // A real difference, even a small one, is still a conflict.
    let mut other = local["row"].clone();
    other["value"] = json!(0.3001);
    let different = conflict(other).await;
    assert!(!conflict_matches_local(&pool, &s, &key, &different)
        .await
        .unwrap());
}
