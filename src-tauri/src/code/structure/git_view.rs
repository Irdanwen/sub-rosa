//! A read-only view of the working folder's git for the agent (lot C3.2,
//! sixth pass, after the fifth audit): `status`, `log`, `diff` and `show`,
//! run by the app through `hermes_bridge::jailed_git`, the git the app
//! already runs on folders the jail can write. Not a third implementation of
//! git: the same layers the code review uses (the command's own
//! configuration outranks the repository's, a configuration that defines a
//! filter, a diff command, a textconv or a merge driver refuses the folder,
//! and git runs under a profile that lets it run only git and its helpers).
//!
//! Before the trust, the runtime's own git finds no repository
//! (`GIT_DIR=/dev/null`), so this is the agent's only view of the history:
//! reading the configuration runs nothing, running a program of it is what
//! the layers forbid. A repository they refuse is said so, and the person
//! can trust the folder.
//!
//! The arguments are the view's, never the agent's: a command among four, a
//! revision and a path, each checked, each given after its own separator.

use std::path::Path;

use serde::Deserialize;
use serde_json::{json, Value};

use crate::domain::types::AppError;

/// The most bytes of git's output the view returns.
pub const MAX_OUTPUT: usize = 64 * 1024;
/// The most commits `log` lists.
pub const MAX_COMMITS: u32 = 200;

/// What the agent asks.
#[derive(Debug, Default, Deserialize)]
pub struct GitRead {
    pub command: String,
    #[serde(default)]
    pub rev: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub max_count: Option<u32>,
    /// `diff`: against the index (`--cached`).
    #[serde(default)]
    pub cached: bool,
    /// `diff`: only the summary of changes (`--stat`).
    #[serde(default)]
    pub stat: bool,
    /// `diff`: only the names of the changed files.
    #[serde(default)]
    pub name_only: bool,
    /// `log` and `branch`: every branch (`--all`).
    #[serde(default)]
    pub all: bool,
    /// `grep`: the text to find (a fixed string).
    #[serde(default)]
    pub pattern: Option<String>,
}

/// The commands the view runs.
pub const COMMANDS: &[&str] = &[
    "status", "log", "diff", "show", "branch", "blame", "ls-files", "grep", "tag",
];

/// What the refusal says when the layers refuse the repository.
pub const REFUSED: &str = "Sub Rosa does not run git on this repository: its configuration names a program git would run (a filter, a diff driver, a textconv or a merge driver), or a working tree elsewhere. Tell the user; trusting the folder gives the terminal's own git back.";

fn invalid(message: &str) -> AppError {
    AppError::new("git_read_invalid", message)
}

/// A revision as the view accepts it: a name, a hash, `HEAD~2`, `a..b`,
/// never an option.
fn revision(rev: &str) -> Result<&str, AppError> {
    let ok = !rev.is_empty()
        && rev.len() <= 100
        && !rev.starts_with('-')
        && rev
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._/@^~-".contains(c));
    if ok {
        Ok(rev)
    } else {
        Err(invalid(
            "This revision is not one git_read takes: a branch, a tag, a hash, HEAD~n or a..b.",
        ))
    }
}

/// A path as the view accepts it: relative, inside the folder, no pathspec
/// magic.
fn relative_path(path: &str) -> Result<&str, AppError> {
    let ok = !path.is_empty()
        && path.len() <= 1024
        && !path.starts_with('-')
        && !path.starts_with(':')
        && !path.starts_with('/')
        && !path.contains('\0')
        && !Path::new(path)
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir));
    if ok {
        Ok(path)
    } else {
        Err(invalid(
            "This path is not one git_read takes: a path inside the working folder.",
        ))
    }
}

/// A revision, or `rev:path` (a file as it was), as `show` takes it.
fn revision_or_blob(rev: &str) -> Result<String, AppError> {
    match rev.split_once(':') {
        Some((name, path)) => Ok(format!("{}:{}", revision(name)?, relative_path(path)?)),
        None => revision(rev).map(str::to_string),
    }
}

