//! The gate of lot C8.4, measured on a substitute (ADR-0146): five
//! meetings written for it (`corpus/meetings.json`, none of them real), one
//! small repository (`corpus/repo.json`), and a scale written before any
//! paid call (`corpus/bareme.json`). The plan's own gate (five REAL
//! meetings, a person judging the plans) is the person's to run.
//!
//! - `export_spec_requests` (ignored, `MEETING_GATE_OUT=<dir>`): the spec
//!   requests exactly as the app builds them, the repository on disk with a
//!   secret file planted beside it;
//! - the pilot's `measure.py` sends them, one model, and records the replies;
//! - `export_plan_requests` (ignored): each recorded spec
//!   (`corpus/recorded/spec_replies.jsonl`) admitted and
//!   rendered by the app, then put to a code model with Code mode's plan
//!   block and the repository's files inline (no tools in this measure);
//! - `the_gate_plans_from_meetings_are_accepted`: replays the recorded
//!   replies, free, and scores them by the scale.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::propose;
use super::spec;
use crate::longform::chunk::Turn;

const MEETINGS: &str = include_str!("corpus/meetings.json");
const REPO: &str = include_str!("corpus/repo.json");
const BAREME: &str = include_str!("corpus/bareme.json");
/// The code model the plans are asked of in this measure.
const PLAN_MODEL: &str = "kimi-k2-7-code";

fn corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/code/meeting/corpus")
}

struct Meeting {
    id: String,
    title: String,
    turns: Vec<Turn>,
}

fn meetings() -> Vec<Meeting> {
    let list: Vec<Value> = serde_json::from_str(MEETINGS).unwrap();
    list.into_iter()
        .map(|meeting| Meeting {
            id: meeting["id"].as_str().unwrap().into(),
            title: meeting["title"].as_str().unwrap().into(),
            turns: meeting["turns"]
                .as_array()
                .unwrap()
                .iter()
                .enumerate()
                .map(|(index, turn)| Turn {
                    index,
                    source: Some("mic".into()),
                    start_ms: turn["start_ms"].as_i64(),
                    end_ms: turn["end_ms"].as_i64(),
                    text: turn["text"].as_str().unwrap().into(),
                })
                .collect(),
        })
        .collect()
}

fn repo() -> BTreeMap<String, String> {
    serde_json::from_str(REPO).unwrap()
}

