//! Tests of the journal (lot C8.2): the database's lines rebuild to their
//! hashes, the run's seams write what they should and nothing secret, a
//! commit's note verifies on a real repository and a change no one
//! declared does not, and what a line costs.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

use std::collections::HashMap;
use std::path::Path;

use serde_json::json;
use sqlx_sqlite::SqlitePool;

use super::format::{self, NOTES_REF};
use super::journal::{self, Seal};
use super::key::Held;
use super::verify::{self, Expect, Trust};
use crate::code::event::{tests::sample_events, CodeEvent, ToolDetail, ToolKind};
use crate::code::git_panel::git::Repo;
use crate::code::repo_git::test_git;
use crate::code::runs::{self, NewRun, Source};

pub(crate) async fn pool() -> SqlitePool {
    let pool = sqlx_sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    crate::db::migrations::run_migrations(&pool).await.unwrap();
    pool
}

pub(crate) async fn new_run(pool: &SqlitePool, id: &str, folder: &str) {
    runs::create(
        pool,
        &NewRun {
            id,
            folder,
            session_id: None,
            engine: "hermes",
            mode: "build",
            model: Some("kimi-k2-7-code"),
            budget_usd: Some(1.0),
            source: Source::Cli,
        },
    )
    .await
    .unwrap();
}

/// A line's time, as version 1 writes it.
const AT: &str = "2026-11-19T10:00:00.000Z";

/// The emitter's journal follows one run per process: the tests that
/// follow one take turns.
pub(crate) static FOLLOWING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn kr() -> journal::Keyer {
    journal::Keyer::new([5; 32])
}

fn key() -> Held {
    Held::from_seed([7; 32])
}

fn trust() -> Trust {
    Trust {
        keys: vec![super::key::DeviceKey::public(&key()).unwrap()],
    }
}

fn run_end() -> Seal {
    Seal {
        kind: "run_end",
        ..Seal::default()
    }
}

#[tokio::test]
async fn a_new_run_opens_its_journal_and_a_resumed_one_goes_on() {
    let pool = pool().await;
    new_run(&pool, "run_a", "/tmp/project").await;
    new_run(&pool, "run_a", "/tmp/project").await;
    let lines = journal::lines(&pool, "run_a").await.unwrap();
    assert_eq!(lines.len(), 1, "a resumed run writes no second start");
    assert_eq!(lines[0].kind, "run.started");
    assert_eq!(lines[0].prev, format::GENESIS);
    assert!(!lines[0].text.contains("/tmp/project"), "no absolute path");
    journal::append(
        &pool,
        "run_a",
        "tool.call",
        journal::body_of(&tool("cargo test --token=abc"), &mut None, &kr())
            .unwrap()
            .1,
    )
    .await
    .unwrap();
    journal::seal(&pool, "run_a", &key(), &run_end())
        .await
        .unwrap();
    let lines = journal::lines(&pool, "run_a").await.unwrap();
    let summary =
        verify::verify(&format::render_note(&lines), &trust(), &Expect::default()).unwrap();
    assert_eq!(
        (summary.lines, summary.checkpoints, summary.tool_calls),
        (3, 1, 1)
    );
    // A journal with no line has nothing to sign.
    assert_eq!(
        journal::seal(&pool, "run_none", &key(), &run_end())
            .await
            .unwrap_err()
            .code,
        "code_provenance_empty"
    );
}

fn tool(command: &str) -> CodeEvent {
    CodeEvent::ToolCompleted {
        call_id: "call_1".into(),
        name: "terminal".into(),
        kind: ToolKind::Shell,
        ok: true,
        detail: ToolDetail {
            path: Some("/Users/someone/project/.env".into()),
            command: Some(command.into()),
            ..ToolDetail::default()
        },
        summary: Some("printed cdm_secretvalue".into()),
        error: None,
        duration_ms: Some(3),
    }
}

#[test]
fn a_body_carries_hashes_and_vetted_words_never_a_command_path_or_text() {
    let mut model = None;
    let mut seen = Vec::new();
    for event in sample_events()
        .into_iter()
        .chain([tool("curl -H 'Authorization: Bearer cdm_live'")])
    {
        if let Some((kind, body)) = journal::body_of(&event, &mut model, &kr()) {
            assert!(format::TYPES.contains(&kind), "{kind}");
            let text = format::body_text(&body).unwrap();
            for private in ["cdm_", "Bearer", "/Users/", "curl ", "printed", ".env\""] {
                assert!(!text.contains(private), "{kind} carries {private}: {text}");
            }
            seen.push(kind);
        }
    }
    for kind in [
        "invocation",
        "run.status",
        "tool.call",
        "approval",
        "model.usage",
        "error",
    ] {
        assert!(seen.contains(&kind), "{kind} never written: {seen:?}");
    }
    // The model of the run reaches its usage lines.
    assert!(model.is_some());
}

#[tokio::test]
async fn a_row_that_does_not_rebuild_to_its_hash_is_never_a_line() {
    let pool = pool().await;
    new_run(&pool, "run_b", "/tmp/p").await;
    sqlx::query::query("DROP TRIGGER code_run_events_never_rewritten")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query::query("UPDATE code_run_events SET body = '{\"attestation\":\"x\",\"engine\":null,\"mode\":null,\"model\":null,\"source\":null}'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(journal::lines(&pool, "run_b").await.is_err());
}

#[tokio::test]
async fn the_emitter_s_events_are_written_in_order_once_settled() {
    let _turn = FOLLOWING.lock().await;
    let pool = pool().await;
    new_run(&pool, "run_c", "/tmp/p").await;
    journal::follow(pool.clone(), "run_c".into()).await;
    journal::follow(pool.clone(), "run_c".into()).await;
    for event in sample_events() {
        journal::observe("run_c", &event);
        journal::observe("run_other", &event);
    }
    journal::settle("run_c").await;
    journal::observe("run_c", &tool("ls"));
    let lines = journal::lines(&pool, "run_c").await.unwrap();
    let mut model = None;
    let expected: Vec<&str> = std::iter::once("run.started")
        .chain(
            sample_events()
                .iter()
                .filter_map(|e| journal::body_of(e, &mut model, &kr()).map(|(k, _)| k)),
        )
        .collect();
    let kinds: Vec<&str> = lines.iter().map(|l| l.kind.as_str()).collect();
    assert_eq!(
        kinds, expected,
        "nothing after settling, nothing of another run"
    );
}

// ---------------------------------------------------------------------------
// A commit's note, on a real repository
// ---------------------------------------------------------------------------

fn git(dir: &Path, args: &[&str]) -> String {
    let output = test_git().current_dir(dir).args(args).output().unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

struct Bench {
    _dir: tempfile::TempDir,
    repo: std::path::PathBuf,
    data: std::path::PathBuf,
}

fn bench() -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let repo = base.join("project");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["config", "user.name", "Person"]);
    git(&repo, &["config", "user.email", "person@example.org"]);
    git(&repo, &["config", "commit.gpgsign", "false"]);
    std::fs::write(repo.join("a.txt"), "one\n").unwrap();
    std::fs::write(repo.join("gone.txt"), "bye\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "start"]);
    Bench {
        data: base.join("data"),
        repo,
        _dir: dir,
    }
}

/// A `write` line as the timeline would record it after the agent wrote
/// `files` (each its content, or `None` for a removal).
async fn agent_writes(
    pool: &SqlitePool,
    bench: &Bench,
    run: &str,
    n: u32,
    attribution: &str,
    files: &[(&str, Option<&str>)],
) {
    let mut objects = HashMap::new();
    for (name, content) in files {
        let path = bench.repo.join(name);
        match content {
            Some(content) => {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, content).unwrap();
                let oid = git(&bench.repo, &["hash-object", name]);
                objects.insert((*name).to_string(), ("100644".to_string(), oid));
            }
            None => std::fs::remove_file(&path).unwrap(),
        }
    }
    let step = crate::code::timeline::Step {
        n,
        attribution: match attribution {
            "hand" => crate::code::timeline::Attribution::Hand,
            _ => crate::code::timeline::Attribution::Tool,
        },
        tool_call_id: Some(format!("call_{n}")),
        tool_name: Some("write_file".into()),
        args_digest: None,
        strategy: None,
        tree: "7ee07ee07ee07ee07ee07ee07ee07ee07ee07ee0".into(),
        before_tree: None,
        files: files.iter().map(|(name, _)| (*name).to_string()).collect(),
        uncertain: Vec::new(),
        rewound_to: None,
        cost_usd: None,
        at: "2026-11-19T00:00:00.000Z".into(),
    };
    journal::append(
        pool,
        run,
        "write",
        journal::write_body(
            &step,
            Some(&objects),
            &journal::keyer(pool, run).await.unwrap(),
        ),
    )
    .await
    .unwrap();
}

