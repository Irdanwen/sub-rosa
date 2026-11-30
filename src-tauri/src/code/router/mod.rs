//! The router and the oracle (lot C8.6, idea 6, ADR-0149).
//!
//! - [`route`] chooses a model for a step of a run by the written rules
//!   ([`rules`]), against the live catalog. Privacy is a floor, never a
//!   price: a model less private than the run's own, or less than a TEE
//!   when the context holds a secret, is never a candidate. A candidate
//!   passed over is named with its cause in the [`Decision`]; when none
//!   remains the answer is a [`Refusal`] that says why each was passed
//!   over. A verdict never takes the author's family.
//! - [`oracle`] is the `ask_oracle` tool: advice from a stronger model,
//!   reserved against the run's budget before the call, counted after it,
//!   and returned as untrusted text (label `agent`), never an approval.
//!
//! The router is not applied to a live run by itself: the gate of the plan
//! (30 % cheaper per resolved task, pass@1 within 2 points) is measured by
//! `scripts/code-eval/router_bench.py` first.

pub mod author;
pub mod oracle;
pub mod rules;
pub mod service_route;
pub mod transport;
pub mod window;

#[cfg(test)]
mod pass2_tests;
#[cfg(test)]
mod pass3_tests;
#[cfg(test)]
mod pass4_tests;
#[cfg(test)]
mod tests;

use serde::Serialize;

/// How private a model is, lowest first. Compared, never averaged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Privacy {
    Anonymized,
    Private,
    Tee,
}

impl Privacy {
    #[must_use]
    pub fn of(privacy: Option<&str>, capabilities: &[String]) -> Self {
        if crate::code::rules::secrets::listed_in_tee(privacy, capabilities) {
            Self::Tee
        } else if privacy.is_some_and(|p| p.trim().eq_ignore_ascii_case("private")) {
            Self::Private
        } else {
            Self::Anonymized
        }
    }
}

/// Credits to the dollar in the sidecar's model table (`june-api`'s
/// `CREDITS_PER_USD`: 1 credit is $0.001, so $1.40 a million tokens is 1 400
/// credits). The catalog the router reads is that table, in credits; it was
/// read at a hundredth, ten times the real price, until the oracle
/// investigation of lot C8.6 (a Kimi K3 consultation then "cost" $1.03 of a
/// $0.50 task, so no model ever fitted). A test pins this constant to the
/// sidecar's.
pub const CREDITS_PER_USD: f64 = 1_000.0;

/// A model of the live catalog, as the router reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub id: String,
    pub family: String,
    pub privacy: Privacy,
    pub tools: bool,
    /// USD per million tokens, input and output; none: not priced.
    pub rates: Option<(f64, f64)>,
}

impl Candidate {
    #[must_use]
    pub fn from_dto(dto: &crate::june_api::ModelDto) -> Self {
        let rate = |credits: Option<u64>| {
            #[allow(clippy::cast_precision_loss, reason = "prices are far below 2^52")]
            credits.map(|c| c as f64 / CREDITS_PER_USD)
        };
        Self {
            id: dto.id.clone(),
            family: crate::council::seats::model_family(&dto.id),
            privacy: Privacy::of(dto.privacy.as_deref(), &dto.capabilities),
            tools: dto.capabilities.iter().any(|c| {
                c.to_lowercase()
                    .replace(|ch: char| !ch.is_ascii_alphabetic(), "")
                    .contains("functioncalling")
            }),
            rates: rate(dto.input_credits_per_million_tokens)
                .zip(rate(dto.output_credits_per_million_tokens)),
        }
    }
}

/// The step of a run a model is chosen for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Explore,
    Plan,
    Debug,
    Edit,
    /// A check's verdict: never on the author's family (ADR-0132).
    Verdict,
}

impl Step {
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Explore => "explore",
            Self::Plan => "plan",
            Self::Debug => "debug",
            Self::Edit => "edit",
            Self::Verdict => "verdict",
        }
    }
}

