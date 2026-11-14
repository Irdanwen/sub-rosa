//! What a folder brings that can run something or steer the agent (lot
//! C3.2, ADR-0126 addenda "project trust"), read without running anything,
//! the way its consumers read it.
//!
//! - **Names are asked of the disk.** A known name (`AGENTS.md`, `.claude`,
//!   `rules.json`...) is looked up by its exact spelling, as the runtime,
//!   git and the agents open it, and the entry the disk answers with is
//!   found among the listed ones by its device and inode. A case-insensitive
//!   disk then folds `Agents.MD`, `AGENTſ.md` or `.CLAUDE` exactly as it
//!   folds them for the consumer; nothing here imitates its folding.
//! - **Links are followed inside the folder, never out of it.** A link is
//!   resolved component by component through the confined reader
//!   (`code::confined::ReadRoot`), each link on the way read and followed
//!   again, `..` taken on real folders only; the content it leads to is
//!   hashed, since that is what a consumer reads. A link that leads out of
//!   the folder, loops, or cannot be resolved so makes the inventory
//!   incomplete. A folder of the agents' configuration that is itself a link
//!   (`.cursor`, `.cursor/rules`, `.claude`...) makes it incomplete too.
//! - **Regular files only, bounded.** A fifo is listed and never opened for
//!   reading; a file over [`MAX_FILE`], or a bound reached, makes the
//!   inventory incomplete.
//! - **What the runtime reads above the folder** (`.hermes.md` up to the git
//!   root, as Hermes looks for it) **and the repository git uses** (the
//!   nearest `.git` up from the folder, a `gitdir:` file followed, a
//!   worktree's common folder) are read where they are, read-only and
//!   bounded, as git and the runtime read them.
//! - **Nothing hidden from the person.** A name or a detail with a control
//!   or format character (line breaks, bidirectional overrides, zero-width
//!   characters) makes the inventory incomplete; a detail is never cut: one
//!   too long, or too many, make it incomplete; every `allow` of the
//!   project's rules is listed, the broadest first.
//!
//! What is listed: instruction files, the project's code rules, `.claude/`,
//! `.agents/`, `.opencode/` (settings and hooks, commands with their
//! `!`cmd``, agents, skills, plugins), the project's MCP servers, imports out
//! of the folder, git's hooks and the git settings that run a program.
//!
//! The fingerprint hashes every item: its kind, its path, what it is on the
//! disk and what a consumer reads there (a link's target and the content it
//! leads to). For git's configuration, only the settings listed count, so a
//! branch or a remote recorded there asks nothing again. The bytes hashed
//! are kept ([`Inventory::bytes`]): a consumer reads them, never the disk
//! again.

use std::collections::BTreeMap;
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
/// The longest detail: a longer one is not cut, it leaves the inventory
/// incomplete.
pub const MAX_DETAIL: usize = 1000;
/// The most details of one item (but the project's rules, all shown).
pub const MAX_DETAILS: usize = 64;
/// The most links followed to resolve one.
const MAX_HOPS: usize = 40;
const VERSION: &str = "subrosa-project-trust-v3";

/// The instruction files the runtime (or another agent) reads at the top of
/// the folder.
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

/// The instruction files the runtime looks for above the folder, up to the
/// git root (Hermes' `_find_hermes_md`).
pub const PARENT_INSTRUCTION_FILES: &[&str] = &[".hermes.md", "HERMES.md"];

/// The folders and files at the top that agents read, beside the
/// instruction files.
const TOP_NAMES: &[&str] = &[
    ".subrosa",
    ".claude",
    ".agents",
    ".opencode",
    ".cursor",
    ".vscode",
    ".gemini",
    ".mcp.json",
    "opencode.json",
    "opencode.jsonc",
    ".husky",
];

/// The sections of `.claude/`, `.agents/`, `.opencode/`.
const SECTIONS: &[&str] = &[
    "commands", "command", "agents", "agent", "plugins", "plugin", "hooks", "skills",
];
/// The settings files directly in `.claude/`, `.agents/`, `.opencode/`.
const SETTINGS: &[&str] = &[
    "settings.json",
    "settings.local.json",
    "opencode.json",
    "opencode.jsonc",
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
    /// A link, followed inside the folder: its target and what it leads to
    /// are hashed.
    Link,
    /// Larger than Sub Rosa reads: the inventory is incomplete.
    TooLarge,
    /// A fifo, a device: never opened for reading.
    NotAFile,
    /// Could not be read, or a link that leads out: the inventory is
    /// incomplete.
    Unreadable,
    /// Not a file read here (an import's target).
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
    /// Relative to the folder, `/`-separated (`../` above it, absolute out
    /// of its parents); for an import, its target as written.
    pub path: String,
    pub entry: Entry,
    /// What it would do, read from it, never cut: a hook's command, an MCP
    /// server's program, a command's `!`cmd``, a git setting, a link's
    /// target, each `allow` of the project's rules (the broadest first).
    pub details: Vec<String>,
    /// The project's rules allow everything somewhere (`*`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub broad: bool,
    #[serde(skip)]
    pub(super) digest: String,
    /// The known name this entry answered to (an instruction file).
    #[serde(skip)]
    pub(super) known: Option<&'static str>,
    /// In `.claude/`, `.agents/`, `.opencode/`: the path spelled with the
    /// known names the disk answered to (`.Claude/Settings.JSON` is
    /// `.claude/settings.json` on a disk that folds them), the rest as on
    /// the disk. What the consumers of a trusted folder (its hooks,
    /// commands and agents, lots C3.3 and C3.4) look items up by: the
    /// disk's own answer, never a guess at how it folds names.
    #[serde(skip)]
    pub known_path: Option<String>,
}

/// What git will do in the folder, as far as its configuration says.
#[derive(Clone, Debug, Default)]
pub struct GitFacts {
    /// A repository was found (the folder's or a parent's).
    pub found: bool,
    /// Every setting that runs a program, from every configuration file of
    /// the repository read here (`section.key`, lowercase, and its value).
    pub settings: Vec<(String, String)>,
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
    /// Every file read and hashed, by its path: what a consumer reads.
    #[serde(skip)]
    pub(super) files: BTreeMap<String, Vec<u8>>,
    #[serde(skip)]
    pub git: GitFacts,
}

impl Inventory {
    /// The project's rules file as hashed, if it is a regular file read in
    /// full.
    #[must_use]
    pub fn rules_bytes(&self) -> Option<&[u8]> {
        self.rules.as_deref()
    }

    /// The bytes hashed for the file at `path` (an item's path, or a file
    /// of a skill or a followed link): what a consumer of a trusted folder
    /// reads, never the disk again.
    #[must_use]
    pub fn bytes(&self, path: &str) -> Option<&[u8]> {
        self.files.get(path).map(Vec::as_slice)
    }

