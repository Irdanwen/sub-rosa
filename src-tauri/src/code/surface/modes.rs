//! Plan, Build and Auto (lot C2.5): when a run asks before it acts.
//!
//! - **Plan** reads only. The file tools may write one file, the run's plan
//!   (`.subrosa/plan.md` in its folder); every other write, every command
//!   and every piece of code is refused, with the reason. The person reads
//!   the plan and approves it, which switches the run to Build.
//! - **Build** is the code rules as they are (lot C3.1).
//! - **Auto** is Build's rules, with a judge in the person's place for what
//!   they leave to the person (lot C8.1, ADR-0141, `code::auto`). It is
//!   offered only with the run's egress proxy, a sandbox, a trusted project
//!   and a key; whatever stops holding during the run hands its questions
//!   back to the person.
//!
//! The mode is kept on the run's row (`code_runs.mode`) and in memory for
//! the code service, which answers the plugin's question before the rules
//! do (`plan_gate`). The memory is filled from the row whenever a run is
//! created or followed again (`runs::create`, `commands::ensure_live`), so
//! a run in Plan stays in Plan across a restart. What the memory does not
//! know, or cannot read, is Plan: the strictest mode, never Build.
//!
//! Plan's tools are a closed list: the reads, `write_file` on the plan, and
//! `patch` replacing text in the plan alone. Every other tool is refused,
//! whatever the plugin calls it (`mode_only` questions). The plan is the
//! plan only by its real path: no link in the way, neither the file nor its
//! folder.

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

    /// A mode as written; anything else is Plan, the strictest.
    #[must_use]
    pub fn parse(value: &str) -> Self {
        match value {
            "build" => Self::Build,
            "auto" => Self::Auto,
            _ => Self::Plan,
        }
    }
}

static MODES: LazyLock<Mutex<HashMap<String, Mode>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// The run's mode as the service knows it; Plan when it does not, or when
/// its memory cannot be read.
#[must_use]
pub fn mode_of(run_id: &str) -> Mode {
    match MODES.lock() {
        Ok(modes) => modes.get(run_id).copied().unwrap_or(Mode::Plan),
        Err(_) => Mode::Plan,
    }
}

/// Tests only: a run registered without a row gets `mode` unless a test
/// set one.
#[cfg(test)]
pub fn remember_if_unknown(run_id: &str, mode: Mode) {
    if let Ok(mut modes) = MODES.lock() {
        modes.entry(run_id.to_string()).or_insert(mode);
    }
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

/// Whether `path` (absolute, as the file tools give it) is the run's plan,
/// by its real path: the folder canonical, `.subrosa` a real folder or not
/// there yet, `plan.md` a plain file or not there yet, never a link.
#[must_use]
pub fn is_plan(path: &str, root: &Path) -> bool {
    let Ok(root) = root.canonicalize() else {
        return false;
    };
    let folder = root.join(".subrosa");
    let plan = root.join(PLAN_FILE);
    match std::fs::symlink_metadata(&folder) {
        Ok(meta) if !meta.file_type().is_dir() => return false,
        Ok(_) | Err(_) => {}
    }
    match std::fs::symlink_metadata(&plan) {
        Ok(meta) if !meta.file_type().is_file() => return false,
        Ok(_) | Err(_) => {}
    }
    let Some(asked) = lexical(Path::new(path)) else {
        return false;
    };
    // The path as asked, its parent made real when it exists (the folder
    // may be named through a link of the system, `/tmp`).
    let real = match (asked.parent(), asked.file_name()) {
        (Some(parent), Some(name)) => match parent.canonicalize() {
            Ok(parent) => parent.join(name),
            Err(_) => asked.clone(),
        },
        _ => return false,
    };
    real == plan
}

/// The reads Plan lets the rules judge.
const READ_TOOLS: &[&str] = &["read_file", "search_files"];

/// The tools Plan lets run that no rule speaks about, a closed and exact
/// list (audit P2, M-4): none writes the folder or runs a program.
/// - `clarify`: a question to the person, the tool of a plan;
/// - `todo`: the run's todo list, kept by the runtime;
/// - `web_search`: a search, under the egress rules;
/// - the code MCP's reads: its symbols and structural search (never its
///   rewrites, which change files);
/// - `ask_oracle`: advice from a stronger model (lot C8.6, second pass). It
///   writes nothing and spends from the run's own budget, under the same
///   floor and the same hold as in Build, so planning is where it is most
///   useful (ADR-0149, addendum).
pub const PLAN_READ_ONLY_TOOLS: &[&str] = &[
    "mcp__subrosa_code__ask_oracle",
    "clarify",
    "todo",
    "web_search",
    "mcp__subrosa_code__symbols",
    "mcp__subrosa_code__find_symbol",
    "mcp__subrosa_code__structural_search",
];

/// Whether `tool` only reads: the file reads and Plan's read-only tools.
/// What a run held by a phone instruction may still call (lot C6.3).
#[must_use]
pub fn reads_only(tool: &str) -> bool {
    // A run held by a phone instruction changes nothing, and spends nothing
    // either: the oracle, which Plan allows, waits for the person's answer.
    tool != crate::code::router::window::TOOL
        && (READ_TOOLS.contains(&tool) || PLAN_READ_ONLY_TOOLS.contains(&tool))
}

/// What a call of Plan asks, as the plugin read it.
pub struct PlanCall<'a> {
    pub tool: &'a str,
    pub paths: &'a [String],
    /// `patch`: `replace` or `patch` (V4A); `None` when the plugin did not say.
    pub patch_mode: Option<&'a str>,
}

