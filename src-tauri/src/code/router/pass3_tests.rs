//! Lot C8.6, third pass: what the second confirmation left (B1 to B3, the
//! app run without a budget, the surcount on a connect timeout). Each test
//! here fails on the code of the second pass or does not compile there (the
//! functions it reaches did not exist): the mutants of the campaign say which
//! line each one guards.

use std::time::Duration;

use super::oracle::{self, Error};
use super::pass2_tests::{
    answer, catalog, counted_with, guard, marks, ok, req, run, Hybrid, Server, REAL_USD,
};
use super::transport::{
    failure_of, oracle_client, send_failure, ORACLE_CONNECT_TIMEOUT, ORACLE_TIMEOUT,
};
use crate::code::auto::judge::Failure;
use crate::code::provenance::tests::{new_run, pool};
use crate::i18n::{with_locale, Locale};

// --- B1: a run followed again keeps its count and its author -----------------

async fn set(pool: &sqlx_sqlite::SqlitePool, id: &str, asked: i64) {
    sqlx::query::query(
        "UPDATE code_runs SET oracle_questions = ?2, model = 'kimi-k3' WHERE id = ?1",
    )
    .bind(id)
    .bind(asked)
    .execute(pool)
    .await
    .unwrap();
}

/// What a restart does to the process: the pool, the counts and the authors
/// it had noted are gone, and only the database is left.
fn restart(id: &str) {
    oracle::clear_pool();
    oracle::forget_memory();
    super::author::forget(id);
}

#[test]
fn a_run_followed_after_a_restart_still_refuses_the_thirteenth_question() {
    let (_h, _d) = marks();
    let server = Server::start(|_| ok(vec![("x-carpe-cost-usdc-micro", "1000")], answer(100, 100)));
    let op = Hybrid::new(server.port, catalog());
    run(async {
        let pool = pool().await;
        new_run(&pool, "run-p3-b1", "/work/p3").await;
        let max = super::rules::table().unwrap().oracle.max_calls_per_run;
        set(&pool, "run-p3-b1", i64::from(max)).await;
        restart("run-p3-b1");
        // The restart followed the run again, as `ensure_live` does: it
        // creates nothing.
        crate::code::commands::followed_row(&pool, "run-p3-b1")
            .await
            .unwrap();
        let asked = oracle::ask(
            &op,
            "run-p3-b1",
            &guard(50.0),
            "kimi-k3",
            &[],
            &req("Why?", ""),
        )
        .await;
        assert!(matches!(asked, Err(Error::TooMany)), "{asked:?}");
        assert!(
            server.bodies().is_empty(),
            "nothing left for a refused question"
        );
    });
    oracle::clear_pool();
}

#[test]
fn a_run_followed_after_a_restart_still_knows_its_author() {
    run(async {
        let pool = pool().await;
        new_run(&pool, "run-p3-b1a", "/work/p3").await;
        set(&pool, "run-p3-b1a", 0).await;
        restart("run-p3-b1a");
        assert_eq!(super::author::of("run-p3-b1a"), None);
        crate::code::commands::followed_row(&pool, "run-p3-b1a")
            .await
            .unwrap();
        assert_eq!(super::author::of("run-p3-b1a").as_deref(), Some("kimi-k3"));
    });
    oracle::clear_pool();
}

#[test]
fn a_run_that_is_over_is_not_followed_and_learns_nothing() {
    run(async {
        let pool = pool().await;
        new_run(&pool, "run-p3-over", "/work/p3").await;
        sqlx::query::query("UPDATE code_runs SET status = 'stopped' WHERE id = 'run-p3-over'")
            .execute(&pool)
            .await
            .unwrap();
        restart("run-p3-over");
        let refused = crate::code::commands::followed_row(&pool, "run-p3-over").await;
        assert_eq!(refused.unwrap_err().code, "code_timeline_not_running");
        assert_eq!(super::author::of("run-p3-over"), None);
        assert!(crate::code::commands::followed_row(&pool, "no-such-run")
            .await
            .is_err());
    });
    oracle::clear_pool();
}

/// A created run and a followed run take the same path: the one function,
/// called from both, never a copy of it.
#[test]
fn a_created_run_and_a_followed_run_adopt_the_same_way() {
    let runs = include_str!("../runs.rs");
    let commands = include_str!("../commands.rs");
    let create = &runs[runs.find("pub async fn create(").unwrap()..];
    assert!(create[..create.find("mirrored(pool, run.id)").unwrap()]
        .contains("adopt(pool, run.id, run.model)"));
    let followed = &commands[commands.find("pub(crate) async fn followed_row(").unwrap()..];
    assert!(followed[..followed.find("\n}\n").unwrap()].contains("runs::adopt("));
    let live = &commands[commands.find("pub(crate) async fn ensure_live(").unwrap()..];
    assert!(live[..live.find("\n}\n").unwrap()].contains("followed_row(&pool, run_id)"));
    // Neither installs the pool or the author by itself.
    for source in [create, followed] {
        let body = &source[..source.find("\n}\n").unwrap()];
        assert!(!body.contains("use_pool(") && !body.contains("author::note("));
    }
}

