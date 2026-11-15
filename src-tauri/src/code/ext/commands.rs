//! The project's commands (lot C3.3): `commands/*.md` (and `command/`) of
//! `.claude/`, `.agents/` and `.opencode/`, offered in the composer's slash
//! menu of a trusted folder only.
//!
//! A command is a prompt template. Expanding it (`expand`) fills
//! `$ARGUMENTS`, `$1`..`$9` and the typed parameters of its front matter
//! (`{{ key }}`, as goose's recipes declare them), includes each `@file`
//! (every one, in the folder or out of it, judged by the code rules as a
//! `read_file` of its canonical path, which may ask the person; an
//! environment file always asks, saying its content goes to the model,
//! and any other secret file is never included), and sets each
//! `` !`cmd` `` aside: the app runs none. They are kept here, bound to the
//! folder, its fingerprint and the prompt, and the plugin runs them in the
//! jail when that prompt's turn begins (`take`, `POST /commands/take`).
//!
//! What runs is exactly what the trusted file says: the template is cut
//! into its text, its includes and its commands before anything is filled
//! in, so neither an argument nor a parameter can become a command.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use serde::{Deserialize, Serialize};

use crate::code::trust::{Inventory, Kind};

/// The folders a command file lives in, spelled as the disk answered to
/// (`Item::known_path`). A closed list.
const COMMAND_FOLDERS: &[&str] = &[
    ".claude/commands/",
    ".claude/command/",
    ".agents/commands/",
    ".agents/command/",
    ".opencode/commands/",
    ".opencode/command/",
];
/// The most `` !`cmd` `` one command sets aside.
pub const MAX_BANGS: usize = 8;
/// The largest file an `@file` includes, and all of them together.
pub const MAX_INCLUDE: u64 = 256 * 1024;
pub const MAX_INCLUDES: usize = 1024 * 1024;
/// How long a set-aside command waits for its turn.
const PENDING_FOR: std::time::Duration = std::time::Duration::from_secs(600);
const MAX_PENDING: usize = 64;

/// One typed parameter (goose's recipes: `key`, `input_type`,
/// `requirement`, `default`, `options`, `description`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Param {
    pub key: String,
    /// `string`, `number`, `select` or `file`.
    pub input_type: &'static str,
    pub required: bool,
    pub default: Option<String>,
    pub options: Option<Vec<String>>,
    pub description: Option<String>,
}

/// One command a trusted folder offers.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Command {
    pub name: String,
    pub description: String,
    pub argument_hint: Option<String>,
    /// The file, as the disk spells it.
    pub source: String,
    pub params: Vec<Param>,
    pub agent: Option<String>,
    pub model: Option<String>,
    pub subtask: bool,
    /// Each `` !`cmd` `` its template runs, as written.
    pub runs: Vec<String>,
    /// Why it cannot be used, when it cannot.
    pub broken: Option<String>,
    #[serde(skip)]
    template: Vec<Piece>,
}

/// A piece of a template, cut before anything is filled in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece {
    Text(String),
    /// `@path`, as written (arguments may fill it in).
    Include(String),
    /// `` !`cmd` ``, exactly as written: never filled in.
    Bang(String),
}

/// Cuts `body` into its text, its includes and its commands. An `@` opens
/// an include at the start of the body or after a space (an address
/// `a@b.c` is text).
#[must_use]
pub fn cut(body: &str) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut text = String::new();
    let mut rest = body;
    let mut previous: Option<char> = None;
    let flush = |text: &mut String, pieces: &mut Vec<Piece>| {
        if !text.is_empty() {
            pieces.push(Piece::Text(std::mem::take(text)));
        }
    };
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("!`") {
            if let Some(end) = after.find('`') {
                flush(&mut text, &mut pieces);
                pieces.push(Piece::Bang(after[..end].to_string()));
                rest = &after[end + 1..];
                previous = Some('`');
                continue;
            }
        }
        if rest.starts_with('@') && previous.is_none_or(char::is_whitespace) {
            let word: String = rest[1..]
                .chars()
                .take_while(|c| !c.is_whitespace() && *c != '`')
                .collect();
            let word = word.trim_end_matches(['.', ',', ';', ':', ')', '!', '?', '"', '\'']);
            if !word.is_empty() {
                flush(&mut text, &mut pieces);
                pieces.push(Piece::Include(word.to_string()));
                rest = &rest[1 + word.len()..];
                previous = word.chars().last();
                continue;
            }
        }
        let c = rest.chars().next().unwrap_or(' ');
        text.push(c);
        rest = &rest[c.len_utf8()..];
        previous = Some(c);
    }
    flush(&mut text, &mut pieces);
    pieces
}

