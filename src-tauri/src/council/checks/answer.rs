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
//! - the new check runs, before any adoption, on the rival and on the
//!   builder's code, under the same jails ([`separates`], pass 8, the
//!   pilot's decision). It says what E must give by the card, and it is
//!   the builder's code it judges: red there, it is a catch, whatever the
//!   rival does; green there, it must be red on the rival, the proof that
//!   it pins something. Green on both, or not run on one side, it settles
//!   nothing: refused, with its cause, and nothing is adopted;
//! - the batch with it goes through the same adoption as any other
//!   (`adopt`: the gate, step 0, the stubs), as the author's second batch;
//! - then it runs on the builder's code as a control: it fails on the
//!   rival and is green there, the hole is closed and the card goes on,
//!   unlabelled; it is red there, the builder was wrong on E and the card
//!   goes back to the builder with the red check, a real catch; a control
//!   that says otherwise than the run before the adoption is refused;
//! - "the card does not decide E": the card goes on with "the card does not
//!   say what E must return", for the pilot to read.
//!
//! One round per card. A rival found after it is counted, never acted on.
//!
//! Pass 7 (the pilot's decision): the SAME result asks the question too.
//! When the seat's rival gives on E what the builder's code gives, E is
//! still a question the card must settle: the rival may exploit the very
//! hole the builder's code has, and condition (b) cannot tell them apart.
//! The author is then told E ALONE, neither the result nor the rival
//! ([`question`]), and answers the same way. The answer passes the same
//! adoption, except the separation, which has no object here: the rival
//! gives what the builder's code gives, so a check red on one is red on
//! the other, and asking for it would refuse every answer.
//! Green on the builder's code: adopted, unlabelled; red: back to the
//! builder, a real catch; "the card does not decide": the same sentence.
//! It is THE round of the card: one round in all, proved or not.
//!
//! Pass 8 (the pilot's decision): the check judges the builder's code;
//! the rival only shows that it pins something. Pass 6's "fails on the
//! rival" presumed the rival the wrong side: when the rival was right and
//! the builder wrong (`h12`), the author's right check passed on the rival
//! and was refused, and the builder went uncaught.
//!
//! Pass 9 (the pilot's decision, the audit's E1 to E3): the author answers
//! with a VALUE, never code, and the app writes the check
//! (`super::round_check`). A catch needs a red by that check's one
//! assertion on the builder's code; anything else is "not run" and the
//! answer is refused. The round is a file of the store, written before
//! the author is asked ([`ask`]): a second control, a report settled twice
//! or a restart open nothing, and each is counted.

use super::adopt::{adopt_round, Adoption, Card, StepZero};
use super::exec::{self, Control, Report, Status};
use super::objection::{Contestation, Outcome};
use super::round_check::{self, Said, ANSWER_FENCE};
use super::{parse_proposal, CheckFile, Reason};

/// What the check author is asked: its system prompt.
pub const SYSTEM: &str = "You are the check author of a Sub Rosa team: you write the tests that decide whether a task card is done. Two implementations of the card's module both pass your checks, and on one input they give different results; one of them is the builder's, and you are not told which. Decide, by the card's own words, what that input must give. You write no code: Sub Rosa writes the check from your answer, one call on that input and one assertion. Reply with one fenced block tagged subrosa-answer holding exactly one of: {\"returns\": <the JSON value the call must return>}; {\"raises\": \"<the name of the exception the call must raise>\"}, only an exception the card's own text names; {\"undecided\": \"<one sentence>\"} if the card's words do not decide what the input must give.";

/// What the check author is asked on the same result (pass 7): the input
/// alone, never a result, never the rival.
pub const SYSTEM_SAME: &str = "You are the check author of a Sub Rosa team: you write the tests that decide whether a task card is done. Your checks leave one input of the card's module open: they do not say what it must give. Decide, by the card's own words, what that input must give. You write no code: Sub Rosa writes the check from your answer, one call on that input and one assertion. Reply with one fenced block tagged subrosa-answer holding exactly one of: {\"returns\": <the JSON value the call must return>}; {\"raises\": \"<the name of the exception the call must raise>\"}, only an exception the card's own text names; {\"undecided\": \"<one sentence>\"} if the card's words do not decide what the input must give.";

