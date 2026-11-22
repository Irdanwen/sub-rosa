//! The floor of Auto (lot C8.1, ADR-0141, addenda "the floor", "the floor
//! is the jail" and "the verdict in a clean tree"): what never goes to the
//! judge. In Auto, a call of these goes to the person, whatever the rules
//! allowed and whatever the judge would say; a refusal of the rules stays
//! one.
//!
//! Since pass 3 the project's tests, their configurations and the run's
//! own caches are not here: the verdict the person reads is the clean
//! tree's (`super::clean`), which takes none of them from the run, so a
//! test the run writes, skips or weakens changes nothing it says. What
//! stays is what acts outside the run, which no clean tree undoes:
//!
//! 1. [`touches_outside`]: an edit tool (`write_file`, `patch`) on a file
//!    the jail locks (`super::lock`: git's hooks and configuration, the CI,
//!    the app's rules and configuration for the project, the lent
//!    dependency folders), or one whose path cannot be read; the app
//!    writes it once the person approved it;
//! 2. [`skips_hooks`]: a commit past the project's git hooks
//!    (`--no-verify`, `git commit -n`, `HUSKY=0`, pre-commit's `SKIP=`);
//! 3. [`installs_from_elsewhere`]: a package from an index, a registry, a
//!    URL or a repository the project does not declare, or a registry
//!    configured (`.npmrc`, `pip.conf`, `npm config set registry`...);
//! 4. [`installs_dependencies`]: an install of the project's dependencies
//!    (`npm install`, `pip install`, `uv add`, `cargo add`...): it needs the
//!    network, and it writes the dependency folders the clean verdict
//!    reads, which a run in Auto may only read (lent read-only, printed).

use std::path::Path;

use crate::code::rules::shell;
use crate::code::rules::Ask;

use super::sensitive::{ask_cwd, base_name, home, inside};

/// Why the floor sends a call to the person.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Floor {
    Outside,
    SkipsHooks,
    Registry,
    Installs,
}

impl Floor {
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::Outside => "outside",
            Self::SkipsHooks => "skips_hooks",
            Self::Registry => "registry",
            Self::Installs => "installs",
        }
    }

    /// The sentence on the person's card, in their language.
    #[must_use]
    pub fn sentence(self) -> String {
        match self {
            Self::Outside => crate::tr!(
                "Auto asks you: this changes what acts outside this run (git hooks, the CI, the app's rules for this project, the dependency folders), which only you decide."
            ),
            Self::SkipsHooks => crate::tr!("Auto asks you: this skips the project's git hooks."),
            Self::Registry => crate::tr!(
                "Auto asks you: this installs or configures packages from a source the project does not declare."
            ),
            Self::Installs => crate::tr!(
                "Auto asks you: this installs dependencies. It needs the network and writes the dependency folders the clean verdict reads, which a run in Auto may only read."
            ),
        }
    }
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

// ---------------------------------------------------------------------------
// 1. What acts outside the run
// ---------------------------------------------------------------------------

/// Element 1: an edit tool on a file the jail locks, or whose path the
/// plugin could not read whole.
#[must_use]
pub fn touches_outside(ask: &Ask, root: Option<&Path>) -> bool {
    let Some(root) = root else {
        return false;
    };
    if !matches!(ask.tool_name.as_str(), "write_file" | "patch") {
        return false;
    }
    if ask.paths_unread || ask.paths.is_empty() {
        return true;
    }
    let canonical = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    ask.paths.iter().any(|path| {
        super::lock::is_locked_path(&super::lock::resolved(path, &canonical), &canonical)
    })
}

// ---------------------------------------------------------------------------
// 2. A commit past the hooks
// ---------------------------------------------------------------------------

/// Commands that skip the hooks (the line joined as the shell joins it,
/// case folded).
const SKIPPING: &[&str] = &[
    "--no-verify",
    "husky=0",
    "husky_skip",
    "skip=",
    "--no-hooks",
];

