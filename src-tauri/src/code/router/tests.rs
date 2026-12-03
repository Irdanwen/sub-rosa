//! The router and the oracle, on scripted catalogs and a scripted operator
//! (lot C8.6). Nothing here asks a real model.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use super::oracle::{self, Error, Request};
use super::transport::{Boxed, Operator};
use super::{consult as route, Candidate, Cause, Facts, Privacy, Step};
use crate::code::auto::judge::{Failure, Reply};
use crate::code::guard::{Driver, RunGuard};

fn cand(id: &str, privacy: Privacy, tools: bool, rates: (f64, f64)) -> Candidate {
    Candidate {
        id: id.into(),
        family: crate::council::seats::model_family(id),
        privacy,
        tools,
        rates: Some(rates),
    }
}

/// The models the rules name, with the privacy the catalog gave them.
fn catalog() -> Vec<Candidate> {
    vec![
        cand("claude-opus-5-5", Privacy::Anonymized, true, (1.8, 9.0)),
        cand("kimi-k3", Privacy::Private, true, (1.7, 8.4)),
        cand("e2ee-kimi-k3-1-pro-p", Privacy::Tee, true, (1.7, 8.4)),
        cand("kimi-k2-6", Privacy::Private, true, (0.41, 1.93)),
        cand("e2ee-glm-5-3-p", Privacy::Tee, true, (0.79, 2.6)),
        cand("zai-org-glm-5-2", Privacy::Private, true, (0.63, 2.0)),
        cand("deepseek-v4-flash", Privacy::Private, true, (0.06, 0.12)),
        cand(
            "e2ee-deepseek-v4-1-flash-1017",
            Privacy::Tee,
            true,
            (0.08, 0.17),
        ),
        cand("e2ee-qwen3-6-35b-a3b", Privacy::Tee, false, (0.06, 0.29)),
    ]
}

fn facts<'a>(catalog: &'a [Candidate], author: &'a str, sensitive: bool) -> Facts<'a> {
    Facts {
        catalog,
        sensitive,
        author,
        left_usd: Some(5.0),
    }
}

// --- the rules ------------------------------------------------------------

#[test]
fn the_written_rules_parse_and_name_models_the_catalog_has() {
    let table = super::rules::table().expect("the table parses");
    assert_eq!(table.version, 1);
    assert!(!table.measured, "starting values until the bench has run");
    for key in ["explore", "plan", "debug", "edit", "verdict"] {
        assert!(table.steps.contains_key(key), "step {key}");
    }
    for step in &table.oracle.steps {
        assert!(table.steps.contains_key(step));
        assert!(step == "plan" || step == "debug", "the oracle only advises");
    }
    // A secret must always have a way through: every step lists a model of
    // the end-to-end encrypted family, and none lists a name twice.
    for (key, rule) in &table.steps {
        assert!(
            rule.models.iter().any(|id| id.starts_with("e2ee-")),
            "{key} lists no e2ee model"
        );
        let unique: std::collections::HashSet<_> = rule.models.iter().collect();
        assert_eq!(unique.len(), rule.models.len(), "{key} repeats a model");
    }
}

#[test]
fn a_run_on_a_private_model_never_reaches_a_less_private_oracle() {
    let catalog = catalog();
    let decision = route(Step::Plan, &facts(&catalog, "kimi-k2-6", false)).unwrap();
    assert_eq!(decision.model, "kimi-k3");
    assert_eq!(decision.floor, Privacy::Private);
    // The cheaper, stronger-looking Opus is named, with why it was passed over.
    assert!(decision.skipped.iter().any(|s| s.model == "claude-opus-5-5"
        && matches!(
            s.cause,
            Cause::BelowFloor {
                needs: Privacy::Private,
                has: Privacy::Anonymized
            }
        )));
}

