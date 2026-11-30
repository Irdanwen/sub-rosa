//! Lot C8.6, the oracle investigation: the catalog the oracle reads is the
//! one the sidecar publishes, in CREDITS (1 credit is $0.001, `june-api`'s
//! `CREDITS_PER_USD`), not in dollars. Until now every test handed the
//! router candidates already priced in dollars, so nothing ever went through
//! `Candidate::from_dto`, the function the binary calls: it divided by 100,
//! ten times the real price, and with the real table and a $0.50 task no
//! consulting model fitted any run (a Kimi K3 consultation "cost" $1.03 of a
//! $0.50 budget). The paid bench of 2026-11-30 could not have used the
//! oracle even if its agent had asked.

use serde_json::json;

use super::oracle;
use super::pass2_tests::{answer, guard, marks, ok, req, run, Hybrid, Server};
use super::Candidate;
use crate::june_api::ModelDto;

/// A text model as the sidecar's `/v1/models` publishes it: credits per
/// million tokens (the real table of 2026-11-30 at the operator's 0.55
/// multiplier, rounded up as `credits_per_million_units` does).
fn published(id: &str, privacy: &str, input: u64, output: u64) -> ModelDto {
    serde_json::from_value(json!({
        "provider": "venice",
        "id": id,
        "name": id,
        "modelType": "text",
        "privacy": privacy,
        "pricing": null,
        "contextTokens": 200_000,
        "traits": [],
        "capabilities": ["supportsFunctionCalling"],
        "priceUnit": "tokens",
        "priceDescription": "",
        "creditsPerMillionSeconds": null,
        "inputCreditsPerMillionTokens": input,
        "outputCreditsPerMillionTokens": output,
    }))
    .expect("the sidecar's model row")
}

/// The catalog as `CarpeOperator::catalog` builds it: through `from_dto`.
fn live_catalog() -> Vec<Candidate> {
    [
        published("claude-opus-5-5", "anonymized", 2_200, 11_000),
        published("kimi-k3", "private", 2_063, 10_313),
        published("e2ee-kimi-k3-1-pro-p", "private", 1_375, 6_875),
        published("kimi-k2-7-code", "private", 413, 1_925),
    ]
    .iter()
    .map(Candidate::from_dto)
    .collect()
}

#[test]
fn a_published_price_in_credits_reads_as_the_dollars_it_is() {
    let k3 = live_catalog()
        .into_iter()
        .find(|c| c.id == "kimi-k3")
        .unwrap();
    let (input, output) = k3.rates.unwrap();
    // $2.0625 and $10.3125 per million tokens, to the credit's rounding.
    assert!((input - 2.063).abs() < 1e-9, "{input}");
    assert!((output - 10.313).abs() < 1e-9, "{output}");
}

#[test]
fn the_unit_is_the_one_the_sidecar_publishes() {
    // `from_dto` and `june-api` must name the same credit: the sidecar turns
    // dollars into credits at this constant, the router turns them back.
    let sidecar = include_str!("../../../../june-api/crates/providers/src/venice.rs");
    assert!(
        sidecar.contains("const CREDITS_PER_USD: f64 = 1_000.0;"),
        "june-api changed its credit: the router's conversion must follow"
    );
    assert!((super::CREDITS_PER_USD - 1_000.0).abs() < f64::EPSILON);
}

#[test]
fn a_run_of_the_bench_that_asks_the_oracle_is_answered_by_a_model_that_fits_its_budget() {
    let (_h, _d) = marks();
    let server = Server::start(|_| {
        ok(
            vec![("x-carpe-cost-usdc-micro", "30000")],
            answer(4_000, 600),
        )
    });
    let op = Hybrid::new(server.port, live_catalog());
    // The bench's own layout: a run on `kimi-k2-7-code` (private), $0.50.
    let guard = guard(0.5);
    let asked = run(oracle::ask(
        &op,
        "run-c86-oracle",
        &guard,
        "kimi-k2-7-code",
        &[],
        &req("Why does the prefetch lose its deferred fields?", ""),
    ));
    let answered = asked.unwrap_or_else(|error| panic!("the oracle refused: {}", error.sentence()));
    // Opus is below the run's privacy, so a private frontier model answers.
    assert_eq!(answered.model, "kimi-k3");
    assert!(answered.held_usd < 0.25, "{}", answered.held_usd);
    assert!(answered.cost_usd > 0.0 && answered.cost_usd < 0.05);
}
