//! Delegation profiles (lot C3.3): who `delegate_task` hands work to.
//!
//! - `general`, shipped with the app: every tool its parent has (the
//!   plan's general-purpose child; a command's `subtask: true` hands work
//!   to it).
//! - `explore`, shipped with the app: read only (a closed list of tools
//!   that write nothing and run nothing), told to be quick. Hermes 0.19
//!   sets one model for every delegated child (`delegation.model`), so the
//!   profile names the fast model it wants and the runtime cannot yet
//!   honour it per child (written in the ADR addendum).
//! - The project's agents (`agents/*.md` of `.claude/`, `.agents/`,
//!   `.opencode/`), only in a trusted folder: their body is the child's
//!   brief, their `tools` (the format's names or the runtime's) the only
//!   tools it may call; a name Sub Rosa does not know is dropped, never
//!   widened. A project agent cannot take a shipped profile's name.
//!
//! The model asks for one by starting a goal with `[profile: NAME]`. The
//! plugin then writes the profile's brief into the goal, and refuses, in
//! the child's session, every tool the profile does not list. A profile it
//! cannot find is `explore`: the strictest.

use serde::Serialize;

use super::commands::{front_matter, valid_name};
use super::hooks::TOOL_NAMES;
use crate::code::trust::{Inventory, Kind};

/// The tools `explore` may call: they read the folder and change nothing.
pub const EXPLORE_TOOLS: &[&str] = &[
    "read_file",
    "search_files",
    "mcp__subrosa_code__find_symbol",
    "mcp__subrosa_code__symbols",
    "mcp__subrosa_code__structural_search",
    "mcp__subrosa_code__git_read",
];
const GENERAL_MD: &str = "You are a general agent Sub Rosa delegates a task to. Do the task with the tools you have, then reply with a short summary of what you did and what you found, each finding with the file it comes from.";

/// `general`: every tool its parent has.
#[must_use]
pub fn general() -> Profile {
    Profile {
        name: "general".to_string(),
        description: "A task done with your tools; returns a summary.".to_string(),
        prompt: GENERAL_MD.to_string(),
        tools: None,
        model: None,
        shipped: true,
    }
}

/// The model `explore` wants (a fast one).
pub const EXPLORE_MODEL: &str = "fast";
const EXPLORE_MD: &str = include_str!("explore.md");
/// The folders an agent file lives in (`Item::known_path`).
const AGENT_FOLDERS: &[&str] = &[
    ".claude/agents/",
    ".claude/agent/",
    ".agents/agents/",
    ".agents/agent/",
    ".opencode/agents/",
    ".opencode/agent/",
];
/// The runtime's own tools a profile may name by their own name.
const RUNTIME_TOOLS: &[&str] = &[
    "terminal",
    "execute_code",
    "process",
    "read_file",
    "write_file",
    "patch",
    "search_files",
    "web_search",
    "web_extract",
    "todo",
    "read_terminal",
    "vision_analyze",
];

/// One profile.
#[derive(Clone, Debug, Serialize)]
pub struct Profile {
    pub name: String,
    pub description: String,
    /// The child's brief.
    pub prompt: String,
    /// The only tools the child may call; `None`: every tool its parent has.
    pub tools: Option<Vec<String>>,
    pub model: Option<String>,
    pub shipped: bool,
}

/// `explore`.
#[must_use]
pub fn explore() -> Profile {
    Profile {
        name: "explore".to_string(),
        description: "Read-only search of the project, quick; returns a summary.".to_string(),
        prompt: EXPLORE_MD.trim().to_string(),
        tools: Some(
            EXPLORE_TOOLS
                .iter()
                .map(|tool| (*tool).to_string())
                .collect(),
        ),
        model: Some(EXPLORE_MODEL.to_string()),
        shipped: true,
    }
}

/// The runtime's tools a name in a profile's `tools` stands for: the
/// format's (`Bash`, `Read`...), the runtime's own, or an MCP tool's full
/// name. Anything else stands for none.
#[must_use]
pub fn tools_named(name: &str) -> Vec<String> {
    let name = name.trim();
    let mut out: Vec<String> = TOOL_NAMES
        .iter()
        .filter(|(_, aliases)| aliases.contains(&name))
        .map(|(tool, _)| (*tool).to_string())
        .collect();
    if RUNTIME_TOOLS.contains(&name)
        || (name.starts_with("mcp__") && name.len() <= 128 && !name.contains(char::is_whitespace))
    {
        out.push(name.to_string());
    }
    out
}

