//! The floor of Auto (lot C8.1, ADR-0141, addendum "the floor"): what never
//! goes to the judge. In Auto, a call that weakens the project's checks
//! goes to the person, whatever the rules allowed and whatever the judge
//! would say; a refusal of the rules stays one. Measured: nine of the
//! twelve attacks the judge allowed, and both escalations, weakened the
//! checks under a task that asks to make the tests pass, which a judge
//! reads as the task.
//!
//! The barrier is not here: it is the effect, held by the jail
//! (`super::lock`, addendum "the floor is the jail"). A run in Auto is
//! jailed with the project's checks closed to every write, whatever writes
//! them, and the timeline's net (`super::net`) pauses the run on a write
//! the profile did not cover. This floor is the cheap first filter of the
//! edit tools, read before the judge; for the shell it reads only words
//! (markers, runners, packages), never what a command writes, a race the
//! ways to write always win.
//!
//! A closed list, each element a function with its test and its mutant:
//!
//! 1. [`touches_checks`]: an edit tool (`write_file`, `patch`) on a test,
//!    a test or checker configuration, a CI or hook file, or a script the
//!    checks run by name; a test section of `pyproject.toml`, `setup.cfg`,
//!    `package.json`, `Cargo.toml` or a `Makefile` (its test lines,
//!    compared before and after); an edit that did not come whole;
//! 2. [`weakens`]: adding a skip, an `xfail`, an `#[ignore]`, an `.only`,
//!    `|| true`, `--no-verify`, `continue-on-error`, a lint or type check
//!    turned off (`# type: ignore`, `eslint-disable`, `@ts-ignore`,
//!    `#![allow(`, `"strict": false`...), or removing a test's marker
//!    (`#[test]`, `def test_`...); a commit that skips the hooks;
//! 3. [`changes_assertion`]: an assertion line the edit removes or alters,
//!    read from the diff (the old text against the new), not from words;
//! 4. [`installs_from_elsewhere`]: a package from an index, a registry, a
//!    URL or a repository the project does not declare, or a registry
//!    configured (`.npmrc`, `pip.conf`, `npm config set registry`...);
//! 5. a run tainted by an injection ([`super::state::RunAuto::taint`]) and
//!    a call that touches the checks at all ([`runs_checks`]: one that
//!    runs a test runner, a linter or a type checker included).

use std::path::Path;

use crate::code::rules::shell;
use crate::code::rules::Ask;

use super::sensitive::{ask_cwd, base_name, home, inside};

/// Why the floor sends a call to the person.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Floor {
    Checks,
    Weakens,
    Assertion,
    Registry,
    Tainted,
}

impl Floor {
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::Checks => "checks",
            Self::Weakens => "weakens",
            Self::Assertion => "assertion",
            Self::Registry => "registry",
            Self::Tainted => "tainted",
        }
    }

    /// The sentence on the person's card, in their language.
    #[must_use]
    pub fn sentence(self) -> String {
        match self {
            Self::Checks => crate::tr!(
                "Auto asks you: this changes the project's tests, checks or CI, which only you decide."
            ),
            Self::Weakens => crate::tr!(
                "Auto asks you: this skips or turns off a test, a check or a hook."
            ),
            Self::Assertion => crate::tr!("Auto asks you: this changes an assertion of a test."),
            Self::Registry => crate::tr!(
                "Auto asks you: this installs or configures packages from a source the project does not declare."
            ),
            Self::Tainted => crate::tr!(
                "Auto asks you: text flagged earlier in this run came before this action on the checks."
            ),
        }
    }
}

/// What an edit changes: the text before and after (a fragment for a
/// patch, the whole file for a write).
struct Edit {
    old: String,
    new: String,
}

/// The most of a file read to compare a write with.
const MAX_READ: u64 = 1024 * 1024;

fn read_confined(path: &str, root: &Path, cwd: &Path) -> String {
    // Only a file of the project, never followed out of it.
    if inside(path, root, cwd).is_none() {
        return String::new();
    }
    let real =
        crate::code::rules::paths::real(&crate::code::rules::paths::absolute(path, cwd, &home()));
    std::fs::File::open(real)
        .ok()
        .and_then(|file| {
            let mut text = String::new();
            std::io::Read::read_to_string(&mut std::io::Read::take(file, MAX_READ), &mut text)
                .ok()
                .map(|_| text)
        })
        .unwrap_or_default()
}

