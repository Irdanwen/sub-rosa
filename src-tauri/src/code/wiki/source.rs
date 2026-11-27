//! What of a working folder the wiki may read, and what it never may
//! (lot C8.3, ADR-0144).
//!
//! The files come through the structural tools' walk (`structure::walk`):
//! descriptors only, never a link, never `.git`, `.gitignore` honoured.
//! Then three nets, any one of which keeps a file out of the wiki, its
//! index and every call to a model:
//!
//! 1. the broad list the council and the review keep out
//!    (`path_confinement::is_sensitive_path`, already in the walk);
//! 2. the agent's precise list of secret files (lot C3.5,
//!    `rules::secret_names::is_secret_path`): `.env`, `.env.local`, keys,
//!    credentials, `.npmrc`, `*.tfvars`...;
//! 3. every path a rule naming `secret_file` matches, whatever its action
//!    ("marked": the person's or the defaults', and a trusted project's):
//!    a file marked as a secret is one the wiki leaves alone, even where
//!    the person lets the agent read it for a model in a TEE.
//!
//! A secret is known by what it is, not only by its name (second pass,
//! M2): a file with more than one name is kept out when it is another name
//! of a secret, by lot C3.5's own rule (`secret_index::secret_named_by`:
//! a secret of the folder, a file of the home's credential folders), or of
//! a file the nets above keep out, found by a walk of its own that skips
//! nothing (no ignore file, no depth cut); and when that cannot be told
//! (that walk or the folder's index of secrets unfinished). A link is
//! never followed. The marks are asked of the process that carries the wiki
//! ([`Person`]): the wiki knows no rules file of its own (M1).
//!
//! What remains is text the wiki can read: a closed list of extensions and
//! names, under a size bound, lockfiles and minified bundles aside.

use std::collections::HashSet;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use super::super::rules::{secret_index, secret_names, RuleSet};
use super::super::structure::walk::{self, Deadline, Folder};
use crate::domain::types::AppError;

/// Whom the wiki reads a folder for, as the process that carries it knows
/// them: the file of their rules this process's rules read, and their
/// home.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Person {
    pub rules: Option<PathBuf>,
    pub home: Option<PathBuf>,
}

impl Person {
    /// This process's: `rules::person_path()`, the file its runtime's
    /// rules read (the app's data folder for the app, `code-cli/` for the
    /// code CLI), and the home every rule decision reads.
    #[must_use]
    pub fn of_process() -> Self {
        Self {
            rules: crate::code::rules::person_path(),
            home: crate::code::rules::home_dir(),
        }
    }
}

/// Largest file the wiki reads: past this it is data, not something read.
pub const MAX_FILE_BYTES: usize = 192 * 1024;
/// Most files of one folder the wiki takes.
pub const MAX_FILES: usize = 4_000;

/// Extensions of text a person writes in a repository.
const EXTENSIONS: &[&str] = &[
    "rs", "py", "pyi", "go", "ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs", "java", "kt",
    "kts", "scala", "rb", "php", "c", "h", "cc", "cpp", "hpp", "cs", "swift", "m", "mm", "lua",
    "sh", "bash", "zsh", "fish", "ps1", "sql", "md", "markdown", "rst", "txt", "adoc", "toml",
    "yaml", "yml", "json", "ini", "cfg", "html", "htm", "css", "scss", "vue", "svelte", "proto",
    "graphql", "tf", "nix", "ex", "exs", "erl", "hs", "ml", "dart", "zig", "r", "jl",
];

/// Whole names of text files without a telling extension.
const NAMES: &[&str] = &[
    "makefile",
    "dockerfile",
    "justfile",
    "gemfile",
    "rakefile",
    "procfile",
    "license",
    "readme",
    "changelog",
    "contributing",
    "go.mod",
];

/// Generated files: read by no one, written by a tool.
const GENERATED: &[&str] = &[
    "package-lock.json",
    "pnpm-lock.yaml",
    "yarn.lock",
    "cargo.lock",
    "poetry.lock",
    "uv.lock",
    "pipfile.lock",
    "composer.lock",
    "gemfile.lock",
    "go.sum",
    "bun.lockb",
];

