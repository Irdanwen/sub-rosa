//! What the project held when the run started, in everything the review
//! does not show (audit of P5, D1): the files git ignores
//! (`node_modules/`, a build folder) and the repository's git folder (its
//! configuration, its hooks, `info/`). The person's hooks run the project's
//! code outside every jail, and husky puts `node_modules/.bin` first on
//! their `PATH`: a linter the agent rewrote there would run as them. So the
//! hooks run only when all of it is exactly as it was at the start.
//!
//! A print is every such entry, by name: its type, mode, size, modification
//! and change times, device and inode, a link's target, and the content's
//! hash for an executable or a script. The change time cannot be set back
//! by a process, so a file written and its times restored still shows.
//! Left out, a closed list: the data git reads and never runs at the top of
//! a git folder (objects but not `objects/info/`, refs, logs, the index,
//! `HEAD`'s bytes, the `*_HEAD` files, `COMMIT_EDITMSG`, `description`),
//! which the panel's own commit, stash and switch rewrite.
//!
//! Bounded in entries and in time: past either, or a folder that cannot be
//! read, there is no print, and the hooks are refused.
//!
//! The reference print is a known, clean point the person set by an
//! explicit act: when they trust the project (lot C3.2), or when a keep of
//! theirs leaves a stopped run's review empty and complete. Never at a
//! run's start (the agent could write before it), and a new run never
//! replaces it: what one run planted stays different for the next. It is
//! kept per project folder. No reference, or one that cannot be read,
//! refuses the hooks, with a sentence that says how to make one.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::Digest as _;

use super::git::Repo;
use crate::domain::types::AppError;

/// The most entries a print reads, and the longest it may take.
pub const MAX_ENTRIES: usize = 400_000;
pub const MAX_TIME: Duration = Duration::from_secs(30);
/// The extensions whose content is hashed (scripts a tool runs), besides
/// every executable file. A closed list; the change time covers the rest.
const SCRIPT_EXTENSIONS: &[&str] = &[
    "sh", "bash", "zsh", "fish", "js", "cjs", "mjs", "ts", "cts", "mts", "jsx", "tsx", "py", "rb",
    "pl", "php", "lua", "json", "toml", "yaml", "yml",
];
/// The largest file whose content is hashed: a file that must be hashed
/// and is larger refuses the print.
pub const MAX_HASHED_BYTES: u64 = 16 * 1024 * 1024;
/// Data git reads and never runs, at the top of a git folder.
const GIT_DATA: &[&str] = &[
    "objects",
    "logs",
    "refs",
    "index",
    "packed-refs",
    "ORIG_HEAD",
    "FETCH_HEAD",
    "MERGE_HEAD",
    "CHERRY_PICK_HEAD",
    "REVERT_HEAD",
    "AUTO_MERGE",
    "COMMIT_EDITMSG",
    "description",
    "index.lock",
];

fn too_large() -> AppError {
    AppError::new(
        "code_git_tree_too_large",
        "This project has too many files that git ignores to check them all (node_modules, build folders). Your hooks do not run: commit without them.",
    )
}

fn unchecked() -> AppError {
    AppError::new(
        "code_git_tree_unchecked",
        "Sub Rosa could not check every file of this project. Your hooks do not run: commit without them.",
    )
}

struct Walk {
    lines: Vec<String>,
    entries: usize,
    max_entries: usize,
    max_hashed: u64,
    deadline: Instant,
}

impl Walk {
    fn count(&mut self) -> Result<(), AppError> {
        self.entries += 1;
        if self.entries > self.max_entries {
            return Err(too_large());
        }
        if Instant::now() > self.deadline {
            return Err(too_large());
        }
        Ok(())
    }

