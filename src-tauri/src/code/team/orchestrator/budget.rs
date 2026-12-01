//! The budget of a team, by role: the cap of each role, the quote made
//! before the start, and what a call reserves (plan section 8, "des boucles
//! bornées").
//!
//! The quote is an estimate to measure, never a promise: the volume of a
//! card is an assumption (the plan's example, a long task of 3 million
//! tokens in and 150 000 out over five cards), split between the roles by
//! the plan's shares, priced with the operator's table. The caps are what
//! the loop enforces: the cards' budgets, split between the roles by the
//! same shares. A role without a cap, or a model without a price, spends
//! nothing: the loop does not start.

use std::collections::BTreeMap;

use serde::Serialize;

use super::ledger::SeatRow;
use crate::domain::types::AppError;

/// The share of the work each role does, in thousandths: the lead 10 %, the
/// builder 75 %, the checks and the control 15 % (the author 5 %, the
/// objection seat 3 %, the verdict seats 7 %).
pub const SHARES: &[(&str, u32)] = &[
    ("lead", 100),
    ("builder", 750),
    ("check_author", 50),
    ("objection", 30),
    ("verdict", 70),
];

/// The roles of the roster the loop never calls (pass 3, E3): the lead made
/// the interview and the mandate before the cards existed, and the objection
/// seat is a proof run since C7.3, not a call. The quote leaves them out, so
/// it states what the loop can spend; their shares still sit in the caps (13
/// % of the cards' budgets that no call of this loop draws).
pub const NEVER_CALLED: &[&str] = &["lead", "objection"];

/// Tokens of one card, the plan's example divided by its five cards.
pub const CARD_INPUT_TOKENS: u64 = 600_000;
pub const CARD_OUTPUT_TOKENS: u64 = 30_000;

/// What one builder turn may cost, of what its card has left: the turn's own
/// ceiling, handed to the window with the turn. A turn lost to a restart
/// counts all of it, so it must leave the card room for its two reprises.
pub const BUILDER_TURN_FRACTION: f64 = 0.4;

/// The most a seat of the verdict may answer with, in tokens: the
/// allowance `council::deliberate::completion` asks for.
pub const VERDICT_MAX_TOKENS: u64 = 4_000;

/// What a reprise adds to the builder's and the control's share: one more
/// pass over them.
pub const REPRISE_ALLOWANCE: f64 = 1.0;

/// A model's price in US dollars per million tokens, input then output.
pub type Price = (f64, f64);

/// The operator's table, as the loop reads it.
pub trait Prices: Sync {
    fn price(&self, model: &str) -> Option<Price>;
}

impl<F: Fn(&str) -> Option<Price> + Sync> Prices for F {
    fn price(&self, model: &str) -> Option<Price> {
        self(model)
    }
}

/// The quote of a team, by role.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Quote {
    pub per_role: BTreeMap<String, f64>,
    pub total_usd: f64,
    /// One more pass of the builder and the control, for a reprise.
    pub reprise_usd: f64,
    /// Always true: the plan says "to measure", and the gate measures.
    pub to_measure: bool,
}

fn cost(price: Price, input: f64, output: f64) -> f64 {
    (input * price.0 + output * price.1) / 1_000_000.0
}

fn rounded(usd: f64) -> f64 {
    (usd * 1_000_000.0).round() / 1_000_000.0
}

fn share_of(role: &str) -> f64 {
    SHARES
        .iter()
        .find(|(id, _)| *id == role)
        .map_or(0.0, |(_, share)| f64::from(*share) / 1000.0)
}

