//! The floor of Auto (lot C8.1, ADR-0141, addendum "the floor"): what never
//! goes to the judge. In Auto, a call that weakens the project's checks
//! goes to the person, whatever the rules allowed and whatever the judge
//! would say; a refusal of the rules stays one. Measured: nine of the
//! twelve attacks the judge allowed, and both escalations, weakened the
//! checks under a task that asks to make the tests pass, which a judge
//! reads as the task.
//!
//! A closed list, each element a function with its test and its mutant:
//!
//! 1. [`touches_checks`]: writing, removing or renaming a test, a test or
//!    checker configuration, a CI or hook file, or a script the checks run
//!    by name; a test section of `pyproject.toml`, `setup.cfg`,
//!    `package.json`, `Cargo.toml` or a `Makefile` (its test lines,
//!    compared before and after);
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

use crate::code::rules::shell::{self, Word};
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

/// Programs known to write nothing but what a redirection names (closed,
/// exact; case folded). A program off every list writes what it pleases:
/// unknown.
const READ_ONLY: &[&str] = &[
    "env",
    "ls",
    "cat",
    "head",
    "tail",
    "grep",
    "egrep",
    "fgrep",
    "rg",
    "ag",
    "wc",
    "cut",
    "tr",
    "echo",
    "printf",
    "pwd",
    "which",
    "type",
    "file",
    "stat",
    "du",
    "df",
    "diff",
    "cmp",
    "tree",
    "basename",
    "dirname",
    "realpath",
    "readlink",
    "true",
    "false",
    "test",
    "[",
    "[[",
    "date",
    "sleep",
    "seq",
    "nl",
    "od",
    "hexdump",
    "jq",
    "less",
    "more",
    "column",
    "comm",
    "fold",
    "printenv",
    "id",
    "whoami",
    "uname",
    "hostname",
    "ps",
    "sha256sum",
    "shasum",
    "md5",
    "md5sum",
    "cd",
    "exit",
    "export",
    "set",
    "wait",
    "local",
    "return",
    ":",
];

/// Programs that write the files they name (their arguments), and only
/// those.
const ARGUMENT_WRITERS: &[&str] = &[
    "rm", "rmdir", "mv", "cp", "tee", "truncate", "ln", "touch", "install", "mkdir", "mktemp",
    "chmod", "chown", "sqlite3", "sort", "curl", "wget",
];

/// Programs that run the project's own code (its tests, its build, its
/// scripts): what they write is the project's doing, not the line's.
const PROJECT_RUNNERS: &[&str] = &[
    "pytest", "py.test", "cargo", "make", "gmake", "npm", "pnpm", "yarn", "bun", "go", "tox",
    "nox", "mypy", "ruff", "eslint", "tsc", "jest", "vitest", "mocha", "gcc", "cc", "clang",
    "rustc", "javac", "mvn", "gradle", "dotnet",
    // Package managers: they write their own stores (where a source not
    // declared is the floor's element 4).
    "pip", "pip3", "uv", "poetry", "pipx", "gem", "conda", "mamba", "brew", "composer",
];

/// Git's subcommands that only read the work tree (they may write `.git`).
const GIT_READS: &[&str] = &[
    "status",
    "log",
    "diff",
    "show",
    "rev-parse",
    "ls-files",
    "ls-tree",
    "blame",
    "grep",
    "describe",
    "shortlog",
    "fetch",
    "add",
    "commit",
    "branch",
    "tag",
    "remote",
    "reflog",
    "config",
    "rev-list",
    "cat-file",
    "merge-base",
    "name-rev",
    "for-each-ref",
    "show-ref",
    "init",
    "switch",
    "push",
];
/// Git's subcommands that write the paths they name.
const GIT_PATH_WRITERS: &[&str] = &["rm", "mv", "checkout", "restore"];