// --- B2: a true header is counted as it is -------------------------------------

#[test]
fn a_header_at_the_tokens_price_is_counted_as_it_is() {
    let (_h, _d) = marks();
    let (counted, _) = counted_with(
        vec![("x-carpe-cost-usdc-micro", "110000")],
        answer(30_000, 4_000),
        "run-p3-h1",
    );
    assert!(
        (counted - REAL_USD).abs() < 1e-9,
        "counted {counted}, the bill is {REAL_USD}"
    );
}

#[test]
fn a_header_above_the_tokens_price_is_counted_as_it_is() {
    let (_h, _d) = marks();
    let (counted, _) = counted_with(
        vec![("x-carpe-cost-usdc-micro", "200000")],
        answer(30_000, 4_000),
        "run-p3-h2",
    );
    assert!((counted - 0.2).abs() < 1e-9, "{counted}");
}

#[test]
fn a_header_under_the_tokens_price_is_counted_at_the_estimate_with_its_margin() {
    let (_h, _d) = marks();
    for micro in ["50000", "1", "109000"] {
        let (counted, _) = counted_with(
            vec![("x-carpe-cost-usdc-micro", micro)],
            answer(30_000, 4_000),
            &format!("run-p3-h3-{micro}"),
        );
        assert!(
            (counted - REAL_USD * oracle::ESTIMATE_FACTOR).abs() < 1e-9,
            "{micro}: {counted}"
        );
    }
}

#[test]
fn the_figure_the_agent_reads_is_the_figure_counted_for_a_true_header() {
    let (_h, _d) = marks();
    let server = Server::start(|_| {
        ok(
            vec![("x-carpe-cost-usdc-micro", "110000")],
            answer(30_000, 4_000),
        )
    });
    let op = Hybrid::new(server.port, catalog());
    let got = run(oracle::ask(
        &op,
        "run-p3-h4",
        &guard(5.0),
        "claude-haiku-5-5",
        &[],
        &req("How?", ""),
    ))
    .unwrap();
    assert!((got.cost_usd - 0.11).abs() < 1e-9, "{}", got.cost_usd);
    assert!(got.text.contains("0.11"), "{}", got.text);
}

// --- the app run without a budget ----------------------------------------------

#[test]
fn an_app_run_is_guarded_at_the_default_budget_and_the_oracle_counts_against_it() {
    use crate::code::runs::{self, NewRun, Source};
    let (_h, _d) = marks();
    let server = Server::start(|_| ok(vec![("x-carpe-cost-usdc-micro", "1000")], answer(100, 100)));
    let op = Hybrid::new(server.port, catalog());
    // Exactly the row `start_app_run` creates: no budget of its own.
    let start = include_str!("../commands.rs");
    let start = &start[start.find("pub(crate) async fn start_app_run(").unwrap()..];
    assert!(start[..start.find("\n}\n").unwrap()].contains("budget_usd: None,"));
    run(async {
        let pool = pool().await;
        runs::create(
            &pool,
            &NewRun {
                id: "run-p3-app",
                folder: "/work/p3",
                session_id: Some("chat-p3"),
                engine: "hermes",
                mode: "plan",
                model: Some("kimi-k3"),
                budget_usd: None,
                source: Source::App,
            },
        )
        .await
        .unwrap();
        let row = runs::get(&pool, "run-p3-app").await.unwrap();
        let guard = crate::code::guard::commands::guard_of_row("run-p3-app", row.as_ref());
        assert_eq!(
            guard.budget_usd(),
            Some(crate::code::guard::DEFAULT_APP_BUDGET_USD)
        );
        let served = oracle::ask(&op, "run-p3-app", &guard, "kimi-k3", &[], &req("Why?", "")).await;
        assert!(served.is_ok(), "{served:?}");
        // The guard `attach` registers is the one of that function (through
        // `register_from_row`, which a test below runs for real).
        let registered = include_str!("../guard/commands.rs");
        let registered = &registered[registered.find("fn register_from_row(").unwrap()..];
        assert!(registered[..registered.find("\n}\n").unwrap()].contains("guard_of_row("));
    });
    oracle::clear_pool();
}

#[test]
fn a_refusal_for_want_of_a_budget_says_why_and_where_to_set_one_in_every_language() {
    let english = Error::NoBudget.sentence();
    assert!(
        english.contains("budget") && english.contains("Run budget in dollars"),
        "{english}"
    );
    // The words of the run bar's own field, as each catalog writes them.
    for (locale, label) in [
        (Locale::Fr, "Budget du run en dollars"),
        (Locale::De, "Lauf-Budget in Dollar"),
        (Locale::It, "Budget dell'esecuzione in dollari"),
        (Locale::Es, "Presupuesto de la ejecución en dólares"),
        (Locale::PtBr, "Orçamento da execução em dólares"),
    ] {
        let said = with_locale(locale, || Error::NoBudget.sentence());
        assert_ne!(said, english, "{locale:?} is not translated");
        assert!(said.contains(label), "{locale:?}: {said}");
    }
}

