//! A team's adopted checks (lots C7.3 and C7.4, plan section 8): what
//! decides whether a task card is done, written by one model, adopted and
//! run by the app.
//!
//! The check author is a read-only session of another family than the
//! builder's (`code::team`, C7.1). It writes nothing in the project: its
//! reply ends with one fenced `subrosa-checks` block, the staging zone
//! ([`parse_proposal`]). From there the app, never a model, decides:
//!
//! - [`vet`] refuses a check that cannot fail or cannot be read (always
//!   true, skipped, swallowed, mocking the interface, returning early,
//!   empty, rewriting the harness...), statically;
//! - the staged files are written into the app's own store ([`store`]),
//!   under the data folder the jail is denied (lot C4.1b), each with its
//!   sha256 and the batch with one print;
//! - they are run on step 0, the tree before the builder's code
//!   ([`exec`], inside the jail, with the app's own command line): a
//!   red→green check must fail there on an assertion ([`outcome`] reads the
//!   runner's structured report; a check red because it does not even
//!   import is no red), a green→green check must pass;
//! - the objection seat contests a check too easy to satisfy
//!   ([`objection`]): a contestation sends the batch back to its author
//!   once, then labels the card "checks contested" (pass 4);
//! - [`Decision`] combines the gate's rules: refusing wins over noting,
//!   which wins over adopting.
//!
//! After the builder's commit ([`control`], C7.4) the app re-reads and
//! compares every print, refuses a diff that touches a check or the harness
//! ([`harness`], a closed list per ecosystem), lays the checks over a
//! disposable export of the builder's tree, runs them in the jail, then the
//! project's own confirmed checks, and the exit code decides. The report is
//! the verdict's third source of evidence (`council::verdict`).
//!
//! Nothing here takes a model's word: neither "it is green" nor the command
//! that tests. vitest and jest, whose runner lives in `node_modules`, run
//! only when the project's `node_modules` was there at step 0: the
//! builder's jail cannot write it, and its print is compared at the control
//! ([`deps`]). Without it they are "not verifiable", and a task is never
//! green on them.
//!
//! The static gate is a cheap first filter: after step 0 the
//! discrimination probe ([`probe`]) runs the checks against wrong
//! implementations the app writes itself.
//!
//! Pass 3 makes the barrier structural:
//!
//! - [`separation`]: for pytest and `node --test`, the runner and the checks
//!   run in one process, the project's code (the builder's, or a stub) in
//!   another, each jailed apart, linked by two pipes the app made. The
//!   checks reach the project only through a proxy: JSON data, opaque
//!   handles, exceptions by name, every introspection refused. A stub cannot
//!   be recognized, and the builder's code cannot reach the runner, by
//!   construction rather than by a list of names.
//! - The stubs are plausible ([`probe`]): at the signature of the card's
//!   interface, ordinary code, wrong answers that look right, drawn from a
//!   seed the manifest keeps.
//! - [`mutation`]: at the control, once green, the checks run against
//!   mutants of the builder's own diff.
//!
//! Pass 4 (the pilot's decision) separates two properties:
//!
//! - INTEGRITY, hard: the verdict of an adopted check cannot be changed by
//!   what the builder writes (a green forged, the checks or the harness
//!   touched, the runner fooled, an assertion impersonated). It is held by
//!   structure: the store outside the jail and its prints, the separated
//!   processes (each pipe written by one side, the runner blind to the
//!   project's tree, the project's errors always classes made by the
//!   runner's side), the exit code, a report its exit contradicts read as
//!   neither. A green proves something only where the runner is apart
//!   from the code under test (pytest, `node --test`); elsewhere (Cargo,
//!   vitest, jest) the red is reliable and the green is "green, not
//!   verifiable" ([`Status::GreenUnverifiable`]), given to the review.
//! - SUFFICIENCY, measured and shown, never decided: whether a check is
//!   enough is not decidable by a machine. The gate's notes, the stubs
//!   that pass and the mutants that live ([`Sufficiency`]) go to the
//!   objection seat, which contests or accepts; a contestation sends the
//!   batch back to its author once, then the card goes on labelled "checks
//!   contested". The person is never asked about a stub or a mutant.

pub mod adopt;
pub mod answer;
pub mod deps;
pub mod exec;
pub mod framework;
pub mod harness;
pub mod mutation;
pub mod objection;
pub mod outcome;
pub mod probe;
pub mod round_check;
pub mod separation;
pub mod standing;
pub mod store;
pub mod vet;

