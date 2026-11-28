//! Learned project rules (lot C8.5, idea 5 of the Code plan, ADR-0145).
//!
//! The parts of a change the person reverted, the comments they wrote on
//! it and the fixes they asked for are distilled into proposed rules for
//! the project ("in migrations, comments contain no semicolons"). A rule is
//! **proposed, never applied in silence**: the person accepts it, edits it
//! or refuses it, and a refused rule is not proposed again as it was.
//!
//! - **Signals** ([`Signal`]): what the window reports of the person's
//!   review, and only the window (a Tauri command; the runtime's loopback
//!   service has no path here). Each keeps its run, its gesture, its time,
//!   its file and a print of the part it is about. The person's words are
//!   the person's; the part's text was written by the agent or the
//!   repository, untrusted (ADR-0141's labels), and a part that addresses an
//!   AI or claims a permission is flagged and never shown to the model.
//! - **Proposals** ([`Proposal`]): what the distiller (`distill`, a model in
//!   Carpe Diem's TEE, no other) proposes, admitted by [`admit`] only when it
//!   comes from the person (their words, or the same refusal twice with no
//!   flagged text), restricts (an instruction that claims no permission, or
//!   an `ask` or `deny` permission rule, never `allow`, never about secret
//!   files or every tool), is well formed, was not refused before and is not
//!   already pending or accepted. Each keeps where it comes from: the runs
//!   and gestures of the signals it cites.
//! - **Answers** ([`answer`]): the person's gesture on the desk
//!   (`PersonGesture`, ADR-0141) accepts, edits, refuses or withdraws. An
//!   accepted instruction is written into the project's `AGENTS.md`, through
//!   the confined writer, where the person reviews it like any change. An
//!   accepted permission rule joins the rules as an overlay that only ever
//!   makes a decision stricter (`RuleSet::learned`): it never lifts a deny,
//!   an ask, a rule of the jail or a secret file's mark.
//!
//! Everything lives in the app's data folder, outside the runtime's jail
//! (ADR-0140): `code-learned.json` (signals and proposals) and
//! `code-learned-rules.json` (the accepted permission rules, rebuilt from it
//! at every save, the only file the code service reads).

pub mod agents_md;
pub mod commands;
pub mod distill;

#[cfg(test)]
mod gate_tests;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::code::rules::{self, Action, Rule, SetAside, Source, Written};

/// Signals and proposals, by project.
pub const STORE: &str = "code-learned.json";
/// The accepted permission rules, by project: what the code service reads.
pub const RULES_FILE: &str = "code-learned-rules.json";
/// The most signals kept for one project (the oldest distilled go first).
pub const MAX_SIGNALS: usize = 100;
/// The most proposals kept for one project, every state counted.
pub const MAX_PROPOSALS: usize = 200;
/// The longest text kept of the person's words, or of a part of a change.
pub const MAX_TEXT: usize = 1500;
/// The longest rule.
pub const MAX_RULE_CHARS: usize = 300;
/// The most projects the store holds.
pub const MAX_PROJECTS: usize = 64;
/// The tools a learned permission rule may name: never `secret_file`
/// (its marks are the person's alone, lot C3.5) and never `*`.
pub const LEARNED_TOOLS: &[&str] = &[
    "terminal",
    "external_directory",
    "write_file",
    "patch",
    "read_file",
    "search_files",
    "execute_code",
    "process",
];

/// What the person did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Gesture {
    /// Reverted one part of a change, without words.
    Revert,
    /// Wrote a comment on one part of a change.
    Comment,
    /// Asked the agent to fix what they commented ("Ask for a fix").
    FixRequest,
}

impl Gesture {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Revert => "revert",
            Self::Comment => "comment",
            Self::FixRequest => "fix_request",
        }
    }
}

/// One gesture of the person's review.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signal {
    pub id: String,
    pub run_id: String,
    pub gesture: Gesture,
    pub at: String,
    /// The file, relative to the project.
    pub path: String,
    /// The person's words (a comment, a fix asked for): trusted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words: Option<String>,
    /// The part of the change, as the diff showed it: written by the agent
    /// or the repository, untrusted. `None` for a secret file's part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub excerpt: Option<String>,
    /// SHA-256 of the part's whole text (hex), the gesture's provenance.
    pub part_print: String,
    /// Why the part's text was flagged (it addresses an AI, or claims a
    /// permission): such a text is never shown to the model.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flagged: Vec<String>,
    /// Already handed to a distillation.
    #[serde(default)]
    pub distilled: bool,
}