/// What `cards` cards of a team cost on `seats`, priced by `prices`. A seat
/// whose model has no price is refused, naming it: a quote that left it out
/// would understate.
///
/// # Errors
///
/// A model the operator's table does not price, or no card.
pub fn quote(seats: &[SeatRow], cards: usize, prices: &dyn Prices) -> Result<Quote, AppError> {
    if cards == 0 {
        return Err(AppError::new(
            "code_team_quote_empty",
            "There is no card to quote.",
        ));
    }
    let input = (CARD_INPUT_TOKENS as f64) * (cards as f64);
    let output = (CARD_OUTPUT_TOKENS as f64) * (cards as f64);
    let mut per_role: BTreeMap<String, f64> = BTreeMap::new();
    let mut reprise = 0.0;
    for (role, _) in SHARES
        .iter()
        .filter(|(role, _)| !NEVER_CALLED.contains(role))
    {
        let models: Vec<&SeatRow> = seats.iter().filter(|seat| seat.role == *role).collect();
        if models.is_empty() {
            continue;
        }
        // A role with several seats splits its share between them.
        let each = share_of(role) / (models.len() as f64);
        for seat in models {
            let price = prices.price(&seat.model).ok_or_else(|| {
                AppError::new(
                    "code_team_model_unpriced",
                    format!(
                        "The operator has no price for {}, the model of the {} seat.",
                        seat.model, seat.role
                    ),
                )
            })?;
            let spent = cost(price, input * each, output * each);
            *per_role.entry((*role).to_string()).or_default() += spent;
            if matches!(*role, "builder" | "verdict") {
                reprise += spent / (cards as f64) * REPRISE_ALLOWANCE;
            }
        }
    }
    let per_role: BTreeMap<String, f64> = per_role
        .into_iter()
        .map(|(role, usd)| (role, rounded(usd)))
        .collect();
    let total_usd = rounded(per_role.values().sum());
    Ok(Quote {
        per_role,
        total_usd,
        reprise_usd: rounded(reprise),
        to_measure: true,
    })
}

/// The caps of the roles: the cards' budgets together, split by the shares,
/// for the roles the roster seats. A total that is not a positive amount
/// gives no cap at all, and so no call.
#[must_use]
pub fn caps(total_usd: f64, seats: &[SeatRow]) -> BTreeMap<String, f64> {
    let mut caps = BTreeMap::new();
    if !total_usd.is_finite() || total_usd <= 0.0 {
        return caps;
    }
    let present: Vec<&str> = SHARES
        .iter()
        .map(|(role, _)| *role)
        .filter(|role| seats.iter().any(|seat| seat.role == *role))
        .collect();
    let weight: f64 = present.iter().map(|role| share_of(role)).sum();
    if weight <= 0.0 {
        return caps;
    }
    for role in present {
        caps.insert(
            role.to_string(),
            rounded(total_usd * share_of(role) / weight),
        );
    }
    caps
}

/// The estimate a call reserves: its prompt at two characters a token, the
/// answer at its whole allowance, at the dearest rate. Never less than what
/// a normal call costs, so a call is never reserved for nothing.
#[must_use]
pub fn estimate(price: Price, prompt_chars: usize, max_output_tokens: u64) -> f64 {
    let input = (prompt_chars as f64) / 2.0;
    rounded(cost(price, input, max_output_tokens as f64))
}

/// What a call cost, from what it reported. A report with no cost counts
/// from its tokens; one with tokens missing, or lower than the prudent
/// estimate of its own prompt, counts at least that estimate (a call is
/// never free for the cap); none at all counts the whole reservation.
#[must_use]
pub fn counted(
    reported_usd: Option<f64>,
    tokens: Option<(Option<u64>, Option<u64>)>,
    price: Price,
    prompt_chars: usize,
    reserved_usd: f64,
) -> f64 {
    let prudent = cost(price, (prompt_chars as f64) / 2.0, 0.0);
    let usd = match (reported_usd, tokens) {
        (Some(usd), _) if usd.is_finite() && usd >= 0.0 => usd.max(prudent.min(reserved_usd)),
        (_, Some((Some(input), Some(output)))) => {
            cost(price, input as f64, output as f64).max(prudent.min(reserved_usd))
        }
        (_, Some((input, output))) => {
            // A partial count: what it gives, with the rest at the whole
            // reservation.
            let known = cost(
                price,
                input.map_or(0.0, |n| n as f64),
                output.map_or(0.0, |n| n as f64),
            );
            known.max(reserved_usd)
        }
        _ => reserved_usd,
    };
    rounded(usd)
}
