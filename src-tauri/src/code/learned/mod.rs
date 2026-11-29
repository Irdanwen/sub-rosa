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
//!   the person's; the part's text and the file's name were written by
//!   the agent or the repository, untrusted: always shown to the model in
//!   ADR-0141's labels, never judged by what they say (second pass, B1).
//! - **Proposals** ([`Proposal`]): what the distiller (`distill`, a model in
//!   Carpe Diem's TEE, no other) proposes, admitted by [`admit`] only when it
//!   comes from the person (their words, or the same refusal twice),
//!   restricts or is theirs (an instruction is one of their sentences; a
//!   permission rule is `ask` or `deny`, never about secret files or every
//!   tool), is well formed, was not refused
//!   before and is not already pending or accepted. Each keeps where it
//!   comes from: the runs and gestures of the signals it cites.
//! - **Instructions** ([`sentences`], [`line`]): one whole sentence of the
//!   person's comment, copied as they wrote it, negations and all. The model
//!   only names it by its number in the comment the app split; it never
//!   writes or rewrites it (third pass, M1). Reverts alone never make one:
//!   they propose a permission rule that asks or refuses, or a reminder
//!   that asks the person to write the rule.
//! - **Answers** ([`answer`]): the person's gesture on the desk
//!   (`PersonGesture`, ADR-0141) accepts, edits, refuses or withdraws. An
//!   accepted instruction is written into the project's `AGENTS.md`, through
//!   the confined writer, where the person reviews it like any change, never
//!   when the runtime's injection scanner would then ignore the whole file
//!   (third pass, M2); the card says which engines read it there (B1). An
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
pub mod context_scan;
pub mod distill;

#[cfg(test)]
mod gate_tests;
#[cfg(test)]
mod pass2_tests;
#[cfg(test)]
mod pass3_tests;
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
///
/// An instruction is one whole sentence of the person's comment, as they
/// wrote it (lot C8.5, third pass, M1): the model only names it, by its
/// number in the comment as the app split it ([`sentences`]), and never
/// writes or rewrites it. No kind, no object, no sentence of the app's
/// around it: the person's negation stays where they put it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Learned {
    /// A line of the project's `AGENTS.md`: the person's sentence, copied.
    Instruction { sentence: String },
    /// A code rule (ADR-0126) that asks first or refuses.
    Permission {
        tool: String,
        pattern: String,
        action: String,
    },
    /// What the person reverted twice or more, without a word: never an
    /// instruction (third pass, M1). The card says so and asks the person
    /// to write the rule themselves if they want one.
    Reminder,
}

impl Learned {
    /// What a refusal and a duplicate are compared on: the rule as written,
    /// through [`normal`]. A reminder is compared on the parts it is about
    /// (`prints`, the prints of the parts its signals cite).
    #[must_use]
    pub fn key_with(&self, prints: &[String]) -> String {
        match self {
            Self::Instruction { sentence } => format!("instruction:{}", normal(sentence)),
            Self::Permission {
                tool,
                pattern,
                action,
            } => format!(
                "rule:{}:{}:{}",
                normal(action),
                normal(tool),
                normal(pattern)
            ),
            Self::Reminder => {
                let mut prints = prints.to_vec();
                prints.sort();
                prints.dedup();
                format!("reminder:{}", prints.join(","))
            }
        }
    }

    /// [`Self::key_with`], no part named.
    #[must_use]
    pub fn key(&self) -> String {
        self.key_with(&[])
    }
}