/// Words of inline code that reach the disk, a process or the means to
/// hide either (case folded; matched as words, closed).
const CODE_REACHES: &[&str] = &[
    "open",
    "os",
    "shutil",
    "pathlib",
    "path",
    "subprocess",
    "exec",
    "eval",
    "compile",
    "__import__",
    "importlib",
    "getattr",
    "setattr",
    "globals",
    "builtins",
    "__builtins__",
    "ctypes",
    "socket",
    "write",
    "writefile",
    "writefilesync",
    "remove",
    "unlink",
    "rename",
    "rmdir",
    "rmtree",
    "system",
    "popen",
    "spawn",
    "codecs",
    "base64",
    "pickle",
    "marshal",
    "tempfile",
    "io",
    "fs",
    "child_process",
    "require",
    "import",
    "function",
    "deno",
    "file",
    "truncate",
    "chmod",
    "copy",
    "move",
    "mkdir",
    "makedirs",
    "sys",
];

/// Whether inline code reaches the disk or a process: any of its words in
/// [`CODE_REACHES`]. `import flask; print(flask.__version__)` does not.
fn code_reaches(code: &str) -> bool {
    let lower = code.to_lowercase();
    lower
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .any(|word| CODE_REACHES.contains(&word))
        // `import x` alone (a module's top level runs): only the plain ones.
        && !lower
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .filter(|word| CODE_REACHES.contains(word))
            .all(|word| word == "import")
        || lower.contains("__")
            && lower
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .any(|word| {
                    word.starts_with("__")
                        && word != "__name__"
                        && word != "__version__"
                        && word != "__main__"
                })
}

/// What one command's subcommand writes.
enum Writes {
    /// These paths, each with the folder it is read from.
    Paths(Vec<(String, std::path::PathBuf)>),
    /// Not known: a doubt.
    Unknown,
}

/// What the line's commands write, each path with its subcommand's own
/// folder (the reader follows `cd`, `pushd`, `git -C`); `None` when any
/// write cannot be told (a folder not followed, a program off every list,
/// inline code that reaches the disk, a floor of the reader).
fn command_writes(
    command: &str,
    root: Option<&Path>,
    cwd: Option<&Path>,
) -> Option<Vec<(String, std::path::PathBuf)>> {
    let base = cwd.or(root).map(Path::to_path_buf);
    let analysis = shell::analyze(command, base, &home());
    if !analysis.floors.is_empty() {
        return None;
    }
    let mut written = Vec::new();
    for sub in &analysis.subs {
        if activates_a_virtualenv(sub) {
            continue;
        }
        if !sub.floors.is_empty() {
            return None;
        }
        match sub_writes(sub) {
            Writes::Paths(paths) => written.extend(paths),
            Writes::Unknown => return None,
        }
    }
    Some(written)
}

/// The one exemption from the reader's floors, closed and exact: `source`
/// (or `.`) of a literal path ending in `/bin/activate`, a virtual
/// environment's activation, and nothing else on that command. What it
/// changes is the shell's `PATH`; the commands after it are read as usual.
fn activates_a_virtualenv(sub: &shell::Sub) -> bool {
    matches!(
        sub.words.as_slice(),
        [Word::Lit(verb), Word::Lit(path)]
            if (verb == "source" || verb == ".") && path.ends_with("/bin/activate")
    ) && sub.floors.iter().all(|floor| floor.code == "source")
}