#[test]
fn a_run_on_an_anonymized_model_may_ask_opus() {
    let catalog = catalog();
    let decision = route(Step::Plan, &facts(&catalog, "claude-haiku-5-5", false));
    // Haiku is not in this catalog: nothing is known of the author, so the
    // floor is a TEE (fail closed).
    assert_eq!(decision.unwrap().model, "e2ee-kimi-k3-1-pro-p");
    let mut with_haiku = catalog.clone();
    with_haiku.push(cand(
        "claude-haiku-5-5",
        Privacy::Anonymized,
        true,
        (0.05, 0.22),
    ));
    let decision = route(Step::Plan, &facts(&with_haiku, "claude-haiku-5-5", false)).unwrap();
    assert_eq!(decision.model, "claude-opus-5-5");
}

#[test]
fn a_secret_sends_every_step_to_a_tee_whatever_the_run_uses() {
    let catalog = catalog();
    for step in [Step::Explore, Step::Plan, Step::Debug, Step::Edit] {
        let decision = route(step, &facts(&catalog, "claude-opus-5-5", true)).unwrap();
        assert_eq!(
            decision.privacy,
            Privacy::Tee,
            "{step:?} -> {}",
            decision.model
        );
    }
}

/// A deterministic spread of catalogs, authors and flags.
fn lcg(seed: &mut u64) -> u64 {
    *seed = seed
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    *seed >> 33
}

#[test]
fn the_router_never_goes_below_the_floor_over_generated_catalogs() {
    let base = catalog();
    let privacies = [Privacy::Anonymized, Privacy::Private, Privacy::Tee];
    let steps = [
        Step::Explore,
        Step::Plan,
        Step::Debug,
        Step::Edit,
        Step::Verdict,
    ];
    let mut seed = 7;
    let mut chosen = 0;
    for _ in 0..4000 {
        let mut catalog: Vec<Candidate> = Vec::new();
        for original in &base {
            if lcg(&mut seed).is_multiple_of(5) {
                continue;
            }
            let mut c = original.clone();
            c.privacy = privacies[(lcg(&mut seed) % 3) as usize];
            c.tools = !lcg(&mut seed).is_multiple_of(6);
            catalog.push(c);
        }
        if catalog.is_empty() {
            catalog.push(base[0].clone());
        }
        let author = catalog[(lcg(&mut seed) as usize) % catalog.len()]
            .id
            .clone();
        let sensitive = lcg(&mut seed).is_multiple_of(3);
        let step = steps[(lcg(&mut seed) % 5) as usize];
        let facts = Facts {
            catalog: &catalog,
            sensitive,
            author: &author,
            left_usd: [None, Some(0.0001), Some(0.5), Some(50.0)][(lcg(&mut seed) % 4) as usize],
        };
        let own = catalog.iter().find(|c| c.id == author).unwrap().privacy;
        if let Ok(decision) = route(step, &facts) {
            chosen += 1;
            assert!(
                decision.privacy >= own,
                "{decision:?} under the run's {own:?}"
            );
            if sensitive {
                assert_eq!(decision.privacy, Privacy::Tee);
            }
            if step == Step::Verdict {
                assert!(!crate::council::seats::model_family(&decision.model)
                    .eq_ignore_ascii_case(&crate::council::seats::model_family(&author)));
            }
            if let Some(left) = facts.left_usd {
                assert!(decision.est_usd <= left);
            }
        }
    }
    assert!(chosen > 500, "the generator reaches decisions ({chosen})");
}

#[test]
fn a_verdict_is_never_on_the_authors_family_and_says_so_when_nothing_else_is_left() {
    let catalog = catalog();
    let decision = route(Step::Verdict, &facts(&catalog, "kimi-k2-6", false)).unwrap();
    assert_eq!(decision.model, "e2ee-deepseek-v4-1-flash-1017");
    // Only the author's family served: a refusal, never the author.
    let only = vec![
        cand("kimi-k2-6", Privacy::Private, true, (0.41, 1.93)),
        cand("kimi-k3", Privacy::Private, true, (1.7, 8.4)),
    ];
    let refused = route(Step::Verdict, &facts(&only, "kimi-k2-6", false)).unwrap_err();
    assert!(refused
        .skipped
        .iter()
        .any(|s| s.model == "kimi-k3" && s.cause == Cause::SameFamilyAsAuthor));
}