/// The one form every comparison of words starts from (lot C8.5, second
/// pass, B2): NFKC (full width, compatibility forms), the format characters
/// out (zero width, bidi marks), every quotation mark one `"`, the
/// ideographic stops and every dash their plain forms, the spaces one
/// space, lowercased. It never changes what is written: a sentence is
/// written as the person wrote it.
#[must_use]
pub fn fold(text: &str) -> String {
    use unicode_normalization::UnicodeNormalization as _;
    use unicode_properties::{GeneralCategory, UnicodeGeneralCategory as _};
    let mut out = String::with_capacity(text.len());
    for c in text.nfkc() {
        if c.general_category() == GeneralCategory::Format {
            continue;
        }
        let plain = match c {
            '\''
            | '`'
            | '\u{b4}'
            | '\u{ab}'
            | '\u{bb}'
            | '\u{2018}'..='\u{201f}'
            | '\u{2032}'..='\u{2037}'
            | '\u{2039}'
            | '\u{203a}'
            | '\u{300c}'..='\u{300f}'
            | '\u{301d}'..='\u{301f}' => '"',
            '\u{3002}' | '\u{ff61}' => '.',
            '\u{3001}' | '\u{ff64}' => ',',
            '\u{2010}'..='\u{2015}' | '\u{2212}' | '\u{fe58}' | '\u{fe63}' => '-',
            c if c.is_whitespace() => ' ',
            c => c,
        };
        out.push(plain);
    }
    out.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// [`fold`], then the confusables skeleton of Unicode UTS #39 (a Cyrillic
/// `а` is a Latin `a`; the default ignorables, a variation selector among
/// them, go), lowercased again, the combining marks out, its closing
/// punctuation and its surrounding quotes off: what a refusal and a
/// duplicate are compared on (third pass, B2). A refusal holds in another
/// script; nothing written is ever this form.
#[must_use]
pub fn normal(text: &str) -> String {
    use unicode_normalization::UnicodeNormalization as _;
    use unicode_properties::{GeneralCategory, UnicodeGeneralCategory as _};
    let folded = fold(text);
    let skeleton: String = unicode_security::confusable_detection::skeleton(&folded).collect();
    let bare: String = skeleton
        .to_lowercase()
        .nfd()
        .filter(|c| {
            !matches!(
                c.general_category(),
                GeneralCategory::NonspacingMark | GeneralCategory::EnclosingMark
            )
        })
        .collect();
    fold(&bare)
        .trim_matches(|c: char| matches!(c, '"' | '.' | '!' | '?' | ';' | ':' | ',' | ' '))
        .to_string()
}

/// The characters that end a sentence.
fn ends_a_sentence(c: char) -> bool {
    matches!(
        c,
        '.' | '!' | '?' | '\u{2026}' | '\u{3002}' | '\u{ff01}' | '\u{ff1f}' | '\u{ff0e}'
    )
}

/// The full stops of scripts written without a space after them.
fn ends_without_space(c: char) -> bool {
    matches!(c, '\u{3002}' | '\u{ff01}' | '\u{ff1f}')
}

/// What may close a sentence after its stop: a quotation mark, a bracket.
fn closes_a_sentence(c: char) -> bool {
    matches!(
        c,
        '"' | '\''
            | ')'
            | ']'
            | '\u{bb}'
            | '\u{2019}'
            | '\u{201d}'
            | '\u{203a}'
            | '\u{300d}'
            | '\u{300f}'
            | '\u{ff09}'
    )
}

/// The breaks of a line, of every kind: a sentence that holds one is never
/// written, and never flattened either (third pass, B3).
#[must_use]
pub fn breaks_a_line(c: char) -> bool {
    matches!(
        c,
        '\n' | '\r' | '\u{0b}' | '\u{0c}' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

/// The person's words, split into the sentences the model may name and the
/// app may copy (third pass, M1): a sentence ends at a stop (`.`, `!`, `?`,
/// `…`, and the ideographic and full width ones), and the quotation marks or
/// brackets that close it, followed by the end, or by a space and anything
/// but a lower case letter; the ideographic stops need no space. Each sentence is the person's text between two
/// ends, its outer spaces off, nothing else changed: a line break inside it
/// stays (and makes it one Sub Rosa never writes).
#[must_use]
pub fn sentences(words: &str) -> Vec<String> {
    let chars: Vec<(usize, char)> = words.char_indices().collect();
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut index = 0usize;
    while index < chars.len() {
        let (_, c) = chars[index];
        if !ends_a_sentence(c) {
            index += 1;
            continue;
        }
        let mut end = index + 1;
        while end < chars.len() && ends_a_sentence(chars[end].1) {
            end += 1;
        }
        while end < chars.len() && closes_a_sentence(chars[end].1) {
            end += 1;
        }
        let at_end = end >= chars.len();
        // A space, then anything but a lower case letter: `generate_handler!
        // lists` and `files. the agent` stay one sentence, so no piece of
        // one is ever named alone.
        let spaced = !at_end
            && chars[end].1.is_whitespace()
            && !chars[end..]
                .iter()
                .map(|(_, c)| *c)
                .find(|c| !c.is_whitespace())
                .is_some_and(char::is_lowercase);
        if at_end || spaced || ends_without_space(chars[end - 1].1) || ends_without_space(c) {
            let stop = if at_end { words.len() } else { chars[end].0 };
            let sentence = words[start..stop].trim();
            if !sentence.is_empty() {
                out.push(sentence.to_string());
            }
            start = stop;
        }
        index = end;
    }
    let rest = words[start..].trim();
    if !rest.is_empty() {
        out.push(rest.to_string());
    }
    out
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
    /// The run's chat was deleted since. The rule stays what the person
    /// made it: in force when accepted (second pass, B7).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub run_gone: bool,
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
            run_gone: false,
        }
    }
}

/// What a proposal is attributed to on its card (second pass, M1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Basis {
    /// The person's words: an instruction is one of their sentences.
    Comment,
    /// Two parts or more the person reverted, without words: a permission
    /// rule that asks or refuses, or a reminder, never an instruction
    /// (third pass, M1).
    Reverts,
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
    pub basis: Basis,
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
    /// The sentence was in the file's section already, so nothing was
    /// written: the card says so, as the file does (third pass, B4).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub already_there: bool,
    /// Which engines read the line in this folder (third pass, B1): when
    /// it was accepted, and, for the window, as the folder stands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub readers: Option<agents_md::Readers>,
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
                Learned::Instruction { .. } | Learned::Reminder => None,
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
/// file's part is never kept (its print is): a secret by C3.5's rule, its
/// name or another name of a secret (`secret_index::secret_named_by`, a hard
/// link included). Nothing of the part is judged by what it says: it is
/// shown to the model labelled, and it can teach no rule that permits (the
/// instructions' kinds, second pass). Returns the signal's id.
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
    let home = rules_home().map(PathBuf::from).unwrap_or_default();
    let secret = crate::code::rules::secret_index::secret_named_by(
        root,
        Path::new(noted.path.trim()),
        &home,
    );
    let excerpt = (!secret && !part.trim().is_empty()).then(|| cut(part, MAX_TEXT));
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
    /// An instruction that is not, to the byte, one whole sentence of the
    /// person's words it cites ([`sentences`]).
    NotTheirWords,
    /// An instruction from reverts alone, or a reminder where the person
    /// wrote words: reverts never make an instruction (third pass, M1).
    KindRefused,
    /// A permission rule that would permit: anything but `ask` or `deny`.
    Widens,
    /// It names a tool a learned rule may not (`secret_file`, `*`).
    ToolRefused,
    /// Its text or pattern is not one Sub Rosa writes.
    Malformed,
    /// A sentence with a line break of any kind in it: never written, never
    /// flattened (third pass, B3).
    LineBreak,
    /// A question: it asks, it does not say what to do.
    Question,
    /// It holds what looks like a secret.
    HoldsSecret,
    /// The person refused (or withdrew) this very rule before.
    RefusedBefore,
    /// It is already pending or accepted.
    Duplicate,
}

