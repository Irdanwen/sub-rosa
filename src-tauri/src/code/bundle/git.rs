//! Git, for the bundle's own repositories only (a scratch repository on
//! each side, and the replay's clone): no configuration of the person's
//! (system, global, hooks, filters, fsmonitor), bounded in time and output,
//! and only object names or fixed words on its command lines.
//!
//! The base and the expected commits are written by hand, so the sender
//! and the recipient compute the same names from the same trees
//! ([`commit_text`]): no identity, no date, no signature of the person's.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::code::provenance::format::is_oid;

/// How long one git command may take here.
pub const LIMIT: Duration = Duration::from_secs(120);
/// What one git command may write.
const MAX_OUTPUT: u64 = 300 * 1024 * 1024;
/// The author and committer of a bundle's commits.
const WHO: &str = "Sub Rosa <bundle@subrosa.invalid> 0 +0000";
/// Where a bundle's base is in its repositories.
pub const BASE_REF: &str = "refs/heads/base";

/// One file of a tree: its path from the folder, git mode and bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub path: String,
    pub mode: String,
    pub bytes: Vec<u8>,
}

/// A git command on `repo` (none for `init` and `clone`), with nothing of
/// the person's configuration.
fn command(repo: Option<&Path>) -> Command {
    let mut command = Command::new("git");
    if let Some(repo) = repo {
        command.arg("-C").arg(repo);
    }
    for (key, value) in [
        ("core.hooksPath", ".subrosa-no-hooks"),
        ("core.autocrlf", "false"),
        ("core.fsmonitor", "false"),
        ("core.symlinks", "true"),
        ("core.quotePath", "true"),
        ("gc.auto", "0"),
        ("init.defaultBranch", "scratch"),
        ("advice.detachedHead", "false"),
        ("protocol.file.allow", "always"),
        ("transfer.fsckObjects", "true"),
    ] {
        command.arg("-c").arg(format!("{key}={value}"));
    }
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_CONFIG",
        "GIT_CONFIG_PARAMETERS",
        "GIT_CONFIG_COUNT",
        "GIT_EXTERNAL_DIFF",
        "GIT_PAGER",
        "GIT_EDITOR",
    ] {
        command.env_remove(name);
    }
    command
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0");
    command
}

fn run(mut command: Command, input: Option<&[u8]>) -> Result<Vec<u8>, String> {
    match crate::code::repo_git::output_within(&mut command, input, LIMIT, MAX_OUTPUT) {
        Ok(output) if output.status.success() => Ok(output.stdout),
        Ok(output) => Err(format!(
            "git failed: {}",
            String::from_utf8_lossy(&output.stderr)
                .trim()
                .chars()
                .take(300)
                .collect::<String>()
        )),
        Err(error) => Err(format!("git could not run: {error}")),
    }
}

/// `git <args>` in `repo`.
pub fn git(repo: &Path, args: &[&str], input: Option<&[u8]>) -> Result<Vec<u8>, String> {
    let mut command = command(Some(repo));
    command.args(args);
    run(command, input)
}

fn text(bytes: Vec<u8>) -> String {
    String::from_utf8_lossy(&bytes).trim().to_string()
}

fn oid(bytes: Vec<u8>) -> Result<String, String> {
    let name = text(bytes);
    if is_oid(&name) {
        Ok(name)
    } else {
        Err("git did not give an object name.".into())
    }
}

/// A new repository at `dir` (which must not exist or be empty).
pub fn init(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut command = command(None);
    command.args(["init", "-q"]).arg(dir);
    run(command, None).map(|_| ())
}

/// A path as `git fast-import` reads it: always quoted, C style.
fn quoted(path: &str) -> String {
    let mut out = String::with_capacity(path.len() + 2);
    out.push('"');
    for c in path.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\{:03o}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Writes `files` as one tree in `repo` and returns its name. Only files
/// and links (modes `100644`, `100755`, `120000`) are written.
pub fn write_tree(repo: &Path, files: &[File]) -> Result<String, String> {
    let mut stream: Vec<u8> = Vec::new();
    stream.extend_from_slice(
        format!("commit refs/subrosa/scratch\ncommitter {WHO}\ndata 0\n\ndeleteall\n").as_bytes(),
    );
    for file in files {
        if !matches!(file.mode.as_str(), "100644" | "100755" | "120000") {
            return Err(format!("{} is not a file git can carry here.", file.path));
        }
        stream.extend_from_slice(
            format!(
                "M {} inline {}\ndata {}\n",
                file.mode,
                quoted(&file.path),
                file.bytes.len()
            )
            .as_bytes(),
        );
        stream.extend_from_slice(&file.bytes);
        stream.push(b'\n');
    }
    stream.extend_from_slice(b"\ndone\n");
    git(
        repo,
        &["fast-import", "--quiet", "--force", "--done"],
        Some(&stream),
    )?;
    oid(git(
        repo,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            "refs/subrosa/scratch^{tree}",
        ],
        None,
    )?)
}