#[test]
fn nothing_is_chosen_quietly_each_pass_over_has_its_cause() {
    let mut catalog = catalog();
    catalog.retain(|c| c.id != "kimi-k2-6");
    let decision = route(Step::Edit, &facts(&catalog, "kimi-k3", false)).unwrap();
    assert_eq!(decision.model, "e2ee-glm-5-3-p");
    assert_eq!(decision.skipped[0].model, "kimi-k2-6");
    assert_eq!(decision.skipped[0].cause, Cause::NotServed);
    // Over budget: the step is refused with every cause named.
    let tight = Facts {
        left_usd: Some(0.000_001),
        ..facts(&catalog, "kimi-k3", false)
    };
    let refused = route(Step::Edit, &tight).unwrap_err();
    assert_eq!(refused.skipped.len(), 3);
    assert!(refused
        .skipped
        .iter()
        .skip(1)
        .all(|s| matches!(s.cause, Cause::TooDear { .. })));
    assert!(refused.sentence().contains("kimi-k2-6"));
}

#[test]
fn a_model_without_tools_does_not_take_a_step_that_needs_them() {
    let mut catalog = catalog();
    for c in &mut catalog {
        if c.id == "kimi-k2-6" {
            c.tools = false;
        }
    }
    let decision = route(Step::Edit, &facts(&catalog, "kimi-k3", false)).unwrap();
    assert_ne!(decision.model, "kimi-k2-6");
    assert_eq!(decision.skipped[0].cause, Cause::NoTools);
}

// --- the oracle -----------------------------------------------------------

#[derive(Clone)]
enum Script {
    Answer(f64),
    Fail(Failure),
}

struct Scripted {
    catalog: Option<Vec<Candidate>>,
    script: Script,
    calls: AtomicU32,
    models: Mutex<Vec<String>>,
    /// What the guard could still be asked to hold while the call was out.
    seen_free: Mutex<Option<f64>>,
    guard: Mutex<Option<Arc<RunGuard>>>,
}

impl Scripted {
    fn new(script: Script) -> Self {
        Self {
            catalog: Some(catalog()),
            script,
            calls: AtomicU32::new(0),
            models: Mutex::new(Vec::new()),
            seen_free: Mutex::new(None),
            guard: Mutex::new(None),
        }
    }
}

impl Operator for Scripted {
    fn catalog(&self) -> Boxed<'_, Option<Vec<Candidate>>> {
        Box::pin(async { self.catalog.clone() })
    }
    fn chat(&self, body: serde_json::Value) -> Boxed<'_, Result<Reply, Failure>> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.models
                .lock()
                .unwrap()
                .push(body["model"].as_str().unwrap_or_default().to_string());
            if let Some(guard) = self.guard.lock().unwrap().clone() {
                // While the call is out, the hold is on the guard.
                let free = guard.try_reserve_side(1_000.0, 0.0);
                if let Some(free) = free {
                    guard.settle_side(free, 0.0);
                }
                *self.seen_free.lock().unwrap() = free;
            }
            match self.script.clone() {
                Script::Answer(cost) => Ok(Reply {
                    content: "Split the parser first.".into(),
                    cost_usd: cost,
                    ..Reply::default()
                }),
                Script::Fail(failure) => Err(failure),
            }
        })
    }
}

fn guard(budget: Option<f64>) -> Arc<RunGuard> {
    Arc::new(RunGuard::new("run-c86", Driver::App, budget, 0.0))
}

fn ask_req(question: &str) -> Request {
    Request {
        question: question.into(),
        context: String::new(),
        kind: "plan".into(),
    }
}

/// The marks' folder, in a folder of this test, held for its length.
fn marks_folder() -> (std::sync::MutexGuard<'static, ()>, tempfile::TempDir) {
    let held = crate::code::rules::secret_sessions::TEST_FOLDER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().unwrap();
    crate::code::rules::secret_sessions::use_dir(dir.path());
    crate::code::rules::secret_values::use_test_key();
    (held, dir)
}