/// What the choice depends on.
#[derive(Clone, Debug)]
pub struct Facts<'a> {
    pub catalog: &'a [Candidate],
    /// What the request carries is secret (or cannot be told not to be).
    pub sensitive: bool,
    /// The run's own model, the author.
    pub author: &'a str,
    /// Budget left, in USD; none: the run has no budget to read.
    pub left_usd: Option<f64>,
}

/// Why a listed model was passed over.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "cause", rename_all = "snake_case")]
pub enum Cause {
    NotServed,
    BelowFloor { needs: Privacy, has: Privacy },
    NoTools,
    SameFamilyAsAuthor,
    NotPriced,
    TooDear { needs_usd: f64, left_usd: f64 },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Skipped {
    pub model: String,
    #[serde(flatten)]
    pub cause: Cause,
}

/// The model chosen, and what was passed over before it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Decision {
    pub step: Step,
    pub model: String,
    pub privacy: Privacy,
    pub floor: Privacy,
    /// The most a call of the step is expected to cost.
    pub est_usd: f64,
    pub skipped: Vec<Skipped>,
}

/// No candidate: each is named with its cause. Nothing else is tried.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Refusal {
    pub step: Step,
    pub floor: Privacy,
    pub skipped: Vec<Skipped>,
    /// The rules are still starting values (`measured` is false): the
    /// router chooses for no live session.
    pub unmeasured: bool,
}

impl Refusal {
    /// The sentence the person reads.
    #[must_use]
    pub fn sentence(&self) -> String {
        if self.unmeasured {
            return crate::tr!(
                "The router's rules are not measured yet, so no model was chosen for this step."
            );
        }
        let causes = self
            .skipped
            .iter()
            .map(|s| format!("{} ({})", s.model, s.cause.words()))
            .collect::<Vec<_>>()
            .join(", ");
        crate::tr!(
            "No model fits this step without lowering its privacy or going over the budget. Passed over: {causes}.",
            causes = causes
        )
    }
}

impl Cause {
    #[must_use]
    pub fn words(&self) -> String {
        match self {
            Self::NotServed => crate::tr!("not served now"),
            Self::BelowFloor { .. } => crate::tr!("less private than this run needs"),
            Self::NoTools => crate::tr!("cannot call tools"),
            Self::SameFamilyAsAuthor => crate::tr!("same family as the author"),
            Self::NotPriced => crate::tr!("no price listed"),
            Self::TooDear { .. } => crate::tr!("more than the budget left"),
        }
    }
}

/// The privacy no model of a step may fall under: the run's own model's,
/// a TEE when the request is sensitive, and a TEE when the run's model is
/// not in the catalog (nothing is known, so nothing goes lower).
#[must_use]
pub fn floor_of(facts: &Facts<'_>) -> Privacy {
    // A model the catalog lists twice with two privacies has the STRICTER
    // floor of the two: the run may be on either, so nothing goes lower
    // than the more private one (lot C8.6, second pass).
    let bare = crate::code::rules::secrets::bare_model(facts.author);
    let own = facts
        .catalog
        .iter()
        .filter(|c| c.id == bare)
        .map(|c| c.privacy)
        .max()
        .unwrap_or(Privacy::Tee);
    if facts.sensitive {
        Privacy::Tee
    } else {
        own
    }
}

/// The candidate `id` as the router reads it: a model listed twice is as
/// private as its LEAST private listing (which one serves cannot be told),
/// and as dear as its dearest.
fn listed<'a>(catalog: &'a [Candidate], id: &str) -> Option<Candidate> {
    let mut all = catalog.iter().filter(|c| c.id == id);
    let first = all.next()?.clone();
    Some(
        all.fold(first, |mut kept: Candidate, other: &'a Candidate| {
            kept.privacy = kept.privacy.min(other.privacy);
            kept.tools &= other.tools;
            kept.rates = match (kept.rates, other.rates) {
                (Some(a), Some(b)) => Some((a.0.max(b.0), a.1.max(b.1))),
                _ => None,
            };
            kept
        }),
    )
}