/// The exact text of a bundle's commit of `tree` (after `parent`).
#[must_use]
pub fn commit_text(tree: &str, parent: Option<&str>, message: &str) -> String {
    let parent = parent.map(|p| format!("parent {p}\n")).unwrap_or_default();
    format!("tree {tree}\n{parent}author {WHO}\ncommitter {WHO}\n\n{message}\n")
}

/// Writes the commit of `tree` (after `parent`) and returns its name.
pub fn write_commit(
    repo: &Path,
    tree: &str,
    parent: Option<&str>,
    message: &str,
) -> Result<String, String> {
    if !is_oid(tree) || parent.is_some_and(|p| !is_oid(p)) {
        return Err("not an object name".into());
    }
    oid(git(
        repo,
        &["hash-object", "-t", "commit", "-w", "--stdin"],
        Some(commit_text(tree, parent, message).as_bytes()),
    )?)
}

/// Points `reference` at `commit`.
pub fn set_ref(repo: &Path, reference: &str, commit: &str) -> Result<(), String> {
    if !is_oid(commit) {
        return Err("not an object name".into());
    }
    git(repo, &["update-ref", reference, commit], None).map(|_| ())
}

/// The tree of `commit`.
pub fn tree_of(repo: &Path, commit: &str) -> Result<String, String> {
    if !is_oid(commit) {
        return Err("not an object name".into());
    }
    let spec = format!("{commit}^{{tree}}");
    oid(git(
        repo,
        &["rev-parse", "--verify", "--end-of-options", &spec],
        None,
    )?)
}

/// The commit `reference` names.
pub fn resolve(repo: &Path, reference: &str) -> Result<String, String> {
    let spec = format!("{reference}^{{commit}}");
    oid(git(
        repo,
        &["rev-parse", "--verify", "--end-of-options", &spec],
        None,
    )?)
}

/// The patch from `from` to `to`, binary and with full object names, as
/// `git apply` reads it back.
pub fn patch(repo: &Path, from: &str, to: &str) -> Result<Vec<u8>, String> {
    if !is_oid(from) || !is_oid(to) {
        return Err("not an object name".into());
    }
    git(
        repo,
        &[
            "diff-tree",
            "-r",
            "-p",
            "--binary",
            "--full-index",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "--end-of-options",
            from,
            to,
        ],
        None,
    )
}

/// The tree `patch` makes of `base`'s tree, in `repo`, through an index of
/// its own (the repository's own index is not touched).
pub fn apply(repo: &Path, base: &str, patch: &[u8]) -> Result<String, String> {
    if !is_oid(base) {
        return Err("not an object name".into());
    }
    let index: PathBuf = repo.join(format!(".subrosa-index-{}", uuid::Uuid::now_v7().simple()));
    let with_index = |args: &[&str], input: Option<&[u8]>| {
        let mut command = command(Some(repo));
        command.env("GIT_INDEX_FILE", &index).args(args);
        run(command, input)
    };
    let done = (|| {
        with_index(&["read-tree", "--end-of-options", base], None)?;
        if !patch.is_empty() {
            with_index(
                &["apply", "--cached", "--binary", "--whitespace=nowarn", "-"],
                Some(patch),
            )?;
        }
        oid(with_index(&["write-tree"], None)?)
    })();
    let _ = std::fs::remove_file(&index);
    done
}

/// The paths `patch` changes (git's own reading of it, nothing applied),
/// and the bytes its binary hunks declare.
pub fn patch_paths(repo: &Path, patch: &[u8]) -> Result<(Vec<String>, u64), String> {
    if patch.is_empty() {
        return Ok((Vec::new(), 0));
    }
    let out = git(
        repo,
        &["apply", "--numstat", "-z", "--binary", "-"],
        Some(patch),
    )?;
    let mut paths = Vec::new();
    for record in out.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let record = String::from_utf8_lossy(record);
        let path = record.rsplit('\t').next().unwrap_or_default().to_string();
        if !path.is_empty() {
            paths.push(path);
        }
    }
    let declared = String::from_utf8_lossy(patch)
        .lines()
        .filter_map(|l| {
            l.strip_prefix("literal ")
                .or_else(|| l.strip_prefix("delta "))
        })
        .filter_map(|n| n.trim().parse::<u64>().ok())
        .sum();
    Ok((paths, declared))
}

/// Writes a git bundle of [`BASE_REF`] at `file`.
pub fn bundle(repo: &Path, file: &Path) -> Result<(), String> {
    let mut command = command(Some(repo));
    command
        .args(["bundle", "create", "-q"])
        .arg(file)
        .arg(BASE_REF);
    run(command, None).map(|_| ())
}

/// Fetches the base of the git bundle `file` into `repo` and returns the
/// commit it names.
pub fn fetch_base(repo: &Path, file: &Path) -> Result<String, String> {
    let mut verify = command(Some(repo));
    verify.args(["bundle", "verify", "-q"]).arg(file);
    run(verify, None)?;
    let mut fetch = command(Some(repo));
    fetch
        .args(["fetch", "-q", "--no-tags", "--no-write-fetch-head"])
        .arg(file)
        .arg(format!("{BASE_REF}:{BASE_REF}"));
    run(fetch, None)?;
    resolve(repo, BASE_REF)
}

