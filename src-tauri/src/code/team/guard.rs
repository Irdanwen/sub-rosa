//! Each team session's role, applied at every `pre_tool_call` (lot C7.1).
//!
//! The runtime's toolsets are global to its process, so a role cannot be
//! a toolset: it is applied per session, on the `session_id` the runtime
//! hands the `subrosa_code` plugin's one `pre_tool_call`. The plugin asks
//! the code service (`/rules/decide`) about every call, and the service
//! asks [`judge`] first, before the run's mode and the code rules: a role
//! only removes, the rules then judge what is left as they always do.
//!
//! Where a role is read: in this process, from what the app bound when it
//! created the session ([`bind`]: the session id the gateway answered, the
//! spawn whose token the app handed to that runtime, the role, the model
//! fixed at `session.create`). Never from the call's arguments, the
//! runtime's environment, a file of the jail, or a session's lineage
//! (`state.db` is the jail's to write): those are read only to RESTRICT.
//!
//! [`standing`], a closed list:
//! - a session bound here, asking through the token of the spawn it was
//!   bound on: its role;
//! - a session bound here asking through any other token: the strictest
//!   role;
//! - a session not bound, asking through a team spawn's token, or followed
//!   (by itself or through its lineage) by a team run: the strictest role;
//! - anything else: no team, the call is judged as before (Solo).
//!
//! The strictest role is what every role allows, judged in Plan: no tool
//! at all while the council seats hold none. Every refusal is logged and
//! kept in a bounded journal ([`refusals`]).

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use serde::Serialize;
use serde_json::{json, Value};

use super::roles::{Role, RoleMode, Roles, Roster};
use crate::council::seats::model_family;
use crate::domain::types::AppError;

/// Set by the app on a team runtime's command (never read for a role): a
/// plugin that could not read its coordinates refuses every call there.
pub const TEAM_ENV: &str = "SUBROSA_CODE_TEAM";
/// The refusals the journal keeps.
pub const MAX_REFUSALS: usize = 256;
/// The bound a session or spawn id is held to.
const MAX_ID: usize = 256;

/// What the app bound to a session when it created it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Binding {
    pub role: String,
    pub run_id: String,
    pub spawn: String,
    pub model: String,
}

/// One refusal, as the journal keeps it (no argument of the call).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Refusal {
    pub session: String,
    pub role: String,
    pub tool: String,
    pub reason: String,
}

#[derive(Default)]
struct Team {
    bindings: HashMap<String, Binding>,
    spawns: HashSet<String>,
    runs: HashSet<String>,
    refusals: VecDeque<Refusal>,
}

static TEAM: LazyLock<Mutex<Team>> = LazyLock::new(|| Mutex::new(Team::default()));
static ROLES: LazyLock<Result<Roles, AppError>> = LazyLock::new(Roles::shipped);

fn team() -> MutexGuard<'static, Team> {
    TEAM.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The shipped roles, validated once.
pub fn roles() -> Result<&'static Roles, AppError> {
    ROLES.as_ref().map_err(Clone::clone)
}

fn id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_ID && !id.chars().any(char::is_control)
}

/// Marks the runtime `command` will start (prepared by
/// `code::service::apply_env`) as a team runtime: every session of it
/// without a role gets the strictest. Returns its spawn.
pub fn mark_team_command(command: &mut std::process::Command) -> Option<String> {
    let spawn = crate::code::service::spawn_of_command(command)?;
    command.env(TEAM_ENV, "1");
    mark_spawn(&spawn);
    Some(spawn)
}

/// Marks `spawn` as a team runtime's.
pub fn mark_spawn(spawn: &str) {
    if id_ok(spawn) {
        team().spawns.insert(spawn.to_string());
    }
}

/// Marks `run_id` as a team's run: a session it follows, its own or
/// through its lineage, without a role gets the strictest.
pub fn mark_run(run_id: &str) {
    if id_ok(run_id) {
        team().runs.insert(run_id.to_string());
    }
}