/// The expected price of a call of `rule` on `candidate`.
fn estimate(candidate: &Candidate, rule: &rules::StepRule) -> Option<f64> {
    #[allow(clippy::cast_precision_loss, reason = "token counts are small")]
    candidate.rates.map(|(input, output)| {
        (rule.in_tokens as f64 * input + rule.out_tokens as f64 * output) / 1_000_000.0
    })
}

/// Chooses the model of `step` for a live session: refused while the rules
/// are starting values (`measured` is false in `router-rules.json`, set by
/// the bench's gate and by nothing else). Nothing calls it yet.
pub fn route(step: Step, facts: &Facts<'_>) -> Result<Decision, Refusal> {
    route_in(
        rules::table().map_err(|_| refusal_of(step, facts))?,
        step,
        facts,
    )
}

/// [`route`] against a given table (tests).
pub fn route_in(table: &rules::Table, step: Step, facts: &Facts<'_>) -> Result<Decision, Refusal> {
    if !table.measured {
        return Err(Refusal {
            unmeasured: true,
            ..refusal_of(step, facts)
        });
    }
    pick(table, step, facts)
}

/// The model the ORACLE consults for `step`. Only the oracle goes without
/// the bench: it chooses its own consulting model, never the one a session
/// runs on, and it holds the same floor (ADR-0149, addendum).
pub fn consult(step: Step, facts: &Facts<'_>) -> Result<Decision, Refusal> {
    let table = rules::table().map_err(|_| refusal_of(step, facts))?;
    pick(table, step, facts)
}

fn refusal_of(step: Step, facts: &Facts<'_>) -> Refusal {
    Refusal {
        step,
        floor: floor_of(facts),
        skipped: Vec::new(),
        unmeasured: false,
    }
}

/// The first listed model that is served, at least as private as the
/// floor, able to call tools when the step does, not of the author's family
/// for a verdict, priced, and within the budget left. Each one passed over
/// is in the decision.
fn pick(table: &rules::Table, step: Step, facts: &Facts<'_>) -> Result<Decision, Refusal> {
    let floor = floor_of(facts);
    let Some(rule) = table.steps.get(step.key()) else {
        return Err(refusal_of(step, facts));
    };
    let author_family = crate::council::seats::model_family(facts.author);
    let mut skipped = Vec::new();
    for id in &rule.models {
        let Some(candidate) = listed(facts.catalog, id) else {
            skipped.push(Skipped {
                model: id.clone(),
                cause: Cause::NotServed,
            });
            continue;
        };
        let cause = if candidate.privacy < floor {
            Some(Cause::BelowFloor {
                needs: floor,
                has: candidate.privacy,
            })
        } else if rule.tools && !candidate.tools {
            Some(Cause::NoTools)
        } else if step == Step::Verdict && candidate.family.eq_ignore_ascii_case(&author_family) {
            Some(Cause::SameFamilyAsAuthor)
        } else {
            match estimate(&candidate, rule) {
                None => Some(Cause::NotPriced),
                Some(needs) => {
                    facts
                        .left_usd
                        .filter(|left| needs > *left)
                        .map(|left_usd| Cause::TooDear {
                            needs_usd: needs,
                            left_usd,
                        })
                }
            }
        };
        if let Some(cause) = cause {
            skipped.push(Skipped {
                model: id.clone(),
                cause,
            });
            continue;
        }
        return Ok(Decision {
            step,
            model: id.clone(),
            privacy: candidate.privacy,
            floor,
            est_usd: estimate(&candidate, rule).unwrap_or(0.0),
            skipped,
        });
    }
    Err(Refusal {
        step,
        floor,
        skipped,
        unmeasured: false,
    })
}
