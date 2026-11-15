//! The git panel's git (lot C5.1): the person's repository, written by the
//! app at their request, through `repo_git::on_repository` only. Every
//! command here names its git folder and its working tree, runs no hook
//! (unless the person asked for theirs on one commit), no filter, no
//! fsmonitor, reads no attribute, and stops looking for a repository above
//! the working tree.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;

use crate::code::repo_git::{self, Hooks, Location};
use crate::domain::types::AppError;

/// Settings the panel adds to `repo_git`'s neutral ones: no background
/// work started by a commit (`gc --auto`, maintenance), no advice text.
const PANEL_OVERRIDES: &[(&str, &str)] = &[
    ("gc.auto", "0"),
    ("maintenance.auto", "false"),
    ("advice.detachedHead", "false"),
    ("core.quotePath", "false"),
];

/// How long a commit that runs the person's hooks may take (their tests,
/// say); every other command has `repo_git::GIT_LIMIT`.
const HOOKS_LIMIT: Duration = Duration::from_secs(600);
/// The most entries the status lists.
pub const MAX_ENTRIES: usize = 2_000;
const MAX_BRANCHES: usize = 500;
const MAX_STASHES: usize = 200;
/// The longest commit message the panel takes.
pub const MAX_MESSAGE_BYTES: usize = 64 * 1024;

fn failed(message: impl Into<String>) -> AppError {
    AppError::new("code_git_failed", message)
}

/// The person's repository around a folder, as the app located it
/// (`repo_git::locate`), and the folder's place in it.
pub struct Repo {
    pub location: Location,
    /// The granted folder relative to the working tree's top (`""` at the
    /// top), `/`-separated.
    pub prefix: String,
    /// A configuration the app wrote with the person's name, address and
    /// ignore file, read by git as the global one.
    identity: Option<PathBuf>,
    /// The person signs their commits (their global configuration).
    pub signs_globally: bool,
}

impl Repo {
    /// The repository around `folder`, or a refusal: none there, or one the
    /// app will not read (`repo_git::inspect`). `data` is where the identity
    /// file is written (the app's data folder, outside the jail).
    pub fn open(folder: &Path, data: Option<&Path>) -> Result<Self, AppError> {
        let folder = folder
            .canonicalize()
            .map_err(|error| failed(error.to_string()))?;
        let location = match repo_git::inspect(&folder) {
            Ok(location) => location,
            Err(None) => {
                return Err(AppError::new(
                    "code_git_no_repository",
                    "This folder is not in a git repository.",
                ))
            }
            Err(Some(_)) => {
                return Err(AppError::new(
                    "code_git_unsafe_repository",
                    "This repository's layout points outside it, so Sub Rosa does not write to it. Use your own git here.",
                ))
            }
        };
        let prefix = folder
            .strip_prefix(&location.toplevel)
            .ok()
            .and_then(|rest| {
                if rest.as_os_str().is_empty() {
                    Some(String::new())
                } else {
                    plain(rest)
                }
            })
            .ok_or_else(|| {
                AppError::new("code_git_failed", "The folder is outside its repository.")
            })?;
        let (name, email, signs) = repo_git::person_identity();
        let identity = match data {
            Some(data) => Some(write_identity(data, name.as_deref(), email.as_deref())?),
            None => None,
        };
        Ok(Self {
            location,
            prefix,
            identity,
            signs_globally: signs,
        })
    }

    /// The repository-relative name of `name`, relative to the granted
    /// folder.
    pub fn in_repository(&self, name: &str) -> String {
        if self.prefix.is_empty() {
            name.to_string()
        } else {
            format!("{}/{name}", self.prefix)
        }
    }

    fn git(&self, hooks: Hooks, writes_tree: bool) -> std::process::Command {
        let mut command = repo_git::on_repository(
            &self.location,
            self.identity.as_deref(),
            PANEL_OVERRIDES,
            hooks,
            writes_tree,
        );
        // A name is a name, never a pattern; not for the person's own
        // commit (their hooks inherit what git has, `Hooks::Theirs`).
        if hooks == Hooks::Off {
            command.env("GIT_LITERAL_PATHSPECS", "1");
        }
        command
    }

