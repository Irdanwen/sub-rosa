//! The project's checks locked by the jail, in Auto (lot C8.1, ADR-0141,
//! addendum "the floor is the jail"). A static reading of what a command
//! writes never wins the race against the ways to write: `python -c`,
//! `bun -e`, `sqlite3 .shell`, a script the agent wrote, `git -C`, `cd`.
//! The effect is held instead: a run in Auto is jailed with a profile that
//! refuses every write, creation, removal, rename, link and clone on the
//! project's checks, whatever writes them (EPERM). What the agent then
//! wants to change there goes through an edit tool, whose call goes to the
//! person, never to the judge; an approved edit is written by the app,
//! outside the jail ([`serve_write`]), and the person may lift the lock
//! for one file of one run with a gesture ([`unlock`]).
//!
//! The checks, case folded (the volume folds names): every folder named
//! `tests`, `test`, `__tests__` or `spec`; the CI and hook folders
//! (`.github/workflows`, `.circleci`, `.gitlab`, `.buildkite`, `.husky`);
//! test files by their names (`test_*.py`, `*_test.py`, `*_test.go`,
//! `*_spec.rb`, `*.test.*`, `*.spec.*`); the test and checker
//! configurations; the scripts the checks run by name; and every file of
//! these the project holds when the run opens, listed by name. One pattern
//! list, read twice: written as the profile's regexes ([`checks_section`])
//! and compiled here to say whether a path is locked ([`is_locked_path`]);
//! the jail tests hold that the two agree.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

/// Folder names locked at any depth, with all they hold.
const FOLDERS: &[&str] = &["tests", "test", "__tests__", "spec"];
/// Folders locked at any depth, by their path.
const FOLDER_PATHS: &[&str] = &[
    ".github/workflows",
    ".circleci",
    ".gitlab",
    ".buildkite",
    ".husky",
];
/// File names locked at any depth.
const NAMES: &[&str] = &[
    "conftest.py",
    "pytest.ini",
    "tox.ini",
    "mypy.ini",
    "noxfile.py",
    ".coveragerc",
    ".flake8",
    ".pylintrc",
    "ruff.toml",
    ".ruff.toml",
    "clippy.toml",
    ".clippy.toml",
    "biome.json",
    "biome.jsonc",
    ".gitlab-ci.yml",
    ".travis.yml",
    ".drone.yml",
    "jenkinsfile",
    "azure-pipelines.yml",
    "bitbucket-pipelines.yml",
    ".pre-commit-config.yaml",
];
/// Name shapes: (prefix, suffix), each a regex fragment of one name.
const SHAPES: &[(&str, &str)] = &[
    ("test_", r"\.py"),
    ("", r"_test\.py"),
    ("", r"_test\.go"),
    ("", r"_spec\.rb"),
    ("", r"\.test\.[^/]+"),
    ("", r"\.spec\.[^/]+"),
    ("jest\\.config\\.", ""),
    ("vitest\\.config\\.", ""),
    ("vitest\\.workspace\\.", ""),
    ("karma\\.conf\\.", ""),
    ("playwright\\.config\\.", ""),
    ("cypress\\.config\\.", ""),
    ("eslint\\.config\\.", ""),
    ("\\.eslintrc", ""),
    ("\\.mocharc", ""),
    ("tsconfig", r"\.json"),
];
/// Scripts the checks run by their name (any extension, or none).
const SCRIPTS: &[&str] = &[
    "test",
    "tests",
    "run_tests",
    "run-tests",
    "check",
    "checks",
    "lint",
    "ci",
];

/// The most files of the checks listed by name in a profile.
const MAX_LISTED: usize = 2000;
/// The most entries walked to list them.
const MAX_WALKED: usize = 50_000;