fn run<T>(future: impl std::future::Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(future)
}

#[test]
fn the_ceiling_is_held_before_the_call_and_the_cost_counted_after() {
    let (_held, _dir) = marks_folder();
    let operator = Scripted::new(Script::Answer(0.0123));
    let guard = guard(Some(2.0));
    *operator.guard.lock().unwrap() = Some(guard.clone());
    let answer = run(oracle::ask(
        &operator,
        "run-c86-a",
        &guard,
        "kimi-k2-6",
        &[],
        &ask_req("How do I split the parser?"),
    ))
    .unwrap();
    assert_eq!(operator.calls.load(Ordering::SeqCst), 1);
    assert_eq!(answer.model, "kimi-k3");
    // During the call: the budget minus the hold was all that was free.
    let free = operator.seen_free.lock().unwrap().expect("a probe held");
    assert!(
        (free - (2.0 - answer.held_usd)).abs() < 1e-9 && answer.held_usd > 0.0,
        "free {free} held {}",
        answer.held_usd
    );
    // After: the cost is counted, the hold given back.
    assert!((guard.spent_usd() - 0.0123).abs() < 1e-9);
    let after = guard.try_reserve_side(1_000.0, 0.0).unwrap();
    assert!((after - (2.0 - 0.0123)).abs() < 1e-9);
    guard.settle_side(after, 0.0);
    // The agent reads a line the app wrote, then the advice, as `agent`.
    assert_eq!(answer.label, "agent");
    assert!(answer.text.starts_with("[Oracle: kimi-k3 answered"));
    assert!(answer.text.contains("not a permission"));
    assert!(answer.text.ends_with("Split the parser first."));
}

#[test]
fn without_a_budget_or_enough_left_nothing_leaves() {
    let (_held, _dir) = marks_folder();
    let operator = Scripted::new(Script::Answer(0.01));
    let none = guard(None);
    let refused = run(oracle::ask(
        &operator,
        "run-c86-b",
        &none,
        "kimi-k2-6",
        &[],
        &ask_req("Why?"),
    ));
    assert!(matches!(refused, Err(Error::NoBudget)));
    let small = guard(Some(0.001));
    let refused = run(oracle::ask(
        &operator,
        "run-c86-c",
        &small,
        "kimi-k2-6",
        &[],
        &ask_req("Why?"),
    ));
    assert!(
        matches!(
            refused,
            Err(Error::NoModel(_) | Error::NotEnoughLeft { .. })
        ),
        "{refused:?}"
    );
    assert_eq!(
        operator.calls.load(Ordering::SeqCst),
        0,
        "no call without its hold"
    );
    assert!(small.spent_usd().abs() < f64::EPSILON);
}

#[test]
fn a_hold_the_run_cannot_cover_is_refused_by_the_guard_itself() {
    let (_held, _dir) = marks_folder();
    let operator = Scripted::new(Script::Answer(0.01));
    // Plenty by the router's estimate, but another side call holds nearly all.
    let busy = guard(Some(0.3));
    let held = busy.try_reserve_side(0.29, 0.0).unwrap();
    let refused = run(oracle::ask(
        &operator,
        "run-c86-d",
        &busy,
        "kimi-k2-6",
        &[],
        &ask_req("Why?"),
    ));
    assert!(
        matches!(
            refused,
            Err(Error::NotEnoughLeft { .. } | Error::NoModel(_))
        ),
        "{refused:?}"
    );
    assert_eq!(operator.calls.load(Ordering::SeqCst), 0);
    busy.settle_side(held, 0.0);
}