    /// Runs git; `Err` with git's own words when it fails.
    fn run_with(
        &self,
        args: &[&str],
        input: Option<&[u8]>,
        hooks: Hooks,
        writes_tree: bool,
    ) -> Result<Vec<u8>, AppError> {
        let limit = match hooks {
            Hooks::Off => repo_git::GIT_LIMIT,
            Hooks::Theirs => HOOKS_LIMIT,
        };
        let mut command = self.git(hooks, writes_tree);
        command.args(args);
        let output =
            repo_git::output_within(&mut command, input, limit, repo_git::DEFAULT_OUTPUT_BYTES)
                .map_err(|error| failed(error.to_string()))?;
        if !output.status.success() {
            return Err(failed(
                String::from_utf8_lossy(&output.stderr).trim().to_string(),
            ));
        }
        Ok(output.stdout)
    }

    pub(crate) fn read(&self, args: &[&str]) -> Result<Vec<u8>, AppError> {
        self.run_with(args, None, Hooks::Off, false)
    }

    /// The exit status alone (for `--quiet` questions), `None` when git
    /// could not run.
    fn status_of(&self, args: &[&str]) -> Option<i32> {
        let mut command = self.git(Hooks::Off, false);
        command.args(args);
        repo_git::output(&mut command)
            .ok()
            .and_then(|output| output.status.code())
    }

    /// Every name the index holds is a plain relative name outside any
    /// `.git`: an index the agent wrote (outside the jail, or before it)
    /// may name `../.ssh/key`, which a later command would read. Refused
    /// otherwise, before anything uses the index.
    pub fn index_is_plain(&self) -> Result<(), AppError> {
        let out = self.read(&["ls-files", "-z", "--cached", "--full-name"])?;
        for name in out.split(|byte| *byte == 0).filter(|name| !name.is_empty()) {
            let is_plain = std::str::from_utf8(name)
                .ok()
                .and_then(|name| plain(Path::new(name)))
                .is_some_and(|name| !enters_git(&name));
            if !is_plain {
                return Err(AppError::new(
                    "code_git_index_unsafe",
                    "This repository's index names a file outside it, so Sub Rosa does not use it. Check the repository with your own git.",
                ));
            }
        }
        Ok(())
    }
}