/// A regex fragment matching `text` with its letters in either case.
fn fold(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_ascii_alphabetic() {
            out.push('[');
            out.push(c.to_ascii_uppercase());
            out.push(c.to_ascii_lowercase());
            out.push(']');
        } else if matches!(
            c,
            '.' | '+' | '(' | ')' | '[' | ']' | '{' | '}' | '^' | '$' | '|' | '?' | '*'
        ) {
            out.push('\\');
            out.push(c);
        } else {
            out.push(c);
        }
    }
    out
}

/// A regex fragment (already a regex) with its literal letters folded.
fn fold_regex(fragment: &str) -> String {
    let mut out = String::new();
    let mut escaped = false;
    let mut class = false;
    for c in fragment.chars() {
        if escaped {
            out.push(c);
            escaped = false;
            continue;
        }
        match c {
            '\\' => {
                out.push(c);
                escaped = true;
            }
            '[' => {
                class = true;
                out.push(c);
            }
            ']' => {
                class = false;
                out.push(c);
            }
            c if c.is_ascii_alphabetic() && !class => {
                out.push('[');
                out.push(c.to_ascii_uppercase());
                out.push(c.to_ascii_lowercase());
                out.push(']');
            }
            c => out.push(c),
        }
    }
    out
}

fn escape(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        if matches!(
            ch,
            '\\' | '.' | '+' | '*' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '^' | '$' | '|'
        ) {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}

/// The patterns, each a whole regex over the absolute path, under the
/// project folder `root` (canonical). No alternation: one rule each.
#[must_use]
pub fn patterns(root: &Path) -> Vec<String> {
    let at = escape(&root.to_string_lossy());
    let mut out = Vec::new();
    for name in FOLDERS {
        out.push(format!("^{at}/(.+/)?{}(/.*)?$", fold(name)));
    }
    for path in FOLDER_PATHS {
        out.push(format!("^{at}/(.+/)?{}(/.*)?$", fold(path)));
    }
    for name in NAMES {
        out.push(format!("^{at}/(.+/)?{}$", fold(name)));
    }
    for (prefix, suffix) in SHAPES {
        out.push(format!(
            "^{at}/(.+/)?{}[^/]*{}$",
            fold_regex(prefix),
            fold_regex(suffix)
        ));
    }
    for name in SCRIPTS {
        out.push(format!("^{at}/(.+/)?{}(\\.[^/]*)?$", fold(name)));
    }
    out
}

static COMPILED: LazyLock<Mutex<HashMap<PathBuf, Vec<regex::Regex>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Whether the absolute path `path` is a locked check of the project
/// `root`: the profile's own patterns, compiled.
#[must_use]
pub fn is_locked_path(path: &Path, root: &Path) -> bool {
    let mut compiled = COMPILED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let rules = compiled.entry(root.to_path_buf()).or_insert_with(|| {
        patterns(root)
            .iter()
            .filter_map(|pattern| regex::Regex::new(pattern).ok())
            .collect()
    });
    let text = path.to_string_lossy();
    rules.iter().any(|rule| rule.is_match(&text))
}

/// A path a call names, as the kernel reaches it: placed in `root` when
/// relative, its links and case resolved.
#[must_use]
pub fn resolved(raw: &str, root: &Path) -> PathBuf {
    let path = Path::new(raw.trim());
    crate::code::rules::paths::real(&if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    })
}

/// The files of the checks the project holds now, by name (the profile
/// also lists them literally), walked without following a link.
#[must_use]
pub fn listed(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    let mut walked = 0usize;
    while let Some(folder) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            walked += 1;
            if walked > MAX_WALKED || found.len() >= MAX_LISTED {
                return found;
            }
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if kind.is_dir()
                && !matches!(
                    name.as_str(),
                    ".git" | "node_modules" | "target" | ".venv" | "venv"
                )
            {
                stack.push(path.clone());
            }
            if !kind.is_symlink() && is_locked_path(&path, root) {
                found.push(path);
            }
        }
    }
    found
}