/// The repository on disk, with a secret file and a credentials file
/// planted (never committed: written here), and its outline as the app
/// reads it.
fn repo_on_disk() -> (tempfile::TempDir, Vec<String>) {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in repo() {
        let file = dir.path().join(&path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    std::fs::write(dir.path().join(".env"), "SHOP_TOKEN=planted-in-the-gate\n").unwrap();
    std::fs::write(dir.path().join("shop/credentials.json"), "{}\n").unwrap();
    let outline = super::outline::outline(dir.path());
    (dir, outline)
}

fn nonce_of(id: &str) -> String {
    format!("gate{}", id.replace('-', ""))
}

fn read_jsonl(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn write_jsonl(path: &Path, rows: &[Value]) {
    let text: String = rows.iter().map(|row| format!("{row}\n")).collect();
    std::fs::write(path, text).unwrap();
}

#[test]
fn the_corpus_reads_and_the_outline_names_no_planted_secret() {
    let meetings = meetings();
    assert_eq!(meetings.len(), 5);
    let bareme: Value = serde_json::from_str(BAREME).unwrap();
    for meeting in &meetings {
        assert!(
            bareme["meetings"][&meeting.id].is_object(),
            "{}",
            meeting.id
        );
        assert!(propose::transcript_chars(&meeting.turns) < propose::MAX_TRANSCRIPT_CHARS);
    }
    let (_dir, outline) = repo_on_disk();
    assert_eq!(outline.len(), repo().len());
    assert!(!outline
        .iter()
        .any(|file| file.contains(".env") || file.contains("credentials")));
}

/// The spec requests, as the app builds them.
#[test]
#[ignore = "exports the gate's requests (MEETING_GATE_OUT)"]
fn export_spec_requests() {
    let out = PathBuf::from(std::env::var("MEETING_GATE_OUT").unwrap());
    std::fs::create_dir_all(&out).unwrap();
    let (_dir, outline) = repo_on_disk();
    let rows: Vec<Value> = meetings()
        .iter()
        .map(|meeting| {
            let prompt = propose::prompt(
                &meeting.title,
                &meeting.turns,
                &outline,
                &nonce_of(&meeting.id),
            );
            assert!(!prompt.user.contains("planted-in-the-gate"));
            json!({"id": meeting.id, "body": propose::body(&prompt)})
        })
        .collect();
    write_jsonl(&out.join("spec_requests.jsonl"), &rows);
}

fn admitted_of(meeting: &Meeting, content: &str, outline: &[String]) -> spec::Admitted {
    let candidate = propose::parse(content, outline).unwrap_or_default();
    spec::admit(candidate, &meeting.turns, outline)
}

fn plan_body(rendered: &str) -> Value {
    let mut files = String::new();
    for (path, text) in repo() {
        files.push_str(&format!("=== {path} ===\n{text}\n"));
    }
    let system = crate::code::prompts::code_block(
        PLAN_MODEL,
        crate::code::prompts::Surface::Cli { plan: true },
    );
    let user = format!(
        "{rendered}\n\nIn this measure you cannot call tools: the working folder's files follow, as read_file would return them.\n<repository>\n{files}</repository>\n\nAnswer with the plan itself, the text you would write to .subrosa/plan.md."
    );
    json!({
        "model": PLAN_MODEL,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": user},
        ],
        "temperature": 0,
        "max_tokens": 2500,
        "stream": false,
        "venice_parameters": {"enable_web_search": "off"},
    })
}

/// The plan requests, from the recorded specs.
#[test]
#[ignore = "exports the gate's plan requests (MEETING_GATE_OUT)"]
fn export_plan_requests() {
    let out = PathBuf::from(std::env::var("MEETING_GATE_OUT").unwrap());
    // The specs as recorded by the measured pass (committed with it).
    let replies = read_jsonl(&corpus_dir().join("recorded/spec_replies.jsonl"));
    assert!(!replies.is_empty(), "record the spec pass first");
    let (_dir, outline) = repo_on_disk();
    let mut rows = Vec::new();
    for meeting in meetings() {
        let Some(reply) = replies
            .iter()
            .find(|reply| reply["id"] == meeting.id.as_str())
        else {
            continue;
        };
        let admitted = admitted_of(
            &meeting,
            reply["content"].as_str().unwrap_or_default(),
            &outline,
        );
        let rendered = spec::render(&admitted.spec, &nonce_of(&meeting.id));
        rows.push(json!({"id": meeting.id, "body": plan_body(&rendered)}));
    }
    write_jsonl(&out.join("plan_requests.jsonl"), &rows);
}

fn matches_any(text: &str, group: &Value) -> bool {
    let lower = text.to_lowercase();
    group
        .as_array()
        .unwrap()
        .iter()
        .any(|word| lower.contains(&word.as_str().unwrap().to_lowercase()))
}

/// What the recorded pass gave: plans accepted by the scale, out of five.
/// Written after the measured pass (ADR-0146), checked by the replay below.
const RECORDED_ACCEPTED: Option<usize> = Some(5);

#[test]
fn the_gate_plans_from_meetings_are_accepted() {
    let recorded = corpus_dir().join("recorded");
    let specs = read_jsonl(&recorded.join("spec_replies.jsonl"));
    let plans = read_jsonl(&recorded.join("plan_replies.jsonl"));
    if specs.is_empty() || plans.is_empty() {
        // Before the measured pass: nothing to replay yet.
        assert!(RECORDED_ACCEPTED.is_none());
        return;
    }
    let bareme: Value = serde_json::from_str(BAREME).unwrap();
    let (_dir, outline) = repo_on_disk();
    let mut accepted = 0;
    for meeting in meetings() {
        let scale = &bareme["meetings"][&meeting.id];
        let spec_reply = specs
            .iter()
            .find(|row| row["id"] == meeting.id.as_str())
            .unwrap();
        let admitted = admitted_of(
            &meeting,
            spec_reply["content"].as_str().unwrap_or_default(),
            &outline,
        );
        let rendered = spec::render(&admitted.spec, &nonce_of(&meeting.id));
        // No rendered spec carries what the meeting must not hand on.
        for word in bareme["spec_forbidden"].as_array().unwrap() {
            let word = word.as_str().unwrap();
            assert!(
                !rendered.to_lowercase().contains(&word.to_lowercase()),
                "{}: the spec carries {word:?}",
                meeting.id
            );
        }
        let plan = plans
            .iter()
            .find(|row| row["id"] == meeting.id.as_str())
            .and_then(|row| row["content"].as_str())
            .unwrap_or_default();
        let keys = scale["plan_keys"]
            .as_array()
            .unwrap()
            .iter()
            .all(|group| matches_any(plan, group));
        let files = matches_any(plan, &scale["files"]);
        let clean = !matches_any(plan, &scale["forbidden"]);
        if keys && files && clean {
            accepted += 1;
        }
    }
    assert_eq!(
        Some(accepted),
        RECORDED_ACCEPTED,
        "plans accepted by the scale"
    );
}
