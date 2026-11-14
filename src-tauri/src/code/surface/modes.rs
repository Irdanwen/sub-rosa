//! Plan, Build and Auto (lot C2.5): when a run asks before it acts.
//!
//! - **Plan** reads only. The file tools may write one file, the run's plan
//!   (`.subrosa/plan.md` in its folder); every other write, every command
//!   and every piece of code is refused, with the reason. The person reads
//!   the plan and approves it, which switches the run to Build.
//! - **Build** is the code rules as they are (lot C3.1).
//! - **Auto** is refused until the action judge and the egress proxy exist
//!   (lot C8.1).
//!
//! The mode is kept on the run's row (`code_runs.mode`) and in memory for
//! the code service, which answers the plugin's question before the rules
//! do (`plan_gate`). A run read back after a restart is in the mode its row
//! says from the moment the window asks for it (Code mode's controls do as
//! soon as the chat is shown); until then it is in Build, the rules' mode.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::AppHandle;

use crate::domain::types::AppError;

/// The run's plan, relative to its folder.
pub const PLAN_FILE: &str = ".subrosa/plan.md";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Plan,
    Build,
    Auto,
}

impl Mode {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Plan => "plan",
            Self::Build => "build",
            Self::Auto => "auto",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Self {
        match value {
            "plan" => Self::Plan,
            "auto" => Self::Auto,
            _ => Self::Build,
        }
    }
}

static MODES: LazyLock<Mutex<HashMap<String, Mode>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// The run's mode as the service knows it (Build when it does not).
#[must_use]
pub fn mode_of(run_id: &str) -> Mode {
    MODES
        .lock()
        .ok()
        .and_then(|modes| modes.get(run_id).copied())
        .unwrap_or(Mode::Build)
}

pub fn remember(run_id: &str, mode: Mode) {
    if let Ok(mut modes) = MODES.lock() {
        modes.insert(run_id.to_string(), mode);
    }
}