/// The git arguments for `request`.
pub fn arguments(request: &GitRead) -> Result<Vec<String>, AppError> {
    if request.command == "show" {
        if let Some(rev) = request.rev.as_deref() {
            let shown = revision_or_blob(rev)?;
            let path = request.path.as_deref().map(relative_path).transpose()?;
            let mut args: Vec<String> = ["show", "--no-color", "--no-ext-diff", "--no-textconv"]
                .map(String::from)
                .to_vec();
            args.push("--no-show-signature".to_string());
            args.push(shown);
            args.push("--".to_string());
            args.extend(path.map(str::to_string));
            return Ok(args);
        }
    }
    let rev = request.rev.as_deref().map(revision).transpose()?;
    let path = request.path.as_deref().map(relative_path).transpose()?;
    let read = ["--no-color", "--no-ext-diff", "--no-textconv"];
    let mut args: Vec<String> = Vec::new();
    match request.command.as_str() {
        "status" => {
            if rev.is_some() {
                return Err(invalid("git_read status takes no revision."));
            }
            args.extend(
                [
                    "status",
                    "--porcelain=v1",
                    "--branch",
                    "--untracked-files=normal",
                ]
                .map(String::from),
            );
        }
        "log" => {
            let count = request.max_count.unwrap_or(30).clamp(1, MAX_COMMITS);
            args.extend(
                ["log", "--no-color", "--no-show-signature", "--date=short"].map(String::from),
            );
            args.push("--format=%h %ad %an %s".to_string());
            args.push(format!("--max-count={count}"));
            if request.all {
                args.push("--all".to_string());
            }
            args.extend(rev.map(str::to_string));
        }
        "diff" => {
            args.push("diff".to_string());
            args.extend(read.map(String::from));
            for (wanted, flag) in [
                (request.cached, "--cached"),
                (request.stat, "--stat"),
                (request.name_only, "--name-only"),
            ] {
                if wanted {
                    args.push(flag.to_string());
                }
            }
            args.extend(rev.map(str::to_string));
        }
        "branch" | "tag" | "ls-files" => {
            if rev.is_some() {
                return Err(invalid("git_read branch, tag and ls-files take no revision."));
            }
            match request.command.as_str() {
                "branch" => {
                    args.extend(["branch", "--no-color", "--list"].map(String::from));
                    if request.all {
                        args.push("--all".to_string());
                    }
                    // A branch list takes patterns, not paths.
                    return Ok(args);
                }
                "tag" => {
                    args.extend(["tag", "--list"].map(String::from));
                    return Ok(args);
                }
                _ => args.push("ls-files".to_string()),
            }
        }
        "blame" => {
            if path.is_none() {
                return Err(invalid("git_read blame needs a path."));
            }
            args.extend(["blame", "--no-textconv", "-s"].map(String::from));
            args.extend(rev.map(str::to_string));
        }
        "grep" => {
            let pattern = request
                .pattern
                .as_deref()
                .filter(|p| !p.is_empty() && p.len() <= 200 && !p.contains('\0'))
                .ok_or_else(|| invalid("git_read grep needs a pattern of 200 characters at most."))?;
            if rev.is_some() {
                return Err(invalid("git_read grep searches the working tree only."));
            }
            args.extend(
                ["grep", "-n", "-I", "--no-color", "--no-textconv", "-F", "-e"].map(String::from),
            );
            args.push(pattern.to_string());
        }
        "show" => {
            args.push("show".to_string());
            args.extend(read.map(String::from));
            args.push("--no-show-signature".to_string());
            args.push(rev.unwrap_or("HEAD").to_string());
        }
        _ => {
            return Err(invalid(
                "git_read runs status, log, diff, show, branch, blame, ls-files, grep or tag, nothing else.",
            ))
        }
    }
    args.push("--".to_string());
    args.extend(path.map(str::to_string));
    Ok(args)
}

/// Runs the view on `root` (the folder the request's token was granted).
pub fn read(root: &Path, request: &GitRead) -> Result<Value, AppError> {
    let args = arguments(request)?;
    let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
    let output = match crate::hermes_bridge::jailed_git::run(root, &borrowed) {
        Ok(output) => output,
        Err(error) if error.code == "git_unsafe_folder" => {
            return Ok(json!({"refused": true, "error": REFUSED}));
        }
        Err(error) => return Err(error),
    };
    let truncated = output.stdout.len() > MAX_OUTPUT;
    let shown = &output.stdout[..output.stdout.len().min(MAX_OUTPUT)];
    let mut answer = json!({
        "command": request.command,
        "output": String::from_utf8_lossy(shown),
        "truncated": truncated,
        "exit_code": output.status.code(),
    });
    if !output.status.success() {
        let stderr = &output.stderr[..output.stderr.len().min(4096)];
        answer["error"] = json!(String::from_utf8_lossy(stderr));
    }
    Ok(answer)
}
