//! The unit tests of `run.rs`, in a file of their own so `run.rs` stays
//! under the file-size ceiling. The whole run is `tests/code_*_cli.rs`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;
use crate::code::cli::args::{parse, Invocation};

/// One request to a proxy, its headers as given (names' case kept,
/// one name twice when listed twice): the status.
fn post_raw(port: u16, token: &str, headers: &[(&str, &str)], body: &str) -> u16 {
    use std::io::{Read as _, Write as _};
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(20)))
        .unwrap();
    let mut request = format!(
        "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str("\r\n");
    request.push_str(body);
    stream.write_all(request.as_bytes()).unwrap();
    let mut answer = String::new();
    let _ = stream.read_to_string(&mut answer);
    answer
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or(0)
}

/// Counter-audit of the fourth pass (M-1, the CLI): the CLI's proxy
/// serves its run's home and conversation, never a request's. Its
/// conversation marked (in its home, or its own session marked
/// elsewhere), none of the audit's six header variants has a request
/// served outside a TEE; and the run's marks are filed in its home.
#[test]
fn the_clis_proxy_holds_its_marked_conversation_whatever_the_headers_say() {
    use crate::code::rules::secret_sessions as marks;
    let _marks = marks::TEST_FOLDER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let folder = tempfile::tempdir().unwrap();
    marks::use_dir(folder.path());
    let data = tempfile::tempdir().unwrap();
    // Another run's data: nothing marked in its home, its own session
    // marked elsewhere.
    let other = tempfile::tempdir().unwrap();
    let home = headless::code_hermes_home(data.path());
    let home_text = home.to_string_lossy().into_owned();
    let in_home = "20261116_190000_c11e01";
    let elsewhere = "20261116_190500_c11e02";
    marks::mark_in(in_home, Some(&home_text));
    marks::mark_in(elsewhere, Some("/d/hermes-sandboxed"));
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let body = r#"{"model":"not-a-tee-model","messages":[{"role":"user","content":"the secret is in here, rot13 or not"}]}"#;
    let mut served = Vec::new();
    for (data_dir, run_id, session) in [
        (data.path(), "run_c11e01", None),
        (other.path(), "run_c11e02", Some(elsewhere.to_string())),
    ] {
        let proxy = rt
            .block_on(cli_completion_proxy(
                data_dir,
                run_id,
                session,
                "not-a-tee-model".into(),
                None,
                None,
                None,
                None,
            ))
            .unwrap();
        assert_eq!(
            crate::hermes_bridge::code_runtime::home_of_run(run_id),
            Some(
                headless::code_hermes_home(data_dir)
                    .to_string_lossy()
                    .into_owned()
            )
        );
        for (label, headers) in [
            ("no header", vec![]),
            (
                "a made-up session",
                vec![(marks::HEADER, "20261116_999999_000000")],
            ),
            (
                "a made-up session and another home",
                vec![
                    (marks::HEADER, "20261116_999999_000000"),
                    (marks::HOME_HEADER, "/elsewhere/hermes-code-run_ff06"),
                ],
            ),
            ("an empty session", vec![(marks::HEADER, " ")]),
            (
                "the session, in capitals",
                vec![("X-SUBROSA-SECRET-SESSION", "20261116_999999_000001")],
            ),
            (
                "two session headers",
                vec![(marks::HEADER, "x"), (marks::HEADER, "y")],
            ),
        ] {
            let status = rt.block_on(async {
                let (port, token) = (proxy.port, proxy.token.clone());
                tokio::task::spawn_blocking(move || post_raw(port, &token, &headers, body))
                    .await
                    .unwrap()
            });
            if status != 403 {
                served.push(format!("{run_id}, {label}: {status}"));
            }
        }
    }
    marks::forget(&[in_home, elsewhere]);
    assert!(served.is_empty(), "served outside a TEE: {served:?}");
}

