//! Adoption (lot C7.3): from the check author's reply to a batch in the
//! app's store, or a refusal that says why.
//!
//! In order, cheapest first, each step able only to refuse or ask:
//! the card's kind (proof and none take no checks), the families (the
//! author never on the builder's weights), the reply's block, the batch's
//! paths, the static gate ([`super::vet`]), step 0 in the jail (red on an
//! assertion, or green, as the kind says), and last the objection seat,
//! the one paid step. Refusing wins over asking, asking over adopting; the
//! person's yes lifts an ask, never a refusal.

use super::exec::{self, Failure, Jail};
use super::outcome::{self, Run};
use super::store::{Manifest, Store};
use super::{check_paths, objection, parse_proposal, vet, CheckKind, Decision, Proposal, Reason};
use crate::code::timeline::Store as Timeline;

/// What adoption reads of the task card and the team.
pub struct Card<'a> {
    pub task_id: &'a str,
    pub kind: CheckKind,
    /// The interface the card names (signatures, a command, a route).
    pub interface: &'a str,
    /// The models the check author and the builder run on.
    pub author_model: &'a str,
    pub builder_model: &'a str,
}

/// Runs a batch on step 0: the tree before the builder's code.
pub trait StepZero {
    fn run(&self, proposal: &Proposal) -> Result<Vec<Run>, Failure>;
}

/// The jail's step 0: the batch over the capture of the folder taken
/// before the builder started.
pub struct JailStepZero<'a> {
    pub jail: &'a Jail<'a>,
    pub timeline: &'a Timeline,
    pub base_tree: &'a str,
}

impl StepZero for JailStepZero<'_> {
    fn run(&self, proposal: &Proposal) -> Result<Vec<Run>, Failure> {
        exec::run_checks(
            self.jail,
            self.timeline,
            self.base_tree,
            proposal.ecosystem,
            &proposal.files,
            &|| Ok(()),
        )
    }
}

/// The objection seat: its reply to the batch, `None` when it failed.
pub trait ObjectionSeat {
    fn contest(&self, interface: &str, proposal: &Proposal) -> Option<String>;
}

/// What adoption ended with.
#[derive(Debug)]
pub enum Adoption {
    /// A proof or none card: no checks are adopted.
    Nothing,
    Adopted(Manifest),
    /// The person must say yes first; the batch stays staged.
    Asked {
        staged: String,
        reasons: Vec<Reason>,
    },
    Refused(Vec<Reason>),
}

fn refused(rule: &'static str, detail: impl Into<String>) -> Adoption {
    Adoption::Refused(vec![Reason::new(rule, "", 0, detail)])
}

/// Adopts the check author's `reply` for `card`, or says why not.
pub fn adopt(
    store: &Store,
    card: &Card<'_>,
    reply: &str,
    step_zero: &dyn StepZero,
    seat: &dyn ObjectionSeat,
    person_confirmed: bool,
) -> Adoption {
    if matches!(card.kind, CheckKind::Proof | CheckKind::None) {
        // Judged on evidence, or said in the quote: a batch here is refused
        // rather than ignored, since someone believed it would run.
        return match parse_proposal(reply) {
            Ok(_) => refused("kind_without_checks", "This card's kind takes no checks."),
            Err(_) => Adoption::Nothing,
        };
    }
    let family = crate::code::team::roles::family_of;
    match (family(card.author_model), family(card.builder_model)) {
        (Some(author), Some(builder)) if author != builder => {}
        (Some(_), Some(_)) => {
            return refused(
                "family",
                "The check author runs on the builder's family: it would test what the builder believes.",
            )
        }
        _ => return refused("family", "A model's family is unknown: the constraint cannot be held."),
    }
    let proposal = match parse_proposal(reply) {
        Ok(proposal) => proposal,
        Err(reason) => return Adoption::Refused(vec![reason]),
    };
    let staged = match store.stage(card.task_id, proposal.ecosystem, &proposal.files) {
        Ok(id) => id,
        Err(broken) => return refused("store", broken.message()),
    };
    let paths = check_paths(&proposal);
    if !paths.is_empty() {
        return Adoption::Refused(paths);
    }
    let gate = vet::vet(&proposal, card.interface);
    if let Decision::Refuse(reasons) = gate {
        return Adoption::Refused(reasons);
    }
    if !proposal.ecosystem.runnable() {
        return refused(
            "not_verifiable",
            format!(
                "{} runs from the project's node_modules, which the builder writes: Sub Rosa cannot run it from outside.",
                proposal.ecosystem.as_str()
            ),
        );
    }
    let runs = match step_zero.run(&proposal) {
        Ok(runs) => runs,
        Err(Failure::Taken(path)) => {
            return Adoption::Refused(vec![Reason::new(
                "path_taken",
                &path,
                0,
                "A file of the project already stands there: a check is a new file.",
            )])
        }
        Err(Failure::Rewritten(path)) => {
            return Adoption::Refused(vec![Reason::new(
                "tampered",
                &path,
                0,
                "The check was rewritten during its own run at step 0.",
            )])
        }
        Err(Failure::NotVerifiable(why)) => return refused("not_verifiable", why),
    };
    let names: Vec<String> = proposal
        .files
        .iter()
        .map(|file| file.path.clone())
        .collect();
    let expected = match card.kind {
        CheckKind::RedGreen => outcome::red_at_step_zero(proposal.ecosystem, &runs, &names),
        _ => outcome::green_at_step_zero(&runs, &names),
    };
    let expected = match expected {
        Ok(expected) => expected,
        Err(reasons) => return Adoption::Refused(reasons),
    };
    let contested = objection::decide(seat.contest(card.interface, &proposal).as_deref());
    match gate.and(contested) {
        Decision::Refuse(reasons) => Adoption::Refused(reasons),
        Decision::Ask(reasons) if !person_confirmed => Adoption::Asked { staged, reasons },
        Decision::Ask(_) | Decision::Adopt => match store.adopt(
            card.task_id,
            proposal.ecosystem,
            card.kind,
            &proposal.files,
            &expected,
            card.author_model,
        ) {
            Ok(manifest) => Adoption::Adopted(manifest),
            Err(broken) => refused("store", broken.message()),
        },
    }
}
