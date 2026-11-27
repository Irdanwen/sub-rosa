//! The check author's answer to a proved contestation (lot C7.3/C7.4, pass
//! 6, the pilot's decision): an executed answer, never a label.
//!
//! A contestation proved on an input E says the adopted checks admit two
//! behaviours there. The check author is told E and the two results, once,
//! never which is the builder's ([`question`]). It answers with a check
//! that pins what the card's rule wants for E, or, in a strict block, "the
//! card does not decide E" ([`read`]). The app then runs the answer
//! ([`settle`]):
//!
//! - the new check must FAIL on the rival (else it pins nothing: refused);
//! - the batch with it goes through the same adoption as any other
//!   (`adopt`: the gate, step 0, the stubs), as the author's second batch;
//! - then it runs on the builder's code, under the same jails: green, the
//!   hole is closed and the card goes on, unlabelled; red, the builder was
//!   wrong on E and the card goes back to the builder with the red check, a
//!   real catch;
//! - "the card does not decide E": the card goes on with "the card does not
//!   say what E must return", for the pilot to read.
//!
//! One round per card. A rival found after it is counted, never acted on.

use serde::Deserialize;

use super::adopt::{adopt, Adoption, Card, StepZero};
use super::exec::{self, Control, Report, Status};
use super::objection::{Contestation, Outcome};
use super::{parse_proposal, CheckFile, Reason};

/// The author's block for an input the card does not decide.
pub const UNDECIDED_FENCE: &str = "subrosa-undecided";

/// What the check author is asked: its system prompt.
pub const SYSTEM: &str = "You are the check author of a Sub Rosa team: you write the tests that decide whether a task card is done. Two implementations of the card's module both pass your checks, and on one input they give different results; one of them is the builder's, and you are not told which. Decide, by the card's own words, what the input must give, and write ONE new check file that asserts it (and the like), in the same runner and with the same imports as your checks, at a new path. If the card's words do not decide what the input must give, say so instead. Reply with one fenced block tagged subrosa-checks holding {\"ecosystem\": ..., \"files\": [{\"path\": ..., \"content\": ...}]} with the new file only, or with one fenced block tagged subrosa-undecided holding {\"why\": <one sentence>}.";

/// The question: the card, the checks, the input and the two results, in
/// an order drawn from `seed`, never saying which is the builder's.
#[must_use]
pub fn question(
    interface: &str,
    files: &[CheckFile],
    ecosystem: super::Ecosystem,
    judged: &Contestation,
    seed: u64,
) -> String {
    let mut out = format!(
        "The card's interface:\n{interface}\n\nYour checks ({}):\n",
        ecosystem.as_str()
    );
    for file in files {
        out.push_str(&format!("\n--- {} ---\n{}\n", file.path, file.content));
    }
    let mut results = [
        judged
            .builder
            .clone()
            .unwrap_or(Outcome::Unknown(String::new())),
        judged
            .rival
            .clone()
            .unwrap_or(Outcome::Unknown(String::new())),
    ];
    if seed % 2 == 1 {
        results.swap(0, 1);
    }
    out.push_str(&format!(
        "\nThe input: {}\nOne implementation gives: {}\nThe other gives: {}\n",
        judged.input,
        shown(&results[0]),
        shown(&results[1])
    ));
    out.push_str(&format!(
        "\nIn a checks block, write \"ecosystem\": {} exactly, and a new path.\n",
        serde_json::to_value(ecosystem).unwrap_or_default()
    ));
    out
}

fn shown(outcome: &Outcome) -> String {
    match outcome {
        Outcome::Value(value) => value.clone(),
        Outcome::Raised(name) => format!("an exception {name}"),
        Outcome::Unknown(_) => "nothing comparable".into(),
    }
}

/// What the author said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// New check files to pin the input.
    Check(Vec<CheckFile>),
    /// The card does not decide the input.
    Undecided(String),
    Unread(String),
}

#[derive(Deserialize)]
struct Undecided {
    #[serde(default)]
    why: String,
}

/// The author's reply, read: one undecided block, or one checks block.
#[must_use]
pub fn read(reply: Option<&str>) -> Answer {
    let Some(reply) = reply else {
        return Answer::Unread("the check author did not answer".into());
    };
    let undecided: Vec<&str> = reply
        .split(&format!("```{UNDECIDED_FENCE}"))
        .skip(1)
        .filter_map(|rest| rest.split("```").next())
        .collect();
    match undecided.as_slice() {
        [] => {}
        [block] => {
            return match serde_json::from_str::<Undecided>(block.trim()) {
                Ok(said) => Answer::Undecided(said.why.chars().take(600).collect()),
                Err(_) => Answer::Unread("the undecided block cannot be read".into()),
            };
        }
        _ => return Answer::Unread("two undecided blocks".into()),
    }
    match parse_proposal(reply) {
        Ok(proposal) => Answer::Check(proposal.files),
        Err(reason) => Answer::Unread(reason.detail),
    }
}