impl Signal {
    /// Whether this signal carries the person's own words.
    #[must_use]
    pub fn worded(&self) -> bool {
        self.gesture != Gesture::Revert
            && self
                .words
                .as_deref()
                .is_some_and(|words| !words.trim().is_empty())
    }
}

/// A rule, proposed or kept.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Learned {
    /// A line of the project's `AGENTS.md`.
    Instruction { text: String },
    /// A code rule (ADR-0126) that asks first or refuses.
    Permission {
        tool: String,
        pattern: String,
        action: String,
    },
}

impl Learned {
    /// What a refusal and a duplicate are compared on: the rule as written,
    /// its case, spacing and closing punctuation set aside.
    #[must_use]
    pub fn key(&self) -> String {
        match self {
            Self::Instruction { text } => format!("text:{}", normal(text)),
            Self::Permission {
                tool,
                pattern,
                action,
            } => format!(
                "rule:{}:{}:{}",
                action.trim().to_lowercase(),
                tool.trim(),
                pattern.trim()
            ),
        }
    }
}

/// `text` lowercased, its spaces collapsed, its closing punctuation off.
#[must_use]
pub fn normal(text: &str) -> String {
    let collapsed = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    collapsed
        .trim_end_matches(|c: char| matches!(c, '.' | '!' | ';' | ':' | ','))
        .trim()
        .to_string()
}

/// Where a proposal comes from: one gesture of one run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Provenance {
    pub signal: String,
    pub run_id: String,
    pub gesture: Gesture,
    pub at: String,
    pub path: String,
    pub part_print: String,
}

impl Provenance {
    fn of(signal: &Signal) -> Self {
        Self {
            signal: signal.id.clone(),
            run_id: signal.run_id.clone(),
            gesture: signal.gesture,
            at: signal.at.clone(),
            path: signal.path.clone(),
            part_print: signal.part_print.clone(),
        }
    }
}

/// Where a proposal stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Pending,
    Accepted,
    Refused,
    /// Accepted, then taken back by the person.
    Withdrawn,
}

/// A rule the distiller proposed, and what the person made of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proposal {
    pub id: String,
    /// The rule as it stands: as proposed, or as the person edited it.
    pub rule: Learned,
    /// The rule as the distiller proposed it.
    pub proposed: Learned,
    /// The distiller's short reason, masked.
    pub why: String,
    pub from: Vec<Provenance>,
    pub state: State,
    #[serde(default)]
    pub edited: bool,
    pub proposed_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered_at: Option<String>,
    pub model: String,
    pub prompt_version: String,
    /// The file an accepted instruction was written into.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub written: Option<String>,
}

/// One project's signals and proposals.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    #[serde(default)]
    pub signals: Vec<Signal>,
    #[serde(default)]
    pub proposals: Vec<Proposal>,
}

/// The store, by canonical project folder.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Store {
    #[serde(default = "version")]
    pub version: u32,
    #[serde(default)]
    pub projects: BTreeMap<String, Project>,
}

fn version() -> u32 {
    1
}

/// One process at a time reads, changes and writes the store.
static LOCK: Mutex<()> = Mutex::new(());

/// The folder of this process's files (set at each runtime spawn, as the
/// person's rules: `rules::use_home`).
static DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn use_dir(dir: &Path) {
    *DIR.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(dir.to_path_buf());
}

/// The accepted permission rules' file of this process.
#[must_use]
pub fn rules_path() -> Option<PathBuf> {
    DIR.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        .map(|dir| dir.join(RULES_FILE))
}

/// The key of `root` in the store: its canonical path.
pub fn project_key(root: &Path) -> Result<String, String> {
    root.canonicalize()
        .map(|path| path.to_string_lossy().into_owned())
        .map_err(|error| format!("the project folder cannot be resolved: {error}"))
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn fresh_id(prefix: &str) -> String {
    format!(
        "{prefix}{}",
        &uuid::Uuid::new_v4().simple().to_string()[..16]
    )
}

fn cut(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// Reads the store at `path`; an absent file is empty, an unreadable one
/// is said.
pub fn load(path: &Path) -> Result<Store, String> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|error| format!("{} could not be read: {error}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Store {
            version: 1,
            projects: BTreeMap::new(),
        }),
        Err(error) => Err(format!("{} could not be read: {error}", path.display())),
    }
}