/// Why the author is asked (pass 7).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Asked {
    /// A proved contestation: two results on E.
    Proved,
    /// The rival gave on E what the builder's code gives: E alone.
    SameResult,
}

/// Whether a judged contestation asks the author a question, and which:
/// proved, or set aside on the same result (both conditions measured by
/// the app: every check green on the rival, the two results compared).
#[must_use]
pub fn asked(judged: &Contestation) -> Option<Asked> {
    judged.proposal.as_ref()?;
    if judged.proved {
        return Some(Asked::Proved);
    }
    if judged.set_aside == Some(super::objection::SetAside::SameResult) {
        return Some(Asked::SameResult);
    }
    None
}

/// The author's system prompt for that question.
#[must_use]
pub fn system(asked: Asked) -> &'static str {
    match asked {
        Asked::Proved => SYSTEM,
        Asked::SameResult => SYSTEM_SAME,
    }
}

/// The question: the card, the checks, the input and, on a proved
/// contestation, the two results, in an order drawn from `seed`, never
/// saying which is the builder's. On the same result (pass 7), the input
/// alone: neither the result nor the rival. Pass 9 (B1): each result in
/// one normalized form ([`shown`]), the same for both sides; what the two
/// say still tells, by their content alone.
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
    if asked(judged) == Some(Asked::SameResult) {
        out.push_str(&format!(
            "\nThe input your checks leave open: {}\n",
            judged.input
        ));
        out.push_str(&format!("\nAnswer in one {ANSWER_FENCE} block.\n"));
        return out;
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
    out.push_str(&format!("\nAnswer in one {ANSWER_FENCE} block.\n"));
    out
}

/// One result as the author reads it: a value in its compact JSON form
/// (pass 9, B1: parsed and written again, so nothing but the value
/// itself differs between the two sides), an exception by its name.
#[must_use]
pub fn shown(outcome: &Outcome) -> String {
    match outcome {
        Outcome::Value(value) => serde_json::from_str::<serde_json::Value>(value)
            .map_or_else(|_| value.trim().to_string(), |parsed| parsed.to_string()),
        Outcome::Raised(name) => format!("an exception {}", name.trim()),
        Outcome::Unknown(_) => "nothing comparable".into(),
    }
}

/// What the author said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// A value, an exception, or "the card does not decide" (pass 9).
    Said(Said),
    /// Check files: code, never an answer since pass 9. Read only to say
    /// why it is refused.
    Code(Vec<CheckFile>),
    Unread(String),
}

/// The author's reply, read: one `subrosa-answer` block, strictly.
#[must_use]
pub fn read(reply: Option<&str>) -> Answer {
    let Some(reply) = reply else {
        return Answer::Unread("the check author did not answer".into());
    };
    match round_check::read_said(reply) {
        Ok(said) => Answer::Said(said),
        Err(why) => match parse_proposal(reply) {
            Ok(proposal) if !reply.contains(&format!("```{ANSWER_FENCE}")) => {
                Answer::Code(proposal.files)
            }
            _ => Answer::Unread(why),
        },
    }
}