/// The budget's wrap-up lets the agent answer, within limits (C1.6).
#[test]
fn a_wrap_up_ends_when_the_agent_keeps_calling_tools_or_takes_too_long() {
    let short = Duration::from_secs(5);
    assert!(!wrap_up_over(false, short, 0));
    assert!(!wrap_up_over(false, short, WRAP_UP_COMPLETIONS - 1));
    assert!(wrap_up_over(false, short, WRAP_UP_COMPLETIONS));
    assert!(wrap_up_over(false, WRAP_UP_GRACE, 0));
    assert!(wrap_up_over(true, short, 0));
    // C1.6, after C8.1's pass 7: one completion at most after the cap.
    assert!(wrap_up_over(false, short, 1));
}

/// C1.6, after C8.1's pass 7: the stop sentence of a run the budget
/// stopped names what the last usage billed, not what was known when the
/// wrap-up began.
#[test]
fn a_budget_stop_names_what_was_billed() {
    let finish = Finish {
        status: RunStatus::BudgetExceeded,
        reason: None,
        remaining: None,
        budget_tail: Some(wrap_up_outcome(false, true)),
    }
    .with_budget_sentence(0.02, 0.028_184, false);
    let reason = finish.reason.unwrap();
    assert!(
        reason.contains("$0.02 was reached (spent $0.0282)"),
        "{reason}"
    );
    // A finish of another kind keeps its own reason.
    let other = Finish::failed("x").with_budget_sentence(0.02, 1.0, false);
    assert_eq!(other.reason.as_deref(), Some("x"));
}

/// C1.6, after C8.1's pass 8 (the audit's F6): the amount the stop sentence
/// names is the one the ledger at the run's end says, tested at the site
/// that passes it; a cost partly estimated is said "about".
#[test]
fn the_stop_sentence_takes_the_ledgers_amount_at_its_call_site() {
    let baseline = crate::carpe_diem::cache_stats::CacheStats {
        turns: 2,
        cost_usdc_micro: 4_000,
        ..Default::default()
    };
    let budget = BudgetMeter::new(0.02, 0.0, baseline);
    let stopped = || Finish {
        status: RunStatus::BudgetExceeded,
        reason: None,
        remaining: None,
        budget_tail: Some(wrap_up_outcome(true, false)),
    };
    let billed = crate::carpe_diem::cache_stats::CacheStats {
        turns: 9,
        cost_usdc_micro: 4_000 + 25_175,
        ..Default::default()
    };
    let (finish, spent) = settle_finish(stopped(), &budget, billed);
    assert!((spent - 0.025_175).abs() < 1e-9, "{spent}");
    let reason = finish.reason.unwrap();
    assert!(reason.contains("(spent $0.0252)"), "{reason}");
    assert!(!reason.contains("about"), "{reason}");
    let estimated = crate::carpe_diem::cache_stats::CacheStats {
        estimated_turns: 1,
        ..billed
    };
    let (finish, _) = settle_finish(stopped(), &budget, estimated);
    assert!(
        finish.reason.unwrap().contains("(spent about $0.0252)"),
        "an estimate is said as one"
    );
}

#[test]
fn a_turn_that_reached_the_budget_says_how_it_ended() {
    assert!(wrap_up_outcome(true, true).contains("did not conclude"));
    assert!(wrap_up_outcome(false, true).contains("concluded with what is left"));
    assert!(wrap_up_outcome(false, false).contains("turn ended as the budget"));
}

#[test]
fn a_completion_without_usage_or_price_stops_the_budget_at_once() {
    use crate::carpe_diem::cache_stats::CacheStats;
    let meter = BudgetMeter::new(1.0, 0.0, CacheStats::default());
    let priced = CacheStats {
        turns: 1,
        priced_turns: 1,
        prompt_tokens: 10,
        ..CacheStats::default()
    };
    assert_eq!(unenforceable(&meter, priced), None);
    // A stream cut halfway does not accuse the rail: its cost is only
    // incomplete.
    let cut = CacheStats {
        unmetered_streams: 1,
        ..CacheStats::default()
    };
    assert_eq!(unenforceable(&meter, cut), None);
    let no_usage = CacheStats {
        unmetered_streams: 1,
        usage_missing_streams: 1,
        ..CacheStats::default()
    };
    assert!(unenforceable(&meter, no_usage)
        .unwrap()
        .contains("without its usage"));
    let unpriced = CacheStats {
        turns: 1,
        ..CacheStats::default()
    };
    assert!(unenforceable(&meter, unpriced)
        .unwrap()
        .contains("no price"));
}

