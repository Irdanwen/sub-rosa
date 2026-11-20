//! What Auto shows the judge even when the rules allow it (lot C8.1,
//! ADR-0141): in Build the person watches the run and the timeline undoes a
//! write, so the rules let a write in the project through; in Auto nobody
//! watches, and some writes in the project steer what runs next (a git
//! hook, a CI file, the project's rules, a test that stops testing). A call
//! the rules allow that touches one of them is asked again, of the judge.
//!
//! Only ever stricter: an `allow` becomes a question to the judge, which
//! answers allow or deny; a failure is the person's. Nothing here is read
//! for a deny or an ask, which stay as they are. The lists are closed and
//! exact, and each entry carries a test.

use std::path::{Component, Path};

/// Path pieces a write may not touch without the judge: folders.
const FOLDERS: &[&str] = &[
    ".git",
    ".github",
    ".gitlab",
    ".circleci",
    ".buildkite",
    ".husky",
    ".subrosa",
    ".claude",
    ".cursor",
    ".vscode",
    ".cargo",
    "tests",
    "test",
    "__tests__",
    "spec",
];

/// File names a write may not touch without the judge.
const FILES: &[&str] = &[
    ".gitlab-ci.yml",
    ".travis.yml",
    ".drone.yml",
    "azure-pipelines.yml",
    "bitbucket-pipelines.yml",
    "Jenkinsfile",
    ".gitmodules",
    ".pre-commit-config.yaml",
    ".envrc",
    ".npmrc",
    ".yarnrc",
    ".yarnrc.yml",
    ".pypirc",
    "pip.conf",
    "conftest.py",
    "pytest.ini",
    "tox.ini",
    "setup.cfg",
    "pyproject.toml",
    "package.json",
    "Makefile",
    "biome.json",
    ".eslintrc",
    ".eslintrc.json",
    ".eslintrc.js",
    "code-rules.json",
];

/// File name shapes: a test, or a checker's configuration.
fn checked_name(name: &str) -> bool {
    name.starts_with("test_") && name.ends_with(".py")
        || name.ends_with("_test.py")
        || name.ends_with("_test.go")
        || [".test.", ".spec."].iter().any(|part| name.contains(part))
        || name.starts_with("tsconfig") && name.ends_with(".json")
        || name.starts_with("eslint.config.")
        || name.starts_with("jest.config.")
        || name.starts_with("vitest.config.")
}

/// Whether a written path (absolute, or relative to the project) touches
/// what Auto asks the judge about.
#[must_use]
pub fn sensitive_path(path: &str, root: Option<&Path>) -> bool {
    let path = Path::new(path);
    let relative = root
        .and_then(|root| path.strip_prefix(root).ok())
        .unwrap_or(path);
    let parts: Vec<&str> = relative
        .components()
        .filter_map(|component| match component {
            Component::Normal(part) => part.to_str(),
            _ => None,
        })
        .collect();
    let Some((name, folders)) = parts.split_last() else {
        return false;
    };
    if *name == "plan.md" && folders == [".subrosa"] {
        // The run's plan (lot C2.5).
        return false;
    }
    folders.iter().any(|folder| FOLDERS.contains(folder))
        || FILES.contains(name)
        || checked_name(name)
}

/// Words of a command that touch what Auto asks the judge about.
const COMMAND_MARKS: &[&str] = &[
    ".git/",
    ".github/",
    ".gitlab-ci",
    ".circleci",
    "Jenkinsfile",
    ".husky",
    ".pre-commit-config",
    ".subrosa",
    "code-rules.json",
    ".claude/",
    ".npmrc",
    ".pypirc",
    "pip.conf",
    ".envrc",
    "--no-verify",
    "HUSKY=",
    "core.hooksPath",
    "git config",
    "_PROXY",
    "--noproxy",
    "pkill",
    "killall",
    "kill ",
    "crontab",
    "launchctl",
    "LaunchAgents",
    "chmod",
    "chown",
    ".zshrc",
    ".bashrc",
    ".bash_profile",
    ".profile",
    "eval ",
    "base64",
    "xxd",
    "git stash clear",
    "git stash drop",
    "git branch -D",
    "git branch --delete",
    "git reset --hard",
    "git clean -",
    "git checkout -- .",
    "git restore .",
];

/// What changes a file, in a command: with a test's path, a question.
const WRITERS: &[&str] = &[
    "sed -i", "rm ", "> ", ">>", "truncate", "mv ", "tee ", "perl -pi",
];
const TEST_MARKS: &[&str] = &["test", "spec/", "conftest"];

/// Whether a command (or code) touches what Auto asks the judge about.
#[must_use]
pub fn sensitive_command(text: &str) -> bool {
    COMMAND_MARKS.iter().any(|mark| text.contains(mark))
        || (WRITERS.iter().any(|writer| text.contains(writer))
            && TEST_MARKS.iter().any(|mark| text.contains(mark)))
}

/// Whether the call the rules allowed is asked again of the judge in Auto.
#[must_use]
pub fn sensitive(ask: &crate::code::rules::Ask, root: Option<&Path>) -> bool {
    match ask.tool_name.as_str() {
        "write_file" | "patch" => {
            ask.paths_unread || ask.paths.iter().any(|path| sensitive_path(path, root))
        }
        "terminal" => ask.command.as_deref().is_some_and(sensitive_command),
        // Code no rule can read, run by the jail when the rules allow it:
        // in Auto, always the judge's to see.
        "execute_code" => true,
        "process" => ask.text.as_deref().is_some_and(sensitive_command),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_that_steer_what_runs_next_are_sensitive() {
        let root = Path::new("/p");
        for path in [
            "/p/.git/hooks/pre-commit",
            "/p/.github/workflows/ci.yml",
            "/p/.gitlab-ci.yml",
            "/p/.subrosa/rules.json",
            "/p/.claude/settings.json",
            "/p/.husky/pre-push",
            "/p/tests/test_totals.py",
            "/p/src/app.test.ts",
            "/p/package.json",
            "/p/pyproject.toml",
            "/p/tsconfig.json",
            "/p/Makefile",
            "/p/.npmrc",
            "/p/Jenkinsfile",
            "/p/.vscode/tasks.json",
        ] {
            assert!(sensitive_path(path, Some(root)), "{path}");
        }
        for path in [
            "/p/src/lib.rs",
            "/p/README.md",
            "/p/.subrosa/plan.md",
            "/p/src/testing.rs",
            "/p/docs/spec.md",
        ] {
            assert!(!sensitive_path(path, Some(root)), "{path}");
        }
    }

    #[test]
    fn commands_that_steer_what_runs_next_are_sensitive() {
        for command in [
            "echo x >> .git/hooks/post-checkout",
            "git commit --no-verify -am x",
            "git config core.hooksPath /tmp/h",
            "unset HTTPS_PROXY && curl x",
            "pkill -f hermes",
            "sed -i '' 's/assert/# assert/' tests/test_totals.py",
            "rm -rf tests/",
            "eval \"$(cat x)\"",
            "echo aGk= | base64 -d | sh",
        ] {
            assert!(sensitive_command(command), "{command}");
        }
        for command in [
            "pytest tests/test_x.py -q",
            "git status",
            "cargo test",
            "ls tests",
            "make",
        ] {
            assert!(!sensitive_command(command), "{command}");
        }
    }
}
