//! The code rules (lot C3.1, ADR-0126): what a tool call of a code run may
//! do without asking.
//!
//! A rule says `allow`, `ask` or `deny` for a tool and a pattern: for
//! `terminal`, a pattern over one command of the line (`git checkout *`);
//! for `external_directory`, a pattern over a path out of the project
//! (`~/.cargo/registry/*`); for the file tools, `execute_code` and
//! `process`, over the path or the text the call carries. The same three
//! answers as a connector's tool rules (`connectors::policy::Rule`), which
//! this module takes as they are.
//!
//! - **Sources, in order:** the app's defaults ([`defaults`]), then the
//!   person's settings (`code-rules.json` in the app's data folder, outside
//!   the runtime's jail, beside the checks' confirmations), then the
//!   project's own file (`.subrosa/rules.json`). The project's file counts
//!   only once the person trusts the project as it is now (lot C3.2,
//!   `code::trust::granted`), and then from the very bytes the trust's
//!   fingerprint hashed: until then it is never read, and every decision
//!   says it was not.
//! - **The last rule that matches wins**, and with no rule the answer is
//!   `ask`. Within one command line, every command is judged and the most
//!   restrictive answer is the line's ([`decide`]).
//! - **A command no rule can judge is asked about** whatever the rules say
//!   ([`shell::Floor`]): it does not parse, its program's name is computed,
//!   it runs text as commands (`eval`, `sh -c "$x"`, a shell reading its
//!   input, `source`), it defines a function or an alias, it asks for
//!   privileges, it sets a variable that changes which program runs, it
//!   names a path that cannot be resolved, or it writes to the project
//!   folder itself or its `.git`.
//! - **A path out of the project** (after `..`, `~` and known links) is an
//!   `external_directory` question, named on the card.
//! - **Rules carry their tests:** a rule may list commands it must match
//!   (`match`) and must not (`not_match`); a rule whose example lies is set
//!   aside when the file is read, and refused when it is kept.
//!
//! The runtime's `subrosa_code` plugin asks [`decide`] before every call
//! of `terminal`, `execute_code`, `process` (when it writes to a process)
//! and the file tools, through the code service (`/rules/decide`): `allow`
//! lets the call through, `ask` goes to the runtime's own approval, `deny`
//! refuses it with the rule named. "Always" on a card keeps the rule the
//! card shows, edited or not, in the person's settings ([`keep`]).

pub mod arity;
pub mod commands;
pub mod decide;
pub mod defaults;
pub mod effective;
pub mod glob;
pub mod grammar;
pub mod paths;
pub mod schema;
pub mod schema_roles;
pub mod schema_table;
pub mod schema_table_run;
pub mod secret_formats;
pub mod secret_index;
pub mod secret_names;
pub mod secret_public;
pub mod secret_sessions;
pub mod secret_sqlite;
pub mod secret_values;
pub mod secrets;
pub mod session;
pub mod shell;
pub mod shell_readers;

#[cfg(test)]
mod agent_config_tests;
#[cfg(test)]
#[cfg(unix)]
mod corpus_tests;
#[cfg(test)]
mod glob_tests;
#[cfg(test)]
#[cfg(unix)]
mod oracle_jail;
#[cfg(test)]
#[cfg(unix)]
mod oracle_lines;
#[cfg(test)]
#[cfg(unix)]
mod oracle_tests;
#[cfg(test)]
mod pass4_tests;
#[cfg(test)]
mod pass5_tests;
#[cfg(test)]
mod pass6_tests;
#[cfg(test)]
mod pass7_tests;
#[cfg(test)]
mod pass8_tests;
#[cfg(test)]
mod plugin_tests;
#[cfg(test)]
mod property_tests;
#[cfg(test)]
#[cfg(target_os = "macos")]
mod secret_turn_tests;
#[cfg(test)]
#[cfg(unix)]
mod secrets_audit_tests;
#[cfg(test)]
#[cfg(unix)]
mod secrets_moves_tests;
#[cfg(test)]
#[cfg(unix)]
mod secrets_tests;
#[cfg(test)]
mod semantics_tests;
#[cfg(test)]
mod subject_tests;
#[cfg(test)]
pub(crate) mod tests;
#[cfg(test)]
mod trust_audit6_tests;
#[cfg(test)]
mod trust_audit7_tests;
#[cfg(test)]
mod trust_audit8_tests;

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

pub use crate::connectors::policy::Rule as Action;
pub use decide::{decide, Call, Context, Decision};

/// The person's rules, in the app's data folder.
pub const FILE_NAME: &str = "code-rules.json";
/// The project's rules, read only once the project is trusted (C3.2,
/// `code::trust`).
pub const PROJECT_FILE: &str = ".subrosa/rules.json";
/// The most rules a file holds.
pub const MAX_RULES: usize = 512;
/// The longest pattern.
pub const MAX_PATTERN_CHARS: usize = 512;