/// The front matter (between `---` lines at the top) and the body.
pub(crate) fn front_matter(text: &str) -> (Option<&str>, &str) {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Some(rest) = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
    else {
        return (None, text);
    };
    for (index, _) in rest.match_indices("\n---") {
        let after = &rest[index + 4..];
        if after.is_empty() || after.starts_with('\n') || after.starts_with("\r\n") {
            let body = after
                .strip_prefix("\r\n")
                .or_else(|| after.strip_prefix('\n'))
                .unwrap_or(after);
            return (Some(&rest[..index]), body);
        }
    }
    (Some(rest), "")
}

/// One parameter of `parameters:` (or `params:`), goose's fields.
fn read_param(raw: &super::front::Value) -> Result<Param, &'static str> {
    use super::front::Value;
    let Value::Map(raw) = raw else {
        return Err("a parameter is not a map");
    };
    const KEYS: &[&str] = &[
        "key",
        "input_type",
        "requirement",
        "default",
        "options",
        "description",
    ];
    if raw.keys().any(|key| !KEYS.contains(&key.as_str())) {
        return Err("a parameter has a field Sub Rosa does not know");
    }
    let text = |key: &str| -> Result<Option<String>, &'static str> {
        match raw.get(key) {
            None => Ok(None),
            Some(value) => value
                .text()
                .map(|text| Some(text.to_string()))
                .ok_or("a parameter's field is not a value"),
        }
    };
    let key = text("key")?.ok_or("a parameter without a key")?;
    if !valid_key(&key) {
        return Err("a parameter's key is not a plain name");
    }
    let input_type = match text("input_type")?.as_deref().unwrap_or("string") {
        "string" => "string",
        "number" => "number",
        "select" => "select",
        "file" => "file",
        _ => return Err("a parameter's type is not one Sub Rosa knows"),
    };
    let required = match text("requirement")?.as_deref().unwrap_or("required") {
        "required" | "user_prompt" => true,
        "optional" => false,
        _ => return Err("a parameter's requirement is not one Sub Rosa knows"),
    };
    let default = text("default")?.filter(|value| !value.is_empty() && value != "null");
    let options = match raw.get("options") {
        None => None,
        Some(Value::List(list)) => Some(
            list.iter()
                .map(|item| item.text().map(str::to_string))
                .collect::<Option<Vec<_>>>()
                .ok_or("a parameter's options are not values")?,
        ),
        Some(_) => return Err("a parameter's options are not a list"),
    };
    if input_type == "select" && options.as_ref().is_none_or(Vec::is_empty) {
        return Err("a choice without options");
    }
    Ok(Param {
        key,
        input_type,
        required,
        default,
        options,
        description: text("description")?,
    })
}

fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 64
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// A command's or an agent's name: plain characters only, or none (it is
/// not offered).
pub(crate) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 80
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
        && !name.starts_with('.')
}

fn one_line(text: Option<String>) -> Option<String> {
    text.map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|text| !text.is_empty())
        .map(|text| text.chars().take(300).collect())
}