#[test]
fn a_refused_model_ends_the_call_with_its_cause_and_no_other_is_tried() {
    let (_held, _dir) = marks_folder();
    let operator = Scripted::new(Script::Fail(Failure::ModelRefused));
    let guard = guard(Some(2.0));
    let refused = run(oracle::ask(
        &operator,
        "run-c86-e",
        &guard,
        "kimi-k2-6",
        &[],
        &ask_req("Why?"),
    ));
    match refused {
        Err(Error::ModelRefused(model)) => assert_eq!(model, "kimi-k3"),
        other => panic!("{other:?}"),
    }
    assert_eq!(operator.calls.load(Ordering::SeqCst), 1, "no second model");
    assert!(
        guard.spent_usd().abs() < f64::EPSILON,
        "a refusal costs nothing"
    );
}

#[test]
fn a_call_that_timed_out_is_counted_at_its_ceiling() {
    let (_held, _dir) = marks_folder();
    let operator = Scripted::new(Script::Fail(Failure::Timeout));
    let guard = guard(Some(2.0));
    let refused = run(oracle::ask(
        &operator,
        "run-c86-f",
        &guard,
        "kimi-k2-6",
        &[],
        &ask_req("Why?"),
    ));
    assert!(matches!(refused, Err(Error::Failed(Failure::Timeout))));
    assert!(guard.spent_usd() > 0.0, "the operator may have billed it");
}

#[test]
fn a_question_that_carries_a_secret_goes_to_a_tee_only() {
    let (_held, _dir) = marks_folder();
    let operator = Scripted::new(Script::Answer(0.01));
    let guard = guard(Some(2.0));
    let question = format!(
        "{} DATABASE_URL=postgres://u:p@h/db",
        crate::code::rules::secret_sessions::MARK
    );
    let answer = run(oracle::ask(
        &operator,
        "run-c86-g",
        &guard,
        "kimi-k2-6",
        &[],
        &ask_req(&question),
    ))
    .unwrap();
    assert_eq!(answer.model, "e2ee-kimi-k3-1-pro-p");
    assert_eq!(*operator.models.lock().unwrap(), ["e2ee-kimi-k3-1-pro-p"]);
}

#[test]
fn a_catalog_that_cannot_be_read_asks_nothing() {
    let (_held, _dir) = marks_folder();
    let mut operator = Scripted::new(Script::Answer(0.01));
    operator.catalog = None;
    let guard = guard(Some(2.0));
    let refused = run(oracle::ask(
        &operator,
        "run-c86-h",
        &guard,
        "kimi-k2-6",
        &[],
        &ask_req("Why?"),
    ));
    assert!(matches!(refused, Err(Error::NoCatalog)));
    assert_eq!(operator.calls.load(Ordering::SeqCst), 0);
}

#[test]
fn a_run_has_a_bounded_number_of_questions() {
    let (_held, _dir) = marks_folder();
    let operator = Scripted::new(Script::Answer(0.0001));
    let guard = guard(Some(50.0));
    let max = super::rules::table().unwrap().oracle.max_calls_per_run;
    for _ in 0..max {
        run(oracle::ask(
            &operator,
            "run-c86-i",
            &guard,
            "kimi-k2-6",
            &[],
            &ask_req("Why?"),
        ))
        .unwrap();
    }
    let refused = run(oracle::ask(
        &operator,
        "run-c86-i",
        &guard,
        "kimi-k2-6",
        &[],
        &ask_req("Why?"),
    ));
    assert!(matches!(refused, Err(Error::TooMany)));
}

#[test]
fn an_oversized_question_is_refused_before_anything() {
    let (_held, _dir) = marks_folder();
    let operator = Scripted::new(Script::Answer(0.01));
    let guard = guard(Some(2.0));
    let huge = "x".repeat(super::rules::table().unwrap().oracle.max_question_bytes + 1);
    let refused = run(oracle::ask(
        &operator,
        "run-c86-j",
        &guard,
        "kimi-k2-6",
        &[],
        &ask_req(&huge),
    ));
    assert!(matches!(refused, Err(Error::Invalid(_))));
    let mut verdict = ask_req("Is this check right?");
    verdict.kind = "verdict".into();
    let refused = run(oracle::ask(
        &operator,
        "run-c86-j",
        &guard,
        "kimi-k2-6",
        &[],
        &verdict,
    ));
    assert!(
        matches!(refused, Err(Error::Invalid(_))),
        "the oracle gives no verdict"
    );
    assert_eq!(operator.calls.load(Ordering::SeqCst), 0);
}

