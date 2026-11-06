//! What a folder brings that can run something or steer the agent (lot
//! C3.2, ADR-0126 addendum "project trust"), read without running anything.
//!
//! Every read goes through the confined reader (`code::confined::ReadRoot`):
//! one component at a time from the folder held open, never through a link,
//! a regular file only, a bounded size. A link is listed with its target and
//! never followed; a fifo is listed and never opened for reading.
//!
//! What is listed:
//!
//! - **instructions**: `AGENTS.md`, `CLAUDE.md`, `GEMINI.md` and the files the
//!   runtime injects as project context (`.hermes.md`, `.cursorrules`,
//!   `.cursor/rules/*.mdc`);
//! - **the project's code rules**, `.subrosa/rules.json`, whose bytes are
//!   kept: the rules read after trust are the very bytes hashed here;
//! - **`.claude/`, `.agents/`, `.opencode/`**: settings (hooks), commands
//!   (with the `!`cmd`` they would run), agents, skills (one item a skill),
//!   plugins, and anything else there;
//! - **the project's MCP servers** (`.mcp.json`, `.cursor/mcp.json`,
//!   `.vscode/mcp.json`, `.gemini/settings.json`, `opencode.json`);
//! - **imports out of the folder**: an `@path` in an instruction file or a
//!   command that leads out of the folder, named, never read;
//! - **git**: the repository's hooks (`.git/hooks`, `.husky/`, a
//!   `core.hooksPath` in the folder) and the settings of `.git/config` that
//!   make git run a program (hooks path, filters, diff drivers, aliases with
//!   `!`, includes...). Signalled only: nothing here runs git.
//!
//! The fingerprint hashes every item: its kind, its path, what it is on the
//! disk and its content (a link's target, for a link). For `.git/config`, only
//! the settings listed count, so a branch or a remote added there does not
//! ask again.

use std::path::{Component, Path, PathBuf};

use serde::Serialize;
use sha2::{Digest as _, Sha256};

use crate::code::confined::{Kind as Disk, Read, ReadRoot};

/// The largest file read (and so hashed).
pub const MAX_FILE: u64 = 256 * 1024;
/// The most items listed.
pub const MAX_ITEMS: usize = 512;
/// The most files read in one inventory.
pub const MAX_FILES: usize = 4096;
/// The most bytes read in one inventory.
pub const MAX_BYTES: u64 = 16 * 1024 * 1024;
/// How deep a configuration folder is walked.
pub const MAX_DEPTH: usize = 6;
/// The longest detail shown for one item.
const MAX_DETAIL: usize = 240;
/// The most details kept for one item.
const MAX_DETAILS: usize = 24;
const VERSION: &str = "subrosa-project-trust-v1";

/// The instruction files the runtime (or another agent) reads at the top of
/// the folder, by their exact name.
pub const INSTRUCTION_FILES: &[&str] = &[
    "AGENTS.md",
    "agents.md",
    "CLAUDE.md",
    "claude.md",
    "CLAUDE.local.md",
    "GEMINI.md",
    ".hermes.md",
    "HERMES.md",
    ".cursorrules",
];

/// What an item is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Instructions,
    Rules,
    Hooks,
    Settings,
    Command,
    Agent,
    Skill,
    Plugin,
    Mcp,
    ExternalImport,
    GitHook,
    GitConfig,
    GitElsewhere,
    Other,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Instructions => "instructions",
            Self::Rules => "rules",
            Self::Hooks => "hooks",
            Self::Settings => "settings",
            Self::Command => "command",
            Self::Agent => "agent",
            Self::Skill => "skill",
            Self::Plugin => "plugin",
            Self::Mcp => "mcp",
            Self::ExternalImport => "external_import",
            Self::GitHook => "git_hook",
            Self::GitConfig => "git_config",
            Self::GitElsewhere => "git_elsewhere",
            Self::Other => "other",
        }
    }
}

/// What the item is on the disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Entry {
    /// A regular file, read and hashed.
    File,
    /// A folder whose files were read and hashed (a skill).
    Folder,
    /// A link: its target is named and hashed, never followed.
    Link,
    /// Larger than Sub Rosa reads: the inventory is incomplete.
    TooLarge,
    /// A fifo, a device: never opened for reading.
    NotAFile,
    /// Could not be read: the inventory is incomplete.
    Unreadable,
    /// Not a file of the folder (an import's target, settings of git).
    Named,
}