/// Reads one command file.
fn read_command(name: String, source: &str, bytes: Option<&[u8]>) -> Command {
    let mut command = Command {
        name,
        description: String::new(),
        argument_hint: None,
        source: source.to_string(),
        params: Vec::new(),
        agent: None,
        model: None,
        subtask: false,
        runs: Vec::new(),
        broken: None,
        template: Vec::new(),
    };
    let Some(text) = bytes.and_then(|bytes| std::str::from_utf8(bytes).ok()) else {
        command.broken = Some("its file cannot be read".to_string());
        return command;
    };
    let (front, body) = front_matter(text);
    let front = match front {
        None => super::front::Front::new(),
        Some(front) => match super::front::parse(front) {
            Ok(front) => front,
            Err(_) => {
                command.broken = Some("its front matter cannot be read".to_string());
                return command;
            }
        },
    };
    let field = |key: &str| {
        front
            .get(key)
            .and_then(super::front::Value::text)
            .map(str::to_string)
    };
    command.description = one_line(field("description")).unwrap_or_default();
    command.argument_hint = one_line(field("argument-hint"));
    command.agent = one_line(field("agent"));
    // A profile's name only (lot C3.3, second pass): another text would
    // write a mark the plugin does not read.
    if command
        .agent
        .as_deref()
        .is_some_and(|agent| !valid_name(agent) || agent.contains(':'))
    {
        command.broken = Some("its agent is not a profile's name".to_string());
        return command;
    }
    command.model = one_line(field("model"));
    command.subtask = match field("subtask").as_deref() {
        None | Some("false") => false,
        Some("true") => true,
        Some(_) => {
            command.broken = Some("its subtask is not true or false".to_string());
            return command;
        }
    };
    let params = match (front.get("parameters"), front.get("params")) {
        (Some(_), Some(_)) => {
            command.broken = Some("it declares its parameters twice".to_string());
            return command;
        }
        (Some(list), None) | (None, Some(list)) => match list {
            super::front::Value::List(list) => list.clone(),
            _ => {
                command.broken = Some("its parameters are not a list".to_string());
                return command;
            }
        },
        (None, None) => Vec::new(),
    };
    for raw in &params {
        match read_param(raw) {
            Ok(param) => command.params.push(param),
            Err(why) => {
                command.broken = Some(why.to_string());
                return command;
            }
        }
    }
    command.template = cut(body);
    command.runs = command
        .template
        .iter()
        .filter_map(|piece| match piece {
            Piece::Bang(cmd) => Some(cmd.clone()),
            _ => None,
        })
        .collect();
    if command.runs.len() > MAX_BANGS {
        command.broken = Some("it runs more commands than Sub Rosa runs for one".to_string());
    }
    if command.description.is_empty() {
        command.description = body
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map(|line| line.chars().take(120).collect())
            .unwrap_or_default();
    }
    command
}

/// The commands of a trusted folder, by name. Two files that give the same
/// name make it ambiguous: listed, and refused.
#[must_use]
pub fn list(granted: &Inventory) -> Vec<Command> {
    let mut by_name: BTreeMap<String, Command> = BTreeMap::new();
    for item in &granted.items {
        if item.kind != Kind::Command {
            continue;
        }
        let Some(known) = item.known_path.as_deref() else {
            continue;
        };
        let Some(rest) = COMMAND_FOLDERS
            .iter()
            .find_map(|folder| known.strip_prefix(folder))
        else {
            continue;
        };
        let Some(stem) = rest.strip_suffix(".md") else {
            continue;
        };
        let name = stem.replace('/', ":");
        if !valid_name(&name) {
            continue;
        }
        let command = read_command(name.clone(), &item.path, granted.bytes(&item.path));
        match by_name.get_mut(&name) {
            Some(seen) => seen.broken = Some("two files define it".to_string()),
            None => {
                by_name.insert(name, command);
            }
        }
    }
    by_name.into_values().collect()
}

/// What `expand` needs to resolve an `@file`.
pub struct Places<'a> {
    pub root: &'a Path,
    pub home: &'a Path,
    /// The project's references (`references`), by alias: their folder.
    pub references: &'a BTreeMap<String, PathBuf>,
}

/// What the code rules say of reading `path` (canonical), in the project
/// or out of it, as a `read_file` would.
pub trait Judge {
    fn read(&self, path: &Path) -> crate::code::rules::Action;
}

