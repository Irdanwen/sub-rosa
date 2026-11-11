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
//! The arguments are the view's, never the agent's: a command among nine, a
//! revision and a path, each checked, each given after its own separator.
//!
//! **Secrets** (security review of the sixth pass). A file whose name is in
//! the app's one table of secrets (`path_confinement::is_secret_file`,
//! ADR-0140) never has its content shown: a path that names one is refused;
//! a command that shows contents (`diff`, `show`, `grep`) gets the table's
//! `:(exclude)` pathspecs (`path_confinement::secret_pathspecs`) and its
//! output is filtered again, file by file, a section whose file cannot be
//! told dropped; a revision must name a commit (a blob or a tree by its id
//! would show a secret's bytes past every name). Names alone (`status`,
//! `ls-files`, `--stat`) are shown, as the code review shows them.
//!
//! MERGE WITH C3.5: when the lot that serves `read_file` (and its TEE
//! condition) lands, this view must take its rule for secrets from the same
//! place, so that a secret's content reaches the model through `git_read`
//! exactly when, and to the model, that `read_file` would serve it, never
//! more. Since the seventh pass (sixth audit, F1) that place compares names
//! as the disk does (`path_confinement::fold_name`: Unicode case folding and
//! normalization, `ſecrets.json` is `secrets.json` on APFS): C3.5's check of
//! a path served by `read_file` must go through the same `is_secret_file`,
//! never a `to_lowercase` of its own, or a folded name reads a secret there.
//!
//! The view is bounded to the working folder (sixth audit, I): every
//! pathspec is read from it (`.` when the request names none, `rev:./path`
//! for a file as it was), so a folder inside a bigger repository shows none
//! of its neighbours. It reads at most `MAX_READ` bytes of git's output and
//! stops git there (J). It knows a secret by its name only: a `.env`
//! renamed `config.txt` in the history is shown under that name. Off macOS,
//! where the jail does not engage, git runs without the Seatbelt profile
//! (`jailed_git`'s third layer), under the first two only.

use std::path::Path;

use serde::Deserialize;
use serde_json::{json, Value};

use crate::domain::types::AppError;

/// The most bytes of git's output the view returns.
pub const MAX_OUTPUT: usize = 64 * 1024;
/// The most bytes of git's output the view reads before stopping git: room
/// for the secrets' sections it filters out, and a bound on the memory a
/// request takes.
pub const MAX_READ: usize = 4 * MAX_OUTPUT;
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

/// The pathspec of a request that names no path: the working folder, so a
/// folder inside a bigger repository never shows its neighbours (sixth
/// audit, I). Git reads it from the folder it runs in (`-C`), which is the
/// working folder, not the repository's top.
const HERE: &str = ".";

/// The commands the view runs.
pub const COMMANDS: &[&str] = &[
    "status", "log", "diff", "show", "branch", "blame", "ls-files", "grep", "tag",
];

/// What the refusal says when the layers refuse the repository.
pub const REFUSED: &str = "Sub Rosa does not run git on this repository: its configuration names a program git would run (a filter, a diff driver, a textconv or a merge driver), or a working tree elsewhere. Tell the user; trusting the folder gives the terminal's own git back.";

fn invalid(message: &str) -> AppError {
    AppError::new("git_read_invalid", message)
}

fn secret() -> AppError {
    AppError::new(
        "git_read_secret",
        "This file is a secret by its name: git_read never shows its content.",
    )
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
    if !ok {
        return Err(invalid(
            "This path is not one git_read takes: a path inside the working folder.",
        ));
    }
    if crate::path_confinement::is_secret_file(Path::new(path)) {
        return Err(secret());
    }
    Ok(path)
}