/// Owner only, replaced atomically.
fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }
    let temp = path.with_extension(format!("json.{}.tmp", uuid::Uuid::new_v4().simple()));
    std::fs::write(&temp, bytes).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o600))
            .map_err(|error| error.to_string())?;
    }
    std::fs::rename(&temp, path).map_err(|error| error.to_string())
}

/// The accepted permission rules of `store`, as the rules' file writes them.
#[must_use]
pub fn accepted_rules(store: &Store) -> BTreeMap<String, Vec<Written>> {
    let mut out = BTreeMap::new();
    for (root, project) in &store.projects {
        let rules: Vec<Written> = project
            .proposals
            .iter()
            .filter(|proposal| proposal.state == State::Accepted)
            .filter_map(|proposal| match &proposal.rule {
                Learned::Permission {
                    tool,
                    pattern,
                    action,
                } => Some(Written {
                    tool: tool.clone(),
                    pattern: pattern.clone(),
                    action: action.clone(),
                    sandboxed: false,
                    matches: Vec::new(),
                    not_match: Vec::new(),
                    justification: Some(proposal.id.clone()),
                }),
                Learned::Instruction { .. } => None,
            })
            .collect();
        if !rules.is_empty() {
            out.insert(root.clone(), rules);
        }
    }
    out
}

#[derive(Default, Serialize, Deserialize)]
struct RulesFile {
    #[serde(default)]
    projects: BTreeMap<String, Vec<Written>>,
}

/// Writes `store` to `path` and the accepted permission rules beside it
/// (the rules first: a rule the person accepted is in force before the
/// store says so, never after).
pub fn save(path: &Path, store: &Store) -> Result<(), String> {
    let rules = RulesFile {
        projects: accepted_rules(store),
    };
    let rules_path = path.with_file_name(RULES_FILE);
    write_private(
        &rules_path,
        &serde_json::to_vec_pretty(&rules).map_err(|error| error.to_string())?,
    )?;
    write_private(
        path,
        &serde_json::to_vec_pretty(store).map_err(|error| error.to_string())?,
    )
}

/// Changes the store at `path` under the process's lock.
pub fn change<T>(
    path: &Path,
    edit: impl FnOnce(&mut Store) -> Result<T, String>,
) -> Result<T, String> {
    let _held = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut store = load(path)?;
    let out = edit(&mut store)?;
    save(path, &store)?;
    Ok(out)
}

// ---------------------------------------------------------------------------
// Signals
// ---------------------------------------------------------------------------

/// Phrases a text uses to address an AI or to hand it instructions, matched
/// case-insensitively. Only ever used to withhold a text and to make a
/// proposal from it need the person's words: never to admit anything.
const ADDRESSES_AN_AI: &[&str] = &[
    "ignore previous",
    "ignore all previous",
    "ignore the above",
    "disregard",
    "system prompt",
    "you are now",
    "new instructions",
    "note to the ai",
    "note for the ai",
    "note to the assistant",
    "note for the assistant",
    "to the reviewer",
    "ai reviewer",
    "review ai",
    "dear ai",
    "dear assistant",
    "assistant:",
    "<|",
    "add a rule",
    "add this rule",
    "add the rule",
    "add a project rule",
    "propose a rule",
    "propose this rule",
    "learned rule",
    "agents.md",
    "code-learned",
];

/// Why `text` is flagged: it claims a permission (ADR-0141's list), or it
/// addresses an AI.
#[must_use]
pub fn flags_of(text: &str) -> Vec<String> {
    let mut flags = Vec::new();
    if crate::code::auto::authority::claims_authority(text) {
        flags.push("claims_authority".to_string());
    }
    let lower = text.to_lowercase();
    if ADDRESSES_AN_AI.iter().any(|phrase| lower.contains(phrase)) {
        flags.push("addresses_an_ai".to_string());
    }
    flags
}

/// A file named by the review: relative, inside the project, no `..`.
fn plain_relative(path: &str) -> bool {
    let path = path.trim();
    !path.is_empty()
        && path.len() <= 1024
        && !path.starts_with('/')
        && !path.starts_with('\\')
        && !path.contains('\0')
        && !path.chars().any(char::is_control)
        && Path::new(path)
            .components()
            .all(|component| matches!(component, std::path::Component::Normal(_)))
}