    /// One entry at `path`, named `name`, and everything under it when it
    /// is a folder (never through a link).
    fn entry(&mut self, path: &Path, name: &str) -> Result<(), AppError> {
        self.count()?;
        let meta = std::fs::symlink_metadata(path).map_err(|_| unchecked())?;
        let kind = if meta.file_type().is_symlink() {
            "l"
        } else if meta.is_dir() {
            "d"
        } else if meta.is_file() {
            "f"
        } else {
            "o"
        };
        let mut line = format!("{name}\0{kind}\0{}", stat_line(&meta));
        match kind {
            "l" => {
                let target = std::fs::read_link(path).map_err(|_| unchecked())?;
                line.push('\0');
                line.push_str(&target.to_string_lossy());
            }
            "f" if must_hash(path, &meta) => {
                if meta.len() > self.max_hashed {
                    return Err(too_large());
                }
                line.push('\0');
                line.push_str(&hash_file(path, self.max_hashed)?);
            }
            _ => {}
        }
        self.lines.push(line);
        if kind == "d" {
            let mut children: Vec<String> = Vec::new();
            for child in std::fs::read_dir(path).map_err(|_| unchecked())? {
                let child = child.map_err(|_| unchecked())?;
                let Some(child) = child.file_name().to_str().map(str::to_string) else {
                    return Err(unchecked());
                };
                children.push(child);
            }
            children.sort();
            for child in children {
                self.entry(&path.join(&child), &format!("{name}/{child}"))?;
            }
        }
        Ok(())
    }
}

#[cfg(unix)]
fn stat_line(meta: &std::fs::Metadata) -> String {
    use std::os::unix::fs::MetadataExt as _;
    format!(
        "{:o}\0{}\0{}.{}\0{}.{}\0{}\0{}",
        meta.mode(),
        meta.size(),
        meta.mtime(),
        meta.mtime_nsec(),
        meta.ctime(),
        meta.ctime_nsec(),
        meta.dev(),
        meta.ino()
    )
}

#[cfg(not(unix))]
fn stat_line(meta: &std::fs::Metadata) -> String {
    let modified = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |time| time.as_nanos());
    format!(
        "{}\0{}\0{}",
        meta.len(),
        modified,
        meta.permissions().readonly()
    )
}

/// Whether a file's content is hashed (audit of P5, second review): an
/// executable, a file with no extension (a tool's entry point), any file
/// under a folder named `hooks` or `.bin` at any depth, whatever its mode,
/// and a script by its extension ([`SCRIPT_EXTENSIONS`]). Its size is the
/// caller's bound.
#[must_use]
pub fn must_hash(path: &Path, meta: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if meta.permissions().mode() & 0o111 != 0 {
            return true;
        }
    }
    #[cfg(not(unix))]
    let _ = meta;
    let in_tool_folder = path
        .components()
        .any(|part| matches!(part.as_os_str().to_str(), Some("hooks" | ".bin")));
    in_tool_folder
        || path.extension().is_none()
        || path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| SCRIPT_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