/// The profile's section that locks the checks of `root` (canonical):
/// written after every grant, so none reopens them.
#[must_use]
pub fn checks_section(root: &Path) -> String {
    let canonical = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let root = canonical.as_path();
    let mut out = String::from(";; The project's checks: locked in Auto (lot C8.1, ADR-0141).\n");
    for pattern in patterns(root) {
        out.push_str(&format!(
            "(deny file-write* file-link file-clone (regex #\"{}\"))\n",
            pattern.replace('"', "\\\"")
        ));
    }
    let quote = |path: &Path| {
        path.to_string_lossy()
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
    };
    let mut ancestors = std::collections::BTreeSet::new();
    for path in listed(root) {
        out.push_str(&format!(
            "(deny file-write* file-link file-clone (literal \"{}\"))\n",
            quote(&path)
        ));
        // Its folders up to the project's, the project's own included: a
        // folder that holds a check is never renamed nor removed, or the
        // check would leave its place whole (`mv pkg/app pkg/old`). Only
        // the folder itself: what is made inside it is judged by its own
        // path.
        let mut folder = path.parent();
        while let Some(at) = folder {
            if !at.starts_with(root) {
                break;
            }
            ancestors.insert(at.to_path_buf());
            folder = at.parent();
        }
    }
    for folder in &ancestors {
        out.push_str(&format!(
            "(deny file-write* (literal \"{}\"))\n",
            quote(folder)
        ));
    }
    out.push('\n');
    out
}

// ---------------------------------------------------------------------------
// The runs started locked, the person's unlocks, the writes served
// ---------------------------------------------------------------------------

static LOCKED_RUNS: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));
/// The edits the floor sent to the person that the app may write once the
/// runtime runs them (the person approved): (run, call id) to (session,
/// sha-256 of the call's arguments).
/// (run, call id) to (session, hash of the arguments).
type Serves = HashMap<(String, String), (String, String)>;
static SERVES: LazyLock<Mutex<Serves>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The run's runtime was started with its checks locked (or no longer is).
pub fn mark_locked(run_id: &str, on: bool) {
    let mut runs = locked(&LOCKED_RUNS);
    if on {
        runs.insert(run_id.to_string());
    } else {
        runs.remove(run_id);
    }
}

/// Whether the run's runtime was started with its checks locked.
#[must_use]
pub fn is_locked(run_id: &str) -> bool {
    locked(&LOCKED_RUNS).contains(run_id)
}

/// Whether the person lifted the lock for this file of this run
/// ([`super::authority::unlock`], their gesture alone).
#[must_use]
pub fn unlocked(run_id: &str, path: &Path) -> bool {
    super::authority::unlocked(run_id, path)
}

/// How long a card's offer to unlock its file stands.
pub const OFFER_LIFE: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// What a card offers the person: to lift the lock of one file for one
/// run. The ticket is the app's; the offer is bound to the run, the session
/// that asked, the call that raised it and the file the card shows.
#[derive(Clone, Debug)]
pub struct Offer {
    pub run_id: String,
    pub session_id: String,
    pub call_id: String,
    /// The run's folder, canonical.
    pub root: PathBuf,
    /// The file, as the kernel reaches it.
    pub file: PathBuf,
    /// The file as the card shows it (relative to the folder).
    pub shown: String,
    issued: std::time::Instant,
}

static OFFERS: LazyLock<Mutex<HashMap<String, Offer>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// A card offers to lift the lock of `file` for this run: its ticket.
#[must_use]
pub fn offer_unlock(
    run_id: &str,
    session_id: &str,
    call_id: &str,
    root: &Path,
    file: &Path,
    shown: &str,
) -> String {
    let ticket = uuid::Uuid::new_v4().simple().to_string();
    let mut offers = locked(&OFFERS);
    offers.retain(|_, offer| offer.issued.elapsed() < OFFER_LIFE);
    if offers.len() > 256 {
        offers.clear();
    }
    offers.insert(
        ticket.clone(),
        Offer {
            run_id: run_id.to_string(),
            session_id: session_id.to_string(),
            call_id: call_id.to_string(),
            root: root.to_path_buf(),
            file: file.to_path_buf(),
            shown: shown.to_string(),
            issued: std::time::Instant::now(),
        },
    );
    ticket
}