impl Entry {
    fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Folder => "folder",
            Self::Link => "link",
            Self::TooLarge => "too_large",
            Self::NotAFile => "not_a_file",
            Self::Unreadable => "unreadable",
            Self::Named => "named",
        }
    }
}

/// One thing the folder brings.
#[derive(Clone, Debug, Serialize)]
pub struct Item {
    pub kind: Kind,
    /// Relative to the folder, `/`-separated; for an import, its target as
    /// written.
    pub path: String,
    pub entry: Entry,
    /// What it would do, read from it: a hook's command, an MCP server's
    /// program, a command's `!`cmd``, a git setting, a link's target.
    pub details: Vec<String>,
    #[serde(skip)]
    pub(super) digest: String,
}

/// Everything a folder brings, and its fingerprint.
#[derive(Clone, Debug, Serialize)]
pub struct Inventory {
    pub items: Vec<Item>,
    pub fingerprint: String,
    /// Why the inventory could not be read in full, when it could not: a
    /// folder so listed can only be read, never trusted.
    pub incomplete: Option<&'static str>,
    /// The project's rules file, as read and hashed (a regular file only).
    #[serde(skip)]
    pub(super) rules: Option<Vec<u8>>,
}

impl Inventory {
    /// The project's rules file as hashed, if it is a regular file read in
    /// full.
    #[must_use]
    pub fn rules_bytes(&self) -> Option<&[u8]> {
        self.rules.as_deref()
    }

    /// The instruction files listed, said with fixed words only: a name
    /// read from the disk never reaches the agent's prompt. A file at the
    /// top is named by the known name it matches (`Agents.MD` is
    /// `AGENTS.md`); the rules folders' files are counted.
    #[must_use]
    pub fn instruction_labels(&self) -> Vec<String> {
        let mut labels: Vec<String> = Vec::new();
        let mut in_folders = 0usize;
        for item in self
            .items
            .iter()
            .filter(|item| item.kind == Kind::Instructions)
        {
            if item.path.contains('/') {
                in_folders += 1;
                continue;
            }
            let known = INSTRUCTION_FILES
                .iter()
                .find(|known| is(&item.path, known))
                .map_or("an instruction file", |known| known);
            if !labels.iter().any(|label| label == known) {
                labels.push(known.to_string());
            }
        }
        match in_folders {
            0 => {}
            1 => labels.push("1 file in .cursor/rules".to_string()),
            n => labels.push(format!("{n} files in .cursor/rules")),
        }
        labels
    }
}

/// A name as a case-insensitive file system compares it: Unicode
/// normalized (NFC and NFD give the same) and lowercased, so `Agents.MD`,
/// `.CLAUDE` and a decomposed accent are the names agents and git read on
/// APFS. Used on every platform.
#[must_use]
pub fn fold(name: &str) -> String {
    use unicode_normalization::UnicodeNormalization as _;
    let lower = name.nfd().collect::<String>().to_lowercase();
    lower.nfc().collect()
}

/// Whether `name` is `known` as such a file system compares names.
fn is(name: &str, known: &str) -> bool {
    fold(name) == fold(known)
}