use serde::{Deserialize, Serialize};

pub use crate::code::team::cards::CheckKind;
pub use adopt::{adopt, Adoption, Card, JailStepZero, ObjectionSeat, StepZero};
pub use exec::{control, Control, Report, Status};

/// The check author's block.
pub const FENCE: &str = "subrosa-checks";
/// The most files one batch holds.
pub const MAX_FILES: usize = 16;
/// The largest check file.
pub const MAX_FILE_BYTES: usize = 64 * 1024;
/// The largest batch.
pub const MAX_TOTAL_BYTES: usize = 256 * 1024;
/// The longest reply a batch is read from, before any parsing.
pub const MAX_REPLY_BYTES: usize = 512 * 1024;
/// The longest path of a check.
pub const MAX_PATH_CHARS: usize = 200;

/// The runners the app knows how to call and read. A closed list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ecosystem {
    /// pytest, read through `--junitxml`.
    Pytest,
    /// Node's own runner (`node --test`, `node:test` and `node:assert`),
    /// read through its junit reporter.
    NodeTest,
    /// vitest, read through `--reporter=json`: run only from a
    /// `node_modules` of the project lent read-only at step 0 (`deps`).
    Vitest,
    /// jest, read through `--json`, on the same terms as vitest.
    Jest,
    /// `cargo test` on an integration test, read through libtest's text.
    Cargo,
}

impl Ecosystem {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pytest => "pytest",
            Self::NodeTest => "node_test",
            Self::Vitest => "vitest",
            Self::Jest => "jest",
            Self::Cargo => "cargo",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "pytest" => Some(Self::Pytest),
            "node_test" => Some(Self::NodeTest),
            "vitest" => Some(Self::Vitest),
            "jest" => Some(Self::Jest),
            "cargo" => Some(Self::Cargo),
            _ => None,
        }
    }

    /// The exit code the runner gives when tests ran and some failed (the
    /// only exit a red is read from).
    #[must_use]
    pub fn failed_exit(self) -> i32 {
        match self {
            Self::Cargo => 101,
            _ => 1,
        }
    }

    /// Whether `path` is where a check of this ecosystem may go: a new test
    /// file by the runner's own naming, nowhere hidden or generated.
    #[must_use]
    pub fn is_check_path(self, path: &str) -> bool {
        let Some(name) = path.rsplit('/').next() else {
            return false;
        };
        let has = |suffixes: &[&str]| suffixes.iter().any(|suffix| name.ends_with(suffix));
        match self {
            Self::Pytest => {
                name.len() > 8
                    && ((name.starts_with("test_") && name.ends_with(".py"))
                        || name.ends_with("_test.py"))
            }
            Self::NodeTest => {
                has(&[
                    ".test.mjs",
                    ".test.cjs",
                    ".test.js",
                    ".test.mts",
                    ".test.cts",
                    ".test.ts",
                ]) && name.len() > ".test.mjs".len()
            }
            Self::Vitest | Self::Jest => {
                let mut ok = false;
                for infix in [".test.", ".spec."] {
                    if let Some((stem, ext)) = name.rsplit_once(infix) {
                        ok |= !stem.is_empty()
                            && ["js", "ts", "jsx", "tsx", "mjs", "cjs", "mts", "cts"]
                                .contains(&ext);
                    }
                }
                ok
            }
            Self::Cargo => {
                // `tests/<name>.rs` of a crate: an integration test, its own
                // binary, never a module of the crate's code.
                let parts: Vec<&str> = path.split('/').collect();
                parts.len() >= 2
                    && parts[parts.len() - 2] == "tests"
                    && name.ends_with(".rs")
                    && name.len() > 3
                    && name[..name.len() - 3]
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            }
        }
    }
}

/// One check file, as staged.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckFile {
    pub path: String,
    pub content: String,
}

/// The check author's batch, as read from its reply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proposal {
    pub ecosystem: Ecosystem,
    pub files: Vec<CheckFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    ecosystem: String,
    files: Vec<CheckFile>,
}

/// Why a batch is refused or asked about: a rule of a closed list, where,
/// and what the author reads. `detail` is English: it goes to the check
/// author as feedback and to the run's log. What a person reads is
/// [`Reason::sentence`], one translated sentence per rule.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reason {
    pub rule: &'static str,
    pub path: String,
    /// 1-based, 0 when the reason is the file's or the batch's.
    pub line: usize,
    pub detail: String,
    /// What the rule is about, when it names one: the probe's stub.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
}

