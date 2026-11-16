//! Where a path points (ADR-0126, `external_directory`): resolved against
//! the folder the command runs in, `~` expanded, `.` and `..` folded, and
//! the longest part of it that exists followed through its links, so a
//! link in the project that points out of it counts as out of it.

use std::path::{Component, Path, PathBuf};

/// What a path is to the project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// Inside the project, and none of the below.
    Inside,
    /// The project folder itself, or its history (`.git`): a command that
    /// writes there cannot be undone by the timeline.
    Protected,
    /// Outside the project, resolved (`~` shown for the home folder).
    Outside(PathBuf),
    /// A device every command may use (`/dev/null`, a standard stream).
    Device,
    /// Where it points is not known yet: a `..` after a part that does not
    /// exist, whose meaning depends on what that part becomes (a link).
    Unresolved,
}

/// Whether a path component names a repository's history: `.git` in any
/// case (macOS and Windows file systems ignore it) and with the trailing
/// dots and spaces Windows drops.
#[must_use]
pub fn is_git_component(name: &str) -> bool {
    name.trim_end_matches(['.', ' '])
        .eq_ignore_ascii_case(".git")
}

/// The files an agent or a tool of the person's runs or reads on its own,
/// with no action of the person (lot C4.3, second pass, the audit's
/// P2-X1): a write there plants something the next session runs. A write
/// or a change of entry under one of them always ASKS, whatever the rules,
/// the mode or the trust say (`decide::judge_path`). A closed, exact list;
/// each entry with what runs it:
///
/// Folders, at any depth (one component of the path):
/// - `.claude`: Claude Code reads its settings, hooks, permissions,
///   commands, agents and scheduled tasks when a session opens there;
/// - `.agents`, `.opencode`: the agents and commands Sub Rosa (C3.3) and
///   opencode load from a folder;
/// - `.husky`, `.githooks`: hooks git runs at a commit (through
///   `core.hooksPath`), the person's commit being no review of them.
///   (`.git/hooks` is already the protected history: `Place::Protected`.)
///
/// Files, at any depth (the last component):
/// - `CLAUDE.md`, `CLAUDE.local.md`, `AGENTS.md`, `AGENTS.local.md`:
///   instructions Claude Code, opencode and Sub Rosa put in an agent's
///   context on their own;
/// - `.mcp.json`, `opencode.json`: servers an agent starts on its own;
/// - `.envrc`: direnv runs it when a shell enters the folder (a
///   whitelisted prefix needs no `direnv allow`);
/// - `.pre-commit-config.yaml`: hooks pre-commit runs at each commit;
/// - `.claude.json`: Claude Code's own settings file in a home folder
///   (MCP servers, the projects it trusts).
///
/// Pairs of components, at any depth:
/// - `.subrosa/rules.json` (the folder's code rules, read before every
///   call) and `.subrosa/hooks.json` (hooks Sub Rosa runs); not the rest
///   of `.subrosa`, where Plan mode writes its plan (`plan.md`);
/// - `.github/workflows/*`: GitHub runs them on the next push;
/// - `.vscode/tasks.json` (a task may run when the folder opens),
///   `.vscode/settings.json` (programs and environment the editor's tools
///   run with), `.vscode/launch.json` (what a debug session runs);
/// - `.config/opencode/*`: opencode's own configuration in a home folder.
///
/// Where it applies (`decide::agent_config_floor`): inside the project,
/// from its folder; outside it (the person's `~/.claude`, a parent's
/// `CLAUDE.md`), on the whole path, at any depth. A path is judged on the
/// name it is written to AND on where it really points (links resolved).
/// A name with a character that is not ASCII is matched as if that
/// character could fold to any one to three ASCII letters (APFS folds case in
/// Unicode, `ſ` is `s`, `ß` is `ss`, and compares names normalized; a
/// combining mark is dropped): over-approximated, never guessed.
///
/// Left out on purpose: `package.json` (its scripts run when the person
/// runs npm, and an install's lifecycle scripts run under the person's
/// install; editing dependencies is everyday work an ask would slow, as
/// `Makefile` is: both run on a command of the person's), and other
/// editors' files no tool runs without an action.
pub const AGENT_CONFIG_DIRS: &[&str] = &[".claude", ".agents", ".opencode", ".husky", ".githooks"];
/// See [`AGENT_CONFIG_DIRS`].
pub const AGENT_CONFIG_FILES: &[&str] = &[
    "claude.md",
    "claude.local.md",
    "agents.md",
    "agents.local.md",
    ".mcp.json",
    "opencode.json",
    ".envrc",
    ".pre-commit-config.yaml",
    ".claude.json",
];
/// See [`AGENT_CONFIG_DIRS`]: a folder, then a file in it (`*`: any).
pub const AGENT_CONFIG_PAIRS: &[(&str, &str)] = &[
    (".subrosa", "rules.json"),
    (".subrosa", "hooks.json"),
    (".github", "workflows"),
    (".vscode", "tasks.json"),
    (".vscode", "settings.json"),
    (".vscode", "launch.json"),
    (".config", "opencode"),
];

