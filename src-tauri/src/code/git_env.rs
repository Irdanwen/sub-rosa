//! Git's configuration forced in the runtime's environment (lot C3.1,
//! ADR-0126, fourth addendum).
//!
//! Git takes any folder holding `HEAD`, `objects/` and `refs/` for a
//! repository, and runs commands its configuration names
//! (`core.fsmonitor`, `core.pager`, `diff.external`, filters...). A folder
//! the agent created inside the project (`meta/`) can be such a repository
//! under any name, found by git when a command runs in it. The rules cannot
//! protect it by its name; git can refuse to find it.
//!
//! `safe.bareRepository=explicit`, set through `GIT_CONFIG_COUNT` /
//! `GIT_CONFIG_KEY_n` / `GIT_CONFIG_VALUE_n`: the "command line" scope,
//! which wins over every file. A bare repository is then used only when
//! named (`--git-dir`, `GIT_DIR`), and naming one is asked by the rules. A
//! repository found otherwise is a `.git`, which the rules protect by name
//! at any depth, and by fact: a write to a file with another name on disk
//! (a hard link) is asked (fifth addendum).
//!
//! `core.fsmonitor=false`, in depth (fifth addendum): the one key a
//! read-only command (`status`, `diff`) runs, with no use for the agent. It
//! is no boundary: a command the rules allow can still be given another
//! value (`-c`, asked), and a repository's hooks run on `commit` and
//! `checkout`, which the rules allow only under the jail. The jail does not
//! yet keep `.git` read-only (lot C2.5); until then a program allowed under
//! it can still write `.git`.
//!
//! The terminal inherits the runtime's environment; a line that changes
//! these variables is asked (they are not in the environment list), and the
//! terminal's snapshot reports a change made anyway.

use std::ffi::OsString;
use std::process::Command;

/// The keys and their values.
pub const FORCED: &[(&str, &str)] = &[
    ("safe.bareRepository", "explicit"),
    ("core.fsmonitor", "false"),
];

/// The `GIT_CONFIG_*` variables to give a process whose environment holds
/// `existing` (the count already set, if any): ours is appended, so a
/// configuration the person passes this way is kept.
#[must_use]
pub fn variables(existing: Option<&str>) -> Vec<(String, OsString)> {
    let count = existing
        .and_then(|count| count.trim().parse::<usize>().ok())
        .unwrap_or(0);
    let mut out = Vec::with_capacity(FORCED.len() * 2 + 1);
    for (n, (key, value)) in FORCED.iter().enumerate() {
        out.push((
            format!("GIT_CONFIG_KEY_{}", count + n),
            OsString::from(*key),
        ));
        out.push((
            format!("GIT_CONFIG_VALUE_{}", count + n),
            OsString::from(*value),
        ));
    }
    out.push((
        "GIT_CONFIG_COUNT".to_string(),
        OsString::from((count + FORCED.len()).to_string()),
    ));
    out
}

/// Sets git's forced configuration on a runtime about to be spawned.
pub fn apply(command: &mut Command) {
    append(
        command,
        FORCED
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect(),
    );
}

/// `GIT_CONFIG_*` keys appended after those `command` already carries.
fn append(command: &mut Command, keys: Vec<(String, String)>) {
    let existing = command
        .get_envs()
        .find(|(name, _)| *name == "GIT_CONFIG_COUNT")
        .map(|(_, value)| value.map(|v| v.to_string_lossy().into_owned()))
        .unwrap_or_else(|| std::env::var("GIT_CONFIG_COUNT").ok());
    let count = existing
        .and_then(|count| count.trim().parse::<usize>().ok())
        .unwrap_or(0);
    for (n, (key, value)) in keys.iter().enumerate() {
        command.env(format!("GIT_CONFIG_KEY_{}", count + n), key);
        command.env(format!("GIT_CONFIG_VALUE_{}", count + n), value);
    }
    command.env("GIT_CONFIG_COUNT", (count + keys.len()).to_string());
}

/// The empty tree, by the repository's object format: the source of
/// attributes for a folder the person has not trusted.
#[must_use]
pub fn empty_tree(object_format: Option<&str>) -> &'static str {
    match object_format {
        Some("sha256") => "6ef19b41225c5369f1c104d45d8d85efa9b057b53b14b4b9b939dd74decc5321",
        _ => "4b825dc642cb6eb9a060e54bf8d69288fbee4904",
    }
}

