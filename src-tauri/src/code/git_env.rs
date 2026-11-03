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
//! One key, `safe.bareRepository=explicit`, set through
//! `GIT_CONFIG_COUNT` / `GIT_CONFIG_KEY_n` / `GIT_CONFIG_VALUE_n`: the
//! "command line" scope, which wins over every file. A bare repository is
//! then used only when named (`--git-dir`, `GIT_DIR`), and naming one is
//! asked by the rules. A repository found otherwise is a `.git`, which the
//! rules protect at any depth: its configuration came from no command the
//! agent ran without a question. No list of dangerous keys: the one key
//! closes the way in.
//!
//! The terminal inherits the runtime's environment; a line that changes
//! these variables is asked (they are not in the environment list), and the
//! terminal's snapshot reports a change made anyway.

use std::ffi::OsString;
use std::process::Command;

/// The key and its value.
pub const KEY: &str = "safe.bareRepository";
pub const VALUE: &str = "explicit";

/// The `GIT_CONFIG_*` variables to give a process whose environment holds
/// `existing` (the count already set, if any): ours is appended, so a
/// configuration the person passes this way is kept.
#[must_use]
pub fn variables(existing: Option<&str>) -> Vec<(String, OsString)> {
    let count = existing
        .and_then(|count| count.trim().parse::<usize>().ok())
        .unwrap_or(0);
    vec![
        (format!("GIT_CONFIG_KEY_{count}"), OsString::from(KEY)),
        (format!("GIT_CONFIG_VALUE_{count}"), OsString::from(VALUE)),
        (
            "GIT_CONFIG_COUNT".to_string(),
            OsString::from((count + 1).to_string()),
        ),
    ]
}

/// Sets git's forced configuration on a runtime about to be spawned.
pub fn apply(command: &mut Command) {
    let existing = command
        .get_envs()
        .find(|(name, _)| *name == "GIT_CONFIG_COUNT")
        .map(|(_, value)| value.map(|v| v.to_string_lossy().into_owned()))
        .unwrap_or_else(|| std::env::var("GIT_CONFIG_COUNT").ok());
    for (name, value) in variables(existing.as_deref()) {
        command.env(name, value);
    }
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
                ("GIT_CONFIG_KEY_0".to_string(), OsString::from(KEY)),
                ("GIT_CONFIG_VALUE_0".to_string(), OsString::from(VALUE)),
                ("GIT_CONFIG_COUNT".to_string(), OsString::from("1")),
            ]
        );
        let after = variables(Some("2"));
        assert_eq!(after[0].0, "GIT_CONFIG_KEY_2");
        assert_eq!(after[2].1, OsString::from("3"));
    }

    fn git_available() -> bool {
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

    fn git_in(meta: &Path, home: &Path, forced: bool, args: &[&str]) {
        let mut command = Command::new("git");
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
