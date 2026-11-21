//! Adoption (lot C7.3): from the check author's reply to a batch in the
//! app's store, or a refusal that says why.
//!
//! In order, cheapest first, each step able only to refuse or ask:
//! the card's kind (proof and none take no checks), the families (the
//! author never on the builder's weights), the reply's block, the batch's
//! paths, the static gate ([`super::vet`], a first filter), step 0 in the
//! jail (red on an assertion, or green, as the kind says; a module the card
//! names and the tree lacks gets the app's stub first, so a check of a new
//! module is red by an assertion, never by an import), the discrimination
//! probe ([`super::probe`]: the checks against wrong implementations the app
//! writes, the barrier), and last the objection seat, the one paid step.
//! Refusing wins over asking, asking over adopting; the person's yes lifts
//! an ask, never a refusal.

use super::exec::{self, Extra, Failure, Jail};
use super::outcome::{self, Run};
use super::store::{Manifest, Store};
use super::{
    check_paths, deps, objection, parse_proposal, probe, vet, CheckFile, CheckKind, Decision,
    Proposal, Reason,
};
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
    /// The batch over step 0 with the app's files over the project's (a new
    /// module's stub, a probe's wrong implementation).
    fn run_over(&self, proposal: &Proposal, overlay: &[CheckFile]) -> Result<Vec<Run>, Failure> {
        let _ = overlay;
        self.run(proposal)
    }
    /// A file of step 0, `None` when the tree does not hold it.
    fn read(&self, path: &str) -> Option<String> {
        let _ = path;
        None
    }
    /// The person's dependency folders, printed now (`deps::print`).
    fn deps(&self) -> Vec<(String, String)> {
        Vec::new()
    }
    /// The packages of a lent `node_modules`.
    fn node_packages(&self, deps: &[(String, String)]) -> std::collections::BTreeSet<String> {
        let _ = deps;
        std::collections::BTreeSet::new()
    }
}

/// The jail's step 0: the batch over the capture of the folder taken
/// before the builder started.
pub struct JailStepZero<'a> {
    pub jail: &'a Jail<'a>,
    pub timeline: &'a Timeline,
    pub base_tree: &'a str,
    /// The card's interface: what the separation's proxies pass.
    pub interface: &'a str,
}

impl JailStepZero<'_> {
    fn lent(&self) -> Vec<(String, String)> {
        deps::print_lent(self.jail.folder, &[self.jail.runs_root])
    }
}

impl StepZero for JailStepZero<'_> {
    fn run(&self, proposal: &Proposal) -> Result<Vec<Run>, Failure> {
        self.run_over(proposal, &[])
    }

    fn run_over(&self, proposal: &Proposal, overlay: &[CheckFile]) -> Result<Vec<Run>, Failure> {
        let lent = self.lent();
        exec::run_checks_with(
            self.jail,
            self.timeline,
            self.base_tree,
            proposal.ecosystem,
            &proposal.files,
            &Extra::for_card(overlay, &lent, self.interface),
            &|| Ok(()),
        )
    }

    fn read(&self, path: &str) -> Option<String> {
        self.timeline
            .file_at(self.base_tree, path)
            .ok()
            .flatten()
            .and_then(|bytes| String::from_utf8(bytes).ok())
    }

    fn deps(&self) -> Vec<(String, String)> {
        self.lent()
    }

    fn node_packages(&self, deps: &[(String, String)]) -> std::collections::BTreeSet<String> {
        deps::node_packages(self.jail.folder, deps)
    }
}

/// The probe's runs, through step 0.
struct Probing<'a> {
    step_zero: &'a dyn StepZero,
}

impl probe::Runner for Probing<'_> {
    fn run_over(&self, proposal: &Proposal, overlay: &[CheckFile]) -> Option<Vec<Run>> {
        self.step_zero.run_over(proposal, overlay).ok()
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
    // The dependency folders as they stand now, before step 0: what the
    // control compares with.
    let lent = step_zero.deps();
    let context = vet::Context {
        node_packages: step_zero.node_packages(&lent),
    };
    let gate = vet::vet_with(&proposal, card.interface, &context);
    if let Decision::Refuse(reasons) = gate {
        return Adoption::Refused(reasons);
    }
    // A module the card names that the tree lacks: the app's stub of it,
    // under step 0 and under every probe.
    let new_modules = if card.kind == CheckKind::RedGreen {
        probe::new_module_stubs(proposal.ecosystem, card.interface, &|path| {
            step_zero.read(path)
        })
    } else {
        Vec::new()
    };
    let runs = match step_zero.run_over(&proposal, &new_modules) {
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
    // A check that reaches past the separation (an introspection, a value
    // that is not data, a file of the project) cannot be run across it:
    // asked, never adopted in silence (pass 3). The person's yes cannot make
    // it run, so it lifts nothing here: refused once confirmed.
    let reached = outcome::boundaries(&runs);
    if !reached.is_empty() {
        return if person_confirmed {
            Adoption::Refused(reached)
        } else {
            Adoption::Asked {
                staged,
                reasons: reached,
            }
        };
    }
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
    // The barrier: the checks against wrong implementations, drawn with a
    // seed of their own (written in the manifest).
    let seed = probe::seed();
    let probed = probe::probe_seeded(
        &proposal,
        card.interface,
        &|path| step_zero.read(path),
        &new_modules,
        &Probing { step_zero },
        seed,
    );
    if let Decision::Refuse(reasons) = probed {
        return Adoption::Refused(reasons);
    }
    if lent != step_zero.deps() {
        return refused(
            "deps_changed",
            "A dependency folder of the project changed while its checks ran at step 0.",
        );
    }
    let contested = objection::decide(seat.contest(card.interface, &proposal).as_deref());
    match gate.and(probed).and(contested) {
        Decision::Refuse(reasons) => Adoption::Refused(reasons),
        Decision::Ask(reasons) if !person_confirmed => Adoption::Asked { staged, reasons },
        Decision::Ask(_) | Decision::Adopt => match store.adopt_card(
            card.task_id,
            proposal.ecosystem,
            card.kind,
            &proposal.files,
            &expected,
            card.author_model,
            &lent,
            (card.interface, Some(seed)),
        ) {
            Ok(manifest) => Adoption::Adopted(manifest),
            Err(broken) => refused("store", broken.message()),
        },
    }
}