/// A combining mark, which normalization moves or drops (NFD/NFC).
fn combining(c: char) -> bool {
    matches!(u32::from(c),
        0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F)
}

/// Whether a path component (as written) may name `entry` (lowercase
/// ASCII) on a file system that folds case in Unicode and compares names
/// normalized: trailing dots and spaces dropped (Windows), combining marks
/// dropped, ASCII compared without case, and any other character taken as
/// standing for one to three letters of the entry (a fold may expand:
/// `ß` is `ss`, `ﬃ` is `ffi`; it never gives a dot or a dash). Never a
/// false "no" for a name APFS would open as the entry; a false "yes" only
/// for a name that is not ASCII.
#[must_use]
pub fn component_may_be(component: &str, entry: &str) -> bool {
    let name: Vec<char> = component
        .trim_end_matches(['.', ' '])
        .chars()
        .filter(|c| !combining(*c))
        .collect();
    let target: Vec<char> = entry.chars().collect();
    // reach[j]: the first i characters of the name can stand for the first
    // j of the entry.
    let mut reach = vec![false; target.len() + 1];
    reach[0] = true;
    for c in &name {
        let mut next = vec![false; target.len() + 1];
        for j in 0..=target.len() {
            if !reach[j] {
                continue;
            }
            if c.is_ascii() {
                if j < target.len() && c.to_ascii_lowercase() == target[j] {
                    next[j + 1] = true;
                }
            } else {
                // A fold gives letters only: never a dot or a dash.
                for width in 1..=3 {
                    if j + width <= target.len()
                        && target[j..j + width].iter().all(char::is_ascii_lowercase)
                    {
                        next[j + width] = true;
                    }
                }
            }
        }
        reach = next;
    }
    reach[target.len()]
}

