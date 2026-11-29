//! The router's written rules (lot C8.6, ADR-0149): `src/lib/code/router-rules.json`.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::Deserialize;

const TABLE: &str = include_str!("../../../../src/lib/code/router-rules.json");

/// One step's candidates, preferred first, and what the step needs.
#[derive(Clone, Debug, Deserialize)]
pub struct StepRule {
    pub models: Vec<String>,
    /// The step calls tools: a model without them cannot take it.
    pub tools: bool,
    /// What a call of the step is expected to read and write, for the price
    /// the router checks against the budget left.
    pub in_tokens: u64,
    pub out_tokens: u64,
}

/// The oracle's bounds.
#[derive(Clone, Debug, Deserialize)]
pub struct OracleRule {
    pub steps: Vec<String>,
    pub cap_usd: f64,
    pub max_question_bytes: usize,
    pub max_context_bytes: usize,
    pub max_answer_tokens: u64,
    pub max_calls_per_run: u32,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Table {
    pub version: u32,
    /// False until the bench has run: starting values.
    pub measured: bool,
    pub steps: BTreeMap<String, StepRule>,
    pub oracle: OracleRule,
}

static PARSED: LazyLock<Result<Table, String>> =
    LazyLock::new(|| serde_json::from_str(TABLE).map_err(|error| error.to_string()));

/// The table, or why it cannot be read (nothing is routed then).
pub fn table() -> Result<&'static Table, String> {
    PARSED.as_ref().map_err(Clone::clone)
}