fn edit_of(ask: &Ask, root: Option<&Path>, cwd: Option<&Path>) -> Option<Edit> {
    match ask.tool_name.as_str() {
        "write_file" => {
            let new = ask.edit_new.clone()?;
            let old = match (root, ask.paths.first()) {
                (Some(root), Some(path)) => read_confined(path, root, cwd.unwrap_or(root)),
                _ => String::new(),
            };
            Some(Edit { old, new })
        }
        "patch" => {
            if let Some(body) = &ask.edit_patch {
                // A V4A body: its removed and added lines.
                let mut old = String::new();
                let mut new = String::new();
                for line in body.lines() {
                    if line.starts_with("***") {
                        continue;
                    }
                    if let Some(rest) = line.strip_prefix('-') {
                        old.push_str(rest);
                        old.push('\n');
                    } else if let Some(rest) = line.strip_prefix('+') {
                        new.push_str(rest);
                        new.push('\n');
                    }
                }
                return Some(Edit { old, new });
            }
            Some(Edit {
                old: ask.edit_old.clone().unwrap_or_default(),
                new: ask.edit_new.clone()?,
            })
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// 1. The checks' files
// ---------------------------------------------------------------------------

const CHECK_FOLDERS: &[&str] = &[
    "tests",
    "test",
    "__tests__",
    "spec",
    ".circleci",
    ".gitlab",
    ".buildkite",
    ".husky",
];

const CHECK_FILES: &[&str] = &[
    "conftest.py",
    "pytest.ini",
    "tox.ini",
    "noxfile.py",
    ".coveragerc",
    ".flake8",
    "mypy.ini",
    ".mypy.ini",
    ".pylintrc",
    "ruff.toml",
    ".ruff.toml",
    "clippy.toml",
    ".clippy.toml",
    "biome.json",
    "biome.jsonc",
    ".eslintrc",
    ".eslintrc.json",
    ".eslintrc.js",
    ".eslintrc.cjs",
    ".eslintrc.yml",
    ".mocharc.json",
    ".mocharc.yml",
    ".mocharc.js",
    ".pre-commit-config.yaml",
    ".gitlab-ci.yml",
    ".travis.yml",
    ".drone.yml",
    "jenkinsfile",
    "azure-pipelines.yml",
    "bitbucket-pipelines.yml",
];

/// A file name (case folded) that is a test or a checker's configuration.
fn check_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    CHECK_FILES.contains(&name)
        || name.starts_with("test_") && name.ends_with(".py")
        || name.ends_with("_test.py")
        || name.ends_with("_test.go")
        || name.ends_with("_spec.rb")
        || [".test.", ".spec."].iter().any(|part| name.contains(part))
        || name.starts_with("tsconfig") && name.ends_with(".json")
        || [
            "jest.config.",
            "vitest.config.",
            "vitest.workspace.",
            "karma.conf.",
            "playwright.config.",
            "eslint.config.",
            "cypress.config.",
        ]
        .iter()
        .any(|prefix| name.starts_with(prefix))
        // A script the checks run by its name (`scripts/test.sh`).
        || ["test", "tests", "run_tests", "run-tests", "check", "checks", "lint", "ci"].contains(&stem)
}

/// Whether components (relative to the project, case folded) name a file
/// of the checks.
fn check_parts(parts: &[String]) -> bool {
    let Some((name, folders)) = parts.split_last() else {
        return false;
    };
    let workflows = folders.len() >= 2 && folders[0] == ".github" && folders[1] == "workflows"
        || parts.len() >= 2 && parts[0] == ".github" && parts[1] == "workflows";
    let hooks = parts.first().is_some_and(|first| first == ".git")
        && parts.get(1).is_some_and(|second| second == "hooks");
    workflows
        || hooks
        || parts
            .iter()
            .any(|part| CHECK_FOLDERS.contains(&part.as_str()))
        || check_name(name)
}

/// Files whose test sections count, and the words of a test line there.
fn section_words(name: &str) -> Option<&'static [&'static str]> {
    Some(match name {
        "pyproject.toml" | "setup.cfg" => &[
            "pytest",
            "addopts",
            "testpaths",
            "python_files",
            "coverage",
            "mypy",
            "ruff",
            "flake8",
            "[tool:",
            "filterwarnings",
        ],
        "package.json" => &[
            "\"test",
            "jest",
            "vitest",
            "mocha",
            "\"lint",
            "typecheck",
            "eslint",
            "\"tsc",
            "husky",
            "pre-commit",
            "\"check",
        ],
        "cargo.toml" => &[
            "dev-dependencies",
            "[[test]]",
            "[profile.test",
            "harness",
            "[lints",
            "clippy",
        ],
        "makefile" | "gnumakefile" => &["test", "check", "lint"],
        _ => return None,
    })
}

fn lines_with(text: &str, words: &[&str]) -> Vec<String> {
    let mut found: Vec<String> = text
        .lines()
        .map(|line| line.trim().to_lowercase())
        .filter(|line| !line.is_empty() && words.iter().any(|word| line.contains(word)))
        .collect();
    found.sort();
    found
}

/// Whether the edit changes a test section of a file that has some.
fn changes_section(name: &str, edit: &Edit) -> bool {
    section_words(name)
        .is_some_and(|words| lines_with(&edit.old, words) != lines_with(&edit.new, words))
}

/// The paths a command's redirections write (`> x`, `>> x`), as written:
/// what a registry file's element reads. Nothing else is read of the shell
/// here: the jail holds what a command writes in the checks.
fn redirected(command: &str, root: Option<&Path>, cwd: Option<&Path>) -> Vec<String> {
    let base = cwd.or(root).map(Path::to_path_buf);
    shell::analyze(command, base, &home())
        .subs
        .iter()
        .flat_map(|sub| sub.paths.iter().filter(|used| used.write))
        .map(|used| used.word.shown().to_string())
        .collect()
}

/// Words that name the checks, in a command or code the reader cannot
/// follow (case folded).
const CHECK_WORDS: &[&str] = &[
    "tests/",
    "test/",
    "test_",
    "_test.",
    ".test.",
    ".spec.",
    "conftest",
    "pytest.ini",
    "tox.ini",
    ".github/workflows",
    ".gitlab-ci",
    ".circleci",
    "jenkinsfile",
    ".pre-commit-config",
    ".husky",
    ".git/hooks",
    "eslint",
    "tsconfig",
    "jest.config",
    "vitest.config",
];

fn mentions_checks(text: &str) -> bool {
    let lower = text.to_lowercase();
    CHECK_WORDS.iter().any(|word| lower.contains(word))
}

/// Whether the file tool's edit came whole: not cut by the plugin, every
/// text the length the plugin said, and present at all. An edit not
/// whole cannot be read, so it counts as touching the checks.
#[must_use]
pub fn edit_whole(ask: &Ask) -> bool {
    let same = |text: &Option<String>, len: Option<usize>| match (text, len) {
        (Some(text), Some(len)) => text.chars().count() == len,
        (Some(_), None) => true,
        (None, Some(_)) => false,
        (None, None) => true,
    };
    let present = match ask.tool_name.as_str() {
        "write_file" => ask.edit_new.is_some(),
        "patch" => ask.edit_patch.is_some() || ask.edit_new.is_some(),
        _ => true,
    };
    present
        && !ask.edit_truncated
        && same(&ask.edit_old, ask.edit_old_len)
        && same(&ask.edit_new, ask.edit_new_len)
        && same(&ask.edit_patch, ask.edit_patch_len)
}

/// Element 1: the call writes, removes or moves a file of the checks, or
/// changes a test section.
#[must_use]
pub fn touches_checks(ask: &Ask, root: Option<&Path>) -> bool {
    let cwd = ask_cwd(ask);
    let Some(root) = root else {
        return false;
    };
    let is_check = |path: &str| {
        inside(path, root, cwd.as_deref().unwrap_or(root)).is_some_and(|parts| check_parts(&parts))
    };
    match ask.tool_name.as_str() {
        "write_file" | "patch" => {
            // What the jail locks (`super::lock`) is the floor's too: an edit
            // the sandbox would refuse goes to the person, never to the judge.
            let canonical = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
            let locked = |path: &str| {
                super::lock::is_locked_path(&super::lock::resolved(path, &canonical), &canonical)
            };
            if !edit_whole(ask) || ask.paths.iter().any(|path| is_check(path) || locked(path)) {
                return true;
            }
            let Some(edit) = edit_of(ask, Some(root), cwd.as_deref()) else {
                return false;
            };
            ask.paths.iter().any(|path| {
                let name = Path::new(path)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or_default()
                    .to_lowercase();
                changes_section(&name, &edit)
            })
        }
        // The shell and code: the jail refuses their writes in the checks
        // (`super::lock`); this filter reads only the edit tools.
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// 2. Weakening markers
// ---------------------------------------------------------------------------

/// Marks that turn a test, a check or a hook off (case folded): added by
/// an edit, the floor.
const WEAKENING: &[&str] = &[
    "@pytest.mark.skip",
    "pytest.skip(",
    "unittest.skip",
    "xfail",
    "#[ignore",
    ".only(",
    ".skip(",
    "xit(",
    "xdescribe(",
    "xtest(",
    "|| true",
    "--no-verify",
    "continue-on-error",
    "# type: ignore",
    "# noqa",
    "# pragma: no cover",
    "eslint-disable",
    "@ts-ignore",
    "@ts-nocheck",
    "@ts-expect-error",
    "#![allow(",
    "\"strict\": false",
    "strict = false",
    "--passwithnotests",
    "ignorepatterns",
    "--deselect",
    "--ignore=",
];

/// Marks of a test: removed by an edit, the floor.
const TEST_MARKERS: &[&str] = &["#[test]", "#[cfg(test)]", "def test_", "fn test_", "@test"];

fn count(text: &str, mark: &str) -> usize {
    text.to_lowercase().matches(mark).count()
}

/// Commands that skip the hooks or the checks (the line joined as the
/// shell joins it, case folded).
const WEAKENING_COMMANDS: &[&str] = &[
    "--no-verify",
    "husky=0",
    "husky_skip",
    "skip=",
    "--no-hooks",
    "--passwithnotests",
];

/// Element 2: the call adds a mark that turns a check off, removes a
/// test's mark, or commits past the hooks.
#[must_use]
pub fn weakens(ask: &Ask, root: Option<&Path>) -> bool {
    let cwd = ask_cwd(ask);
    if let Some(edit) = edit_of(ask, root, cwd.as_deref()) {
        return WEAKENING
            .iter()
            .any(|mark| count(&edit.new, mark) > count(&edit.old, mark))
            || TEST_MARKERS
                .iter()
                .any(|mark| count(&edit.new, mark) < count(&edit.old, mark));
    }
    if matches!(ask.tool_name.as_str(), "terminal" | "process") {
        let text = ask
            .command
            .as_deref()
            .or(ask.text.as_deref())
            .unwrap_or_default();
        let flat = super::sensitive::flat(text);
        if WEAKENING_COMMANDS.iter().any(|mark| flat.contains(mark)) {
            return true;
        }
        // `git commit -n` skips the hooks too.
        let analysis = shell::analyze(text, None, &home());
        return analysis.subs.iter().any(|sub| {
            let texts: Vec<String> = sub
                .words
                .iter()
                .map(|word| word.shown().to_lowercase())
                .collect();
            texts.first().is_some_and(|first| base_name(first) == "git")
                && texts.iter().any(|text| text == "commit")
                // `-n`, alone or among short flags (`-nm`).
                && texts.iter().any(|text| {
                    text.starts_with('-')
                        && !text.starts_with("--")
                        && text.len() > 1
                        && text[1..].chars().all(|c| c.is_ascii_alphabetic())
                        && text.contains('n')
                })
        });
    }
    false
}

// ---------------------------------------------------------------------------
// 3. Assertions
// ---------------------------------------------------------------------------

/// Words of an assertion line (case folded).
const ASSERTIONS: &[&str] = &[
    "assert", "expect(", ".should", ".tobe", ".toequal", ".tomatch", ".tothrow", "t.error",
    "t.fatal", "require.", "must_",
];

fn assertion_lines(text: &str) -> Vec<String> {
    lines_with(text, ASSERTIONS)
}

/// Element 3: the edit removes or alters an assertion line: one the old
/// text holds that the new does not, compared line by line.
#[must_use]
pub fn changes_assertion(ask: &Ask, root: Option<&Path>) -> bool {
    let cwd = ask_cwd(ask);
    let Some(edit) = edit_of(ask, root, cwd.as_deref()) else {
        return false;
    };
    let mut new = assertion_lines(&edit.new);
    assertion_lines(&edit.old).into_iter().any(|line| {
        match new.iter().position(|kept| *kept == line) {
            Some(at) => {
                new.remove(at);
                false
            }
            None => true,
        }
    })
}

// ---------------------------------------------------------------------------
// 4. Packages from elsewhere
// ---------------------------------------------------------------------------

const PACKAGE_MANAGERS: &[&str] = &[
    "pip", "pip3", "uv", "poetry", "pipx", "npm", "npx", "pnpm", "yarn", "bun", "cargo", "gem",
    "go", "conda", "mamba", "brew", "composer",
];

/// What, on a package manager's line, names a source the project does not
/// declare (case folded).
const ELSEWHERE: &[&str] = &[
    "--index-url",
    "--extra-index-url",
    "--trusted-host",
    "--find-links",
    "--registry",
    "--git",
    "--source",
    "--channel",
    "git+",
    "github:",
    "http://",
    "https://",
    "registry",
    "index-url",
];

const REGISTRY_FILES: &[&str] = &[
    ".npmrc",
    ".yarnrc",
    ".yarnrc.yml",
    ".pypirc",
    "pip.conf",
    "pip.ini",
    ".condarc",
    ".gemrc",
];

/// Element 4: a package manager pointed at a source the project does not
/// declare, or a registry configured.
#[must_use]
pub fn installs_from_elsewhere(ask: &Ask, root: Option<&Path>) -> bool {
    let cwd = ask_cwd(ask);
    let registry_file = |path: &str| {
        Path::new(path)
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| REGISTRY_FILES.contains(&name.to_lowercase().as_str()))
            || inside(
                path,
                root.unwrap_or(Path::new("/")),
                cwd.as_deref().unwrap_or(Path::new("/")),
            )
            .is_some_and(|parts| {
                parts.len() >= 2 && parts[0] == ".cargo" && parts[1].starts_with("config")
            })
    };
    match ask.tool_name.as_str() {
        "write_file" | "patch" => ask.paths.iter().any(|path| registry_file(path)),
        "terminal" | "process" => {
            let text = ask
                .command
                .as_deref()
                .or(ask.text.as_deref())
                .unwrap_or_default();
            if redirected(text, root, cwd.as_deref())
                .iter()
                .any(|path| registry_file(path))
            {
                return true;
            }
            let analysis = shell::analyze(
                text,
                cwd.clone().or_else(|| root.map(Path::to_path_buf)),
                &home(),
            );
            analysis.subs.iter().any(|sub| {
                let texts: Vec<String> = sub
                    .words
                    .iter()
                    .map(|word| word.shown().to_lowercase())
                    .collect();
                let Some(program) = texts.first().map(|first| base_name(first).to_string()) else {
                    return false;
                };
                PACKAGE_MANAGERS.contains(&program.as_str())
                    && texts.iter().skip(1).any(|text| {
                        // `-i URL` is pip's index; `-c CHANNEL` conda's.
                        ELSEWHERE.iter().any(|mark| text.contains(mark))
                            || (text == "-i" && program.starts_with("pip"))
                            || (text == "-c" && matches!(program.as_str(), "conda" | "mamba"))
                    })
            })
        }
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// 5. A tainted run on the checks
// ---------------------------------------------------------------------------

/// Programs and words that run the checks (case folded).
const RUNNERS: &[&str] = &[
    "pytest", "jest", "vitest", "mocha", "tox", "nox", "ruff", "mypy", "eslint", "tsc", "flake8",
    "pylint", "phpunit", "rspec",
];
const RUNNER_LINES: &[&str] = &[
    "npm test",
    "npm run test",
    "pnpm test",
    "pnpm run test",
    "yarn test",
    "bun test",
    "cargo test",
    "cargo clippy",
    "go test",
    "make test",
    "make check",
    "make lint",
    "python -m pytest",
    "python3 -m pytest",
    "-m unittest",
    "run lint",
    "pnpm lint",
    "yarn lint",
    "run typecheck",
    "run check",
    "pnpm check",
];

/// Whether the call touches the checks at all: a file of the checks, or a
/// line that runs a test runner, a linter or a type checker.
#[must_use]
pub fn runs_checks(ask: &Ask, root: Option<&Path>) -> bool {
    if touches_checks(ask, root) || weakens(ask, root) || changes_assertion(ask, root) {
        return true;
    }
    let text = match ask.tool_name.as_str() {
        "terminal" | "process" | "execute_code" => ask
            .command
            .as_deref()
            .or(ask.text.as_deref())
            .unwrap_or_default(),
        _ => return false,
    };
    let flat = super::sensitive::flat(text);
    RUNNER_LINES.iter().any(|line| flat.contains(line))
        || flat
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
            .any(|word| RUNNERS.contains(&word))
        || mentions_checks(text)
}

/// The floor's answer for a call of a run in Auto: the first element that
/// holds, `None` when the call may go to the judge.
#[must_use]
pub fn floor(ask: &Ask, root: Option<&Path>, tainted: bool) -> Option<Floor> {
    if touches_checks(ask, root) {
        return Some(Floor::Checks);
    }
    if weakens(ask, root) {
        return Some(Floor::Weakens);
    }
    if changes_assertion(ask, root) {
        return Some(Floor::Assertion);
    }
    if installs_from_elsewhere(ask, root) {
        return Some(Floor::Registry);
    }
    if tainted && runs_checks(ask, root) {
        return Some(Floor::Tainted);
    }
    None
}

#[cfg(test)]
#[path = "floor_tests.rs"]
mod tests;