/// The service's answer to a call of a run in Plan, before the rules are
/// asked; `None` lets the rules answer (Build and Auto: the rules judge,
/// and in Auto the judge answers what they leave to the person).
/// A closed list: the reads, `write_file` on the plan, `patch` replacing
/// text in the plan; everything else is refused.
#[must_use]
pub fn plan_gate(mode: Mode, call: &PlanCall<'_>, root: Option<&Path>) -> Option<Value> {
    if mode != Mode::Plan
        || READ_TOOLS.contains(&call.tool)
        || PLAN_READ_ONLY_TOOLS.contains(&call.tool)
    {
        return None;
    }
    let on_the_plan = || match (root, call.paths) {
        (Some(root), [only]) => is_plan(only, root),
        _ => false,
    };
    let allowed = match call.tool {
        "write_file" => on_the_plan(),
        "patch" => call.patch_mode == Some("replace") && on_the_plan(),
        _ => false,
    };
    if allowed {
        return None;
    }
    if call.tool == "write_file" || call.tool == "patch" {
        return Some(refusal(
            "Plan mode reads only: the one file you may write is the plan, .subrosa/plan.md in the working folder, with write_file or a patch that replaces text in it. Write the plan there and stop; the person approves it to switch to Build.",
        ));
    }
    Some(refusal(
        "Plan mode reads only: no command or code runs. Read with read_file and search_files, write the plan to .subrosa/plan.md, and stop; the person approves it to switch to Build. You may ask the oracle for advice on the plan: it writes nothing and counts to this run's budget.",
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
    /// With Auto: the person chose to have the app break the run's hard
    /// links to its checks first (pass 2, D3), on the button that offers it.
    #[serde(default)]
    pub break_links: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunMode {
    pub run_id: Option<String>,
    pub mode: Mode,
    /// The plan's path, absolute, when the run has a folder.
    pub plan_path: Option<String>,
    /// Whether Auto may be on, and what it decided (lot C8.1).
    pub auto: Option<crate::code::auto::AutoStatus>,
}

/// The plan's text and its print (sha-256), read without following a link,
/// and only when the plan is the plan by its real path.
pub fn read_plan(root: &Path) -> Result<Option<(String, String)>, AppError> {
    let plan = root.join(PLAN_FILE);
    if !is_plan(&plan.to_string_lossy(), root) {
        return Err(AppError::new(
            "code_plan_refused",
            "The plan is not a plain file of the working folder.",
        ));
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let file = match options.open(&plan) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(AppError::new("code_plan_failed", error.to_string())),
    };
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(file, 1024 * 1024), &mut bytes)
        .map_err(|error| AppError::new("code_plan_failed", error.to_string()))?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    Ok(Some((print_of(&bytes), text)))
}

/// The print a plan is approved by.
#[must_use]
pub fn print_of(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanRead {
    pub text: Option<String>,
    pub print: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanRequest {
    pub session_id: String,
    #[serde(default)]
    pub print: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanApproved {
    pub mode: RunMode,
    /// The plan approved, as it was read: the run's todo.
    pub text: String,
}

async fn run_folder(
    app: &AppHandle,
    session_id: &str,
) -> Result<(crate::code::runs::CodeRun, PathBuf), AppError> {
    let Some(run) = run_of(app, session_id).await? else {
        return Err(AppError::new(
            "code_timeline_no_run",
            "This chat has no code run.",
        ));
    };
    let validated = crate::hermes_working_dir::validate_working_dir(app, &run.folder)?;
    Ok((run, validated.path))
}

async fn read_in(folder: PathBuf) -> Result<Option<(String, String)>, AppError> {
    tokio::task::spawn_blocking(move || read_plan(&folder))
        .await
        .map_err(|error| AppError::new("code_plan_failed", error.to_string()))?
}

/// The run's plan as it is now, with its print.
#[tauri::command]
pub async fn code_plan_read(app: AppHandle, request: PlanRequest) -> Result<PlanRead, AppError> {
    let (_, folder) = run_folder(&app, &request.session_id).await?;
    Ok(match read_in(folder).await? {
        Some((print, text)) => PlanRead {
            text: Some(text),
            print: Some(print),
        },
        None => PlanRead {
            text: None,
            print: None,
        },
    })
}

/// Approves the plan the person read (by its print) and switches the run
/// to Build. Refused when the plan changed since it was shown, so the
/// person reads the new one first (audit P2, M-4).
#[tauri::command]
pub async fn code_plan_approve(
    app: AppHandle,
    request: PlanRequest,
) -> Result<PlanApproved, AppError> {
    let (run, folder) = run_folder(&app, &request.session_id).await?;
    let Some((print, text)) = read_in(folder).await? else {
        return Err(AppError::new(
            "code_plan_missing",
            "There is no plan to approve yet.",
        ));
    };
    approvable(request.print.as_deref(), &print)?;
    let pool = crate::commands::repositories(&app).await?.pool.clone();
    crate::code::runs::set_mode(&pool, &run.id, Mode::Build.as_str()).await?;
    remember(&run.id, Mode::Build);
    Ok(PlanApproved {
        mode: shown(Some(run), Mode::Build),
        text,
    })
}

/// Whether the plan read with `shown` is the plan now (`now`): approved
/// only then, a missing print never.
pub fn approvable(shown: Option<&str>, now: &str) -> Result<(), AppError> {
    if shown != Some(now) {
        return Err(AppError::new(
            "code_plan_changed",
            "The plan changed since you read it. Read the new one, then approve it.",
        ));
    }
    Ok(())
}

async fn run_of(
    app: &AppHandle,
    session_id: &str,
) -> Result<Option<crate::code::runs::CodeRun>, AppError> {
    let pool = crate::commands::repositories(app).await?.pool.clone();
    let run = crate::code::runs::latest_for_session(&pool, session_id).await?;
    if let Some(run) = &run {
        // A run of a meeting the app restarted on: its prints from the row
        // before the card reads it, so it says the spec is lost only when
        // the row has none (lot C8.4, fourth pass, b9).
        crate::code::meeting::spec_prints_again(&pool, &run.id, session_id).await;
    }
    Ok(run)
}

fn shown(run: Option<crate::code::runs::CodeRun>, mode: Mode) -> RunMode {
    RunMode {
        auto: run.as_ref().map(|run| {
            crate::code::auto::judge::install_app();
            crate::code::auto::status(&run.id, Some(Path::new(&run.folder)))
        }),
        plan_path: run.as_ref().map(|run| {
            Path::new(&run.folder)
                .join(PLAN_FILE)
                .to_string_lossy()
                .into_owned()
        }),
        run_id: run.map(|run| run.id),
        mode,
    }
}

/// The chat's run mode, read from its row and told to the service.
#[tauri::command]
pub async fn code_run_mode(app: AppHandle, request: ModeRequest) -> Result<RunMode, AppError> {
    let run = run_of(&app, &request.session_id).await?;
    // The code wiki's tool answers the agent of this app's runs, each
    // question charged to the run of the session that asks (lot C8.3).
    if let Ok(dir) = crate::app_paths::app_data_dir(&app) {
        crate::code::wiki::install_app(&dir);
    }
    let mode = run
        .as_ref()
        .map_or(Mode::Build, |run| Mode::parse(&run.mode));
    if let Some(run) = &run {
        remember(&run.id, mode);
    }
    Ok(shown(run, mode))
}

/// What the person typed in the window's composer for the chat's run, sent
/// just before the window submits it (pass 2, D1): the auto mode's record
/// of the person's words, which only the window makes (the agent cannot
/// call a command of the app).
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaidRequest {
    pub session_id: String,
    /// What the window submits for the turn (what the person typed, with a
    /// command's expansion, an included file, a skill).
    pub text: String,
    /// What the person typed, alone (pass 3, N1): the only words of the
    /// person's the judge reads. Absent (an older window): nothing is.
    #[serde(default)]
    pub typed: Option<String>,
}

/// What the window's record is: (what the person typed, what the window
/// submits for it). The typed words alone are the person's (pass 3, N1).
#[must_use]
pub fn words_of(request: &SaidRequest) -> (&str, &str) {
    (request.typed.as_deref().unwrap_or_default(), &request.text)
}

/// Records what the person typed for the chat's run (nothing for a chat
/// with no run).
#[tauri::command]
pub async fn code_auto_person_said(app: AppHandle, request: SaidRequest) -> Result<(), AppError> {
    if let Some(run) = run_of(&app, &request.session_id).await? {
        let (typed, delivered) = words_of(&request);
        crate::code::auto::person_said(&run.id, typed, delivered);
    }
    Ok(())
}

/// Switches the chat's run to Plan, Build or Auto. Auto is refused, with
/// its reason, without the run's egress proxy, on Windows, in a project not
/// trusted, or without a key (lot C8.1, `code::auto::availability`).
#[tauri::command]
pub async fn code_run_set_mode(app: AppHandle, request: ModeRequest) -> Result<RunMode, AppError> {
    let mode = Mode::parse(request.mode.as_deref().unwrap_or("build"));
    let Some(run) = run_of(&app, &request.session_id).await? else {
        return Err(AppError::new(
            "code_timeline_no_run",
            "This chat has no code run.",
        ));
    };
    if mode == Mode::Auto {
        crate::code::auto::judge::install_app();
        if request.break_links {
            // The person's gesture on the window's button (ADR-0141, pass 2,
            // D3): the app copies each linked check and renames the copy
            // over it, outside the jail.
            let gesture = crate::code::auto::authority::PersonGesture::desk_card();
            let still = crate::code::auto::authority::break_links(&run.id, &gesture);
            if !still.is_empty() {
                tracing::warn!(run = %run.id, files = still.len(), "auto mode: hard links left after breaking them");
            }
        }
        if let Err(reason) =
            crate::code::auto::availability::may_switch(&run.id, Some(Path::new(&run.folder)))
        {
            return Err(AppError::new(
                "code_mode_auto_unavailable",
                reason.sentence_for(&run.id),
            ));
        }
        crate::code::auto::switched_on(&run.id);
    }
    let pool = crate::commands::repositories(&app).await?.pool.clone();
    crate::code::runs::set_mode(&pool, &run.id, mode.as_str()).await?;
    remember(&run.id, mode);
    // The person chose a mode: a pause of the auto mode's net is over.
    crate::code::auto::net::resume(&run.id);
    Ok(shown(Some(run), mode))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn project() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        (dir, root)
    }

    fn plan_path(root: &Path) -> String {
        root.join(PLAN_FILE).to_string_lossy().into_owned()
    }

    fn gate(tool: &str, paths: &[String], patch_mode: Option<&str>, root: &Path) -> Option<Value> {
        plan_gate(
            Mode::Plan,
            &PlanCall {
                tool,
                paths,
                patch_mode,
            },
            Some(root),
        )
    }

    #[test]
    fn plan_mode_lets_reads_through_and_the_plan_be_written() {
        let (_dir, root) = project();
        assert!(gate("read_file", &[], None, &root).is_none());
        assert!(gate("search_files", &[], None, &root).is_none());
        let plan = vec![plan_path(&root)];
        assert!(gate("write_file", &plan, None, &root).is_none());
        assert!(gate("patch", &plan, Some("replace"), &root).is_none());
    }

    #[test]
    fn plan_mode_refuses_every_other_write_and_every_other_tool() {
        let (_dir, root) = project();
        let plan = plan_path(&root);
        for paths in [
            vec![root.join("src/main.rs").to_string_lossy().into_owned()],
            vec![plan.clone(), root.join("a").to_string_lossy().into_owned()],
            vec![format!("{plan}.bak")],
            vec![],
        ] {
            let answer = gate("write_file", &paths, None, &root).unwrap();
            assert_eq!(answer["action"], "deny", "{paths:?}");
        }
        // A patch: a V4A body, or one the plugin did not describe.
        for mode in [Some("patch"), None, Some("anything")] {
            assert_eq!(
                gate("patch", std::slice::from_ref(&plan), mode, &root).unwrap()["action"],
                "deny"
            );
        }
        for tool in [
            "terminal",
            "execute_code",
            "process",
            "delegate_task",
            "mcp__subrosa_code__structural_rewrite_apply",
            "browser_navigate",
            "",
        ] {
            let answer = gate(tool, &[], None, &root).unwrap();
            assert_eq!(answer["action"], "deny", "{tool}");
        }
        // No folder known: not even the plan.
        let plan = vec![plan];
        let none = plan_gate(
            Mode::Plan,
            &PlanCall {
                tool: "write_file",
                paths: &plan,
                patch_mode: None,
            },
            None,
        );
        assert!(none.is_some());
    }

    #[test]
    fn plan_lets_its_closed_list_of_read_only_tools_through_and_no_other() {
        let (_dir, root) = project();
        for tool in PLAN_READ_ONLY_TOOLS {
            assert!(gate(tool, &[], None, &root).is_none(), "{tool}");
        }
        for tool in [
            "mcp__subrosa_code__structural_rewrite",
            "mcp__subrosa_code__structural_rewrite_apply",
            "web_extract",
            "memory",
            "clarify ",
            "Clarify",
        ] {
            assert_eq!(
                gate(tool, &[], None, &root).unwrap()["action"],
                "deny",
                "{tool}"
            );
        }
    }

    #[test]
    fn the_plan_is_read_with_its_print_and_never_through_a_link() {
        let (_dir, root) = project();
        assert!(read_plan(&root).unwrap().is_none());
        std::fs::create_dir_all(root.join(".subrosa")).unwrap();
        std::fs::write(root.join(PLAN_FILE), "1. read\n").unwrap();
        let (print, text) = read_plan(&root).unwrap().unwrap();
        assert_eq!(text, "1. read\n");
        assert_eq!(print, print_of(b"1. read\n"));
        std::fs::write(root.join(PLAN_FILE), "1. read\n2. delete\n").unwrap();
        assert_ne!(read_plan(&root).unwrap().unwrap().0, print);
        #[cfg(unix)]
        {
            std::fs::remove_file(root.join(PLAN_FILE)).unwrap();
            std::fs::write(root.join("src/secret.txt"), "x").unwrap();
            std::os::unix::fs::symlink(root.join("src/secret.txt"), root.join(PLAN_FILE)).unwrap();
            assert!(read_plan(&root).is_err());
        }
    }

    #[test]
    fn auto_lets_the_rules_judge_and_plan_still_refuses() {
        let (_dir, root) = project();
        let call = PlanCall {
            tool: "terminal",
            paths: &[],
            patch_mode: None,
        };
        // Auto is Build's rules (lot C8.1): Plan's gate lets them answer.
        assert!(plan_gate(Mode::Auto, &call, Some(&root)).is_none());
        assert!(plan_gate(Mode::Build, &call, Some(&root)).is_none());
        assert_eq!(
            plan_gate(Mode::Plan, &call, Some(&root)).unwrap()["action"],
            "deny"
        );
    }

    #[test]
    fn only_the_plan_shown_is_approved() {
        let (_dir, root) = project();
        std::fs::create_dir_all(root.join(".subrosa")).unwrap();
        std::fs::write(root.join(PLAN_FILE), "1. Read\n").unwrap();
        let (shown, _) = read_plan(&root).unwrap().unwrap();
        assert!(approvable(Some(&shown), &shown).is_ok());
        // The assistant rewrites it between the reading and the click.
        std::fs::write(root.join(PLAN_FILE), "1. Delete everything\n").unwrap();
        let (now, _) = read_plan(&root).unwrap().unwrap();
        assert_eq!(
            approvable(Some(&shown), &now).unwrap_err().code,
            "code_plan_changed"
        );
        assert_eq!(
            approvable(None, &now).unwrap_err().code,
            "code_plan_changed"
        );
        assert_eq!(
            approvable(Some(""), &now).unwrap_err().code,
            "code_plan_changed"
        );
    }

    #[test]
    fn the_plan_is_the_plan_by_its_real_path_only() {
        let (_dir, root) = project();
        let plan = plan_path(&root);
        assert!(is_plan(&plan, &root));
        assert!(is_plan(
            &root.join("src/../.subrosa/./plan.md").to_string_lossy(),
            &root
        ));
        assert!(!is_plan(
            &root.join("../x/.subrosa/plan.md").to_string_lossy(),
            &root
        ));
        #[cfg(unix)]
        {
            // plan.md a link to another file of the project.
            std::fs::create_dir_all(root.join(".subrosa")).unwrap();
            std::os::unix::fs::symlink(root.join("src/main.rs"), root.join(PLAN_FILE)).unwrap();
            assert!(!is_plan(&plan, &root));
            std::fs::remove_file(root.join(PLAN_FILE)).unwrap();
            assert!(is_plan(&plan, &root));
            // .subrosa a link to another folder.
            std::fs::remove_dir(root.join(".subrosa")).unwrap();
            std::os::unix::fs::symlink(root.join("src"), root.join(".subrosa")).unwrap();
            assert!(!is_plan(&plan, &root));
        }
    }

    #[test]
    fn a_run_the_service_does_not_know_is_in_plan_never_in_build() {
        assert_eq!(mode_of("a-run-nobody-set"), Mode::Plan);
        remember("a-run-in-build", Mode::Build);
        assert_eq!(mode_of("a-run-in-build"), Mode::Build);
        assert_eq!(Mode::parse("anything"), Mode::Plan);
        assert_eq!(Mode::parse("build"), Mode::Build);
        let (_dir, root) = project();
        for tool in ["terminal", "write_file", "execute_code", "delegate_task"] {
            let call = PlanCall {
                tool,
                paths: &[],
                patch_mode: None,
            };
            assert!(plan_gate(Mode::Build, &call, Some(&root)).is_none());
        }
    }
}