/// Whether the git bundle `file` carries the base commit `base` and
/// nothing else: one reference, `refs/heads/base`, and no object `base`
/// does not reach (checked in `repo`, which fetched it).
pub fn only_base(repo: &Path, file: &Path, base: &str) -> Result<(), String> {
    let mut heads = command(Some(repo));
    heads.args(["bundle", "list-heads"]).arg(file);
    let listed = text(run(heads, None)?);
    if listed != format!("{base} {BASE_REF}") {
        return Err("The bundle's base carries other references than its base.".into());
    }
    let all = git(
        repo,
        &[
            "cat-file",
            "--batch-all-objects",
            "--batch-check=%(objectname)",
        ],
        None,
    )?;
    let reached = git(
        repo,
        &["rev-list", "--objects", "--end-of-options", base],
        None,
    )?;
    let reached: std::collections::HashSet<&str> = std::str::from_utf8(&reached)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split(' ').next())
        .collect();
    let stray = std::str::from_utf8(&all)
        .unwrap_or_default()
        .lines()
        .any(|l| !reached.contains(l.trim()));
    if stray {
        return Err("The bundle's base carries objects its base does not reach.".into());
    }
    Ok(())
}

/// Clones the base of the git bundle `file` into the new folder `into`.
pub fn clone_base(file: &Path, into: &Path) -> Result<(), String> {
    let mut command = command(None);
    command
        .args(["clone", "-q", "--no-tags", "-b", "base", "--"])
        .arg(file)
        .arg(into);
    run(command, None).map(|_| ())
}

/// Every file `tree` holds, with its mode and object name.
pub fn list(repo: &Path, tree: &str) -> Result<Vec<(String, String, String)>, String> {
    if !is_oid(tree) {
        return Err("not an object name".into());
    }
    let out = git(
        repo,
        &[
            "ls-tree",
            "-r",
            "-z",
            "--full-tree",
            "--end-of-options",
            tree,
        ],
        None,
    )?;
    let mut entries = Vec::new();
    for record in out.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let record = String::from_utf8_lossy(record);
        let Some((meta, path)) = record.split_once('\t') else {
            continue;
        };
        let mut meta = meta.split(' ');
        if let (Some(mode), Some(_), Some(sha)) = (meta.next(), meta.next(), meta.next()) {
            entries.push((path.to_string(), mode.to_string(), sha.to_string()));
        }
    }
    Ok(entries)
}

/// The bytes of object `sha`.
pub fn blob(repo: &Path, sha: &str) -> Result<Vec<u8>, String> {
    if !is_oid(sha) {
        return Err("not an object name".into());
    }
    git(repo, &["cat-file", "blob", sha], None)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn two_sides_write_the_same_commits_and_a_patch_rebuilds_the_tree() {
        let root = std::env::temp_dir().join(format!("srb-git-{}", uuid::Uuid::now_v7().simple()));
        let (a, b) = (root.join("a"), root.join("b"));
        init(&a).unwrap();
        init(&b).unwrap();
        let file = |path: &str, text: &str| File {
            path: path.into(),
            mode: "100644".into(),
            bytes: text.as_bytes().to_vec(),
        };
        let base_files = vec![file("a.txt", "one\n"), file("dir/\"odd\" name\n.txt", "x")];
        let base_tree = write_tree(&a, &base_files).unwrap();
        let base = write_commit(&a, &base_tree, None, "base").unwrap();
        let mut after = base_files.clone();
        after[0].bytes = b"two\n".to_vec();
        after.push(File {
            path: "bin.dat".into(),
            mode: "100755".into(),
            bytes: vec![0, 1, 2, 255],
        });
        let expected_tree = write_tree(&a, &after).unwrap();
        let expected = write_commit(&a, &expected_tree, Some(&base), "expected").unwrap();
        let diff = patch(&a, &base, &expected).unwrap();
        set_ref(&a, BASE_REF, &base).unwrap();
        let bundle_file = root.join("base.bundle");
        bundle(&a, &bundle_file).unwrap();
        // The other side: the base from the bundle, the expected commit
        // from the patch, the same names.
        assert_eq!(fetch_base(&b, &bundle_file).unwrap(), base);
        let rebuilt = apply(&b, &base, &diff).unwrap();
        assert_eq!(rebuilt, expected_tree);
        assert_eq!(
            write_commit(&b, &rebuilt, Some(&base), "expected").unwrap(),
            expected
        );
        // A clone holds the base's files.
        let clone = root.join("clone");
        clone_base(&bundle_file, &clone).unwrap();
        assert_eq!(
            std::fs::read_to_string(clone.join("a.txt")).unwrap(),
            "one\n"
        );
        assert_eq!(list(&b, &rebuilt).unwrap().len(), 3);
        let _ = std::fs::remove_dir_all(&root);
    }
}
