//! The person's files in Code mode (lot C2.6): a small change saved from
//! the viewer, and "Open in your editor" at the right line.
//!
//! Both act for the person, outside the jail, on a file of the run's folder
//! (still a valid working folder, ADR-0014). A save writes only a file that
//! exists, that names nothing secret, outside any `.git`, and only when it
//! still holds what the viewer showed, so an edit the agent made meanwhile
//! is never overwritten. The timeline records it as a change by hand.

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use crate::domain::types::AppError;

/// The largest file the viewer saves.
const MAX_SAVE_BYTES: usize = 2 * 1024 * 1024;

fn refused() -> AppError {
    AppError::new(
        "code_file_refused",
        "Only a file of the working folder can be saved or opened here.",
    )
}

/// Whether a relative path names a `.git`, a secret, or climbs out.
fn forbidden(relative: &Path) -> bool {
    relative.is_absolute()
        || relative.components().any(|component| {
            !matches!(component, Component::Normal(_))
                || matches!(component, Component::Normal(name) if name.eq_ignore_ascii_case(".git"))
        })
        || crate::path_confinement::is_secret_file(relative)
}

/// `relative` inside `folder`: an existing plain file, reached through no
/// link at all (each step is looked at, the file itself included), proven
/// confined, and outside every `.git` and every secret, as given AND as
/// resolved relative to the canonical folder.
pub fn confined_file(folder: &Path, relative: &str) -> Result<PathBuf, AppError> {
    let relative_path = Path::new(relative);
    if forbidden(relative_path) {
        return Err(refused());
    }
    let root = folder.canonicalize().map_err(|_| refused())?;
    let mut walked = root.clone();
    for component in relative_path.components() {
        walked.push(component.as_os_str());
        let meta = std::fs::symlink_metadata(&walked).map_err(|_| refused())?;
        if meta.file_type().is_symlink() {
            return Err(refused());
        }
    }
    let resolved = crate::path_confinement::confine_existing(
        std::slice::from_ref(&root),
        &walked,
        "code_file_refused",
        "Only a file of the working folder can be saved or opened here.",
    )?;
    let again = resolved.strip_prefix(&root).map_err(|_| refused())?;
    if forbidden(again)
        || !std::fs::symlink_metadata(&resolved).is_ok_and(|meta| meta.file_type().is_file())
    {
        return Err(refused());
    }
    Ok(resolved)
}

/// The bytes of `path`, never through a link (`O_NOFOLLOW`).
fn read_no_follow(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut options.open(path)?, &mut bytes)?;
    Ok(bytes)
}

/// Whether `path` is still a plain file holding `expected`.
fn still(path: &Path, expected: &str) -> Result<(), AppError> {
    let plain = std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_file());
    let now = read_no_follow(path)
        .map_err(|error| AppError::new("code_file_failed", error.to_string()))?;
    if !plain || now != expected.as_bytes() {
        return Err(AppError::new(
            "code_file_changed",
            "This file changed since you opened it. Open it again to edit the new version.",
        ));
    }
    Ok(())
}

/// Writes `content` over `path` when it still holds `expected`, through a
/// temporary file renamed in place (its mode kept).
pub fn save(path: &Path, expected: &str, content: &str) -> Result<(), AppError> {
    save_with(path, expected, content, || {})
}

/// [`save`], with `meanwhile` run between the new file's writing and the
/// last look (a test's way to change the file then).
fn save_with(
    path: &Path,
    expected: &str,
    content: &str,
    meanwhile: impl FnOnce(),
) -> Result<(), AppError> {
    if content.len() > MAX_SAVE_BYTES {
        return Err(AppError::new(
            "code_file_too_large",
            "This file is too large to save from here. Open it in your editor.",
        ));
    }
    still(path, expected)?;
    let parent = path.parent().ok_or_else(refused)?;
    let temporary = parent.join(format!(
        ".{}.subrosa-save-{}",
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        std::process::id()
    ));
    let permissions = std::fs::metadata(path).map(|meta| meta.permissions()).ok();
    // A new file of our own (never one standing there, never through a
    // link), then a last look at the file, then the rename, which replaces
    // the name itself, never what a link would point to.
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .and_then(|mut file| std::io::Write::write_all(&mut file, content.as_bytes()))
        .and_then(|()| match permissions {
            Some(permissions) => std::fs::set_permissions(&temporary, permissions),
            None => Ok(()),
        });
    if let Err(error) = written {
        let _ = std::fs::remove_file(&temporary);
        return Err(AppError::new("code_file_failed", error.to_string()));
    }
    meanwhile();
    if let Err(error) = still(path, expected) {
        let _ = std::fs::remove_file(&temporary);
        return Err(error);
    }
    std::fs::rename(&temporary, path).map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        AppError::new("code_file_failed", error.to_string())
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveRequest {
    pub folder: String,
    pub path: String,
    pub expected: String,
    pub content: String,
}

#[tauri::command]
pub async fn code_file_save(app: AppHandle, request: SaveRequest) -> Result<(), AppError> {
    let validated = crate::hermes_working_dir::validate_working_dir(&app, &request.folder)?;
    let path = confined_file(&validated.path, &request.path)?;
    tokio::task::spawn_blocking(move || save(&path, &request.expected, &request.content))
        .await
        .map_err(|error| AppError::new("code_file_failed", error.to_string()))?
}

/// An editor of the person's that opens a file at a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Editor {
    Vscode,
    Cursor,
    Zed,
    Xcode,
}