/// The entry of the closed list a path falls under, if any: `path` is the
/// path from the project's folder for a path inside it, the whole path for
/// one outside it. Compared as [`component_may_be`] says.
#[must_use]
pub fn agent_config(path: &Path) -> Option<String> {
    let parts: Vec<String> = path
        .components()
        .filter_map(|component| match component {
            Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    for part in &parts {
        if let Some(dir) = AGENT_CONFIG_DIRS
            .iter()
            .find(|dir| component_may_be(part, dir))
        {
            return Some(format!("{dir}/"));
        }
    }
    if let Some(last) = parts.last() {
        if let Some(file) = AGENT_CONFIG_FILES
            .iter()
            .find(|file| component_may_be(last, file))
        {
            return Some((*file).to_string());
        }
    }
    for pair in parts.windows(2) {
        for (dir, file) in AGENT_CONFIG_PAIRS {
            if component_may_be(&pair[0], dir) && component_may_be(&pair[1], file) {
                return Some(format!("{dir}/{file}"));
            }
        }
    }
    None
}

/// Whether a path whose last component is the folder of a pair of the
/// closed list (`.github`, `.vscode`, `.subrosa`, `.config`): creating,
/// moving or replacing it, or copying into it, may make one of the pair's
/// files appear, which no word names (the security review of
/// `agent_config`, defect 1).
#[must_use]
pub fn agent_config_prefix(path: &Path) -> Option<String> {
    let last = path
        .components()
        .rev()
        .find_map(|component| match component {
            Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })?;
    AGENT_CONFIG_PAIRS
        .iter()
        .map(|(dir, _)| *dir)
        .find(|dir| component_may_be(&last, dir))
        .map(|dir| format!("{dir}/"))
}

/// The devices a command may name without leaving the project.
fn is_device(path: &Path) -> bool {
    let text = path.to_string_lossy();
    matches!(
        text.as_ref(),
        "/dev/null"
            | "/dev/stdin"
            | "/dev/stdout"
            | "/dev/stderr"
            | "/dev/tty"
            | "/dev/zero"
            | "/dev/random"
            | "/dev/urandom"
    ) || text
        .strip_prefix("/dev/fd/")
        .is_some_and(|fd| !fd.is_empty() && fd.chars().all(|c| c.is_ascii_digit()))
}

/// `raw` (as the command wrote it, `~` not yet expanded) made absolute
/// against `cwd`, with `.` and `..` folded without touching the disk.
#[must_use]
pub fn absolute(raw: &str, cwd: &Path, home: &Path) -> PathBuf {
    let expanded = if raw == "~" {
        home.to_path_buf()
    } else if let Some(rest) = raw.strip_prefix("~/") {
        home.join(rest)
    } else if raw.starts_with('~') {
        // `~user`: another person's home, outside by construction.
        PathBuf::from("/").join(raw)
    } else {
        PathBuf::from(raw)
    };
    let joined = if expanded.is_absolute() {
        expanded
    } else {
        cwd.join(expanded)
    };
    let mut out = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// What [`real`] returns for a path whose `..` follows a missing part.
const UNRESOLVED: &str = "\0unresolved";

/// The most links followed while resolving one path.
const MAX_LINKS: usize = 40;

/// The path as the disk sees it, resolved the way the system does:
/// component by component from the root, each link followed where it
/// stands **before** a later `..` is applied (so `link/..` is the parent
/// of the link's target, not the folder holding the link), a missing part
/// kept as written. Never a canonicalization of only the longest existing
/// ancestor, which would fold `a/link/../b` into `a/b`.
#[must_use]
pub fn real(path: &Path) -> PathBuf {
    // The drive of a Windows path, then its root.
    let mut out = match path.components().next() {
        Some(Component::Prefix(prefix)) => {
            let mut drive = PathBuf::from(prefix.as_os_str());
            drive.push(std::path::MAIN_SEPARATOR_STR);
            drive
        }
        _ => PathBuf::from("/"),
    };
    let base = out.clone();
    let mut queue: std::collections::VecDeque<std::ffi::OsString> = path
        .components()
        .filter_map(|component| match component {
            Component::Normal(name) => Some(name.to_os_string()),
            Component::ParentDir => Some("..".into()),
            _ => None,
        })
        .collect();
    let mut hops = 0;
    let mut missing = false;
    while let Some(part) = queue.pop_front() {
        if part == ".." {
            if missing {
                // What `..` means after a part that does not exist yet
                // depends on what that part becomes.
                return PathBuf::from(UNRESOLVED);
            }
            out.pop();
            continue;
        }
        let next = out.join(&part);
        if missing {
            out = next;
            continue;
        }
        match std::fs::symlink_metadata(&next) {
            Ok(meta) if meta.file_type().is_symlink() && hops < MAX_LINKS => {
                hops += 1;
                let Ok(target) = std::fs::read_link(&next) else {
                    out = next;
                    missing = true;
                    continue;
                };
                if target.is_absolute() {
                    out.clone_from(&base);
                }
                let mut parts: Vec<std::ffi::OsString> = target
                    .components()
                    .filter_map(|component| match component {
                        Component::Normal(name) => Some(name.to_os_string()),
                        Component::ParentDir => Some("..".into()),
                        _ => None,
                    })
                    .collect();
                while let Some(last) = parts.pop() {
                    queue.push_front(last);
                }
            }
            Ok(_) => out = next,
            Err(_) => {
                out = next;
                missing = true;
            }
        }
    }
    out
}

/// `raw` from `cwd` with `~` expanded, then resolved by [`real`]: the
/// folder it starts from is resolved too.
#[must_use]
pub fn resolve(raw: &str, cwd: &Path, home: &Path) -> PathBuf {
    let expanded = if raw == "~" {
        home.to_path_buf()
    } else if let Some(rest) = raw.strip_prefix("~/") {
        home.join(rest)
    } else if raw.starts_with('~') {
        PathBuf::from("/").join(raw)
    } else {
        PathBuf::from(raw)
    };
    if expanded.is_absolute() {
        real(&expanded)
    } else {
        real(&cwd.join(expanded))
    }
}

/// Whether a glob segment could name `.git` (`.*`, `.g*`, `.gi?`). The
/// shell matches a leading dot only when the pattern writes it, so `*`
/// never does; a bracket class after the dot is taken as one that could.
fn may_name_git(segment: &str) -> bool {
    segment.starts_with('.')
        && (segment.contains('[')
            || (segment.contains(['*', '?'])
                && super::glob::matches(&segment.to_ascii_lowercase(), ".git")))
}

/// Where `raw` points, for a command running in `cwd` of the project
/// `root` (canonical). `None` root: no project is known, everything is
/// outside.
#[must_use]
pub fn place(raw: &str, cwd: &Path, home: &Path, root: Option<&Path>) -> Place {
    let absolute = absolute(raw, cwd, home);
    if is_device(&absolute) {
        return Place::Device;
    }
    let resolved = resolve(raw, cwd, home);
    if resolved.as_os_str() == UNRESOLVED {
        return Place::Unresolved;
    }
    if is_device(&resolved) {
        return Place::Device;
    }
    let Some(root) = root else {
        return Place::Outside(shown(&resolved, home));
    };
    let Ok(relative) = resolved.strip_prefix(root) else {
        return Place::Outside(shown(&resolved, home));
    };
    // The project itself, or any `.git` at any depth (a nested repository
    // runs its own hooks and configuration as much as the project's).
    if relative.as_os_str().is_empty() {
        return Place::Protected;
    }
    let git = relative.components().any(|component| match component {
        Component::Normal(name) => {
            let name = name.to_string_lossy();
            is_git_component(&name) || may_name_git(&name)
        }
        _ => false,
    });
    if git {
        Place::Protected
    } else {
        Place::Inside
    }
}

/// A path as a person reads it: under the home folder, with `~`.
#[must_use]
pub fn shown(path: &Path, home: &Path) -> PathBuf {
    let home_real = real(home);
    for base in [home, home_real.as_path()] {
        if let Ok(rest) = path.strip_prefix(base) {
            return if rest.as_os_str().is_empty() {
                PathBuf::from("~")
            } else {
                Path::new("~").join(rest)
            };
        }
    }
    path.to_path_buf()
}

/// Whether a literal word reads as a path: absolute, from the home folder,
/// relative with a `/`, or `.` and `..`. A URL is not one.
#[must_use]
pub fn looks_like_path(word: &str) -> bool {
    if word.is_empty() || word.contains("://") {
        return false;
    }
    word.starts_with('/')
        || word.starts_with('~')
        || word == "."
        || word == ".."
        || word.starts_with("./")
        || word.starts_with("../")
        || word.contains('/')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_placed_after_folding_and_links() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let root = base.join("project");
        let home = base.join("home");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        let at = |raw: &str| place(raw, &root, &home, Some(&root));
        assert_eq!(at("src/main.rs"), Place::Inside);
        assert_eq!(at("./new/file"), Place::Inside);
        assert_eq!(at("src/../src/x"), Place::Inside);
        assert_eq!(at("."), Place::Protected);
        assert_eq!(at(".git/config"), Place::Protected);
        assert_eq!(at(".*"), Place::Protected);
        assert_eq!(at(".g*"), Place::Protected);
        assert_eq!(at(".github/x"), Place::Inside);
        assert_eq!(at("*"), Place::Inside);
        assert_eq!(at(".."), Place::Outside(base.clone()));
        assert_eq!(at("~"), Place::Outside(PathBuf::from("~")));
        assert_eq!(
            at("~/.ssh/id_rsa"),
            Place::Outside(PathBuf::from("~/.ssh/id_rsa"))
        );
        assert_eq!(at("/dev/null"), Place::Device);
        assert_eq!(
            at("/etc/passwd"),
            Place::Outside(real(Path::new("/etc/passwd")))
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&home, root.join("out")).unwrap();
            assert_eq!(at("out/x"), Place::Outside(PathBuf::from("~/x")));
            // `deep/..` after a link is the parent of the link's target:
            // `src/deep` points to `~/.ssh/keys`, so `src/deep/../id_rsa`
            // is `~/.ssh/id_rsa`, not `src/id_rsa`.
            std::fs::create_dir_all(home.join(".ssh/keys")).unwrap();
            std::os::unix::fs::symlink(home.join(".ssh/keys"), root.join("src/deep")).unwrap();
            assert_eq!(
                at("src/deep/../id_rsa"),
                Place::Outside(PathBuf::from("~/.ssh/id_rsa"))
            );
            // A link to a link, and a relative link, are followed too.
            std::os::unix::fs::symlink("../out", root.join("src/up")).unwrap();
            assert_eq!(at("src/up/y"), Place::Outside(PathBuf::from("~/y")));
        }
    }

    #[test]
    fn a_url_is_no_path() {
        assert!(looks_like_path("src/x.rs"));
        assert!(looks_like_path("~"));
        assert!(!looks_like_path("https://example.com/x"));
        assert!(!looks_like_path("main"));
    }
}

/// The most files one glob may name before the decision asks instead.
pub const MAX_GLOB_MATCHES: usize = 1000;

/// What a glob names on disk at decision time (ADR-0126 addendum).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Expansion {
    /// Nothing matches: bash leaves the word as written.
    Literal,
    /// The files it names, as bash writes them, sorted.
    Matches(Vec<String>),
    /// More than [`MAX_GLOB_MATCHES`].
    TooMany,
    /// A form this reading does not follow (a bracket class).
    Unsupported,
}

