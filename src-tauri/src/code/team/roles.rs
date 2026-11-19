//! The team's roles and compositions, as data (lot C7.1, plan section 8).
//!
//! A role is a prompt block, the tools it may call, the mode its calls are
//! judged in (its rules: Plan reads only and writes the plan, Build is the
//! code rules as they are) and a family constraint. Five roles, and why:
//!
//! - `lead`, `builder`, `check_author` are Hermes sessions: they call tools,
//!   so the code service applies their role at every `pre_tool_call`
//!   ([`super::guard`]).
//! - `objection` and `verdict` are council seats: the app sends them its own
//!   completions with no tool (ADR-0034, `council::deliberate`), so their
//!   role is a family constraint and a model, never a tool list. They hold
//!   none, which makes the strictest role (the intersection of every role)
//!   the empty one.
//!
//! The roles and the two shipped compositions (`confidential`, `power`)
//! live in a versioned file of the app (`roles.json`, read with
//! `include_str!`), never in a file the person or the agent writes. The
//! person's pins, one model per seat of a composition, live beside the
//! council's (`code-team.json` in the app's configuration folder, out of
//! every jail), and each one is validated when it is saved: a model that
//! breaks a family constraint is refused, never kept for later.
//!
//! What [`validate`] refuses, a closed list:
//! - a version other than [`VERSION`], a role missing, unknown or repeated;
//! - a tool no runtime of the app serves ([`KNOWN_TOOLS`]), one a team role
//!   never holds ([`NEVER_TOOLS`]: memory, skills, past chats, delegation,
//!   which would make a second writer), a tool listed twice;
//! - a role that is not a session and lists tools, a Plan role that lists a
//!   tool that runs something, a Build role other than the builder (one
//!   writer per tree);
//! - a family constraint naming an unknown role or the role itself;
//! - a composition missing a role, with the wrong number of seats, or a
//!   model that breaks a constraint: the verdict and the check author are
//!   never on the builder's family, the objection never on the check
//!   author's.
//!
//! A family shared between seats that no constraint forbids is allowed and
//! reported ([`Roster::reused_families`]), as `council::seats` does.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::council::seats::model_family;
use crate::domain::types::AppError;

/// The format of `roles.json` this app reads.
pub const VERSION: u32 = 1;
/// The shipped roles and compositions.
pub const SHIPPED: &str = include_str!("roles.json");
/// The longest model id a pin may name (text arriving over IPC).
pub const MAX_MODEL_CHARS: usize = 256;
/// The longest prompt block a role may carry.
pub const MAX_PROMPT_CHARS: usize = 4000;

/// The roles, a closed list.
pub const ROLE_IDS: &[&str] = &["lead", "builder", "check_author", "objection", "verdict"];

/// Every tool a role may name: the runtime's own (the profiles' list of
/// `code::ext::agents`, plus its agent-loop tools a role may hold) and the
/// app's two MCP servers, under the names Hermes 0.19 gives them
/// (`mcp__<server>__<tool>`). A name not here is refused when the roles are
/// read, and a call the runtime names otherwise is refused by the guard.
pub const KNOWN_TOOLS: &[&str] = &[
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
    "clarify",
    "read_terminal",
    "vision_analyze",
    "mcp__subrosa_code__structural_search",
    "mcp__subrosa_code__structural_rewrite",
    "mcp__subrosa_code__structural_rewrite_apply",
    "mcp__subrosa_code__symbols",
    "mcp__subrosa_code__find_symbol",
    "mcp__subrosa_code__git_read",
    "mcp__subrosa_code__run_checks",
    "mcp__subrosa_checks__run_checks",
];

/// Tools no team role ever holds: what would keep something beyond the
/// run (memory, skills), read the person's other conversations, or start a
/// second writer in the tree (delegation).
pub const NEVER_TOOLS: &[&str] = &[
    "memory",
    "skill_manage",
    "session_search",
    "delegate_task",
    "send_message",
    "cronjob",
];