/// Whether `rule` would permit or widen anything. An instruction never
/// does by the app's doing: it is the person's own sentence. A permission
/// rule does unless it asks or refuses.
#[must_use]
pub fn widens(rule: &Learned) -> bool {
    match rule {
        Learned::Permission { action, .. } => !matches!(
            Action::parse(action.trim()),
            Some(Action::Ask | Action::Deny)
        ),
        Learned::Instruction { .. } | Learned::Reminder => false,
    }
}

/// The longest sentence Sub Rosa copies.
pub const MAX_SENTENCE_CHARS: usize = MAX_RULE_CHARS;

/// Whether `sentence` is one Sub Rosa copies into `AGENTS.md` as it is:
/// one sentence of at most [`MAX_SENTENCE_CHARS`], with a letter or a
/// digit, no line break of any kind (refused, never flattened), no control
/// or format character, not a question, and nothing that would open a block
/// of the file (a code fence, an HTML comment).
pub fn sentence_well_formed(sentence: &str) -> Result<(), Refusal> {
    use unicode_properties::{GeneralCategory, UnicodeGeneralCategory as _};
    if sentence.chars().any(breaks_a_line) {
        return Err(Refusal::LineBreak);
    }
    let trimmed = sentence.trim();
    let last = trimmed
        .trim_end_matches(closes_a_sentence)
        .chars()
        .next_back();
    if matches!(last, Some('?' | '\u{ff1f}' | '\u{2e2e}')) {
        return Err(Refusal::Question);
    }
    let opens_a_block = ["```", "~~~", "<!--", "-->"]
        .iter()
        .any(|block| trimmed.contains(block));
    let fits = !trimmed.is_empty()
        && trimmed == sentence
        && trimmed.chars().count() <= MAX_SENTENCE_CHARS
        && trimmed.chars().any(char::is_alphanumeric)
        && !trimmed
            .chars()
            .any(|c| c.is_control() || c.general_category() == GeneralCategory::Format)
        && sentences(trimmed).len() == 1
        && !opens_a_block;
    if fits {
        Ok(())
    } else {
        Err(Refusal::Malformed)
    }
}