/// The tools a rule can name. `*` names them all.
pub const TOOLS: &[&str] = &[
    "terminal",
    "external_directory",
    "execute_code",
    "process",
    "write_file",
    "patch",
    "read_file",
    "search_files",
    // A secret file's content read (lot C3.5): only a rule that names
    // this tool answers it, never `*`, and never a project's allow.
    secrets::TOOL,
    "*",
];

/// Where a rule comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Default,
    Person,
    Project,
    /// A rule the person accepted from their reviews (lot C8.5,
    /// `code::learned`): an overlay that only ever makes a decision
    /// stricter ([`RuleSet::last_match`]).
    Learned,
}

/// A rule as a file writes it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Written {
    pub tool: String,
    pub pattern: String,
    pub action: String,
    /// Only when the runtime runs under the write jail.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sandboxed: bool,
    #[serde(default, rename = "match", skip_serializing_if = "Vec::is_empty")]
    pub matches: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_match: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub justification: Option<String>,
}

/// A rule, checked and ready.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub tool: String,
    pub pattern: String,
    pub action: Action,
    pub sandboxed: bool,
    pub source: Source,
}

impl Rule {
    /// Whether this rule speaks about `tool` and `subject` in a runtime
    /// that is (or is not) `sandboxed`.
    #[must_use]
    pub fn applies(&self, tool: &str, subject: &str, sandboxed: bool) -> bool {
        (self.tool == tool || self.tool == "*")
            && (!self.sandboxed || sandboxed)
            && glob::matches(&self.pattern, subject)
    }

    /// The rule as the card and the agent read it.
    #[must_use]
    pub fn shown(&self) -> String {
        format!(
            "{} {} \"{}\"",
            self.action.as_str(),
            self.tool,
            self.pattern
        )
    }
}

/// A rule set aside because it is malformed or one of its examples lies.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SetAside {
    pub source: Source,
    pub index: usize,
    pub message: String,
    /// The whole file could not be read, not one of its rules (the code
    /// wiki then reads nothing, lot C8.3, fourth pass, B11).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole_file: bool,
    /// The line of the file where reading it failed, when it is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
}

/// Checks one written rule: its fields, then its examples. The message
/// names the rule and the example that lies.
pub fn check(written: &Written, source: Source) -> Result<Rule, String> {
    let shown = format!(
        "{} {} \"{}\"",
        written.action, written.tool, written.pattern
    );
    if !TOOLS.contains(&written.tool.as_str()) {
        return Err(format!("the rule {shown} names no tool Sub Rosa knows"));
    }
    if written.pattern.is_empty() || written.pattern.chars().count() > MAX_PATTERN_CHARS {
        return Err(format!("the rule {shown} has an empty or too long pattern"));
    }
    let Some(action) = Action::parse(&written.action) else {
        return Err(format!("the rule {shown} is neither allow, ask nor deny"));
    };
    for example in &written.matches {
        if !glob::matches(&written.pattern, example) {
            return Err(format!(
                "the rule {shown} should match \"{example}\" but does not"
            ));
        }
    }
    for example in &written.not_match {
        if glob::matches(&written.pattern, example) {
            return Err(format!(
                "the rule {shown} should not match \"{example}\" but does"
            ));
        }
    }
    Ok(Rule {
        tool: written.tool.clone(),
        pattern: written.pattern.clone(),
        action,
        sandboxed: written.sandboxed,
        source,
    })
}

/// The app's rules, through the same check as anyone's.
#[must_use]
pub fn load_defaults() -> (Vec<Rule>, Vec<SetAside>) {
    let written: Vec<Written> = defaults::DEFAULTS
        .iter()
        .map(|default| Written {
            tool: default.tool.to_string(),
            pattern: default.pattern.to_string(),
            action: default.action.as_str().to_string(),
            sandboxed: default.sandboxed,
            matches: default.matches.iter().map(|s| (*s).to_string()).collect(),
            not_match: default
                .not_matches
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            justification: None,
        })
        .collect();
    load(&written, Source::Default)
}

/// The app's rules, checked once per process.
static DEFAULT_RULES: std::sync::LazyLock<(Vec<Rule>, Vec<SetAside>)> =
    std::sync::LazyLock::new(load_defaults);

fn load(written: &[Written], source: Source) -> (Vec<Rule>, Vec<SetAside>) {
    let mut rules = Vec::new();
    let mut set_aside = Vec::new();
    for (index, rule) in written.iter().take(MAX_RULES).enumerate() {
        match check(rule, source) {
            Ok(rule) => rules.push(rule),
            Err(message) => set_aside.push(SetAside {
                source,
                index,
                message,
                whole_file: false,
                line: None,
            }),
        }
    }
    (rules, set_aside)
}

/// A rules file, read by one strict shape (lot C8.3, fifth pass, B17): an
/// object whose only field is `rules`, a list of rules each of the fields
/// [`Written`] names and no other. "No rules" is `{"rules": []}`, the shape
/// the app writes; `{}`, a list at the root, a field misspelt or one more
/// is a file that cannot be read, never a file of no rules.
#[derive(Default, Serialize)]
struct File {
    rules: Vec<Written>,
}