/// The parameters of the `session.create` that opens `role`'s session:
/// the model is the roster's, fixed there and never switched afterwards.
pub fn session_create_params(
    roster: &Roster,
    role: &str,
    title: &str,
    cwd: &Path,
) -> Result<Value, AppError> {
    let session_role = roles()?
        .role(role)
        .filter(|found| found.session)
        .ok_or_else(|| {
            AppError::new(
                "code_team_role_unknown",
                format!("{role} is not a session role."),
            )
        })?;
    let model = roster.model_of(&session_role.id).ok_or_else(|| {
        AppError::new(
            "code_team_role_unknown",
            format!("The roster has no {role} seat."),
        )
    })?;
    Ok(json!({
        "title": title,
        "cols": 96,
        "model": model,
        "cwd": cwd.to_string_lossy(),
    }))
}

/// Binds `session` (the stored id `session.create` answered) to `role` in
/// `run_id`, served by `spawn`, on the roster's model for that role. A
/// session keeps the role it was given: binding it again to anything else
/// is refused.
pub fn bind(
    spawn: &str,
    session: &str,
    role: &str,
    run_id: &str,
    roster: &Roster,
) -> Result<Binding, AppError> {
    let roles = roles()?;
    let Some(found) = roles.role(role).filter(|found| found.session) else {
        return Err(AppError::new(
            "code_team_role_unknown",
            format!("{role} is not a session role."),
        ));
    };
    if !id_ok(spawn) || !id_ok(session) || !id_ok(run_id) {
        return Err(AppError::new(
            "code_team_bind_invalid",
            "A team session needs its spawn, its id and its run.",
        ));
    }
    let Some(model) = roster.model_of(&found.id) else {
        return Err(AppError::new(
            "code_team_role_unknown",
            format!("The roster has no {role} seat."),
        ));
    };
    let binding = Binding {
        role: found.id.clone(),
        run_id: run_id.to_string(),
        spawn: spawn.to_string(),
        model: model.to_string(),
    };
    let mut team = team();
    if let Some(existing) = team.bindings.get(session) {
        if *existing == binding {
            return Ok(binding);
        }
        return Err(AppError::new(
            "code_team_session_bound",
            "This session already has a role in a team; a role is fixed when its session is created.",
        ));
    }
    team.bindings.insert(session.to_string(), binding.clone());
    team.spawns.insert(spawn.to_string());
    team.runs.insert(run_id.to_string());
    Ok(binding)
}

/// The team of `run_id` ends: its sessions' roles are forgotten, and the
/// run is no team's any more. A spawn stays a team's while it lives.
pub fn forget_run(run_id: &str) {
    let mut team = team();
    team.bindings.retain(|_, binding| binding.run_id != run_id);
    team.runs.remove(run_id);
}

/// What a session is in a team.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Standing {
    /// No team: judged as before.
    Solo,
    /// The role the app bound.
    Bound(Binding),
    /// A team's session the app did not bind (or asking through another
    /// runtime's token): the strictest role.
    Strictest,
}

impl Standing {
    #[must_use]
    pub fn is_team(&self) -> bool {
        !matches!(self, Self::Solo)
    }

    /// The run a bound session belongs to.
    #[must_use]
    pub fn run_id(&self) -> Option<&str> {
        match self {
            Self::Bound(binding) => Some(&binding.run_id),
            _ => None,
        }
    }
}

/// `session`'s standing, asked through the token of `caller` (`None`: the
/// service's own token, or none), with `runs` the runs that follow it, by
/// its own id or through its lineage.
#[must_use]
pub fn standing(caller: Option<&str>, session: &str, runs: &[String]) -> Standing {
    let team = team();
    if let Some(binding) = team.bindings.get(session) {
        return if caller == Some(binding.spawn.as_str()) {
            Standing::Bound(binding.clone())
        } else {
            Standing::Strictest
        };
    }
    let team_spawn = caller.is_some_and(|spawn| team.spawns.contains(spawn));
    let team_run = runs.iter().any(|run| team.runs.contains(run));
    if team_spawn || team_run {
        Standing::Strictest
    } else {
        Standing::Solo
    }
}