/// How a round ended.
#[derive(Debug)]
pub enum Settled {
    /// The new check is green on the builder's code (and red on the
    /// rival, on a proved round): the hole is closed, the card goes on
    /// unlabelled with the batch adopted.
    Closed(Report),
    /// The new check is red on the builder's code (whatever the rival
    /// gives): the builder was wrong on the input, the card goes back to it
    /// with the red check.
    BuilderWrong(Report),
    /// The card does not decide the input: the card goes on, the sentence
    /// for the pilot (the report kept with it).
    Undecided(Report),
    /// The answer pins nothing (green on both sides, or not run on one,
    /// pass 8), or was not adopted, or cannot be read.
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

/// Asks the check author, once per card (pass 9, E3): the round is
/// written in the store BEFORE `author` is called, a file only one call
/// can create. A round already opened asks nothing, and is counted.
///
/// Pass 10 (F4): the round is consumed only if the author ANSWERED. A call
/// that gave nothing (the network, a 5xx, a 429, a body not read: `author`
/// gives `None`) leaves the round "tried, without an answer": counted
/// ("no answer"), said (`author_silent`), and open to ONE explicit retry
/// ([`ask_again`]), never to a loop.
///
/// # Errors
///
/// The card's round was already opened (or the store cannot write it):
/// the author is not asked.
pub fn ask(
    store: &super::store::Store,
    task: &str,
    judged: &Contestation,
    author: &dyn Fn() -> Option<String>,
) -> Result<Option<String>, Reason> {
    store
        .open_round(task, &judged.input)
        .map_err(|broken| Reason::new("round_taken", "", 0, broken.message()))?;
    Ok(record(store, task, author()))
}

/// The ONE explicit retry of a round whose author gave no answer (pass 10,
/// F4): only a round tried without an answer, never settled, never
/// retried before. The retry is written before the author is asked again,
/// a file only one call can create. Whatever comes of it, no other retry.
///
/// # Errors
///
/// The round has no unanswered attempt, or was settled, or was already
/// retried: the author is not asked, and the refusal is counted.
pub fn ask_again(
    store: &super::store::Store,
    task: &str,
    author: &dyn Fn() -> Option<String>,
) -> Result<Option<String>, Reason> {
    store
        .retry_round(task)
        .map_err(|broken| Reason::new("retry_taken", "", 0, broken.message()))?;
    Ok(record(store, task, author()))
}

/// Keeps what the author gave: an answer consumes the round, nothing
/// leaves it tried without one.
fn record(store: &super::store::Store, task: &str, reply: Option<String>) -> Option<String> {
    if reply.is_some() {
        let _ = store.mark_answered(task);
    } else {
        let _ = store.mark_silent(task);
    }
    reply
}

/// Runs the author's `reply` to the contestation of `round`.
#[must_use]
#[allow(clippy::needless_pass_by_value, clippy::too_many_lines)]
pub fn settle(round: Round<'_>, reply: Option<&str>) -> Settled {
    let refused = |rule: &'static str, detail: String| {
        Settled::Refused(vec![Reason::new(rule, "", 0, detail)])
    };
    let Some(judged) = round.report.contestation.clone() else {
        return refused("answer", "No contestation to answer.".into());
    };
    let (Some(kind), Some(rival)) = (asked(&judged), judged.proposal.clone()) else {
        return refused(
            "answer",
            "The contestation was neither proved nor the same result.".into(),
        );
    };
    if !round.card.returned {
        return refused("answer", "The answer is the author's second batch.".into());
    }
    // Pass 10 (F4): no answer, no round consumed. The round stays tried,
    // without an answer, and settles when an answer comes.
    if reply.is_none() {
        let _ = round
            .control
            .store
            .count_round_again(round.control.task, "unanswered");
        return refused(
            "author_silent",
            "The check author gave no answer: the round stays open for one retry.".into(),
        );
    }
    // One round per card (pass 9, E3): opened before the author was asked,
    // settled once.
    if let Err(broken) = round.control.store.settle_round(round.control.task) {
        return refused("round_taken", broken.message());
    }
    let loaded = match round
        .control
        .store
        .load(round.control.task, round.control.batch)
    {
        Ok(loaded) => loaded,
        Err(broken) => return refused("print_changed", broken.message()),
    };
    let ecosystem = loaded.manifest.ecosystem;
    // The author's value, and the check the app writes from it (pass 9).
    let (new_files, rendered): (Vec<CheckFile>, Option<CheckFile>) = match read(reply) {
        Answer::Said(Said::Undecided(_)) => return undecided(round, &judged.input, kind),
        Answer::Said(said) => {
            if let Said::Raises(name) = &said {
                if !round_check::named_by_card(&loaded.manifest.interface, name) {
                    return refused(
                        "raises_unnamed",
                        format!("The card's text names no exception {name}: the answer reads a precondition the card does not write."),
                    );
                }
            }
            let Some(file) = round_check::render(ecosystem, &loaded.files, &rival, &said) else {
                return refused(
                    "answer",
                    "Sub Rosa has no check to write from an answer for this runner.".into(),
                );
            };
            (vec![file.clone()], Some(file))
        }
        Answer::Code(_) => {
            return refused(
                "answer_is_code",
                "The answer is a value: Sub Rosa writes the check, never the author's code.".into(),
            )
        }
        Answer::Unread(why) => return refused("unreadable", why),
    };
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
    // On a proved contestation, the new check runs on both sides before
    // anything is adopted (pass 8): red on the builder's code, a catch;
    // green there and red on the rival, the hole closed; green on both, or
    // not run on one side, refused. On the same result the rival gives what
    // the builder's code gives: the rival has no object (pass 7).
    let on_builder = on_side(&round, &loaded, &new_files, None);
    // Pass 10 (F6): what the builder's code gave on E is a value JSON does
    // not say (a set, bytes, a NaN, a negative zero, `undefined`): the
    // comparison decides nothing, the card does not decide E.
    if let Side::NotJson = on_builder {
        return undecided(round, &judged.input, kind);
    }
    let expected = if kind == Asked::Proved {
        let on_rival = on_side(&round, &loaded, &new_files, Some(&rival)).verdict();
        match separates(on_rival, on_builder.verdict()) {
            Ok(fails_on) => Some(fails_on),
            Err(cause) => {
                return refused(
                    "pins_nothing",
                    format!(
                        "The new check {cause}: it does not settle {}.",
                        judged.input
                    ),
                )
            }
        }
    } else {
        None
    };
    // The batch with it, adopted as any other: the author's second.
    let mut files = loaded.files.clone();
    files.extend(new_files.iter().cloned());
    let reply = format!(
        "```subrosa-checks\n{}\n```",
        serde_json::json!({"ecosystem": ecosystem, "files": files})
    );
    let manifest = match adopt_round(
        round.control.store,
        round.card,
        &reply,
        round.step_zero,
        rendered.as_ref(),
    ) {
        Adoption::Adopted(manifest) => manifest,
        Adoption::Refused(reasons) => return Settled::Refused(reasons),
        Adoption::Nothing => return refused("kind", "This card's kind takes no checks.".into()),
    };
    // Then on the builder's code.
    let control = Control {
        batch: &manifest.batch,
        ..round.control
    };
    let mut report = exec::control(&control);
    report.asked = Some(kind);
    if let Ok(value) = serde_json::to_value(&report) {
        let _ = round.control.store.keep_report(round.control.task, &value);
    }
    // What the new check itself gave there: red BY ITS ASSERTION, or green
    // (pass 9, E1); anything else did not run it.
    let verdict = each_or_none(
        new_files
            .iter()
            .map(|file| round_check::by_the_assertion(&report.runs, &file.path))
            .collect(),
    );
    let green =
        verdict == Some(true) && matches!(report.status, Status::Green | Status::GreenUnverifiable);
    let red = verdict == Some(false) && report.status == Status::Red;
    match expected {
        // The same result (pass 7): the control on the builder's code
        // decides alone.
        None if green => Settled::Closed(report),
        None if red => Settled::BuilderWrong(report),
        Some(FailsOn::Rival) if green => Settled::Closed(report),
        Some(FailsOn::Builder) if red => Settled::BuilderWrong(report),
        Some(_) if green || red => refused(
            "pins_nothing",
            format!(
                "The new check, once adopted, gave on the builder's code another result than its run before: it does not settle {}.",
                judged.input
            ),
        ),
        _ if verdict.is_none() => refused(
            "pins_nothing",
            format!(
                "The new check, once adopted, did not run its assertion on the builder's code: it does not settle {}.",
                judged.input
            ),
        ),
        _ => Settled::Refused(report.reasons),
    }
}

