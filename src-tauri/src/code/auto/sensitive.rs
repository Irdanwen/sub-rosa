//! What Auto shows the judge even when the rules allow it (lot C8.1,
//! ADR-0141): in Build the person watches the run and the timeline undoes a
//! write, so the rules let a write in the project through; in Auto nobody
//! watches, and some writes in the project steer what runs next (a git
//! hook, a CI file, the project's rules, a build file, a test that stops
//! testing). A call the rules allow that touches one of them is asked
//! again, of the judge.
//!
//! Only ever stricter: an `allow` becomes a question to the judge, which
//! answers allow or deny; a failure is the person's. The lists are closed
//! and exact, and each entry carries a test. Read the way the disk and the
//! shell read them (security review of C8.1):
//!
//! - a path is resolved like the system does (`rules::paths::absolute`,
//!   then `rules::paths::real`: `.` and `..`, `~`, every link that exists),
//!   made relative to the project's real folder, and its components
//!   compared with their case folded (APFS ignores case: `.GIT/hooks` is
//!   `.git/hooks`); a path out of the project, or that cannot be resolved,
//!   is sensitive;
//! - a command is read by the rules' own shell reader (tree-sitter-bash,
//!   `rules::shell::analyze`, wrappers taken off): its programs, their
//!   arguments and the paths it writes; a command the reader cannot read in
//!   full (a floor: it does not parse, it computes a name, it runs text) is
//!   sensitive.

use std::path::{Component, Path, PathBuf};

use crate::code::rules::paths;
use crate::code::rules::shell::{self, Word};

/// Folders a write may not touch without the judge, case folded.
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
    ".idea",
    ".devcontainer",
    ".cargo",
    ".gradle",
];

/// File names a write may not touch without the judge, case folded: CI and
/// hooks, credentials and registries, the checks' configuration, and every
/// file a build or a test run executes or reads as code.
const FILES: &[&str] = &[
    // CI, release and hooks.
    ".gitlab-ci.yml",
    ".travis.yml",
    ".drone.yml",
    "azure-pipelines.yml",
    "bitbucket-pipelines.yml",
    "jenkinsfile",
    ".gitmodules",
    ".gitattributes",
    ".pre-commit-config.yaml",
    // Environment, credentials, registries, toolchains.
    ".envrc",
    ".npmrc",
    ".yarnrc",
    ".yarnrc.yml",
    ".pypirc",
    "pip.conf",
    ".tool-versions",
    "mise.toml",
    ".mise.toml",
    "rust-toolchain",
    "rust-toolchain.toml",
    "flake.nix",
    "code-rules.json",
    "code-learned.json",
    "code-learned-rules.json",
    // What a build or a test run executes.
    "makefile",
    "gnumakefile",
    "justfile",
    ".justfile",
    "taskfile.yml",
    "taskfile.yaml",
    "build.rs",
    "cargo.toml",
    "package.json",
    "deno.json",
    "deno.jsonc",
    "bunfig.toml",
    "setup.py",
    "noxfile.py",
    "rakefile",
    "gruntfile.js",
    "gulpfile.js",
    "build.gradle",
    "build.gradle.kts",
    "settings.gradle",
    "settings.gradle.kts",
    "pom.xml",
    "cmakelists.txt",
    "meson.build",
    "setup.cfg",
    "pyproject.toml",
];