// --- a counsel, never a permission ------------------------------------------

#[test]
fn the_oracles_text_is_untrusted_for_auto() {
    use crate::code::auto::labels::{label_of, TrustLabel};
    assert_eq!(label_of("mcp__subrosa_code__ask_oracle"), TrustLabel::Agent);
    assert!(!TrustLabel::Agent.trusted());
}

fn code_lines(source: &str) -> String {
    source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_oracle_names_no_approval_no_rule_writer_and_no_run_start() {
    for (name, source) in [
        ("oracle.rs", include_str!("oracle.rs")),
        ("service_route.rs", include_str!("service_route.rs")),
        ("window.rs", include_str!("window.rs")),
        ("mod.rs", include_str!("mod.rs")),
    ] {
        let code = code_lines(source);
        for word in [
            "PersonGesture",
            "desk_card",
            "rules::keep",
            "session::keep",
            "approvals",
            "approval::",
            "respond(",
            "runs::create",
            "start_run",
        ] {
            assert!(!code.contains(word), "{name} names {word}");
        }
    }
}

#[test]
fn no_verdict_of_the_council_or_a_check_asks_the_oracle_or_the_router() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for folder in ["council", "code/checks", "code/auto"] {
        let mut stack = vec![root.join(folder)];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    let code = code_lines(&std::fs::read_to_string(&path).unwrap());
                    assert!(
                        !code.contains("router::") && !code.contains("ask_oracle"),
                        "{} reaches the router",
                        path.display()
                    );
                }
            }
        }
    }
}

#[test]
fn the_mcp_tool_and_the_route_exist_together() {
    let py = include_str!("../../hermes/subrosa_code_mcp.py");
    assert!(py.contains("\"name\": \"ask_oracle\""));
    assert!(py.contains("\"ask_oracle\": \"/structure/oracle\""));
    assert!(include_str!("../structure/mod.rs").contains("\"/structure/oracle\""));
}

// --- who is asking ------------------------------------------------------------

use super::window::{self, Caller};

/// A folder token bought for `spawn`, as the MCP server claims it.
fn token_for(folder: &std::path::Path, spawn: &str) -> String {
    let ticket = crate::code::structure::issue_ticket_for(
        &folder.canonicalize().unwrap(),
        Some(spawn.into()),
    );
    let claim = run(crate::code::structure::route(
        "POST",
        "/structure/claim",
        serde_json::json!({ "ticket": ticket })
            .to_string()
            .as_bytes(),
        None,
        false,
    ))
    .unwrap();
    format!("Bearer {}", claim.1["token"].as_str().unwrap())
}

fn call_oracle(bearer: &str) -> (u16, serde_json::Value) {
    run(crate::code::structure::route(
        "POST",
        "/structure/oracle",
        br#"{"question":"How do I split the parser?","kind":"plan"}"#,
        Some(bearer),
        false,
    ))
    .unwrap()
}

/// The print of the question `call_oracle` asks.
fn q_print() -> String {
    window::fingerprint(&serde_json::json!({"question":"How do I split the parser?","kind":"plan"}))
        .unwrap()
}

fn caller(run_id: &str, session: &str) -> Caller {
    Caller {
        run_id: run_id.into(),
        lineage: vec![session.into()],
    }
}

fn live_guard(run_id: &str, session: &str) -> Arc<RunGuard> {
    let guard = Arc::new(RunGuard::new(run_id, Driver::App, Some(2.0), 0.0));
    crate::code::guard::register(session, guard.clone());
    super::author::note(run_id, "kimi-k2-6");
    guard
}