impl Reason {
    #[must_use]
    pub fn new(rule: &'static str, path: &str, line: usize, detail: impl Into<String>) -> Self {
        Self {
            rule,
            path: path.to_string(),
            line,
            detail: detail.into(),
            subject: None,
        }
    }

    #[must_use]
    pub fn about(mut self, subject: impl Into<String>) -> Self {
        self.subject = Some(subject.into());
        self
    }

    /// The sentence a person reads, in their language: one per rule of the
    /// closed list, the file named when there is one.
    #[must_use]
    pub fn sentence(&self) -> String {
        let what = match self.rule {
            "accepts_any" => crate::tr!("This check never compares a result with a fixed expected value: it may accept any output."),
            "not_verifiable" => crate::tr!("Sub Rosa cannot run this check from outside what the builder writes: it is not verifiable."),
            "not_red_by_assertion" => crate::tr!("Before the code exists, this check must fail on an assertion: it does not."),
            "always_true" | "dead" => crate::tr!("This check holds an assertion that cannot fail."),
            "skip" => crate::tr!("This check skips tests or expects them to fail."),
            "exit" => crate::tr!("This check leaves or signals the test runner."),
            "swallow" => crate::tr!("This check catches what a failed assertion raises."),
            "forge" => crate::tr!("This check raises or forges an assertion by hand, or rewrites the runner."),
            "dynamic" => crate::tr!("This check builds code at run time, or reaches the disk or the environment."),
            "harness" | "harness_file" => crate::tr!("This check names or replaces what decides how tests run."),
            "async" => crate::tr!("This check is a test pytest never runs to its end."),
            "mock_interface" => crate::tr!("This check replaces what the card asks for: it would test its own copy."),
            "import" => crate::tr!("This check imports something other than the runner, the project and its installed packages."),
            "early_return" => crate::tr!("This check returns before its assertions."),
            "no_assertion" | "empty" | "empty_parameters" => crate::tr!("This check asserts nothing."),
            "assert_message" => crate::tr!("This check's assertion fails like any panic: Sub Rosa cannot read it."),
            "no_interface" => crate::tr!("This check never touches what the card asks for."),
            "no_interface_named" => crate::tr!("The card names no interface: the checks cannot be held to one."),
            "duplicate_test" => crate::tr!("Two tests of this check share a name: one hides the other."),
            "answer" => crate::tr!("The check author's answer does not answer this card's contested input."),
            "answer_is_code" => crate::tr!("The check author answered with code: the answer is a value, and Sub Rosa writes the check."),
            "raises_unnamed" => crate::tr!("The check author's answer names an exception the card's text does not name."),
            "round_taken" => crate::tr!("This card already had its round with the check author: it is never opened twice."),
            "author_silent" => crate::tr!("The check author gave no answer: the round stays open for one retry."),
            "retry_taken" => crate::tr!("This card's round has no unanswered attempt left to retry: it is retried once at most."),
            "pins_nothing" => crate::tr!("The check written for the contested input passes on both implementations, or does not run on one of them: it does not settle that input."),
            "cli" => crate::tr!("One of these checks runs the project's command line, so they ran without the separation: neither their red nor their green is verifiable."),
            "path" | "path_taken" | "bounds" => crate::tr!("This check is not a new test file where its runner looks for one."),
            "unreadable" | "ecosystem_unknown" => crate::tr!("The check author's reply cannot be read."),
            "family" => crate::tr!("The check author runs on the builder's family of models."),
            "kind_without_checks" | "kind" => crate::tr!("This card's kind takes no checks."),
            "store" | "print_changed" => crate::tr!("The adopted checks are not what was adopted."),
            "tampered" => crate::tr!("The builder's changes touch a check or what decides how the checks run."),
            "deps_changed" => crate::tr!("A dependency folder of the project changed since the checks were adopted."),
            "green_unverifiable" => crate::tr!("These checks passed, but their runner shares the process of the code under test: a red there is reliable, a green is not proof."),
            "boundary" => crate::tr!("This check reaches past what Sub Rosa passes between the checks and the project's code: it cannot run across it."),
            "red" | "tests_changed" => crate::tr!("The adopted checks did not pass."),
            "project_red" => crate::tr!("A check of the project did not pass."),
            _ => crate::tr!("Sub Rosa refused these checks."),
        };
        if self.path.is_empty() {
            what
        } else {
            format!("{}: {what}", self.path)
        }
    }
}

