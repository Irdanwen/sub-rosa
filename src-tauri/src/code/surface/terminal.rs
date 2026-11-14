//! The person's own terminal in Code mode (lot C2.4): their login shell in
//! a pseudo-terminal (`portable-pty`, ConPTY on Windows), in the run's
//! folder, drawn by xterm in the window.
//!
//! It is the person's, not the agent's: it runs outside the jail, as them,
//! with their shell and their environment, less the app's own variables
//! (the sidecar's and the runtime's coordinates and tokens). The agent never
//! reads it: nothing here is reachable from the code service, and its output
//! goes to the one window that opened it, by a channel of its own. The
//! window says so.
//!
//! Its folder is the one the jailed agent writes. A login shell there runs
//! what the person's profile runs on entering a folder (direnv's `.envrc`, a
//! prompt that calls `git status`, which reads `.git/config` and may start
//! `core.fsmonitor`), outside the jail: what the agent planted would run as
//! the person. So the terminal opens only for a project the person trusts,
//! through one gate, [`may_open_terminal`]; and its git never starts an
//! fsmonitor while the run lives (`GIT_CONFIG_*`).

use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::{Arc, LazyLock, Mutex};

use base64::Engine as _;
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;
use tauri::AppHandle;

use crate::domain::types::AppError;

/// The one window that may open a terminal.
pub const MAIN_WINDOW: &str = "main";
/// The most terminals open at once.
const MAX_OPEN: usize = 8;

/// Variables of the app's own process a person's shell never inherits: the
/// sidecar's and the runtime's coordinates and tokens.
const APP_PREFIXES: &[&str] = &[
    "JUNE_",
    "OS_JUNE_",
    "SUBROSA_",
    "CARPE_DIEM",
    "HERMES_",
    "TAURI_",
];

struct Open {
    /// The window that opened it: no other may type, resize or close it.
    window: String,
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send + Sync>,
}

static OPEN: LazyLock<Mutex<HashMap<String, Arc<Mutex<Open>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn failed(error: impl std::fmt::Display) -> AppError {
    AppError::new("code_terminal_failed", error.to_string())
}

/// Whether a variable of the app's process stays out of the person's shell.
#[must_use]
pub fn is_app_variable(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    APP_PREFIXES.iter().any(|prefix| upper.starts_with(prefix))
}

/// Whether the person's terminal may open in `folder`. The one gate: a
/// login shell there runs, outside the jail, what the folder holds for the
/// person's profile and their git (`.envrc`, `.git/config` with
/// `core.fsmonitor` or `core.hooksPath`, `.git/hooks`), which the agent may
/// have written. It opens only for a project the person trusts, its print
/// unchanged since (project trust, lot C3.2). This branch has no project
/// trust yet: the gate refuses, and the window says why. The merge with C3.2
/// wires it here, and nowhere else.
pub fn may_open_terminal(_folder: &std::path::Path) -> Result<(), AppError> {
    Err(AppError::new(
        "code_terminal_untrusted",
        "The terminal opens once you trust this project.",
    ))
}

/// The `GIT_CONFIG_*` variables that keep the person's git from starting an
/// fsmonitor in the terminal (a program `.git/config` names), appended after
/// those the person's environment already sets.
#[must_use]
pub fn git_overrides(existing_count: Option<&str>) -> Vec<(String, String)> {
    let count = existing_count
        .and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    vec![
        (
            format!("GIT_CONFIG_KEY_{count}"),
            "core.fsmonitor".to_string(),
        ),
        (format!("GIT_CONFIG_VALUE_{count}"), "false".to_string()),
        ("GIT_CONFIG_COUNT".to_string(), (count + 1).to_string()),
    ]
}

/// Of `names` (the app's environment), those the person's shell never gets.
pub fn app_variables(names: impl Iterator<Item = std::ffi::OsString>) -> Vec<std::ffi::OsString> {
    names
        .filter(|name| is_app_variable(&name.to_string_lossy()))
        .collect()
}

