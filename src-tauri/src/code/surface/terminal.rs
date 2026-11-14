//! The person's own terminal in Code mode (lot C2.4): their login shell in
//! a pseudo-terminal (`portable-pty`, ConPTY on Windows), in the run's
//! folder, drawn by xterm in the window.
//!
//! It is the person's, not the agent's: it runs outside the jail, as them,
//! with their shell and their environment, less the app's own variables
//! (the sidecar's and the runtime's coordinates and tokens). The agent never
//! reads it: nothing here is reachable from the code service, and no event
//! of it reaches the runtime. The window says so.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::{Arc, LazyLock, Mutex};

use base64::Engine as _;
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

use crate::domain::types::AppError;

/// The event a terminal's output arrives on.
pub const TERMINAL_EVENT: &str = "subrosa://code-terminal";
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
    for (name, _) in std::env::vars_os() {
        if is_app_variable(&name.to_string_lossy()) {
            command.env_remove(&name);
        }
    }
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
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
struct Output {
    id: String,
    /// The bytes as they came, base64: a chunk may cut a character.
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<String>,
    /// The shell ended, with its code when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    exited: Option<i64>,
}

/// Spawns `program` in a pseudo-terminal in `folder` and hands each chunk
/// it prints to `sink`, until it ends. Kept apart from the command so a
/// test can run it with no window.
pub fn spawn(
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

fn with_open<T>(id: &str, act: impl FnOnce(&mut Open) -> Result<T, AppError>) -> Result<T, AppError> {
    let entry = OPEN
        .lock()
        .map_err(failed)?
        .get(id)
        .cloned()
        .ok_or_else(|| AppError::new("code_terminal_closed", "This terminal is closed."))?;
    let mut open = entry.lock().map_err(failed)?;
    act(&mut open)
}

/// Types into a terminal.
pub fn write(id: &str, data: &str) -> Result<(), AppError> {
    with_open(id, |open| {
        open.writer.write_all(data.as_bytes()).map_err(failed)?;
        open.writer.flush().map_err(failed)
    })
}

pub fn resize(id: &str, cols: u16, rows: u16) -> Result<(), AppError> {
    with_open(id, |open| {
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

/// Ends the shell this terminal started (its own child, nothing else).
pub fn close(id: &str) -> Result<(), AppError> {
    let entry = OPEN.lock().map_err(failed)?.remove(id);
    if let Some(entry) = entry {
        if let Ok(mut open) = entry.lock() {
            let _ = open.child.kill();
        }
    }
    Ok(())
}

/// Opens the person's shell in the run's folder (still a valid working
/// folder, ADR-0014). Its output arrives on [`TERMINAL_EVENT`].
#[tauri::command]
pub async fn code_terminal_open(app: AppHandle, request: OpenRequest) -> Result<Opened, AppError> {
    let validated = crate::hermes_working_dir::validate_working_dir(&app, &request.folder)?;
    let (program, args) = shell();
    let emitter = app.clone();
    let id_cell: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let named = id_cell.clone();
    let id = spawn(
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
            let _ = emitter.emit(
                TERMINAL_EVENT,
                Output {
                    id,
                    data: data.map(|bytes| base64::engine::general_purpose::STANDARD.encode(bytes)),
                    exited,
                },
            );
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
pub async fn code_terminal_write(request: InputRequest) -> Result<(), AppError> {
    write(&request.id, &request.data)
}

#[tauri::command]
pub async fn code_terminal_resize(request: InputRequest) -> Result<(), AppError> {
    resize(&request.id, request.cols, request.rows)
}

#[tauri::command]
pub async fn code_terminal_close(request: InputRequest) -> Result<(), AppError> {
    close(&request.id)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn the_apps_own_variables_stay_out_of_the_persons_shell() {
        for name in ["JUNE_API_URL", "OS_JUNE_LOCAL_DEV_TOKEN", "SUBROSA_CODE_TOKEN", "HERMES_HOME"] {
            assert!(is_app_variable(name), "{name}");
        }
        for name in ["PATH", "HOME", "LANG", "EDITOR", "JUNEAU"] {
            assert!(!is_app_variable(name), "{name}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_shell_runs_in_the_folder_prints_through_the_terminal_and_ends() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path().canonicalize().unwrap();
        std::env::set_var("SUBROSA_TEST_SECRET_FOR_TERMINAL", "leak");
        let (sent, received) = mpsc::channel::<(Option<Vec<u8>>, Option<i64>)>();
        let script = "printf 'cwd=%s secret=[%s] term=%s\\n' \"$PWD\" \"$SUBROSA_TEST_SECRET_FOR_TERMINAL\" \"$TERM\"; exit 3";
        spawn(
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
        assert!(printed.contains(&format!("cwd={}", folder.display())), "{printed}");
        assert!(printed.contains("secret=[]"), "{printed}");
        assert!(printed.contains("term=xterm-256color"), "{printed}");
        assert_eq!(code, Some(3));
    }

    #[test]
    fn a_closed_terminal_refuses_input() {
        assert_eq!(
            write("no-such-terminal", "ls\n").unwrap_err().code,
            "code_terminal_closed"
        );
        assert!(close("no-such-terminal").is_ok());
    }
}