/// The paths a rule naming `secret_file` marks: the defaults', the
/// person's file, and the project's once trusted.
#[derive(Clone, Debug, Default)]
pub struct Marks {
    patterns: Vec<String>,
}

impl Marks {
    /// The marks the rules of `person` (the person's rules file) and of the
    /// project at `root` carry.
    #[must_use]
    pub fn read(person: Option<&Path>, root: &Path) -> Self {
        let set = RuleSet::assemble(person, Some(root));
        Self::from_patterns(
            set.rules
                .iter()
                .filter(|rule| rule.tool == super::super::rules::secrets::TOOL)
                .map(|rule| rule.pattern.clone()),
        )
    }

    #[must_use]
    pub fn from_patterns(patterns: impl IntoIterator<Item = String>) -> Self {
        Self {
            patterns: patterns.into_iter().collect(),
        }
    }

    /// Whether a rule marks `relative` (as the rules name a project's file:
    /// relative to it; its name alone too, for a pattern such as `*.pem`).
    #[must_use]
    pub fn marks(&self, relative: &str) -> bool {
        let name = relative.rsplit('/').next().unwrap_or(relative);
        self.patterns.iter().any(|pattern| {
            super::super::rules::glob::matches(pattern, relative)
                || super::super::rules::glob::matches(pattern, name)
        })
    }
}

/// Whether `relative` must stay out of the wiki, its index and every call
/// to a model: any of the three nets of this module's comment.
#[must_use]
pub fn excluded(relative: &Path, marks: &Marks) -> bool {
    !walk::allowed(relative)
        || secret_names::is_secret_path(relative)
        || marks.marks(&name_of(relative))
}