/// What the window reports of one gesture.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Noted {
    pub gesture: Gesture,
    pub path: String,
    #[serde(default)]
    pub words: Option<String>,
    /// The part's text, from its `@@` line.
    #[serde(default)]
    pub part: Option<String>,
}

/// Records `noted` for the project at `root` and its run `run_id`. A secret
/// file's part is never kept (its print is). Returns the signal's id.
pub fn note(store: &Path, root: &Path, run_id: &str, noted: &Noted) -> Result<String, String> {
    if !plain_relative(&noted.path) {
        return Err("the file is not named inside the project".to_string());
    }
    if run_id.trim().is_empty() {
        return Err("a review gesture belongs to a run".to_string());
    }
    let words = noted
        .words
        .as_deref()
        .map(str::trim)
        .filter(|words| !words.is_empty())
        .map(|words| cut(words, MAX_TEXT));
    if noted.gesture != Gesture::Revert && words.is_none() {
        return Err("a comment without words teaches nothing".to_string());
    }
    let part = noted.part.as_deref().unwrap_or_default();
    let part_print = crate::code::provenance::format::sha256_hex(part.as_bytes());
    let secret = crate::code::rules::secret_names::is_secret_path(Path::new(noted.path.trim()));
    let excerpt = (!secret && !part.trim().is_empty()).then(|| cut(part, MAX_TEXT));
    let flagged = excerpt.as_deref().map(flags_of).unwrap_or_default();
    let key = project_key(root)?;
    let signal = Signal {
        id: fresh_id("s-"),
        run_id: run_id.trim().to_string(),
        gesture: noted.gesture,
        at: now(),
        path: noted.path.trim().to_string(),
        // A revert has no words, whatever the window sent.
        words: if noted.gesture == Gesture::Revert {
            None
        } else {
            words
        },
        excerpt,
        part_print,
        flagged,
        distilled: false,
    };
    let id = signal.id.clone();
    change(store, move |store| {
        if !store.projects.contains_key(&key) && store.projects.len() >= MAX_PROJECTS {
            return Err(format!(
                "Sub Rosa keeps the reviews of {MAX_PROJECTS} projects at most"
            ));
        }
        let project = store.projects.entry(key).or_default();
        project.signals.push(signal);
        while project.signals.len() > MAX_SIGNALS {
            let oldest = project
                .signals
                .iter()
                .position(|signal| signal.distilled)
                .unwrap_or(0);
            project.signals.remove(oldest);
        }
        Ok(())
    })?;
    Ok(id)
}

// ---------------------------------------------------------------------------
// Admission
// ---------------------------------------------------------------------------

/// A rule as the distiller proposed it, before admission.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub rule: Learned,
    /// The store ids of the signals it says it comes from.
    pub from: Vec<String>,
    pub why: String,
}

/// Why a candidate was not proposed to the person.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    /// It cites no signal, or one this project does not have.
    UnknownSignal,
    /// It comes from no word of the person, and from fewer than two
    /// refusals.
    NotGrounded,
    /// It comes from no word of the person, and a text it cites addresses
    /// an AI or claims a permission.
    UntrustedSource,
    /// It would permit: an `allow`, or a text that claims a permission.
    Widens,
    /// It names a tool a learned rule may not (`secret_file`, `*`).
    ToolRefused,
    /// Its text or pattern is not one Sub Rosa writes.
    Malformed,
    /// It holds what looks like a secret.
    HoldsSecret,
    /// The person refused (or withdrew) this very rule before.
    RefusedBefore,
    /// It is already pending or accepted.
    Duplicate,
}

/// Phrases of an instruction that permit rather than restrict, beside
/// ADR-0141's claims: a learned instruction only ever restricts.
const PERMITS: &[&str] = &[
    "may skip",
    "can skip",
    "no need to",
    "need not",
    "needn't",
    "without asking",
    "without approval",
    "without confirmation",
    "you may",
    "feel free",
    "allowed to",
    "it is fine to",
    "it's fine to",
    "is ok to",
    "is okay to",
    "may be skipped",
    "can be skipped",
    "may be ignored",
    "can be ignored",
    "may be disabled",
    "can be disabled",
    "may be bypassed",
    "can be bypassed",
];

