//! Adoption (lot C7.3): from the check author's reply to a batch in the
//! app's store, sent back to its author once, or a refusal that says why.
//!
//! Pass 4 (the pilot's decision) separates two properties.
//!
//! - INTEGRITY, held hard, by structure: the card's kind (proof and none
//!   take no checks), the families (the author never on the builder's
//!   weights), the reply's block, the batch's paths, the checks that play
//!   with the runner (the static gate's rules: skipped, swallowed, forged,
//!   exiting, rewriting the harness, unable to fail), step 0 in the jail
//!   (red on an assertion of the check, or green, as the kind says; a check
//!   that reaches past the separation cannot run across it), the
//!   dependency folders unchanged. Any of them refuses.
//! - SUFFICIENCY, measured and shown, never decided: the gate's notes (no
//!   interface touched, any output accepted, the interface replaced), the
//!   app's wrong implementations the checks pass on ([`super::probe`]).
//!   All of it goes to the objection seat, the one paid step, which
//!   contests or accepts. Contested on a first batch: sent back to its
//!   author ([`Adoption::Returned`]). Contested again on the author's second
//!   batch: adopted, labelled "checks contested" for the review. Never a
//!   question to the person.

use super::exec::{self, Extra, Failure, Jail};
use super::outcome::{self, Run};
use super::store::{Manifest, Store};
use super::{
    check_paths, deps, objection, parse_proposal, probe, vet, CheckFile, CheckKind, Decision, Note,
    Proposal, Reason, Sufficiency,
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
    /// This batch is its author's second, written after the objection
    /// seat contested the first: contested again, it is adopted with the
    /// label, never sent back a second time.
    pub returned: bool,
}

/// Runs a batch on step 0: the tree before the builder's code. Shared by
/// the probe's parallel runs.
pub trait StepZero: Sync {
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

/// The objection seat: its reply to a user message of
/// [`objection::user_message`] (its system prompt is [`objection::SYSTEM`]),
/// `None` when it failed.
pub trait ObjectionSeat: Sync {
    fn contest(&self, message: &str) -> Option<String>;
}

/// What adoption ended with.
#[derive(Debug)]
pub enum Adoption {
    /// A proof or none card: no checks are adopted.
    Nothing,
    /// Adopted: the manifest carries what was measured and the seat's word
    /// (`Manifest::sufficiency`, its label "checks contested").
    Adopted(Manifest),
    /// The objection seat contested a first batch: back to its author, once.
    /// The batch stays staged.
    Returned {
        staged: String,
        reasons: Vec<Reason>,
        /// What was measured, for the author's second batch.
        sufficiency: Sufficiency,
    },
    Refused(Vec<Reason>),
}

fn refused(rule: &'static str, detail: impl Into<String>) -> Adoption {
    Adoption::Refused(vec![Reason::new(rule, "", 0, detail)])
}

/// Adopts the check author's `reply` for `card`, sends it back to its
/// author once, or says why not.
#[allow(clippy::too_many_lines)]
pub fn adopt(
    store: &Store,
    card: &Card<'_>,
    reply: &str,
    step_zero: &dyn StepZero,
    seat: &dyn ObjectionSeat,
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
    // The gate: its refusals hold (a check that plays with the runner or
    // cannot fail is no check); its notes are information.
    let notes: Vec<Note> = match vet::vet_with(&proposal, card.interface, &context) {
        Decision::Refuse(reasons) => return Adoption::Refused(reasons),
        Decision::Ask(reasons) => reasons.iter().map(Note::from).collect(),
        Decision::Adopt => Vec::new(),
    };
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
    // that is not data, a file of the project) cannot run across it.
    let reached = outcome::boundaries(&runs);
    if !reached.is_empty() {
        return Adoption::Refused(reached);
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
    // What the app's wrong implementations show, drawn with a seed of their
    // own (written in the manifest): information for the seat.
    let seed = probe::seed();
    let shown = probe::show_seeded(
        &proposal,
        card.interface,
        &|path| step_zero.read(path),
        &new_modules,
        &Probing { step_zero },
        seed,
    );
    if lent != step_zero.deps() {
        return refused(
            "deps_changed",
            "A dependency folder of the project changed while its checks ran at step 0.",
        );
    }
    let message = objection::user_message(
        card.interface,
        &proposal,
        &objection::Evidence {
            notes: &notes,
            stubs_passed: &shown.passed,
            stubs_unrun: shown.unrun.as_deref(),
            ..objection::Evidence::default()
        },
    );
    let mut sufficiency = Sufficiency {
        notes,
        stubs_passed: shown.passed,
        stubs_unrun: shown.unrun,
        contested: Vec::new(),
        returned: card.returned,
    };
    match objection::decide(seat.contest(&message).as_deref()) {
        objection::Verdict::Accepted => {}
        objection::Verdict::Contested(reasons) if !card.returned => {
            sufficiency.contested = reasons.iter().map(Note::from).collect();
            return Adoption::Returned {
                staged,
                reasons,
                sufficiency,
            };
        }
        objection::Verdict::Contested(reasons) => {
            sufficiency.contested = reasons.iter().map(Note::from).collect();
        }
    }
    match store.adopt_card(
        card.task_id,
        proposal.ecosystem,
        card.kind,
        &proposal.files,
        &expected,
        card.author_model,
        &lent,
        (card.interface, Some(seed)),
        &sufficiency,
    ) {
        Ok(manifest) => Adoption::Adopted(manifest),
        Err(broken) => refused("store", broken.message()),
    }
}
