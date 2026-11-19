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
//!   ([`objection`]): it only ever refuses or asks;
//! - [`Decision`] combines all of it: refusing wins over asking, which wins
//!   over adopting.
//!
//! After the builder's commit ([`control`], C7.4) the app re-reads and
//! compares every print, refuses a diff that touches a check or the harness
//! ([`harness`], a closed list per ecosystem), lays the checks over a
//! disposable export of the builder's tree, runs them in the jail, then the
//! project's own confirmed checks, and the exit code decides. The report is
//! the verdict's third source of evidence (`council::verdict`).
//!
//! Nothing here takes a model's word: neither "it is green" nor the command
//! that tests. An ecosystem the app cannot run from outside the folder the
//! builder writes (vitest and jest, whose runner lives in `node_modules`)
//! is "not verifiable", and a task is never green on it.

pub mod adopt;
pub mod exec;
pub mod harness;
pub mod objection;
pub mod outcome;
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
    /// vitest, read through `--reporter=json` (not run: see [`runnable`]).
    ///
    /// [`runnable`]: Ecosystem::runnable
    Vitest,
    /// jest, read through `--json` (not run either).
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

    /// Whether the app runs this ecosystem's checks. Its runner must come
    /// from outside every folder the builder writes: the interpreter, Node
    /// or Cargo the app finds on the person's `PATH`. vitest and jest run
    /// from the project's `node_modules`, which the builder writes and the
    /// capture leaves out whole: a runner rewritten there would report what
    /// it likes. Their reports are read, never trusted to decide.
    #[must_use]
    pub fn runnable(self) -> bool {
        matches!(self, Self::Pytest | Self::NodeTest | Self::Cargo)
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
/// and what the author or the person reads. In English: it goes to the
/// check author as feedback and to the run's log; the interface (C7.6)
/// names the rule, never this sentence.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reason {
    pub rule: &'static str,
    pub path: String,
    /// 1-based, 0 when the reason is the file's or the batch's.
    pub line: usize,
    pub detail: String,
}

impl Reason {
    #[must_use]
    pub fn new(rule: &'static str, path: &str, line: usize, detail: impl Into<String>) -> Self {
        Self {
            rule,
            path: path.to_string(),
            line,
            detail: detail.into(),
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
fn path_problem(path: &str) -> Option<&'static str> {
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
mod corpus_tests;
#[cfg(test)]
#[cfg(target_os = "macos")]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod jail_tests;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;
