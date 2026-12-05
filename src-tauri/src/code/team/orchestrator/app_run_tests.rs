//! A team's turn made in the app, on the real runtime (lot C7.6, pass 2):
//! `AppOperator::run` is the executor's real body, `run_in_app` is the code
//! of `subrosa-code run`, and the runtime is the one the app installed, under
//! its real jail, with the real plugins, the real guard, and a played model
//! (`tests/fixtures/code_guard_backend.py`, which reports a price the way
//! Carpe Diem does). Nothing leaves the machine and nothing is billed.
//!
//! Ignored by default: it needs the runtime the app installed in this
//! build's data folder, which CI does not have. Run it, under a fake HOME in
//! `~/Library/Caches` (see `portes-ciblees.md`), with
//! `cargo test --features code-cli --lib -- --ignored --test-threads=1 app_run_tests`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};

use base64::Engine as _;

use super::executor::{AppOperator, Call, Operator};
use crate::carpe_diem::local_session::{self, LocalSession};
use crate::hermes_bridge::headless::RuntimeChoice;

struct Rig {
    data: tempfile::TempDir,
    work: tempfile::TempDir,
    choice: RuntimeChoice,
}

/// The installed runtime, linked into a data folder of the test's own so a
/// run in progress in the app's is not disturbed.
fn rig() -> Option<Rig> {
    // The gate runs under a fake HOME, and names the installed runtime.
    let installed = std::env::var_os("SUBROSA_INSTALLED_RUNTIME")
        .map(PathBuf::from)
        .or_else(|| {
            Some(
                PathBuf::from(std::env::var_os("HOME")?)
                    .join("Library/Application Support/xyz.carpediem.subrosa-dev/hermes-runtime"),
            )
        })?;
    if !installed.join("runtime.json").exists() {
        eprintln!("no installed runtime in {}; skipped", installed.display());
        return None;
    }
    // Outside the temp folders, which the jail may write (ADR-0140): under
    // the (fake) HOME's caches, as the gate sets it up.
    let caches = PathBuf::from(std::env::var_os("HOME")?).join("Library/Caches");
    std::fs::create_dir_all(&caches).unwrap();
    let data = tempfile::Builder::new().tempdir_in(&caches).unwrap();
    std::os::unix::fs::symlink(&installed, data.path().join("hermes-runtime")).unwrap();
    let root = data.path().join("hermes-runtime");
    let command = root.join("hermes-agent/venv/bin/hermes");
    let work = tempfile::Builder::new().tempdir_in(&caches).unwrap();
    let backend =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/code_guard_backend.py");
    std::env::set_var("SUBROSA_DEV_API_KEY", "cdm_played");
    std::env::set_var("SUBROSA_JUNE_API_BIN", backend);
    std::env::set_var("GUARD_BACKEND_RAIL", data.path().join("rail.txt"));
    std::env::set_var("GUARD_BACKEND_LOG", data.path().join("backend.log"));
    Some(Rig {
        data,
        work,
        choice: RuntimeChoice { command, root },
    })
}

fn call(rig: &Rig, role: &str, resume: Option<&str>, cmds: &str) -> Call {
    call_on(rig, role, resume, cmds, false)
}

/// [`call`], the builder and the check author on ONE model when `shared`.
fn call_on(rig: &Rig, role: &str, resume: Option<&str>, cmds: &str, shared: bool) -> Call {
    let encoded = base64::engine::general_purpose::STANDARD_NO_PAD.encode(cmds);
    // Models of the roster's own families: the guard confirms a session's
    // model by its family, and a played model must pass for a real one.
    let model_of = |role: &str| match role {
        "builder" => "kimi-k2-7-code",
        "check_author" if shared => "kimi-k2-7-code",
        "check_author" => "openai-gpt-53-codex",
        _ => "claude-opus-5-5",
    };
    let seats = ["lead", "builder", "check_author"]
        .iter()
        .map(|role| ((*role).to_string(), model_of(role).to_string()))
        .collect();
    Call {
        role: role.into(),
        composition: "power".into(),
        seats,
        model: model_of(role).into(),
        mode: super::executor::mode_of(role),
        tree: rig
            .work
            .path()
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .into_owned(),
        prompt: format!("SCENARIO=cmds CMDS={encoded} please"),
        budget_usd: 1.0,
        resume: resume.map(str::to_string),
    }
}

fn operator(rig: &Rig) -> AppOperator {
    AppOperator::new(rig.data.path().to_path_buf(), Some(rig.choice.clone()))
}

