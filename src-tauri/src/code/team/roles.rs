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
//! - a family constraint naming an unknown role or the role itself, or one
//!   of the plan's three missing ([`REQUIRED_CONSTRAINTS`]);
//! - a composition missing a role, with the wrong number of seats, a model
//!   the family table does not place ([`family_of`]: unknown is refused,
//!   never guessed), or a model that breaks a constraint: the verdict and
//!   the check author are never on the builder's family, the objection
//!   never on the check author's.
//!
//!   And in the `confidential` composition, a candidate the frozen table of
//!   the operator's declarations ([`PRIVACY_TABLE`]) knows as not private:
//!   a fallback never lowers the confidentiality (audit of 2026-12-04, M1).
//!
//! A family shared between seats that no constraint forbids is allowed and
//! reported ([`Roster::reused_families`]), as `council::seats` does.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

use crate::domain::types::AppError;

/// The format of `roles.json` this app reads.
pub const VERSION: u32 = 1;
/// The shipped roles and compositions.
pub const SHIPPED: &str = include_str!("roles.json");
/// The longest model id a pin may name (text arriving over IPC).
pub const MAX_MODEL_CHARS: usize = 256;
/// The longest prompt block a role may carry.
pub const MAX_PROMPT_CHARS: usize = 4000;

/// The composition that never runs on a model the operator does not declare
/// private.
pub const CONFIDENTIAL: &str = "confidential";

/// What the operator declared of every text model on 2026-12-04 (its public
/// catalog: `privacy`, and whether the model is `optimizedForCode`). It is
/// the closest list of what a candidate of the shipped file is: the file is
/// refused when [`CONFIDENTIAL`] names a candidate this table knows as not
/// private, and a test holds every candidate of the file to it.
pub const PRIVACY_TABLE: &str = include_str!("privacy.json");

/// Whether what the operator declares of a model is private: `e2ee` or
/// `private`, nothing else and nothing unknown.
#[must_use]
pub fn declared_private(privacy: Option<&str>) -> bool {
    matches!(privacy, Some("e2ee" | "private"))
}

/// What the operator serves now: each text model's id and what it declares
/// of its privacy. Empty when the catalog could not be read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Catalog {
    served: BTreeMap<String, Option<String>>,
}