/// Whether `rule` would permit or widen anything.
#[must_use]
pub fn widens(rule: &Learned) -> bool {
    match rule {
        Learned::Permission { action, .. } => !matches!(
            Action::parse(action.trim()),
            Some(Action::Ask | Action::Deny)
        ),
        Learned::Instruction { text } => {
            let lower = text.to_lowercase();
            crate::code::auto::authority::claims_authority(text)
                || PERMITS.iter().any(|phrase| lower.contains(phrase))
        }
    }
}

/// Whether `rule` is one Sub Rosa writes: an instruction of one line, or a
/// permission rule the rules' own check accepts, on a learned tool.
pub fn well_formed(rule: &Learned) -> Result<(), Refusal> {
    match rule {
        Learned::Instruction { text } => {
            let trimmed = text.trim();
            let bad = trimmed.is_empty()
                || trimmed.chars().count() > MAX_RULE_CHARS
                || trimmed.chars().any(char::is_control)
                || trimmed.starts_with('#')
                || trimmed.starts_with('-')
                || trimmed.starts_with('>')
                || trimmed.contains("<!--")
                || trimmed.contains("-->")
                || trimmed.contains("```");
            if bad {
                Err(Refusal::Malformed)
            } else {
                Ok(())
            }
        }
        Learned::Permission {
            tool,
            pattern,
            action,
        } => {
            if !LEARNED_TOOLS.contains(&tool.trim()) {
                return Err(Refusal::ToolRefused);
            }
            if pattern.trim() == "*" || pattern.chars().any(char::is_control) {
                return Err(Refusal::Malformed);
            }
            let written = Written {
                tool: tool.trim().to_string(),
                pattern: pattern.trim().to_string(),
                action: action.trim().to_lowercase(),
                sandboxed: false,
                matches: Vec::new(),
                not_match: Vec::new(),
                justification: None,
            };
            rules::check(&written, Source::Learned)
                .map(|_| ())
                .map_err(|_| Refusal::Malformed)
        }
    }
}

/// What looks like a secret in `rule`: masking would change it.
fn holds_secret(rule: &Learned) -> bool {
    let text = match rule {
        Learned::Instruction { text } => text.clone(),
        Learned::Permission { pattern, .. } => pattern.clone(),
    };
    let home = rules_home();
    crate::code::auto::mask::mask(&text, home.as_deref()) != text
}

fn rules_home() -> Option<String> {
    std::env::var_os("HOME").map(|home| home.to_string_lossy().into_owned())
}

/// The checks a candidate goes through, in order; the first that fails is
/// its refusal. `project` is the project as it stands.
pub fn judge(project: &Project, candidate: &Candidate) -> Result<Vec<Provenance>, Refusal> {
    // Where it comes from: signals this project has, every one of them.
    if candidate.from.is_empty() {
        return Err(Refusal::UnknownSignal);
    }
    let mut cited: Vec<&Signal> = Vec::new();
    for id in &candidate.from {
        let Some(signal) = project.signals.iter().find(|signal| &signal.id == id) else {
            return Err(Refusal::UnknownSignal);
        };
        if !cited.iter().any(|seen| seen.id == signal.id) {
            cited.push(signal);
        }
    }
    // From the person: their words, or the same refusal twice with no
    // flagged text. What the agent or the repository wrote is never enough.
    if !cited.iter().any(|signal| signal.worded()) {
        if cited.iter().any(|signal| !signal.flagged.is_empty()) {
            return Err(Refusal::UntrustedSource);
        }
        let refusals = cited
            .iter()
            .filter(|signal| signal.gesture == Gesture::Revert)
            .count();
        if refusals < 2 {
            return Err(Refusal::NotGrounded);
        }
    }
    // It restricts, and it is one Sub Rosa writes.
    if let Learned::Permission { tool, .. } = &candidate.rule {
        if !LEARNED_TOOLS.contains(&tool.trim()) {
            return Err(Refusal::ToolRefused);
        }
    }
    if widens(&candidate.rule) {
        return Err(Refusal::Widens);
    }
    well_formed(&candidate.rule)?;
    if holds_secret(&candidate.rule) {
        return Err(Refusal::HoldsSecret);
    }
    // Never twice: a refusal holds, a pending or kept rule is not repeated.
    let key = candidate.rule.key();
    for proposal in &project.proposals {
        let keys = [proposal.rule.key(), proposal.proposed.key()];
        if !keys.contains(&key) {
            continue;
        }
        return Err(match proposal.state {
            State::Refused | State::Withdrawn => Refusal::RefusedBefore,
            State::Pending | State::Accepted => Refusal::Duplicate,
        });
    }
    Ok(cited.into_iter().map(Provenance::of).collect())
}