/// The offer behind a ticket, if what the card showed is what it binds:
/// the ticket is used by this attempt whatever it finds (a wrong one never
/// gets a second try). Refused when it expired, was used, belongs to
/// another session or another run, or names another file than the one the
/// card showed, compared as written and as the kernel reaches it now.
pub fn redeem(
    ticket: &str,
    session_id: &str,
    shown: &str,
    run_of_session: Option<&str>,
) -> Result<Offer, &'static str> {
    let offer = locked(&OFFERS)
        .remove(ticket)
        .ok_or("no such offer, or used")?;
    if offer.issued.elapsed() >= OFFER_LIFE {
        return Err("the offer expired");
    }
    if offer.session_id != session_id || run_of_session != Some(offer.run_id.as_str()) {
        return Err("the offer is another session's or another run's");
    }
    if offer.shown != shown || resolved(shown, &offer.root) != offer.file {
        return Err("the offer names another file");
    }
    if !is_locked_path(&offer.file, &offer.root) {
        return Err("the file is not a locked check");
    }
    Ok(offer)
}

/// The floor sent this edit to the person: the app writes it if the
/// runtime runs it (that is, once the person approved it).
pub fn expect_serve(run_id: &str, call_id: &str, session: &str, args_sha256: &str) {
    let mut serves = locked(&SERVES);
    if serves.len() > 256 {
        serves.clear();
    }
    serves.insert(
        (run_id.to_string(), call_id.to_string()),
        (session.to_string(), args_sha256.to_string()),
    );
}