/// A path as the panel names it: relative, `/`-separated, plain names only
/// (no `..`, no root, no `.`): `None` otherwise.
pub fn plain(path: &Path) -> Option<String> {
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            std::path::Component::Normal(name) => parts.push(name.to_str()?.to_string()),
            _ => return None,
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Whether a name goes through a folder named `.git`, in any case.
pub fn enters_git(name: &str) -> bool {
    name.split('/').any(|part| {
        crate::path_confinement::fold_name(part) == crate::path_confinement::fold_name(".git")
    })
}

/// Writes the identity configuration under `<data>/code-git-panel/`, owner
/// only, and returns its path.
fn write_identity(
    data: &Path,
    name: Option<&str>,
    email: Option<&str>,
) -> Result<PathBuf, AppError> {
    let dir = data.join("code-git-panel");
    std::fs::create_dir_all(&dir).map_err(|error| failed(error.to_string()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|error| failed(error.to_string()))?;
    }
    let excludes = dir.join("global-excludes");
    std::fs::write(&excludes, repo_git::global_excludes().unwrap_or_default())
        .map_err(|error| failed(error.to_string()))?;
    let mut config = format!(
        "[core]\n\texcludesFile = {}\n",
        quoted(&excludes.to_string_lossy())
    );
    if name.is_some() || email.is_some() {
        config.push_str("[user]\n");
        if let Some(name) = name {
            config.push_str(&format!("\tname = {}\n", quoted(name)));
        }
        if let Some(email) = email {
            config.push_str(&format!("\temail = {}\n", quoted(email)));
        }
    }
    let path = dir.join("identity-config");
    std::fs::write(&path, config).map_err(|error| failed(error.to_string()))?;
    Ok(path)
}

/// A value quoted for a git configuration file, newlines dropped.
fn quoted(value: &str) -> String {
    let mut out = String::from("\"");
    for ch in value.chars() {
        match ch {
            '"' | '\\' => {
                out.push('\\');
                out.push(ch);
            }
            '\n' | '\r' | '\0' => {}
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// One file of the status.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    /// Relative to the working tree's top.
    pub path: String,
    /// A rename's or a copy's source.
    pub from: Option<String>,
    /// Git's letter for the index (`.` unchanged, `M`, `A`, `D`, `R`, ...).
    pub index: String,
    /// Git's letter for the working tree.
    pub worktree: String,
    pub untracked: bool,
    pub conflicted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Branch {
    pub name: String,
    pub current: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stash {
    /// `stash@{n}`'s `n`.
    pub index: u32,
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub branch: Option<String>,
    pub detached: bool,
    pub head: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub entries: Vec<Entry>,
    pub truncated: bool,
    pub branches: Vec<Branch>,
    pub stashes: Vec<Stash>,
}

/// Reads `git status --porcelain=v2 -z --branch` output.
pub fn parse_status(out: &[u8]) -> Status {
    let mut status = Status::default();
    let mut fields = out.split(|byte| *byte == 0).peekable();
    while let Some(record) = fields.next() {
        if record.is_empty() {
            continue;
        }
        let text = String::from_utf8_lossy(record).into_owned();
        if let Some(rest) = text.strip_prefix("# ") {
            let (key, value) = rest.split_once(' ').unwrap_or((rest, ""));
            match key {
                "branch.oid" if value != "(initial)" => status.head = Some(value.to_string()),
                "branch.head" => {
                    if value == "(detached)" {
                        status.detached = true;
                    } else {
                        status.branch = Some(value.to_string());
                    }
                }
                "branch.upstream" => status.upstream = Some(value.to_string()),
                "branch.ab" => {
                    for part in value.split(' ') {
                        if let Some(n) = part.strip_prefix('+') {
                            status.ahead = n.parse().unwrap_or(0);
                        } else if let Some(n) = part.strip_prefix('-') {
                            status.behind = n.parse().unwrap_or(0);
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        let entry = match text.as_bytes().first() {
            Some(b'1') => text
                .splitn(9, ' ')
                .nth(8)
                .map(|path| (path.to_string(), None, &text[2..4], false)),
            Some(b'2') => {
                let path = text.splitn(10, ' ').nth(9).map(str::to_string);
                // The source follows as the next field.
                let from = fields
                    .next()
                    .map(|from| String::from_utf8_lossy(from).into_owned());
                path.map(|path| (path, from, &text[2..4], false))
            }
            Some(b'u') => text
                .splitn(11, ' ')
                .nth(10)
                .map(|path| (path.to_string(), None, &text[2..4], true)),
            Some(b'?') => {
                if status.entries.len() >= MAX_ENTRIES {
                    status.truncated = true;
                    continue;
                }
                status.entries.push(Entry {
                    path: text[2..].to_string(),
                    from: None,
                    index: ".".into(),
                    worktree: "?".into(),
                    untracked: true,
                    conflicted: false,
                });
                continue;
            }
            _ => None,
        };
        let Some((path, from, letters, conflicted)) = entry else {
            continue;
        };
        if status.entries.len() >= MAX_ENTRIES {
            status.truncated = true;
            continue;
        }
        let mut letters = letters.chars();
        status.entries.push(Entry {
            path,
            from,
            index: letters.next().unwrap_or('.').to_string(),
            worktree: letters.next().unwrap_or('.').to_string(),
            untracked: false,
            conflicted,
        });
    }
    status
}

/// The repository's status, branches and stashes.
pub fn status(repo: &Repo) -> Result<Status, AppError> {
    let out = repo.read(&[
        "status",
        "--porcelain=v2",
        "-z",
        "--branch",
        "--untracked-files=all",
        "--ignore-submodules=all",
        "--no-renames",
    ])?;
    let mut status = parse_status(&out);
    status.branches = branches(repo)?;
    status.stashes = stashes(repo)?;
    Ok(status)
}

pub fn branches(repo: &Repo) -> Result<Vec<Branch>, AppError> {
    let out = repo.read(&[
        "for-each-ref",
        "--format=%(HEAD)%00%(refname)",
        "refs/heads",
    ])?;
    let mut list = Vec::new();
    for line in String::from_utf8_lossy(&out).lines() {
        let Some((head, name)) = line.split_once('\0') else {
            continue;
        };
        let Some(name) = name.strip_prefix("refs/heads/") else {
            continue;
        };
        if list.len() == MAX_BRANCHES {
            break;
        }
        list.push(Branch {
            name: name.to_string(),
            current: head == "*",
        });
    }
    Ok(list)
}

pub fn stashes(repo: &Repo) -> Result<Vec<Stash>, AppError> {
    // No stash ref yet is no stash, not an error.
    if repo.status_of(&["rev-parse", "--verify", "--quiet", "refs/stash"]) != Some(0) {
        return Ok(Vec::new());
    }
    let out = repo.read(&["stash", "list", "--format=%gd%x1f%gs"])?;
    let mut list = Vec::new();
    for line in String::from_utf8_lossy(&out).lines() {
        let Some((reference, message)) = line.split_once('\u{1f}') else {
            continue;
        };
        let Some(index) = reference
            .strip_prefix("stash@{")
            .and_then(|rest| rest.strip_suffix('}'))
            .and_then(|n| n.parse().ok())
        else {
            continue;
        };
        if list.len() == MAX_STASHES {
            break;
        }
        list.push(Stash {
            index,
            message: message.to_string(),
        });
    }
    Ok(list)
}

/// Names a gesture of the person's may act on: plain, relative, outside
/// `.git`, and listed by the status now (a closed list: no name the
/// request makes up).
fn listed(repo: &Repo, paths: &[String]) -> Result<Vec<String>, AppError> {
    let status = status(repo)?;
    let mut out = Vec::new();
    for path in paths {
        let is_plain = plain(Path::new(path)).is_some_and(|name| &name == path);
        let known = status
            .entries
            .iter()
            .any(|entry| &entry.path == path || entry.from.as_ref() == Some(path));
        if !is_plain || enters_git(path) || !known {
            return Err(AppError::new(
                "code_git_path_refused",
                "This file is not one the repository lists as changed.",
            ));
        }
        out.push(path.clone());
    }
    Ok(out)
}

fn refuse_filtered(repo: &Repo, paths: &[String]) -> Result<(), AppError> {
    if repo_git::filtered_paths(&repo.location, paths).is_empty() {
        return Ok(());
    }
    Err(AppError::new(
        "code_git_filtered",
        "This file goes through a filter of the repository (Git LFS, for example). Stage it with your own git.",
    ))
}

/// Stages whole files (their content now), or takes them out of the index.
pub fn stage(repo: &Repo, paths: &[String], staged: bool) -> Result<(), AppError> {
    if paths.is_empty() {
        return Ok(());
    }
    repo.index_is_plain()?;
    let paths = listed(repo, paths)?;
    let mut args: Vec<&str> = Vec::new();
    if staged {
        refuse_filtered(repo, &paths)?;
        args.extend(["add", "--all", "--"]);
    } else if repo.status_of(&["rev-parse", "--verify", "--quiet", "HEAD"]) == Some(0) {
        args.extend(["reset", "--quiet", "HEAD", "--"]);
    } else {
        // No commit yet: out of the index is out of it.
        args.extend(["rm", "--cached", "--quiet", "--"]);
    }
    args.extend(paths.iter().map(String::as_str));
    repo.run_with(&args, None, Hooks::Off, false).map(|_| ())
}

/// Stages one hunk of a file (the review's "Keep", lot C2.2, when the
/// person stages what they keep): `patch` (a unified diff of that hunk
/// alone, `--- a` / `+++ b`) applied to what the index holds for the file,
/// never to the disk. Refused when it does not apply there (the index
/// holds something else than the review's start), for a file in conflict,
/// a filtered one, or one that is not text.
pub fn stage_patch(repo: &Repo, name: &str, patch: &str, mode: &str) -> Result<(), AppError> {
    repo.index_is_plain()?;
    let path = repo.in_repository(name);
    if plain(Path::new(&path)).as_deref() != Some(path.as_str()) || enters_git(&path) {
        return Err(AppError::new(
            "code_git_path_refused",
            "This file is not one the repository lists as changed.",
        ));
    }
    if !matches!(mode, "100644" | "100755") {
        return Err(not_staged());
    }
    refuse_filtered(repo, std::slice::from_ref(&path))?;
    let listed = repo.read(&["ls-files", "-s", "-z", "--", &path])?;
    let mut entries = listed
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
        .map(|entry| String::from_utf8_lossy(entry).into_owned());
    let (index_mode, current) = match (entries.next(), entries.next()) {
        (None, _) => (mode.to_string(), String::new()),
        (Some(entry), None) => {
            let (meta, _) = entry.split_once('\t').ok_or_else(not_staged)?;
            let mut meta = meta.split(' ');
            let (Some(entry_mode), Some(oid), Some("0")) = (meta.next(), meta.next(), meta.next())
            else {
                return Err(conflicted());
            };
            let bytes = repo.read(&["cat-file", "blob", oid])?;
            (
                entry_mode.to_string(),
                String::from_utf8(bytes).map_err(|_| not_staged())?,
            )
        }
        // More than one stage: a conflict.
        (Some(_), Some(_)) => return Err(conflicted()),
    };
    let parsed = diffy::Patch::from_str(patch).map_err(|_| not_staged())?;
    let content = diffy::apply(&current, &parsed).map_err(|_| not_staged())?;
    let oid = repo.run_with(
        &["hash-object", "-w", "--no-filters", "--stdin"],
        Some(content.as_bytes()),
        Hooks::Off,
        false,
    )?;
    let oid = String::from_utf8_lossy(&oid).trim().to_string();
    if oid.is_empty() || !oid.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return Err(AppError::new(
            "code_git_failed",
            "git did not store the part.",
        ));
    }
    let mode = if matches!(index_mode.as_str(), "100644" | "100755") {
        index_mode
    } else {
        mode.to_string()
    };
    let info = format!("{mode},{oid},{path}");
    repo.run_with(
        &["update-index", "--add", "--cacheinfo", &info],
        None,
        Hooks::Off,
        false,
    )
    .map(|_| ())
}

fn not_staged() -> AppError {
    AppError::new(
        "code_git_hunk_not_staged",
        "This part does not apply to what is staged for this file. Stage the whole file from the git panel, or with your own git.",
    )
}

fn conflicted() -> AppError {
    AppError::new(
        "code_git_conflicted",
        "This file is in a merge conflict. Resolve it with your own git first.",
    )
}

/// Whether the repository signs commits (its configuration or the
/// person's global one): the panel then refuses, rather than make an
/// unsigned commit with signing's program switched off.
pub fn signs(repo: &Repo) -> bool {
    if repo.signs_globally {
        return true;
    }
    // Exit 1: not set. 0: printed. Anything else: unreadable, so refused.
    let mut command = repo.git(Hooks::Off, false);
    command.args(["config", "--bool", "--get", "commit.gpgsign"]);
    match repo_git::output(&mut command) {
        Ok(output) if output.status.code() == Some(1) => false,
        Ok(output) if output.status.success() => {
            String::from_utf8_lossy(&output.stdout).trim() != "false"
        }
        _ => true,
    }
}

/// A commit message the panel accepts: not empty once trimmed, no NUL,
/// at most [`MAX_MESSAGE_BYTES`].
pub fn checked_message(message: &str) -> Result<&str, AppError> {
    let message = message.trim();
    if message.is_empty() {
        return Err(AppError::new(
            "code_git_message_empty",
            "Write a commit message first.",
        ));
    }
    if message.len() > MAX_MESSAGE_BYTES || message.contains('\0') {
        return Err(AppError::new(
            "code_git_message_invalid",
            "This commit message is too long.",
        ));
    }
    Ok(message)
}

/// Commits what is staged, with `message`, and returns the new commit.
/// The caller has checked the review's gate (`gate::blockers`) and, for
/// `Hooks::Theirs`, the project's trust.
pub fn commit(repo: &Repo, message: &str, hooks: Hooks) -> Result<String, AppError> {
    let message = checked_message(message)?;
    repo.index_is_plain()?;
    if signs(repo) {
        return Err(AppError::new(
            "code_git_signing",
            "This repository signs its commits, and Sub Rosa does not run your signing program. Commit from your own terminal.",
        ));
    }
    // 1: something is staged. 0: nothing. Anything else: git failed.
    match repo.status_of(&[
        "diff",
        "--cached",
        "--quiet",
        "--no-ext-diff",
        "--ignore-submodules=all",
    ]) {
        Some(1) => {}
        Some(0) => {
            return Err(AppError::new(
                "code_git_nothing_staged",
                "Nothing is staged. Stage a change first.",
            ))
        }
        _ => {
            return Err(AppError::new(
                "code_git_failed",
                "git could not compare the index with the last commit.",
            ))
        }
    }
    let mut args = vec!["commit", "--quiet", "--cleanup=strip", "--file=-"];
    if hooks == Hooks::Off {
        // `core.hooksPath` is already on the null device: this says it twice.
        args.push("--no-verify");
    }
    repo.run_with(&args, Some(message.as_bytes()), hooks, false)
        .map_err(|error| {
            if error.message.contains("Author identity unknown")
                || error.message.contains("empty ident")
            {
                AppError::new(
                    "code_git_identity",
                    "Git does not know your name and email. Set them with git config --global user.name and user.email, then commit again.",
                )
            } else {
                error
            }
        })?;
    let head = repo.read(&["rev-parse", "--verify", "HEAD"])?;
    Ok(String::from_utf8_lossy(&head).trim().to_string())
}

/// A print of the working tree and the index as they are now: git's
/// status, every tracked file's difference from the last commit (or the
/// index's content without one), and the content of every untracked file
/// that is not ignored. Two prints differ when a file changed between them.
pub fn worktree_print(repo: &Repo) -> Result<String, AppError> {
    use sha2::Digest as _;
    let mut hasher = sha2::Sha256::new();
    let mut part = |bytes: &[u8]| {
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    };
    part(&repo.read(&[
        "status",
        "--porcelain=v2",
        "-z",
        "--untracked-files=all",
        "--ignore-submodules=all",
    ])?);
    let base = if repo.status_of(&["rev-parse", "--verify", "--quiet", "HEAD"]) == Some(0) {
        "HEAD"
    } else {
        // No commit yet: the empty tree.
        "4b825dc642cb6eb9a060e54bf8d69288fbee4904"
    };
    part(&repo.read(&[
        "diff",
        "--binary",
        "--no-ext-diff",
        "--no-textconv",
        "--ignore-submodules=all",
        base,
    ])?);
    part(&repo.read(&[
        "diff",
        "--cached",
        "--binary",
        "--no-ext-diff",
        "--no-textconv",
        base,
    ])?);
    let untracked = repo.read(&["ls-files", "-z", "--others", "--exclude-standard"])?;
    let names: Vec<&[u8]> = untracked
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
        .collect();
    if !names.is_empty() {
        let mut input = Vec::new();
        for name in &names {
            input.extend_from_slice(name);
            input.push(b'\n');
        }
        part(&untracked);
        part(&repo.run_with(
            &["hash-object", "--no-filters", "--stdin-paths"],
            Some(&input),
            Hooks::Off,
            false,
        )?);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// Commits what is staged with the person's hooks. Everything git does not
/// show (the files it ignores, its own folder: `baseline::tree_print`) must
/// be as it was when the run started (`baseline`, recorded then), and the
/// check that allows them (`recheck`: the run stopped, the review empty and
/// complete, the project trusted, all read again now) is bracketed by two
/// prints of the whole project: a file written while it ran, by the agent
/// or anything else, refuses the commit rather than run hooks on what
/// nobody checked (audit of P5, D1).
pub fn commit_with_their_hooks(
    repo: &Repo,
    message: &str,
    baseline: &str,
    recheck: impl FnOnce() -> Result<(), AppError>,
) -> Result<String, AppError> {
    checked_message(message)?;
    // Without a change time to trust or modes to read, nothing tells that
    // nothing changed (the pilot's decision, second review).
    if !cfg!(unix) {
        return Err(AppError::new(
            "code_git_hooks_unsupported",
            "On Windows, Sub Rosa cannot check that nothing changed: run your hooks yourself.",
        ));
    }
    let before_tree = super::baseline::tree_print(repo)?;
    let before = worktree_print(repo)?;
    if before_tree != baseline {
        return Err(AppError::new(
            "code_git_changed_since_start",
            "Something changed since the run started in files git ignores or in the repository's git folder (node_modules, a hook, the configuration). Your hooks do not run: commit without them.",
        ));
    }
    recheck()?;
    let after = worktree_print(repo)?;
    let after_tree = super::baseline::tree_print(repo)?;
    if before != after || before_tree != after_tree {
        return Err(AppError::new(
            "code_git_changed_while_checking",
            "A file changed while Sub Rosa checked the project. Nothing was committed: look at the review again.",
        ));
    }
    commit(repo, message, Hooks::Theirs)
}

/// A branch name the panel accepts: git's own rules
/// (`check-ref-format --branch`), and none that reads as an option.
fn checked_branch(repo: &Repo, name: &str) -> Result<String, AppError> {
    let name = name.trim();
    let refused = || {
        AppError::new(
            "code_git_branch_invalid",
            "This is not a name git accepts for a branch.",
        )
    };
    if name.is_empty()
        || name.len() > 200
        || name.starts_with('-')
        || name.chars().any(char::is_control)
        // Git takes `@` for a branch name, and reads it as `HEAD` in a
        // revision: refused, never two meanings for one word.
        || name == "@"
    {
        return Err(refused());
    }
    let out = repo
        .read(&["check-ref-format", "--branch", name])
        .map_err(|_| refused())?;
    if String::from_utf8_lossy(&out).trim() != name {
        return Err(refused());
    }
    Ok(name.to_string())
}

/// Creates a branch at the current commit, and switches to it when asked.
pub fn create_branch(repo: &Repo, name: &str, switch: bool) -> Result<(), AppError> {
    let name = checked_branch(repo, name)?;
    repo.index_is_plain()?;
    if switch {
        repo.run_with(
            &["switch", "--no-guess", "-c", &name],
            None,
            Hooks::Off,
            true,
        )
    } else {
        repo.run_with(&["branch", "--", &name], None, Hooks::Off, false)
    }
    .map(|_| ())
}

/// Switches to a branch the repository has (listed now).
pub fn switch_branch(repo: &Repo, name: &str) -> Result<(), AppError> {
    if !branches(repo)?.iter().any(|branch| branch.name == name) {
        return Err(AppError::new(
            "code_git_branch_unknown",
            "This repository has no such branch.",
        ));
    }
    repo.index_is_plain()?;
    repo.run_with(&["switch", "--no-guess", name], None, Hooks::Off, true)
        .map(|_| ())
}

/// Sets the working tree's changes aside (`git stash push`).
pub fn stash_push(repo: &Repo, message: &str, untracked: bool) -> Result<(), AppError> {
    let message = message.trim();
    if message.len() > 200 || message.chars().any(char::is_control) {
        return Err(AppError::new(
            "code_git_message_invalid",
            "This stash message is too long.",
        ));
    }
    repo.index_is_plain()?;
    let mut args = vec!["stash", "push", "--quiet"];
    if untracked {
        args.push("--include-untracked");
    }
    if !message.is_empty() {
        args.extend(["--message", message]);
    }
    repo.run_with(&args, None, Hooks::Off, true).map(|_| ())
}

/// What the panel does with a stash.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StashAction {
    /// Set the working tree's changes aside (`stash push`).
    Push,
    /// Put it back and drop it.
    Pop,
    /// Put it back and keep it.
    Apply,
    /// Drop it.
    Drop,
}

/// Acts on `stash@{index}`, one the repository lists now.
pub fn stash_act(repo: &Repo, index: u32, action: StashAction) -> Result<(), AppError> {
    if !stashes(repo)?.iter().any(|stash| stash.index == index) {
        return Err(AppError::new(
            "code_git_stash_unknown",
            "This stash is no longer there. Refresh the panel.",
        ));
    }
    repo.index_is_plain()?;
    let reference = format!("stash@{{{index}}}");
    let verb = match action {
        StashAction::Push => {
            return Err(AppError::new(
                "code_git_stash_unknown",
                "This stash is no longer there. Refresh the panel.",
            ))
        }
        StashAction::Pop => "pop",
        StashAction::Apply => "apply",
        StashAction::Drop => "drop",
    };
    repo.run_with(
        &["stash", verb, "--quiet", &reference],
        None,
        Hooks::Off,
        action != StashAction::Drop,
    )
    .map(|_| ())
}

/// The staged diff, for the proposed message: the names of every staged
/// file, and the text of those that are not secret files (their content
/// is never sent; their name is), at most `max_bytes` of it.
pub fn staged_diff(repo: &Repo, max_bytes: u64) -> Result<(Vec<String>, String), AppError> {
    repo.index_is_plain()?;
    let names = repo.read(&["diff", "--cached", "--name-only", "-z", "--no-ext-diff"])?;
    let names: Vec<String> = names
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
        .map(|name| String::from_utf8_lossy(name).into_owned())
        .collect();
    let shown: Vec<&str> = names
        .iter()
        .filter(|name| !crate::path_confinement::is_secret_file(Path::new(name.as_str())))
        .map(String::as_str)
        .take(200)
        .collect();
    if shown.is_empty() {
        return Ok((names, String::new()));
    }
    let mut args = vec![
        "diff",
        "--cached",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        "--",
    ];
    args.extend(shown);
    let mut command = repo.git(Hooks::Off, false);
    command.args(&args);
    let text = match repo_git::output_capped(&mut command, max_bytes) {
        Ok(output) if output.status.success() => {
            String::from_utf8_lossy(&output.stdout).into_owned()
        }
        // Too large: the names and the size of each change instead.
        _ => {
            let mut args = vec!["diff", "--cached", "--no-ext-diff", "--stat", "--"];
            args.extend(
                names
                    .iter()
                    .filter(|name| {
                        !crate::path_confinement::is_secret_file(Path::new(name.as_str()))
                    })
                    .map(String::as_str)
                    .take(200),
            );
            String::from_utf8_lossy(&repo.read(&args)?).into_owned()
        }
    };
    Ok((names, text))
}

/// One value of the repository's configuration (and the identity file), as
/// text: read, never run. `None` when unset or unreadable.
pub fn config_value(repo: &Repo, key: &str) -> Option<String> {
    let out = repo.read(&["config", "--get", key]).ok()?;
    let value = String::from_utf8_lossy(&out).trim().to_string();
    (!value.is_empty()).then_some(value)
}

/// The ref a symbolic ref names (`refs/remotes/origin/HEAD`), or `None`.
pub fn symbolic_ref(repo: &Repo, name: &str) -> Option<String> {
    let out = repo.read(&["symbolic-ref", "--quiet", name]).ok()?;
    let value = String::from_utf8_lossy(&out).trim().to_string();
    (!value.is_empty()).then_some(value)
}

/// Whether a ref exists.
pub fn has_ref(repo: &Repo, name: &str) -> bool {
    repo.status_of(&["rev-parse", "--verify", "--quiet", name]) == Some(0)
}