fn remember(session: &str, role: &str, tool: &str, reason: &str) {
    tracing::warn!(
        session,
        role,
        tool,
        reason,
        "code team: a call refused by its role"
    );
    let mut team = team();
    if team.refusals.len() >= MAX_REFUSALS {
        team.refusals.pop_front();
    }
    team.refusals.push_back(Refusal {
        session: session.to_string(),
        role: role.to_string(),
        tool: tool.to_string(),
        reason: reason.to_string(),
    });
}

/// The refusals kept, oldest first.
#[must_use]
pub fn refusals() -> Vec<Refusal> {
    team().refusals.iter().cloned().collect()
}

fn mode_str(mode: RoleMode) -> &'static str {
    match mode {
        RoleMode::Plan => "plan",
        RoleMode::Build => "build",
    }
}

fn refusal(role: &Role, message: String) -> Value {
    json!({
        "tracked": true,
        "action": "deny",
        "mode": mode_str(role.mode),
        "reason": "role",
        "role": role.id,
        "message": message,
    })
}

/// The refusal of a call by its role, or `None` to let the run's mode and
/// the code rules judge it. `root` is the run's folder, where the lead's
/// plan is, as the app knows it.
#[must_use]
pub fn judge(
    standing: &Standing,
    ask: &crate::code::rules::Ask,
    root: Option<&Path>,
) -> Option<Value> {
    let session = ask.session_id.as_str();
    let tool = ask.tool_name.as_str();
    let roles = match (standing, roles()) {
        (Standing::Solo, _) => return None,
        (_, Ok(roles)) => roles,
        (_, Err(_)) => {
            remember(session, super::roles::STRICTEST, tool, "roles_unreadable");
            return Some(json!({
                "tracked": true,
                "action": "deny",
                "mode": "plan",
                "reason": "role",
                "message": "Sub Rosa could not read this team's roles, so this call does not run.",
            }));
        }
    };
    let role = match standing {
        Standing::Bound(binding) => roles
            .role(&binding.role)
            .cloned()
            .unwrap_or_else(|| roles.strictest()),
        _ => roles.strictest(),
    };
    if !role.allows(tool) {
        remember(session, &role.id, tool, "tool");
        let message = if role.tools.is_empty() {
            "This session has no role in Sub Rosa's team, so it may call no tool. Answer without tools.".to_string()
        } else {
            format!(
                "Your role in this team ({}) may call only: {}. Do it with those, or say what you could not do.",
                role.id,
                role.tools.join(", ")
            )
        };
        return Some(refusal(&role, message));
    }
    if let Standing::Bound(binding) = standing {
        if let Some(model) = ask
            .model
            .as_deref()
            .map(str::trim)
            .filter(|model| !model.is_empty())
        {
            if model_family(model) != model_family(&binding.model) {
                remember(session, &role.id, tool, "model");
                return Some(refusal(
                    &role,
                    format!(
                        "This session's role ({}) runs on {}, fixed when the session was created; it now answers on {model}, so this call does not run.",
                        role.id, binding.model
                    ),
                ));
            }
        }
    }
    if role.mode == RoleMode::Plan {
        let call = crate::code::surface::modes::PlanCall {
            tool,
            paths: &ask.paths,
            patch_mode: ask.patch_mode.as_deref(),
        };
        if let Some(mut refused) = crate::code::surface::modes::plan_gate(
            crate::code::surface::modes::Mode::Plan,
            &call,
            root,
        ) {
            remember(session, &role.id, tool, "plan");
            refused["mode"] = json!("plan");
            refused["role"] = json!(role.id);
            refused["reason"] = json!("role");
            refused["tracked"] = json!(true);
            return Some(refused);
        }
    }
    None
}

/// A team session no run follows: every call refused (its rules could not
/// be judged).
#[must_use]
pub fn unfollowed(standing: &Standing, ask: &crate::code::rules::Ask) -> Option<Value> {
    if !standing.is_team() {
        return None;
    }
    remember(&ask.session_id, "", &ask.tool_name, "unfollowed");
    Some(json!({
        "tracked": true,
        "action": "deny",
        "mode": "plan",
        "reason": "role",
        "message": "This team session is not followed by its run, so this call does not run.",
    }))
}

#[cfg(test)]
#[path = "guard_tests.rs"]
mod tests;