    /// The instruction files listed, said with fixed words only: a name
    /// read from the disk never reaches the agent's prompt. A file is named
    /// by the known name the disk answered to (`Agents.MD` is `AGENTS.md`);
    /// the rules folders' files are counted.
    #[must_use]
    pub fn instruction_labels(&self) -> Vec<String> {
        let mut labels: Vec<String> = Vec::new();
        let mut in_folders = 0usize;
        for item in self
            .items
            .iter()
            .filter(|item| item.kind == Kind::Instructions)
        {
            match item.known {
                Some(known) => {
                    let label = if item.path.starts_with("../") {
                        format!("{known} in a parent folder")
                    } else {
                        known.to_string()
                    };
                    if !labels.contains(&label) {
                        labels.push(label);
                    }
                }
                None => in_folders += 1,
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

fn sha(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A detail as read, trimmed, never cut.
fn detail(text: &str) -> String {
    text.trim().to_string()
}

/// A character that shows nothing or changes how the rest shows: a control
/// character (Cc) or a format one (Cf: bidirectional overrides and
/// isolates, zero-width characters, the byte order mark...).
#[must_use]
pub fn hidden_char(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{00AD}'
                | '\u{0600}'..='\u{0605}'
                | '\u{061C}'
                | '\u{06DD}'
                | '\u{070F}'
                | '\u{0890}'..='\u{0891}'
                | '\u{08E2}'
                | '\u{180E}'
                | '\u{200B}'..='\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2060}'..='\u{2064}'
                | '\u{2066}'..='\u{206F}'
                | '\u{FEFF}'
                | '\u{FFF9}'..='\u{FFFB}'
                | '\u{110BD}'
                | '\u{110CD}'
                | '\u{13430}'..='\u{1343F}'
                | '\u{1BCA0}'..='\u{1BCA3}'
                | '\u{1D173}'..='\u{1D17A}'
                | '\u{E0001}'
                | '\u{E0020}'..='\u{E007F}'
        )
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

/// What one read found.
enum Got {
    Missing,
    Folder,
    Bytes(Vec<u8>),
    /// A link: its target as written, and what it leads to inside the
    /// folder (`None`: out of it, or not resolved).
    Link(Vec<u8>, Option<Box<Got>>),
    TooLarge,
    NotAFile,
    Unreadable,
    /// A folder's files, hashed together.
    Tree(String, usize),
}

impl Got {
    fn entry(&self) -> Entry {
        match self {
            Self::Missing | Self::Unreadable => Entry::Unreadable,
            Self::Folder | Self::Tree(..) => Entry::Folder,
            Self::Bytes(_) => Entry::File,
            Self::Link(..) => Entry::Link,
            Self::TooLarge => Entry::TooLarge,
            Self::NotAFile => Entry::NotAFile,
        }
    }

    fn digest(&self) -> String {
        match self {
            Self::Bytes(bytes) => sha(&[b"file\0".as_slice(), bytes].concat()),
            Self::Link(target, led) => {
                let inner = led
                    .as_ref()
                    .map_or_else(|| "out".to_string(), |got| got.digest());
                sha(&[b"link\0".as_slice(), target, b"\0", inner.as_bytes()].concat())
            }
            Self::Tree(lines, _) => sha(&[b"tree\0".as_slice(), lines.as_bytes()].concat()),
            other => sha(other.entry().as_str().as_bytes()),
        }
    }

    /// The text a consumer reads (through a link too).
    fn text(&self) -> Option<String> {
        match self {
            Self::Bytes(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
            Self::Link(_, Some(led)) => led.text(),
            _ => None,
        }
    }

    /// Whether what a consumer reads here is known in full.
    fn complete(&self) -> Result<(), &'static str> {
        match self {
            Self::TooLarge => Err("file_too_large"),
            Self::Unreadable | Self::Missing => Err("unreadable"),
            Self::Link(_, None) => Err("link_out_of_the_folder"),
            Self::Link(_, Some(led)) => led.complete(),
            _ => Ok(()),
        }
    }

    fn link_detail(&self) -> Vec<String> {
        match self {
            Self::Link(target, _) => {
                vec![detail(&format!("-> {}", String::from_utf8_lossy(target)))]
            }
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
    read: BTreeMap<String, Vec<u8>>,
    git: GitFacts,
}

impl Reader {
    fn cut(&mut self, why: &'static str) {
        self.incomplete.get_or_insert(why);
    }

    fn count(&mut self, bytes: usize) -> bool {
        self.files += 1;
        self.bytes += bytes as u64;
        if self.files > MAX_FILES {
            self.cut("too_many_files");
            return false;
        }
        if self.bytes > MAX_BYTES {
            self.cut("too_many_bytes");
        }
        true
    }

    /// The entry at `rel`, never through a link on the way; a link there is
    /// followed inside the folder.
    fn get(&mut self, rel: &str) -> Got {
        self.get_hops(rel, 0)
    }

    fn get_hops(&mut self, rel: &str, depth: usize) -> Got {
        match self.disk.kind(rel) {
            Ok(Disk::Missing) => Got::Missing,
            Ok(Disk::Folder) => Got::Folder,
            Ok(Disk::Link) => {
                let Ok(Some(target)) = self.disk.read_link(rel) else {
                    return Got::Unreadable;
                };
                let resolved = self.resolve_link(rel);
                let led = match &resolved {
                    Some(to) if depth < MAX_DEPTH => {
                        let got = match self.disk.kind(to) {
                            Ok(Disk::Folder) => self.tree(to, depth + 1),
                            _ => self.get_hops(to, depth + 1),
                        };
                        Some(Box::new(got))
                    }
                    _ => None,
                };
                Got::Link(target, led)
            }
            Ok(Disk::Other) => Got::NotAFile,
            Ok(Disk::File) => match self.disk.read_file(rel, MAX_FILE) {
                Ok(Read::Bytes(bytes)) => {
                    if !self.count(bytes.len()) {
                        return Got::Unreadable;
                    }
                    self.read.insert(rel.to_string(), bytes.clone());
                    Got::Bytes(bytes)
                }
                Ok(Read::TooLarge) => Got::TooLarge,
                Ok(Read::NotAFile) => Got::NotAFile,
                Ok(Read::Missing) => Got::Missing,
                Err(_) => Got::Unreadable,
            },
            Err(_) => Got::Unreadable,
        }
    }

    /// Where the link at `rel` leads inside the folder, relative to it: each
    /// component taken on the disk, a link on the way read and followed
    /// again, `..` only from a real folder. `None` out of the folder, on a
    /// loop, or for the folder itself.
    fn resolve_link(&self, rel: &str) -> Option<String> {
        let mut stack: Vec<String> = rel.split('/').map(str::to_string).collect();
        let first = stack.pop()?;
        let mut pending: std::collections::VecDeque<String> = std::collections::VecDeque::new();
        pending.push_back(first);
        let mut hops = 0usize;
        while let Some(part) = pending.pop_front() {
            match part.as_str() {
                "" | "." => continue,
                ".." => {
                    stack.pop()?;
                    continue;
                }
                _ => {}
            }
            let path = stack
                .iter()
                .chain(std::iter::once(&part))
                .cloned()
                .collect::<Vec<_>>()
                .join("/");
            match self.disk.kind(&path).ok()? {
                Disk::Folder => stack.push(part),
                Disk::Link => {
                    hops += 1;
                    if hops > MAX_HOPS {
                        return None;
                    }
                    let target = self.disk.read_link(&path).ok()??;
                    let target = String::from_utf8(target).ok()?;
                    let parts: Vec<String> = if let Some(absolute) = target.strip_prefix('/') {
                        let rest = Path::new("/")
                            .join(absolute)
                            .strip_prefix(&self.root)
                            .ok()?
                            .to_string_lossy()
                            .into_owned();
                        stack.clear();
                        rest.split('/').map(str::to_string).collect()
                    } else {
                        target.split('/').map(str::to_string).collect()
                    };
                    for part in parts.into_iter().rev() {
                        pending.push_front(part);
                    }
                }
                Disk::File | Disk::Other if pending.iter().all(|p| p.is_empty() || p == ".") => {
                    stack.push(part);
                }
                _ => return None,
            }
        }
        if stack.is_empty() {
            return None;
        }
        Some(stack.join("/"))
    }

    /// A folder's files, hashed together (links inside followed as above).
    fn tree(&mut self, rel: &str, depth: usize) -> Got {
        let mut files = Vec::new();
        self.files_under(rel, depth, &mut files);
        let mut lines = String::new();
        let mut first_gap: Option<&'static str> = None;
        for (path, got) in &files {
            lines.push_str(&format!(
                "{path}\0{}\0{}\n",
                got.entry().as_str(),
                got.digest()
            ));
            if let Err(why) = got.complete() {
                first_gap.get_or_insert(why);
            }
        }
        if let Some(why) = first_gap {
            self.cut(why);
        }
        Got::Tree(lines, files.len())
    }

    fn push(&mut self, kind: Kind, path: String, got: &Got, details: Vec<String>) {
        self.push_known(kind, path, got, details, None);
    }

    fn push_known(
        &mut self,
        kind: Kind,
        path: String,
        got: &Got,
        mut details: Vec<String>,
        known: Option<&'static str>,
    ) {
        if let Err(why) = got.complete() {
            self.cut(why);
        }
        if self.items.len() >= MAX_ITEMS {
            self.cut("too_many_items");
            return;
        }
        details.extend(got.link_detail());
        if let Got::Tree(_, count) = got {
            details.push(format!("{count} files"));
        }
        if let Got::Link(_, Some(led)) = got {
            if let Got::Tree(_, count) = led.as_ref() {
                details.push(format!("{count} files"));
            }
        }
        self.items.push(Item {
            kind,
            path,
            entry: got.entry(),
            details,
            broad: false,
            digest: got.digest(),
            known,
            known_path: None,
        });
    }

    /// Spells the item just pushed at `path` with known names (see
    /// `Item::known_path`); nothing when the push was refused.
    fn spell_last(&mut self, path: &str, known_path: String) {
        if let Some(item) = self.items.last_mut().filter(|item| item.path == path) {
            item.known_path = Some(known_path);
        }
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
                // A name with a hidden character (a line break, a
                // bidirectional override) is no name an agent's file has; it
                // is how text gets smuggled into what is shown.
                if !rel.is_empty()
                    && entries
                        .iter()
                        .any(|(name, _)| name.chars().any(hidden_char))
                {
                    self.cut("hidden_character");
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

    /// The entries of `entries` (in the folder `dir`) the disk answers with
    /// when asked for each of `names` by its exact spelling: matched by
    /// device and inode, so the disk's own folding decides, with the known
    /// name each answered to (the first).
    fn known(
        &self,
        dir: &str,
        entries: &[(String, Disk)],
        names: &[&'static str],
    ) -> Vec<(String, Disk, &'static str)> {
        let ids: Vec<Option<(u64, u64)>> = entries
            .iter()
            .map(|(name, _)| self.disk.identity(&join(dir, name)))
            .collect();
        let mut out: Vec<(String, Disk, &'static str)> = Vec::new();
        for name in names {
            let asked = self.disk.identity(&join(dir, name));
            for (index, (entry, kind)) in entries.iter().enumerate() {
                let same = match (asked, ids[index]) {
                    (Some(asked), Some(id)) => asked == id,
                    // Where the platform gives no identity: the exact name.
                    _ => entry == name,
                };
                if same && !out.iter().any(|(seen, _, _)| seen == entry) {
                    out.push((entry.clone(), *kind, name));
                }
            }
        }
        out
    }

    /// Every file under the folder `rel`, depth first, sorted: (path, what
    /// was read). A link is followed inside the folder.
    fn files_under(&mut self, rel: &str, depth: usize, out: &mut Vec<(String, Got)>) {
        if depth > MAX_DEPTH {
            self.cut("too_deep");
            return;
        }
        for (name, kind) in self.entries(rel) {
            let path = join(rel, &name);
            if kind == Disk::Folder {
                self.files_under(&path, depth + 1, out);
            } else {
                let got = self.get_hops(&path, depth);
                out.push((path, got));
            }
            if self.files > MAX_FILES {
                return;
            }
        }
    }

    fn read_all(&mut self) {
        let top = self.entries("");
        let names: Vec<&'static str> = INSTRUCTION_FILES
            .iter()
            .chain(TOP_NAMES.iter())
            .copied()
            .collect();
        for (name, kind, known) in self.known("", &top, &names) {
            if INSTRUCTION_FILES.contains(&known) {
                let got = self.get(&name);
                let text = got.text();
                self.push_known(
                    Kind::Instructions,
                    name.clone(),
                    &got,
                    Vec::new(),
                    Some(known),
                );
                if let Some(text) = text {
                    self.imports(&name, &text);
                }
                continue;
            }
            match known {
                ".subrosa" => self.subrosa(&name, kind),
                ".claude" | ".agents" | ".opencode" => self.agent_folder(&name, kind, known),
                ".cursor" => self.tool_folder(&name, kind, &["mcp.json", "rules"]),
                ".vscode" => self.tool_folder(&name, kind, &["mcp.json"]),
                ".gemini" => self.tool_folder(&name, kind, &["settings.json"]),
                ".mcp.json" | "opencode.json" | "opencode.jsonc" => {
                    let got = self.get(&name);
                    self.settings_file(&name, &got);
                }
                ".husky" => self.hook_folder(&name, kind),
                _ => {}
            }
        }
        self.git_and_parents();
    }

    /// A folder of the agents' configuration that is a link: listed, and
    /// the inventory incomplete (its content is read by the consumer from
    /// wherever it points).
    fn linked_folder(&mut self, kind: Kind, name: &str) -> bool {
        if matches!(self.disk.kind(name), Ok(Disk::Folder)) {
            return false;
        }
        let got = self.get(name);
        self.push(kind, name.to_string(), &got, Vec::new());
        self.cut("linked_configuration_folder");
        true
    }

    fn subrosa(&mut self, name: &str, kind: Disk) {
        if kind != Disk::Folder {
            let got = self.get(name);
            self.push(Kind::Rules, name.to_string(), &got, Vec::new());
            self.cut("linked_configuration_folder");
            return;
        }
        let entries = self.entries(name);
        for (file, _, _) in self.known(name, &entries, &["rules.json"]) {
            let path = join(name, &file);
            let got = self.get(&path);
            let (details, broad) = got
                .text()
                .map(|text| rules_summary(&text))
                .unwrap_or_default();
            if let Got::Bytes(bytes) = &got {
                // The rules read are a regular file's, never a link's.
                self.rules = Some(bytes.clone());
            }
            self.push(Kind::Rules, path, &got, details);
            if let Some(item) = self.items.last_mut() {
                item.broad = broad;
            }
        }
    }

    /// `.claude/`, `.agents/`, `.opencode/`: one item a file, one a skill.
    fn agent_folder(&mut self, name: &str, kind: Disk, known_folder: &'static str) {
        if kind != Disk::Folder {
            self.linked_folder(Kind::Other, name);
            return;
        }
        let entries = self.entries(name);
        let sections = self.known(name, &entries, SECTIONS);
        let settings = self.known(name, &entries, SETTINGS);
        for (entry, entry_kind) in entries {
            let path = join(name, &entry);
            if let Some((_, _, known)) = settings.iter().find(|(seen, _, _)| *seen == entry) {
                let got = self.get(&path);
                self.settings_file(&path, &got);
                self.spell_last(&path, format!("{known_folder}/{known}"));
                continue;
            }
            let section = sections
                .iter()
                .find(|(seen, _, _)| *seen == entry)
                .map(|(_, _, known)| *known);
            let kind = match section {
                Some("commands" | "command") => Kind::Command,
                Some("agents" | "agent") => Kind::Agent,
                Some("plugins" | "plugin") => Kind::Plugin,
                Some("hooks") => Kind::Hooks,
                Some("skills") => Kind::Skill,
                _ => Kind::Other,
            };
            if section.is_some() && entry_kind != Disk::Folder {
                self.linked_folder(kind, &path);
                continue;
            }
            if kind == Kind::Skill {
                for (skill, _) in self.entries(&path) {
                    let skill_path = join(&path, &skill);
                    let got = match self.disk.kind(&skill_path) {
                        Ok(Disk::Folder) => self.tree(&skill_path, 2),
                        _ => self.get(&skill_path),
                    };
                    self.push(Kind::Skill, skill_path, &got, Vec::new());
                }
                continue;
            }
            let mut files = Vec::new();
            if entry_kind == Disk::Folder {
                self.files_under(&path, 2, &mut files);
            } else {
                let got = self.get(&path);
                files.push((path.clone(), got));
            }
            for (file, got) in files {
                let text = got.text();
                let mut details = match (&text, kind) {
                    (Some(text), Kind::Command) => bang_commands(text),
                    _ => Vec::new(),
                };
                if kind == Kind::Command {
                    let commands: Vec<String> = details
                        .iter()
                        .filter_map(|detail| detail.strip_prefix("runs: ").map(str::to_string))
                        .collect();
                    if self.watch_scripts(&commands) {
                        details.push(UNWATCHED.to_string());
                    }
                }
                self.push(kind, file.clone(), &got, details);
                if let Some(known) = section {
                    let rest = file.strip_prefix(&path).unwrap_or("");
                    self.spell_last(&file, format!("{known_folder}/{known}{rest}"));
                }
                if let (Some(text), Kind::Command | Kind::Agent) = (text, kind) {
                    self.imports(&file, &text);
                }
            }
        }
    }

    /// `.cursor/`, `.vscode/`, `.gemini/`: the files agents read there, and
    /// `.cursor/rules/*.mdc`, as the runtime globs them.
    fn tool_folder(&mut self, name: &str, kind: Disk, files: &[&'static str]) {
        if kind != Disk::Folder {
            self.linked_folder(Kind::Settings, name);
            return;
        }
        let entries = self.entries(name);
        for (entry, entry_kind, known) in self.known(name, &entries, files) {
            let path = join(name, &entry);
            if known != "rules" {
                let got = self.get(&path);
                self.settings_file(&path, &got);
                continue;
            }
            if entry_kind != Disk::Folder {
                self.linked_folder(Kind::Instructions, &path);
                continue;
            }
            for (rule, kind) in self.entries(&path) {
                // The runtime's glob, `*.mdc`, is case-sensitive.
                if kind == Disk::Folder || !rule.ends_with(".mdc") {
                    continue;
                }
                let file = join(&path, &rule);
                let got = self.get(&file);
                let text = got.text();
                self.push(Kind::Instructions, file.clone(), &got, Vec::new());
                if let Some(text) = text {
                    self.imports(&file, &text);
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
        let mut hooks = hook_details(&value);
        let servers = mcp_details(&value);
        let plugins = plugin_details(&value);
        let references = reference_details(&value);
        // The scripts a hook names (lot C3.4, second pass): in the
        // fingerprint, so a change of one asks again.
        let mut commands = Vec::new();
        if let Some(all) = value.get("hooks") {
            collect_commands(all, &mut commands);
        }
        if self.watch_scripts(&commands) {
            hooks.push(UNWATCHED.to_string());
        }
        let kind = if !hooks.is_empty() {
            Kind::Hooks
        } else if !servers.is_empty() {
            Kind::Mcp
        } else if !plugins.is_empty() {
            Kind::Plugin
        } else {
            Kind::Settings
        };
        let details = hooks
            .into_iter()
            .chain(servers)
            .chain(plugins)
            .chain(references)
            .collect();
        self.push(kind, path.to_string(), got, details);
    }

    /// Lists, and hashes, each file of the folder that `commands` name
    /// statically (`named_scripts`): a script that is not there yet is
    /// listed as such, so its arrival asks again. Whether some name files
    /// Sub Rosa cannot tell.
    fn watch_scripts(&mut self, commands: &[String]) -> bool {
        let mut unwatched = false;
        for command in commands {
            let (paths, unresolved) = named_scripts(command, &self.root);
            unwatched |= unresolved;
            for path in paths {
                if self.items.iter().any(|item| item.path == path) {
                    continue;
                }
                let got = self.get(&path);
                if matches!(got, Got::Missing) {
                    if self.items.len() < MAX_ITEMS {
                        self.items.push(Item {
                            kind: Kind::Hooks,
                            path,
                            entry: Entry::Named,
                            details: vec![SCRIPT_MISSING.to_string()],
                            broad: false,
                            digest: "missing".to_string(),
                            known: None,
                            known_path: None,
                        });
                    } else {
                        self.cut("too_many_items");
                    }
                    continue;
                }
                self.push(Kind::Hooks, path, &got, vec![SCRIPT_NAMED.to_string()]);
            }
        }
        unwatched
    }

    /// `.husky/` or a hooks path in the folder: one item a file.
    fn hook_folder(&mut self, name: &str, kind: Disk) {
        if kind != Disk::Folder {
            self.linked_folder(Kind::GitHook, name);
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

    /// `path` (a file above or beside the folder), as the item names it:
    /// relative to the folder, with `../` for a parent, or absolute.
    fn shown(&self, path: &Path) -> String {
        if let Ok(rel) = path.strip_prefix(&self.root) {
            return rel.to_string_lossy().into_owned();
        }
        for (level, ancestor) in self.root.ancestors().enumerate().skip(1) {
            if let Ok(rel) = path.strip_prefix(ancestor) {
                return format!("{}{}", "../".repeat(level), rel.to_string_lossy());
            }
        }
        path.to_string_lossy().into_owned()
    }

    /// A file out of the folder (a parent's `.hermes.md`, git's
    /// configuration), read as git and the runtime read it: links
    /// followed, a regular file only, bounded, never waiting on a fifo.
    fn read_outside(&mut self, path: &Path) -> Got {
        let Ok(meta) = std::fs::metadata(path) else {
            return if std::fs::symlink_metadata(path).is_ok() {
                Got::Unreadable
            } else {
                Got::Missing
            };
        };
        if !meta.is_file() {
            return if meta.is_dir() {
                Got::Folder
            } else {
                Got::NotAFile
            };
        }
        if meta.len() > MAX_FILE {
            return Got::TooLarge;
        }
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.custom_flags(libc::O_NONBLOCK);
        }
        let read = options.open(path).and_then(|file| {
            use std::io::Read as _;
            let mut bytes = Vec::new();
            file.take(MAX_FILE + 1)
                .read_to_end(&mut bytes)
                .map(|_| bytes)
        });
        match read {
            Ok(bytes) if bytes.len() as u64 <= MAX_FILE => {
                if !self.count(bytes.len()) {
                    return Got::Unreadable;
                }
                self.read.insert(self.shown(path), bytes.clone());
                Got::Bytes(bytes)
            }
            Ok(_) => Got::TooLarge,
            Err(_) => Got::Unreadable,
        }
    }

    /// The repository git uses in the folder (the nearest `.git` up from
    /// it, as git and the runtime find it) and the runtime's `.hermes.md`
    /// above the folder, up to that repository's root.
    fn git_and_parents(&mut self) {
        let root = self.root.clone();
        let Some(top) = root
            .ancestors()
            .find(|dir| std::fs::symlink_metadata(dir.join(".git")).is_ok())
            .map(Path::to_path_buf)
        else {
            return;
        };
        self.git.found = true;
        // `.hermes.md` above the folder (the folder's own was read above).
        for dir in root.ancestors().skip(1) {
            if !dir.starts_with(&top) {
                break;
            }
            for known in PARENT_INSTRUCTION_FILES {
                let path = dir.join(known);
                if std::fs::metadata(&path).is_ok_and(|meta| meta.is_file()) {
                    let got = self.read_outside(&path);
                    let shown = self.shown(&path);
                    self.push_known(Kind::Instructions, shown, &got, Vec::new(), Some(known));
                }
            }
        }
        let dot_git = top.join(".git");
        let git_dir = match std::fs::metadata(&dot_git) {
            Ok(meta) if meta.is_dir() => dot_git.clone(),
            Ok(meta) if meta.is_file() => {
                let got = self.read_outside(&dot_git);
                let line = got
                    .text()
                    .and_then(|text| {
                        text.lines()
                            .next()
                            .and_then(|line| line.strip_prefix("gitdir:"))
                            .map(|dir| dir.trim().to_string())
                    })
                    .unwrap_or_default();
                let shown = self.shown(&dot_git);
                self.push(Kind::GitElsewhere, shown, &got, vec![detail(&line)]);
                if line.is_empty() {
                    self.cut("unreadable");
                    return;
                }
                top.join(line)
            }
            _ => {
                let got = Got::Unreadable;
                let shown = self.shown(&dot_git);
                self.push(Kind::GitElsewhere, shown, &got, Vec::new());
                return;
            }
        };
        // A worktree's configuration and hooks are its common folder's.
        // Read as every file of git here: a regular file, bounded, never
        // waiting on a fifo; anything else leaves the inventory incomplete.
        let commondir = git_dir.join("commondir");
        let common = match self.read_outside(&commondir) {
            Got::Missing => git_dir.clone(),
            Got::Bytes(bytes) => git_dir.join(String::from_utf8_lossy(&bytes).trim()),
            other => {
                self.cut(other.complete().err().unwrap_or("unreadable"));
                git_dir.clone()
            }
        };
        // Git's configuration, as git itself lists it (never parsed here:
        // continued values, subsections, a byte order mark, includes and
        // their conditions are git's to read), under the layers every git
        // of the app runs with, so listing it runs nothing. The folder's
        // own repository, then each submodule's.
        // Each configuration git reads here, with the folder a hooks path
        // in it is relative to: the repository's own (and its worktree
        // file), then each submodule's, found as git finds them (declared
        // in `.gitmodules`, their git folder behind a `.git` file or under
        // `modules/`), and every git folder under `modules/` besides.
        let mut configs: Vec<(PathBuf, Option<PathBuf>, PathBuf)> =
            vec![(common.join("config"), None, top.clone())];
        let worktree_config = git_dir.join("config.worktree");
        if worktree_config.exists() {
            configs.push((worktree_config.clone(), Some(worktree_config), top.clone()));
        }
        let mut modules: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
        let mut over = false;
        self.declared_modules(&top, &common, 0, &mut modules, &mut over);
        let mut scanned = Vec::new();
        modules_under(&common.join("modules"), 0, &mut scanned, &mut over);
        for dir in scanned {
            if !modules.iter().any(|(seen, _)| same_dir(seen, &dir)) {
                modules.push((dir, None));
            }
        }
        if over {
            self.cut("too_many_submodules");
        }
        for (dir, tree) in &modules {
            let config = dir.join("config");
            // A submodule's hooks path is relative to its own working
            // tree: the one it was declared at, else the one its git folder
            // names.
            configs.push((
                config.clone(),
                Some(config),
                tree.clone().unwrap_or_else(|| dir.clone()),
            ));
        }
        let mut hooks_paths: Vec<(String, PathBuf)> = Vec::new();
        for (config, file, base) in configs {
            let shown = self.shown(&config);
            let listed = list_git_config(&self.root, file.as_deref());
            let Some(entries) = listed else {
                // What git would read could not be listed: unknown.
                self.cut("git_config_unread");
                let got = Got::Unreadable;
                self.push(Kind::GitConfig, shown, &got, Vec::new());
                continue;
            };
            // A git folder's `core.worktree` is relative to that folder.
            let base = entries
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case("core.worktree"))
                .filter(|_| file.is_some())
                .and_then(|(_, value)| {
                    let dir = config.parent()?;
                    resolve(value, "", dir, &self.home)
                })
                .unwrap_or(base);
            let settings: Vec<(String, String)> = entries
                .into_iter()
                .filter(|(key, value)| runs_a_program(key, value))
                .collect();
            for (key, value) in &settings {
                if key == "core.hookspath" {
                    hooks_paths.push((value.clone(), base.clone()));
                }
            }
            if !settings.is_empty() {
                let details: Vec<String> = settings
                    .iter()
                    .map(|(key, value)| detail(&format!("{key} = {value}")))
                    .collect();
                if self.items.len() >= MAX_ITEMS {
                    self.cut("too_many_items");
                } else {
                    // Only the settings that run something count.
                    self.items.push(Item {
                        kind: Kind::GitConfig,
                        path: shown,
                        entry: Entry::File,
                        digest: sha(details.join("\n").as_bytes()),
                        details,
                        broad: false,
                        known: None,
                        known_path: None,
                    });
                }
            }
            self.git.settings.extend(settings);
        }
        for (dir, _) in &modules {
            self.git_hooks(&dir.join("hooks"));
        }
        self.git_hooks(&common.join("hooks"));
        // A hooks path in the folder, from any configuration, relative to
        // that configuration's working tree.
        for (value, base) in hooks_paths {
            let at = resolve(&value, "", &base, &self.home);
            if let Some(rel) = at
                .as_deref()
                .and_then(|at| at.strip_prefix(&self.root).ok())
                .map(|rel| rel.to_string_lossy().into_owned())
            {
                let listed = rel.is_empty()
                    || self
                        .items
                        .iter()
                        .any(|item| item.path == rel || item.path.starts_with(&format!("{rel}/")));
                if !listed {
                    let kind = self.disk.kind(&rel).unwrap_or(Disk::Missing);
                    if kind != Disk::Missing {
                        self.hook_folder(&rel, kind);
                    }
                }
            }
        }
    }

    /// The submodules `tree`'s `.gitmodules` declares, as git finds them:
    /// `.gitmodules` listed by git, each submodule's git folder behind its
    /// `.git` file (or the `.git` folder itself), else `<common>/modules/<name>`;
    /// then theirs, recursively. Bounded: past it, `over`.
    fn declared_modules(
        &mut self,
        tree: &Path,
        common: &Path,
        depth: usize,
        out: &mut Vec<(PathBuf, Option<PathBuf>)>,
        over: &mut bool,
    ) {
        let gitmodules = tree.join(".gitmodules");
        if !gitmodules.exists() {
            return;
        }
        if depth > MAX_MODULE_DEPTH || out.len() >= MAX_MODULES {
            *over = true;
            return;
        }
        let Some(entries) = list_git_config(&self.root, Some(&gitmodules)) else {
            self.cut("git_config_unread");
            return;
        };
        for (key, value) in entries {
            let Some(name) = key
                .strip_prefix("submodule.")
                .and_then(|rest| rest.strip_suffix(".path"))
            else {
                continue;
            };
            if out.len() >= MAX_MODULES {
                *over = true;
                return;
            }
            let Some(worktree) = resolve(&value, "", tree, &self.home) else {
                self.cut("unreadable");
                continue;
            };
            let dot_git = worktree.join(".git");
            let dir = match std::fs::symlink_metadata(&dot_git) {
                Ok(meta) if meta.is_dir() => dot_git,
                Ok(_) => match self.read_outside(&dot_git) {
                    Got::Bytes(bytes) => {
                        let text = String::from_utf8_lossy(&bytes).into_owned();
                        match text
                            .lines()
                            .next()
                            .and_then(|line| line.strip_prefix("gitdir:"))
                        {
                            Some(dir) => worktree.join(dir.trim()),
                            None => {
                                self.cut("unreadable");
                                continue;
                            }
                        }
                    }
                    other => {
                        self.cut(other.complete().err().unwrap_or("unreadable"));
                        continue;
                    }
                },
                Err(_) => common.join("modules").join(name),
            };
            if !dir.join("config").exists() {
                continue;
            }
            if !out.iter().any(|(seen, _)| same_dir(seen, &dir)) {
                out.push((dir.clone(), Some(worktree.clone())));
            }
            self.declared_modules(&worktree, &dir, depth + 1, out, over);
        }
    }

    /// The hooks in a repository's `hooks/` (not the samples).
    fn git_hooks(&mut self, hooks: &Path) {
        let Ok(listed) = std::fs::read_dir(hooks) else {
            return;
        };
        let mut names: Vec<PathBuf> = listed.flatten().map(|entry| entry.path()).collect();
        names.sort();
        for hook in names {
            let name = hook.file_name().map(|n| n.to_string_lossy().into_owned());
            if name.as_deref().is_none_or(|n| n.ends_with(".sample")) || hook.is_dir() {
                continue;
            }
            let got = self.read_outside(&hook);
            let shown = self.shown(&hook);
            self.push(Kind::GitHook, shown, &got, Vec::new());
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
        let targets = import_targets(text);
        if targets.len() > MAX_DETAILS {
            self.cut("too_many_details");
        }
        for target in targets {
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
                details: vec![detail(&format!("in {file}"))],
                path: target,
                entry: Entry::Named,
                broad: false,
                known: None,
                known_path: None,
            });
        }
    }
}

/// How deep submodules are followed, and how many: past either, the
/// inventory is incomplete.
const MAX_MODULE_DEPTH: usize = 4;
const MAX_MODULES: usize = 64;

/// Each submodule's git folder under a repository's `modules/` (nested
/// ones too); past the bounds, `over`.
fn modules_under(dir: &Path, depth: usize, out: &mut Vec<PathBuf>, over: &mut bool) {
    let Ok(listed) = std::fs::read_dir(dir) else {
        return;
    };
    if depth > MAX_MODULE_DEPTH || out.len() >= MAX_MODULES {
        *over = true;
        return;
    }
    let mut entries: Vec<PathBuf> = listed.flatten().map(|entry| entry.path()).collect();
    entries.sort();
    for entry in entries {
        if !entry.is_dir() {
            continue;
        }
        if out.len() >= MAX_MODULES {
            *over = true;
            return;
        }
        if entry.join("config").exists() {
            out.push(entry.clone());
            modules_under(&entry.join("modules"), depth + 1, out, over);
        } else {
            modules_under(&entry, depth + 1, out, over);
        }
    }
}

/// Whether two paths are the same folder.
fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// What git lists of the configuration it reads in `root` (its repository's
/// own file and worktree file, includes followed), or of a submodule's
/// `file`; `None` when git could not list it. Listed through the app's
/// confined git (`hermes_bridge::jailed_git`), and kept for a listing whose
/// files are unchanged and include nothing.
fn list_git_config(root: &Path, file: Option<&Path>) -> Option<Vec<(String, String)>> {
    crate::hermes_bridge::jailed_git::list_config_cached(root, file).ok()
}

/// Whether a configuration key names a program git runs: a filter, a diff
/// or merge driver, a hook path, an fsmonitor, a pager, an editor, an ssh
/// command, a credential helper, an alias with `!`, an include.
#[must_use]
pub fn runs_a_program(key: &str, value: &str) -> bool {
    let key = key.to_ascii_lowercase();
    if crate::hermes_bridge::jailed_git::names_a_program(&key) {
        return true;
    }
    let section = key.split('.').next().unwrap_or_default();
    let variable = key.rsplit('.').next().unwrap_or_default();
    match (section, variable) {
        ("core", "fsmonitor") => !matches!(
            value.to_ascii_lowercase().as_str(),
            "false" | "no" | "off" | "0" | ""
        ),
        ("core", "hookspath" | "sshcommand" | "pager" | "editor" | "askpass" | "gitproxy") => true,
        ("alias", _) => value.trim_start().starts_with('!'),
        ("include" | "includeif", "path") => true,
        ("credential", "helper") | ("sequence", "editor") | ("gpg", "program") => true,
        ("diff", "external") | ("pager", _) => true,
        ("remote", "uploadpack" | "receivepack") => true,
        _ => false,
    }
}

/// Whether an `allow` speaks of everything: any tool, or a pattern with
/// nothing but wildcards and spaces.
fn is_broad(tool: &str, pattern: &str) -> bool {
    tool == "*" || pattern.chars().all(|c| matches!(c, '*' | '?' | ' '))
}

/// The project's rules, by answer, and every `allow`, the broadest first;
/// whether one is broad.
fn rules_summary(text: &str) -> (Vec<String>, bool) {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return (vec!["not JSON Sub Rosa can read".to_string()], false);
    };
    let rules = value
        .get("rules")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut counts = [0usize; 3];
    let mut allows: Vec<(bool, String)> = Vec::new();
    for rule in &rules {
        let action = rule.get("action").and_then(serde_json::Value::as_str);
        match action {
            Some("allow") => counts[0] += 1,
            Some("ask") => counts[1] += 1,
            Some("deny") => counts[2] += 1,
            _ => {}
        }
        if action != Some("allow") {
            continue;
        }
        let tool = rule
            .get("tool")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("?");
        let pattern = rule
            .get("pattern")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        allows.push((
            is_broad(tool, pattern),
            detail(&format!("allow {tool} \"{pattern}\"")),
        ));
    }
    // The broadest first, in the file's order otherwise.
    allows.sort_by_key(|(broad, _)| !broad);
    let broad = allows.iter().any(|(broad, _)| *broad);
    let mut out = vec![format!(
        "allow {}, ask {}, deny {}",
        counts[0], counts[1], counts[2]
    )];
    out.extend(allows.into_iter().map(|(_, shown)| shown));
    (out, broad)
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
            if targets.len() > MAX_DETAILS {
                return targets;
            }
        }
    }
    targets
}

/// What a hook's item says of the files its commands run that Sub Rosa
/// cannot name: their content is not in the fingerprint.
pub const UNWATCHED: &str =
    "runs files Sub Rosa cannot name from its command line: their content is not watched";
/// What a script a hook or a command names says.
pub const SCRIPT_NAMED: &str = "a script a hook or a command runs";
/// The same, not in the folder yet.
pub const SCRIPT_MISSING: &str = "a script a hook or a command runs, not in the folder yet";

/// The extensions of a script named without a folder (`check.sh`).
const SCRIPT_EXTENSIONS: &[&str] = &[
    ".sh", ".bash", ".zsh", ".py", ".js", ".mjs", ".cjs", ".ts", ".rb", ".pl", ".php",
];
/// The interpreters whose first operand is the script they run (a closed
/// list: another program's operands are data).
const INTERPRETERS: &[&str] = &[
    "sh", "bash", "zsh", "dash", "ksh", "python", "python3", "node", "ruby", "perl", "php", "deno",
    "bun", "tsx", "ts-node",
];
/// The options that give an interpreter its program inline: no script.
const INLINE_FLAGS: &[&str] = &["-c", "-e", "-m", "-p", "--eval", "--print"];
/// The system's folders: a program named there is not the folder's.
const SYSTEM_FOLDERS: &[&str] = &["/usr/", "/bin/", "/sbin/", "/opt/", "/System/", "/Library/"];

/// The files of the folder a command line names statically
/// (`sh scripts/check.sh`, `./x.py`, `bash -c "sh y.sh"`), relative to the
/// folder `root`; and whether it names files that cannot be told from it.
///
/// The line is read by the code rules' one reader of the shell
/// (`code::rules::shell::analyze`, tree-sitter-bash: quotes and escapes
/// decoded as bash decodes them, wrappers and `sh -c` scripts followed): a
/// word is resolved only when the reader gives it as a literal, with no
/// expansion, substitution, glob, tilde or variable. Everything else, a
/// line that does not read in full or a command the reader cannot judge
/// included, is unresolved, and nothing of it is claimed watched.
#[must_use]
pub fn named_scripts(command: &str, root: &Path) -> (Vec<String>, bool) {
    use crate::code::rules::shell::{analyze, Word};
    // A home nobody has: a `~` the reader resolves lands out of the folder.
    let home = Path::new("/nonexistent-home-of-subrosa");
    let analysis = analyze(command, Some(root.to_path_buf()), home);
    if !analysis.floors.is_empty() {
        return (Vec::new(), true);
    }
    let mut paths: Vec<String> = Vec::new();
    let mut unresolved = false;
    for sub in &analysis.subs {
        if !sub.floors.is_empty() {
            unresolved = true;
        }
        // The words that name a file the command runs: its program, and
        // the script an interpreter of the closed list is given (never one
        // given inline, `-c`, `-e`, `-m`). The other words are data.
        let mut run: Vec<&Word> = Vec::new();
        if let Some(program) = sub.argv.first() {
            run.push(program);
            let name = program
                .lit()
                .map(|text| text.rsplit('/').next().unwrap_or(text));
            if name.is_some_and(|name| INTERPRETERS.contains(&name)) {
                for word in &sub.argv[1..] {
                    match word.lit() {
                        Some(flag) if INLINE_FLAGS.contains(&flag) => break,
                        Some(option) if option.starts_with('-') => {}
                        _ => {
                            run.push(word);
                            break;
                        }
                    }
                }
            }
        }
        for word in run {
            let text = match word {
                Word::Lit(text) => text.as_str(),
                Word::Dyn(_) | Word::Glob(_) => {
                    unresolved = true;
                    continue;
                }
            };
            let path_like = text.contains('/')
                || SCRIPT_EXTENSIONS
                    .iter()
                    .any(|extension| text.ends_with(extension));
            if !path_like || text.contains("://") {
                continue;
            }
            if text.starts_with('/') && SYSTEM_FOLDERS.iter().any(|folder| text.starts_with(folder))
            {
                continue;
            }
            let Some(cwd) = sub.cwd.as_deref() else {
                unresolved = true;
                continue;
            };
            let full = if text.starts_with('/') {
                PathBuf::from(text)
            } else {
                cwd.join(text)
            };
            let mut parts: Vec<String> = Vec::new();
            let mut above = false;
            for component in full.components() {
                match component {
                    std::path::Component::Normal(part) => {
                        parts.push(part.to_string_lossy().into_owned());
                    }
                    std::path::Component::ParentDir => {
                        if parts.pop().is_none() {
                            above = true;
                        }
                    }
                    _ => {}
                }
            }
            let joined = PathBuf::from(format!("/{}", parts.join("/")));
            let Ok(relative) = joined.strip_prefix(root) else {
                unresolved = true;
                continue;
            };
            let relative = relative.to_string_lossy().into_owned();
            if above || relative.is_empty() {
                unresolved = true;
                continue;
            }
            if !paths.contains(&relative) {
                paths.push(relative);
            }
        }
    }
    (paths, unresolved)
}

/// The references a settings file declares (`references`, lot C3.3): what
/// the app will read or copy once the folder is trusted, the host of each
/// copy named.
fn reference_details(value: &serde_json::Value) -> Vec<String> {
    let Some(map) = value
        .get("references")
        .and_then(serde_json::Value::as_object)
    else {
        return Vec::new();
    };
    map.iter()
        .map(|(alias, entry)| {
            let path = entry.get("path").and_then(serde_json::Value::as_str);
            let repository = entry.get("repository").and_then(serde_json::Value::as_str);
            let branch = entry.get("branch").and_then(serde_json::Value::as_str);
            let text = match (path, repository) {
                (Some(path), _) => format!("reference {alias}: the folder {path}"),
                (None, Some(url)) => {
                    let host = url::Url::parse(url)
                        .ok()
                        .and_then(|url| url.host_str().map(str::to_string))
                        .unwrap_or_else(|| url.to_string());
                    match branch {
                        Some(branch) => format!(
                            "reference {alias}: copied from {host} ({url}, branch {branch}) once trusted"
                        ),
                        None => format!("reference {alias}: copied from {host} ({url}) once trusted"),
                    }
                }
                (None, None) => format!("reference {alias}: not one Sub Rosa reads"),
            };
            detail(&text)
        })
        .collect()
}

/// The commands a command file runs when it is used: its `!`cmd``.
fn bang_commands(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("!`") {
        let after = &rest[start + 2..];
        let Some(end) = after.find('`') else { break };
        found.push(detail(&format!("runs: {}", &after[..end])));
        rest = &after[end + 1..];
        if found.len() > MAX_DETAILS {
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
            out.push(detail(&format!("{event}: (a hook)")));
        }
        for command in commands {
            out.push(detail(&format!("{event}: {command}")));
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
            out.push(detail(&format!("{name}: {}", words.join(" "))));
        }
    }
    out
}

fn plugin_details(value: &serde_json::Value) -> Vec<String> {
    match value.get("plugin").or_else(|| value.get("plugins")) {
        Some(serde_json::Value::Array(list)) => list
            .iter()
            .map(|plugin| detail(&format!("plugin: {}", command_text(plugin))))
            .collect(),
        Some(serde_json::Value::Object(map)) => map
            .keys()
            .map(|plugin| detail(&format!("plugin: {plugin}")))
            .collect(),
        _ => Vec::new(),
    }
}

/// JSON with `//` and `/* */` comments (`.jsonc`, VS Code's files), as
/// JSON: the comments become spaces, strings are left alone.
pub(crate) fn strip_json_comments(text: &str) -> String {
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

/// Lists what the folder `root` (canonical) brings, without running
/// anything; `home` is where `~` points.
#[must_use]
pub fn read(root: &Path, home: &Path) -> Inventory {
    let empty = || Inventory {
        items: Vec::new(),
        fingerprint: sha(VERSION.as_bytes()),
        incomplete: Some("unreadable"),
        rules: None,
        files: BTreeMap::new(),
        git: GitFacts::default(),
    };
    let Ok(disk) = ReadRoot::open(root) else {
        return empty();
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
        read: BTreeMap::new(),
        git: GitFacts::default(),
    };
    reader.read_all();
    let mut items = reader.items;
    // Nothing is cut, and nothing hidden from the person who reads it.
    for item in &items {
        if item.kind != Kind::Rules
            && (item.details.len() > MAX_DETAILS
                || item.details.iter().any(|d| d.chars().count() > MAX_DETAIL))
        {
            reader.incomplete.get_or_insert("detail_too_long");
        }
        if item.path.chars().any(hidden_char)
            || item.details.iter().any(|d| d.chars().any(hidden_char))
        {
            reader.incomplete.get_or_insert("hidden_character");
        }
    }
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
        files: reader.read,
        git: reader.git,
    }
}