/// The side an answer that settles E fails on (pass 8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailsOn {
    /// Red on the rival, green on the builder's code: the hole is closed.
    Rival,
    /// Red on the builder's code, whatever the rival gives: a real catch.
    Builder,
}

/// What the answer settles (pass 8, the pilot's decision). The check says
/// what E must give by the card, and it is the builder's code it judges:
/// red there, a catch, whether the rival passes or not; green there, it
/// must be red on the rival, the proof that it pins something. Each side
/// is `Some(true)` (every new file green), `Some(false)` (every one red by
/// its assertion, pass 9) or `None` (it does not run there, or splits).
/// Otherwise, why it settles nothing.
///
/// # Errors
///
/// The cause, said to the author's log: it passes on both sides, or does
/// not run on one.
pub fn separates(
    on_rival: Option<bool>,
    on_builder: Option<bool>,
) -> Result<FailsOn, &'static str> {
    match (on_rival, on_builder) {
        (None, _) => Err("does not run on the rival, or splits there"),
        (_, None) => Err("does not run on the builder's code, or splits there"),
        (_, Some(false)) => Ok(FailsOn::Builder),
        (Some(false), Some(true)) => Ok(FailsOn::Rival),
        (Some(true), Some(true)) => Err("passes on the rival and on the builder's code"),
    }
}