/// What a secret file is to an include (`path_confinement`'s one list of
/// secrets, the same as the council's and the review's).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Secret {
    /// Not a secret.
    No,
    /// An environment file (`.env`, `.env.*`, `*.env`...), `.env.example`
    /// and its like apart: included only once the person approves it, the
    /// card saying its content goes to the model.
    Environment,
    /// Any other secret (keys, credential files, `.ssh/`...): never
    /// included in clear, whatever the answer.
    Other,
}

/// The environment files that hold no secret, by their exact name (folded):
/// a closed list, nothing else is exempt (`.env.example.local` is not).
pub const ENV_EXAMPLES: &[&str] = &[".env.example", ".env.sample", ".env.template", ".env.dist"];

/// Whether the file at `path` has more than one name on the disk; one
/// that cannot be read counts as one that has.
fn hard_linked(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        std::fs::metadata(path).map_or(true, |meta| meta.nlink() > 1)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        false
    }
}

/// What `path` is, by every name it is reached under (`written`, as the
/// command names it, and `canonical`, where it leads): the strictest.
#[must_use]
pub fn secret_of(written: &Path, canonical: &Path) -> Secret {
    let one = |path: &Path| -> Secret {
        if !crate::path_confinement::is_secret_file(path) {
            return Secret::No;
        }
        let in_store = path.components().any(|component| {
            let name = crate::path_confinement::fold_name(&component.as_os_str().to_string_lossy());
            [".ssh", ".aws", ".azure", ".gnupg", ".kube", ".docker"].contains(&name.as_str())
        });
        let name = path
            .file_name()
            .map(|name| crate::path_confinement::fold_name(&name.to_string_lossy()))
            .unwrap_or_default();
        let env = name == ".env"
            || name.starts_with(".env.")
            || name.starts_with(".env-")
            || name.ends_with(".env");
        if env && !in_store {
            if ENV_EXAMPLES.contains(&name.as_str()) {
                return Secret::No;
            }
            return Secret::Environment;
        }
        Secret::Other
    };
    match (one(written), one(canonical)) {
        (Secret::Other, _) | (_, Secret::Other) => Secret::Other,
        (Secret::Environment, _) | (_, Secret::Environment) => Secret::Environment,
        _ => Secret::No,
    }
}

/// The expansion of a command.
#[derive(Debug, PartialEq, Eq)]
pub enum Expanded {
    /// The prompt, and the commands set aside for its turn.
    Ready { prompt: String, bangs: Vec<String> },
    /// These paths out of the project need the person's answer first.
    /// These paths need the person's answer first; `secret`, the
    /// environment files among them, whose content goes to the model.
    Ask {
        paths: Vec<String>,
        secret: Vec<String>,
    },
}

/// Why a command could not be expanded (the codes the app says).
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    Broken,
    MissingParam,
    InvalidParam,
    PathRefused,
    /// A secret file that is never included.
    Secret,
    PathUnreadable,
}

/// `$ARGUMENTS`, `$1`..`$9` and `{{ key }}` filled in a piece of text.
fn fill(
    text: &str,
    arguments: &str,
    words: &[String],
    values: &BTreeMap<String, String>,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find(['$', '{']) {
        out.push_str(&rest[..index]);
        let here = &rest[index..];
        if let Some(after) = here.strip_prefix("$ARGUMENTS") {
            out.push_str(arguments);
            rest = after;
        } else if here.starts_with('$')
            && here[1..].starts_with(|c: char| c.is_ascii_digit() && c != '0')
        {
            let digit = here.as_bytes()[1] - b'0';
            out.push_str(words.get(usize::from(digit) - 1).map_or("", String::as_str));
            rest = &here[2..];
        } else if let Some(inner) = here.strip_prefix("{{") {
            match inner.find("}}") {
                Some(end) if values.contains_key(inner[..end].trim()) => {
                    out.push_str(&values[inner[..end].trim()]);
                    rest = &inner[end + 2..];
                }
                _ => {
                    out.push_str("{{");
                    rest = inner;
                }
            }
        } else {
            out.push_str(&here[..1]);
            rest = &here[1..];
        }
    }
    out.push_str(rest);
    out
}