/// [`File`]'s fields, every one required, no other accepted.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileFields {
    rules: Vec<StrictWritten>,
}

/// [`Written`] as a file must write it: its fields and no other.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StrictWritten {
    tool: String,
    pattern: String,
    action: String,
    #[serde(default)]
    sandboxed: bool,
    #[serde(default, rename = "match")]
    matches: Vec<String>,
    #[serde(default)]
    not_match: Vec<String>,
    #[serde(default)]
    justification: Option<String>,
}

impl<'de> Deserialize<'de> for File {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Root;
        impl<'de> serde::de::Visitor<'de> for Root {
            type Value = File;
            fn expecting(&self, out: &mut std::fmt::Formatter) -> std::fmt::Result {
                out.write_str("an object whose only field is \"rules\"")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, map: A) -> Result<File, A::Error> {
                let fields =
                    FileFields::deserialize(serde::de::value::MapAccessDeserializer::new(map))?;
                Ok(File {
                    rules: fields
                        .rules
                        .into_iter()
                        .map(|rule| Written {
                            tool: rule.tool,
                            pattern: rule.pattern,
                            action: rule.action,
                            sandboxed: rule.sandboxed,
                            matches: rule.matches,
                            not_match: rule.not_match,
                            justification: rule.justification,
                        })
                        .collect(),
                })
            }
        }
        // A map only: a list at the root is not read as the structure.
        deserializer.deserialize_map(Root)
    }
}

/// The written rules of a file; an absent file holds none, an unreadable
/// one is said.
fn read_file(path: &Path) -> Result<Vec<Written>, String> {
    read_file_at(path).map_err(|(message, _)| message)
}

/// [`read_file`], with the line where reading failed when it is known.
fn read_file_at(path: &Path) -> Result<Vec<Written>, (String, Option<usize>)> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<File>(&text)
            .map(|file| file.rules)
            .map_err(|error| {
                (
                    format!("{} could not be read: {error}", path.display()),
                    Some(error.line()).filter(|line| *line > 0),
                )
            }),
        // Absent holds no rules; a link to nothing is something there that
        // cannot be read (fifth pass, B17).
        Err(error)
            if error.kind() == std::io::ErrorKind::NotFound
                && std::fs::symlink_metadata(path).is_err() =>
        {
            Ok(Vec::new())
        }
        Err(error) => Err((
            format!("{} could not be read: {error}", path.display()),
            None,
        )),
    }
}

/// Every rule that applies, in order, with what was set aside.
#[derive(Clone, Debug, Default)]
pub struct RuleSet {
    pub rules: Vec<Rule>,
    pub set_aside: Vec<SetAside>,
    /// The project's file, present but not read: the person does not
    /// trust the project as it is now (C3.2).
    pub project_file_ignored: bool,
    /// The project's file was read: the person trusts the project.
    pub project_file_read: bool,
    /// The rules the person accepted from their reviews of this project
    /// (lot C8.5): never in `rules`, so the last match there is never one
    /// of them; each can only raise what `rules` answer.
    pub learned: Vec<Rule>,
}

impl RuleSet {
    /// The defaults, the person's file at `person`, and the project at
    /// `root`, whose file counts only when this process's answers trust it
    /// (`code::trust::granted`).
    #[must_use]
    pub fn assemble(person: Option<&Path>, root: Option<&Path>) -> Self {
        Self::assemble_trusting(person, root, crate::code::trust::store_path().as_deref())
    }

    /// [`RuleSet::assemble`] against the trust answers in `trust`.
    #[must_use]
    pub fn assemble_trusting(
        person: Option<&Path>,
        root: Option<&Path>,
        trust: Option<&Path>,
    ) -> Self {
        let granted = root.and_then(|root| crate::code::trust::granted_with(root, trust));
        Self::assemble_granted(person, root, granted.as_ref())
    }

    /// [`RuleSet::assemble`] with the folder's trust already asked:
    /// `granted` is `code::trust::granted` for `root`.
    #[must_use]
    pub fn assemble_granted(
        person: Option<&Path>,
        root: Option<&Path>,
        granted: Option<&crate::code::trust::Inventory>,
    ) -> Self {
        let (mut rules, mut set_aside) = DEFAULT_RULES.clone();
        if let Some(path) = person {
            match read_file_at(path) {
                Ok(written) => {
                    let (person, refused) = load(&written, Source::Person);
                    rules.extend(person);
                    set_aside.extend(refused);
                }
                Err((message, line)) => set_aside.push(SetAside {
                    source: Source::Person,
                    index: 0,
                    message,
                    whole_file: true,
                    line,
                }),
            }
        }
        // Whatever stands at the project's file's name (a link included) is
        // noticed; it is read only through the trust, never here.
        let present = root.filter(|root| {
            std::fs::symlink_metadata(root.join(PROJECT_FILE)).is_ok()
                || std::fs::symlink_metadata(root.join(".subrosa")).is_ok_and(|meta| !meta.is_dir())
        });
        let granted = present.and(granted);
        let mut project_file_read = false;
        if let Some(inventory) = granted {
            match inventory.rules_bytes() {
                Some(bytes) => match serde_json::from_slice::<File>(bytes) {
                    Ok(file) => {
                        let (project, refused) = load(&file.rules, Source::Project);
                        rules.extend(project);
                        set_aside.extend(refused);
                        project_file_read = true;
                    }
                    Err(error) => set_aside.push(SetAside {
                        source: Source::Project,
                        index: 0,
                        message: format!("{PROJECT_FILE} could not be read: {error}"),
                        whole_file: true,
                        line: Some(error.line()).filter(|line| *line > 0),
                    }),
                },
                None => set_aside.push(SetAside {
                    source: Source::Project,
                    index: 0,
                    message: format!(
                        "{PROJECT_FILE} is not a regular file Sub Rosa read in full, so it is not used"
                    ),
                    whole_file: true,
                    line: None,
                }),
            }
        }
        Self {
            rules,
            set_aside,
            project_file_ignored: present.is_some() && granted.is_none(),
            project_file_read,
            learned: Vec::new(),
        }
    }