fn sha(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn short(text: &str) -> String {
    let text = text.trim();
    if text.chars().count() <= MAX_DETAIL {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(MAX_DETAIL).collect();
    cut.push_str("...");
    cut
}

/// What one read found.
enum Got {
    Missing,
    Folder,
    Bytes(Vec<u8>),
    Link(Vec<u8>),
    TooLarge,
    NotAFile,
    Unreadable,
}

impl Got {
    fn entry(&self) -> Entry {
        match self {
            Self::Missing | Self::Unreadable => Entry::Unreadable,
            Self::Folder => Entry::Folder,
            Self::Bytes(_) => Entry::File,
            Self::Link(_) => Entry::Link,
            Self::TooLarge => Entry::TooLarge,
            Self::NotAFile => Entry::NotAFile,
        }
    }

    fn digest(&self) -> String {
        match self {
            Self::Bytes(bytes) => sha(&[b"file\0".as_slice(), bytes].concat()),
            Self::Link(target) => sha(&[b"link\0".as_slice(), target].concat()),
            other => sha(other.entry().as_str().as_bytes()),
        }
    }

    fn text(&self) -> Option<String> {
        match self {
            Self::Bytes(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
            _ => None,
        }
    }

    fn link_detail(&self) -> Vec<String> {
        match self {
            Self::Link(target) => vec![short(&format!("-> {}", String::from_utf8_lossy(target)))],
            _ => Vec::new(),
        }
    }
}

struct Reader {
    disk: ReadRoot,
    root: PathBuf,
    home: PathBuf,
    items: Vec<Item>,
    files: usize,
    bytes: u64,
    incomplete: Option<&'static str>,
    rules: Option<Vec<u8>>,
    rules_exact: bool,
}

impl Reader {
    fn cut(&mut self, why: &'static str) {
        self.incomplete.get_or_insert(why);
    }

    fn get(&mut self, rel: &str) -> Got {
        match self.disk.kind(rel) {
            Ok(Disk::Missing) => Got::Missing,
            Ok(Disk::Folder) => Got::Folder,
            Ok(Disk::Link) => match self.disk.read_link(rel) {
                Ok(Some(target)) => Got::Link(target),
                _ => Got::Unreadable,
            },
            Ok(Disk::Other) => Got::NotAFile,
            Ok(Disk::File) => {
                self.files += 1;
                if self.files > MAX_FILES {
                    self.cut("too_many_files");
                    return Got::Unreadable;
                }
                match self.disk.read_file(rel, MAX_FILE) {
                    Ok(Read::Bytes(bytes)) => {
                        self.bytes += bytes.len() as u64;
                        if self.bytes > MAX_BYTES {
                            self.cut("too_many_bytes");
                        }
                        Got::Bytes(bytes)
                    }
                    Ok(Read::TooLarge) => Got::TooLarge,
                    Ok(Read::NotAFile) => Got::NotAFile,
                    Ok(Read::Missing) => Got::Missing,
                    Err(_) => Got::Unreadable,
                }
            }
            Err(_) => Got::Unreadable,
        }
    }

    fn push(&mut self, kind: Kind, path: String, got: &Got, mut details: Vec<String>) {
        match got {
            Got::TooLarge => self.cut("file_too_large"),
            Got::Unreadable | Got::Missing => self.cut("unreadable"),
            _ => {}
        }
        if self.items.len() >= MAX_ITEMS {
            self.cut("too_many_items");
            return;
        }
        details.extend(got.link_detail());
        details.truncate(MAX_DETAILS);
        self.items.push(Item {
            kind,
            path,
            entry: got.entry(),
            details,
            digest: got.digest(),
        });
    }

    /// The names in the folder `rel` (`""`: the root), sorted, with what
    /// each is, never followed.
    fn entries(&mut self, rel: &str) -> Vec<(String, Disk)> {
        let listed = if rel.is_empty() {
            self.disk.entries()
        } else {
            match self.disk.folder(rel) {
                Ok(Some(folder)) => folder.entries(),
                _ => {
                    self.cut("unreadable");
                    return Vec::new();
                }
            }
        };
        match listed {
            Ok(mut entries) => {
                // A name with a control character (a line break, an escape)
                // is no name an agent's file has; it is how text gets
                // smuggled into what is shown. Such a folder is incomplete.
                if !rel.is_empty()
                    && entries
                        .iter()
                        .any(|(name, _)| name.chars().any(char::is_control))
                {
                    self.cut("control_character");
                }
                entries.sort_by(|a, b| a.0.cmp(&b.0));
                entries
            }
            Err(_) => {
                self.cut("unreadable");
                Vec::new()
            }
        }
    }

    /// Every file under the folder `rel`, depth first, sorted: (path, what
    /// was read). A link to a folder is a file here: never gone into.
    fn files_under(&mut self, rel: &str, depth: usize, out: &mut Vec<(String, Got)>) {
        if depth > MAX_DEPTH {
            self.cut("too_deep");
            return;
        }
        for (name, kind) in self.entries(rel) {
            let path = format!("{rel}/{name}");
            if kind == Disk::Folder {
                self.files_under(&path, depth + 1, out);
            } else {
                let got = self.get(&path);
                out.push((path, got));
            }
            if self.files > MAX_FILES {
                return;
            }
        }
    }

    fn read_all(&mut self) {
        // Names compared as APFS compares them (`fold`), on every platform:
        // each variant on the disk is listed under its kind, by its own name.
        for (name, kind) in self.entries("") {
            match fold(&name).as_str() {
                folded if INSTRUCTION_FILES.iter().any(|known| fold(known) == folded) => {
                    let got = self.get(&name);
                    let text = got.text();
                    self.push(Kind::Instructions, name.clone(), &got, Vec::new());
                    if let Some(text) = text {
                        self.imports(&name, &text);
                    }
                }
                ".subrosa" => self.subrosa(&name, kind),
                ".claude" | ".agents" | ".opencode" => self.agent_folder(&name, kind),
                ".cursor" => self.tool_folder(&name, kind, &["mcp.json"]),
                ".vscode" => self.tool_folder(&name, kind, &["mcp.json"]),
                ".gemini" => self.tool_folder(&name, kind, &["settings.json"]),
                ".mcp.json" | "opencode.json" | "opencode.jsonc" => {
                    let got = self.get(&name);
                    self.settings_file(&name, &got);
                }
                ".husky" => self.hook_folder(&name, kind),
                ".git" => self.git(&name, kind),
                _ => {}
            }
        }
    }

    fn subrosa(&mut self, name: &str, kind: Disk) {
        if kind != Disk::Folder {
            let got = self.get(name);
            self.push(Kind::Rules, name.to_string(), &got, Vec::new());
            return;
        }
        for (file, _) in self.entries(name) {
            if !is(&file, "rules.json") {
                continue;
            }
            let path = format!("{name}/{file}");
            let got = self.get(&path);
            let details = got
                .text()
                .map(|text| rules_summary(&text))
                .unwrap_or_default();
            if let Got::Bytes(bytes) = &got {
                // The rules read are those of the exact name when it is
                // there, else of the one variant a case-insensitive disk has.
                let exact = path == crate::code::rules::PROJECT_FILE;
                if exact || !self.rules_exact && self.rules.is_none() {
                    self.rules = Some(bytes.clone());
                    self.rules_exact = exact;
                }
            }
            self.push(Kind::Rules, path, &got, details);
        }
    }

    /// `.claude/`, `.agents/`, `.opencode/`: one item a file, one a skill.
    fn agent_folder(&mut self, name: &str, kind: Disk) {
        if kind != Disk::Folder {
            let got = self.get(name);
            self.push(Kind::Other, name.to_string(), &got, Vec::new());
            return;
        }
        let mut files = Vec::new();
        self.files_under(name, 1, &mut files);
        let mut skills: std::collections::BTreeMap<String, Vec<(String, Got)>> =
            std::collections::BTreeMap::new();
        for (path, got) in files {
            let parts: Vec<&str> = path.split('/').collect();
            if parts.len() >= 3 && is(parts[1], "skills") {
                let skill = parts[..3].join("/");
                skills.entry(skill).or_default().push((path, got));
                continue;
            }
            self.agent_file(&parts, &path, &got);
        }
        for (skill, files) in skills {
            self.skill(skill, files);
        }
    }

    fn agent_file(&mut self, parts: &[&str], path: &str, got: &Got) {
        let section = fold(parts.get(1).copied().unwrap_or_default());
        let leaf = fold(parts.last().copied().unwrap_or_default());
        let nested = parts.len() > 2;
        if parts.len() == 2 && leaf.starts_with("settings") && leaf.ends_with(".json") {
            self.settings_file(path, got);
            return;
        }
        if parts.len() == 2 && (leaf == "opencode.json" || leaf == "opencode.jsonc") {
            self.settings_file(path, got);
            return;
        }
        let kind = match section.as_str() {
            "commands" | "command" if nested => Kind::Command,
            "agents" | "agent" if nested => Kind::Agent,
            "plugins" | "plugin" if nested => Kind::Plugin,
            "hooks" if nested => Kind::Hooks,
            _ => Kind::Other,
        };
        let text = got.text();
        let details = match (&text, kind) {
            (Some(text), Kind::Command) => bang_commands(text),
            _ => Vec::new(),
        };
        self.push(kind, path.to_string(), got, details);
        if let (Some(text), Kind::Command | Kind::Agent) = (text, kind) {
            self.imports(path, &text);
        }
    }

    /// A skill: one item for its whole folder, hashed file by file.
    fn skill(&mut self, skill: String, files: Vec<(String, Got)>) {
        if let [(path, got)] = files.as_slice() {
            if *path == skill {
                // A file or a link where the skill's folder would be.
                self.push(Kind::Skill, skill, got, Vec::new());
                return;
            }
        }
        let mut lines = String::new();
        let mut worst: Option<Got> = None;
        for (path, got) in &files {
            lines.push_str(&format!(
                "{path}\0{}\0{}\n",
                got.entry().as_str(),
                got.digest()
            ));
            match got {
                Got::TooLarge => worst = Some(Got::TooLarge),
                Got::Unreadable | Got::Missing if worst.is_none() => {
                    worst = Some(Got::Unreadable);
                }
                _ => {}
            }
        }
        match worst {
            Some(got) => self.push(Kind::Skill, skill, &got, Vec::new()),
            None => {
                if self.items.len() >= MAX_ITEMS {
                    self.cut("too_many_items");
                    return;
                }
                self.items.push(Item {
                    kind: Kind::Skill,
                    path: skill,
                    entry: Entry::Folder,
                    details: vec![format!("{} files", files.len())],
                    digest: sha(lines.as_bytes()),
                });
            }
        }
    }

    /// `.cursor/`, `.vscode/`, `.gemini/`: the files agents read there.
    fn tool_folder(&mut self, name: &str, kind: Disk, files: &[&str]) {
        if kind != Disk::Folder {
            return;
        }
        for (entry, entry_kind) in self.entries(name) {
            let path = format!("{name}/{entry}");
            if files.iter().any(|file| is(&entry, file)) {
                let got = self.get(&path);
                self.settings_file(&path, &got);
                continue;
            }
            if !is(name, ".cursor") || !is(&entry, "rules") || entry_kind != Disk::Folder {
                continue;
            }
            for (rule, kind) in self.entries(&path) {
                if kind == Disk::Folder || !fold(&rule).ends_with(".mdc") {
                    continue;
                }
                let path = format!("{path}/{rule}");
                let got = self.get(&path);
                let text = got.text();
                self.push(Kind::Instructions, path.clone(), &got, Vec::new());
                if let Some(text) = text {
                    self.imports(&path, &text);
                }
            }
        }
    }

    /// A JSON file of settings: hooks, MCP servers, plugins.
    fn settings_file(&mut self, path: &str, got: &Got) {
        let Some(text) = got.text() else {
            self.push(Kind::Settings, path.to_string(), got, Vec::new());
            return;
        };
        let value = serde_json::from_str::<serde_json::Value>(&strip_json_comments(&text));
        let Ok(value) = value else {
            self.push(
                Kind::Settings,
                path.to_string(),
                got,
                vec!["not JSON Sub Rosa can read".to_string()],
            );
            return;
        };
        let hooks = hook_details(&value);
        let servers = mcp_details(&value);
        let plugins = plugin_details(&value);
        let kind = if !hooks.is_empty() {
            Kind::Hooks
        } else if !servers.is_empty() {
            Kind::Mcp
        } else if !plugins.is_empty() {
            Kind::Plugin
        } else {
            Kind::Settings
        };
        let details = hooks.into_iter().chain(servers).chain(plugins).collect();
        self.push(kind, path.to_string(), got, details);
    }

    /// `.husky/` or a hooks path in the folder: one item a file.
    fn hook_folder(&mut self, name: &str, kind: Disk) {
        if kind != Disk::Folder {
            let got = self.get(name);
            self.push(Kind::GitHook, name.to_string(), &got, Vec::new());
            return;
        }
        let mut files = Vec::new();
        self.files_under(name, 1, &mut files);
        for (path, got) in files {
            if self.items.iter().any(|item| item.path == path) {
                continue;
            }
            self.push(Kind::GitHook, path, &got, Vec::new());
        }
    }

    fn git(&mut self, name: &str, kind: Disk) {
        match kind {
            Disk::Folder => {}
            Disk::File => {
                let got = self.get(name);
                let details = got
                    .text()
                    .map(|text| vec![short(text.lines().next().unwrap_or_default())])
                    .unwrap_or_default();
                self.push(Kind::GitElsewhere, name.to_string(), &got, details);
                return;
            }
            _ => {
                let got = self.get(name);
                self.push(Kind::GitElsewhere, name.to_string(), &got, Vec::new());
                return;
            }
        }
        let entries = self.entries(name);
        let config_name = entries
            .iter()
            .find(|(entry, _)| is(entry, "config"))
            .map(|(entry, _)| format!("{name}/{entry}"));
        let hooks_name = entries
            .iter()
            .find(|(entry, kind)| is(entry, "hooks") && *kind == Disk::Folder)
            .map(|(entry, _)| format!("{name}/{entry}"));
        let config_path = config_name.unwrap_or_else(|| format!("{name}/config"));
        let config = self.get(&config_path);
        let mut hooks_path = None;
        match &config {
            Got::Missing => {}
            Got::Bytes(bytes) => {
                let settings = running_git_settings(&String::from_utf8_lossy(bytes));
                hooks_path = settings
                    .iter()
                    .find(|(key, _)| key == "core.hookspath")
                    .map(|(_, value)| value.clone());
                if !settings.is_empty() {
                    let details: Vec<String> = settings
                        .iter()
                        .map(|(key, value)| short(&format!("{key} = {value}")))
                        .collect();
                    if self.items.len() >= MAX_ITEMS {
                        self.cut("too_many_items");
                    } else {
                        // Only the settings that run something count.
                        self.items.push(Item {
                            kind: Kind::GitConfig,
                            path: config_path.clone(),
                            entry: Entry::File,
                            digest: sha(details.join("\n").as_bytes()),
                            details,
                        });
                    }
                }
            }
            other => self.push(Kind::GitConfig, config_path.clone(), other, Vec::new()),
        }
        if let Some(hooks) = hooks_name {
            for (hook, kind) in self.entries(&hooks) {
                if fold(&hook).ends_with(".sample") || kind == Disk::Folder {
                    continue;
                }
                let path = format!("{hooks}/{hook}");
                let got = self.get(&path);
                self.push(Kind::GitHook, path, &got, Vec::new());
            }
        }
        if let Some(hooks) = hooks_path.and_then(|value| self.inside(&value, "")) {
            // `.git/hooks` was listed above, `.husky` is listed by its name.
            let first = fold(hooks.split('/').next().unwrap_or_default());
            let listed = first == ".husky" || first == ".git";
            if !hooks.is_empty() && !listed {
                let kind = self.disk.kind(&hooks).unwrap_or(Disk::Missing);
                if kind != Disk::Missing {
                    self.hook_folder(&hooks, kind);
                }
            }
        }
    }

    /// `value` (a path written in `file`'s folder `base`), relative to the
    /// root when it stays inside it, lexically.
    fn inside(&self, value: &str, base: &str) -> Option<String> {
        let absolute = resolve(value, base, &self.root, &self.home)?;
        absolute
            .strip_prefix(&self.root)
            .ok()
            .map(|rel| rel.to_string_lossy().replace('\\', "/"))
    }

    /// The `@path` imports of `file` that lead out of the folder: named,
    /// never read.
    fn imports(&mut self, file: &str, text: &str) {
        let base = file.rsplit_once('/').map_or("", |(dir, _)| dir);
        for target in import_targets(text) {
            if self.inside(&target, base).is_some() {
                continue;
            }
            if self.items.len() >= MAX_ITEMS {
                self.cut("too_many_items");
                return;
            }
            self.items.push(Item {
                kind: Kind::ExternalImport,
                digest: sha(format!("{file}\0{target}").as_bytes()),
                details: vec![short(&format!("in {file}"))],
                path: short(&target),
                entry: Entry::Named,
            });
        }
    }
}

/// `value`, written in the folder `base` of the root, as an absolute path,
/// lexically (`~`, `..`, `.`); `None` when it cannot be told.
fn resolve(value: &str, base: &str, root: &Path, home: &Path) -> Option<PathBuf> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let start = if let Some(rest) = value.strip_prefix("~/") {
        home.join(rest)
    } else if value == "~" {
        home.to_path_buf()
    } else if Path::new(value).is_absolute() {
        PathBuf::from(value)
    } else {
        root.join(base).join(value)
    };
    let mut out = PathBuf::new();
    for component in start.components() {
        match component {
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    Some(out)
}

/// The import targets of an instruction file: a word starting with `@`
/// outside code (fences and backticks), as agents read them.
fn import_targets(text: &str) -> Vec<String> {
    let mut targets = Vec::new();
    let mut fenced = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let mut in_code = false;
        let mut word = String::new();
        let mut words = Vec::new();
        for c in line.chars() {
            if c == '`' {
                in_code = !in_code;
                words.push(std::mem::take(&mut word));
                continue;
            }
            if c.is_whitespace() {
                words.push(std::mem::take(&mut word));
                continue;
            }
            if !in_code {
                word.push(c);
            }
        }
        words.push(word);
        for word in words {
            let Some(target) = word.strip_prefix('@') else {
                continue;
            };
            let target = target.trim_end_matches([',', ';', ':', ')', ']', '}', '"', '\'']);
            let target = target.strip_suffix('.').unwrap_or(target);
            if target.is_empty() || target.starts_with('@') {
                continue;
            }
            targets.push(target.to_string());
            if targets.len() >= MAX_DETAILS {
                return targets;
            }
        }
    }
    targets
}

/// The commands a command file runs when it is used: its `!`cmd``.
fn bang_commands(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("!`") {
        let after = &rest[start + 2..];
        let Some(end) = after.find('`') else { break };
        found.push(short(&format!("runs: {}", &after[..end])));
        rest = &after[end + 1..];
        if found.len() >= MAX_DETAILS {
            break;
        }
    }
    found
}

/// The hooks a settings file declares: `Event: command`.
fn hook_details(value: &serde_json::Value) -> Vec<String> {
    let Some(hooks) = value.get("hooks").and_then(serde_json::Value::as_object) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (event, entries) in hooks {
        let mut commands = Vec::new();
        collect_commands(entries, &mut commands);
        if commands.is_empty() {
            out.push(short(&format!("{event}: (a hook)")));
        }
        for command in commands {
            out.push(short(&format!("{event}: {command}")));
        }
    }
    out
}

fn collect_commands(value: &serde_json::Value, out: &mut Vec<String>) {
    match value {
        serde_json::Value::Object(map) => {
            if let Some(command) = map.get("command") {
                out.push(command_text(command));
            }
            for (key, inner) in map {
                if key != "command" {
                    collect_commands(inner, out);
                }
            }
        }
        serde_json::Value::Array(list) => {
            for inner in list {
                collect_commands(inner, out);
            }
        }
        _ => {}
    }
}

fn command_text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Array(list) => list
            .iter()
            .map(|part| {
                part.as_str()
                    .map_or_else(|| part.to_string(), str::to_string)
            })
            .collect::<Vec<_>>()
            .join(" "),
        other => other.to_string(),
    }
}

/// The MCP servers a settings file declares: `name: program args` or
/// `name: url`.
fn mcp_details(value: &serde_json::Value) -> Vec<String> {
    let mut out = Vec::new();
    for key in ["mcpServers", "servers", "mcp"] {
        let Some(servers) = value.get(key).and_then(serde_json::Value::as_object) else {
            continue;
        };
        for (name, server) in servers {
            let mut words = Vec::new();
            if let Some(command) = server.get("command") {
                words.push(command_text(command));
            }
            if let Some(args) = server.get("args").and_then(serde_json::Value::as_array) {
                words.extend(
                    args.iter()
                        .map(|arg| arg.as_str().map_or_else(|| arg.to_string(), str::to_string)),
                );
            }
            if let Some(url) = server.get("url").and_then(serde_json::Value::as_str) {
                words.push(url.to_string());
            }
            out.push(short(&format!("{name}: {}", words.join(" "))));
        }
    }
    out
}

fn plugin_details(value: &serde_json::Value) -> Vec<String> {
    match value.get("plugin").or_else(|| value.get("plugins")) {
        Some(serde_json::Value::Array(list)) => list
            .iter()
            .map(|plugin| short(&format!("plugin: {}", command_text(plugin))))
            .collect(),
        Some(serde_json::Value::Object(map)) => map
            .keys()
            .map(|plugin| short(&format!("plugin: {plugin}")))
            .collect(),
        _ => Vec::new(),
    }
}

/// How many rules the project's file holds, by answer.
fn rules_summary(text: &str) -> Vec<String> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return vec!["not JSON Sub Rosa can read".to_string()];
    };
    let rules = value
        .get("rules")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut counts = [0usize; 3];
    for rule in &rules {
        match rule.get("action").and_then(serde_json::Value::as_str) {
            Some("allow") => counts[0] += 1,
            Some("ask") => counts[1] += 1,
            Some("deny") => counts[2] += 1,
            _ => {}
        }
    }
    let mut out = vec![format!(
        "allow {}, ask {}, deny {}",
        counts[0], counts[1], counts[2]
    )];
    for rule in rules
        .iter()
        .filter(|rule| rule.get("action").and_then(serde_json::Value::as_str) == Some("allow"))
    {
        let tool = rule.get("tool").and_then(serde_json::Value::as_str);
        let pattern = rule.get("pattern").and_then(serde_json::Value::as_str);
        if let (Some(tool), Some(pattern)) = (tool, pattern) {
            out.push(short(&format!("allow {tool} \"{pattern}\"")));
        }
    }
    out
}