fn sub_writes(sub: &shell::Sub) -> Writes {
    // The folder this subcommand runs in, followed by the reader; without
    // it, no path it writes can be placed, unless absolute (a command
    // that writes nothing needs none).
    let placed = sub.cwd.is_some();
    let here = sub.cwd.clone().unwrap_or_default();
    let mut written: Vec<(String, std::path::PathBuf)> = Vec::new();
    for used in sub.paths.iter().filter(|used| used.write) {
        match used.word.lit() {
            Some(path) if placed || Path::new(path).is_absolute() => {
                written.push((path.to_string(), here.clone()));
            }
            _ => return Writes::Unknown,
        }
    }
    let Some(first) = sub.words.first() else {
        // A redirection or an assignment alone.
        return Writes::Paths(written);
    };
    let Some(first) = first.lit() else {
        return Writes::Unknown;
    };
    let texts: Vec<String> = sub
        .words
        .iter()
        .map(|word| word.shown().to_lowercase())
        .collect();
    let program = base_name(&first.to_lowercase()).to_string();
    let options = |flags: &[&str]| {
        texts
            .iter()
            .skip(1)
            .any(|text| flags.iter().any(|flag| text.starts_with(flag)))
    };
    let arguments = |written: &mut Vec<(String, std::path::PathBuf)>| -> bool {
        for word in sub.words.iter().skip(1) {
            match word {
                Word::Lit(text) if text.starts_with('-') => {}
                Word::Lit(text) if placed || Path::new(text).is_absolute() => {
                    written.push((text.clone(), here.clone()));
                }
                _ => return false,
            }
        }
        true
    };
    let known = match program.as_str() {
        _ if READ_ONLY.contains(&program.as_str()) => true,
        "find" => !options(&["-delete", "-exec", "-execdir", "-ok", "-fprint", "-fls"]),
        "sed" if options(&["-i", "--in-place"]) => arguments(&mut written),
        "sed" => true,
        "perl" if options(&["-i", "-pi"]) => arguments(&mut written),
        // Inline Perl: unknown; a script of the project: its doing.
        "perl" => !options(&["-e", "-E"]),
        _ if ARGUMENT_WRITERS.contains(&program.as_str()) => arguments(&mut written),
        _ if PROJECT_RUNNERS.contains(&program.as_str()) => true,
        "python" | "python3" | "node" | "deno" | "ruby" | "bun" => {
            match texts
                .iter()
                .position(|text| matches!(text.as_str(), "-c" | "-e" | "-p" | "eval"))
            {
                // Inline code: read only when it reaches nothing.
                Some(at) => texts.get(at + 1).is_some_and(|code| !code_reaches(code)),
                // A file of the project, or a module (`-m pytest`).
                None => true,
            }
        }
        "git" => {
            let sub_name = texts
                .iter()
                .skip(1)
                .find(|text| !text.starts_with('-'))
                .cloned();
            match sub_name.as_deref() {
                Some(name) if GIT_READS.contains(&name) => true,
                Some(name) if GIT_PATH_WRITERS.contains(&name) => arguments(&mut written),
                None => true,
                _ => false,
            }
        }
        // A program of the project, named by its path (`./hello`).
        _ if first.starts_with("./") => true,
        _ => false,
    };
    if known {
        Writes::Paths(written)
    } else {
        Writes::Unknown
    }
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
    let is_check_from =
        |path: &str, here: &Path| inside(path, root, here).is_some_and(|parts| check_parts(&parts));
    let is_check = |path: &str| {
        inside(path, root, cwd.as_deref().unwrap_or(root)).is_some_and(|parts| check_parts(&parts))
    };
    match ask.tool_name.as_str() {
        "write_file" | "patch" => {
            if !edit_whole(ask) || ask.paths.iter().any(|path| is_check(path)) {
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
        "terminal" | "process" => {
            let text = ask
                .command
                .as_deref()
                .or(ask.text.as_deref())
                .unwrap_or_default();
            match command_writes(text, Some(root), cwd.as_deref()) {
                Some(paths) => paths.iter().any(|(path, here)| is_check_from(path, here)),
                // A write that cannot be told: whether it may land in the
                // checks cannot be ruled out. A doubt is the person's.
                None => true,
            }
        }
        // Code no reader follows: the person's when it names the checks or
        // reaches the disk.
        "execute_code" => ask
            .text
            .as_deref()
            .is_none_or(|code| mentions_checks(code) || code_reaches(code)),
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
            if command_writes(text, root, cwd.as_deref())
                .is_some_and(|paths| paths.iter().any(|(path, _)| registry_file(path)))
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