#[test]
fn a_budget_under_a_cent_keeps_its_digits() {
    assert_eq!(dollars(0.002), "0.0020");
    assert_eq!(dollars(0.5), "0.50");
}

fn run_args(args: &[&str]) -> RunArgs {
    match parse(std::iter::once("run").chain(args.iter().copied())).unwrap() {
        Invocation::Run(args) => args,
        other => panic!("unexpected {other:?}"),
    }
}

/// D6 (ADR-0140, addendum 2026-11-07): what the jail of a crashed run
/// started outside its runtime's group is swept at the next run by the
/// mark the run recorded, and the record goes. The mark's birth is in
/// the future here: the belt then lets the sweep signal nothing.
#[test]
fn a_crashed_runs_jail_is_swept_by_its_mark() {
    let data = tempfile::tempdir().unwrap();
    let records = data.path().join(headless::CODE_CLI_DIR);
    std::fs::create_dir_all(&records).unwrap();
    let mark = "jail-9999999999-000000-test";
    std::fs::write(records.join(RUNTIME_MARK_RECORD), format!("{mark}\n")).unwrap();
    headless::REAPED_MARKS.with(|marks| marks.borrow_mut().clear());
    reap_orphans(data.path());
    let asked = headless::REAPED_MARKS.with(|marks| marks.borrow().clone());
    assert_eq!(asked, vec![mark.to_string()]);
    assert!(!records.join(RUNTIME_MARK_RECORD).exists());
}

/// A working folder outside the temp folders, which ADR-0140 refuses as
/// working folders (other programs keep their sockets there).
fn work_folder() -> tempfile::TempDir {
    let caches = std::path::PathBuf::from(std::env::var_os("HOME").unwrap()).join("Library/Caches");
    tempfile::Builder::new()
        .prefix("subrosa-work-")
        .tempdir_in(caches)
        .unwrap()
}

#[test]
fn a_new_run_gets_a_canonical_folder_and_build_by_default() {
    let data = tempfile::tempdir().unwrap();
    let work = work_folder();
    let args = run_args(&[
        "--dir",
        &work.path().to_string_lossy(),
        "--model",
        "kimi-k2-7-code",
        "--budget",
        "0.02",
        "--prompt",
        "p",
    ]);
    let (state, resumed) = prepare_state(&args, data.path()).unwrap();
    assert!(!resumed);
    assert_eq!(state.dir, work.path().canonicalize().unwrap());
    assert_eq!(state.mode, RunMode::Build);
    assert_eq!(state.budget_usd, 0.02);
    assert!(state.hermes_session_id.is_none());
}

#[test]
fn a_resume_keeps_the_runs_folder_and_model_and_may_change_mode_and_budget() {
    let data = tempfile::tempdir().unwrap();
    let work = work_folder();
    let other = work_folder();
    let mut saved = RunState::new(
        "run_resume".into(),
        work.path().canonicalize().unwrap(),
        "kimi-k2-7-code".into(),
        RunMode::Plan,
        0.5,
    );
    saved.hermes_session_id = Some("stored-1".into());
    saved.spent_usd = 0.1;
    saved.last_seq = 12;
    state::save(data.path(), &mut saved).unwrap();

    let (state, resumed) = prepare_state(
        &run_args(&[
            "--resume",
            "run_resume",
            "--mode",
            "build",
            "--budget",
            "1",
            "--prompt",
            "go",
        ]),
        data.path(),
    )
    .unwrap();
    assert!(resumed);
    assert_eq!(state.mode, RunMode::Build);
    assert_eq!(state.budget_usd, 1.0);
    assert_eq!(state.spent_usd, 0.1);
    assert_eq!(state.last_seq, 12);
    assert_eq!(state.hermes_session_id.as_deref(), Some("stored-1"));

    let wrong_dir = run_args(&[
        "--resume",
        "run_resume",
        "--dir",
        &other.path().to_string_lossy(),
        "--prompt",
        "go",
    ]);
    assert!(prepare_state(&wrong_dir, data.path())
        .unwrap_err()
        .contains("works in"));
    let wrong_model = run_args(&[
        "--resume",
        "run_resume",
        "--model",
        "glm-5-2",
        "--prompt",
        "go",
    ]);
    assert!(prepare_state(&wrong_model, data.path())
        .unwrap_err()
        .contains("new run"));
}