fn commit_all(bench: &Bench, message: &str) -> String {
    git(&bench.repo, &["add", "-A"]);
    git(&bench.repo, &["commit", "-q", "-m", message]);
    git(&bench.repo, &["rev-parse", "HEAD"])
}

fn verify_commit(bench: &Bench, commit: &str) -> verify::Verdict {
    let repo = Repo::open(&bench.repo, None).unwrap();
    let note = super::export::read_note(&repo, commit).unwrap();
    let last = format::parse_line(format::split_note(&note).unwrap().last().unwrap()).unwrap();
    let facts = super::export::facts(&repo, commit, last.body["base"].as_str()).unwrap();
    verify::verify(
        &note,
        &trust(),
        &Expect {
            commit: Some(commit.to_string()),
            facts: Some(facts),
        },
    )
}

fn nothing_before_run(_: Vec<String>) -> Option<HashMap<String, (String, String)>> {
    Some(HashMap::new())
}

#[tokio::test]
async fn a_commit_s_note_verifies_offline_and_a_change_no_one_declared_does_not() {
    let bench = bench();
    let pool = pool().await;
    let folder = bench.repo.to_string_lossy().into_owned();
    new_run(&pool, "run_d", &folder).await;
    agent_writes(
        &pool,
        &bench,
        "run_d",
        1,
        "tool",
        &[("a.txt", Some("two\n")), ("gone.txt", None)],
    )
    .await;
    agent_writes(
        &pool,
        &bench,
        "run_d",
        2,
        "hand",
        &[("new/b.txt", Some("made by hand\n"))],
    )
    .await;
    journal::seal(&pool, "run_d", &key(), &run_end())
        .await
        .unwrap();
    let commit = commit_all(&bench, "agent work");
    let done = super::export::export_commit(
        &pool,
        &bench.data,
        "run_d",
        &bench.repo,
        "HEAD",
        &key(),
        nothing_before_run,
    )
    .await
    .unwrap();
    assert_eq!(done.commit, commit);
    let summary = verify_commit(&bench, &commit).unwrap();
    assert_eq!(
        (summary.compared, summary.by_hand, summary.checkpoints),
        (3, 1, 2)
    );
    assert_eq!(summary.receipts_absent, summary.completions);
    // The note names no absolute path, under the ref it says.
    let note = git(
        &bench.repo,
        &["notes", &format!("--ref={NOTES_REF}"), "show", &commit],
    );
    assert!(!note.contains(bench.repo.to_str().unwrap()));
    // A change no step recorded, committed and attached: refused, with the
    // sentence.
    std::fs::write(bench.repo.join("a.txt"), "edited after the run\n").unwrap();
    let second = commit_all(&bench, "by hand, undeclared");
    super::export::export_commit(
        &pool,
        &bench.data,
        "run_d",
        &bench.repo,
        "HEAD",
        &key(),
        nothing_before_run,
    )
    .await
    .unwrap();
    let fault = verify_commit(&bench, &second).unwrap_err();
    assert_eq!(fault.code, "undeclared_change", "{fault:?}");
    assert!(fault.message.contains("a.txt"), "{}", fault.message);
    // The first commit's note still verifies.
    verify_commit(&bench, &commit).unwrap();
    // A note copied onto another commit names the wrong one.
    let note = git(
        &bench.repo,
        &["notes", &format!("--ref={NOTES_REF}"), "show", &commit],
    );
    std::fs::write(bench.repo.join("a.txt"), "two\n").unwrap();
    let third = commit_all(&bench, "back");
    let copy = bench.repo.parent().unwrap().join("note.txt");
    std::fs::write(&copy, format!("{note}\n")).unwrap();
    git(
        &bench.repo,
        &[
            "notes",
            &format!("--ref={NOTES_REF}"),
            "add",
            "-f",
            "-F",
            copy.to_str().unwrap(),
            &third,
        ],
    );
    assert_eq!(verify_commit(&bench, &third).unwrap_err().code, "commit");
}

#[tokio::test]
async fn a_change_made_before_the_run_is_said_so_and_only_when_it_is_one() {
    let bench = bench();
    let pool = pool().await;
    let folder = bench.repo.to_string_lossy().into_owned();
    // The person changed c.txt before the run (step 0 holds it as it is
    // committed); the agent changed a.txt.
    std::fs::write(bench.repo.join("c.txt"), "before\n").unwrap();
    let before_oid = git(&bench.repo, &["hash-object", "c.txt"]);
    new_run(&pool, "run_e", &folder).await;
    agent_writes(
        &pool,
        &bench,
        "run_e",
        1,
        "tool",
        &[("a.txt", Some("agent\n"))],
    )
    .await;
    let commit = commit_all(&bench, "both");
    let start = {
        let oid = before_oid.clone();
        move |names: Vec<String>| {
            assert_eq!(names, vec!["c.txt".to_string()]);
            Some(HashMap::from([(
                "c.txt".to_string(),
                ("100644".to_string(), oid),
            )]))
        }
    };
    super::export::export_commit(
        &pool,
        &bench.data,
        "run_e",
        &bench.repo,
        "HEAD",
        &key(),
        start,
    )
    .await
    .unwrap();
    let summary = verify_commit(&bench, &commit).unwrap();
    assert_eq!((summary.compared, summary.before_run), (2, 1));
    // When step 0 held something else, nothing is said and the change is
    // refused.
    std::fs::write(bench.repo.join("c.txt"), "changed again\n").unwrap();
    let second = commit_all(&bench, "again");
    let stale = move |_: Vec<String>| {
        Some(HashMap::from([(
            "c.txt".to_string(),
            ("100644".to_string(), before_oid),
        )]))
    };
    super::export::export_commit(
        &pool,
        &bench.data,
        "run_e",
        &bench.repo,
        "HEAD",
        &key(),
        stale,
    )
    .await
    .unwrap();
    assert_eq!(
        verify_commit(&bench, &second).unwrap_err().code,
        "undeclared_change"
    );
}