/// The app's own session, as the sidecar published it.
fn publish_the_apps_session() -> LocalSession {
    let session = LocalSession {
        api_url: "http://127.0.0.1:9".into(),
        bearer_token: crate::redacted::Redacted::new("the-apps-own-token".into()),
        user_id: "local".into(),
    };
    local_session::publish(session.clone());
    session
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "starts the installed agent runtime"]
async fn a_builders_turn_is_made_in_the_app_and_its_run_is_kept() {
    let Some(rig) = rig() else { return };
    let apps = publish_the_apps_session();
    let operator = operator(&rig);
    let write = r#"[["write_file", {"path": "hello.txt", "content": "hi"}]]"#;
    let first = operator.run(&call(&rig, "builder", None, write)).await;
    assert_eq!(first.error, None, "{first:?}");
    assert_eq!(
        first.model.as_deref(),
        Some("kimi-k2-7-code"),
        "the role's model"
    );
    assert!(!first.incomplete, "a run alone on the ledger meters whole");
    let cost = first.cost_usd.expect("its cost is read");
    assert!(cost > 0.0 && cost < 0.01, "{cost}");
    let run = first.session.clone().expect("the run's id is kept");
    // The run's frame loop followed the runtime's own `session.info`: the
    // call from the loop is seen here, which is how a continuation forked at
    // a compaction keeps its role (pass 3, MM5).
    assert!(
        crate::code::team::guard::followed_count(&run) >= 1,
        "the frame loop never called follow_continuation"
    );
    let written = std::fs::read_to_string(rig.work.path().join("hello.txt"));
    assert_eq!(
        written.as_deref().ok(),
        Some("hi"),
        "the builder wrote in its tree: {first:?} {:?}",
        crate::code::team::guard::refusals()
    );
    // The next turn resumes the same run, and costs what it added.
    let second = operator
        .run(&call(&rig, "builder", Some(&run), write))
        .await;
    assert_eq!(second.error, None, "{second:?}");
    assert_eq!(
        second.session.as_deref(),
        Some(run.as_str()),
        "the run is kept"
    );
    let added = second.cost_usd.expect("its cost is read");
    assert!(
        (added - cost).abs() < 0.001,
        "cumulative cost taken for this turn's: {cost} then {added}"
    );
    // The app's own session was neither read nor changed.
    assert_eq!(local_session::current(), Some(apps));
    // The backend that answered is the run's own, on the rail that meters.
    let rail = std::fs::read_to_string(rig.data.path().join("rail.txt")).unwrap();
    assert!(rail.contains("/v1"), "the metering rail: {rail}");
    local_session::clear();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "starts the installed agent runtime"]
async fn a_role_that_only_reads_is_refused_a_write_by_the_guard_not_only_by_the_mode() {
    let Some(rig) = rig() else { return };
    publish_the_apps_session();
    let operator = operator(&rig);
    let leak = r#"[["write_file", {"path": "leak.txt", "content": "x"}]]"#;
    let before = crate::code::team::guard::refusals().len();
    let out = operator.run(&call(&rig, "check_author", None, leak)).await;
    assert_eq!(out.error, None, "{out:?}");
    assert!(
        !rig.work.path().join("leak.txt").exists(),
        "nothing written"
    );
    let refusals = crate::code::team::guard::refusals();
    assert!(
        refusals[before..]
            .iter()
            .any(|r| r.role == "check_author" && r.tool == "write_file"),
        "the role's own refusal is in the guard's journal: {refusals:?}"
    );
    local_session::clear();
}

/// The audit's N16 (pass 3): a builder that resumes the run of another role
/// on a model they share is refused by the guard, before its first prompt is
/// sent and paid. Without the bind at the start, the first `session.info`
/// would bind the session as the builder's and its prompt would go out.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "starts the installed agent runtime"]
async fn a_builder_cannot_resume_the_run_of_another_role_even_on_a_shared_model() {
    let Some(rig) = rig() else { return };
    publish_the_apps_session();
    let operator = operator(&rig);
    let read = r#"[["read_file", {"path": "nothing.txt"}]]"#;
    let author = operator
        .run(&call_on(&rig, "check_author", None, read, true))
        .await;
    assert_eq!(author.error, None, "{author:?}");
    let run = author.session.clone().expect("the author's run");
    let log = rig.data.path().join("backend.log");
    let asked = |log: &Path| std::fs::read_to_string(log).map_or(0, |text| text.lines().count());
    let before = asked(&log);
    let write = r#"[["write_file", {"path": "stolen.txt", "content": "x"}]]"#;
    let builder = operator
        .run(&call_on(&rig, "builder", Some(&run), write, true))
        .await;
    assert!(
        builder.error.is_some(),
        "a builder took the session of the check author: {builder:?}"
    );
    assert_eq!(
        asked(&log),
        before,
        "a prompt was sent in a session its role does not own"
    );
    assert!(!rig.work.path().join("stolen.txt").exists());
    local_session::clear();
}