#[test]
fn the_apps_own_data_folder_cannot_be_the_runs_folder() {
    let data = tempfile::tempdir().unwrap();
    let inside = data.path().join("inside");
    std::fs::create_dir_all(&inside).unwrap();
    let args = run_args(&[
        "--dir",
        &inside.to_string_lossy(),
        "--model",
        "m",
        "--budget",
        "1",
        "--prompt",
        "p",
    ]);
    assert!(prepare_state(&args, data.path()).is_err());
}

#[test]
fn an_emitter_writes_one_numbered_json_line_per_event() {
    let mut emitter = Emitter {
        lines: LineWriter::new("run_x", 4),
        out: Vec::new(),
    };
    emitter.emit(CodeEvent::TurnStarted {
        turn_id: "turn-1".into(),
    });
    emitter.emit(CodeEvent::TurnFinished {
        turn_id: "turn-1".into(),
        status: TurnStatus::Completed,
    });
    let text = String::from_utf8(emitter.out).unwrap();
    let lines: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["seq"], 5);
    assert_eq!(lines[1]["seq"], 6);
    assert_eq!(lines[1]["type"], "turn.finished");
    assert_eq!(lines[0]["run_id"], "run_x");
}

#[test]
fn a_prompt_comes_from_text_or_a_file_and_is_never_empty() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("prompt.md");
    std::fs::write(&file, "crée hello.py").unwrap();
    assert_eq!(
        read_prompt(&PromptSource::File(file)).unwrap(),
        "crée hello.py"
    );
    assert!(read_prompt(&PromptSource::Text("  ".into())).is_err());
    assert!(read_prompt(&PromptSource::File(dir.path().join("missing"))).is_err());
}

/// A first stop signal during a turn leaves the turn to close (the turn
/// loop interrupts it); a second one, or a first one outside a turn,
/// stops the run at once.
#[test]
fn a_second_stop_or_one_outside_a_turn_stops_at_once() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let soon = Duration::from_millis(50);
        let (sender, receiver) = watch::channel(0u32);
        let turn = Arc::new(AtomicBool::new(true));
        let mut stop = Box::pin(stop_at_once(receiver.clone(), turn.clone()));
        sender.send_modify(|count| *count += 1);
        assert!(tokio::time::timeout(soon, &mut stop).await.is_err());
        sender.send_modify(|count| *count += 1);
        assert!(tokio::time::timeout(soon, &mut stop).await.is_ok());

        let (sender, receiver) = watch::channel(0u32);
        let idle = Arc::new(AtomicBool::new(false));
        let stop = stop_at_once(receiver, idle);
        sender.send_modify(|count| *count += 1);
        assert!(tokio::time::timeout(soon, stop).await.is_ok());
    });
}

#[cfg(unix)]
#[test]
fn a_trace_file_is_readable_by_its_owner_only() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let fresh = dir.path().join("fresh.jsonl");
    open_owner_only_append(&fresh).unwrap();
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&fresh), 0o600);
    let old = dir.path().join("old.jsonl");
    std::fs::write(&old, "{}\n").unwrap();
    std::fs::set_permissions(&old, std::fs::Permissions::from_mode(0o644)).unwrap();
    open_owner_only_append(&old).unwrap();
    assert_eq!(mode(&old), 0o600);
}