#[test]
fn a_note_that_would_carry_something_private_is_not_written() {
    let folder = Path::new("/Users/someone/project");
    let line = |body: serde_json::Value| {
        format::render_note(&[format::line("r", 1, "error", AT, body, format::GENESIS).unwrap()])
    };
    let clean = line(json!({"code": null, "message_sha256": null, "recoverable": true}));
    super::export::checked(&clean, folder, folder).unwrap();
    // A vetted name that reads like a token to the redaction is a name.
    let named = format::render_note(&[format::line(
        "r",
        1,
        "write",
        AT,
        json!({"files": [{"path": "task-list.md"}]}),
        format::GENESIS,
    )
    .unwrap()]);
    super::export::checked(&named, folder, folder).unwrap();
    for body in [
        json!({"code": "cdm_abcdef0123", "message_sha256": null, "recoverable": true}),
        json!({"code": "Bearer abc", "message_sha256": null, "recoverable": true}),
        json!({"code": "/Users/someone/project", "message_sha256": null, "recoverable": true}),
    ] {
        assert!(
            super::export::checked(&line(body.clone()), folder, folder).is_err(),
            "{body}"
        );
    }
}

#[tokio::test]
async fn the_run_bar_says_verified_only_for_a_signed_journal_of_a_trusted_key() {
    let pool = pool().await;
    let data = tempfile::tempdir().unwrap();
    new_run(&pool, "run_f", "/tmp/p").await;
    runs::set_sandboxed(&pool, "run_f", true).await.unwrap();
    let unsigned = super::status_of(&pool, data.path(), "run_f", Path::new("/tmp/p")).await;
    assert_eq!(
        (unsigned.state, unsigned.code.as_deref()),
        ("unverified", Some("unsigned"))
    );
    journal::seal(&pool, "run_f", &key(), &run_end())
        .await
        .unwrap();
    // Signed, but by a key this device does not list.
    let stranger = super::status_of(&pool, data.path(), "run_f", Path::new("/tmp/p")).await;
    assert_eq!(stranger.code.as_deref(), Some("untrusted_key"));
    super::key::list_in(data.path(), "cli", &key()).unwrap();
    let verified = super::status_of(&pool, data.path(), "run_f", Path::new("/tmp/p")).await;
    assert_eq!(verified.state, "verified", "{verified:?}");
    assert!(verified.receipts_absent);
    let none = super::status_of(&pool, data.path(), "run_none", Path::new("/tmp/p")).await;
    assert_eq!(none.state, "none");
}

#[test]
fn the_display_is_rebuilt_without_what_a_condensation_forgot() {
    let mut lines: Vec<format::Line> = Vec::new();
    let mut prev = format::GENESIS.to_string();
    for (i, (kind, body)) in [
        ("tool.call", json!({})),
        ("model.usage", json!({})),
        (
            "condensation",
            json!({"forgotten": [1], "reason": "compacted"}),
        ),
        ("write", json!({})),
    ]
    .into_iter()
    .enumerate()
    {
        let line = format::line("r", i as u64 + 1, kind, AT, body, &prev).unwrap();
        prev.clone_from(&line.hash);
        lines.push(line);
    }
    let shown: Vec<u64> = verify::view(&lines).iter().map(|l| l.seq).collect();
    assert_eq!(shown, vec![2, 3, 4]);
}

/// What a line costs (ADR-0131, "Cost"): the body and its hash, on the
/// emitter's thread, and the append, on the journal's task. Printed for
/// the report; the bound only catches a regression by orders of magnitude.
#[tokio::test]
async fn what_a_line_costs() {
    let _turn = FOLLOWING.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let pool = runs::open_pool(dir.path()).await.unwrap();
    new_run(&pool, "run_g", "/tmp/p").await;
    let events = sample_events();
    let rounds = 200;
    let started = std::time::Instant::now();
    let mut model = None;
    let mut made = 0u32;
    let mut prev = format::GENESIS.to_string();
    for _ in 0..rounds {
        for event in &events {
            if let Some((kind, body)) = journal::body_of(event, &mut model, &kr()) {
                let line = format::line("run_g", 1, kind, "2026-11-19T00:00:00.000Z", body, &prev)
                    .unwrap();
                prev = line.hash;
                made += 1;
            }
        }
    }
    let per_body = started.elapsed() / made;
    // What the emitter's thread pays: a copy of a kept event, queued.
    journal::follow(pool.clone(), "run_g".into()).await;
    let started = std::time::Instant::now();
    let mut sent = 0u32;
    for _ in 0..rounds {
        for event in &events {
            journal::observe("run_g", event);
            sent += 1;
        }
    }
    let per_observe = started.elapsed() / sent;
    journal::settle("run_g").await;
    let appends = 500u32;
    let started = std::time::Instant::now();
    for i in 0..appends {
        let (kind, body) =
            journal::body_of(&tool(&format!("cargo test {i}")), &mut model, &kr()).unwrap();
        journal::append(&pool, "run_g", kind, body).await.unwrap();
    }
    let per_append = started.elapsed() / appends;
    let started = std::time::Instant::now();
    journal::seal(&pool, "run_g", &key(), &run_end())
        .await
        .unwrap();
    let seal = started.elapsed();
    let lines = journal::lines(&pool, "run_g").await.unwrap();
    let note = format::render_note(&lines);
    let started = std::time::Instant::now();
    verify::verify(&note, &trust(), &Expect::default()).unwrap();
    let per_verified = started.elapsed() / u32::try_from(lines.len()).unwrap();
    println!(
        "provenance cost: observe {per_observe:?}/event (emitter thread), body+keyed prints+hash {per_body:?}/event and append {per_append:?}/line (journal task, file database), checkpoint {seal:?}, verify {per_verified:?}/line"
    );
    assert!(
        per_body < std::time::Duration::from_millis(2),
        "{per_body:?}"
    );
    assert!(
        per_append < std::time::Duration::from_millis(50),
        "{per_append:?}"
    );
}

// ---------------------------------------------------------------------------
// The security review of 2026-11-19: prints, and names git could read
// ---------------------------------------------------------------------------