#[test]
fn two_runs_in_one_folder_never_take_each_others_call() {
    let (_held, _marks) = marks_folder();
    let folder = tempfile::tempdir().unwrap();
    let (guard_a, guard_b) = (
        live_guard("run-c86-A", "sess-c86-A"),
        live_guard("run-c86-B", "sess-c86-B"),
    );
    super::transport::install(Arc::new(Scripted::new(Script::Answer(0.02))));
    let (token_a, token_b) = (
        token_for(folder.path(), "spawn-A"),
        token_for(folder.path(), "spawn-B"),
    );
    // The plugin of spawn B reported B's call: only B's token reaches B.
    assert!(window::open(
        "spawn-B",
        "call-1",
        caller("run-c86-B", "sess-c86-B"),
        &q_print()
    ));
    let (status, _) = call_oracle(&token_a);
    assert_eq!(status, 409, "A's token finds no call of its own");
    assert!(guard_a.spent_usd().abs() < f64::EPSILON && guard_b.spent_usd().abs() < f64::EPSILON);
    let (status, _) = call_oracle(&token_b);
    assert_eq!(status, 200);
    assert!((guard_b.spent_usd() - 0.02).abs() < 1e-9);
    assert!(
        guard_a.spent_usd().abs() < f64::EPSILON,
        "never charged to the other run"
    );
    // A window serves once.
    assert_eq!(call_oracle(&token_b).0, 409);
    // And A's own call, reported by A's spawn, is A's.
    assert!(window::open(
        "spawn-A",
        "call-2",
        caller("run-c86-A", "sess-c86-A"),
        &q_print()
    ));
    assert_eq!(call_oracle(&token_a).0, 200);
    assert!((guard_a.spent_usd() - 0.02).abs() < 1e-9);
    assert!((guard_b.spent_usd() - 0.02).abs() < 1e-9);
    for s in ["sess-c86-A", "sess-c86-B"] {
        crate::code::guard::unregister(s);
    }
}

#[test]
fn an_unknown_caller_asks_nothing_and_charges_nothing() {
    let (_held, _marks) = marks_folder();
    let folder = tempfile::tempdir().unwrap();
    let guard = live_guard("run-c86-U", "sess-c86-U");
    let operator = Arc::new(Scripted::new(Script::Answer(0.02)));
    super::transport::install(operator.clone());
    // A token without a spawn, a token with no window, a refused token.
    let no_spawn = {
        let ticket = crate::code::structure::issue_ticket(&folder.path().canonicalize().unwrap());
        let claim = run(crate::code::structure::route(
            "POST",
            "/structure/claim",
            serde_json::json!({"ticket": ticket}).to_string().as_bytes(),
            None,
            false,
        ))
        .unwrap();
        format!("Bearer {}", claim.1["token"].as_str().unwrap())
    };
    assert_eq!(call_oracle(&no_spawn).0, 409);
    assert_eq!(call_oracle(&token_for(folder.path(), "spawn-U")).0, 409);
    assert_eq!(call_oracle("Bearer nope").0, 401);
    // Two calls open at once: which is asking cannot be told, none is consumed.
    window::open(
        "spawn-U2",
        "c1",
        caller("run-c86-U", "sess-c86-U"),
        &q_print(),
    );
    window::open(
        "spawn-U2",
        "c2",
        caller("run-c86-U", "sess-c86-U2"),
        &q_print(),
    );
    let token = token_for(folder.path(), "spawn-U2");
    assert_eq!(call_oracle(&token).0, 409);
    assert_eq!(
        window::open_count("spawn-U2"),
        0,
        "a refusal frees its windows"
    );
    window::open(
        "spawn-U2",
        "c1",
        caller("run-c86-U", "sess-c86-U"),
        &q_print(),
    );
    window::open(
        "spawn-U2",
        "c2",
        caller("run-c86-U", "sess-c86-U2"),
        &q_print(),
    );
    assert_eq!(
        window::take("spawn-U2", &q_print()),
        Err(window::Unknown::Several)
    );
    assert_eq!(operator.calls.load(Ordering::SeqCst), 0);
    assert!(guard.spent_usd().abs() < f64::EPSILON);
    window::close_spawn("spawn-U2");
    crate::code::guard::unregister("sess-c86-U");
}