/// The revisions `request` names, each endpoint of `a..b` and `a...b`
/// apart, and the name before `rev:path`.
fn endpoints(request: &GitRead) -> Vec<String> {
    let Some(rev) = request.rev.as_deref() else {
        return Vec::new();
    };
    let rev = rev.split_once(':').map_or(rev, |(name, _)| name);
    rev.split("...")
        .flat_map(|part| part.split(".."))
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

/// The names of the files a patch section's header line names, or `None`
/// when they cannot be told (a quoted name): the section is then dropped.
fn section_names(header: &str) -> Option<Vec<String>> {
    if let Some(rest) = header
        .strip_prefix("diff --cc ")
        .or_else(|| header.strip_prefix("diff --combined "))
    {
        return (!rest.contains('"')).then(|| vec![rest.to_string()]);
    }
    let rest = header.strip_prefix("diff --git ")?;
    if rest.contains('"') || !rest.starts_with("a/") {
        return None;
    }
    // Every way the line can split into `a/X b/Y` counts: a name with
    // " b/" in it is read both ways.
    let names: Vec<String> = rest
        .match_indices(" b/")
        .flat_map(|(at, _)| [rest[2..at].to_string(), rest[at + 3..].to_string()])
        .collect();
    (!names.is_empty()).then_some(names)
}

/// `text` without the patch sections of secret files (or of files whose
/// names cannot be told), and how many it left out.
fn without_secret_sections(text: &str) -> (String, usize) {
    let mut kept = String::new();
    let mut dropping = false;
    let mut dropped = 0;
    for line in text.split_inclusive('\n') {
        if line.starts_with("diff --git ")
            || line.starts_with("diff --cc ")
            || line.starts_with("diff --combined ")
        {
            dropping = section_names(line.trim_end_matches('\n')).is_none_or(|names| {
                names
                    .iter()
                    .any(|name| crate::path_confinement::is_secret_file(Path::new(name)))
            });
            dropped += usize::from(dropping);
        }
        if !dropping {
            kept.push_str(line);
        }
    }
    (kept, dropped)
}

/// The section filter, for the tests.
#[cfg(test)]
pub fn filter_for_tests(text: &str) -> (String, usize) {
    without_secret_sections(text)
}

/// `git grep --null` output (`path\0line:text`) without the lines of secret
/// files, as `path:line:text`, and how many it left out.
fn without_secret_lines(text: &str) -> (String, usize) {
    let mut kept = String::new();
    let mut dropped = 0;
    for line in text.split_inclusive('\n') {
        let Some((path, rest)) = line.split_once('\0') else {
            dropped += 1;
            continue;
        };
        if crate::path_confinement::is_secret_file(Path::new(path)) {
            dropped += 1;
            continue;
        }
        kept.push_str(path);
        kept.push(':');
        kept.push_str(&rest.replace('\0', ":"));
    }
    (kept, dropped)
}

/// A revision, or `rev:path` (a file as it was), as `show` takes it. The
/// path is read from the working folder (`rev:./path`), never from the
/// repository's top: a folder inside a bigger repository sees only itself
/// (sixth audit, I).
fn revision_or_blob(rev: &str) -> Result<String, AppError> {
    match rev.split_once(':') {
        Some((name, path)) => Ok(format!("{}:./{}", revision(name)?, relative_path(path)?)),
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
            let blob = shown.contains(':');
            args.push(shown);
            if !blob {
                args.push("--".to_string());
                args.push(path.unwrap_or(HERE).to_string());
                args.extend(crate::path_confinement::secret_pathspecs());
            }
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
                [
                    "grep",
                    "--null",
                    "-n",
                    "-I",
                    "--no-color",
                    "--no-textconv",
                    "-F",
                    "-e",
                ]
                .map(String::from),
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
    args.push(path.unwrap_or(HERE).to_string());
    if matches!(request.command.as_str(), "diff" | "show" | "grep") {
        args.extend(crate::path_confinement::secret_pathspecs());
    }
    Ok(args)
}

/// Runs the view on `root` (the folder the request's token was granted).
pub fn read(root: &Path, request: &GitRead) -> Result<Value, AppError> {
    let args = arguments(request)?;
    // Every revision names a commit: a blob or a tree by its id would show
    // a secret's bytes past every name.
    for endpoint in endpoints(request) {
        let commit = format!("{endpoint}^{{commit}}");
        let verified = match crate::hermes_bridge::jailed_git::run(
            root,
            &["rev-parse", "--verify", "--quiet", &commit],
        ) {
            Ok(output) => output.status.success(),
            Err(error) if error.code == "git_unsafe_folder" => {
                return Ok(json!({"refused": true, "error": REFUSED}));
            }
            Err(error) => return Err(error),
        };
        if !verified {
            return Err(invalid(
                "This revision does not name a commit here: git_read takes a branch, a tag, a commit, HEAD~n or a..b.",
            ));
        }
    }
    let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
    // Read up to `MAX_READ` and no further, git stopped there (sixth
    // audit, J): a 300 MB file in a commit costs no more than this.
    let (output, cut) =
        match crate::hermes_bridge::jailed_git::run_capped(root, &borrowed, MAX_READ) {
            Ok(read) => read,
            Err(error) if error.code == "git_unsafe_folder" => {
                return Ok(json!({"refused": true, "error": REFUSED}));
            }
            Err(error) => return Err(error),
        };
    // Filtered again, file by file, whatever the pathspecs left. A line the
    // cap cut is left out whole.
    let mut read = output.stdout.as_slice();
    if cut {
        read = read
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map_or(&[][..], |at| &read[..=at]);
    }
    let text = String::from_utf8_lossy(read).into_owned();
    let (text, withheld) = match request.command.as_str() {
        "diff" | "show" => without_secret_sections(&text),
        "grep" => without_secret_lines(&text),
        _ => (text, 0),
    };
    let truncated = cut || text.len() > MAX_OUTPUT;
    let mut end = text.len().min(MAX_OUTPUT);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut answer = json!({
        "command": request.command,
        "output": &text[..end],
        "truncated": truncated,
        // Stopped at the cap: git's own exit says nothing of the request.
        "exit_code": if cut { None } else { output.status.code() },
    });
    if withheld > 0 {
        answer["secrets_withheld"] = json!(withheld);
    }
    if !output.status.success() && !cut {
        let stderr = &output.stderr[..output.stderr.len().min(4096)];
        answer["error"] = json!(String::from_utf8_lossy(stderr));
    }
    Ok(answer)
}