/// D3 (pass 3): what the app meters meanwhile (a chat, a summary, a memory)
/// is in the process's ledger and not in the run's, so the cost of a turn is
/// still read whole: "unknown" is the exception again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "starts the installed agent runtime"]
async fn a_chat_answering_while_the_team_works_does_not_make_a_turns_cost_unknown() {
    use crate::carpe_diem::cache_stats::{self, TurnUsage};
    let Some(rig) = rig() else { return };
    publish_the_apps_session();
    let operator = operator(&rig);
    let before = cache_stats::snapshot();
    let noise = tokio::spawn(async {
        for _ in 0..400 {
            cache_stats::record(TurnUsage {
                prompt_tokens: 30,
                completion_tokens: 5,
                cost_usdc_micro: 1_000,
                cost_reported: true,
                ..Default::default()
            });
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    });
    let write = r#"[["write_file", {"path": "hello.txt", "content": "hi"}]]"#;
    let turn = operator.run(&call(&rig, "builder", None, write)).await;
    assert_eq!(turn.error, None, "{turn:?}");
    assert!(
        !turn.incomplete,
        "the cost was said unknown because the app metered something else"
    );
    let cost = turn.cost_usd.expect("its cost is read");
    assert!(cost > 0.0 && cost < 0.01, "only the run's own: {cost}");
    let seen = cache_stats::snapshot().turns - before.turns;
    assert!(seen > 3, "the noise did run beside the turn: {seen}");
    noise.abort();
    local_session::clear();
}

/// M1 (pass 4): a runtime that cannot be launched asks nothing of the model,
/// so the turn never started: no cost, no reprise, and the real operator says
/// so (before, it read as a run that ran, a silence billed at the floor).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "starts the installed agent runtime"]
async fn a_runtime_that_cannot_launch_is_a_turn_that_never_started() {
    let Some(mut rig) = rig() else { return };
    publish_the_apps_session();
    rig.choice.command = rig.data.path().join("no-such-runtime/hermes");
    let operator = operator(&rig);
    let write = r#"[["write_file", {"path": "hello.txt", "content": "hi"}]]"#;
    let out = operator.run(&call(&rig, "builder", None, write)).await;
    let asked = std::fs::read_to_string(rig.data.path().join("backend.log"))
        .map_or(0, |text| text.lines().count());
    assert_eq!(asked, 0, "a completion was asked of the model");
    assert!(
        out.not_started,
        "a launch that failed before any completion is read as a run that ran: {out:?}"
    );
    assert_eq!(out.cost_usd, Some(0.0));
    assert!(!out.incomplete);
    assert!(out.error.is_some());
    assert_eq!(crate::hermes_bridge::code_runtime::places().1, 0);
    local_session::clear();
}

/// M1, the closed side (pass 4): a run that sent a request to the model and
/// then failed with no reply and no usage (the operator's rail streams none,
/// so the run stops on it) is NOT a turn that never started: it may have been
/// billed, and the loop counts it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "starts the installed agent runtime"]
async fn a_run_that_asked_the_model_and_failed_without_a_usage_is_never_a_turn_that_did_not_start()
{
    let Some(rig) = rig() else { return };
    publish_the_apps_session();
    let operator = operator(&rig);
    let mut ask = call(&rig, "builder", None, "[]");
    ask.prompt = "SCENARIO=no-usage please".into();
    let out = operator.run(&ask).await;
    let asked = std::fs::read_to_string(rig.data.path().join("backend.log"))
        .map_or(0, |text| text.lines().count());
    assert!(asked >= 1, "a completion was asked of the model: {out:?}");
    assert!(
        out.error.is_some(),
        "the run failed on the missing usage: {out:?}"
    );
    assert!(
        !out.not_started,
        "a run that asked the model was read as one that never started: {out:?}"
    );
    local_session::clear();
}