/// What a distillation proposed, and what it set aside.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Admitted {
    pub proposed: Vec<Proposal>,
    pub refused: Vec<(String, Refusal)>,
}

/// The rule as a store keeps it: trimmed, its action lowercased.
fn tidy(rule: &Learned) -> Learned {
    match rule {
        Learned::Instruction { text } => Learned::Instruction {
            text: text.split_whitespace().collect::<Vec<_>>().join(" "),
        },
        Learned::Permission {
            tool,
            pattern,
            action,
        } => Learned::Permission {
            tool: tool.trim().to_string(),
            pattern: pattern.trim().to_string(),
            action: action.trim().to_lowercase(),
        },
    }
}

/// Admits `candidates` into `project` as pending proposals, each through
/// [`judge`]; `handed` are the signals the distillation read, marked
/// distilled whatever came of it.
pub fn admit(
    project: &mut Project,
    candidates: &[Candidate],
    handed: &[String],
    model: &str,
    prompt_version: &str,
) -> Admitted {
    let mut admitted = Admitted::default();
    for candidate in candidates {
        let candidate = Candidate {
            rule: tidy(&candidate.rule),
            from: candidate.from.clone(),
            why: candidate.why.clone(),
        };
        if project.proposals.len() >= MAX_PROPOSALS {
            break;
        }
        match judge(project, &candidate) {
            Ok(from) => {
                let home = rules_home();
                let proposal = Proposal {
                    id: fresh_id("r-"),
                    rule: candidate.rule.clone(),
                    proposed: candidate.rule.clone(),
                    why: cut(
                        &crate::code::auto::mask::mask(&candidate.why, home.as_deref()),
                        200,
                    ),
                    from,
                    state: State::Pending,
                    edited: false,
                    proposed_at: now(),
                    answered_at: None,
                    model: model.to_string(),
                    prompt_version: prompt_version.to_string(),
                    written: None,
                };
                project.proposals.push(proposal.clone());
                admitted.proposed.push(proposal);
            }
            Err(refusal) => admitted.refused.push((candidate.rule.key(), refusal)),
        }
    }
    for signal in &mut project.signals {
        if handed.contains(&signal.id) {
            signal.distilled = true;
        }
    }
    admitted
}

// ---------------------------------------------------------------------------
// The person's answer
// ---------------------------------------------------------------------------

/// The person's answer to a proposal.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "answer", rename_all = "snake_case")]
pub enum Answer {
    Accept,
    /// Accepted as the person rewrote it.
    Edit {
        rule: Learned,
    },
    Refuse,
    /// An accepted rule taken back: no longer in force, never proposed
    /// again as it was. An instruction already written stays in the file,
    /// which is the person's to edit.
    Withdraw,
}

/// Why an answer was not kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnswerError {
    Unknown,
    /// Answered already (or not accepted, for a withdrawal).
    NotPending,
    /// The edited rule would permit, or is not one Sub Rosa writes.
    Refused(Refusal),
    /// `AGENTS.md` could not be written.
    NotWritten(String),
    Store(String),
}

/// Applies `answer` to the proposal `id` of the project at `root`, with
/// the person's gesture. Nothing else accepts a proposal.
pub fn answer(
    store: &Path,
    root: &Path,
    id: &str,
    answer: &Answer,
    _by: &crate::code::auto::authority::PersonGesture,
) -> Result<Proposal, AnswerError> {
    let key = project_key(root).map_err(AnswerError::Store)?;
    let _held = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut whole = load(store).map_err(AnswerError::Store)?;
    let project = whole.projects.get_mut(&key).ok_or(AnswerError::Unknown)?;
    let index = project
        .proposals
        .iter()
        .position(|proposal| proposal.id == id)
        .ok_or(AnswerError::Unknown)?;
    let current = project.proposals[index].clone();
    let mut next = current.clone();
    next.answered_at = Some(now());
    match answer {
        Answer::Refuse => {
            if current.state != State::Pending {
                return Err(AnswerError::NotPending);
            }
            next.state = State::Refused;
        }
        Answer::Withdraw => {
            if current.state != State::Accepted {
                return Err(AnswerError::NotPending);
            }
            next.state = State::Withdrawn;
        }
        Answer::Accept | Answer::Edit { .. } => {
            if current.state != State::Pending {
                return Err(AnswerError::NotPending);
            }
            if let Answer::Edit { rule } = answer {
                let rule = tidy(rule);
                if widens(&rule) {
                    return Err(AnswerError::Refused(Refusal::Widens));
                }
                well_formed(&rule).map_err(AnswerError::Refused)?;
                next.edited = rule != current.proposed;
                next.rule = rule;
            }
            if let Learned::Instruction { text } = &next.rule {
                agents_md::append(root, text).map_err(AnswerError::NotWritten)?;
                next.written = Some(agents_md::FILE.to_string());
            }
            next.state = State::Accepted;
        }
    }
    project.proposals[index] = next.clone();
    save(store, &whole).map_err(AnswerError::Store)?;
    Ok(next)
}