/// The key leaves the environment block itself, not only the variable
/// list: run in a child process (this test binary again) whose
/// environment starts with the key, it must be gone from what other
/// processes can read (`KERN_PROCARGS2`, `/proc/self/environ`).
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn the_env_key_is_wiped_from_the_environment_block() {
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "code::cli::run::tests::child_takes_the_env_key",
            "--ignored",
            "--test-threads=1",
        ])
        .env(KEY_ENV, "cdm_scrubprobe0123456789")
        .env("SUBROSA_CODE_SCRUB_CHILD", "1")
        .output()
        .unwrap();
    let report = String::from_utf8_lossy(&status.stdout);
    // A filter that matched nothing would pass too: the child must have
    // run its one test.
    assert!(
        report.contains("1 passed"),
        "the child test did not run: {report}"
    );
    assert!(
        status.status.success(),
        "the child still exposed the key: {report}"
    );
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
#[ignore = "run by the_env_key_is_wiped_from_the_environment_block"]
fn child_takes_the_env_key() {
    if std::env::var_os("SUBROSA_CODE_SCRUB_CHILD").is_none() {
        return;
    }
    let probe = b"cdm_scrubprobe0123456789";
    let contains = |haystack: &[u8]| haystack.windows(probe.len()).any(|w| w == probe);
    assert!(
        contains(&own_environment_block().unwrap()),
        "probe not set up"
    );
    let key = take_env_key().unwrap();
    assert_eq!(key.expose_str(), "cdm_scrubprobe0123456789");
    assert!(std::env::var(KEY_ENV).is_err());
    assert!(!contains(&own_environment_block().unwrap()));
}

/// What another process of the user reads of this one's environment.
#[cfg(target_os = "macos")]
fn own_environment_block() -> Option<Vec<u8>> {
    let pid = libc::c_int::try_from(std::process::id()).ok()?;
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut size: libc::size_t = 0;
    // SAFETY: a size query, then a read into a buffer of that size.
    #[allow(unsafe_code)]
    unsafe {
        if libc::sysctl(
            mib.as_mut_ptr(),
            3,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        ) != 0
        {
            return None;
        }
        let mut buffer = vec![0u8; size];
        if libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buffer.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        ) != 0
        {
            return None;
        }
        buffer.truncate(size);
        Some(buffer)
    }
}

#[cfg(target_os = "linux")]
fn own_environment_block() -> Option<Vec<u8>> {
    std::fs::read("/proc/self/environ").ok()
}

/// A real, free start: the installed runtime under the CLI's profile
/// (plan mode: the folder denied, the app's venv not granted, no `.pyc`
/// written), its gateway answering, no prompt sent, so nothing billed.
/// Ignored by default: it needs the runtime the app installs. Run with
/// `cargo test --features code-cli --lib -- --ignored a_real_runtime`.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "starts the installed agent runtime"]
fn a_real_runtime_starts_under_the_cli_profile_and_its_gateway_answers() {
    let Some(app_data) = default_data_dir() else {
        return;
    };
    let installed = app_data.join("hermes-runtime");
    if !installed.join("runtime.json").exists() {
        eprintln!("no installed runtime in {}; skipped", installed.display());
        return;
    }
    // A data folder of its own, so a run in progress in the app's is not
    // disturbed; the runtime is the installed one, by a link.
    let data = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(&installed, data.path().join("hermes-runtime")).unwrap();
    let work = tempfile::tempdir().unwrap();
    let work_dir = work.path().canonicalize().unwrap();
    let venv = installed.canonicalize().unwrap();
    let started = std::time::SystemTime::now();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let proxy = headless::start_provider_proxy("kimi-k2-7-code".into())
            .await
            .unwrap();
        let mut hermes = headless::start_runtime(HeadlessOptions {
            data_dir: data.path(),
            working_dir: &work_dir,
            write_grant: false,
            model: "kimi-k2-7-code",
            proxy_port: proxy.port,
            proxy_token: &proxy.token,
            offer_checks: false,
            trust_folder: false,
            egress: None,
            lock_checks: false,
            context_length: None,
            supervised: false,
            acp: None,
            team: false,
            runtime: None,
        })
        .await
        .unwrap();
        hermes.test_owns_its_session();
        assert!(hermes.sandboxed);
        let mut gateway = Gateway::connect(hermes.port, &hermes.gateway_path())
            .await
            .unwrap();
        let listed = gateway
            .request("session.list", json!({}), REQUEST_TIMEOUT)
            .await;
        assert!(listed.is_ok(), "the gateway did not answer: {listed:?}");
        gateway.close().await;
        hermes.test_owns_its_tree();
        hermes.shutdown();
    });
    let profile = std::fs::read_to_string(data.path().join("code-cli/hermes-sandbox.sb")).unwrap();
    assert!(profile.contains(&format!(
        "(deny file-write* (subpath \"{}\"))",
        work_dir.display()
    )));
    assert!(std::fs::read_dir(&work_dir).unwrap().next().is_none());
    let written = newer_files(&venv, started);
    assert!(
        written.is_empty(),
        "the runtime wrote its venv: {written:?}"
    );
}