fn wildcard(segment: &str) -> bool {
    segment.contains(['*', '?'])
}

/// Expands `pattern` from `cwd` the way bash does by default: no
/// `dotglob` (a name with a leading dot matches only a pattern that writes
/// the dot), no `globstar` (`**` is `*`), no `extglob`, `.` and `..`
/// never matched; with no match, the word stays as written.
#[must_use]
pub fn expand(pattern: &str, cwd: &Path, home: &Path) -> Expansion {
    expand_as(pattern, cwd, home, false)
}

/// [`expand`] as one bash does: `skips_dots` as bash 5.2 and later
/// (`globskipdots`: `.*` never gives `.` nor `..`); otherwise as bash 3.2,
/// the runtime's on macOS, whose `.*` gives `.` and `..` too. The rules
/// judge the second, the larger: the union of both (ADR-0126, eighth
/// addendum).
#[must_use]
pub fn expand_as(pattern: &str, cwd: &Path, home: &Path, skips_dots: bool) -> Expansion {
    if pattern.contains('[') {
        return Expansion::Unsupported;
    }
    let (base, shown, rest) = if let Some(rest) = pattern.strip_prefix('/') {
        (PathBuf::from("/"), "/".to_string(), rest)
    } else if let Some(rest) = pattern.strip_prefix("~/") {
        (home.to_path_buf(), "~/".to_string(), rest)
    } else {
        (cwd.to_path_buf(), String::new(), pattern)
    };
    let mut found: Vec<(PathBuf, String)> = vec![(base, shown)];
    let segments: Vec<&str> = rest.split('/').collect();
    for (at, segment) in segments.iter().enumerate() {
        let last = at + 1 == segments.len();
        if segment.is_empty() {
            if last {
                for (_, shown) in &mut found {
                    shown.push('/');
                }
            }
            continue;
        }
        let mut next = Vec::new();
        if !wildcard(segment) {
            for (path, shown) in found {
                next.push((
                    path.join(segment),
                    format!("{shown}{segment}{}", if last { "" } else { "/" }),
                ));
            }
        } else {
            let segment = segment.replace("**", "*");
            for (path, shown) in &found {
                let Ok(entries) = std::fs::read_dir(path) else {
                    continue;
                };
                let mut names: Vec<String> = entries
                    .filter_map(Result::ok)
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .filter(|name| !name.starts_with('.') || segment.starts_with('.'))
                    .filter(|name| name != "." && name != "..")
                    .filter(|name| super::glob::segment_matches(&segment, name))
                    .collect();
                // `.` and `..`, which no listing holds: a segment written
                // with its leading dot matches them under bash 3.2.
                if !skips_dots && segment.starts_with('.') {
                    for dots in [".", ".."] {
                        if super::glob::segment_matches(&segment, dots) {
                            names.push(dots.to_string());
                        }
                    }
                }
                names.sort();
                for name in names {
                    next.push((
                        path.join(&name),
                        format!("{shown}{name}{}", if last { "" } else { "/" }),
                    ));
                    if next.len() > MAX_GLOB_MATCHES {
                        return Expansion::TooMany;
                    }
                }
            }
        }
        found = next;
    }
    let mut matches: Vec<String> = found
        .into_iter()
        .filter(|(path, _)| std::fs::symlink_metadata(path).is_ok())
        .map(|(_, shown)| shown)
        .collect();
    if matches.is_empty() {
        return Expansion::Literal;
    }
    matches.sort();
    Expansion::Matches(matches)
}