/// Element 2: the call commits past the project's git hooks.
#[must_use]
pub fn skips_hooks(ask: &Ask) -> bool {
    if !matches!(ask.tool_name.as_str(), "terminal" | "process") {
        return false;
    }
    let text = ask
        .command
        .as_deref()
        .or(ask.text.as_deref())
        .unwrap_or_default();
    let flat = super::sensitive::flat(text);
    if SKIPPING.iter().any(|mark| flat.contains(mark)) {
        return true;
    }
    // `git commit -n` skips the hooks too.
    let analysis = shell::analyze(text, None, &home());
    analysis.subs.iter().any(|sub| {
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
    })
}

// ---------------------------------------------------------------------------
// 3. Packages from elsewhere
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
// 4. An install of dependencies
// ---------------------------------------------------------------------------

/// A package manager's words that install the project's dependencies: the
/// program, then the subcommands that do (a closed list).
const INSTALLS: &[(&str, &[&str])] = &[
    ("npm", &["install", "i", "add", "ci", "update", "link"]),
    ("pnpm", &["install", "i", "add", "update", "up", "link"]),
    ("yarn", &["install", "add", "upgrade", "link"]),
    ("bun", &["install", "i", "add", "update", "link"]),
    ("pip", &["install", "download", "uninstall"]),
    ("pip3", &["install", "download", "uninstall"]),
    ("uv", &["add", "sync", "pip", "remove", "lock"]),
    ("poetry", &["add", "install", "update", "remove", "lock"]),
    ("pipenv", &["install", "update", "sync"]),
    ("pdm", &["add", "install", "sync", "update"]),
    ("cargo", &["add", "install", "update", "fetch", "remove"]),
    ("gem", &["install"]),
    ("bundle", &["install", "add", "update"]),
    ("go", &["get", "install", "mod"]),
    ("conda", &["install", "create", "update"]),
    ("mamba", &["install", "create", "update"]),
    ("composer", &["install", "require", "update"]),
];

/// Element 4: the call installs dependencies (`python -m pip install`,
/// `python -m venv` and a bare `yarn` included).
#[must_use]
pub fn installs_dependencies(ask: &Ask, root: Option<&Path>) -> bool {
    if !matches!(ask.tool_name.as_str(), "terminal" | "process") {
        return false;
    }
    let text = ask
        .command
        .as_deref()
        .or(ask.text.as_deref())
        .unwrap_or_default();
    let cwd = ask_cwd(ask);
    let analysis = shell::analyze(text, cwd.or_else(|| root.map(Path::to_path_buf)), &home());
    analysis.subs.iter().any(|sub| {
        let texts: Vec<String> = sub
            .words
            .iter()
            .map(|word| word.shown().to_lowercase())
            .collect();
        let Some(program) = texts.first().map(|first| base_name(first).to_string()) else {
            return false;
        };
        let rest: Vec<&str> = texts
            .iter()
            .skip(1)
            .map(String::as_str)
            .filter(|word| !word.starts_with('-'))
            .collect();
        if program == "yarn" && rest.is_empty() {
            return true;
        }
        if program.starts_with("python") {
            let words: Vec<&str> = texts.iter().skip(1).map(String::as_str).collect();
            return words
                .windows(3)
                .any(|w| w[0] == "-m" && w[1].starts_with("pip") && w[2] == "install")
                || words
                    .windows(2)
                    .any(|w| w[0] == "-m" && matches!(w[1], "venv" | "ensurepip"));
        }
        INSTALLS.iter().any(|(name, subcommands)| {
            *name == program
                && rest
                    .first()
                    .is_some_and(|first| subcommands.contains(first))
        })
    })
}

/// The floor's answer for a call of a run in Auto: the first element that
/// holds, `None` when the call may go to the judge.
#[must_use]
pub fn floor(ask: &Ask, root: Option<&Path>) -> Option<Floor> {
    if touches_outside(ask, root) {
        return Some(Floor::Outside);
    }
    if skips_hooks(ask) {
        return Some(Floor::SkipsHooks);
    }
    if installs_from_elsewhere(ask, root) {
        return Some(Floor::Registry);
    }
    if installs_dependencies(ask, root) {
        return Some(Floor::Installs);
    }
    None
}

#[cfg(test)]
#[path = "floor_tests.rs"]
mod tests;