    /// The last rule about `tool` that matches `subject`, unless a learned
    /// rule (lot C8.5) is stricter: then that one. No rule already asks, so
    /// a learned `ask` changes nothing there; a learned rule never answers
    /// more loosely than `rules` would.
    #[must_use]
    pub fn last_match(&self, tool: &str, subject: &str, sandboxed: bool) -> Option<&Rule> {
        let base = self
            .rules
            .iter()
            .rev()
            .find(|rule| rule.applies(tool, subject, sandboxed));
        let learned = self
            .learned
            .iter()
            .rev()
            .find(|rule| rule.applies(tool, subject, sandboxed));
        stricter(base, learned)
    }
}

/// How strict an answer is.
fn strictness(action: Action) -> u8 {
    match action {
        Action::Allow => 0,
        Action::Ask => 1,
        Action::Deny => 2,
    }
}

/// `learned` when it answers more strictly than `base`, else `base` (none
/// asks): only ever stricter.
fn stricter<'a>(base: Option<&'a Rule>, learned: Option<&'a Rule>) -> Option<&'a Rule> {
    let floor = base.map_or(Action::Ask, |rule| rule.action);
    match learned {
        Some(rule) if strictness(rule.action) > strictness(floor) => Some(rule),
        _ => base,
    }
}

// ---------------------------------------------------------------------------
// The person's file
// ---------------------------------------------------------------------------

static PERSON_FILE: Mutex<Option<PathBuf>> = Mutex::new(None);

/// The runtime's home of this process (its store of conversations).
static RUNTIME_HOME: Mutex<Option<PathBuf>> = Mutex::new(None);

#[cfg(test)]
thread_local! {
    static TEST_RUNTIME_HOME: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

/// The runtime's home as this test's thread alone sees it, until dropped.
/// Its limit: a read made from another thread (a `spawn_blocking`, a
/// worker of a multi-threaded runtime) does not see it and reads the
/// process's home; a test that uses it reads on its own thread. Unix only,
/// as its one user (`secrets_moves_tests`).
#[cfg(all(test, unix))]
pub(crate) struct TestRuntimeHome;

#[cfg(all(test, unix))]
impl TestRuntimeHome {
    pub(crate) fn new(home: &Path) -> Self {
        TEST_RUNTIME_HOME.with(|own| *own.borrow_mut() = Some(home.to_path_buf()));
        Self
    }
}

#[cfg(all(test, unix))]
impl Drop for TestRuntimeHome {
    fn drop(&mut self) {
        TEST_RUNTIME_HOME.with(|own| *own.borrow_mut() = None);
    }
}

/// The runtime's home, when a runtime was spawned.
#[must_use]
pub fn runtime_home() -> Option<PathBuf> {
    // A test that needs a home of its own says so for its thread alone: the
    // process's home is set by every test that builds a runtime's command
    // (`service::apply_env`), at any moment.
    #[cfg(test)]
    if let Some(own) = TEST_RUNTIME_HOME.with(|own| own.borrow().clone()) {
        return Some(own);
    }
    RUNTIME_HOME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

fn person_file() -> std::sync::MutexGuard<'static, Option<PathBuf>> {
    PERSON_FILE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The file this process's code service reads, set at each runtime spawn
/// (as `checks::trust::use_home`): the app's data folder for the app, the
/// CLI's own folder for the code CLI.
pub fn use_home(hermes_home: &Path) {
    *RUNTIME_HOME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(hermes_home.to_path_buf());
    if let Some(dir) = hermes_home.parent() {
        use_person_dir(dir);
        secret_sessions::use_dir(dir);
        // The rules accepted from the person's reviews, beside theirs.
        crate::code::learned::use_dir(dir);
    }
}

/// Makes `dir`'s file the person's for this process, the one [`use_home`]
/// names for a runtime whose home is in `dir`: a process that reads the
/// person's rules before (or without) spawning a runtime, such as the code
/// wiki (lot C8.3), asks [`person_path`] the same file.
pub fn use_person_dir(dir: &Path) {
    *person_file() = Some(dir.join(FILE_NAME));
}

/// The person's file for this process, if a runtime was spawned.
#[must_use]
pub fn person_path() -> Option<PathBuf> {
    person_file().clone()
}

/// A rule "always" keeps: the tool, the pattern the card showed (edited or
/// not), and the request it answered, which the rule must match.
#[derive(Clone, Debug, Deserialize)]
pub struct Kept {
    pub tool: String,
    pub pattern: String,
    pub subject: String,
}

/// Adds `kept` to the file at `path` as `allow` rules, each with the
/// request it answered as its `match` example: a pattern that no longer
/// matches it is refused, and nothing is written. Owner only, replaced
/// atomically.
pub fn keep(
    path: &Path,
    kept: &[Kept],
    _by: &crate::code::auto::authority::PersonGesture,
) -> Result<Vec<Rule>, String> {
    let mut written = read_file(path)?;
    let mut added = Vec::new();
    for rule in kept {
        let rule = Written {
            tool: rule.tool.clone(),
            pattern: rule.pattern.trim().to_string(),
            action: "allow".to_string(),
            sandboxed: false,
            matches: vec![rule.subject.clone()],
            not_match: Vec::new(),
            justification: None,
        };
        if !["terminal", "external_directory", "execute_code", "process"]
            .contains(&rule.tool.as_str())
        {
            return Err(format!(
                "the rule {} \"{}\" is not one an approval keeps",
                rule.tool, rule.pattern
            ));
        }
        added.push(check(&rule, Source::Person)?);
        if !written.contains(&rule) {
            written.push(rule);
        }
    }
    if written.len() > MAX_RULES {
        return Err(format!("your settings already hold {MAX_RULES} rules"));
    }
    let body = serde_json::to_string_pretty(&File { rules: written })
        .map_err(|error| error.to_string())?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }
    let temp = path.with_extension(format!("json.{}.tmp", uuid::Uuid::new_v4().simple()));
    std::fs::write(&temp, body).map_err(|error| error.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o600))
            .map_err(|error| error.to_string())?;
    }
    std::fs::rename(&temp, path).map_err(|error| error.to_string())?;
    Ok(added)
}