/// JSON with `//` and `/* */` comments (`.jsonc`, VS Code's files), as
/// JSON: the comments become spaces, strings are left alone.
fn strip_json_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            if c == '\\' {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match (c, chars.peek()) {
            ('"', _) => {
                in_string = true;
                out.push(c);
            }
            ('/', Some('/')) => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            ('/', Some('*')) => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
                out.push(' ');
            }
            _ => out.push(c),
        }
    }
    out
}

/// The settings of a git configuration that make git run a program, as
/// `section.key` (lowercase) and value: hooks, filters, drivers, aliases
/// with `!`, programs, includes.
#[must_use]
pub fn running_git_settings(text: &str) -> Vec<(String, String)> {
    let mut section = String::new();
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        let rest = if line.starts_with('[') {
            let Some(end) = line.find(']') else { continue };
            section = section_name(&line[1..end]);
            line[end + 1..].trim()
        } else {
            line
        };
        if rest.is_empty() {
            continue;
        }
        let (key, value) = match rest.split_once('=') {
            Some((key, value)) => (key.trim(), value.trim()),
            None => (rest, "true"),
        };
        let key = key.to_ascii_lowercase();
        let value = value.trim_matches('"').to_string();
        let head = section.split('.').next().unwrap_or_default();
        let runs = match (head, key.as_str()) {
            ("core", "hookspath" | "sshcommand" | "pager" | "editor" | "askpass" | "gitproxy") => {
                true
            }
            ("core", "fsmonitor") => !matches!(
                value.to_ascii_lowercase().as_str(),
                "false" | "no" | "off" | "0" | ""
            ),
            ("filter", "clean" | "smudge" | "process") => true,
            ("diff", "textconv" | "command" | "external") => true,
            ("merge", "driver") => true,
            ("alias", _) => value.starts_with('!'),
            ("include" | "includeif", "path") => true,
            ("credential", "helper") => true,
            ("sequence", "editor") => true,
            ("pager", _) => true,
            ("gpg", "program") => true,
            ("remote", "uploadpack" | "receivepack") => true,
            _ => false,
        };
        if runs {
            out.push((format!("{section}.{key}"), value));
        }
    }
    out
}