impl Editor {
    const ALL: [Editor; 4] = [Self::Vscode, Self::Cursor, Self::Zed, Self::Xcode];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Vscode => "VS Code",
            Self::Cursor => "Cursor",
            Self::Zed => "Zed",
            Self::Xcode => "Xcode",
        }
    }

    /// Where its command line is: on `PATH`, or inside its app.
    fn candidates(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Self::Vscode => (
                "code",
                &["/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code"],
            ),
            Self::Cursor => (
                "cursor",
                &["/Applications/Cursor.app/Contents/Resources/app/bin/cursor"],
            ),
            Self::Zed => ("zed", &["/Applications/Zed.app/Contents/MacOS/cli"]),
            Self::Xcode => (
                "xed",
                &["/Applications/Xcode.app/Contents/Developer/usr/bin/xed"],
            ),
        }
    }

    /// The arguments that open `path` at `line`.
    #[must_use]
    pub fn arguments(self, path: &Path, line: u32) -> Vec<String> {
        let path = path.to_string_lossy().into_owned();
        let line = line.max(1);
        match self {
            Self::Vscode | Self::Cursor => vec!["-g".to_string(), format!("{path}:{line}")],
            Self::Zed => vec![format!("{path}:{line}")],
            Self::Xcode => vec!["-l".to_string(), line.to_string(), path],
        }
    }
}