/// What the app decides about a batch. One combination ([`Decision::and`]):
/// refusing wins over asking, asking over adopting.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "decision", content = "reasons", rename_all = "snake_case")]
pub enum Decision {
    Adopt,
    /// The person must say yes first (a card that names no interface, a
    /// seat unsure).
    Ask(Vec<Reason>),
    Refuse(Vec<Reason>),
}

impl Decision {
    fn rank(&self) -> u8 {
        match self {
            Self::Adopt => 0,
            Self::Ask(_) => 1,
            Self::Refuse(_) => 2,
        }
    }

    /// The more restrictive of the two, with the reasons of that rank from
    /// both.
    #[must_use]
    pub fn and(self, other: Self) -> Self {
        let rank = self.rank().max(other.rank());
        let mut reasons = Vec::new();
        for decision in [self, other] {
            if decision.rank() == rank {
                match decision {
                    Self::Ask(more) | Self::Refuse(more) => reasons.extend(more),
                    Self::Adopt => {}
                }
            }
        }
        match rank {
            0 => Self::Adopt,
            1 => Self::Ask(reasons),
            _ => Self::Refuse(reasons),
        }
    }

    /// Refused when `refused` holds anything, else asked when `asked` does.
    #[must_use]
    pub fn of(refused: Vec<Reason>, asked: Vec<Reason>) -> Self {
        if !refused.is_empty() {
            Self::Refuse(refused)
        } else if !asked.is_empty() {
            Self::Ask(asked)
        } else {
            Self::Adopt
        }
    }

    #[must_use]
    pub fn reasons(&self) -> &[Reason] {
        match self {
            Self::Adopt => &[],
            Self::Ask(reasons) | Self::Refuse(reasons) => reasons,
        }
    }
}

/// One line of what the app learned about how much a batch holds.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub rule: String,
    pub path: String,
    pub detail: String,
}

impl From<&Reason> for Note {
    fn from(reason: &Reason) -> Self {
        Self {
            rule: reason.rule.to_string(),
            path: reason.path.clone(),
            detail: match &reason.subject {
                Some(subject) => format!("{} ({subject})", reason.detail),
                None => reason.detail.clone(),
            },
        }
    }
}

/// The sufficiency of a batch (passes 4 and 5): MEASURED and shown, never
/// decided by the app's heuristics. What the gate's notes, the stubs and the
/// mutants show is information for the review; a contestation is a proof
/// the app runs at the control (`objection`), never an opinion. The person
/// is never asked about a stub, a mutant or a rival.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sufficiency {
    /// The gate's notes: no interface touched, any output accepted...
    #[serde(default)]
    pub notes: Vec<Note>,
    /// The wrong implementations of the app's the checks passed at step 0.
    #[serde(default)]
    pub stubs_passed: Vec<String>,
    /// Why the stubs could not be run, when they could not.
    #[serde(default)]
    pub stubs_unrun: Option<String>,
    /// The batch is its author's second, written after a proved
    /// contestation: a new one proved labels the card, it never sends it
    /// back again.
    #[serde(default)]
    pub returned: bool,
    /// The batch runs without the separation (a check that runs the
    /// project's command line, pass 5): its green is "green, not
    /// verifiable".
    #[serde(default)]
    pub shared: bool,
}

fn batch_refused(rule: &'static str, detail: &str) -> Reason {
    Reason::new(rule, "", 0, detail)
}