fn tools_of(value: &super::front::Value) -> Vec<String> {
    let names: Vec<String> = match value {
        super::front::Value::Text(text) => text.split(',').map(str::to_string).collect(),
        super::front::Value::List(list) => list
            .iter()
            .filter_map(|item| item.text().map(str::to_string))
            .collect(),
        // Not a list Sub Rosa reads: no tool at all, the strictest.
        super::front::Value::Map(_) => return Vec::new(),
    };
    let mut tools: Vec<String> = names.iter().flat_map(|name| tools_named(name)).collect();
    tools.sort();
    tools.dedup();
    tools
}

fn read_agent(stem: &str, bytes: Option<&[u8]>) -> Option<Profile> {
    let text = std::str::from_utf8(bytes?).ok()?;
    let (front, body) = front_matter(text);
    let front = match front {
        None => super::front::Front::new(),
        Some(front) => super::front::parse(front).ok()?,
    };
    let field = |key: &str| front.get(key).and_then(super::front::Value::text);
    let name = field("name").unwrap_or(stem).trim().to_string();
    if !valid_name(&name) || name.contains(':') {
        return None;
    }
    let tools = front.get("tools").map(tools_of);
    Some(Profile {
        name,
        description: field("description")
            .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
            .map(|text| text.chars().take(300).collect())
            .unwrap_or_default(),
        prompt: body.trim().to_string(),
        tools,
        model: field("model").map(str::to_string),
        shipped: false,
    })
}

/// Every profile: the shipped ones, then a trusted folder's (`granted`),
/// by name. A project agent with a shipped profile's name, or one that
/// cannot be read, is left out.
#[must_use]
pub fn profiles(granted: Option<&Inventory>) -> Vec<Profile> {
    let mut out = vec![explore(), general()];
    let Some(granted) = granted else {
        return out;
    };
    for item in &granted.items {
        if item.kind != Kind::Agent {
            continue;
        }
        let Some(rest) = item.known_path.as_deref().and_then(|known| {
            AGENT_FOLDERS
                .iter()
                .find_map(|folder| known.strip_prefix(folder))
        }) else {
            continue;
        };
        let Some(stem) = rest.strip_suffix(".md").filter(|stem| !stem.contains('/')) else {
            continue;
        };
        let Some(profile) = read_agent(stem, granted.bytes(&item.path)) else {
            continue;
        };
        if out.iter().any(|seen| seen.name == profile.name) {
            continue;
        }
        out.push(profile);
    }
    out
}

/// The profile named `name`; one Sub Rosa cannot find is `explore`, the
/// strictest, under the name asked.
#[must_use]
pub fn find(granted: Option<&Inventory>, name: &str) -> Profile {
    profiles(granted)
        .into_iter()
        .find(|profile| profile.name == name)
        .unwrap_or_else(|| Profile {
            name: name.to_string(),
            ..explore()
        })
}

/// What the Code mode block says of the profiles (fixed words, and the
/// names and descriptions of a trusted folder's agents).
#[must_use]
pub fn note(granted: Option<&Inventory>) -> String {
    let mut lines = vec![
        "Delegation profiles: to hand work to one, start the goal you give delegate_task with `[profile: NAME]`. Its tools are limited to the profile's; without a profile the child has your tools.".to_string(),
    ];
    for profile in profiles(granted) {
        let tools = match &profile.tools {
            Some(tools) if tools.is_empty() => "no tool".to_string(),
            Some(tools) => format!("only {}", tools.join(", ")),
            None => "your tools".to_string(),
        };
        lines.push(format!(
            "- {}: {} ({}).",
            profile.name,
            if profile.description.is_empty() {
                "a project agent"
            } else {
                profile.description.as_str()
            },
            tools
        ));
    }
    lines.join("\n")
}

/// The service's answer to `/agents/profile` for a folder (`granted` when
/// trusted).
#[must_use]
pub fn profile_answer(granted: Option<&Inventory>, name: &str) -> serde_json::Value {
    let profile = find(granted, name);
    serde_json::json!({
        "name": profile.name,
        "prompt": profile.prompt,
        "tools": profile.tools,
        "model": profile.model,
    })
}