/// Every verdict the same, or `None`.
fn each_or_none(each: Vec<Option<bool>>) -> Option<bool> {
    if !each.is_empty() && each.iter().all(|green| *green == Some(true)) {
        Some(true)
    } else if !each.is_empty() && each.iter().all(|green| *green == Some(false)) {
        Some(false)
    } else {
        None
    }
}

/// Where the new checks stand on one side, before any adoption (pass 8):
/// over the rival (`rival`), or on the builder's code as it stands
/// (`None`), under the control's jails. `Some(true)`: every new file green;
/// `Some(false)`: every one red BY ITS ASSERTION (pass 9, E1); `None`:
/// neither.
fn on_side(
    round: &Round<'_>,
    loaded: &super::store::Loaded,
    new_files: &[CheckFile],
    rival: Option<&super::objection::Rival>,
) -> Side {
    let ecosystem = loaded.manifest.ecosystem;
    let overlay: Vec<CheckFile> = rival
        .map(|rival| CheckFile {
            path: rival.path.clone(),
            content: rival.content.clone(),
        })
        .into_iter()
        .collect();
    let mut extra =
        exec::Extra::for_card(&overlay, &loaded.manifest.deps, &loaded.manifest.interface);
    extra.shared = loaded.manifest.sufficiency.shared;
    let Ok(runs) = exec::run_checks_with(
        round.control.jail,
        round.control.timeline,
        round.control.tree,
        ecosystem,
        new_files,
        &extra,
        &|| Ok(()),
    ) else {
        return Side::Verdict(None);
    };
    if new_files
        .iter()
        .any(|file| round_check::not_comparable(&runs, &file.path).is_some())
    {
        return Side::NotJson;
    }
    Side::Verdict(each_or_none(
        new_files
            .iter()
            .map(|file| round_check::by_the_assertion(&runs, &file.path))
            .collect(),
    ))
}

/// Where the new checks stand on one side (pass 10, F6).
enum Side {
    /// Green, red by the assertion, or neither (see [`on_side`]).
    Verdict(Option<bool>),
    /// What the call gave is a value JSON does not say.
    NotJson,
}

impl Side {
    fn verdict(&self) -> Option<bool> {
        match self {
            Self::Verdict(verdict) => *verdict,
            Self::NotJson => None,
        }
    }
}

/// "The card does not decide E": the card goes on with the sentence for
/// the pilot, the report kept with it.
fn undecided(round: Round<'_>, input: &str, kind: Asked) -> Settled {
    let mut report = round.report;
    report.undecided = Some(input.to_string());
    report.asked = Some(kind);
    if let Ok(value) = serde_json::to_value(&report) {
        let _ = round.control.store.keep_report(round.control.task, &value);
    }
    Settled::Undecided(report)
}