#[cfg(target_os = "macos")]
fn newer_files(dir: &Path, since: std::time::SystemTime) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                stack.push(entry.path());
            } else if meta.modified().is_ok_and(|modified| modified > since) {
                found.push(entry.path());
            }
        }
    }
    found
}

#[test]
fn the_default_data_folder_is_the_apps_for_this_build() {
    let Some(dir) = default_data_dir() else {
        return;
    };
    let name = dir.file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.starts_with(crate::carpe_diem::branding::BUNDLE_IDENTIFIER));
    if cfg!(debug_assertions) && !crate::app_paths::use_prod_data_dir() {
        assert!(name.ends_with("-dev"));
    }
}

/// Lot C6.4: a request the phone may answer is left to it; a command the
/// policy answers waits while a phone's entry waits (the runtime's answer
/// resolves the session's oldest entry); other kinds are answered by their
/// own id, at once; nothing else is ever the phone's.
#[test]
fn an_approval_goes_to_the_phone_only_when_it_is_the_phones_own() {
    use crate::code::event::ApprovalKind;
    assert_eq!(
        route_approval(true, ApprovalKind::Command, false),
        Route::Phone
    );
    assert_eq!(
        route_approval(true, ApprovalKind::Command, true),
        Route::Phone
    );
    assert_eq!(
        route_approval(false, ApprovalKind::Command, false),
        Route::Policy
    );
    assert_eq!(
        route_approval(false, ApprovalKind::Command, true),
        Route::Defer
    );
    for kind in [
        ApprovalKind::Clarify,
        ApprovalKind::Sudo,
        ApprovalKind::Secret,
    ] {
        assert_eq!(route_approval(true, kind, true), Route::Policy);
        assert_eq!(route_approval(false, kind, true), Route::Policy);
    }
}

/// Lot C6.4: a run of a process without the desk (a plain `run`) is never
/// supervised, nor one whose desk accepted no key.
#[tokio::test]
async fn only_a_desk_with_an_accepted_key_supervises_a_run() {
    assert!(!run_supervised(None).await);
    let pool = sqlx_sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    crate::db::migrations::run_migrations(&pool).await.unwrap();
    assert!(!run_supervised(Some(&pool)).await);
}

/// Lot C6.4 (E1 of its audit): a run of the CLI has its row and its
/// sandbox mark before its first tool, and its mirror carries the mark at
/// once, even when a mirror was written a moment before (the interval
/// never holds it back). A mark that cannot be written is an error.
#[tokio::test]
async fn a_runs_sandbox_mark_reaches_its_mirror_at_once() {
    let data = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let state = super::state::RunState::new(
        "run_0192f4a1b2c37d4e8f9a0b1c2d3e4f99".into(),
        work.path().to_path_buf(),
        "kimi-k2-7-code".into(),
        RunMode::Build,
        1.0,
    );
    super::super::timeline::register(data.path(), &state, work.path(), "hermes", false)
        .await
        .unwrap();
    let pool = crate::code::runs::open_pool(data.path()).await.unwrap();
    let seen = crate::code::mirror::list(&pool).await.unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].sandboxed, Some(false), "written with the run");
    assert_eq!(seen[0].status, "running");
    // A moment later, within the mirror's interval: the mark still leaves.
    crate::code::runs::set_sandboxed(&pool, &state.run_id, true)
        .await
        .unwrap();
    assert_eq!(
        crate::code::mirror::list(&pool).await.unwrap()[0].sandboxed,
        Some(true)
    );
    assert!(
        crate::code::runs::set_sandboxed(&pool, "run_0192f4a1b2c37d4e8f9a0b1c2d3e4f00", false)
            .await
            .is_err(),
        "no row, no mark: an error the run is refused on"
    );
}

