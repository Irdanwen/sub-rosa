//! What the seats of the verdict said, and what the call cost (lot C7.5,
//! pass 2, A1 and B1 to B3).
//!
//! The verdict is a paid call made in this process, one call a seat. Its
//! line is written BEFORE the calls, holding the sum of what each seat may
//! cost, at its own price and for the length of the very text it is sent.
//! When the calls come back the judgement of EVERY seat is written into the
//! line with the reply (`answered`), before the app's step: so a restart
//! between the two reads the judgement, never asks again a paid question.
//!
//! The detail of a verdict line keeps, in the order of its models:
//! `models`, `estimates` (what each seat reserved for one call) and `seats`
//! (`held` true, false or null, and `calls`, the calls sent to that seat).

use serde_json::{json, Value};

use super::budget::{self, Price};
use super::Outcome;

/// The most calls one seat may make for one question: its call, and the one
/// `council::deliberate::completion` makes again when the answer is empty.
/// Both are billed, so both are reserved and counted.
pub const SEAT_CALLS: u32 = 2;

/// What one seat answered, and how many calls it took.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeatJudgement {
    /// `None`: no readable answer, or the call did not come back.
    pub held: Option<bool>,
    /// The calls SENT to this seat (0 when it was never asked). A call that
    /// did not come back was sent all the same: it may have been billed.
    pub calls: u32,
}

/// What the seats said, one entry a model of the roster, in its order.
#[derive(Clone, Debug, Default)]
pub struct Judged {
    pub why: String,
    pub seats: Vec<SeatJudgement>,
}

/// The text each seat is sent: made once, from the evidence, BEFORE the
/// reservation, so that what is reserved is the call's real length.
///
/// Whether the team is confidential is part of the case and has no default:
/// the only way to make one is [`Case::new`], which asks for it (audit of
/// 2026-12-04, B10). The field is private to this module, so a literal
/// `Case { .. }` elsewhere does not compile and nobody can forget the flag.
#[derive(Clone, Debug)]
pub struct Case {
    pub system: String,
    pub user: String,
    /// The team is confidential: a seat is asked only if the operator
    /// declares its model private.
    private_only: bool,
}

impl Case {
    /// A case. `private_only` is what the loop knows of the composition
    /// ([`super::drive::Work::private_only`]).
    #[must_use]
    pub fn new(system: impl Into<String>, user: impl Into<String>, private_only: bool) -> Self {
        Self {
            system: system.into(),
            user: user.into(),
            private_only,
        }
    }

    /// Whether the team is confidential and the seats are held to private models.
    #[must_use]
    pub fn private_only(&self) -> bool {
        self.private_only
    }

    #[must_use]
    pub fn chars(&self) -> usize {
        self.system.len() + self.user.len()
    }
}

/// The sentence a confidential team's seat is refused with when the operator
/// does not declare its model private.
#[must_use]
pub fn not_private_sentence(model: &str) -> String {
    format!("{model} is not declared private by the operator, and this team is confidential.")
}

/// The proof that the barrier of a confidential team let `model` through for
/// one case (audit of 2026-12-04, C1 and C2). It is the first argument of the
/// only paid call a team makes outside a session
/// ([`crate::council::deliberate::completion_counted`]), and it names the
/// model that call goes to: the call cannot be made to another model than the
/// one the barrier cleared.
///
/// Only [`held_private`] makes one. The field is private to this module, the
/// type has no `Default`, `Clone` or `Copy`, and a source test holds that no
/// other line of this file writes it. A seat wired tomorrow, in a helper, a
/// macro or an alias, cannot ask a model without going through the barrier,
/// and does not compile if it tries.
#[derive(Debug)]
pub struct Cleared<'a> {
    model: &'a str,
}

impl<'a> Cleared<'a> {
    /// The model the barrier cleared.
    #[must_use]
    pub fn model(&self) -> &'a str {
        self.model
    }
}

/// Whether `model` may be asked `case`: any model, unless the team is
/// confidential, then only one the operator declares private. Asked before
/// each call, never once for all. The `Ok` is the token the call requires.
///
/// # Errors
///
/// The sentence of the refusal.
pub fn held_private<'a>(
    case: &Case,
    model: &'a str,
    privacy: &(dyn Fn(&str) -> Option<String> + Sync),
) -> Result<Cleared<'a>, String> {
    if case.private_only() && !crate::code::team::roles::declared_private(privacy(model).as_deref())
    {
        return Err(not_private_sentence(model));
    }
    Ok(Cleared { model })
}

/// The most each seat may cost for this call, at its own price.
#[must_use]
pub fn estimates(prices: &[Price], chars: usize) -> Vec<f64> {
    prices
        .iter()
        .map(|price| budget::estimate(*price, chars, budget::VERDICT_MAX_TOKENS))
        .collect()
}

/// What the line reserves: every seat's estimate, for every call it may
/// make.
#[must_use]
pub fn reservation(estimates: &[f64]) -> f64 {
    estimates.iter().sum::<f64>() * f64::from(SEAT_CALLS)
}

/// What the calls cost: the calls sent to each seat, at that seat's
/// estimate. A call cut after its send counts whole: it may have been
/// billed. Nothing known of the seats counts the whole reservation.
#[must_use]
pub fn counted(estimates: &[f64], seats: &[SeatJudgement], reserved_usd: f64) -> f64 {
    if seats.len() != estimates.len() || seats.is_empty() {
        return reserved_usd;
    }
    let usd: f64 = estimates
        .iter()
        .zip(seats)
        .map(|(estimate, seat)| estimate * f64::from(seat.calls))
        .sum();
    (usd * 1_000_000.0).round() / 1_000_000.0
}

/// The verdict of the seats together: held only when every seat held it. A
/// seat with no readable answer, or a roster nobody asked, is silence.
#[must_use]
pub fn outcome_of(seats: &[SeatJudgement]) -> Outcome {
    if seats.is_empty() || seats.iter().any(|seat| seat.held.is_none()) {
        Outcome::Silent
    } else if seats.iter().any(|seat| seat.held == Some(false)) {
        Outcome::NotHeld
    } else {
        Outcome::Held
    }
}

/// The detail a verdict line is answered with.
#[must_use]
pub fn detail(models: &[String], estimates: &[f64], chars: usize, judged: &Judged) -> Value {
    json!({
        "models": models,
        "promptChars": chars,
        "estimates": estimates,
        "why": judged.why,
        "seats": judged.seats.iter().zip(models).map(|(seat, model)| json!({
            "model": model, "held": seat.held, "calls": seat.calls,
        })).collect::<Vec<_>>(),
    })
}

/// The judgement a verdict line was answered with, read back: `None` when
/// the line holds none that can be read (a loop never guesses one).
#[must_use]
pub fn read(detail: &Value) -> Option<Vec<SeatJudgement>> {
    let models = detail["models"].as_array()?.len();
    let seats = detail["seats"].as_array()?;
    if seats.len() != models {
        return None;
    }
    seats
        .iter()
        .map(|seat| {
            let held = match &seat["held"] {
                Value::Bool(held) => Some(*held),
                Value::Null => None,
                _ => return None,
            };
            let calls = u32::try_from(seat["calls"].as_u64()?).ok()?;
            Some(SeatJudgement { held, calls })
        })
        .collect()
}