/// The tools that run something: never in a Plan role.
pub const RUN_TOOLS: &[&str] = &[
    "terminal",
    "execute_code",
    "process",
    "read_terminal",
    "mcp__subrosa_code__structural_rewrite_apply",
    "mcp__subrosa_code__run_checks",
    "mcp__subrosa_checks__run_checks",
];

/// How a role's calls are judged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoleMode {
    /// Reads only; the one file written is the run's plan (lot C2.5).
    Plan,
    /// The code rules as they are (lot C3.1).
    Build,
}

/// One role.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Role {
    pub id: String,
    /// A Hermes session (it calls tools) rather than a council seat.
    pub session: bool,
    pub mode: RoleMode,
    /// How many seats of this role a composition fills.
    pub seats: usize,
    pub tools: Vec<String>,
    /// The roles whose model family this one never runs on.
    pub distinct_from: Vec<String>,
    /// What the role's session is told (a session role only).
    pub prompt: String,
}

impl Role {
    /// Whether the role may call `tool`, by its exact name.
    #[must_use]
    pub fn allows(&self, tool: &str) -> bool {
        self.tools.iter().any(|allowed| allowed == tool)
    }
}

/// One composition: the models of each role's seats, in order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Composition {
    pub id: String,
    pub models: BTreeMap<String, Vec<String>>,
}

/// The file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Roles {
    pub version: u32,
    pub roles: Vec<Role>,
    pub compositions: Vec<Composition>,
}

fn refused(message: impl Into<String>) -> AppError {
    AppError::new("code_team_roles_invalid", message)
}

impl Roles {
    /// Parses and validates `text`: an invalid file is refused whole.
    pub fn parse(text: &str) -> Result<Self, AppError> {
        let roles: Self = serde_json::from_str(text)
            .map_err(|error| refused(format!("The team's roles cannot be read: {error}")))?;
        validate(&roles)?;
        Ok(roles)
    }

    /// The roles the app ships.
    pub fn shipped() -> Result<Self, AppError> {
        Self::parse(SHIPPED)
    }

    #[must_use]
    pub fn role(&self, id: &str) -> Option<&Role> {
        self.roles.iter().find(|role| role.id == id)
    }

    #[must_use]
    pub fn composition(&self, id: &str) -> Option<&Composition> {
        self.compositions
            .iter()
            .find(|composition| composition.id == id)
    }

    /// The strictest role: what every role allows (none, while a council
    /// seat holds no tool), judged in Plan. A session the guard cannot
    /// place in a role gets this, never a wider one.
    #[must_use]
    pub fn strictest(&self) -> Role {
        let mut tools: Option<BTreeSet<&str>> = None;
        for role in &self.roles {
            let mine: BTreeSet<&str> = role.tools.iter().map(String::as_str).collect();
            tools = Some(match tools {
                None => mine,
                Some(so_far) => so_far.intersection(&mine).copied().collect(),
            });
        }
        Role {
            id: STRICTEST.to_string(),
            session: true,
            mode: RoleMode::Plan,
            seats: 0,
            tools: tools
                .unwrap_or_default()
                .into_iter()
                .map(str::to_string)
                .collect(),
            distinct_from: Vec::new(),
            prompt: String::new(),
        }
    }

    /// `composition`'s seats with `pins` applied, checked against every
    /// family constraint. `catalog` empty means it could not be read (a pin
    /// is then no more suspect than the shipped model).
    pub fn roster(
        &self,
        composition: &str,
        pins: &BTreeMap<String, String>,
        catalog: &[String],
    ) -> Result<Roster, AppError> {
        let Some(found) = self.composition(composition) else {
            return Err(refused(format!(
                "There is no team composition called {composition}."
            )));
        };
        let mut models = found.models.clone();
        for (slot, model) in pins {
            let (role, index) = parse_slot(slot)
                .ok_or_else(|| refused(format!("There is no seat called {slot}.")))?;
            let seats = models
                .get_mut(role)
                .ok_or_else(|| refused(format!("There is no seat called {slot}.")))?;
            // One name per seat: `lead`, `verdict_2`, never `lead_1`.
            if slot_name(role, index, seats.len()) != *slot {
                return Err(refused(format!("There is no seat called {slot}.")));
            }
            let seat = seats
                .get_mut(index)
                .ok_or_else(|| refused(format!("There is no seat called {slot}.")))?;
            seat.clone_from(model);
        }
        let candidate = Composition {
            id: found.id.clone(),
            models,
        };
        check_composition(self, &candidate)?;
        if !catalog.is_empty() {
            for (role, seats) in &candidate.models {
                for model in seats {
                    if !catalog.iter().any(|id| id == model) {
                        return Err(AppError::new(
                            "code_team_model_unavailable",
                            format!(
                                "The {role} seat's model {model} is not in the catalog any more."
                            ),
                        ));
                    }
                }
            }
        }
        Ok(Roster::of(candidate))
    }
}