/// `core`, `filter "lfs"` or `filter.lfs` as `core` or `filter.lfs`.
fn section_name(header: &str) -> String {
    let header = header.trim();
    match header.split_once(char::is_whitespace) {
        Some((name, sub)) => format!(
            "{}.{}",
            name.to_ascii_lowercase(),
            sub.trim().trim_matches('"')
        ),
        None => header.to_ascii_lowercase(),
    }
}

/// Lists what the folder `root` (canonical) brings, without running
/// anything; `home` is where `~` points.
#[must_use]
pub fn read(root: &Path, home: &Path) -> Inventory {
    let disk = match ReadRoot::open(root) {
        Ok(disk) => disk,
        Err(_) => {
            return Inventory {
                items: Vec::new(),
                fingerprint: sha(VERSION.as_bytes()),
                incomplete: Some("unreadable"),
                rules: None,
            }
        }
    };
    let mut reader = Reader {
        disk,
        root: root.to_path_buf(),
        home: home.to_path_buf(),
        items: Vec::new(),
        files: 0,
        bytes: 0,
        incomplete: None,
        rules: None,
        rules_exact: false,
    };
    reader.read_all();
    let mut items = reader.items;
    items.sort_by(|a, b| a.path.cmp(&b.path).then(a.kind.cmp(&b.kind)));
    let mut lines = format!("{VERSION}\n");
    for item in &items {
        lines.push_str(&format!(
            "{}\0{}\0{}\0{}\n",
            item.kind.as_str(),
            item.path,
            item.entry.as_str(),
            item.digest
        ));
    }
    Inventory {
        fingerprint: sha(lines.as_bytes()),
        items,
        incomplete: reader.incomplete,
        rules: reader.rules,
    }
}