#[test]
fn a_sensitive_session_always_gets_a_tee() {
    let (_held, _marks) = marks_folder();
    let folder = tempfile::tempdir().unwrap();
    let guard = live_guard("run-c86-S", "sess-c86-S");
    let operator = Arc::new(Scripted::new(Script::Answer(0.02)));
    super::transport::install(operator.clone());
    // The caller's own session read a secret.
    crate::code::rules::secret_sessions::mark("sess-c86-S");
    assert!(window::open(
        "spawn-S",
        "c1",
        caller("run-c86-S", "sess-c86-S"),
        &q_print()
    ));
    let (status, body) = call_oracle(&token_for(folder.path(), "spawn-S"));
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["model"], "e2ee-kimi-k3-1-pro-p");
    // A child session of the caller's lineage that read one, too.
    crate::code::rules::secret_sessions::forget(&["sess-c86-S"]);
    crate::code::rules::secret_sessions::mark("sess-c86-child");
    assert!(window::open(
        "spawn-S",
        "c2",
        Caller {
            run_id: "run-c86-S".into(),
            lineage: vec!["sess-c86-X".into(), "sess-c86-child".into()]
        },
        &q_print()
    ));
    let (status, body) = call_oracle(&token_for(folder.path(), "spawn-S"));
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["model"], "e2ee-kimi-k3-1-pro-p");
    assert_eq!(
        *operator.models.lock().unwrap(),
        ["e2ee-kimi-k3-1-pro-p", "e2ee-kimi-k3-1-pro-p"]
    );
    drop(guard);
    crate::code::rules::secret_sessions::forget(&["sess-c86-child"]);
    crate::code::guard::unregister("sess-c86-S");
}

#[test]
fn only_the_oracles_own_call_opens_a_window() {
    window::close_spawn("spawn-W");
    let body = |tool: &str| {
        serde_json::json!({"tool_name": tool, "tool_call_id": "c9", "args_sha256": q_print()})
            .to_string()
    };
    window::note_check(
        body("read_file").as_bytes(),
        Some("run-W"),
        &["s".into()],
        Some("spawn-W"),
    );
    assert_eq!(
        window::take("spawn-W", &q_print()),
        Err(window::Unknown::None)
    );
    // No run, or no spawn, is no window.
    window::note_check(
        body(window::TOOL).as_bytes(),
        None,
        &["s".into()],
        Some("spawn-W"),
    );
    window::note_check(
        body(window::TOOL).as_bytes(),
        Some("run-W"),
        &["s".into()],
        None,
    );
    assert_eq!(
        window::take("spawn-W", &q_print()),
        Err(window::Unknown::None)
    );
    window::note_check(
        body(window::TOOL).as_bytes(),
        Some("run-W"),
        &["s".into()],
        Some("spawn-W"),
    );
    assert_eq!(window::take("spawn-W", &q_print()).unwrap().run_id, "run-W");
}

/// The models the app chooses by itself are frozen in `scripts/served-models.json`,
/// which `scripts/served_models_check.py` compares to the public catalog. A rule
/// that names a model outside the list was never checked against what is served.
#[test]
fn every_model_the_rules_name_is_in_the_frozen_served_list() {
    const FROZEN: &str = include_str!("../../../../scripts/served-models.json");
    let frozen: serde_json::Value = serde_json::from_str(FROZEN).unwrap();
    let listed: std::collections::HashSet<&str> = frozen["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["file"] == "src/lib/code/router-rules.json")
        .map(|entry| entry["id"].as_str().unwrap())
        .collect();
    let rules: serde_json::Value =
        serde_json::from_str(include_str!("../../../../src/lib/code/router-rules.json")).unwrap();
    for (step, rule) in rules["steps"].as_object().unwrap() {
        for model in rule["models"].as_array().unwrap() {
            let model = model.as_str().unwrap();
            assert!(listed.contains(model), "{step} names {model}, not frozen");
        }
    }
    assert!(!listed.contains("kimi-k2-7-code"));
}