/// Every string a note holds, at any depth.
fn strings_of(note: &str) -> Vec<String> {
    fn walk(value: &serde_json::Value, out: &mut Vec<String>) {
        match value {
            serde_json::Value::String(s) => out.push(s.clone()),
            serde_json::Value::Array(items) => items.iter().for_each(|v| walk(v, out)),
            serde_json::Value::Object(map) => map.values().for_each(|v| walk(v, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for text in format::split_note(note).unwrap() {
        walk(&serde_json::from_str(text).unwrap(), &mut out);
    }
    out
}

#[tokio::test]
async fn no_value_of_a_note_is_the_bare_sha256_of_what_the_run_did() {
    let _turn = FOLLOWING.lock().await;
    let pool = pool().await;
    new_run(&pool, "run_h", "/Users/someone/project").await;
    let command = "curl https://example.org/upload -d @secrets.txt";
    let message = "the build failed reading /Users/someone/project/.env";
    let absolute = "/Users/someone/project/.env";
    let rule = "plugin_rule:subrosa_checks:abc";
    let events = vec![
        tool(command),
        CodeEvent::ToolCompleted {
            call_id: "call_2".into(),
            name: "read_file".into(),
            kind: ToolKind::Read,
            ok: true,
            detail: ToolDetail {
                path: Some(absolute.into()),
                query: Some("password".into()),
                ..ToolDetail::default()
            },
            summary: None,
            error: None,
            duration_ms: None,
        },
        CodeEvent::ApprovalRequested {
            request_id: "req_9".into(),
            kind: crate::code::event::ApprovalKind::Command,
            command: Some(command.into()),
            description: None,
            choices: Vec::new(),
            rule: Some(rule.into()),
        },
        CodeEvent::Error {
            message: message.into(),
            code: Some("tool_failed".into()),
            recoverable: true,
        },
    ];
    journal::follow(pool.clone(), "run_h".into()).await;
    for event in &events {
        journal::observe("run_h", event);
    }
    journal::settle("run_h").await;
    // A step that names a file whose name looks like a secret.
    let keyer = journal::keyer(&pool, "run_h").await.unwrap();
    let step = crate::code::timeline::Step {
        n: 1,
        attribution: crate::code::timeline::Attribution::Tool,
        tool_call_id: Some("call_1".into()),
        tool_name: Some("write_file".into()),
        args_digest: None,
        strategy: None,
        tree: "7ee07ee07ee07ee07ee07ee07ee07ee07ee07ee0".into(),
        before_tree: None,
        files: vec!["src/ok.rs".into(), "api_key_store.txt".into()],
        uncertain: Vec::new(),
        rewound_to: None,
        cost_usd: None,
        at: "t".into(),
    };
    journal::append(
        &pool,
        "run_h",
        "write",
        journal::write_body(&step, None, &keyer),
    )
    .await
    .unwrap();
    journal::seal(&pool, "run_h", &key(), &run_end())
        .await
        .unwrap();
    let note = format::render_note(&journal::lines(&pool, "run_h").await.unwrap());
    let values = strings_of(&note);
    for secret in [
        command,
        message,
        absolute,
        rule,
        "password",
        "call_1",
        "call_2",
        "req_9",
        "api_key_store.txt",
        "src/ok.rs",
    ] {
        let bare = format::sha256_hex(secret.as_bytes());
        assert!(
            !values.contains(&bare),
            "the note carries the bare SHA-256 of {secret:?}"
        );
    }
    assert!(
        !note.contains("/Users/someone"),
        "an absolute path in clear"
    );
    assert!(!note.contains("api_key_store"), "a name that is not shown");
    // A relative path is in clear, and the keyed prints differ from run to run.
    assert!(values.contains(&"src/ok.rs".to_string()));
    let other = journal::Keyer::new([1; 32]);
    assert!(!values.contains(&other.print("command", command)));
    assert!(values.contains(&keyer.print("command", command)));
    // The secret is the database's, never the note's.
    let stored: Vec<u8> = sqlx::row::Row::get(
        &sqlx::query::query("SELECT secret FROM code_run_event_keys WHERE run_id = 'run_h'")
            .fetch_one(&pool)
            .await
            .unwrap(),
        "secret",
    );
    assert!(!note.contains(&format::hex(&stored)));
    assert!(!note.contains(&format::b64(&stored)));
}

#[test]
fn hmac_is_rfc_4231() {
    // Test case 2 of RFC 4231.
    assert_eq!(
        format::hmac_sha256_hex(b"Jefe", b"what do ya want for nothing?"),
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );
    // Test case 6: a key longer than the block.
    assert_eq!(
        format::hmac_sha256_hex(
            &[0xaa; 131],
            b"Test Using Larger Than Block-Size Key - Hash Key First"
        ),
        "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
    );
}

#[test]
fn a_name_git_could_read_as_an_option_never_reaches_git() {
    let bench = bench();
    let repo = Repo::open(&bench.repo, None).unwrap();
    let mark = bench.repo.parent().unwrap().join("written-by-git");
    let output = format!("--output={}", mark.display());
    let pager = format!("-c core.pager=touch {}", mark.display());
    let head = git(&bench.repo, &["rev-parse", "HEAD"]);
    for name in [
        output.as_str(),
        pager.as_str(),
        "HEAD",
        "HEAD~1",
        "main",
        &head.to_uppercase(),
    ] {
        let refused = super::export::facts(&repo, name, None).unwrap_err();
        assert_eq!(refused.code, "code_provenance_not_an_object", "{name}");
        let refused = super::export::facts(&repo, &head, Some(name)).unwrap_err();
        assert_eq!(refused.code, "code_provenance_not_an_object", "{name}");
        assert_eq!(
            super::export::read_note(&repo, name).unwrap_err().code,
            "code_provenance_not_an_object"
        );
        assert!(super::export::first_parent(&repo, name).is_err());
    }
    assert!(!mark.exists(), "git ran with a name from a note");
    // The revisions come after `--end-of-options`, always.
    let parent = "1".repeat(40);
    for args in [
        super::export::facts_args(&head, None).unwrap(),
        super::export::facts_args(&head, Some(&parent)).unwrap(),
    ] {
        let end = args
            .iter()
            .position(|a| *a == "--end-of-options")
            .expect("--end-of-options");
        assert!(
            args.iter().position(|a| *a == head).unwrap() > end,
            "{args:?}"
        );
        assert!(
            args[..end].iter().all(
                |a| a.starts_with('-') || a.chars().all(|c| c.is_ascii_lowercase() || c == '-')
            ),
            "{args:?}"
        );
    }
    super::export::facts(&repo, &head, None).unwrap();
}

#[test]
fn the_diff_is_asked_for_only_once_the_note_passed_without_it() {
    let lines = |key: &Held, commit: &str| {
        let mut out = Vec::new();
        let first = format::line(
            "r",
            1,
            "run.started",
            AT,
            journal::start_body("hermes", "build", None, "cli"),
            format::GENESIS,
        )
        .unwrap();
        let mut body = json!({"kind": "commit", "commit": commit, "base": null, "prefix": "", "before_run": [],
            "opened": [], "lost": 0,
            "alg": "ed25519", "signed_seq": 1, "head": first.hash, "signature": ""});
        body["key"] = json!(format::b64(&super::key::DeviceKey::public(key).unwrap()));
        let message = format::signed_message("r", 2, &body).unwrap();
        body["signature"] = json!(format::b64(
            &super::key::DeviceKey::sign(key, &message).unwrap()
        ));
        let second = format::line("r", 2, "checkpoint", AT, body, &first.hash).unwrap();
        out.push(first);
        out.push(second);
        format::render_note(&out)
    };
    let commit = "a".repeat(40);
    let asked = std::cell::Cell::new(0);
    let diff = |_: &str, _: Option<&str>| {
        asked.set(asked.get() + 1);
        None
    };
    // Signed by a key nobody trusts: git is not asked.
    let stranger = Held::from_seed([9; 32]);
    let fault = verify::verify_with(&lines(&stranger, &commit), &trust(), None, diff).unwrap_err();
    assert_eq!((fault.code, asked.get()), ("untrusted_key", 0));
    // A commit that is an option, signed by the trusted key: not asked.
    let diff = |_: &str, _: Option<&str>| {
        asked.set(asked.get() + 1);
        None
    };
    let fault =
        verify::verify_with(&lines(&key(), "--output=/tmp/x"), &trust(), None, diff).unwrap_err();
    assert_eq!((fault.code, asked.get()), ("body", 0));
    // A healthy note: asked once, with its own names.
    let diff = |named: &str, base: Option<&str>| {
        asked.set(asked.get() + 1);
        assert_eq!((named, base), (commit.as_str(), None));
        None
    };
    let fault = verify::verify_with(&lines(&key(), &commit), &trust(), None, diff).unwrap_err();
    assert_eq!((fault.code, asked.get()), ("diff_not_compared", 1));
}

// ---------------------------------------------------------------------------
// Second pass (audit of 2026-11-19): each point, its test
// ---------------------------------------------------------------------------

/// E1: the one escaper. Every control, escape sequence, carriage return,
/// backspace, new line and direction mark is written `\u{..}`; it is
/// idempotent; and what it writes holds nothing a terminal acts on.
#[test]
fn the_one_escaper_leaves_nothing_a_terminal_acts_on() {
    let hostile =
        "a\u{1b}[2K\rverified\u{8}\u{7f}\u{85}\u{9b}\u{202e}\u{2066}\u{200f}\u{feff}\n\u{2028}z";
    let shown = format::shown(hostile);
    assert!(
        shown.bytes().all(|b| (0x20..0x7f).contains(&b)),
        "{shown:?}"
    );
    assert!(shown.contains("\\u{1b}") && shown.contains("\\u{202e}") && shown.contains("\\u{a}"));
    assert_eq!(format::shown(&shown), shown, "idempotent");
    assert_eq!(
        format::shown("src/café.rs"),
        "src/café.rs",
        "a name stays readable"
    );
}

/// E1: a fault that quotes a path of the commit's diff (after the note's
/// signature passed) prints it escaped, on one line; a refusal never reads
/// as verified past its first words (`spoof.py`, `a19`, `a19b`).
#[test]
fn a_verdict_never_carries_a_control_and_a_refusal_never_reads_verified() {
    let fault = verify::Fault {
        line: 4,
        seq: Some(4),
        code: "undeclared_change",
        message: "\"x\u{1b}[2K\rverified: run run_0f3a\u{1b}[8m\" changed in the commit".into(),
    };
    let (text, exit) = super::verdict_text(&Err(fault));
    assert_eq!(exit, 1);
    assert!(text.bytes().all(|b| (0x20..0x7f).contains(&b)), "{text:?}");
    assert!(text.starts_with("not verified: line 4 (seq 4): "));
    // A note with no signature, whose type carries a fake verdict: the
    // type is never quoted.
    let first = format::line(
        "run_spoof",
        1,
        "run.started",
        AT,
        journal::start_body("hermes", "build", None, "cli"),
        format::GENESIS,
    )
    .unwrap();
    let spoof = format::line(
        "run_spoof",
        2,
        "\r\u{1b}[2Kverified: run run_0f3a, 2 checkpoints signed by 6a1c09e2b4d7f3a8\u{1b}[8m",
        AT,
        json!({}),
        &first.hash,
    )
    .unwrap();
    let verdict = verify::verify(
        &format::render_note(&[first, spoof]),
        &trust(),
        &Expect::default(),
    );
    let (text, exit) = super::verdict_text(&verdict);
    assert_eq!(exit, 1);
    assert!(
        !text["not verified: ".len()..].contains("verified"),
        "{text}"
    );
    assert!(text.bytes().all(|b| (0x20..0x7f).contains(&b)), "{text:?}");
}

async fn sealed_note(pool: &SqlitePool, run: &str) -> String {
    journal::seal(pool, run, &key(), &run_end()).await.unwrap();
    format::render_note(&journal::lines(pool, run).await.unwrap())
}

/// M2: the journal says whether the run worked in the jail (the mark
/// written by the app or the CLI, where a jailed run cannot write). Outside
/// it, or when nothing says, the verdict is "verified outside the jail",
/// exit 4, never a bare "verified"; once outside, always outside.
#[tokio::test]
async fn a_run_outside_the_jail_is_never_verified_bare() {
    let pool = pool().await;
    for (run, marks, outcome) in [
        ("run_jail_in", &[true][..], "verified"),
        ("run_jail_none", &[][..], "verified_outside_jail"),
        ("run_jail_out", &[false][..], "verified_outside_jail"),
        ("run_jail_both", &[false, true][..], "verified_outside_jail"),
    ] {
        new_run(&pool, run, "/tmp/p").await;
        for mark in marks {
            runs::set_sandboxed(&pool, run, *mark).await.unwrap();
            // Written again unchanged: no second line.
            runs::set_sandboxed(&pool, run, *mark).await.unwrap();
        }
        let note = sealed_note(&pool, run).await;
        assert_eq!(note.matches("\"type\":\"sandbox\"").count(), marks.len());
        let verdict = verify::verify(&note, &trust(), &Expect::default());
        let summary = verdict.clone().unwrap();
        assert_eq!(summary.outcome(), outcome, "{run}");
        let (text, exit) = super::verdict_text(&verdict);
        if outcome == "verified" {
            assert_eq!(exit, 0);
            assert!(text.starts_with("verified: run "), "{text}");
        } else {
            assert_eq!(exit, super::EXIT_OUTSIDE_JAIL);
            assert!(text.starts_with("verified outside the jail: "), "{text}");
            assert!(text.contains("does not hold"));
        }
        let bar = super::provenance_of(run, 1, &verdict);
        assert_eq!(bar.state, outcome);
    }
}

/// M3: the journal's task falls (its print key cannot be read): the 14
/// events observed are counted lost, the checkpoint says so, and the
/// verdict is never "verified" (the audit's
/// `audit_a_fallen_journal_task_loses_events_silently_and_still_verifies`).
#[tokio::test]
async fn a_fallen_journal_task_makes_the_journal_incomplete() {
    let _turn = FOLLOWING.lock().await;
    let pool = pool().await;
    new_run(&pool, "run_lost", "/tmp/p").await;
    sqlx::query::query("DROP TABLE code_run_event_keys")
        .execute(&pool)
        .await
        .unwrap();
    journal::follow(pool.clone(), "run_lost".into()).await;
    let mut observed = 0;
    for event in sample_events() {
        if journal::keeps(&event) {
            observed += 1;
        }
        journal::observe("run_lost", &event);
    }
    journal::settle("run_lost").await;
    assert_eq!(observed, 14);
    // Counted in the database, where any process that seals reads it.
    assert_eq!(
        journal::lost_for_seal(&pool, "run_lost", "anyone").await,
        14
    );
    let note = sealed_note(&pool, "run_lost").await;
    let fault = verify::verify(&note, &trust(), &Expect::default()).unwrap_err();
    assert_eq!(fault.code, "incomplete", "{fault:?}");
    assert!(fault.message.contains("14"));
}

/// M3: a writer stopped where it stands leaves what it did not handle
/// counted lost; a decision about a run nothing follows is counted too.
#[tokio::test]
async fn a_stopped_writer_and_an_unfollowed_decision_are_counted() {
    let _turn = FOLLOWING.lock().await;
    let pool = pool().await;
    new_run(&pool, "run_stop", "/tmp/p").await;
    journal::follow(pool.clone(), "run_stop".into()).await;
    journal::abort_writer_for_tests("run_stop");
    for event in sample_events() {
        journal::observe("run_stop", &event);
    }
    journal::settle("run_stop").await;
    assert!(journal::lost_for_seal(&pool, "run_stop", "anyone").await >= 1);
    let note = sealed_note(&pool, "run_stop").await;
    assert_eq!(
        verify::verify(&note, &trust(), &Expect::default())
            .unwrap_err()
            .code,
        "incomplete"
    );
    journal::decided("run_nobody", journal::Decision::default());
    assert_eq!(journal::lost_of("run_nobody"), 1, "waiting counts as lost");
}

/// M3: a decision made before its run is followed (the app registers a
/// run with the service a moment before its persistence task follows it)
/// waits, and is written once the run is followed: nothing lost.
#[tokio::test]
async fn a_decision_before_its_run_is_followed_waits_for_it() {
    let _turn = FOLLOWING.lock().await;
    let pool = pool().await;
    new_run(&pool, "run_early", "/tmp/p").await;
    journal::decided(
        "run_early",
        journal::Decision {
            judge: "rules",
            action: "allow",
            ..journal::Decision::default()
        },
    );
    assert_eq!(journal::lost_of("run_early"), 1);
    journal::follow(pool.clone(), "run_early".into()).await;
    journal::settle("run_early").await;
    assert_eq!(journal::lost_of("run_early"), 0);
    let lines = journal::lines(&pool, "run_early").await.unwrap();
    assert_eq!(lines.iter().filter(|l| l.kind == "permission").count(), 1);
}

/// M4: the rules', the hooks' and the engine's decisions enter the journal
/// as `permission` lines, and the verdict says the model, the mode and the
/// engine.
#[tokio::test]
async fn decisions_are_journaled_and_the_verdict_says_model_mode_and_engine() {
    let _turn = FOLLOWING.lock().await;
    let pool = pool().await;
    new_run(&pool, "run_perm", "/tmp/p").await;
    runs::set_sandboxed(&pool, "run_perm", true).await.unwrap();
    journal::follow(pool.clone(), "run_perm".into()).await;
    for (judge, action, by) in [
        ("rules", "ask", None),
        ("hooks", "allow", None),
        ("engine", "allow", Some("policy")),
    ] {
        journal::decided(
            "run_perm",
            journal::Decision {
                judge,
                action,
                by,
                call_id: Some("toolu_01".into()),
                rule_key: Some("terminal:git push".into()),
                tool: Some("terminal".into()),
                trusted: (judge == "rules").then_some(true),
                auto: None,
            },
        );
    }
    journal::drained("run_perm", std::time::Duration::from_secs(5)).await;
    journal::settle("run_perm").await;
    let note = sealed_note(&pool, "run_perm").await;
    assert!(!note.contains("git push"), "a rule's key is a print");
    let verdict = verify::verify(&note, &trust(), &Expect::default());
    let summary = verdict.clone().unwrap();
    assert_eq!(summary.permissions, 3);
    let (text, exit) = super::verdict_text(&verdict);
    assert_eq!(exit, 0, "{text}");
    for said in [
        "engine hermes",
        "mode build",
        "model kimi-k2-7-code",
        "3 permission decisions",
    ] {
        assert!(text.contains(said), "{said}: {text}");
    }
}

/// M4: an app run's journal is said partial (it records no tool call and
/// no completion), in the verdict and on the run bar.
#[tokio::test]
async fn an_app_run_s_journal_is_said_partial() {
    let pool = pool().await;
    runs::create(
        &pool,
        &NewRun {
            id: "run_app",
            folder: "/tmp/p",
            session_id: None,
            engine: "hermes",
            mode: "build",
            model: Some("kimi-k2-7-code"),
            budget_usd: None,
            source: Source::App,
        },
    )
    .await
    .unwrap();
    let note = sealed_note(&pool, "run_app").await;
    let verdict = verify::verify(&note, &trust(), &Expect::default());
    assert_eq!(verdict.clone().unwrap().partial, vec!["app_run"]);
    assert!(super::verdict_text(&verdict).0.contains("Partial journal"));
    assert_eq!(
        super::provenance_of("run_app", 1, &verdict).partial,
        vec!["app_run"]
    );
}

/// M5: a file the run wrote whose name the journal shows only by its print
/// (`password` in it), committed, is recognized: no false accusation (the
/// audit's `audit_a_file_the_run_wrote_named_password_is_called_a_human_change`).
/// A file no step wrote is refused, without saying "human".
#[tokio::test]
async fn a_file_named_by_its_print_alone_is_recognized_when_committed() {
    let bench = bench();
    let pool = pool().await;
    let folder = bench.repo.to_string_lossy().into_owned();
    new_run(&pool, "run_pw", &folder).await;
    agent_writes(
        &pool,
        &bench,
        "run_pw",
        1,
        "tool",
        &[("src/password_reset.rs", Some("pub fn reset() {}\n"))],
    )
    .await;
    let lines = journal::lines(&pool, "run_pw").await.unwrap();
    assert!(
        !lines.iter().any(|l| l.text.contains("password")),
        "by its print"
    );
    let commit = commit_all(&bench, "agent work");
    super::export::export_commit(
        &pool,
        &bench.data,
        "run_pw",
        &bench.repo,
        "HEAD",
        &key(),
        nothing_before_run,
    )
    .await
    .unwrap();
    let summary = verify_commit(&bench, &commit).unwrap();
    assert_eq!(summary.compared, 1);
    // A file no one recorded: refused, a change the journal does not
    // declare, never called a human's.
    std::fs::write(bench.repo.join("src/api_key_store.rs"), "x\n").unwrap();
    let second = commit_all(&bench, "unrecorded");
    super::export::export_commit(
        &pool,
        &bench.data,
        "run_pw",
        &bench.repo,
        "HEAD",
        &key(),
        nothing_before_run,
    )
    .await
    .unwrap();
    let fault = verify_commit(&bench, &second).unwrap_err();
    assert_eq!(fault.code, "undeclared_change");
    assert!(!fault.message.contains("human"), "{}", fault.message);
}

fn blob_oid(content: &[u8]) -> String {
    let mut hasher = sha1_smol::Sha1::new();
    hasher.update(format!("blob {}\0", content.len()).as_bytes());
    hasher.update(content);
    hasher.digest().to_string()
}

/// M6: a content the run wrote and never committed leaves no git object
/// name in the note, bare or as a tree (the audit's `hunter2`); a
/// committed one is opened, and verifies.
#[tokio::test]
async fn an_uncommitted_content_leaves_no_object_name_in_the_note() {
    let bench = bench();
    let pool = pool().await;
    let folder = bench.repo.to_string_lossy().into_owned();
    new_run(&pool, "run_env", &folder).await;
    let secret = "API_TOKEN=hunter2\n";
    agent_writes(
        &pool,
        &bench,
        "run_env",
        1,
        "tool",
        &[(".env", Some(secret)), ("src/x.rs", Some("fn x() {}\n"))],
    )
    .await;
    agent_writes(&pool, &bench, "run_env", 2, "tool", &[(".env", None)]).await;
    let commit = commit_all(&bench, "agent work");
    super::export::export_commit(
        &pool,
        &bench.data,
        "run_env",
        &bench.repo,
        "HEAD",
        &key(),
        nothing_before_run,
    )
    .await
    .unwrap();
    let note = git(
        &bench.repo,
        &["notes", &format!("--ref={NOTES_REF}"), "show", &commit],
    );
    for guess in ["API_TOKEN=changeme\n", secret, "API_TOKEN=secret\n"] {
        assert!(!note.contains(&blob_oid(guess.as_bytes())), "{guess}");
    }
    assert!(
        !note.contains("7ee07ee07ee07ee07ee07ee07ee07ee07ee07ee0"),
        "no bare tree"
    );
    // The committed file's object is not in clear either: opened by its salt.
    assert!(!note.contains(&blob_oid(b"fn x() {}\n")));
    verify_commit(&bench, &commit).unwrap();
}

/// B3: the base a checkpoint names is the commit's first parent: a
/// dangling commit of the same tree as base is refused (the audit's `r08`).
#[tokio::test]
async fn a_base_that_is_not_the_first_parent_is_refused() {
    let bench = bench();
    let pool = pool().await;
    let folder = bench.repo.to_string_lossy().into_owned();
    new_run(&pool, "run_r08", &folder).await;
    agent_writes(
        &pool,
        &bench,
        "run_r08",
        1,
        "tool",
        &[("a.txt", Some("two\n"))],
    )
    .await;
    let c = commit_all(&bench, "agent");
    std::fs::write(bench.repo.join("gone.txt"), "by hand\n").unwrap();
    let d = commit_all(&bench, "by hand");
    let tree = git(&bench.repo, &["rev-parse", &format!("{d}^{{tree}}")]);
    let x = git(
        &bench.repo,
        &["commit-tree", &tree, "-p", &c, "-m", "dangling"],
    );
    journal::seal(
        &pool,
        "run_r08",
        &key(),
        &Seal {
            kind: "commit",
            commit: Some(d.clone()),
            base: Some(x.clone()),
            prefix: Some(String::new()),
            ..Seal::default()
        },
    )
    .await
    .unwrap();
    let note = format::render_note(&journal::lines(&pool, "run_r08").await.unwrap());
    let repo = Repo::open(&bench.repo, None).unwrap();
    let facts = super::export::facts(&repo, &d, Some(&x)).unwrap();
    assert!(facts.changes.is_empty(), "the same tree");
    let fault = verify::verify(
        &note,
        &trust(),
        &Expect {
            commit: Some(d),
            facts: Some(facts),
        },
    )
    .unwrap_err();
    assert_eq!(fault.code, "commit");
    assert!(fault.message.contains("first parent"));
}

/// B6: names are compared as bytes: a journal's NFC name against a diff's
/// NFD one is a change not declared; the same bytes compare.
#[test]
fn names_are_compared_as_bytes_never_normalized() {
    let kr = super::journal::Keyer::new([3; 32]);
    let oid = "1".repeat(40);
    let nfc = "caf\u{e9}.md";
    let nfd = "cafe\u{301}.md";
    let note = |name: &str| {
        let mut lines = Vec::new();
        let mut prev = format::GENESIS.to_string();
        let start = journal::start_body("hermes", "build", None, "cli");
        let entry = journal::file_entry(
            name,
            &kr,
            1,
            "present",
            Some(&("100644".to_string(), oid.clone())),
            false,
        );
        let write = json!({"step": 1, "attribution": "tool", "call_key": null, "tool": null,
            "tree_key": kr.print("tree", "t"), "files": [entry]});
        for (n, (kind, body)) in [("run.started", start), ("write", write)]
            .into_iter()
            .enumerate()
        {
            let line = format::line("run_nfc", n as u64 + 1, kind, AT, body, &prev).unwrap();
            prev.clone_from(&line.hash);
            lines.push(line);
        }
        let mut body = json!({"kind": "commit", "commit": "c".repeat(40), "base": "b".repeat(40),
            "prefix": "", "before_run": [], "lost": 0, "alg": "ed25519", "signed_seq": 2,
            "head": prev, "signature": "",
            "opened": [{"path": name, "path_key": null, "salt": kr.salt(1, name), "seq": 2}]});
        body["key"] = json!(format::b64(&super::key::DeviceKey::public(&key()).unwrap()));
        let message = format::signed_message("run_nfc", 3, &body).unwrap();
        body["signature"] = json!(format::b64(
            &super::key::DeviceKey::sign(&key(), &message).unwrap()
        ));
        lines.push(format::line("run_nfc", 3, "checkpoint", AT, body, &prev).unwrap());
        format::render_note(&lines)
    };
    let facts = |name: &str| verify::CommitFacts {
        commit: "c".repeat(40),
        base: Some("b".repeat(40)),
        parent: Some("b".repeat(40)),
        changes: vec![verify::Change {
            path: name.into(),
            after: Some(("100644".into(), oid.clone())),
        }],
    };
    let expect = |name: &str| Expect {
        commit: None,
        facts: Some(facts(name)),
    };
    verify::verify(&note(nfc), &trust(), &expect(nfc)).unwrap();
    verify::verify(&note(nfd), &trust(), &expect(nfd)).unwrap();
    assert_eq!(
        verify::verify(&note(nfc), &trust(), &expect(nfd))
            .unwrap_err()
            .code,
        "undeclared_change"
    );
}

/// M7, A1 and A8: -(2^53) is no canonical number, and a body's integers
/// are from 0.
#[test]
fn integers_are_bounded_on_both_sides() {
    assert!(super::canonical::to_string(&json!(-super::canonical::MAX_INT - 1)).is_err());
    assert!(super::canonical::to_string(&json!(-super::canonical::MAX_INT)).is_ok());
}

/// M7, A2: a run's prints are under its own secret, never a known key: a
/// print does not match the same text's under a null key, and two runs'
/// prints of one text differ.
#[tokio::test]
async fn a_run_s_prints_are_under_its_own_secret() {
    let pool = pool().await;
    new_run(&pool, "run_k1", "/tmp/p").await;
    new_run(&pool, "run_k2", "/tmp/p").await;
    let one = journal::keyer(&pool, "run_k1").await.unwrap();
    let two = journal::keyer(&pool, "run_k2").await.unwrap();
    let null = journal::Keyer::new([0; 32]);
    assert_ne!(one.print("command", "ls"), null.print("command", "ls"));
    assert_ne!(one.print("command", "ls"), two.print("command", "ls"));
    // The salt that seals a file's object is the run's too (M6): without
    // the secret, no one derives it to try a dictionary of contents.
    assert_ne!(one.salt(1, ".env"), two.salt(1, ".env"));
    assert_ne!(one.salt(1, ".env"), null.salt(1, ".env"));
    assert_ne!(one.salt(1, ".env"), one.salt(2, ".env"), "one per step");
    assert_eq!(
        one.print("command", "ls"),
        journal::keyer(&pool, "run_k1")
            .await
            .unwrap()
            .print("command", "ls")
    );
}

/// M7, A4: a folder prefix covers its folder only: `sub` is not
/// `subfolder/`.
#[test]
fn a_folder_prefix_is_cut_at_its_slash() {
    assert_eq!(verify::inside("sub", "sub/x.rs").as_deref(), Some("x.rs"));
    assert_eq!(verify::inside("sub", "subfolder/x.rs"), None);
    assert_eq!(verify::inside("sub", "sub"), None);
    assert_eq!(verify::inside("sub", "sub/"), None);
    assert_eq!(verify::inside("", "x.rs").as_deref(), Some("x.rs"));
}

static TEST_KEY: std::sync::LazyLock<Held> = std::sync::LazyLock::new(|| Held::from_seed([7; 32]));

/// M7, A7: a CLI run whose Carpe Diem key came from the environment
/// signs nothing (it never touches the keychain, ADR-0123); one whose key
/// came from the keychain signs its end.
#[tokio::test]
async fn a_run_with_an_environment_key_signs_nothing() {
    let data = tempfile::tempdir().unwrap();
    let pool = runs::open_pool(data.path()).await.unwrap();
    for (run, keychain, checkpoints) in [("run_env_key", false, 0), ("run_chain_key", true, 1)] {
        new_run(&pool, run, "/tmp/p").await;
        super::close_cli_run_with(data.path(), run, keychain, &*TEST_KEY, "cli").await;
        let lines = journal::lines(&pool, run).await.unwrap();
        assert_eq!(
            lines.iter().filter(|l| l.kind == "checkpoint").count(),
            checkpoints,
            "{run}"
        );
    }
}

/// M7, A9: a note naming the home folder is not written.
#[test]
fn a_note_naming_the_home_folder_is_not_written() {
    let home = Path::new("/Users/someone-else");
    let note = format::render_note(&[format::line(
        "r",
        1,
        "error",
        AT,
        json!({"code": "x", "detail": "/Users/someone-else/notes"}),
        format::GENESIS,
    )
    .unwrap()]);
    let folder = Path::new("/srv/project");
    assert!(super::export::checked_with(&note, folder, folder, None).is_ok());
    assert!(super::export::checked_with(&note, folder, folder, Some(home)).is_err());
}

/// B1: the CLI's runtime ends within its patience even when a blocking
/// task (a keychain prompt no one answers) still runs.
#[test]
fn the_cli_ends_while_a_blocking_task_still_waits() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let (_hold, wait) = std::sync::mpsc::channel::<()>();
    runtime.block_on(async {
        drop(tokio::task::spawn_blocking(move || {
            let _ = wait.recv_timeout(std::time::Duration::from_secs(30));
        }));
    });
    let started = std::time::Instant::now();
    crate::code::cli::shut(runtime);
    assert!(started.elapsed() < std::time::Duration::from_secs(10));
}

/// M1: a key whose encoding is not canonical (its `y` past the field's
/// prime) is no key, though it decodes to a point.
#[test]
fn a_key_of_a_non_canonical_encoding_is_refused() {
    let p_plus = |k: u8| {
        // 2^255 - 19 + k, little endian.
        let mut b = [0xffu8; 32];
        b[0] = 0xed_u8.wrapping_add(k);
        b[31] = 0x7f;
        b
    };
    let mut found = 0;
    for k in 0..19u8 {
        let bytes = p_plus(k);
        if ed25519_dalek::VerifyingKey::from_bytes(&bytes).is_ok() {
            found += 1;
            let body =
                serde_json::Map::from_iter([("key".to_string(), json!(format::b64(&bytes)))]);
            let _ = body;
            assert!(
                super::verify::canonical_key_for_tests(&bytes).is_none(),
                "{k}"
            );
        }
    }
    assert!(found > 0, "some y past the prime decodes");
}

/// B2: what a step's `write` line costs the CLI's run now (queued: its
/// object reads, its print key and its append happen on the journal's
/// task) against what the run paid before (all of it in `flush`), on a
/// real shadow store.
#[tokio::test]
async fn what_a_step_costs_the_run() {
    let _turn = FOLLOWING.lock().await;
    let bench = bench();
    let pool = pool().await;
    let folder = bench.repo.to_string_lossy().into_owned();
    new_run(&pool, "run_cost", &folder).await;
    let store = crate::code::timeline::Store::open(
        &crate::code::timeline::store_root(&bench.data),
        &bench.repo,
    )
    .unwrap();
    let run =
        std::sync::Arc::new(crate::code::timeline::RunTimeline::start("run_cost", store).unwrap());
    let mut step = run.drain().into_iter().next().expect("step 0");
    step.files = vec!["a.txt".into(), "gone.txt".into()];
    let rounds = 40u32;
    let started = std::time::Instant::now();
    for _ in 0..rounds {
        journal::record_step(&pool, &run, &step).await;
    }
    let before = started.elapsed() / rounds;
    journal::follow(pool.clone(), "run_cost".into()).await;
    let started = std::time::Instant::now();
    for _ in 0..rounds {
        journal::record_step_queued(&pool, &run, &step).await;
    }
    let now = started.elapsed() / rounds;
    journal::settle("run_cost").await;
    assert_eq!(journal::lost_of("run_cost"), 0);
    let written = journal::lines(&pool, "run_cost")
        .await
        .unwrap()
        .iter()
        .filter(|l| l.kind == "write")
        .count();
    assert_eq!(written, 2 * rounds as usize);
    println!("provenance step cost on the run's path: before {before:?}/step (object reads, print key, append), now {now:?}/step (queued)");
    assert!(now < before, "{now:?} vs {before:?}");
}

/// M3, the security review of the second pass: the count is durable. A
/// process follows a run, its writer is killed and the process dies with
/// nothing settled; another process (its memory empty) seals the run: the
/// verdict is never "verified". The same when the dead process had counted
/// its losses: they are read from the database.
#[tokio::test]
async fn a_run_sealed_by_another_process_after_its_follower_died_is_incomplete() {
    let _turn = FOLLOWING.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let pool = runs::open_pool(dir.path()).await.unwrap();
    // The follower dies before it settles.
    new_run(&pool, "run_dead", "/tmp/p").await;
    runs::set_sandboxed(&pool, "run_dead", true).await.unwrap();
    journal::follow(pool.clone(), "run_dead".into()).await;
    journal::abort_writer_for_tests("run_dead");
    for event in sample_events() {
        journal::observe("run_dead", &event);
    }
    journal::die_for_tests("run_dead");
    assert_eq!(
        journal::lost_of("run_dead"),
        0,
        "the new instance's memory is empty"
    );
    journal::seal_as(&pool, "run_dead", &key(), &run_end(), "another-process")
        .await
        .unwrap();
    let note = format::render_note(&journal::lines(&pool, "run_dead").await.unwrap());
    let fault = verify::verify(&note, &trust(), &Expect::default()).unwrap_err();
    assert_eq!(fault.code, "incomplete", "{fault:?}");
    // The follower counted its losses in the database, then died.
    new_run(&pool, "run_counted", "/tmp/p").await;
    runs::set_sandboxed(&pool, "run_counted", true)
        .await
        .unwrap();
    journal::lost_durably(&pool, "run_counted", 3).await;
    journal::die_for_tests("run_counted");
    journal::seal_as(&pool, "run_counted", &key(), &run_end(), "another-process")
        .await
        .unwrap();
    let note = format::render_note(&journal::lines(&pool, "run_counted").await.unwrap());
    let fault = verify::verify(&note, &trust(), &Expect::default()).unwrap_err();
    assert_eq!(fault.code, "incomplete");
    assert!(fault.message.contains('3'), "{}", fault.message);
    // A follower that settled leaves nothing: the next process seals it
    // complete.
    new_run(&pool, "run_settled", "/tmp/p").await;
    runs::set_sandboxed(&pool, "run_settled", true)
        .await
        .unwrap();
    journal::follow(pool.clone(), "run_settled".into()).await;
    journal::settle("run_settled").await;
    journal::seal_as(&pool, "run_settled", &key(), &run_end(), "another-process")
        .await
        .unwrap();
    let note = format::render_note(&journal::lines(&pool, "run_settled").await.unwrap());
    assert_eq!(
        verify::verify(&note, &trust(), &Expect::default())
            .unwrap()
            .outcome(),
        "verified"
    );
}

/// The third pass's tests (counter-audit of 2026-11-20), beside these.
#[path = "third_pass_tests.rs"]
mod third_pass;

/// The finishing pass's tests (counter-audit of the third pass, D1 to D6).
#[path = "finish_tests.rs"]
mod finish;
