use super::*;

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