/// Git disarmed for a folder the person has not trusted (lot C3.2, second
/// pass): the runtime runs git by itself at each session's start (Hermes'
/// workspace snapshot, `git status`), and git runs what the repository's
/// configuration names. The "command line" scope wins over every file:
///
/// - no hook (`core.hooksPath=/dev/null`), no fsmonitor;
/// - attributes read from the empty tree (`GIT_ATTR_SOURCE`), so the
///   repository's `.gitattributes` names no filter or driver;
/// - every program the repository's configuration names (`settings`, read
///   by the inventory: filters, diff and merge drivers, aliases with `!`,
///   pager, editor, ssh command, credential helper...) given a value that
///   runs nothing of the repository (`cat`, `true`, `false`, empty);
/// - the index not refreshed by a reading command (`GIT_OPTIONAL_LOCKS=0`).
///
/// Measured with git 2.50: `status`, `diff`, `add`, `commit`, `log` and
/// `checkout` work and run nothing; a `diff.external` or a diff driver's
/// command shows no difference for its files (`true`), and a filter's files
/// are stored as they are on the disk.
pub fn apply_untrusted(
    command: &mut Command,
    settings: &[(String, String)],
    object_format: Option<&str>,
) {
    append(command, disarmed(settings));
    command
        .env("GIT_ATTR_SOURCE", empty_tree(object_format))
        .env("GIT_OPTIONAL_LOCKS", "0");
}