/// The words of `arguments`, quotes respected (`$1`, `$2`...).
#[must_use]
pub fn words(arguments: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut started = false;
    for c in arguments.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => current.push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                started = true;
            }
            None if c.is_whitespace() => {
                if started || !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            None => current.push(c),
        }
    }
    if started || !current.is_empty() {
        out.push(current);
    }
    out
}

/// The parameters' values: what the person gave, else each default;
/// checked against their types.
fn values(
    command: &Command,
    given: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>, Refusal> {
    let mut out = BTreeMap::new();
    for param in &command.params {
        let value = given
            .get(&param.key)
            .filter(|value| !value.trim().is_empty())
            .cloned()
            .or_else(|| param.default.clone());
        let Some(value) = value else {
            if param.required {
                return Err(Refusal::MissingParam);
            }
            out.insert(param.key.clone(), String::new());
            continue;
        };
        let ok = match param.input_type {
            "number" => value.trim().parse::<f64>().is_ok_and(f64::is_finite),
            "select" => param
                .options
                .as_ref()
                .is_some_and(|options| options.contains(&value)),
            _ => true,
        };
        if !ok {
            return Err(Refusal::InvalidParam);
        }
        out.insert(param.key.clone(), value);
    }
    Ok(out)
}

/// Where an `@word` leads: an alias's folder, the home, or the project.
fn resolve(word: &str, places: &Places<'_>) -> PathBuf {
    if let Some((alias, rest)) = word.split_once('/') {
        if let Some(root) = places.references.get(alias) {
            return root.join(rest);
        }
    }
    if word == "~" {
        return places.home.to_path_buf();
    }
    if let Some(rest) = word.strip_prefix("~/") {
        return places.home.join(rest);
    }
    let path = Path::new(word);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        places.root.join(path)
    }
}

/// Expands `command` with `arguments` and the parameters `given`. Paths
/// out of the project that the rules ask about are included only when the
/// person approved them (`approved`, exact paths as `Ask` gave them).
pub fn expand(
    command: &Command,
    arguments: &str,
    given: &BTreeMap<String, String>,
    approved: &[String],
    places: &Places<'_>,
    judge: &dyn Judge,
) -> Result<Expanded, Refusal> {
    if command.broken.is_some() {
        return Err(Refusal::Broken);
    }
    let values = values(command, given)?;
    let words = words(arguments);
    // A project that cannot be resolved includes nothing.
    places
        .root
        .canonicalize()
        .map_err(|_| Refusal::PathUnreadable)?;
    let mut prompt = String::new();
    let mut bangs = Vec::new();
    let mut includes: Vec<String> = Vec::new();
    let mut asks: Vec<String> = Vec::new();
    // A parameter of type `file` is an include, as an `@file` is.
    let mut targets: Vec<String> = Vec::new();
    for piece in &command.template {
        match piece {
            Piece::Text(text) => prompt.push_str(&fill(text, arguments, &words, &values)),
            Piece::Include(word) => {
                let word = fill(word, arguments, &words, &values);
                prompt.push('@');
                prompt.push_str(&word);
                if !word.is_empty() {
                    targets.push(word);
                }
            }
            Piece::Bang(cmd) => {
                bangs.push(cmd.clone());
                prompt.push_str(&format!("[the output of `{cmd}` follows]"));
            }
        }
    }
    for param in command
        .params
        .iter()
        .filter(|param| param.input_type == "file")
    {
        if let Some(value) = values.get(&param.key).filter(|value| !value.is_empty()) {
            targets.push(value.clone());
        }
    }
    let mut total = 0usize;
    let mut secret_asks: Vec<String> = Vec::new();
    for word in targets {
        let written = resolve(&word, places);
        let Ok(path) = written.canonicalize() else {
            return Err(Refusal::PathUnreadable);
        };
        let shown = path.to_string_lossy().into_owned();
        // Every include, in the project or out of it: the secret files
        // first, then the code rules.
        let secret = secret_of(&written, &path);
        if secret == Secret::Other {
            return Err(Refusal::Secret);
        }
        // A file with other names on the disk (a hard link) may be a secret
        // under one of them: asked, whatever the rules allow.
        let linked = hard_linked(&path);
        let action = match judge.read(&path) {
            // An environment file the rules refuse: the rules of secret
            // files (lot C3.5) send its content only to a model that runs
            // in a TEE, which no command knows of; refused as a secret
            // (merge of C3.3 and C3.5).
            crate::code::rules::Action::Deny if secret == Secret::Environment => {
                return Err(Refusal::Secret)
            }
            crate::code::rules::Action::Deny => return Err(Refusal::PathRefused),
            // An environment file asks whatever the rules allow.
            _ if secret == Secret::Environment || linked => crate::code::rules::Action::Ask,
            action => action,
        };
        if action == crate::code::rules::Action::Ask && !approved.contains(&shown) {
            if !asks.contains(&shown) {
                if secret == Secret::Environment {
                    secret_asks.push(shown.clone());
                }
                asks.push(shown);
            }
            continue;
        }
        let bytes = crate::confined_read::read_resolved(&path, MAX_INCLUDE)
            .map_err(|_| Refusal::PathUnreadable)?;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        total += text.len();
        if total > MAX_INCLUDES {
            return Err(Refusal::PathUnreadable);
        }
        includes.push(format!(
            "Contents of {shown}:\n```\n{}\n```",
            text.trim_end()
        ));
    }
    if !asks.is_empty() {
        return Ok(Expanded::Ask {
            paths: asks,
            secret: secret_asks,
        });
    }
    let mut prompt = prompt.trim().to_string();
    for include in includes {
        prompt.push_str("\n\n");
        prompt.push_str(&include);
    }
    if command.agent.is_some() || command.subtask {
        let profile = command.agent.as_deref().unwrap_or("general");
        prompt = format!(
            "Hand this request to a delegated agent with delegate_task, its goal starting with `[profile: {profile}]`.\n\n{prompt}"
        );
    }
    Ok(Expanded::Ready { prompt, bangs })
}

