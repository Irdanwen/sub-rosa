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

async fn pool() -> SqlitePool {
    let pool = sqlx_sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    crate::db::migrations::run_migrations(&pool).await.unwrap();
    pool
}

async fn new_run(pool: &SqlitePool, id: &str, folder: &str) {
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
        journal::body_of(&tool("cargo test --token=abc"), &mut None)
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
        if let Some((kind, body)) = journal::body_of(&event, &mut model) {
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
    let pool = pool().await;
    new_run(&pool, "run_c", "/tmp/p").await;
    journal::follow(pool.clone(), "run_c".into());
    journal::follow(pool.clone(), "run_c".into());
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
                .filter_map(|e| journal::body_of(e, &mut model).map(|(k, _)| k)),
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
        journal::write_body(&step, Some(&objects)),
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
        format::render_note(&[format::line("r", 1, "error", "t", body, format::GENESIS).unwrap()])
    };
    let clean = line(json!({"code": null, "message_sha256": null, "recoverable": true}));
    super::export::checked(&clean, folder, folder).unwrap();
    // A vetted name that reads like a token to the redaction is a name.
    let named = format::render_note(&[format::line(
        "r",
        1,
        "write",
        "t",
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
        let line = format::line("r", i as u64 + 1, kind, "t", body, &prev).unwrap();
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
            if let Some((kind, body)) = journal::body_of(event, &mut model) {
                let line = format::line("run_g", 1, kind, "2026-11-19T00:00:00.000Z", body, &prev)
                    .unwrap();
                prev = line.hash;
                made += 1;
            }
        }
    }
    let per_body = started.elapsed() / made;
    let appends = 500u32;
    let started = std::time::Instant::now();
    for i in 0..appends {
        let (kind, body) = journal::body_of(&tool(&format!("cargo test {i}")), &mut model).unwrap();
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
        "provenance cost: body+hash {per_body:?}/event (emitter thread), append {per_append:?}/line (journal task, file database), checkpoint {seal:?}, verify {per_verified:?}/line"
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