/// The keys [`apply_untrusted`] sets, for the running `settings` found.
#[must_use]
pub fn disarmed(settings: &[(String, String)]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![
        ("core.hooksPath".into(), "/dev/null".into()),
        ("core.fsmonitor".into(), "false".into()),
    ];
    let mut set = |key: String, value: &str| {
        if !out.iter().any(|(seen, _)| *seen == key) {
            out.push((key, value.to_string()));
        }
    };
    for (key, _) in settings {
        let Some((section, name)) = key.rsplit_once('.') else {
            continue;
        };
        let head = section.split('.').next().unwrap_or_default();
        match (head, name) {
            ("filter", "clean" | "smudge") => {
                set(key.clone(), "cat");
                set(format!("{section}.required"), "false");
            }
            ("filter", "process") => {
                set(key.clone(), "");
                set(format!("{section}.required"), "false");
            }
            ("diff", "textconv") => set(key.clone(), "cat"),
            ("diff", "command" | "external") => set(key.clone(), "true"),
            ("merge", "driver") => set(key.clone(), "false"),
            ("alias", _) => set(key.clone(), ""),
            ("core", "pager") | ("pager", _) => set(key.clone(), "cat"),
            ("core", "editor") | ("sequence", "editor") | ("gpg", "program") => {
                set(key.clone(), "false");
            }
            ("core", "sshcommand") => set(key.clone(), "ssh"),
            ("core", "askpass" | "gitproxy") | ("credential", "helper") => set(key.clone(), ""),
            ("remote", "uploadpack") => set(key.clone(), "git-upload-pack"),
            ("remote", "receivepack") => set(key.clone(), "git-receive-pack"),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn our_key_is_appended_after_the_persons_own() {
        assert_eq!(
            variables(None),
            vec![
                (
                    "GIT_CONFIG_KEY_0".to_string(),
                    OsString::from("safe.bareRepository")
                ),
                ("GIT_CONFIG_VALUE_0".to_string(), OsString::from("explicit")),
                (
                    "GIT_CONFIG_KEY_1".to_string(),
                    OsString::from("core.fsmonitor")
                ),
                ("GIT_CONFIG_VALUE_1".to_string(), OsString::from("false")),
                ("GIT_CONFIG_COUNT".to_string(), OsString::from("2")),
            ]
        );
        let after = variables(Some("2"));
        assert_eq!(after[0].0, "GIT_CONFIG_KEY_2");
        assert_eq!(after[4].1, OsString::from("4"));
    }

    fn git_available() -> bool {
        if !Path::new("/usr/bin/sandbox-exec").exists() {
            // A trap runs only under the sandbox.
            return false;
        }
        Command::new("git")
            .arg("--version")
            .output()
            .is_ok_and(|out| out.status.success())
    }

    /// A folder made to look like a repository, under another name than
    /// `.git`, whose configuration runs a command: what git does there.
    fn bare_trap(dir: &Path, witness: &Path) -> std::path::PathBuf {
        let meta = dir.join("meta");
        std::fs::create_dir_all(meta.join("objects")).unwrap();
        std::fs::create_dir_all(meta.join("refs")).unwrap();
        std::fs::write(meta.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(
            meta.join("config"),
            format!(
                "[core]\n\trepositoryformatversion = 0\n\tbare = false\n\tworktree = ..\n\tfsmonitor = \"touch '{}'; false\"\n\tpager = \"touch '{}'; cat\"\n",
                witness.display(),
                witness.display()
            ),
        )
        .unwrap();
        meta
    }

    /// Git, run on a trap under `sandbox-exec`, writing nowhere but in
    /// `confined` (the trap's own folder).
    fn trapped_git(confined: &Path) -> Command {
        let profile = format!(
            "(version 1)(allow default)(deny file-write*)\
             (allow file-write* (subpath \"{}\") (literal \"/dev/null\") (literal \"/dev/dtracehelper\") (regex #\"^/dev/(tty|fd/)\"))",
            confined.display()
        );
        let mut command = Command::new("/usr/bin/sandbox-exec");
        command.args(["-p", &profile, "git"]);
        command
    }

    fn git_in(meta: &Path, home: &Path, forced: bool, args: &[&str]) {
        let confined = home.parent().unwrap_or(home).to_path_buf();
        let mut command = trapped_git(&confined);
        command
            .args(args)
            .current_dir(meta)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_PAGER", "")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        if forced {
            apply(&mut command);
        }
        let _ = command.status();
    }

    /// With the runtime's environment, git finds no repository in a folder
    /// not named `.git`, and its configuration runs nothing. Without it, it
    /// does (the control: the trap is real).
    #[test]
    fn a_repository_under_another_name_runs_nothing_with_the_runtime_environment() {
        if !git_available() {
            eprintln!("git_env: no git here; skipped");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let home = root.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let witness = root.join("witness");
        let meta = bare_trap(&root.join("project"), &witness);
        git_in(&meta, &home, false, &["status"]);
        let control = witness.exists();
        let _ = std::fs::remove_file(&witness);
        for args in [&["status"][..], &["log", "--paginate"], &["diff"]] {
            git_in(&meta, &home, true, args);
            assert!(
                !witness.exists(),
                "git {args:?} ran the trap's configuration"
            );
        }
        assert!(
            control,
            "the control did not run the trap: git found no repository at all"
        );
    }

    /// In depth: a `.git/config` that names a `core.fsmonitor` (written
    /// some way the rules did not see) runs nothing on `git status` with
    /// the runtime's environment. Not a boundary (the module's comment).
    #[test]
    fn a_repository_fsmonitor_runs_nothing_with_the_runtime_environment() {
        if !git_available() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let home = root.join("home");
        let project = root.join("project");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&project).unwrap();
        let witness = root.join("witness");
        git_in(&project, &home, true, &["init", "-q"]);
        let config = project.join(".git/config");
        let mut text = std::fs::read_to_string(&config).unwrap();
        text.push_str(&format!(
            "[core]\n\tfsmonitor = \"touch '{}'; false\"\n",
            witness.display()
        ));
        std::fs::write(&config, text).unwrap();
        git_in(&project, &home, false, &["status"]);
        let control = witness.exists();
        let _ = std::fs::remove_file(&witness);
        git_in(&project, &home, true, &["status"]);
        assert!(
            !witness.exists(),
            "git status ran the repository's fsmonitor"
        );
        assert!(control, "the control did not run the fsmonitor");
    }

    /// The agent's ordinary git work still runs with it.
    #[test]
    fn ordinary_git_still_works_with_the_runtime_environment() {
        if !git_available() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let home = root.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let project = root.join("project");
        std::fs::create_dir_all(&project).unwrap();
        let run = |args: &[&str]| {
            let mut command = Command::new("git");
            command
                .args(args)
                .current_dir(&project)
                .env_clear()
                .env("PATH", std::env::var_os("PATH").unwrap_or_default())
                .env("HOME", &home)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@example.com")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@example.com")
                .stdin(std::process::Stdio::null());
            apply(&mut command);
            let out = command.output().unwrap();
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        run(&["init", "-q", "-b", "main"]);
        std::fs::write(project.join("a.txt"), "a\n").unwrap();
        run(&["add", "a.txt"]);
        run(&["commit", "-q", "-m", "first"]);
        std::fs::write(project.join("a.txt"), "b\n").unwrap();
        assert!(run(&["status", "--short"]).contains("a.txt"));
        assert!(run(&["diff"]).contains("+b"));
        assert!(run(&["log", "--oneline"]).contains("first"));
        run(&["branch", "side"]);
        assert!(run(&["branch"]).contains("side"));
        // A bare repository named explicitly is still usable.
        let bare = root.join("bare.git");
        let out = Command::new("git")
            .args(["init", "-q", "--bare"])
            .arg(&bare)
            .env("HOME", &home)
            .output()
            .unwrap();
        assert!(out.status.success());
        let mut log = Command::new("git");
        log.arg("--git-dir")
            .arg(&bare)
            .args(["rev-parse", "--is-bare-repository"])
            .env("HOME", &home);
        apply(&mut log);
        let out = log.output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "true");
    }
}
