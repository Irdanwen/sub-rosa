//! The team's queue on a run mirror (lot C7.6): the digest's closed check,
//! a row from a build that does not know it, a row from a later one, and the
//! digest the desktop writes. The phone reads it and answers nothing.

use serde_json::{json, Map, Value};

use super::team::{check, MAX_ASK_CHARS, MAX_TASKS, MAX_TEAM_BYTES};
use super::*;

const RUN: &str = "run_0192f4a1b2c37d4e8f9a0b1c2d3e4f50";
const OBJECT: &str = "0192f4a1-b2c3-7d4e-8f9a-0b1c2d3e4f50";

const FIXTURE: &str = include_str!("../../../src/lib/code/fixtures/team-digest.v1.json");

/// The sample, which the phone's TypeScript tests read as a fixture too.
#[test]
fn the_sample_digest_is_the_fixture_the_phone_reads() {
    assert_eq!(serde_json::from_str::<Value>(FIXTURE).unwrap(), digest());
}

pub(super) fn digest() -> Value {
    json!({
        "v": 1, "status": "waiting", "waiting": "answer", "composition": "confidential",
        "spent": 1.04, "cap": 3.0, "maybe": 0.24,
        "tasks": [{"n": 3, "title": "Caps and low balance", "kind": "red_green", "status": "paused",
                   "phase": "code", "outcome": "pilot", "retry": 2, "spent": 0.4, "budget": 0.6}],
        "ask": {"n": 3, "q": 1, "text": "Should a low balance cut a stream that already started?"}
    })
}

fn row(team: Option<Value>) -> Map<String, Value> {
    let mut row = json!({"id":OBJECT,"run_id":RUN,"device_id":"mac","title":"t","project":"app","engine":"hermes","mode":"build","model":null,"budget_usd":null,"spent_usd":0.0,"status":"running","phase":"working","step_count":0,"steps":"[]","created_at":"2026-11-16T10:00:00Z","updated_at":"2026-11-16T10:00:00Z","ended_at":null,"sandboxed":null})
        .as_object()
        .unwrap()
        .clone();
    if let Some(team) = team {
        row.insert("team".into(), team);
    }
    row
}

#[test]
fn a_valid_digest_is_admitted_and_a_row_without_one_is_too() {
    check(&digest().to_string()).unwrap();
    admit_row(
        OBJECT,
        &row(Some(json!(digest().to_string()))),
        Some("phone"),
    )
    .unwrap();
    // A writer from before the column sends none: absent or null, both read.
    admit_row(OBJECT, &row(None), Some("phone")).unwrap();
    admit_row(OBJECT, &row(Some(Value::Null)), Some("phone")).unwrap();
}

#[test]
fn a_row_from_a_later_build_is_set_aside_whole_never_half_read() {
    let mut later = row(Some(json!(digest().to_string())));
    later.insert("future_column".into(), json!("x"));
    assert!(admit_row(OBJECT, &later, Some("phone")).is_err());
    // A later digest version is not read either.
    let mut next = digest();
    next["v"] = json!(2);
    assert!(admit_row(OBJECT, &row(Some(json!(next.to_string()))), Some("phone")).is_err());
    // Nor a digest with a key this build does not know.
    let mut more = digest();
    more["extra"] = json!(1);
    assert!(check(&more.to_string()).is_err());
}

#[test]
fn the_digest_is_closed_typed_and_bounded() {
    let mut refused: Vec<(&str, Value)> = Vec::new();
    let with = |key: &str, value: Value| {
        let mut d = digest();
        d[key] = value;
        d
    };
    refused.push(("status", with("status", json!("dreaming"))));
    refused.push(("waiting", with("waiting", json!("decision:task_1"))));
    refused.push(("spent", with("spent", json!(-1.0))));
    refused.push(("spent text", with("spent", json!("1"))));
    refused.push(("composition html", with("composition", json!("<b>"))));
    refused.push((
        "ask secret",
        with(
            "ask",
            json!({"n": 1, "q": 1, "text": "use sk-abcdefghijklmnopqrstuvwxyz0123456789"}),
        ),
    ));
    refused.push((
        "ask long",
        with(
            "ask",
            json!({"n": 1, "q": 1, "text": "x".repeat(MAX_ASK_CHARS + 1)}),
        ),
    ));
    refused.push((
        "ask extra",
        with("ask", json!({"n": 1, "q": 1, "text": "a", "model": "kimi"})),
    ));
    refused.push((
        "ask question out of range",
        with("ask", json!({"n": 1, "q": 10_001, "text": "a"})),
    ));
    refused.push((
        "ask without its question",
        with("ask", json!({"n": 1, "text": "a"})),
    ));
    let mut path = digest();
    path["tasks"][0]["title"] = json!("/Users/me/secret");
    refused.push(("title with a path", path));
    let mut extra = digest();
    extra["tasks"][0]["reply"] = json!("the coder said");
    refused.push(("task with a reply", extra));
    let many: Vec<Value> = (0..=MAX_TASKS)
        .map(|_| digest()["tasks"][0].clone())
        .collect();
    refused.push(("too many tasks", with("tasks", json!(many))));
    refused.push(("not an object", json!([1])));
    for (what, value) in refused {
        assert!(check(&value.to_string()).is_err(), "{what}");
    }
    assert!(check(&"x".repeat(MAX_TEAM_BYTES + 1)).is_err());
    assert!(check("not json").is_err());
}