fn hash_file(path: &Path, max_hashed: u64) -> Result<String, AppError> {
    use std::io::Read as _;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut file = options.open(path).map_err(|_| unchecked())?;
    let mut hasher = sha2::Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut total = 0_u64;
    loop {
        let read = file.read(&mut buffer).map_err(|_| unchecked())?;
        if read == 0 {
            break;
        }
        total += read as u64;
        if total > max_hashed {
            return Err(too_large());
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// The print of `repo`'s project: every path git ignores (its folders
/// whole) and every entry of its git folders but their data.
pub fn tree_print(repo: &Repo) -> Result<String, AppError> {
    tree_print_within(repo, MAX_ENTRIES, MAX_TIME, MAX_HASHED_BYTES)
}

/// [`tree_print`] within the given bounds.
pub fn tree_print_within(
    repo: &Repo,
    max_entries: usize,
    max_time: Duration,
    max_hashed: u64,
) -> Result<String, AppError> {
    let mut walk = Walk {
        lines: Vec::new(),
        entries: 0,
        max_entries,
        max_hashed,
        deadline: Instant::now() + max_time,
    };
    let top = repo.location.toplevel.clone();
    let ignored = repo
        .read(&[
            "ls-files",
            "-z",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
        ])
        .map_err(|_| unchecked())?;
    let mut names: Vec<String> = Vec::new();
    for name in ignored
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
    {
        let name = std::str::from_utf8(name).map_err(|_| unchecked())?;
        names.push(name.trim_end_matches('/').to_string());
    }
    names.sort();
    for name in names {
        if super::git::plain(Path::new(&name)).as_deref() != Some(name.as_str()) {
            return Err(unchecked());
        }
        walk.entry(&top.join(&name), &format!("ignored:{name}"))?;
    }
    let mut folders: Vec<PathBuf> = vec![repo.location.git_dir.clone()];
    if repo.location.common_dir != repo.location.git_dir {
        folders.push(repo.location.common_dir.clone());
    }
    for (index, folder) in folders.iter().enumerate() {
        git_folder(&mut walk, folder, &format!("git{index}"))?;
    }
    let mut hasher = sha2::Sha256::new();
    for line in &walk.lines {
        hasher.update((line.len() as u64).to_le_bytes());
        hasher.update(line.as_bytes());
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// A git folder's entries but its data ([`GIT_DATA`]); `objects/info/` is
/// not data (alternates), and `HEAD` counts by its type alone (a switch
/// rewrites it).
fn git_folder(walk: &mut Walk, folder: &Path, label: &str) -> Result<(), AppError> {
    walk.count()?;
    let meta = std::fs::symlink_metadata(folder).map_err(|_| unchecked())?;
    if !meta.is_dir() {
        return Err(unchecked());
    }
    let mut children: Vec<String> = Vec::new();
    for child in std::fs::read_dir(folder).map_err(|_| unchecked())? {
        let child = child.map_err(|_| unchecked())?;
        let Some(child) = child.file_name().to_str().map(str::to_string) else {
            return Err(unchecked());
        };
        children.push(child);
    }
    children.sort();
    for child in children {
        let path = folder.join(&child);
        let name = format!("{label}:{child}");
        if child == "objects" {
            let info = path.join("info");
            if std::fs::symlink_metadata(&info).is_ok() {
                walk.entry(&info, &format!("{name}/info"))?;
            }
            continue;
        }
        if child == "HEAD" {
            walk.count()?;
            let kind = std::fs::symlink_metadata(&path)
                .map(|meta| meta.file_type().is_file())
                .map_err(|_| unchecked())?;
            walk.lines.push(format!("{name}\0{kind}"));
            continue;
        }
        if GIT_DATA.contains(&child.as_str()) {
            continue;
        }
        walk.entry(&path, &name)?;
    }
    Ok(())
}

/// The print kept when a run starts, or why there is none.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Baseline {
    pub print: Option<String>,
    /// The refusal's code when no print could be taken.
    pub error: Option<String>,
    pub at: String,
}

fn baseline_path(data: &Path, folder: &Path) -> PathBuf {
    let folder = folder
        .canonicalize()
        .unwrap_or_else(|_| folder.to_path_buf());
    let digest: String = sha2::Sha256::digest(folder.to_string_lossy().as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    data.join("code-git-panel")
        .join("references")
        .join(format!("{}.json", &digest[..32]))
}

/// Records the print of `folder`'s project as its reference, at an explicit
/// act of the person's (they trust the project; their keep left a stopped
/// run's review empty and complete): never by itself at a run's start. A
/// folder in no repository the panel writes to has nothing to record. A
/// print that cannot be taken is recorded as such, which refuses the hooks.
pub fn record(data: &Path, folder: &Path) {
    // With the identity file, as at the commit: the same ignore rules.
    let Ok(repo) = Repo::open(folder, Some(data)) else {
        return;
    };
    let (print, error) = match tree_print(&repo) {
        Ok(print) => (Some(print), None),
        Err(error) => (None, Some(error.code)),
    };
    let baseline = Baseline {
        print,
        error,
        at: chrono::Utc::now().to_rfc3339(),
    };
    let path = baseline_path(data, folder);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(bytes) = serde_json::to_vec(&baseline) {
        let temporary = path.with_extension("json.tmp");
        if std::fs::write(&temporary, bytes).is_ok() {
            let _ = std::fs::rename(temporary, &path);
        }
    }
}

/// The project's reference print: refused when there is none, or none
/// could be taken then.
pub fn load(data: &Path, folder: &Path) -> Result<String, AppError> {
    let missing = || {
        AppError::new(
            "code_git_no_baseline",
            "Sub Rosa has no reference point for this project, so it cannot tell what changed. Trust the project, or keep every change of a stopped run in Changes, then commit with your hooks.",
        )
    };
    let bytes = std::fs::read(baseline_path(data, folder)).map_err(|_| missing())?;
    let baseline: Baseline = serde_json::from_slice(&bytes).map_err(|_| missing())?;
    match (baseline.print, baseline.error) {
        (Some(print), None) => Ok(print),
        (_, Some(code)) if code == "code_git_tree_too_large" => Err(too_large()),
        _ => Err(unchecked()),
    }
}