impl Catalog {
    #[must_use]
    pub fn new(models: impl IntoIterator<Item = (String, Option<String>)>) -> Self {
        Self {
            served: models.into_iter().collect(),
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.served.is_empty()
    }

    #[must_use]
    pub fn serves(&self, model: &str) -> bool {
        self.served.contains_key(model)
    }

    /// Whether the operator declares `model` private. A model it does not
    /// serve, or declares nothing of, is not.
    #[must_use]
    pub fn is_private(&self, model: &str) -> bool {
        declared_private(self.served.get(model).and_then(Option::as_deref))
    }

    /// What the operator declares of `model`.
    #[must_use]
    pub fn privacy_of(&self, model: &str) -> Option<&str> {
        self.served.get(model).and_then(Option::as_deref)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PrivacyEntry {
    privacy: String,
    code: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PrivacyFile {
    version: u32,
    #[serde(rename = "checkedAt")]
    _checked_at: String,
    #[serde(rename = "source")]
    _source: String,
    models: BTreeMap<String, PrivacyEntry>,
    /// The family table's models the catalog did not serve on `checkedAt`
    /// (`scripts/code-team-privacy.mjs` writes them).
    #[serde(rename = "notServed")]
    _not_served: Vec<String>,
}

static PRIVACY: LazyLock<BTreeMap<String, PrivacyEntry>> = LazyLock::new(|| {
    serde_json::from_str::<PrivacyFile>(PRIVACY_TABLE)
        .ok()
        .filter(|file| file.version == 1)
        .map(|file| file.models)
        .unwrap_or_default()
});

/// What the frozen table says the operator declares of `model`; `None` for a
/// model the table does not know.
#[must_use]
pub fn tabled_privacy(model: &str) -> Option<&'static str> {
    PRIVACY.get(model).map(|entry| entry.privacy.as_str())
}

/// Whether the frozen table says `model` is optimized for code; `None` for a
/// model it does not know.
#[must_use]
pub fn tabled_for_code(model: &str) -> Option<bool> {
    PRIVACY.get(model).map(|entry| entry.code)
}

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
    /// The first candidate of each seat, in order.
    pub models: BTreeMap<String, Vec<String>>,
    /// The candidates after the first, seat by seat, in the order they are
    /// tried: `roster` takes the first one the catalog serves that breaks no
    /// family constraint (audit of 2026-12-03: the operator withdrew two
    /// models the shipped teams were seated on). A seat the person pinned
    /// never falls back.
    #[serde(default)]
    pub fallbacks: BTreeMap<String, Vec<Vec<String>>>,
}

impl Composition {
    /// Every candidate of a role's seats, first ones and fallbacks.
    fn candidates_of(&self, role: &str) -> Vec<&String> {
        let mut out: Vec<&String> = self.models.get(role).into_iter().flatten().collect();
        out.extend(self.fallbacks.get(role).into_iter().flatten().flatten());
        out
    }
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

    /// Whether `model` on a seat of `role` would share a family with a seat
    /// its role is held apart from (as the seats stand now), or with a seat
    /// of a role held apart from it that the person pinned.
    fn clashes(
        &self,
        role: &str,
        model: &str,
        seats: &BTreeMap<String, Vec<String>>,
        pinned: &BTreeSet<(String, usize)>,
    ) -> bool {
        let Some(family) = family_of(model) else {
            return true;
        };
        let same = |other: &str, only_pinned: bool| -> bool {
            seats.get(other).is_some_and(|models| {
                models.iter().enumerate().any(|(index, seated)| {
                    (!only_pinned || pinned.contains(&(other.to_string(), index)))
                        && family_of(seated) == Some(family)
                })
            })
        };
        let mine = self
            .role(role)
            .is_some_and(|found| found.distinct_from.iter().any(|other| same(other, false)));
        let theirs = self.roles.iter().any(|other| {
            other.distinct_from.iter().any(|named| named == role) && same(&other.id, true)
        });
        mine || theirs
    }

    /// `composition`'s seats with `pins` applied, checked against every
    /// family constraint. `catalog` empty means it could not be read (a pin
    /// is then no more suspect than the shipped model).
    pub fn roster(
        &self,
        composition: &str,
        pins: &BTreeMap<String, String>,
        catalog: &Catalog,
    ) -> Result<Roster, AppError> {
        let confidential = composition == CONFIDENTIAL;
        let Some(found) = self.composition(composition) else {
            return Err(AppError::new(
                "code_team_composition_unknown",
                "There is no such team composition.",
            ));
        };
        let mut models = found.models.clone();
        let mut pinned: BTreeSet<(String, usize)> = BTreeSet::new();
        for (slot, model) in pins {
            let (role, index) = parse_slot(slot).ok_or_else(|| {
                AppError::new(
                    "code_team_seat_unknown",
                    "There is no such seat in this composition.",
                )
            })?;
            let seats = models.get_mut(role).ok_or_else(|| {
                AppError::new(
                    "code_team_seat_unknown",
                    "There is no such seat in this composition.",
                )
            })?;
            // One name per seat: `lead`, `verdict_2`, never `lead_1`.
            if slot_name(role, index, seats.len()) != *slot {
                return Err(AppError::new(
                    "code_team_seat_unknown",
                    "There is no such seat in this composition.",
                ));
            }
            let seat = seats.get_mut(index).ok_or_else(|| {
                AppError::new(
                    "code_team_seat_unknown",
                    "There is no such seat in this composition.",
                )
            })?;
            seat.clone_from(model);
            pinned.insert((role.to_string(), index));
        }
        // An unpinned seat takes the first candidate the catalog serves that
        // breaks no family constraint; where none does it keeps its first
        // candidate, and the check below refuses it by name. A pin is never
        // replaced: a pinned model the catalog no longer serves is refused.
        if !catalog.is_empty() {
            for role in ROLE_IDS {
                let Some(count) = found.models.get(*role).map(Vec::len) else {
                    continue;
                };
                for index in 0..count {
                    if pinned.contains(&((*role).to_string(), index)) {
                        continue;
                    }
                    let first = &found.models[*role][index];
                    let later = found
                        .fallbacks
                        .get(*role)
                        .and_then(|seats| seats.get(index))
                        .into_iter()
                        .flatten();
                    // The first candidate is the shipped choice: where it is
                    // served it stays, and a pin that shares its family is
                    // refused below, as it always was. A fallback that would
                    // share a forbidden family is skipped.
                    // In the confidential composition a candidate the operator
                    // does not declare private is passed over, the first one
                    // included: a fallback never lowers the confidentiality.
                    let chosen = std::iter::once(first)
                        .chain(later)
                        .enumerate()
                        .find(|(position, model)| {
                            catalog.serves(model)
                                && (!confidential || catalog.is_private(model))
                                && (*position == 0 || !self.clashes(role, model, &models, &pinned))
                        })
                        .map(|(_, model)| model.clone());
                    if let Some(model) = chosen {
                        if let Some(seat) =
                            models.get_mut(*role).and_then(|seats| seats.get_mut(index))
                        {
                            *seat = model;
                        }
                    }
                }
            }
        }
        let candidate = Composition {
            id: found.id.clone(),
            models,
            // The seats as chosen: the check below judges what will run.
            fallbacks: BTreeMap::new(),
        };
        check_composition(self, &candidate)?;
        if !catalog.is_empty() {
            for (role, seats) in &candidate.models {
                for (index, model) in seats.iter().enumerate() {
                    // A seat whose served candidates are none private says so,
                    // even when its first candidate is not served at all.
                    let only_not_private = || {
                        found
                            .models
                            .get(role)
                            .and_then(|firsts| firsts.get(index))
                            .into_iter()
                            .chain(
                                found
                                    .fallbacks
                                    .get(role)
                                    .and_then(|lists| lists.get(index))
                                    .into_iter()
                                    .flatten(),
                            )
                            .any(|name| catalog.serves(name) && !catalog.is_private(name))
                    };
                    let reason = if !catalog.serves(model) {
                        if confidential
                            && !pinned.contains(&(role.clone(), index))
                            && only_not_private()
                        {
                            Some("not_private")
                        } else {
                            Some("not_served")
                        }
                    } else if confidential && !catalog.is_private(model) {
                        Some("not_private")
                    } else {
                        None
                    };
                    if let Some(reason) = reason {
                        let mut error = if reason == "not_private" {
                            AppError::new(
                                "code_team_model_unavailable",
                                "No model the operator declares private is served for this seat, and this team is confidential.",
                            )
                        } else {
                            AppError::new(
                                "code_team_model_unavailable",
                                "This seat's model is not in the catalog any more.",
                            )
                        };
                        error.details = Some(serde_json::json!({
                            "role": role,
                            "model": model,
                            "reason": reason,
                        }));
                        return Err(error);
                    }
                }
            }
        }
        let mut roster = Roster::of(candidate);
        // A seat that runs a fallback says which model it stands in for.
        for seat in &mut roster.seats {
            let Some((role, index)) = parse_slot(&seat.slot) else {
                continue;
            };
            if pinned.contains(&(role.to_string(), index)) {
                continue;
            }
            if let Some(first) = found.models.get(role).and_then(|seats| seats.get(index)) {
                if *first != seat.model {
                    seat.planned = Some(first.clone());
                    // Served but not declared private: the confidentiality, not the
                    // catalog, is why the first model stands down.
                    seat.planned_reason =
                        Some(if catalog.serves(first) && !catalog.is_private(first) {
                            "not_private"
                        } else {
                            "not_served"
                        });
                }
            }
        }
        Ok(roster)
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
    /// The model the shipped file seats first, when this seat runs another
    /// one because the operator no longer serves (or no longer declares
    /// private) the first: the surface says it, with both names (audit of
    /// 2026-12-04, B5). `None` for a seat on its first candidate, and for a
    /// pinned one, which is never replaced.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub planned: Option<String>,
    /// Why: `not_served` (the operator no longer serves the first model) or
    /// `not_private` (it still serves it, but no longer declares it private,
    /// and this team is confidential). Present exactly when `planned` is
    /// (audit of 2026-12-04, B12).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub planned_reason: Option<&'static str>,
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
                    family: family_of(model).unwrap_or(UNKNOWN_FAMILY).to_string(),
                    planned: None,
                    planned_reason: None,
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

    /// The roster a loop froze: one seat per `(role, model)` (lot C7.6,
    /// pass 2: a run made in the app binds its session by it). The families
    /// are read from the table, never guessed.
    #[must_use]
    pub fn frozen(composition: &str, seats: &[(String, String)]) -> Self {
        let seats: Vec<Seat> = seats
            .iter()
            .map(|(role, model)| Seat {
                slot: role.clone(),
                role: role.clone(),
                model: model.clone(),
                family: family_of(model).unwrap_or(UNKNOWN_FAMILY).to_string(),
                planned: None,
                planned_reason: None,
            })
            .collect();
        Self {
            composition: composition.to_string(),
            seats,
            reused_families: Vec::new(),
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

/// The model families, by the weights a model runs on: a closed table of
/// every text model the catalog serves (`families.json`), one family per
/// id, and a fine-tune in its base model's family (Hermes 3 is a Llama,
/// Venice Uncensored a Mistral Small, Aion and the abliterated GLM tunes
/// GLMs). Where the lineage is close (one lab's open and closed models) it
/// merges rather than splits, the safe direction for a constraint. A test
/// fails the build when the frozen catalog holds a text model it does not
/// place.
pub const FAMILIES: &str = include_str!("families.json");
/// What a seat's family reads as when its model has none (never seated:
/// [`check_composition`] refuses it first).
pub const UNKNOWN_FAMILY: &str = "unknown";

static FAMILY_TABLE: LazyLock<Result<HashMap<String, String>, String>> =
    LazyLock::new(|| family_table(FAMILIES));

/// The table in `text`: refused when an id sits in two families.
pub fn family_table(text: &str) -> Result<HashMap<String, String>, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct File {
        version: u32,
        families: BTreeMap<String, Vec<String>>,
    }
    let file: File = serde_json::from_str(text).map_err(|error| error.to_string())?;
    if file.version != 1 {
        return Err(format!("format {}", file.version));
    }
    let mut table = HashMap::new();
    for (family, ids) in file.families {
        for id in ids {
            if let Some(before) = table.insert(id.clone(), family.clone()) {
                return Err(format!("{id} is in {before} and {family}"));
            }
        }
    }
    Ok(table)
}

/// The family of the weights `model` runs on, from the table: the id as
/// the catalog writes it, or the last part of a name a provider prefixed
/// (`provider/id`). `None` for any other text: unknown, never guessed.
#[must_use]
pub fn family_of(model: &str) -> Option<&'static str> {
    let table = FAMILY_TABLE.as_ref().ok()?;
    let model = model.trim();
    table
        .get(model)
        .or_else(|| model.rsplit_once('/').and_then(|(_, id)| table.get(id)))
        .map(String::as_str)
}

/// The family constraints of the plan the file must carry (it may add
/// others): the verdict and the check author never on the builder's
/// family, the objection never on the check author's.
pub const REQUIRED_CONSTRAINTS: &[(&str, &str)] = &[
    ("verdict", "builder"),
    ("check_author", "builder"),
    ("objection", "check_author"),
];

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
    for (role, other) in REQUIRED_CONSTRAINTS {
        let holds = roles
            .role(role)
            .is_some_and(|found| found.distinct_from.iter().any(|named| named == other));
        if !holds {
            return Err(refused(format!(
                "The {role} role must never run on the {other}'s family."
            )));
        }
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
        check_confidentiality(composition)?;
    }
    Ok(())
}

/// The confidential composition never names, first candidate or fallback, a
/// model the frozen table knows the operator does not declare private. A
/// model the table does not know passes here: the run holds it to the live
/// catalog (the roster, the executor and the verdict seats).
fn check_confidentiality(composition: &Composition) -> Result<(), AppError> {
    if composition.id != CONFIDENTIAL {
        return Ok(());
    }
    for role in ROLE_IDS {
        for model in composition.candidates_of(role) {
            if tabled_privacy(model).is_some_and(|privacy| !declared_private(Some(privacy))) {
                let mut error = AppError::new(
                    "code_team_roles_invalid",
                    "The confidential team names a model the operator does not declare private: no fallback may lower the confidentiality.",
                );
                error.details = Some(serde_json::json!({
                    "composition": composition.id,
                    "seat": role,
                    "model": model,
                }));
                return Err(error);
            }
        }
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
    if composition.models.len() != ROLE_IDS.len()
        || composition
            .fallbacks
            .keys()
            .any(|role| !ROLE_IDS.contains(&role.as_str()))
    {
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
        let fallbacks = composition.fallbacks.get(&role.id);
        if fallbacks.is_some_and(|seats| seats.len() != role.seats) {
            return Err(refused(format!(
                "The {id} composition's fallbacks of the {} role must name each of its seats.",
                role.id
            )));
        }
        for model in composition.candidates_of(&role.id) {
            check_model(model)?;
            if family_of(model).is_none() {
                let mut error = AppError::new(
                    "code_team_model_unknown",
                    "Sub Rosa does not know which weights this model runs on, so no team seat may run on it.",
                );
                error.details = Some(serde_json::json!({"role": role.id, "model": model}));
                return Err(error);
            }
        }
    }
    for role in &roles.roles {
        let mine = composition.candidates_of(&role.id);
        for other in &role.distinct_from {
            let forbidden: BTreeSet<&str> = composition
                .candidates_of(other)
                .into_iter()
                .filter_map(|model| family_of(model))
                .collect();
            for model in &mine {
                let family = family_of(model).unwrap_or(UNKNOWN_FAMILY);
                if forbidden.contains(family) {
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
#[path = "roles_pass5_tests.rs"]
mod pass5_tests;
#[cfg(test)]
#[path = "roles_tests.rs"]
mod tests;