/// `a/b/c`, whatever the platform.
#[must_use]
pub fn name_of(relative: &Path) -> String {
    relative
        .components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// Whether a file is text the wiki reads, by its name.
#[must_use]
pub fn readable_name(relative: &Path) -> bool {
    let Some(name) = relative
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
    else {
        return false;
    };
    if GENERATED.contains(&name.as_str()) || name.contains(".min.") {
        return false;
    }
    if NAMES.contains(&name.as_str())
        || NAMES.iter().any(|known| {
            name.strip_prefix(known)
                .is_some_and(|rest| rest.starts_with('.'))
        })
    {
        return true;
    }
    name.rsplit_once('.')
        .is_some_and(|(_, extension)| EXTENSIONS.contains(&extension))
}

/// How long the walk of a folder's sensitive files may take, and how many
/// entries it may meet: past either, it did not see everything.
const SENSITIVE_WALK_BUDGET: std::time::Duration = std::time::Duration::from_secs(10);
const SENSITIVE_WALK_ENTRIES: usize = 200_000;

#[cfg(test)]
thread_local! {
    /// A smaller entry bound for this test thread's walks.
    pub static TEST_SENSITIVE_ENTRIES: std::cell::Cell<Option<usize>> =
        const { std::cell::Cell::new(None) };
}

/// The identities of the folder's sensitive files of more than one name (a
/// mark, C3.5's names, the council's list), found by a walk of its own that
/// skips nothing: no ignore file, no depth cut, `.git` included, links never
/// followed. `false` with them when it did not see everything (cut by its
/// bounds, a folder or an entry it could not read).
fn sensitive_ids(root: &Path, marks: &Marks) -> (HashSet<(u64, u64)>, bool) {
    #[cfg(test)]
    let limit = TEST_SENSITIVE_ENTRIES
        .with(std::cell::Cell::get)
        .unwrap_or(SENSITIVE_WALK_ENTRIES);
    #[cfg(not(test))]
    let limit = SENSITIVE_WALK_ENTRIES;
    let started = std::time::Instant::now();
    let mut ids = HashSet::new();
    let mut met = 0usize;
    let mut stack = vec![PathBuf::new()];
    while let Some(relative) = stack.pop() {
        let Ok(listing) = std::fs::read_dir(root.join(&relative)) else {
            return (ids, false);
        };
        for entry in listing {
            met += 1;
            if met > limit || started.elapsed() > SENSITIVE_WALK_BUDGET {
                return (ids, false);
            }
            let Ok(entry) = entry else {
                return (ids, false);
            };
            let Ok(kind) = entry.file_type() else {
                return (ids, false);
            };
            let child = relative.join(entry.file_name());
            if kind.is_dir() {
                stack.push(child);
                continue;
            }
            // A link is never followed; what it names is judged by its own
            // name where it is.
            if !kind.is_file() || !excluded(&child, marks) {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                return (ids, false);
            };
            if let Some(id) = secret_index::shared_id_of(&meta) {
                ids.insert(id);
            }
        }
    }
    (ids, true)
}

/// The other names of a folder's secrets, judged when a file with more
/// than one name is met (a folder without one pays nothing).
pub struct OtherNames {
    root: PathBuf,
    home: Option<PathBuf>,
    marks: Marks,
    index: OnceLock<Arc<secret_index::Index>>,
    sensitive: OnceLock<(HashSet<(u64, u64)>, bool)>,
}

impl OtherNames {
    #[must_use]
    pub fn new(root: &Path, home: Option<&Path>, marks: &Marks) -> Self {
        Self {
            root: root.to_path_buf(),
            home: home.map(Path::to_path_buf),
            marks: marks.clone(),
            index: OnceLock::new(),
            sensitive: OnceLock::new(),
        }
    }

    /// Whether the open file `meta` describes is another name of a secret,
    /// or may be one: never read when it is. Fail closed: what cannot be
    /// told (a walk that did not see everything, no home) is one.
    #[must_use]
    pub fn is_another_name(&self, meta: &std::fs::Metadata) -> bool {
        let Some(id) = secret_index::shared_id_of(meta) else {
            return false;
        };
        let Some(home) = &self.home else {
            // The home's credential folders cannot be looked at: not known.
            return true;
        };
        let (ids, complete) = self
            .sensitive
            .get_or_init(|| sensitive_ids(&self.root, &self.marks));
        if !*complete || ids.contains(&id) {
            return true;
        }
        let index = self
            .index
            .get_or_init(|| secret_index::for_root(&self.root));
        !index.complete || secret_index::secret_named_by(id, Some(index), home).is_some()
    }
}

/// The files of the folder the wiki takes, and whether the list was cut.
#[must_use]
pub fn list(folder: &Folder, marks: &Marks, deadline: Deadline) -> (Vec<PathBuf>, bool) {
    let (mut files, mut truncated) = folder.every_file(deadline, &mut |relative| {
        readable_name(relative) && !excluded(relative, marks)
    });
    if files.len() > MAX_FILES {
        files.truncate(MAX_FILES);
        truncated = true;
    }
    (files, truncated)
}

/// A file's text, through the folder's descriptors, the file judged as it
/// is open (no name raced): `None` for one that is missing, too large, not
/// UTF-8, excluded, or another name of a secret.
pub fn read(
    folder: &Folder,
    relative: &Path,
    marks: &Marks,
    names: &OtherNames,
) -> Result<Option<String>, AppError> {
    if excluded(relative, marks) {
        return Ok(None);
    }
    let Some(file) = folder.root().file(&Folder::name(relative)) else {
        return Ok(None);
    };
    let meta = file
        .metadata()
        .map_err(|error| AppError::new("code_wiki_read", error.to_string()))?;
    if names.is_another_name(&meta) || meta.len() > MAX_FILE_BYTES as u64 {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| AppError::new("code_wiki_read", error.to_string()))?;
    Ok(String::from_utf8(bytes)
        .ok()
        .filter(|text| text.len() <= MAX_FILE_BYTES && !text.contains('\0')))
}

/// SHA-256 of `bytes`, hex.
#[must_use]
pub fn hash(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The hash a citation keeps of a line: its text, trimmed.
#[must_use]
pub fn line_hash(line: &str) -> String {
    hash(line.trim().as_bytes())
}