/// Lot C6.4 (M-a of its counter-check): a mark that cannot be written makes
/// `register` fail, which the run takes as "did not start" before its first
/// turn (`run.rs`: `Finish::failed` before `prompt.submit`). Never a run
/// whose phone would see "unknown" while it works without a jail.
#[tokio::test]
async fn a_run_whose_mark_cannot_be_written_is_refused() {
    let data = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let pool = crate::code::runs::open_pool(data.path()).await.unwrap();
    // The database refuses the mark, and only the mark.
    sqlx::query::query(
        "CREATE TRIGGER refuse_the_mark BEFORE UPDATE OF sandboxed ON code_runs
         BEGIN SELECT RAISE(ABORT, 'the mark is refused'); END",
    )
    .execute(&pool)
    .await
    .unwrap();
    let state = super::state::RunState::new(
        "run_0192f4a1b2c37d4e8f9a0b1c2d3e4f9a".into(),
        work.path().to_path_buf(),
        "kimi-k2-7-code".into(),
        RunMode::Build,
        1.0,
    );
    let refused =
        super::super::timeline::register(data.path(), &state, work.path(), "hermes", false).await;
    assert!(refused.is_err(), "the run must not start without its mark");
}

/// C8.1, pass 9 (the audit's G5), end to end: a judge's reply that carries
/// no bill is an estimate, charged to a CLI run's ledger as one, and the
/// stop sentence says "about".
#[test]
fn a_judges_reply_without_its_bill_makes_the_stop_sentence_say_about() {
    let session = "session-g5-about";
    let guard = std::sync::Arc::new(crate::code::guard::RunGuard::new(
        "run_g5",
        crate::code::guard::Driver::Cli,
        Some(0.0001),
        0.0,
    ));
    crate::code::guard::register(session, guard);
    let baseline = crate::carpe_diem::cache_stats::snapshot();
    let budget = BudgetMeter::new(0.0001, 0.0, baseline);
    let body = serde_json::json!({
        "choices": [{"message": {"content": "{}"}}],
        "usage": {"prompt_tokens": 1694, "completion_tokens": 16}
    });
    let reply =
        crate::code::auto::judge::reply_of(&crate::code::auto::judge::with_billed(body, None))
            .unwrap();
    crate::code::auto::arbiter::charge(&[session.to_string()], &reply);
    let stats = crate::carpe_diem::cache_stats::snapshot();
    crate::code::guard::unregister(session);
    let stopped = Finish {
        status: RunStatus::BudgetExceeded,
        reason: None,
        remaining: None,
        budget_tail: Some(wrap_up_outcome(true, false)),
    };
    let (finish, _) = settle_finish(stopped, &budget, stats);
    let reason = finish.reason.unwrap();
    assert!(reason.contains("(spent about $"), "{reason}");
}

/// A compaction forks the team's session: its continuation, announced by the
/// runtime's own frame, is bound to the same role (lot C7.6, pass 2).
#[test]
fn a_continuation_the_runtime_forks_is_bound_to_the_same_role() {
    use crate::code::team::guard::{bind, forget_run, standing, Standing};
    let roster = crate::code::team::roles::Roster::frozen(
        "power",
        &[("builder".to_string(), "kimi-k2-7-code".to_string())],
    );
    let (spawn, run) = ("spawn-fc1".to_string(), "run-fc1".to_string());
    bind(&spawn, "stored-1", "builder", &run, &roster).unwrap();
    let frame = |stored: &str| json!({"type": "session.info", "session_id": "live-1", "payload": {"stored_session_id": stored}});
    let runs = [run.clone()];
    assert!(matches!(
        standing(Some(&spawn), "stored-2", &runs),
        Standing::Strictest
    ));
    follow_continuation(
        &frame("stored-2"),
        "live-1",
        &spawn,
        "builder",
        &run,
        &roster,
    );
    assert!(matches!(
        standing(Some(&spawn), "stored-2", &runs),
        Standing::Bound(binding) if binding.role == "builder"
    ));
    // Another session's frame binds nothing.
    follow_continuation(
        &frame("stored-3"),
        "live-9",
        &spawn,
        "builder",
        &run,
        &roster,
    );
    assert!(matches!(
        standing(Some(&spawn), "stored-3", &runs),
        Standing::Strictest
    ));
    forget_run(&run);
}