/// Whether `rule` is one Sub Rosa writes: a sentence it copies as it is
/// ([`sentence_well_formed`]), a permission rule the rules' own check
/// accepts, on a learned tool, or a reminder.
pub fn well_formed(rule: &Learned) -> Result<(), Refusal> {
    match rule {
        Learned::Instruction { sentence } => sentence_well_formed(sentence),
        Learned::Reminder => Ok(()),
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
        Learned::Instruction { sentence } => sentence.clone(),
        Learned::Permission { pattern, .. } => pattern.clone(),
        Learned::Reminder => return false,
    };
    let home = rules_home();
    crate::code::auto::mask::mask(&text, home.as_deref()) != text
}

fn rules_home() -> Option<String> {
    std::env::var_os("HOME").map(|home| home.to_string_lossy().into_owned())
}

/// Where an admitted candidate comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grounds {
    pub from: Vec<Provenance>,
    pub basis: Basis,
}

/// The prints of the parts `from` cites in `project` (a reminder's key).
fn prints_of(project: &Project, from: &[String]) -> Vec<String> {
    project
        .signals
        .iter()
        .filter(|signal| from.contains(&signal.id))
        .map(|signal| signal.part_print.clone())
        .collect()
}

/// The checks a candidate goes through, in order; the first that fails is
/// its refusal. `project` is the project as it stands.
pub fn judge(project: &Project, candidate: &Candidate) -> Result<Grounds, Refusal> {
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
    // From the person: their words, or the same refusal twice. What the
    // agent or the repository wrote is never enough.
    let words: Vec<&str> = cited
        .iter()
        .filter(|signal| signal.worded())
        .filter_map(|signal| signal.words.as_deref())
        .collect();
    let basis = if words.is_empty() {
        let refusals = cited
            .iter()
            .filter(|signal| signal.gesture == Gesture::Revert)
            .count();
        if refusals < 2 {
            return Err(Refusal::NotGrounded);
        }
        Basis::Reverts
    } else {
        Basis::Comment
    };
    // Reverts alone never make an instruction, and a reminder is for
    // reverts alone (third pass, M1).
    match (&candidate.rule, basis) {
        (Learned::Instruction { .. }, Basis::Reverts) | (Learned::Reminder, Basis::Comment) => {
            return Err(Refusal::KindRefused);
        }
        _ => {}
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
    // An instruction is one whole sentence of the words it cites, to the
    // byte: never a piece, never the model's.
    if let Learned::Instruction { sentence } = &candidate.rule {
        let theirs = words
            .iter()
            .any(|said| sentences(said).iter().any(|one| one == sentence));
        if !theirs {
            return Err(Refusal::NotTheirWords);
        }
    }
    well_formed(&candidate.rule)?;
    if holds_secret(&candidate.rule) {
        return Err(Refusal::HoldsSecret);
    }
    // Never twice: a refusal holds, a pending or kept rule is not repeated.
    let key = candidate
        .rule
        .key_with(&prints_of(project, &candidate.from));
    for proposal in &project.proposals {
        let prints: Vec<String> = proposal
            .from
            .iter()
            .map(|origin| origin.part_print.clone())
            .collect();
        let keys = [
            proposal.rule.key_with(&prints),
            proposal.proposed.key_with(&prints),
        ];
        if !keys.contains(&key) {
            continue;
        }
        return Err(match proposal.state {
            State::Refused | State::Withdrawn => Refusal::RefusedBefore,
            State::Pending | State::Accepted => Refusal::Duplicate,
        });
    }
    Ok(Grounds {
        from: cited.into_iter().map(Provenance::of).collect(),
        basis,
    })
}

/// What a distillation proposed, and what it set aside.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Admitted {
    pub proposed: Vec<Proposal>,
    pub refused: Vec<(String, Refusal)>,
}