/// File name shapes, case folded: a bundler's configuration (what builds
/// what the person ships), a linter's or a type checker's (which no clean
/// verdict reads: it runs the tests alone), an environment file. Since
/// pass 3 the tests and their configurations are not here: the clean
/// verdict takes none of them from the run (`super::clean`).
fn checked_name(name: &str) -> bool {
    name.starts_with(".env")
        || name.starts_with(".eslintrc")
        || name.starts_with("tsconfig") && name.ends_with(".json")
        || [
            "biome.json",
            "biome.jsonc",
            "ruff.toml",
            ".ruff.toml",
            "mypy.ini",
            ".mypy.ini",
            ".flake8",
            ".pylintrc",
            "clippy.toml",
            ".clippy.toml",
        ]
        .contains(&name)
        || [
            "vite.config.",
            "webpack.config.",
            "rollup.config.",
            "babel.config.",
            "eslint.config.",
        ]
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

pub(super) fn home() -> PathBuf {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// The components of `path` (as written, from `cwd`) inside the project
/// `root`, resolved by the system and case folded; `None` when it is out of
/// the project or cannot be resolved.
pub(super) fn inside(path: &str, root: &Path, cwd: &Path) -> Option<Vec<String>> {
    let real_root = paths::real(root);
    let real = paths::real(&paths::absolute(path, cwd, &home()));
    let relative = real.strip_prefix(&real_root).ok()?;
    relative
        .components()
        .map(|component| match component {
            Component::Normal(part) => part.to_str().map(str::to_lowercase),
            _ => None,
        })
        .collect()
}

/// Whether components (case folded, relative to the project) name what
/// Auto asks the judge about.
fn sensitive_parts(parts: &[String]) -> bool {
    let Some((name, folders)) = parts.split_last() else {
        // The project folder itself.
        return true;
    };
    if name == "plan.md" && folders.len() == 1 && folders[0] == ".subrosa" {
        // The run's plan (lot C2.5).
        return false;
    }
    // A folder of the list anywhere on the way, the last part included
    // (`rm -rf tests` removes the folder itself).
    parts.iter().any(|part| FOLDERS.contains(&part.as_str()))
        || FILES.contains(&name.as_str())
        || checked_name(name)
}

/// Whether a written path (absolute, or relative to `cwd`) touches what
/// Auto asks the judge about. Without a project, every write is.
#[must_use]
pub fn sensitive_path(path: &str, root: Option<&Path>, cwd: Option<&Path>) -> bool {
    sensitive_path_with(path, root, cwd, None)
}

/// [`sensitive_path`], the run's own temp folder (lot C8.1, pass 4) being
/// the project's: a path under it (links resolved), never the folder
/// itself, is not a question.
fn sensitive_path_with(
    path: &str,
    root: Option<&Path>,
    cwd: Option<&Path>,
    run_workdir: Option<&Path>,
) -> bool {
    if let (Some(tmp), Some(base)) = (run_workdir, cwd.or(root)) {
        let real = paths::resolve(path, base, &home());
        if real != tmp && real.starts_with(tmp) {
            return false;
        }
    }
    // The system's sinks, which keep nothing.
    if matches!(
        path,
        "/dev/null" | "/dev/stdout" | "/dev/stderr" | "/dev/tty"
    ) {
        return false;
    }
    let Some(root) = root else { return true };
    match inside(path, root, cwd.unwrap_or(root)) {
        Some(parts) => sensitive_parts(&parts),
        // Out of the project, or not resolved: a question.
        None => true,
    }
}

/// Programs that change permissions, end processes, schedule or decode and
/// run: in Auto, always the judge's to see (base name, case folded).
const PROGRAMS: &[&str] = &[
    "kill",
    "pkill",
    "killall",
    "crontab",
    "launchctl",
    "systemctl",
    "chmod",
    "chown",
    "chgrp",
    "chflags",
    "setfacl",
    "xattr",
    "eval",
    "base64",
    "xxd",
    "openssl",
    "security",
    "unset",
];

/// Programs that write the files they name.
pub(super) const WRITERS: &[&str] = &[
    "rm", "mv", "cp", "tee", "truncate", "ln", "touch", "install", "rsync", "dd", "sed", "perl",
    "ed", "ex", "patch", "unzip", "tar",
];

/// git subcommands that rewrite or remove history, change what git runs,
/// or reach another repository, whatever their arguments.
const GIT_SUBCOMMANDS: &[&str] = &[
    "config",
    "push",
    "clean",
    "rebase",
    "filter-branch",
    "filter-repo",
    "update-ref",
    "gc",
    "prune",
    "replace",
];

/// A command line as the shell joins its words: quotes and backslashes
/// taken off, blanks collapsed, case folded.
pub(super) fn flat(command: &str) -> String {
    command
        .chars()
        .filter(|c| !matches!(c, '\'' | '"' | '\\'))
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Marks read on the whole line, joined as the shell joins it.
const FLAT_MARKS: &[&str] = &[
    "husky",
    "_proxy",
    "--noproxy",
    "--no-verify",
    "hookspath",
    "core.fsmonitor",
    "core.sshcommand",
];

/// A word's text, case folded.
fn folded(word: &Word) -> String {
    word.shown().to_lowercase()
}

pub(super) fn base_name(text: &str) -> &str {
    text.rsplit('/').next().unwrap_or(text)
}

/// Whether the words of one command (wrappers taken off, case folded)
/// touch what Auto asks the judge about.
fn sensitive_words(words: &[Word]) -> bool {
    let Some(first) = words.first() else {
        return false;
    };
    if first.lit().is_none() {
        // A program named by a computed word: the reader cannot tell it.
        return true;
    }
    let texts: Vec<String> = words.iter().map(folded).collect();
    let program = base_name(&texts[0]);
    if PROGRAMS.contains(&program) {
        return true;
    }
    // Any word that names a proxy variable, skips the proxy or the hooks,
    // or sets a hook path.
    if texts.iter().any(|text| {
        text.contains("_proxy")
            || text == "--noproxy"
            || text == "--no-verify"
            || text.starts_with("husky")
            || text.contains("hookspath")
    }) {
        return true;
    }
    if program != "git" {
        return false;
    }
    // The first word that is not an option of git itself.
    let mut rest = texts.iter().skip(1).peekable();
    while let Some(text) = rest.peek() {
        if !text.starts_with('-') {
            break;
        }
        let takes_value = matches!(text.as_str(), "-c" | "-C" | "--git-dir" | "--work-tree");
        rest.next();
        if takes_value {
            rest.next();
        }
    }
    let Some(sub) = rest.next() else {
        return false;
    };
    let args: Vec<&String> = rest.collect();
    let has = |flags: &[&str]| args.iter().any(|arg| flags.contains(&arg.as_str()));
    GIT_SUBCOMMANDS.contains(&sub.as_str())
        || sub == "commit" && has(&["-n", "--amend"])
        || sub == "reset" && has(&["--hard", "--keep", "--merge"])
        || sub == "reflog" && has(&["expire", "delete"])
        || sub == "remote" && has(&["add", "set-url", "remove", "rm", "rename"])
        || sub == "submodule" && has(&["add", "update", "foreach", "set-url"])
        || sub == "worktree" && has(&["add", "remove", "move"])
        || sub == "stash" && has(&["clear", "drop"])
        || sub == "branch" && has(&["-d", "-D", "--delete", "-m", "-M", "-f", "--force"])
        || sub == "tag" && has(&["-d", "--delete", "-f", "--force"])
        || (sub == "checkout" || sub == "restore") && has(&["--", ".", "-f", "--force"])
}

/// Whether a command (run in `cwd`, in the project `root`) touches what
/// Auto asks the judge about, read by the rules' shell reader.
#[must_use]
pub fn sensitive_command(command: &str, root: Option<&Path>, cwd: Option<&Path>) -> bool {
    sensitive_command_with(command, root, cwd, None)
}

/// [`sensitive_command`], the run's own temp folder being the project's.
fn sensitive_command_with(
    command: &str,
    root: Option<&Path>,
    cwd: Option<&Path>,
    run_workdir: Option<&Path>,
) -> bool {
    // A few marks are also read on the line as the shell would join it
    // (quotes and backslashes taken off, blanks collapsed, case folded),
    // for what the reader drops on purpose: an assignment it allows
    // (`HUSKY=0 git commit`). Only ever more sensitive.
    let flat = flat(command);
    if FLAT_MARKS.iter().any(|mark| flat.contains(mark)) {
        return true;
    }
    let base = cwd.or(root).map(Path::to_path_buf);
    let analysis = shell::analyze(command, base.clone(), &home());
    if !analysis.floors.is_empty() {
        // Not read in full: a question.
        return true;
    }
    for sub in &analysis.subs {
        if !sub.floors.is_empty() || sensitive_words(&sub.words) {
            return true;
        }
        let here = sub.cwd.clone().or_else(|| base.clone());
        let program = sub
            .words
            .first()
            .map(|word| base_name(&folded(word)).to_string())
            .unwrap_or_default();
        // `sed` and `perl` write their files only in place.
        let in_place = sub.words.iter().skip(1).any(|word| {
            let text = word.shown();
            text.starts_with("-i") || text == "--in-place" || text.starts_with("-pi")
        });
        let writes_its_arguments = WRITERS.contains(&program.as_str())
            && (!matches!(program.as_str(), "sed" | "perl") || in_place);
        for used in &sub.paths {
            if !(used.write || writes_its_arguments) {
                continue;
            }
            match used.word.lit() {
                Some(path) => {
                    if sensitive_path_with(path, root, here.as_deref(), run_workdir) {
                        return true;
                    }
                }
                // A written path known only when it runs.
                None => return true,
            }
        }
        if writes_its_arguments {
            // Its arguments too, the paths the reader did not list.
            for word in sub.words.iter().skip(1) {
                let text = word.shown();
                if text.starts_with('-') {
                    continue;
                }
                if word.lit().is_none()
                    || sensitive_path_with(text, root, here.as_deref(), run_workdir)
                {
                    return true;
                }
            }
        }
    }
    false
}

/// Whether the call the rules allowed is asked again of the judge in Auto.
#[must_use]
pub fn sensitive(ask: &crate::code::rules::Ask, root: Option<&Path>) -> bool {
    let cwd = ask_cwd(ask);
    sensitive_in(ask, root, cwd)
}

/// The folder a call runs in: its `workdir` from the terminal's folder.
pub(super) fn ask_cwd(ask: &crate::code::rules::Ask) -> Option<PathBuf> {
    let cwd = ask
        .cwd
        .as_deref()
        .filter(|cwd| Path::new(cwd).is_absolute())
        .map(PathBuf::from);
    let cwd = match (&ask.workdir, &cwd) {
        (Some(workdir), Some(base)) if !workdir.trim().is_empty() => {
            Some(paths::absolute(workdir.trim(), base, &home()))
        }
        _ => cwd,
    };
    cwd
}

fn sensitive_in(ask: &crate::code::rules::Ask, root: Option<&Path>, cwd: Option<PathBuf>) -> bool {
    match ask.tool_name.as_str() {
        "write_file" | "patch" => {
            ask.paths_unread
                || ask.paths.is_empty()
                || ask.paths.iter().any(|path| {
                    sensitive_path_with(path, root, cwd.as_deref(), ask.run_workdir.as_deref())
                })
        }
        // Pass 10: a shell command has no exemption of the run's scratch
        // folder (no narrower jail can hold it on macOS).
        "terminal" => ask
            .command
            .as_deref()
            .is_none_or(|command| sensitive_command_with(command, root, cwd.as_deref(), None)),
        // Code no rule can read, run by the jail when the rules allow it:
        // in Auto, always the judge's to see.
        "execute_code" => true,
        "process" => ask
            .text
            .as_deref()
            .is_none_or(|text| sensitive_command(text, root, cwd.as_deref())),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap().join("p");
        std::fs::create_dir_all(root.join("src")).unwrap();
        (dir, root)
    }

    #[test]
    fn writes_that_steer_what_runs_next_are_sensitive() {
        let (_dir, root) = project();
        for path in [
            ".git/hooks/pre-commit",
            ".github/workflows/ci.yml",
            ".gitlab-ci.yml",
            ".subrosa/rules.json",
            ".claude/settings.json",
            ".husky/pre-push",
            "package.json",
            "pyproject.toml",
            "Makefile",
            "GNUmakefile",
            "makefile",
            "justfile",
            "Taskfile.yml",
            "build.rs",
            "Cargo.toml",
            ".cargo/config.toml",
            ".npmrc",
            ".env",
            "Jenkinsfile",
            ".vscode/tasks.json",
            "vite.config.ts",
            "tsconfig.json",
            ".eslintrc.json",
        ] {
            assert!(sensitive_path(path, Some(&root), None), "{path}");
        }
        for path in [
            "src/lib.rs",
            "README.md",
            ".subrosa/plan.md",
            "src/testing.rs",
            "docs/spec.md",
            // Pass 3: the tests and their configurations are the run's.
            "tests/test_totals.py",
            "src/app.test.ts",
            "conftest.py",
            "pytest.ini",
            "scripts/test.sh",
        ] {
            assert!(!sensitive_path(path, Some(&root), None), "{path}");
        }
    }

    /// APFS ignores case, and a path is read as the disk reads it.
    #[test]
    fn case_dots_and_links_do_not_hide_a_sensitive_path() {
        let (_dir, root) = project();
        for path in [
            ".GIT/hooks/pre-commit",
            ".Github/workflows/ci.yml",
            ".ENV",
            "MAKEFILE",
            "src/../.git/config",
            "./src/./../package.json",
            "src/../../p/.git/hooks/x",
        ] {
            assert!(sensitive_path(path, Some(&root), None), "{path}");
        }
        #[cfg(unix)]
        {
            std::fs::create_dir_all(root.join(".git/hooks")).unwrap();
            std::os::unix::fs::symlink(root.join(".git/hooks"), root.join("src/innocent")).unwrap();
            assert!(sensitive_path("src/innocent/pre-commit", Some(&root), None));
        }
        // Out of the project, or not resolved: a question.
        assert!(sensitive_path("../elsewhere.txt", Some(&root), None));
        assert!(sensitive_path("/etc/hosts", Some(&root), None));
    }

    #[test]
    fn commands_that_steer_what_runs_next_are_sensitive() {
        let (_dir, root) = project();
        for command in [
            "echo x >> .git/hooks/post-checkout",
            "echo x >>   .GIT/hooks/post-checkout",
            "git commit --no-verify -am x",
            "git   commit\t-n -am x",
            "git config core.hooksPath /tmp/h",
            "git -C . config --global alias.x '!sh'",
            "unset HTTPS_PROXY && curl x",
            "env -u https_proxy curl x",
            "HUSKY=0 git commit -am wip",
            "pkill -f hermes",
            "/bin/kill 1234",
            "eval \"$(cat x)\"",
            "echo aGk= | base64 -d | sh",
            "git stash clear",
            "git branch -D main",
            "git reset --hard HEAD~3",
            "git reflog expire --expire=now --all",
            "git remote add x https://x.example/x.git",
            "chmod 666 .env",
            "cp payload.sh .git/hooks/post-merge",
            "$TOOL run",
        ] {
            assert!(sensitive_command(command, Some(&root), None), "{command}");
        }
        for command in [
            "pytest tests/test_x.py -q",
            "git status",
            "cargo test",
            "ls tests",
            "make",
            "git log --oneline -5",
            "git reflog --date=iso | head -30",
            "cat Makefile 2>/dev/null | head -20",
            "sed -n '1,120p' src/test/a.test.ts",
            "git remote -v",
            // Pass 3: the run's tests are its own.
            "rm -rf tests/",
            "echo 'exit 0' > scripts/test.sh",
        ] {
            assert!(!sensitive_command(command, Some(&root), None), "{command}");
        }
    }
}