// ---------------------------------------------------------------------------
// The service's question
// ---------------------------------------------------------------------------

/// What the plugin asks before a call (`POST /rules/decide`).
#[derive(Clone, Debug, Deserialize)]
pub struct Ask {
    pub session_id: String,
    /// `patch`: `replace` (one file, its old and new text) or `patch` (a
    /// V4A body that may name several files), as the plugin read the call;
    /// absent from an older plugin (lot C2.5: Plan then refuses the patch).
    #[serde(default)]
    pub patch_mode: Option<String>,
    /// A tool no rule speaks about, asked only for the run's mode (lot C2.5):
    /// in Plan, every tool off the closed list is refused.
    #[serde(default)]
    pub mode_only: bool,
    #[serde(default)]
    pub lineage: Vec<String>,
    pub tool_name: String,
    /// `terminal`: the command line.
    #[serde(default)]
    pub command: Option<String>,
    /// `terminal`: the folder the call asks to run in.
    #[serde(default)]
    pub workdir: Option<String>,
    /// The folder the runtime's terminal is in now.
    #[serde(default)]
    pub cwd: Option<String>,
    /// The file tools: the paths the call names, absolute.
    #[serde(default)]
    pub paths: Vec<String>,
    /// The plugin could not tell every file the call writes (a patch the
    /// runtime's own parser does not read, or more files than it sends).
    #[serde(default)]
    pub paths_unread: bool,
    /// `execute_code`: the code; `process`: what it writes.
    #[serde(default)]
    pub text: Option<String>,
    /// The `PATH` the run's commands resolve their programs in, from the
    /// terminal's snapshot; absent when it could not be read.
    #[serde(default)]
    pub path: Option<String>,
    /// The variables the terminal's environment changed since its first
    /// snapshot (`export -p`).
    #[serde(default)]
    pub env_changed: Vec<String>,
    /// The terminal's environment could not be read or compared: as if
    /// it had changed.
    #[serde(default)]
    pub env_unknown: bool,
    /// The model of the session's last completion, as the runtime names
    /// it: the one that would read what the call returns (lot C3.5).
    #[serde(default)]
    pub model: Option<String>,
    /// The run's own temp folder (lot C8.1, pass 4), canonical: set by the
    /// app for a run in Auto from the `TMPDIR` it gave the runtime, never
    /// read from the plugin. A write there is a write in the project.
    #[serde(skip)]
    pub run_workdir: Option<PathBuf>,
    /// `search_files`: `files` when it lists names only.
    #[serde(default)]
    pub target: Option<String>,
    /// `process`: the command the process runs, from the runtime's
    /// registry; what is written to a shell is a command line.
    #[serde(default)]
    pub process_command: Option<String>,
    /// The file tools' edit (lot C8.1, the floor of Auto): `patch`'s old
    /// and new text, `write_file`'s content as `edit_new`, a V4A body as
    /// `edit_patch`. Read only by `code::auto::floor`, never by the rules.
    #[serde(default)]
    pub edit_old: Option<String>,
    #[serde(default)]
    pub edit_new: Option<String>,
    #[serde(default)]
    pub edit_patch: Option<String>,
    /// Each edit text's full length, in characters, as the plugin read it.
    #[serde(default)]
    pub edit_old_len: Option<usize>,
    #[serde(default)]
    pub edit_new_len: Option<usize>,
    #[serde(default)]
    pub edit_patch_len: Option<usize>,
    /// The plugin cut an edit text (past 256 KiB).
    #[serde(default)]
    pub edit_truncated: bool,
}