/// The program of `editor` on this machine, looked up in `path_var` and in
/// its usual place; `None` when it is not installed.
fn program(editor: Editor, path_var: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let (name, places) = editor.candidates();
    if let Some(path_var) = path_var {
        for dir in std::env::split_paths(path_var) {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    places
        .iter()
        .map(PathBuf::from)
        .find(|place| place.is_file())
}

/// The editors this machine has.
#[must_use]
pub fn detect(path_var: Option<&std::ffi::OsStr>) -> Vec<Editor> {
    Editor::ALL
        .into_iter()
        .filter(|editor| program(*editor, path_var).is_some())
        .collect()
}

/// Opens `path` at `line` with `editor`, through `launch` (the program and
/// its arguments): a real spawn in the app, a recorder in the tests, which
/// never start an application on the person's desktop.
pub fn open_with(
    editor: Editor,
    path: &Path,
    line: u32,
    path_var: Option<&std::ffi::OsStr>,
    launch: impl FnOnce(&Path, &[String]) -> std::io::Result<()>,
) -> Result<(), AppError> {
    let program = program(editor, path_var).ok_or_else(|| {
        AppError::new(
            "code_editor_missing",
            "This editor is not installed on this computer.",
        )
    })?;
    launch(&program, &editor.arguments(path, line))
        .map_err(|error| AppError::new("code_editor_failed", error.to_string()))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedEditor {
    pub id: Editor,
    pub name: &'static str,
}

#[tauri::command]
pub async fn code_editors() -> Result<Vec<DetectedEditor>, AppError> {
    let path_var = std::env::var_os("PATH");
    Ok(detect(path_var.as_deref())
        .into_iter()
        .map(|id| DetectedEditor {
            id,
            name: id.name(),
        })
        .collect())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenRequest {
    pub folder: String,
    pub path: String,
    #[serde(default)]
    pub line: u32,
    pub editor: Editor,
}

#[tauri::command]
pub async fn code_open_in_editor(app: AppHandle, request: OpenRequest) -> Result<(), AppError> {
    let validated = crate::hermes_working_dir::validate_working_dir(&app, &request.folder)?;
    let path = confined_file(&validated.path, &request.path)?;
    let path_var = std::env::var_os("PATH");
    open_with(
        request.editor,
        &path,
        request.line,
        path_var.as_deref(),
        |program, args| {
            std::process::Command::new(program)
                .args(args)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .map(|_| ())
        },
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn folder() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join("src/a.rs"), "fn a() {}\n").unwrap();
        std::fs::write(root.join(".git/config"), "[core]\n").unwrap();
        std::fs::write(root.join(".env"), "KEY=1\n").unwrap();
        (dir, root)
    }

    #[test]
    fn a_save_writes_the_file_it_read_and_nothing_else() {
        let (_dir, root) = folder();
        let path = confined_file(&root, "src/a.rs").unwrap();
        save(&path, "fn a() {}\n", "fn a() { b() }\n").unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("src/a.rs")).unwrap(),
            "fn a() { b() }\n"
        );
        // The file changed since it was read: refused, and left as it is.
        let refused = save(&path, "fn a() {}\n", "lost\n").unwrap_err();
        assert_eq!(refused.code, "code_file_changed");
        assert_eq!(
            std::fs::read_to_string(root.join("src/a.rs")).unwrap(),
            "fn a() { b() }\n"
        );
        assert_eq!(std::fs::read_dir(root.join("src")).unwrap().count(), 1);
        // The file turned into a link after it was checked: never written
        // through, and the link is left as it is.
        #[cfg(unix)]
        {
            std::fs::remove_file(root.join("src/a.rs")).unwrap();
            std::os::unix::fs::symlink(root.join(".env"), root.join("src/a.rs")).unwrap();
            assert!(save(&path, "KEY=1\n", "STOLEN\n").is_err());
            assert_eq!(
                std::fs::read_to_string(root.join(".env")).unwrap(),
                "KEY=1\n"
            );
        }
    }

    #[test]
    fn a_save_looks_once_more_right_before_the_rename() {
        let (_dir, root) = folder();
        let path = confined_file(&root, "src/a.rs").unwrap();
        let changed = save_with(&path, "fn a() {}\n", "mine\n", || {
            std::fs::write(root.join("src/a.rs"), "the agent's\n").unwrap();
        });
        assert_eq!(changed.unwrap_err().code, "code_file_changed");
        assert_eq!(
            std::fs::read_to_string(root.join("src/a.rs")).unwrap(),
            "the agent's\n"
        );
        assert_eq!(std::fs::read_dir(root.join("src")).unwrap().count(), 1);
    }

    #[test]
    fn a_path_out_of_the_folder_a_secret_or_a_git_file_is_refused() {
        let (_dir, root) = folder();
        for relative in [
            "../a.rs",
            "/etc/hosts",
            ".git/config",
            ".GIT/config",
            ".env",
            "src/missing.rs",
            "src",
        ] {
            assert!(confined_file(&root, relative).is_err(), "{relative}");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc/hosts", root.join("src/link")).unwrap();
            assert!(confined_file(&root, "src/link").is_err());
            // Links that stay inside the folder: to the git config, to a
            // secret, and a folder that is a link.
            std::fs::create_dir_all(root.join("docs")).unwrap();
            std::os::unix::fs::symlink("../.git/config", root.join("docs/x")).unwrap();
            std::os::unix::fs::symlink("../.env", root.join("docs/y")).unwrap();
            std::os::unix::fs::symlink(root.join("src"), root.join("alias")).unwrap();
            for relative in ["docs/x", "docs/y", "alias/a.rs"] {
                assert!(confined_file(&root, relative).is_err(), "{relative}");
            }
            assert!(confined_file(&root, "src/a.rs").is_ok());
        }
    }

    #[test]
    fn each_editor_opens_the_file_at_its_line_through_the_launcher() {
        let bin = tempfile::tempdir().unwrap();
        for name in ["code", "cursor", "zed", "xed"] {
            std::fs::write(bin.path().join(name), "").unwrap();
        }
        let path_var = bin.path().as_os_str().to_owned();
        assert_eq!(detect(Some(&path_var)).len(), 4);
        let file = Path::new("/work/p/src/a.rs");
        let expected = [
            (Editor::Vscode, "code", vec!["-g", "/work/p/src/a.rs:12"]),
            (Editor::Cursor, "cursor", vec!["-g", "/work/p/src/a.rs:12"]),
            (Editor::Zed, "zed", vec!["/work/p/src/a.rs:12"]),
            (Editor::Xcode, "xed", vec!["-l", "12", "/work/p/src/a.rs"]),
        ];
        for (editor, program, args) in expected {
            let mut launched = None;
            open_with(editor, file, 12, Some(&path_var), |program, args| {
                launched = Some((program.to_path_buf(), args.to_vec()));
                Ok(())
            })
            .unwrap();
            let (got, got_args) = launched.unwrap();
            assert_eq!(got, bin.path().join(program));
            assert_eq!(got_args, args);
        }
        // Line 0 is the first line.
        assert_eq!(Editor::Zed.arguments(file, 0), vec!["/work/p/src/a.rs:1"]);
    }

    #[test]
    fn a_missing_editor_is_said_and_nothing_starts() {
        let empty = tempfile::tempdir().unwrap();
        let path_var = empty.path().as_os_str().to_owned();
        let mut started = false;
        let error = open_with(Editor::Zed, Path::new("/x"), 1, Some(&path_var), |_, _| {
            started = true;
            Ok(())
        });
        // Only on a machine that has Zed in its usual place does this open.
        if Path::new("/Applications/Zed.app/Contents/MacOS/cli").is_file() {
            return;
        }
        assert_eq!(error.unwrap_err().code, "code_editor_missing");
        assert!(!started);
    }
}