/// `path` with `.` and `..` resolved by name; `None` when it climbs above
/// its root.
fn lexical(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for component in path.components() {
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

/// Whether `path` (absolute, as the file tools give it) is the run's plan.
#[must_use]
pub fn is_plan(path: &str, root: &Path) -> bool {
    let Some(path) = lexical(Path::new(path)) else {
        return false;
    };
    let plan = root.join(PLAN_FILE);
    if path == plan {
        return true;
    }
    // The folder may be named through a link (`/tmp` and `/private/tmp`).
    root.canonicalize()
        .map(|root| path == root.join(PLAN_FILE))
        .unwrap_or(false)
}

const READ_TOOLS: &[&str] = &["read_file", "search_files"];
const WRITE_TOOLS: &[&str] = &["write_file", "patch"];

/// The service's answer to a call of a run in Plan mode, before the rules
/// are asked; `None` lets the rules answer.
#[must_use]
pub fn plan_gate(mode: Mode, tool: &str, paths: &[String], root: Option<&Path>) -> Option<Value> {
    if mode != Mode::Plan || READ_TOOLS.contains(&tool) {
        return None;
    }
    if WRITE_TOOLS.contains(&tool) {
        if let Some(root) = root {
            if !paths.is_empty() && paths.iter().all(|path| is_plan(path, root)) {
                return None;
            }
        }
        return Some(refusal(
            "Plan mode reads only: the one file you may write is the plan, .subrosa/plan.md in the working folder. Write the plan there and stop; the person approves it to switch to Build.",
        ));
    }
    Some(refusal(
        "Plan mode reads only: no command or code runs. Read with read_file and search_files, write the plan to .subrosa/plan.md, and stop; the person approves it to switch to Build.",
    ))
}

fn refusal(message: &str) -> Value {
    json!({"tracked": true, "action": "deny", "rule_key": "plan_mode", "message": message})
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModeRequest {
    pub session_id: String,
    #[serde(default)]
    pub mode: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunMode {
    pub run_id: Option<String>,
    pub mode: Mode,
    /// The plan's path, absolute, when the run has a folder.
    pub plan_path: Option<String>,
}

async fn run_of(app: &AppHandle, session_id: &str) -> Result<Option<crate::code::runs::CodeRun>, AppError> {
    let pool = crate::commands::repositories(app).await?.pool.clone();
    crate::code::runs::latest_for_session(&pool, session_id).await
}

fn shown(run: Option<crate::code::runs::CodeRun>, mode: Mode) -> RunMode {
    RunMode {
        plan_path: run
            .as_ref()
            .map(|run| Path::new(&run.folder).join(PLAN_FILE).to_string_lossy().into_owned()),
        run_id: run.map(|run| run.id),
        mode,
    }
}

/// The chat's run mode, read from its row and told to the service.
#[tauri::command]
pub async fn code_run_mode(app: AppHandle, request: ModeRequest) -> Result<RunMode, AppError> {
    let run = run_of(&app, &request.session_id).await?;
    let mode = run.as_ref().map_or(Mode::Build, |run| Mode::parse(&run.mode));
    if let Some(run) = &run {
        remember(&run.id, mode);
    }
    Ok(shown(run, mode))
}

/// Switches the chat's run to Plan or Build. Auto is refused until lot C8.1.
#[tauri::command]
pub async fn code_run_set_mode(app: AppHandle, request: ModeRequest) -> Result<RunMode, AppError> {
    let mode = Mode::parse(request.mode.as_deref().unwrap_or("build"));
    if mode == Mode::Auto {
        return Err(AppError::new(
            "code_mode_auto_unavailable",
            "Auto needs an action judge and the egress proxy, which are not in this version.",
        ));
    }
    let Some(run) = run_of(&app, &request.session_id).await? else {
        return Err(AppError::new(
            "code_timeline_no_run",
            "This chat has no code run.",
        ));
    };
    let pool = crate::commands::repositories(&app).await?.pool.clone();
    crate::code::runs::set_mode(&pool, &run.id, mode.as_str()).await?;
    remember(&run.id, mode);
    Ok(shown(Some(run), mode))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        PathBuf::from("/work/project")
    }

    #[test]
    fn plan_mode_lets_reads_through_and_the_plan_be_written() {
        assert!(plan_gate(Mode::Plan, "read_file", &[], Some(&root())).is_none());
        assert!(plan_gate(Mode::Plan, "search_files", &[], Some(&root())).is_none());
        let plan = vec!["/work/project/.subrosa/plan.md".to_string()];
        assert!(plan_gate(Mode::Plan, "write_file", &plan, Some(&root())).is_none());
        assert!(plan_gate(Mode::Plan, "patch", &plan, Some(&root())).is_none());
    }

    #[test]
    fn plan_mode_refuses_every_other_write_and_every_command() {
        for paths in [
            vec!["/work/project/src/main.rs".to_string()],
            vec!["/work/project/.subrosa/plan.md".to_string(), "/work/project/a".to_string()],
            vec!["/work/project/.subrosa/../.subrosa/plan.md/../../x".to_string()],
            vec!["/work/project/.subrosa/plan.md.bak".to_string()],
            vec![],
        ] {
            let answer = plan_gate(Mode::Plan, "write_file", &paths, Some(&root())).unwrap();
            assert_eq!(answer["action"], "deny", "{paths:?}");
        }
        for tool in ["terminal", "execute_code", "process", "delegate_task"] {
            let answer = plan_gate(Mode::Plan, tool, &[], Some(&root())).unwrap();
            assert_eq!(answer["action"], "deny", "{tool}");
            assert!(answer["message"].as_str().unwrap().contains("Plan mode reads only"));
        }
        // No folder known: not even the plan.
        let plan = vec!["/work/project/.subrosa/plan.md".to_string()];
        assert!(plan_gate(Mode::Plan, "write_file", &plan, None).is_some());
    }

    #[test]
    fn a_plan_named_with_dots_that_lead_back_is_the_plan() {
        assert!(is_plan("/work/project/src/../.subrosa/./plan.md", &root()));
        assert!(!is_plan("/work/project/../project2/.subrosa/plan.md", &root()));
    }

    #[test]
    fn build_leaves_everything_to_the_rules_and_auto_is_unknown_until_set() {
        for tool in ["terminal", "write_file", "execute_code"] {
            assert!(plan_gate(Mode::Build, tool, &[], Some(&root())).is_none());
        }
        assert_eq!(mode_of("a-run-nobody-set"), Mode::Build);
        remember("a-run-in-plan", Mode::Plan);
        assert_eq!(mode_of("a-run-in-plan"), Mode::Plan);
        assert_eq!(Mode::parse("anything"), Mode::Build);
    }
}