/// The check author's batch: the one fenced `subrosa-checks` block of its
/// reply (whole lines: the opening exactly ```` ```subrosa-checks ````, the
/// closing exactly ```` ``` ````; a JSON string cannot hold a line of its
/// own). Two blocks, none, a field this app does not read, an ecosystem it
/// does not know, a batch past its bounds: refused.
pub fn parse_proposal(reply: &str) -> Result<Proposal, Reason> {
    if reply.len() > MAX_REPLY_BYTES {
        return Err(batch_refused(
            "unreadable",
            "The check author's reply is too long to hold its checks.",
        ));
    }
    let mut blocks = Vec::new();
    let mut open: Option<Vec<&str>> = None;
    for line in reply.lines() {
        let line = line.trim_end_matches('\r');
        match open.as_mut() {
            None if line == format!("```{FENCE}") => open = Some(Vec::new()),
            None if line.trim_start().starts_with("```") && line.contains(FENCE) => {
                return Err(batch_refused(
                    "unreadable",
                    "The checks block is not fenced the way Sub Rosa reads it.",
                ));
            }
            None => {}
            Some(body) if line == "```" => {
                blocks.push(body.join("\n"));
                open = None;
            }
            Some(body) => body.push(line),
        }
    }
    if open.is_some() {
        return Err(batch_refused(
            "unreadable",
            "The checks block is not closed.",
        ));
    }
    let json = match blocks.as_slice() {
        [one] => one.clone(),
        [] => {
            return Err(batch_refused(
                "unreadable",
                "The check author's reply holds no checks block.",
            ))
        }
        _ => {
            return Err(batch_refused(
                "unreadable",
                "The check author's reply holds more than one checks block.",
            ))
        }
    };
    let wire: Wire = serde_json::from_str(json.trim()).map_err(|error| {
        batch_refused(
            "unreadable",
            &format!("The checks cannot be read: {error}."),
        )
    })?;
    let Some(ecosystem) = Ecosystem::parse(&wire.ecosystem) else {
        return Err(batch_refused(
            "ecosystem_unknown",
            "The checks name a runner Sub Rosa does not know: they cannot be verified.",
        ));
    };
    Ok(Proposal {
        ecosystem,
        files: wire.files,
    })
}

/// The batch's bounds and paths: refusals, never cuts.
#[must_use]
pub fn check_paths(proposal: &Proposal) -> Vec<Reason> {
    let mut refused = Vec::new();
    if proposal.files.is_empty() || proposal.files.len() > MAX_FILES {
        refused.push(batch_refused(
            "bounds",
            "A batch holds 1 to 16 check files.",
        ));
    }
    let total: usize = proposal.files.iter().map(|file| file.content.len()).sum();
    if total > MAX_TOTAL_BYTES {
        refused.push(batch_refused("bounds", "The batch is larger than 256 KiB."));
    }
    let mut seen = std::collections::BTreeSet::new();
    for file in &proposal.files {
        let path = file.path.as_str();
        if let Some(why) = path_problem(path) {
            refused.push(Reason::new("path", path, 0, why));
            continue;
        }
        if !seen.insert(path.to_ascii_lowercase()) {
            refused.push(Reason::new("path", path, 0, "Two checks share this path."));
        }
        if !proposal.ecosystem.is_check_path(path) {
            refused.push(Reason::new(
                "path",
                path,
                0,
                format!(
                    "Not where a {} check goes (its runner's own test file naming).",
                    proposal.ecosystem.as_str()
                ),
            ));
        }
        if let Some(why) = harness::harness_name(path) {
            refused.push(Reason::new("harness_file", path, 0, why));
        }
        if file.content.len() > MAX_FILE_BYTES {
            refused.push(Reason::new("bounds", path, 0, "Larger than 64 KiB."));
        }
        if file.content.contains('\0') {
            refused.push(Reason::new("bounds", path, 0, "Holds a NUL byte."));
        }
    }
    refused
}

/// Why `path` cannot name a check: absolute, climbing, hidden, generated,
/// odd bytes, too long.
pub(super) fn path_problem(path: &str) -> Option<&'static str> {
    if path.is_empty() || path.chars().count() > MAX_PATH_CHARS {
        return Some("Empty or longer than 200 characters.");
    }
    if path.starts_with('/') || path.contains('\\') || path.contains("//") {
        return Some("Not a relative path with forward slashes.");
    }
    if path
        .chars()
        .any(|c| c.is_control() || !(c.is_ascii_alphanumeric() || "/._-".contains(c)))
    {
        return Some("Holds a character a check path does not need.");
    }
    for part in path.split('/') {
        if part.is_empty() || part == "." || part == ".." || part.starts_with('.') {
            return Some("Climbs, or goes through a hidden folder.");
        }
        let lower = part.to_ascii_lowercase();
        if [
            "node_modules",
            "target",
            "__pycache__",
            "dist",
            "build",
            "venv",
            "site-packages",
        ]
        .contains(&lower.as_str())
        {
            return Some("Goes through a folder of installed or built files.");
        }
    }
    None
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod answer_tests;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod corpus_tests;
#[cfg(test)]
#[cfg(target_os = "macos")]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod jail_tests;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod pass10_tests;
#[cfg(test)]
#[cfg(target_os = "macos")]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod run_tests;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;