/// The id of the strictest role.
pub const STRICTEST: &str = "none";

/// A composition as it will run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Roster {
    pub composition: String,
    /// One per seat: `lead`, `builder`, `check_author`, `objection`,
    /// `verdict_1`...
    pub seats: Vec<Seat>,
    /// The families more than one seat runs on, reported, never hidden.
    pub reused_families: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Seat {
    pub slot: String,
    pub role: String,
    pub model: String,
    pub family: String,
}

impl Roster {
    fn of(composition: Composition) -> Self {
        let mut seats = Vec::new();
        for role in ROLE_IDS {
            let Some(models) = composition.models.get(*role) else {
                continue;
            };
            for (index, model) in models.iter().enumerate() {
                seats.push(Seat {
                    slot: slot_name(role, index, models.len()),
                    role: (*role).to_string(),
                    model: model.clone(),
                    family: model_family(model),
                });
            }
        }
        let mut count: BTreeMap<&str, usize> = BTreeMap::new();
        for seat in &seats {
            *count.entry(seat.family.as_str()).or_default() += 1;
        }
        let reused_families = count
            .into_iter()
            .filter(|(_, n)| *n > 1)
            .map(|(family, _)| family.to_string())
            .collect();
        Self {
            composition: composition.id,
            seats,
            reused_families,
        }
    }

    /// The model of a session role's one seat.
    #[must_use]
    pub fn model_of(&self, role: &str) -> Option<&str> {
        self.seats
            .iter()
            .find(|seat| seat.role == role)
            .map(|seat| seat.model.as_str())
    }
}

/// A seat's name: the role, numbered from 1 when it has several seats.
fn slot_name(role: &str, index: usize, seats: usize) -> String {
    if seats > 1 {
        format!("{role}_{}", index + 1)
    } else {
        role.to_string()
    }
}

/// A seat's role and index, from its name; `None` for any other text.
#[must_use]
pub fn parse_slot(slot: &str) -> Option<(&'static str, usize)> {
    for role in ROLE_IDS {
        if slot == *role {
            return Some((role, 0));
        }
        if let Some(number) = slot
            .strip_prefix(role)
            .and_then(|rest| rest.strip_prefix('_'))
        {
            if number.len() == 1 {
                if let Some(n) = number.parse::<usize>().ok().filter(|n| *n >= 1) {
                    return Some((role, n - 1));
                }
            }
        }
    }
    None
}

/// Refuses a model id that is not one: empty, too long, or holding what no
/// catalog id holds.
pub fn check_model(model: &str) -> Result<(), AppError> {
    let ok = !model.is_empty()
        && model.chars().count() <= MAX_MODEL_CHARS
        && model
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | ':'));
    if ok {
        Ok(())
    } else {
        Err(AppError::new(
            "code_team_model_invalid",
            "That is not a model id.",
        ))
    }
}

