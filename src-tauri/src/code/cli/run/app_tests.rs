//! The run made in the app (lot C7.6, pass 3): what it refuses before it
//! begins, by the code that refuses it.

use super::*;

fn args() -> RunArgs {
    match crate::code::cli::args::parse(
        [
            "run",
            "--dir",
            "/work/app",
            "--model",
            "m",
            "--budget",
            "1",
            "--prompt",
            "p",
            "--data-dir",
            "/data",
        ]
        .map(String::from)
        .to_vec(),
    )
    .unwrap()
    {
        crate::code::cli::args::Invocation::Run(run) => run,
        other => panic!("{other:?}"),
    }
}

fn host() -> AppHost {
    let (_stop, stops) = watch::channel(0_u32);
    AppHost {
        stops,
        team: None,
        runtime: None,
        forwarded: Default::default(),
        key: None,
    }
}

/// A turn in the app runs on the agent runtime of the app: another engine is
/// refused before anything is read or started.
#[tokio::test]
async fn a_run_in_the_app_is_refused_for_an_engine_that_is_not_the_runtime_of_the_app() {
    let mut other = args();
    other.engine = Engine::Opencode;
    let refused = run_in_app(other, "p".into(), "/data".into(), host())
        .await
        .unwrap_err();
    assert_eq!(
        refused,
        "A team's turn runs on the agent runtime of the app."
    );
}

/// An empty prompt is no turn: refused before the data folder is read.
#[tokio::test]
async fn a_run_in_the_app_is_refused_for_an_empty_prompt() {
    for empty in ["", "   ", "\n\t"] {
        let refused = run_in_app(args(), empty.into(), "/data".into(), host())
            .await
            .unwrap_err();
        assert_eq!(refused, "The prompt is empty.", "{empty:?}");
    }
}

/// In the app the run reads its own ledger, and on the command line the
/// process's (pass 3, D3): a completion recorded outside the run's scope is
/// not what the run costs.
#[tokio::test]
async fn a_run_in_the_app_reads_its_own_ledger_and_the_command_line_the_process() {
    use crate::carpe_diem::cache_stats::{self, TurnUsage};
    let ledger = cache_stats::new_run_ledger();
    let usage = |cost| TurnUsage {
        prompt_tokens: 10,
        completion_tokens: 2,
        cost_usdc_micro: cost,
        cost_reported: true,
        ..Default::default()
    };
    cache_stats::scoped(ledger.clone(), async { cache_stats::record(usage(3_000)) }).await;
    cache_stats::record(usage(50_000));
    let own = stats_of(&Some(ledger));
    assert_eq!((own.turns, own.cost_usdc_micro), (1, 3_000));
    let process = stats_of(&None);
    assert!(
        process.turns >= 2 && process.cost_usdc_micro >= 53_000,
        "{process:?}"
    );
}