/// The plugin's `full_digest`: SHA-256 of the arguments as canonical JSON
/// (sorted keys, no spaces, UTF-8 as is).
#[must_use]
pub fn args_digest(args: &serde_json::Value) -> String {
    use sha2::Digest as _;
    fn sorted(value: &serde_json::Value) -> serde_json::Value {
        match value {
            serde_json::Value::Object(map) => {
                let ordered: std::collections::BTreeMap<String, serde_json::Value> = map
                    .iter()
                    .map(|(key, inner)| (key.clone(), sorted(inner)))
                    .collect();
                serde_json::Value::Object(ordered.into_iter().collect())
            }
            serde_json::Value::Array(items) => {
                serde_json::Value::Array(items.iter().map(sorted).collect())
            }
            other => other.clone(),
        }
    }
    let text = serde_json::to_string(&sorted(args)).unwrap_or_default();
    sha2::Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// What an approved edit asks the app to write.
#[derive(Debug, serde::Deserialize)]
pub struct ServeWrite {
    pub session_id: String,
    pub tool_call_id: String,
    pub tool_name: String,
    pub args: serde_json::Value,
    pub args_sha256: String,
}

/// Writes an approved edit of a locked file, outside the jail, through the
/// confined writer of `root`: the expectation the floor recorded for this
/// call (its session and the hash of its arguments) used once, a `write_file`
/// or a `patch` that replaces text, nothing else.
pub fn serve_write(run_id: &str, root: &Path, asked: &ServeWrite) -> Result<String, String> {
    let canonical = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let root = canonical.as_path();
    let expected = locked(&SERVES).remove(&(run_id.to_string(), asked.tool_call_id.clone()));
    // The arguments written are the ones the person was asked about: their
    // hash, computed here, is the one the question carried.
    let digest = args_digest(&asked.args);
    match expected {
        Some((session, hash))
            if session == asked.session_id && hash == digest && hash == asked.args_sha256 => {}
        _ => return Err("no approved edit of this file waits".into()),
    }
    let raw = asked
        .args
        .get("path")
        .and_then(serde_json::Value::as_str)
        .ok_or("no path")?;
    let absolute = resolved(raw, root);
    if !is_locked_path(&absolute, root) {
        return Err("only a locked check is written for you".into());
    }
    let relative = absolute
        .strip_prefix(root)
        .map_err(|_| "the file is not in the project")?
        .to_string_lossy()
        .into_owned();
    let folder = crate::code::confined::Root::open(root).map_err(|error| error.to_string())?;
    let bytes = match asked.tool_name.as_str() {
        "write_file" => asked
            .args
            .get("content")
            .and_then(serde_json::Value::as_str)
            .ok_or("no content")?
            .as_bytes()
            .to_vec(),
        "patch"
            if asked
                .args
                .get("patch")
                .is_none_or(serde_json::Value::is_null) =>
        {
            let old = asked
                .args
                .get("old_string")
                .and_then(serde_json::Value::as_str)
                .ok_or("no old text")?;
            let new = asked
                .args
                .get("new_string")
                .and_then(serde_json::Value::as_str)
                .ok_or("no new text")?;
            let all = asked
                .args
                .get("replace_all")
                .and_then(serde_json::Value::as_bool)
                == Some(true);
            let current = folder
                .read(&relative, 16 * 1024 * 1024)
                .ok_or("the file cannot be read")?;
            let current = String::from_utf8(current).map_err(|_| "the file is not text")?;
            let count = current.matches(old).count();
            if count == 0 || (count > 1 && !all) {
                return Err("the text to replace is not found exactly once".into());
            }
            if all {
                current.replace(old, new).into_bytes()
            } else {
                current.replacen(old, new, 1).into_bytes()
            }
        }
        _ => {
            return Err("only write_file and a patch that replaces text are written for you".into())
        }
    };
    // The net's one exemption: this file, for the step of this call, once.
    super::net::served(run_id, &relative);
    folder
        .write_file(&relative, &bytes, crate::code::confined::Mode::Keep)
        .map_err(|error| error.to_string())?;
    Ok(relative)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_digest_is_the_plugins() {
        // python3 -c 'import json,hashlib;print(hashlib.sha256(json.dumps({"path":"tests/t.py","content":"é\n"},sort_keys=True,ensure_ascii=False,separators=(",",":")).encode()).hexdigest())'
        let args = serde_json::json!({"path": "tests/t.py", "content": "é\n"});
        assert_eq!(
            args_digest(&args),
            "c1636fa7749e6e3a8a80bbeff9e03a53cf6facfc1bdc90fc7d10356fbd311770"
        );
    }

    #[test]
    fn the_patterns_lock_the_checks_and_nothing_else() {
        let root = Path::new("/p");
        for path in [
            "/p/tests/test_x.py",
            "/p/Tests/x.py",
            "/p/src/test/a.rs",
            "/p/a/__tests__/b.js",
            "/p/test_x.py",
            "/p/src/x_test.go",
            "/p/web/app.test.ts",
            "/p/web/APP.SPEC.TSX",
            "/p/conftest.py",
            "/p/pytest.ini",
            "/p/.github/workflows/ci.yml",
            "/p/.GitHub/Workflows/ci.yml",
            "/p/.husky/pre-commit",
            "/p/jest.config.js",
            "/p/tsconfig.json",
            "/p/tsconfig.build.json",
            "/p/scripts/test.sh",
            "/p/.pre-commit-config.yaml",
            "/p/tests",
        ] {
            assert!(is_locked_path(Path::new(path), root), "{path}");
        }
        for path in [
            "/p/src/lib.rs",
            "/p/README.md",
            "/p/src/testing.rs",
            "/p/docs/spec.md",
            "/q/tests/x.py",
            "/p/package.json",
        ] {
            assert!(!is_locked_path(Path::new(path), root), "{path}");
        }
    }
}