/// Commands set aside for a prompt's turn.
struct Pending {
    root: PathBuf,
    fingerprint: String,
    prompt: String,
    bangs: Vec<String>,
    at: std::time::Instant,
}

static PENDING: LazyLock<Mutex<Vec<Pending>>> = LazyLock::new(|| Mutex::new(Vec::new()));

fn pending() -> std::sync::MutexGuard<'static, Vec<Pending>> {
    PENDING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Keeps `bangs` for the turn whose message carries `prompt`, in the folder
/// `root` as trusted at `fingerprint`.
pub fn set_aside(root: &Path, fingerprint: &str, prompt: &str, bangs: Vec<String>) {
    if bangs.is_empty() {
        return;
    }
    let mut kept = pending();
    kept.retain(|entry| entry.at.elapsed() < PENDING_FOR);
    kept.push(Pending {
        root: root.to_path_buf(),
        fingerprint: fingerprint.to_string(),
        prompt: prompt.to_string(),
        bangs,
        at: std::time::Instant::now(),
    });
    if kept.len() > MAX_PENDING {
        let extra = kept.len() - MAX_PENDING;
        kept.drain(..extra);
    }
}

/// Throws away, unrun, the commands set aside for the message beginning a
/// turn in `root`: that turn was refused (a project's `UserPromptSubmit`
/// hook), and a later message carrying the same prompt must not run them
/// (audit of C3.4, N2). Returns how many entries went.
pub fn discard(root: &Path, message: &str) -> usize {
    let Ok(root) = root.canonicalize() else {
        return 0;
    };
    let mut kept = pending();
    let before = kept.len();
    kept.retain(|entry| {
        entry.at.elapsed() < PENDING_FOR && !(entry.root == root && message.contains(&entry.prompt))
    });
    before - kept.len()
}

/// The question of `/commands/take`.
#[derive(Debug, Deserialize)]
pub struct TakeAsk {
    pub session_id: String,
    #[serde(default)]
    pub lineage: Vec<String>,
    #[serde(default)]
    pub user_message: String,
}