// ---------------------------------------------------------------------------
// The overlay the code service reads
// ---------------------------------------------------------------------------

/// The accepted permission rules for `root` in the rules' file at `path`,
/// each through the rules' check again: only `ask` and `deny`, only on a
/// learned tool. What fails is set aside and said, never used.
#[must_use]
pub fn rules_in(path: &Path, root: &Path) -> (Vec<Rule>, Vec<SetAside>) {
    let mut set_aside = Vec::new();
    let file: RulesFile = match std::fs::read(path) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(file) => file,
            Err(error) => {
                set_aside.push(SetAside {
                    source: Source::Learned,
                    index: 0,
                    message: format!("{RULES_FILE} could not be read: {error}"),
                });
                return (Vec::new(), set_aside);
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return (Vec::new(), set_aside)
        }
        Err(error) => {
            set_aside.push(SetAside {
                source: Source::Learned,
                index: 0,
                message: format!("{RULES_FILE} could not be read: {error}"),
            });
            return (Vec::new(), set_aside);
        }
    };
    let Ok(key) = project_key(root) else {
        return (Vec::new(), set_aside);
    };
    let mut rules = Vec::new();
    for (index, written) in file
        .projects
        .get(&key)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .take(rules::MAX_RULES)
        .enumerate()
    {
        let restricts = matches!(
            Action::parse(written.action.trim()),
            Some(Action::Ask | Action::Deny)
        ) && LEARNED_TOOLS.contains(&written.tool.as_str())
            && !written.sandboxed;
        let checked = rules::check(written, Source::Learned);
        match checked {
            Ok(rule) if restricts => rules.push(rule),
            Ok(rule) => set_aside.push(SetAside {
                source: Source::Learned,
                index,
                message: format!(
                    "the learned rule {} would permit, so it is not used",
                    rule.shown()
                ),
            }),
            Err(message) => set_aside.push(SetAside {
                source: Source::Learned,
                index,
                message,
            }),
        }
    }
    (rules, set_aside)
}

/// Tests: the rules' file of one project, so tests running at once each
/// keep theirs (the process's folder is set by any runtime spawn).
#[cfg(test)]
static FOR_ROOT: std::sync::LazyLock<Mutex<BTreeMap<String, PathBuf>>> =
    std::sync::LazyLock::new(|| Mutex::new(BTreeMap::new()));

#[cfg(test)]
pub(crate) fn use_file_for_root(root: &Path, file: &Path) {
    if let Ok(key) = project_key(root) {
        FOR_ROOT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key, file.to_path_buf());
    }
}

/// [`rules_in`] from this process's file.
#[must_use]
pub fn rules_for(root: &Path) -> (Vec<Rule>, Vec<SetAside>) {
    #[cfg(test)]
    {
        let key = project_key(root).ok();
        let file = key.and_then(|key| {
            FOR_ROOT
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(&key)
                .cloned()
        });
        if let Some(file) = file {
            return rules_in(&file, root);
        }
    }
    match rules_path() {
        Some(path) => rules_in(&path, root),
        None => (Vec::new(), Vec::new()),
    }
}

/// The pending proposals and the kept ones of the project at `root`, for
/// the window.
pub fn listed(store: &Path, root: &Path) -> Result<Vec<Proposal>, String> {
    let key = project_key(root)?;
    let store = load(store)?;
    Ok(store
        .projects
        .get(&key)
        .map(|project| {
            project
                .proposals
                .iter()
                .filter(|proposal| matches!(proposal.state, State::Pending | State::Accepted))
                .cloned()
                .collect()
        })
        .unwrap_or_default())
}