/// The person's shell: `$SHELL` (a login shell), else the system's.
fn shell() -> (String, Vec<String>) {
    #[cfg(windows)]
    {
        let shell = std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".to_string());
        (shell, Vec::new())
    }
    #[cfg(not(windows))]
    {
        let shell = std::env::var("SHELL")
            .ok()
            .filter(|path| std::path::Path::new(path).is_absolute())
            .unwrap_or_else(|| "/bin/zsh".to_string());
        (shell, vec!["-l".to_string()])
    }
}

fn command_in(folder: &std::path::Path, program: &str, args: &[String]) -> CommandBuilder {
    let mut command = CommandBuilder::new(program);
    command.args(args);
    command.cwd(folder);
    for name in app_variables(std::env::vars_os().map(|(name, _)| name)) {
        command.env_remove(&name);
    }
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    let existing = std::env::var("GIT_CONFIG_COUNT").ok();
    for (name, value) in git_overrides(existing.as_deref()) {
        command.env(name, value);
    }
    command
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenRequest {
    pub folder: String,
    #[serde(default = "default_cols")]
    pub cols: u16,
    #[serde(default = "default_rows")]
    pub rows: u16,
}

fn default_cols() -> u16 {
    100
}

fn default_rows() -> u16 {
    24
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Opened {
    pub id: String,
    pub shell: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Output {
    id: String,
    /// The bytes as they came, base64: a chunk may cut a character.
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<String>,
    /// The shell ended, with its code when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    exited: Option<i64>,
}

/// Spawns `program` in a pseudo-terminal in `folder` for `window`, and
/// hands each chunk it prints to `sink`, until it ends. Kept apart from the
/// command (and its trust gate) so a test can run it with no window.
pub fn spawn(
    window: &str,
    folder: &std::path::Path,
    program: &str,
    args: &[String],
    size: (u16, u16),
    sink: impl Fn(Option<&[u8]>, Option<i64>) + Send + 'static,
) -> Result<String, AppError> {
    let mut open = OPEN.lock().map_err(failed)?;
    if open.len() >= MAX_OPEN {
        return Err(AppError::new(
            "code_terminal_too_many",
            "Close a terminal before opening another.",
        ));
    }
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: size.1.max(2),
            cols: size.0.max(10),
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(failed)?;
    let child = pair
        .slave
        .spawn_command(command_in(folder, program, args))
        .map_err(failed)?;
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader().map_err(failed)?;
    let writer = pair.master.take_writer().map_err(failed)?;
    let id = uuid::Uuid::new_v4().to_string();
    let entry = Arc::new(Mutex::new(Open {
        window: window.to_string(),
        master: pair.master,
        writer,
        child,
    }));
    open.insert(id.clone(), entry.clone());
    drop(open);
    let reading = id.clone();
    std::thread::spawn(move || {
        let mut buffer = [0u8; 16 * 1024];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(read) => sink(Some(&buffer[..read]), None),
            }
        }
        let code = entry
            .lock()
            .ok()
            .and_then(|mut open| open.child.wait().ok())
            .map(|status| i64::from(status.exit_code()));
        if let Ok(mut open) = OPEN.lock() {
            open.remove(&reading);
        }
        sink(None, Some(code.unwrap_or(-1)));
    });
    Ok(id)
}

fn not_yours() -> AppError {
    AppError::new(
        "code_terminal_not_yours",
        "This terminal belongs to another window.",
    )
}

fn with_open<T>(
    id: &str,
    window: &str,
    act: impl FnOnce(&mut Open) -> Result<T, AppError>,
) -> Result<T, AppError> {
    let entry = OPEN
        .lock()
        .map_err(failed)?
        .get(id)
        .cloned()
        .ok_or_else(|| AppError::new("code_terminal_closed", "This terminal is closed."))?;
    let mut open = entry.lock().map_err(failed)?;
    if open.window != window {
        return Err(not_yours());
    }
    act(&mut open)
}

/// Types into a terminal, from the window that opened it.
pub fn write(id: &str, window: &str, data: &str) -> Result<(), AppError> {
    with_open(id, window, |open| {
        open.writer.write_all(data.as_bytes()).map_err(failed)?;
        open.writer.flush().map_err(failed)
    })
}

pub fn resize(id: &str, window: &str, cols: u16, rows: u16) -> Result<(), AppError> {
    with_open(id, window, |open| {
        open.master
            .resize(PtySize {
                rows: rows.max(2),
                cols: cols.max(10),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(failed)
    })
}

/// Ends the shell this terminal started (its own child, nothing else),
/// from the window that opened it.
pub fn close(id: &str, window: &str) -> Result<(), AppError> {
    let mut open = OPEN.lock().map_err(failed)?;
    let Some(entry) = open.get(id).cloned() else {
        return Ok(());
    };
    let mut terminal = entry.lock().map_err(failed)?;
    if terminal.window != window {
        return Err(not_yours());
    }
    open.remove(id);
    let _ = terminal.child.kill();
    Ok(())
}

/// Opens the person's shell in the run's folder (still a valid working
/// folder, ADR-0014, and a project they trust), for the main window only.
/// Its output goes to `on_output`, that window's channel, and nowhere else.
#[tauri::command]
pub async fn code_terminal_open(
    app: AppHandle,
    webview_window: tauri::WebviewWindow,
    request: OpenRequest,
    on_output: Channel<Output>,
) -> Result<Opened, AppError> {
    if webview_window.label() != MAIN_WINDOW {
        return Err(not_yours());
    }
    let validated = crate::hermes_working_dir::validate_working_dir(&app, &request.folder)?;
    may_open_terminal(&validated.path)?;
    let (program, args) = shell();
    let id_cell: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let named = id_cell.clone();
    let id = spawn(
        webview_window.label(),
        &validated.path,
        &program,
        &args,
        (request.cols, request.rows),
        move |data, exited| {
            // The id is known once `spawn` returns; the first chunk waits
            // for it rather than go out unnamed.
            let id = loop {
                if let Some(id) = named.lock().ok().and_then(|id| id.clone()) {
                    break id;
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            };
            let _ = on_output.send(Output {
                id,
                data: data.map(|bytes| base64::engine::general_purpose::STANDARD.encode(bytes)),
                exited,
            });
        },
    )?;
    if let Ok(mut cell) = id_cell.lock() {
        *cell = Some(id.clone());
    }
    Ok(Opened { id, shell: program })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InputRequest {
    pub id: String,
    #[serde(default)]
    pub data: String,
    #[serde(default)]
    pub cols: u16,
    #[serde(default)]
    pub rows: u16,
}

#[tauri::command]
pub async fn code_terminal_write(
    webview_window: tauri::WebviewWindow,
    request: InputRequest,
) -> Result<(), AppError> {
    write(&request.id, webview_window.label(), &request.data)
}

#[tauri::command]
pub async fn code_terminal_resize(
    webview_window: tauri::WebviewWindow,
    request: InputRequest,
) -> Result<(), AppError> {
    resize(
        &request.id,
        webview_window.label(),
        request.cols,
        request.rows,
    )
}

#[tauri::command]
pub async fn code_terminal_close(
    webview_window: tauri::WebviewWindow,
    request: InputRequest,
) -> Result<(), AppError> {
    close(&request.id, webview_window.label())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn the_apps_own_variables_stay_out_of_the_persons_shell() {
        for name in [
            "JUNE_API_URL",
            "OS_JUNE_LOCAL_DEV_TOKEN",
            "SUBROSA_CODE_TOKEN",
            "HERMES_HOME",
        ] {
            assert!(is_app_variable(name), "{name}");
        }
        for name in ["PATH", "HOME", "LANG", "EDITOR", "JUNEAU"] {
            assert!(!is_app_variable(name), "{name}");
        }
        let names = [
            "PATH",
            "SUBROSA_CODE_TOKEN",
            "HOME",
            "OS_JUNE_LOCAL_DEV_TOKEN",
        ]
        .into_iter()
        .map(std::ffi::OsString::from);
        assert_eq!(
            app_variables(names),
            vec![
                std::ffi::OsString::from("SUBROSA_CODE_TOKEN"),
                std::ffi::OsString::from("OS_JUNE_LOCAL_DEV_TOKEN"),
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_shell_runs_in_the_folder_prints_through_the_terminal_and_ends() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path().canonicalize().unwrap();
        let (sent, received) = mpsc::channel::<(Option<Vec<u8>>, Option<i64>)>();
        let script = "printf 'cwd=%s term=%s fsmonitor=%s=%s\\n' \"$PWD\" \"$TERM\" \"$GIT_CONFIG_KEY_0\" \"$GIT_CONFIG_VALUE_0\"; exit 3";
        spawn(
            MAIN_WINDOW,
            &folder,
            "/bin/sh",
            &["-c".to_string(), script.to_string()],
            (80, 24),
            move |data, exited| {
                let _ = sent.send((data.map(<[u8]>::to_vec), exited));
            },
        )
        .unwrap();
        let mut printed = Vec::new();
        let mut code = None;
        while code.is_none() {
            let (data, exited) = received.recv_timeout(Duration::from_secs(20)).unwrap();
            printed.extend(data.unwrap_or_default());
            code = exited;
        }
        let printed = String::from_utf8_lossy(&printed);
        assert!(
            printed.contains(&format!("cwd={}", folder.display())),
            "{printed}"
        );
        assert!(printed.contains("term=xterm-256color"), "{printed}");
        if std::env::var_os("GIT_CONFIG_COUNT").is_none() {
            assert!(
                printed.contains("fsmonitor=core.fsmonitor=false"),
                "{printed}"
            );
        }
        assert_eq!(code, Some(3));
    }

    #[test]
    fn a_closed_terminal_refuses_input() {
        assert_eq!(
            write("no-such-terminal", MAIN_WINDOW, "ls\n")
                .unwrap_err()
                .code,
            "code_terminal_closed"
        );
        assert!(close("no-such-terminal", MAIN_WINDOW).is_ok());
    }

    #[test]
    fn the_terminal_waits_for_the_projects_trust() {
        let refused = may_open_terminal(std::path::Path::new("/work/p")).unwrap_err();
        assert_eq!(refused.code, "code_terminal_untrusted");
    }

    #[test]
    fn its_git_never_starts_an_fsmonitor_after_the_persons_own_settings() {
        assert_eq!(
            git_overrides(None),
            vec![
                ("GIT_CONFIG_KEY_0".to_string(), "core.fsmonitor".to_string()),
                ("GIT_CONFIG_VALUE_0".to_string(), "false".to_string()),
                ("GIT_CONFIG_COUNT".to_string(), "1".to_string()),
            ]
        );
        let after_two = git_overrides(Some("2"));
        assert_eq!(
            after_two[0],
            ("GIT_CONFIG_KEY_2".to_string(), "core.fsmonitor".to_string())
        );
        assert_eq!(
            after_two[2],
            ("GIT_CONFIG_COUNT".to_string(), "3".to_string())
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_terminal_obeys_only_the_window_that_opened_it() {
        let folder = tempfile::tempdir().unwrap();
        let (sent, received) = mpsc::channel::<Option<i64>>();
        let id = spawn(
            MAIN_WINDOW,
            folder.path(),
            "/bin/sh",
            &["-c".to_string(), "read line; exit 0".to_string()],
            (80, 24),
            move |_, exited| {
                if exited.is_some() {
                    let _ = sent.send(exited);
                }
            },
        )
        .unwrap();
        for refused in [
            write(&id, "hud", "x\n"),
            resize(&id, "agent-hud", 90, 30),
            close(&id, "chat-bar"),
        ] {
            assert_eq!(refused.unwrap_err().code, "code_terminal_not_yours");
        }
        write(&id, MAIN_WINDOW, "done\n").unwrap();
        assert_eq!(
            received.recv_timeout(Duration::from_secs(20)).unwrap(),
            Some(0)
        );
        assert!(close(&id, MAIN_WINDOW).is_ok());
    }
}