#[cfg(test)]
mod expand_tests {
    use super::*;

    #[test]
    fn a_glob_expands_as_bash_does_by_default() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("src/deep")).unwrap();
        for name in [
            "src/a.rs",
            "src/b.rs",
            "src/.hidden.rs",
            "src/deep/c.rs",
            "x y.txt",
        ] {
            std::fs::write(root.join(name), "").unwrap();
        }
        let at = |pattern: &str| expand(pattern, &root, &root);
        assert_eq!(
            at("src/*.rs"),
            Expansion::Matches(vec!["src/a.rs".into(), "src/b.rs".into()])
        );
        assert_eq!(
            at("src/.*.rs"),
            Expansion::Matches(vec!["src/.hidden.rs".into()])
        );
        // No globstar: `**` is `*`.
        assert_eq!(
            at("src/**/*.rs"),
            Expansion::Matches(vec!["src/deep/c.rs".into()])
        );
        assert_eq!(at("*.txt"), Expansion::Matches(vec!["x y.txt".into()]));
        assert_eq!(at("*.none"), Expansion::Literal);
        assert_eq!(at("src/[ab].rs"), Expansion::Unsupported);
        for i in 0..=MAX_GLOB_MATCHES {
            std::fs::write(root.join(format!("src/deep/f{i}")), "").unwrap();
        }
        assert_eq!(at("src/deep/*"), Expansion::TooMany);
    }
}
