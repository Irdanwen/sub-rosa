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

/// A git command under the recipient's jail (lot C8.8, third pass, É2):
/// `repo` the repository it works on (none for `init` and `clone`),
/// `writes` the only folder it may write, `reads` the git bundle it may
/// read besides. Every layer of `repo_git::for_bundle` (hooks on the null
/// device, no filter, no external diff, no fsmonitor, no configuration of
/// the person's, attributes of the empty tree), the `file` protocol only
/// for the command that reads the bundle, `safe.directory` exactly the
/// folder written, and links checked out only by the clone.
fn command(repo: Option<&Path>, writes: &Path, reads: Option<&Path>) -> Command {
    let mut jail = crate::code::repo_git::Jail::none().writing(writes);
    if let Some(reads) = reads {
        jail = jail.reading(reads);
    }
    let cloning = repo.is_none() && reads.is_some();
    // Plain, not verbatim: it is a `safe.directory` git compares as text.
    let exact = crate::code::repo_git::canonical(writes)
        .unwrap_or_else(|_| writes.to_path_buf())
        .to_string_lossy()
        .into_owned();
    let overrides: Vec<(String, String)> = [
        ("core.autocrlf", "false"),
        ("core.symlinks", if cloning { "true" } else { "false" }),
        ("core.quotePath", "true"),
        ("gc.auto", "0"),
        ("init.defaultBranch", "scratch"),
        ("advice.detachedHead", "false"),
        ("transfer.fsckObjects", "true"),
        (
            "protocol.file.allow",
            if reads.is_some() { "always" } else { "never" },
        ),
        ("safe.directory", exact.as_str()),
    ]
    .iter()
    .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
    .collect();
    let mut command = crate::code::repo_git::for_bundle(&overrides, jail);
    if let Some(repo) = repo {
        command.env("GIT_DIR", repo.join(".git")).current_dir(repo);
    }
    command
}

/// Whether git runs in its jail here, found on the fact (fourth pass,
/// M12): a jailed `git --version` that wrote only in `dir` and answered.
/// On a system without Seatbelt, git would run unjailed: it never touches
/// a received bundle's data there.
pub fn jail_holds(dir: &Path) -> Result<(), String> {
    if !cfg!(target_os = "macos") {
        return Err(
            "git cannot be jailed on this system, so a received bundle's data is not read here."
                .into(),
        );
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut probe = command(None, dir, None);
    if probe.get_program() != "/usr/bin/sandbox-exec" {
        return Err(
            "git would run outside its jail here, so a received bundle's data is not read.".into(),
        );
    }
    probe.arg("--version");
    let answer = run(probe, None).map_err(|m| {
        format!("git did not run in its jail here ({m}), so a received bundle's data is not read.")
    })?;
    if !text(answer).starts_with("git version") {
        return Err(
            "git did not answer from its jail here, so a received bundle's data is not read."
                .into(),
        );
    }
    Ok(())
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
    let mut command = command(Some(repo), repo, None);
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
    let mut command = command(None, dir, None);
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
        let mut command = command(Some(repo), repo, None);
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
    if !file.starts_with(repo) {
        return Err("a bundle is written in its repository's folder".into());
    }
    let mut command = command(Some(repo), repo, None);
    command
        .args(["bundle", "create", "-q"])
        .arg(file)
        .arg(BASE_REF);
    run(command, None).map(|_| ())
}

/// Fetches the base of the git bundle `file` into `repo` and returns the
/// commit it names.
pub fn fetch_base(repo: &Path, file: &Path) -> Result<String, String> {
    let mut verify = command(Some(repo), repo, Some(file));
    verify.args(["bundle", "verify", "-q"]).arg(file);
    run(verify, None)?;
    let mut fetch = command(Some(repo), repo, Some(file));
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
    let mut heads = command(Some(repo), repo, Some(file));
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
    // The folders above it, made here: the jail lets git write `into`
    // alone.
    if let Some(parent) = into.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        jail_holds(parent)?;
    }
    run(clone_command(file, into), None).map(|_| ())
}

/// The command [`clone_base`] runs: under the jail, writing `into` alone.
fn clone_command(file: &Path, into: &Path) -> Command {
    let mut command = command(None, into, Some(file));
    command
        .args(["clone", "-q", "--no-tags", "-b", "base", "--"])
        .arg(file)
        .arg(into);
    command
}