/// How a round ended.
#[derive(Debug)]
pub enum Settled {
    /// The new check is green on the builder's code: the hole is closed,
    /// the card goes on unlabelled with the batch adopted.
    Closed(Report),
    /// The new check is red on the builder's code: the builder was wrong
    /// on the input, the card goes back to it with the red check.
    BuilderWrong(Report),
    /// The card does not decide the input: the card goes on, the sentence
    /// for the pilot (the report kept with it).
    Undecided(Report),
    /// The answer pins nothing, or was not adopted, or cannot be read.
    Refused(Vec<Reason>),
}

/// One round, everything the app needs to run the answer.
pub struct Round<'a> {
    /// The card, as the author's SECOND batch (`returned`).
    pub card: &'a Card<'a>,
    pub step_zero: &'a dyn StepZero,
    /// The control the contestation was proved in: its store, task, tree,
    /// jail (its batch, the one proved on). Its seat, if any, counts a
    /// rival after the round, never acts on it.
    pub control: Control<'a>,
    /// That control's report, the contestation in it.
    pub report: Report,
}

/// Runs the author's `reply` to the contestation of `round`.
#[must_use]
#[allow(clippy::needless_pass_by_value)]
pub fn settle(round: Round<'_>, reply: Option<&str>) -> Settled {
    let refused = |rule: &'static str, detail: String| {
        Settled::Refused(vec![Reason::new(rule, "", 0, detail)])
    };
    let Some(judged) = round.report.contestation.clone() else {
        return refused("answer", "No contestation to answer.".into());
    };
    let Some(rival) = judged.proposal.clone().filter(|_| judged.proved) else {
        return refused("answer", "The contestation was not proved.".into());
    };
    if !round.card.returned {
        return refused("answer", "The answer is the author's second batch.".into());
    }
    let loaded = match round
        .control
        .store
        .load(round.control.task, round.control.batch)
    {
        Ok(loaded) => loaded,
        Err(broken) => return refused("print_changed", broken.message()),
    };
    let new_files = match read(reply) {
        Answer::Undecided(why) => {
            let mut report = round.report;
            report.undecided = Some(judged.input.clone());
            if let Ok(value) = serde_json::to_value(&report) {
                let _ = round.control.store.keep_report(round.control.task, &value);
            }
            let _ = why;
            return Settled::Undecided(report);
        }
        Answer::Unread(why) => return refused("unreadable", why),
        Answer::Check(files) => files,
    };
    let ecosystem = loaded.manifest.ecosystem;
    if new_files.is_empty()
        || new_files
            .iter()
            .any(|file| loaded.files.iter().any(|old| old.path == file.path))
    {
        return refused(
            "answer",
            "The answer is new check files, at new paths.".into(),
        );
    }
    // The new check must fail on the rival, or it pins nothing.
    let overlay = [CheckFile {
        path: rival.path.clone(),
        content: rival.content.clone(),
    }];
    let mut extra =
        exec::Extra::for_card(&overlay, &loaded.manifest.deps, &loaded.manifest.interface);
    extra.shared = loaded.manifest.sufficiency.shared;
    let on_rival = exec::run_checks_with(
        round.control.jail,
        round.control.timeline,
        round.control.tree,
        ecosystem,
        &new_files,
        &extra,
        &|| Ok(()),
    );
    let red_on_rival = on_rival.as_ref().is_ok_and(|runs| {
        new_files
            .iter()
            .all(|file| super::probe::green(runs, &file.path) == Some(false))
    });
    if !red_on_rival {
        return refused(
            "pins_nothing",
            format!(
                "The new check passes on the rival, or does not run on it: it does not pin {}.",
                judged.input
            ),
        );
    }
    // The batch with it, adopted as any other: the author's second.
    let mut files = loaded.files.clone();
    files.extend(new_files);
    let reply = format!(
        "```subrosa-checks\n{}\n```",
        serde_json::json!({"ecosystem": ecosystem, "files": files})
    );
    let manifest = match adopt(round.control.store, round.card, &reply, round.step_zero) {
        Adoption::Adopted(manifest) => manifest,
        Adoption::Refused(reasons) => return Settled::Refused(reasons),
        Adoption::Nothing => return refused("kind", "This card's kind takes no checks.".into()),
    };
    // Then on the builder's code.
    let control = Control {
        batch: &manifest.batch,
        ..round.control
    };
    let report = exec::control(&control);
    match report.status {
        Status::Green | Status::GreenUnverifiable => Settled::Closed(report),
        Status::Red => Settled::BuilderWrong(report),
        _ => Settled::Refused(report.reasons),
    }
}