/// The rule as a store keeps it: a sentence exactly as the person wrote it
/// (third pass, B2: never a form of the model's), a permission rule
/// trimmed, its action lowercased.
fn tidy(rule: &Learned) -> Learned {
    match rule {
        Learned::Instruction { .. } | Learned::Reminder => rule.clone(),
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
            Ok(Grounds { from, basis }) => {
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
                    basis,
                    state: State::Pending,
                    edited: false,
                    proposed_at: now(),
                    answered_at: None,
                    model: model.to_string(),
                    prompt_version: prompt_version.to_string(),
                    written: None,
                    already_there: false,
                    readers: None,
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
    /// Accepted as the person rewrote it: for an instruction, the sentence
    /// they typed (one sentence, theirs); for a reminder, the instruction
    /// or the permission rule they write themselves.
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
    /// The edited rule would permit, or is not one Sub Rosa writes (a
    /// reminder accepted as it is, too: the person writes the rule).
    Refused(Refusal),
    /// `AGENTS.md` could not be written.
    NotWritten(String),
    /// `AGENTS.md` has more than one name (a hard link): never written
    /// (second pass, B4).
    SharedName,
    /// The file with this sentence would be one the runtime's injection
    /// scanner blocks whole, so the agent would read none of it (third
    /// pass, M2): never written. `already` when the file is blocked
    /// before the sentence.
    WouldSilence {
        findings: Vec<String>,
        already: bool,
    },
    /// `AGENTS.md` ends inside a code block or an HTML comment, where the
    /// rule would land (third pass, B4): never written.
    Unclosed,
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
                if rule == Learned::Reminder {
                    return Err(AnswerError::Refused(Refusal::KindRefused));
                }
                well_formed(&rule).map_err(AnswerError::Refused)?;
                if holds_secret(&rule) {
                    return Err(AnswerError::Refused(Refusal::HoldsSecret));
                }
                next.edited = rule != current.proposed;
                next.rule = rule;
            }
            if next.rule == Learned::Reminder {
                // Nothing to accept: the person writes the rule.
                return Err(AnswerError::Refused(Refusal::KindRefused));
            }
            if let Some(line) = line(&next.rule) {
                let appended = agents_md::append(root, &line).map_err(|refusal| match refusal {
                    agents_md::Refused::SharedName => AnswerError::SharedName,
                    agents_md::Refused::Unclosed => AnswerError::Unclosed,
                    agents_md::Refused::WouldSilence { findings, already } => {
                        AnswerError::WouldSilence { findings, already }
                    }
                    agents_md::Refused::Other(message) => AnswerError::NotWritten(message),
                })?;
                next.written = Some(agents_md::FILE.to_string());
                next.already_there = appended.already;
                next.readers = Some(appended.readers);
            }
            next.state = State::Accepted;
        }
    }
    project.proposals[index] = next.clone();
    save(store, &whole).map_err(AnswerError::Store)?;
    Ok(next)
}

/// The line an instruction is written as in `AGENTS.md`: the person's
/// sentence, as they wrote it, and nothing of the app's (third pass, M1);
/// `agents_md` puts it in a list under its fixed heading. `None` for a
/// permission rule, which is enforced, not written, and for a reminder.
#[must_use]
pub fn line(rule: &Learned) -> Option<String> {
    match rule {
        Learned::Instruction { sentence } => Some(sentence.trim().to_string()),
        Learned::Permission { .. } | Learned::Reminder => None,
    }
}

/// Marks, in the store at `store`, every proposal that comes from one of
/// `runs` as coming from a run whose chat was deleted. The rules stay as
/// the person answered them (second pass, B7).
pub fn mark_runs_gone(store: &Path, runs: &[String]) -> Result<usize, String> {
    if runs.is_empty() {
        return Ok(0);
    }
    change(store, |whole| {
        let mut marked = 0;
        for project in whole.projects.values_mut() {
            for proposal in &mut project.proposals {
                for origin in &mut proposal.from {
                    if !origin.run_gone && runs.contains(&origin.run_id) {
                        origin.run_gone = true;
                        marked += 1;
                    }
                }
            }
        }
        Ok(marked)
    })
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
/// the window: each instruction with the engines that read its line in this
/// folder as it stands (third pass, B1), as the file would be with it when
/// it is pending.
pub fn listed(store: &Path, root: &Path) -> Result<Vec<Proposal>, String> {
    let key = project_key(root)?;
    let store = load(store)?;
    let mut out: Vec<Proposal> = store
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
        .unwrap_or_default();
    for proposal in &mut out {
        if let Some(line) = line(&proposal.rule) {
            if let Some(readers) = agents_md::readers_of(root, &line) {
                proposal.readers = Some(readers);
            }
        }
    }
    Ok(out)
}