/// Every rule of the module's documentation, a refusal at the first broken.
pub fn validate(roles: &Roles) -> Result<(), AppError> {
    if roles.version != VERSION {
        return Err(refused(format!(
            "The team's roles are format {}, this app reads {VERSION}.",
            roles.version
        )));
    }
    let ids: Vec<&str> = roles.roles.iter().map(|role| role.id.as_str()).collect();
    let unique: BTreeSet<&str> = ids.iter().copied().collect();
    if unique.len() != ids.len()
        || ids.len() != ROLE_IDS.len()
        || !ROLE_IDS.iter().all(|id| unique.contains(id))
    {
        return Err(refused("The team's roles must be lead, builder, check_author, objection and verdict, once each."));
    }
    for role in &roles.roles {
        check_role(role)?;
    }
    let compositions: BTreeSet<&str> = roles
        .compositions
        .iter()
        .map(|composition| composition.id.as_str())
        .collect();
    if compositions.len() != roles.compositions.len() || compositions.is_empty() {
        return Err(refused("Each team composition needs an id of its own."));
    }
    for composition in &roles.compositions {
        check_composition(roles, composition)?;
    }
    Ok(())
}

fn check_role(role: &Role) -> Result<(), AppError> {
    let id = role.id.as_str();
    let mut seen = BTreeSet::new();
    for tool in &role.tools {
        if NEVER_TOOLS.contains(&tool.as_str()) {
            return Err(refused(format!("The {id} role may not hold {tool}.")));
        }
        if !KNOWN_TOOLS.contains(&tool.as_str()) {
            return Err(refused(format!(
                "The {id} role names an unknown tool: {tool}."
            )));
        }
        if !seen.insert(tool.as_str()) {
            return Err(refused(format!("The {id} role names {tool} twice.")));
        }
        if role.mode == RoleMode::Plan && RUN_TOOLS.contains(&tool.as_str()) {
            return Err(refused(format!(
                "The {id} role reads only and may not hold {tool}."
            )));
        }
    }
    if !role.session && !role.tools.is_empty() {
        return Err(refused(format!(
            "The {id} role is a council seat and holds no tool."
        )));
    }
    if role.mode == RoleMode::Build && id != "builder" {
        return Err(refused(format!(
            "Only the builder writes in the project, not the {id} role."
        )));
    }
    if role.seats == 0 || role.seats > 5 || (role.session && role.seats != 1) {
        return Err(refused(format!(
            "The {id} role has a number of seats this app does not run."
        )));
    }
    if role.session
        && (role.prompt.trim().is_empty() || role.prompt.chars().count() > MAX_PROMPT_CHARS)
    {
        return Err(refused(format!(
            "The {id} role needs a prompt block of at most {MAX_PROMPT_CHARS} characters."
        )));
    }
    for other in &role.distinct_from {
        if other == id || !ROLE_IDS.contains(&other.as_str()) {
            return Err(refused(format!(
                "The {id} role's family constraint names {other}."
            )));
        }
    }
    Ok(())
}

fn check_composition(roles: &Roles, composition: &Composition) -> Result<(), AppError> {
    let id = composition.id.as_str();
    if composition.models.len() != ROLE_IDS.len() {
        return Err(refused(format!(
            "The {id} composition must seat every role, and only them."
        )));
    }
    for role in &roles.roles {
        let Some(models) = composition.models.get(&role.id) else {
            return Err(refused(format!(
                "The {id} composition has no {} seat.",
                role.id
            )));
        };
        if models.len() != role.seats {
            return Err(refused(format!(
                "The {id} composition seats {} {} model(s), the role has {} seat(s).",
                models.len(),
                role.id,
                role.seats
            )));
        }
        for model in models {
            check_model(model)?;
        }
    }
    for role in &roles.roles {
        let mine = &composition.models[&role.id];
        for other in &role.distinct_from {
            let forbidden: BTreeSet<String> = composition.models[other]
                .iter()
                .map(|model| model_family(model))
                .collect();
            for model in mine {
                let family = model_family(model);
                if forbidden.contains(&family) {
                    let mut error = AppError::new(
                        "code_team_family_forbidden",
                        "This model's family is one this seat never runs on: the verdict and the check author never share the builder's, the objection never the check author's.",
                    );
                    error.details = Some(serde_json::json!({
                        "composition": id,
                        "seat": role.id,
                        "model": model,
                        "family": family,
                        "sharedWith": other,
                    }));
                    return Err(error);
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "roles_tests.rs"]
mod tests;