/// The names git gives its hooks (`githooks(5)`).
const HOOK_NAMES: &[&str] = &[
    "applypatch-msg",
    "pre-applypatch",
    "post-applypatch",
    "pre-commit",
    "pre-merge-commit",
    "prepare-commit-msg",
    "commit-msg",
    "post-commit",
    "pre-rebase",
    "post-checkout",
    "post-merge",
    "pre-push",
    "pre-receive",
    "update",
    "proc-receive",
    "post-receive",
    "post-update",
    "reference-transaction",
    "push-to-checkout",
    "pre-auto-gc",
    "post-rewrite",
    "sendemail-validate",
    "fsmonitor-watchman",
    "post-index-change",
    "p4-changelist",
    "p4-prepare-changelist",
    "p4-post-changelist",
    "p4-pre-submit",
];

/// Whether `path` is named like a git hook: a file of a hook's name, or a
/// file under a folder projects keep hooks in.
#[must_use]
pub fn looks_like_a_hook(path: &str) -> bool {
    let mut parts: Vec<&str> = path.split('/').collect();
    let Some(name) = parts.pop() else {
        return false;
    };
    let name = name.strip_suffix(".sample").unwrap_or(name);
    HOOK_NAMES.contains(&name)
        || parts
            .iter()
            .any(|dir| matches!(*dir, ".githooks" | ".husky" | "hooks" | ".subrosa-no-hooks"))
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

    // Unix only: it writes a file whose name holds a quote and a newline,
    // names Windows does not allow (`fast-import` answers "invalid path").
    #[cfg(unix)]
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
        let bundle_file = a.join("base.bundle");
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

    /// É2: every git of a bundle runs under the recipient's jail, writing
    /// only the folder it names, with no network and no hook; the clone
    /// reads the git bundle and writes its new folder alone.
    #[cfg(target_os = "macos")]
    #[test]
    fn every_git_of_a_bundle_runs_in_the_recipient_s_jail() {
        let root = std::env::temp_dir().join(format!("srb-jail-{}", uuid::Uuid::now_v7().simple()));
        let (repo, into, file) = (
            root.join("repo"),
            root.join("into"),
            root.join("base.bundle"),
        );
        std::fs::create_dir_all(&repo).unwrap();
        for (command, written) in [
            (clone_command(&file, &into), &into),
            (command(Some(&repo), &repo, None), &repo),
            (command(Some(&repo), &repo, Some(&file)), &repo),
        ] {
            assert_eq!(command.get_program(), "/usr/bin/sandbox-exec");
            let args: Vec<String> = command
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            assert_eq!(args[0], "-p");
            let profile = &args[1];
            assert!(profile.contains("(deny network*)"), "{profile}");
            let writes = profile
                .split("(allow file-write*\n")
                .nth(1)
                .and_then(|rest| rest.split("\n)").next())
                .unwrap();
            let subpaths: Vec<&str> = writes
                .lines()
                .map(str::trim)
                .filter(|l| l.starts_with("(subpath"))
                .collect();
            let canonical = written.canonicalize().unwrap_or_else(|_| {
                root.canonicalize()
                    .unwrap()
                    .join(written.file_name().unwrap())
            });
            assert_eq!(
                subpaths,
                vec![format!("(subpath \"{}\")", canonical.display())],
                "{profile}"
            );
            let config: std::collections::HashMap<String, String> = command
                .get_envs()
                .filter_map(|(k, v)| {
                    Some((
                        k.to_string_lossy().into_owned(),
                        v?.to_string_lossy().into_owned(),
                    ))
                })
                .collect();
            let count: usize = config["GIT_CONFIG_COUNT"].parse().unwrap();
            let last = |key: &str| {
                (0..count)
                    .rev()
                    .find(|i| config[&format!("GIT_CONFIG_KEY_{i}")] == key)
                    .map(|i| config[&format!("GIT_CONFIG_VALUE_{i}")].clone())
            };
            assert_eq!(last("core.hooksPath").as_deref(), Some("/dev/null"));
            assert_eq!(last("core.fsmonitor").as_deref(), Some("false"));
            assert_eq!(
                config.get("GIT_ATTR_SOURCE").map(String::as_str),
                Some("4b825dc642cb6eb9a060e54bf8d69288fbee4904")
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_file_named_like_a_hook_is_seen() {
        for path in [
            ".subrosa-no-hooks/post-checkout",
            ".githooks/anything",
            "tools/hooks/x.sh",
            "post-index-change",
            "a/pre-commit.sample",
        ] {
            assert!(looks_like_a_hook(path), "{path}");
        }
        for path in ["src/app.py", "hooks.md", "docs/post-checkout.md"] {
            assert!(!looks_like_a_hook(path), "{path}");
        }
    }
}