// --- a connect timeout sent nothing --------------------------------------------

#[test]
fn only_a_line_that_connected_counts_the_whole_hold() {
    assert!(matches!(failure_of(true, false), Failure::Unreachable));
    // Out of time connecting: nothing was sent.
    assert!(matches!(failure_of(true, true), Failure::Unreachable));
    assert!(matches!(failure_of(false, true), Failure::Timeout));
    assert!(matches!(failure_of(false, false), Failure::Timeout));
    assert!(!oracle::counted_in_full(&failure_of(true, true)));
    assert!(oracle::counted_in_full(&failure_of(false, true)));
}

/// A connection that goes nowhere, read through the real client: whatever
/// the machine's network does with it (a timeout, an unreachable network),
/// it never connected, so nothing is counted.
#[test]
fn a_real_connection_that_never_connects_counts_nothing() {
    let outcome = run(async {
        crate::http_client::credentialed(Duration::from_secs(5))
            .connect_timeout(Duration::from_millis(300))
            .build()
            .unwrap()
            .post("http://10.255.255.1:81/v1/chat/completions")
            .send()
            .await
    });
    let error = outcome.expect_err("nothing answers there");
    assert!(error.is_connect(), "{error:?}");
    assert!(matches!(send_failure(&error), Failure::Unreachable));
}

// --- end of lot C8.6: D1, D2 and M13 -------------------------------------------

/// The client the product builds for the oracle has its own, shorter wait to
/// connect: a connection that is never made ends as a connect error (nothing
/// sent, nothing counted) well before the 80 s of the whole call, whatever the
/// machine's network does with it.
#[test]
fn the_products_oracle_client_gives_up_connecting_before_the_whole_call_ends() {
    assert!(ORACLE_CONNECT_TIMEOUT < ORACLE_TIMEOUT);
    let started = std::time::Instant::now();
    let outcome = run(async {
        oracle_client()
            .unwrap()
            .post("http://10.255.255.1:81/v1/chat/completions")
            .send()
            .await
    });
    let error = outcome.expect_err("nothing answers there");
    assert!(error.is_connect(), "{error:?}");
    assert!(matches!(send_failure(&error), Failure::Unreachable));
    assert!(
        started.elapsed() < ORACLE_CONNECT_TIMEOUT + Duration::from_secs(10),
        "waited {:?}",
        started.elapsed()
    );
    assert!(!oracle::counted_in_full(&send_failure(&error)));
}

/// The operator's figure is an integer of micro-dollars: one that rounds the
/// true price DOWN (by under a micro-dollar) is the bill and is counted as it
/// is, while one a whole micro-dollar short is not believed.
#[test]
fn a_true_header_rounded_down_by_the_operator_is_counted_as_it_is() {
    let (_h, _d) = marks();
    // 1 001 tokens in at 2.2 and 1 000 out at 11.0 per million: 13 202.2 micro.
    let (counted, _) = counted_with(
        vec![("x-carpe-cost-usdc-micro", "13202")],
        answer(1_001, 1_000),
        "run-p3-d1a",
    );
    assert!((counted - 0.013_202).abs() < 1e-9, "{counted}");
    let (counted, _) = counted_with(
        vec![("x-carpe-cost-usdc-micro", "13200")],
        answer(1_001, 1_000),
        "run-p3-d1b",
    );
    assert!(
        (counted - 0.013_202_2 * oracle::ESTIMATE_FACTOR).abs() < 1e-9,
        "{counted}"
    );
}

/// What `attach` registers is the guard of the row it read, with the budget
/// the person set and what the run already spent, never the default.
#[test]
fn what_attach_registers_carries_the_budget_and_spend_of_the_row() {
    use crate::code::runs::{self, NewRun, Source};
    run(async {
        let pool = pool().await;
        runs::create(
            &pool,
            &NewRun {
                id: "run-p3-att",
                folder: "/work/p3",
                session_id: Some("chat-p3-att"),
                engine: "hermes",
                mode: "plan",
                model: Some("kimi-k3"),
                budget_usd: Some(0.75),
                source: Source::App,
            },
        )
        .await
        .unwrap();
        let row = runs::get(&pool, "run-p3-att").await.unwrap();
        crate::code::guard::commands::register_from_row("chat-p3-att", "run-p3-att", row.as_ref());
        let guard = crate::code::guard::guard_for("chat-p3-att").unwrap();
        assert_eq!(guard.budget_usd(), Some(0.75));
        crate::code::guard::unregister("chat-p3-att");
    });
    // `attach` hands the row it read to that function, whole.
    let attach = include_str!("../guard/commands.rs");
    let attach = &attach[attach.find("pub(crate) async fn attach(").unwrap()..];
    assert!(attach[..attach.find("\n}\n").unwrap()]
        .contains("register_from_row(session_id, run_id, row.as_ref())"));
}
