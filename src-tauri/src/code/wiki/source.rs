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
//!    ("marked": the defaults', the person's, and a trusted project's), as
//!    a run computes them (`rules::effective::secret_marks`, fourth pass,
//!    M5): a file marked as a secret is one the wiki leaves alone, even
//!    where the person lets the agent read it for a model in a TEE. When
//!    those marks cannot be told (a rules file that cannot be read), the
//!    wiki reads nothing (B11).
//!
//! A file with more than one name never enters (fourth pass, B12, B13,
//! B15, B16): the number of its names is asked of the descriptor the wiki
//! reads it through (`fstat`; on Windows `GetFileInformationByHandle`,
//! fifth pass, B20), before and after reading, and a file of more than one
//! is left out unread and counted, whatever it is another name of. The rule needs no walk of the folder's secrets, so no walk can
//! get round it. A link is never followed (lot C3.5's rule).
//!
//! What remains is text the wiki can read: a closed list of extensions and
//! names, under a size bound, lockfiles and minified bundles aside.

use std::io::Read as _;
use std::path::{Path, PathBuf};

use super::super::rules::effective::{self, Scope};
use super::super::rules::secret_names;
use super::super::structure::walk::{self, Deadline, Folder};
use crate::domain::types::AppError;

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
    /// The project's rules fell since the person trusted it (fifth pass,
    /// B19): said by the status, a reading and an answer.
    pub project_rules_lapsed: bool,
}

impl Marks {
    /// The marks a run of `scope` reads in the folder at `root`
    /// (`rules::effective::secret_marks`): refused, with the file and the
    /// line when it is known, when they cannot be told.
    pub fn effective(scope: &Scope, root: &Path) -> Result<Self, AppError> {
        effective::secret_marks(scope, root)
            .map(|marks| Self {
                patterns: marks.patterns,
                project_rules_lapsed: marks.project_rules_lapsed,
            })
            .map_err(|refused| super::no_rules(refused.as_ref()))
    }

    #[must_use]
    pub fn from_patterns(patterns: impl IntoIterator<Item = String>) -> Self {
        Self {
            patterns: patterns.into_iter().collect(),
            project_rules_lapsed: false,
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

/// The files of the folder the wiki takes (at most [`MAX_FILES`]), whether
/// the list was cut, and how many the walk found (sixth pass, M9: past
/// [`MAX_FILES`], a reading and a question are refused before anything
/// is paid, the count said).
#[must_use]
pub fn list(folder: &Folder, marks: &Marks, deadline: Deadline) -> (Vec<PathBuf>, bool, usize) {
    let (mut files, mut truncated) = folder.every_file(deadline, &mut |relative| {
        readable_name(relative) && !excluded(relative, marks)
    });
    let found = files.len();
    if files.len() > MAX_FILES {
        files.truncate(MAX_FILES);
        truncated = true;
    }
    (files, truncated, found)
}

/// What reading one file of the folder gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Taken {
    /// Its text.
    Text(String),
    /// A file of more than one name, left out unread.
    SeveralNames,
    /// Left out for its bytes (sixth pass, B25): larger than
    /// [`MAX_FILE_BYTES`], not UTF-8, or holding a NUL. Said, with its name.
    NotText,
    /// Missing (gone since it was listed, or a link), or excluded.
    Skipped,
}

/// Whether the open `file` has more than one name, asked of its descriptor
/// (`fstat`: no name raced).
#[cfg(unix)]
pub fn several_names(file: &std::fs::File) -> std::io::Result<bool> {
    use std::os::unix::fs::MetadataExt as _;
    Ok(file.metadata()?.nlink() > 1)
}

/// Whether the open `file` has more than one name, asked of its handle
/// (`GetFileInformationByHandle`, `nNumberOfLinks`, fifth pass, B20): the
/// same rule as unix's.
#[cfg(windows)]
pub fn several_names(file: &std::fs::File) -> std::io::Result<bool> {
    use std::os::windows::io::AsRawHandle as _;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is the open file's, alive for the whole call, and
    // `info` is a structure of the size the call writes.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &raw mut info) }
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    Ok(info.nNumberOfLinks > 1)
}

/// Elsewhere the number of a file's names cannot be asked: none is read
/// (fail closed).
#[cfg(not(any(unix, windows)))]
pub fn several_names(_: &std::fs::File) -> std::io::Result<bool> {
    Ok(true)
}

/// What a test runs at a point of [`taken`]: given the file's relative path.
#[cfg(test)]
pub type Hook = Option<Box<dyn FnMut(&Path)>>;

#[cfg(test)]
thread_local! {
    /// Called on this test thread once a file is open and before anything
    /// of it is asked: a test makes another name of it there.
    pub static AFTER_OPEN: std::cell::RefCell<Hook> = std::cell::RefCell::new(None);
    /// Called on this test thread between the two questions of its names:
    /// after the first said one name, before the file is read (fifth pass,
    /// B22). A name made there only the second question sees.
    pub static BETWEEN_FSTATS: std::cell::RefCell<Hook> = std::cell::RefCell::new(None);
}

#[cfg(test)]
fn run_hook(hook: &'static std::thread::LocalKey<std::cell::RefCell<Hook>>, relative: &Path) {
    hook.with(|hook| {
        if let Some(hook) = hook.borrow_mut().as_mut() {
            hook(relative);
        }
    });
}

fn read_failed(error: impl std::fmt::Display) -> AppError {
    AppError::new("code_wiki_read", error.to_string())
}

/// A file's text, through the folder's descriptors, the file judged as it
/// is open (no name raced): see [`taken`].
pub fn read(folder: &Folder, relative: &Path, marks: &Marks) -> Result<Taken, AppError> {
    if excluded(relative, marks) {
        return Ok(Taken::Skipped);
    }
    let Some(file) = folder.root().file(&Folder::name(relative)) else {
        return Ok(Taken::Skipped);
    };
    taken(&file, relative)
}

/// What the open `file` (at `relative`) gives: its number of names asked of
/// its descriptor before it is read, a file of more than one left out
/// unread; asked again after, what was read dropped when a name was made
/// meanwhile.
pub fn taken(file: &std::fs::File, relative: &Path) -> Result<Taken, AppError> {
    #[cfg(test)]
    run_hook(&AFTER_OPEN, relative);
    let _ = relative;
    if several_names(file).map_err(read_failed)? {
        return Ok(Taken::SeveralNames);
    }
    let meta = file.metadata().map_err(read_failed)?;
    if meta.len() > MAX_FILE_BYTES as u64 {
        return Ok(Taken::NotText);
    }
    #[cfg(test)]
    run_hook(&BETWEEN_FSTATS, relative);
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(read_failed)?;
    // A name made while it was read: what was read is dropped.
    if several_names(file).map_err(read_failed)? {
        return Ok(Taken::SeveralNames);
    }
    Ok(String::from_utf8(bytes)
        .ok()
        .filter(|text| text.len() <= MAX_FILE_BYTES && !text.contains('\0'))
        .map_or(Taken::NotText, Taken::Text))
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