/// The commands set aside for the message beginning a turn in `root`,
/// taken (each runs once), with what may run: only in a folder still
/// trusted as it was when they were set aside, only under the jail, and
/// only what the code rules allow there without asking. `rules` answers
/// a command line.
pub fn take(
    root: &Path,
    message: &str,
    jailed: bool,
    granted: Option<&Inventory>,
    rules: &dyn Fn(&str) -> crate::code::rules::Action,
) -> serde_json::Value {
    let Ok(root) = root.canonicalize() else {
        return serde_json::json!({"commands": []});
    };
    let entry = {
        let mut kept = pending();
        kept.retain(|entry| entry.at.elapsed() < PENDING_FOR);
        let index = kept
            .iter()
            .position(|entry| entry.root == root && message.contains(&entry.prompt));
        index.map(|index| kept.remove(index))
    };
    let Some(entry) = entry else {
        return serde_json::json!({"commands": []});
    };
    let still = granted.is_some_and(|granted| granted.fingerprint == entry.fingerprint);
    let commands: Vec<serde_json::Value> = entry
        .bangs
        .iter()
        .map(|cmd| {
            let reason = if !still {
                Some("the folder is no longer trusted as it was")
            } else if !jailed {
                Some("Sub Rosa runs a folder's commands only in the sandbox")
            } else if rules(cmd) != crate::code::rules::Action::Allow {
                Some("the code rules do not allow it without asking")
            } else {
                None
            };
            serde_json::json!({"command": cmd, "runnable": reason.is_none(), "reason": reason})
        })
        .collect();
    serde_json::json!({
        "cwd": root.to_string_lossy(),
        "timeout_ms": 30_000,
        "commands": commands,
    })
}

/// How long a set-aside command may run.
pub const BANG_DEADLINE: std::time::Duration = std::time::Duration::from_secs(30);

/// [`take`], then each command that may run, run by the app in the
/// runtime's jail as a run of its own (`launch`, `jailed_run`), its output
/// bounded: what the plugin tells the model at the turn's start.
pub(crate) fn take_and_run(
    root: &Path,
    message: &str,
    launch: Option<&crate::hermes_bridge::jailed_run::Launch>,
    granted: Option<&Inventory>,
    rules: &dyn Fn(&str) -> crate::code::rules::Action,
) -> serde_json::Value {
    let mut taken = take(root, message, launch.is_some(), granted, rules);
    let cwd = taken
        .get("cwd")
        .and_then(serde_json::Value::as_str)
        .map(PathBuf::from);
    let (Some(cwd), Some(launch)) = (cwd, launch) else {
        return taken;
    };
    let project = cwd.to_string_lossy().into_owned();
    if let Some(commands) = taken
        .get_mut("commands")
        .and_then(serde_json::Value::as_array_mut)
    {
        for entry in commands {
            if entry.get("runnable") != Some(&serde_json::Value::Bool(true)) {
                continue;
            }
            let Some(command) = entry
                .get("command")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
            else {
                continue;
            };
            let ran = crate::hermes_bridge::jailed_run::run(
                &crate::hermes_bridge::jailed_run::Request {
                    launch,
                    command: &command,
                    cwd: &cwd,
                    stdin: Vec::new(),
                    deadline: BANG_DEADLINE,
                    extra: vec![("CLAUDE_PROJECT_DIR".to_string(), project.clone())],
                },
                &crate::hermes_bridge::jailed_run::Unwatched,
            );
            if let Some(map) = entry.as_object_mut() {
                map.insert("ran".into(), ran.ran.into());
                map.insert("exit".into(), ran.exit.into());
                map.insert("timed_out".into(), ran.timed_out.into());
                map.insert("overflowed".into(), ran.overflowed.into());
                map.insert("survived".into(), ran.survived.into());
                map.insert(
                    "stdout".into(),
                    String::from_utf8_lossy(&ran.stdout).into_owned().into(),
                );
            }
        }
    }
    taken
}

/// The commands set aside, for tests.
#[cfg(test)]
pub(crate) fn pending_count(root: &Path) -> usize {
    pending().iter().filter(|entry| entry.root == root).count()
}