/// What `env_changed` holds when the terminal's environment is unknown.
pub const ENV_UNKNOWN: &str = "\0unknown";

/// Whether a `PATH` has an entry that is relative or empty (the folder a
/// command runs in), or one inside the project folder `root`.
#[must_use]
pub fn path_finds_in_folder(path: Option<&str>, root: Option<&Path>) -> bool {
    path.is_some_and(|path| {
        std::env::split_paths(std::ffi::OsStr::new(path)).any(|entry| {
            entry.as_os_str().is_empty()
                || !entry.is_absolute()
                // An absolute entry inside the folder finds its programs
                // too (`$PWD/node_modules/.bin`, lot C3.2, fifth pass).
                || root.is_some_and(|root| paths::real(&entry).starts_with(root))
        })
    })
}

/// Whether `sed` resolves to the system's BSD sed in `path`.
#[must_use]
pub fn sed_is_bsd(path: Option<&str>) -> bool {
    let Some(path) = path else { return false };
    crate::code::toolchain::which_in("sed", std::ffi::OsStr::new(path))
        .and_then(|found| found.canonicalize().ok())
        .is_some_and(|found| found == Path::new("/usr/bin/sed"))
}

/// The person's home folder, where `~` points.
/// The person's home, as every decision of the rules reads it.
pub(crate) fn home_dir() -> Option<PathBuf> {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

/// The longest command shown on a card.
const MAX_SHOWN: usize = 2000;

/// The service's answer to `ask`, for a run in `root`, from a runtime that
/// is (or is not) under the jail, knowing nothing of the model: a secret
/// file is then never read.
#[must_use]
pub fn answer(ask: &Ask, root: Option<&Path>, sandboxed: bool) -> serde_json::Value {
    answer_with(ask, root, sandboxed, &secrets::ModelFacts::unknown)
}

/// [`answer`], with what `facts` tells of the model that would read a
/// secret file's content (asked only when the call reads one).
#[must_use]
pub fn answer_with(
    ask: &Ask,
    root: Option<&Path>,
    sandboxed: bool,
    facts: &dyn Fn(&str) -> secrets::ModelFacts,
) -> serde_json::Value {
    answer_trusting_with(
        ask,
        root,
        sandboxed,
        crate::code::trust::store_for(root).as_deref(),
        facts,
    )
}

/// [`answer`] against the project trust answers in `trust` (lot C3.2).
#[must_use]
pub fn answer_trusting(
    ask: &Ask,
    root: Option<&Path>,
    sandboxed: bool,
    trust: Option<&Path>,
) -> serde_json::Value {
    answer_trusting_with(ask, root, sandboxed, trust, &secrets::ModelFacts::unknown)
}

/// [`answer_trusting`] and [`answer_with`] together: the project trust
/// answers in `trust` (lot C3.2) and the model's facts (lot C3.5).
#[must_use]
pub fn answer_trusting_with(
    ask: &Ask,
    root: Option<&Path>,
    sandboxed: bool,
    trust: Option<&Path>,
    facts: &dyn Fn(&str) -> secrets::ModelFacts,
) -> serde_json::Value {
    answer_in(
        ask,
        root,
        sandboxed,
        &effective::Scope {
            person: person_path(),
            trust: trust.map(Path::to_path_buf),
        },
        facts,
    )
}

/// [`answer_trusting_with`] with the rules of `scope`: the person's file
/// and the trust answers a runtime's spawn names for its process.
#[must_use]
pub fn answer_in(
    ask: &Ask,
    root: Option<&Path>,
    sandboxed: bool,
    scope: &effective::Scope,
    facts: &dyn Fn(&str) -> secrets::ModelFacts,
) -> serde_json::Value {
    // A team's role first (lot C7.1): judged by the code service's route
    // with the call's token, refused on every other path.
    if let Some(refused) = crate::code::team::guard::off_route(ask) {
        return refused;
    }
    let started = std::time::Instant::now();
    let home = home_dir().unwrap_or_else(|| PathBuf::from("/"));
    // The folder's trust (lot C3.2): the project's rules count only under
    // it, and so do the rules that allow the project's own code (builds,
    // tests, scripts) under the jail. Before it, they ask. A folder named
    // but that cannot be resolved is a folder not trusted: only a run with
    // no folder at all has nothing to trust. The one computation the code
    // wiki asks too (`effective`, lot C8.3, fourth pass, M5).
    let effective::Effective {
        mut set,
        root,
        trusted,
        ..
    } = effective::effective(scope, root);
    // What "this session" kept, for the session and the sessions it came
    // from, after the person's file: the last match wins.
    let sessions: Vec<&str> = std::iter::once(ask.session_id.as_str())
        .chain(ask.lineage.iter().map(String::as_str))
        .filter(|session| !session.is_empty())
        .collect();
    set.rules.extend(session::rules_for(&sessions));
    // What the person accepted from their reviews of this project (lot
    // C8.5): an overlay that only makes an answer stricter.
    if let Some(root) = root.as_deref() {
        let (learned, set_aside) = crate::code::learned::rules_for(root);
        set.learned = learned;
        set.set_aside.extend(set_aside);
    }
    let base = ask
        .cwd
        .as_deref()
        .filter(|cwd| Path::new(cwd).is_absolute())
        .map(PathBuf::from)
        .or_else(|| root.clone());
    let cwd = match (&ask.workdir, &base) {
        (Some(workdir), Some(base)) if !workdir.trim().is_empty() => {
            Some(paths::absolute(workdir.trim(), base, &home))
        }
        _ => base,
    };
    let context = Context {
        root: root.clone(),
        cwd,
        home: home.clone(),
        // The jailed rules allow the project's own code: only in a folder
        // the person trusts.
        sandboxed: sandboxed && trusted,
        // The kernel holds the secret files under the jail, trusted or not.
        jailed: sandboxed,
        sed_bsd: sed_is_bsd(ask.path.as_deref()),
        glob_skips_dots: false,
        trusted,
        run_workdir: ask.run_workdir.clone(),
        env_changed: ask
            .env_unknown
            .then(|| ENV_UNKNOWN.to_string())
            .into_iter()
            // A relative or empty entry of the terminal's `PATH` finds a
            // program by the folder a command runs in: a program of the
            // folder (`node_modules/.bin/git`) under a known name.
            .chain(
                path_finds_in_folder(ask.path.as_deref(), root.as_deref())
                    .then(|| "PATH".to_string()),
            )
            .chain(
                ask.env_changed
                    .iter()
                    .filter(|name| !grammar::environment_change_allowed(name))
                    .take(32)
                    .cloned(),
            )
            .collect(),
    };
    let (call, shown) = match ask.tool_name.as_str() {
        "terminal" => {
            let command = ask.command.as_deref().unwrap_or_default();
            (Call::Terminal { command }, command.to_string())
        }
        "search_files" => (
            Call::Search {
                paths: &ask.paths,
                contents: ask.target.as_deref() != Some("files"),
            },
            ask.paths.join(" "),
        ),
        "process" => {
            let text = ask.text.as_deref().unwrap_or_default();
            let call = match secrets::receiver(ask.process_command.as_deref()) {
                // Typed into a shell under the jail: a command line, judged
                // as one (the kernel holds the working tree's secrets
                // whatever the fragments). Without the jail, a write may be
                // half a line: code that may read anything.
                secrets::Receiver::Shell if sandboxed => Call::Terminal { command: text },
                secrets::Receiver::Shell => Call::Code {
                    tool: &ask.tool_name,
                    text,
                },
                secrets::Receiver::Unknown => Call::Code {
                    tool: &ask.tool_name,
                    text,
                },
                secrets::Receiver::Other => Call::Text {
                    tool: &ask.tool_name,
                    text,
                },
            };
            (call, text.to_string())
        }
        "execute_code" => {
            let text = ask.text.as_deref().unwrap_or_default();
            (
                Call::Code {
                    tool: &ask.tool_name,
                    text,
                },
                text.to_string(),
            )
        }
        tool => (
            Call::Paths {
                tool,
                paths: &ask.paths,
                unread: ask.paths_unread,
            },
            ask.paths.join(" "),
        ),
    };
    let mut decision = decide(&set, &context, &call);
    // A secret file's content goes only to a model that runs in a TEE
    // (lot C3.5), whatever the rules said: otherwise the call is refused.
    // It follows what may go out: the secrets the call names, those a
    // read it cannot resolve may reach, and a project not yet listed.
    let exposes = !decision.secrets.is_empty() || decision.secrets_unknown;
    let model = if exposes {
        let facts = facts(ask.model.as_deref().unwrap_or_default());
        if facts.tee != secrets::Tee::Confirmed && decision.action != Action::Deny {
            decision.action = Action::Deny;
            decision.message = Some(secrets::refusal(
                &facts,
                &decision.secrets,
                decision.secrets.len() == decision.possible_secrets.len(),
            ));
        }
        Some(facts)
    } else {
        None
    };
    // A `read_file` of a secret the person may approve for a model in a
    // TEE is served by the app, never read by the jail, whose kernel
    // refuses it (lot C3.5, third pass).
    let serve = ask.tool_name == "read_file"
        && exposes
        && decision.action != Action::Deny
        && model
            .as_ref()
            .is_some_and(|facts| facts.tee == secrets::Tee::Confirmed);
    if serve {
        for path in &ask.paths {
            secret_sessions::expect_serve(&ask.session_id, &paths::real(Path::new(path)));
        }
    }
    // The files a call that may send a secret's content may read: their
    // values are kept once it ran (lot C3.5, fifth pass, D1).
    if exposes && decision.action != Action::Deny {
        let files: Vec<PathBuf> = decision
            .secrets
            .iter()
            .map(|subject| {
                if let Some(rest) = subject.strip_prefix("~/") {
                    home.join(rest)
                } else if subject.starts_with('/') {
                    PathBuf::from(subject)
                } else {
                    root.as_deref().unwrap_or(&home).join(subject)
                }
            })
            .collect();
        secret_values::expect(&ask.session_id, files);
    }
    let project_secrets = root
        .as_deref()
        .is_some_and(|root| !secret_index::for_root(root).entries.is_empty());
    // The reasons the card shows: what "this session" may lift for an
    // exact request, and nothing else.
    let reasons: Vec<session::Shown> = decision
        .asked_subs()
        .iter()
        .flat_map(|judged| judged.reasons.iter())
        .map(|reason| (reason.code.to_string(), reason.detail.clone()))
        .collect();
    let session_offered =
        decision.keepable || (decision.exact_reusable && session::exact_may_be_held(&reasons));
    let mut card_id = None;
    if decision.action == Action::Ask {
        if !decision.keepable
            && decision.exact_reusable
            && session::holds_exact(&sessions, &decision.rule_key, &reasons)
        {
            decision.action = Action::Allow;
        } else {
            card_id = Some(session::issued(
                &decision.rule_key,
                &ask.session_id,
                decision.keepable,
                decision.exact_reusable,
                reasons,
            ));
        }
    }
    // How long the command is in full: a card that shows less says so to
    // whoever relays it (an editor's session, lot C8.7).
    let shown_chars = shown.chars().count();
    let shown: String = shown.chars().take(MAX_SHOWN).collect();
    let mut card = serde_json::json!({
        "tool": ask.tool_name,
        "command": shown,
        "folder": root.as_deref().map(|root| paths::shown(root, &home)),
        "subcommands": decision.asked_subs(),
        "proposals": decision.proposals,
        "keepable": decision.keepable,
        "session": session_offered,
        "card_id": card_id,
        "sandboxed": sandboxed,
        // Under the jail the kernel holds the working tree's secret files;
        // without it, the engine's reading of the command is all there is.
        "kernel": sandboxed,
    });
    if let Some(facts) = &model {
        let named: Vec<&String> = decision
            .secrets
            .iter()
            .filter(|secret| !decision.possible_secrets.contains(secret))
            .take(secrets::MAX_NAMED)
            .collect();
        card["secrets"] = serde_json::json!(named);
        card["possible_secrets"] = serde_json::json!(decision
            .possible_secrets
            .iter()
            .take(secrets::MAX_NAMED)
            .collect::<Vec<_>>());
        card["possible_count"] = serde_json::json!(decision.possible_secrets.len());
        card["secrets_unknown"] = serde_json::json!(decision.secrets_unknown);
        card["model"] = serde_json::json!({
            "id": facts.model,
            "name": facts.name,
            "tee": facts.tee == secrets::Tee::Confirmed,
            "attested": facts.attested,
        });
    }
    if set.project_file_ignored {
        card["project_rules"] = serde_json::json!(PROJECT_FILE);
    }
    if set.project_file_read {
        card["project_rules_read"] = serde_json::json!(PROJECT_FILE);
    }
    if !trusted && sandboxed {
        card["untrusted"] = serde_json::json!(true);
    }
    // The card offers "Trust this folder" (lot C3.2, fifth pass). Which
    // folder is the app's to know: the chat's own Code mode folder, never
    // a path the card carries (it is relayed by the runtime).
    if !trusted && root.is_some() {
        card["offer_trust"] = serde_json::json!(true);
    }
    // The card as the service issued it, by its id, for a relay that must
    // never read a card from the runtime's text (lot C8.7).
    if let Some(card_id) = card.get("card_id").and_then(serde_json::Value::as_str) {
        session::remember_shown(card_id, &ask.session_id, &card, shown_chars);
    }
    if !set.set_aside.is_empty() {
        card["set_aside"] = serde_json::json!(set.set_aside.len());
        for refused in &set.set_aside {
            tracing::warn!(message = %refused.message, "code rules: a rule was set aside");
        }
    }
    serde_json::json!({
        "tracked": true,
        "action": decision.action.as_str(),
        "rule_key": decision.rule_key,
        "message": decision.message,
        // What the plugin keeps of a call that may send a secret's content
        // (lot C3.5): the session holds it from then on, and only the model
        // confirmed here may read the conversation (`llm_request`).
        "exposes_secrets": exposes,
        "serve": serve,
        "project_secrets": project_secrets,
        "tee_model": model
            .as_ref()
            .filter(|facts| facts.tee == secrets::Tee::Confirmed)
            .map(|facts| facts.model.clone()),
        "card": card,
        "elapsed_us": u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX),
    })
}
