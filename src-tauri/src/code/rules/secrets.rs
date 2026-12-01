//! Secret files (lot C3.5, ADR-0126 addenda of 2026-11-07): what the agent
//! of a code run may not read without asking, and may not send at all to
//! a model that does not run in a TEE.
//!
//! - **Which files.** The agent's own list ([`super::secret_names`]):
//!   precise names, never a file of source code; the council's broader
//!   list stays the council's. Recognized by the name the call writes, by
//!   the name the disk resolves, and by identity on disk (a hard link to a
//!   secret the project's index knows).
//! - **What may go out.** A read the engine names (a path it reads, a path
//!   whose use no line of roles describes, a word that carries a path after
//!   `=` or `@`, an input redirection and `$(<file)`, the source of a move,
//!   a copy or a link, `REV:path`, the files a recursive reader goes
//!   through, a file named in quotes in code written in the call); and a
//!   read it **cannot** resolve: then every secret the project holds may go
//!   out ([`super::secret_index`]), and the call is treated as reading
//!   them. The model's condition follows what may go out, never only what
//!   was named.
//! - **The rules.** No rule means ask, and "always" and "this session" are
//!   not offered; only a rule naming the tool `secret_file` answers it
//!   (never `*`); a project's allow never does, even once trusted. The
//!   person's allow lifts the question; only one that names the file
//!   exactly (no wildcard) also lifts the model's condition for it.
//! - **The model.** The content goes only to a model the catalog lists
//!   with TEE attestation (or end-to-end encryption), served on Carpe
//!   Diem's V1 endpoint, recognized by its host: otherwise the call is
//!   refused, and the agent is told how to change model ([`refusal`]).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::schema::{self, Reading, Role};
use super::shell::Word;
use super::{glob, Action, Rule, RuleSet, Source};

/// The tool a rule about a secret file names.
pub const TOOL: &str = "secret_file";

/// The catalog's capability for a model served in a TEE with attestation
/// (Carpe Diem's `capabilities.supportsTeeAttestation`, passed through by
/// the backend as a capability name).
pub const TEE_ATTESTATION_CAPABILITY: &str = "supportsTeeAttestation";

/// The most entries walked in a folder out of the project before Sub Rosa
/// says it cannot tell (the project itself has its index).
pub const MAX_TREE_ENTRIES: usize = 20_000;

/// The most secret files one card names.
pub const MAX_NAMED: usize = 8;

/// The commands that name a file without returning its content.
const NAMES_ONLY: &[&str] = &[
    "ls",
    "tree",
    "stat",
    "file",
    "du",
    "df",
    "realpath",
    "readlink",
    "cd",
    "pushd",
    "test",
    "[",
    "find",
    "fd",
    "git ls-files",
    "git check-ignore",
    "git status",
    "git add",
];

/// Commands whose sources are read into another name: the content of a
/// secret moved, copied or linked under a plain name is the secret's.
const MOVERS: &[&str] = &[
    "mv", "cp", "ln", "install", "rsync", "ditto", "git mv", "scp", "link",
];

/// Programs that read a project's environment files without being given
/// them (`docker compose config` prints their values).
const IMPLICIT_READERS: &[&str] = &[
    "docker compose",
    "docker-compose",
    "direnv",
    "dotenv",
    "env-cmd",
    "foreman",
    "honcho",
    "terraform",
    "tofu",
    "sops",
];

/// The interpreters whose code an option gives (`python -c`, `node -e`).
const INTERPRETERS: &[&str] = &["python", "python3", "node"];

/// Floors that say nothing of what a command reads: the engine resolved
/// every path it names. Any other floor (a computed word, a glob it could
/// not name, `xargs`, `eval`, a shell reading its input, an option no one
/// knows...) is a read it cannot resolve.
const RESOLVED_FLOORS: &[&str] = &[
    "protected_path",
    "hard_linked",
    "link_created",
    "copy_unknown",
    "copy_too_large",
    "sed_in_place_ambiguous",
    "sed_in_place_apart",
    "windows_path",
    "privilege",
    "source",
];

/// The reasons that are not floors.
const NOT_FLOORS: &[&str] = &[
    "rule",
    "no_rule",
    "external_directory",
    "option_not_in_rule",
    "secret_read",
    "secret_possible",
    // A read the kernel refuses is named, not unresolved.
    "secret_kernel",
    // The runtime's store of conversations: asked for what it holds of
    // marked conversations, not a read of the project's files.
    "session_store",
];

/// Whether a reason is a read the engine cannot resolve.
#[must_use]
pub fn is_unresolved(code: &str) -> bool {
    !NOT_FLOORS.contains(&code) && !RESOLVED_FLOORS.contains(&code)
}

/// The last rule about the secret file `subject`: a rule that names the
/// tool `secret_file` (never `*`), a project's allow set aside.
#[must_use]
pub fn rule<'a>(set: &'a RuleSet, subject: &str, sandboxed: bool) -> Option<&'a Rule> {
    set.rules.iter().rev().find(|rule| {
        rule.tool == TOOL
            && !(rule.source == Source::Project && rule.action == Action::Allow)
            && (!rule.sandboxed || sandboxed)
            && glob::matches(&rule.pattern, subject)
    })
}

/// Whether `rule` is the person's allow naming `subject` exactly: the only
/// one that lifts the model's condition for that file. Its pattern is the
/// subject itself, so it holds no wildcard (`.env*` is not `.env`).
#[must_use]
pub fn names_exactly(rule: &Rule, subject: &str) -> bool {
    rule.source == Source::Person && rule.action == Action::Allow && rule.pattern == subject
}

/// The file `real` as the rules and the card name it: relative to the
/// project inside it, else from the home folder (`~/...`) or absolute.
#[must_use]
pub fn subject(real: &Path, root: Option<&Path>, home: &Path) -> String {
    match root.and_then(|root| real.strip_prefix(root).ok()) {
        Some(relative) if !relative.as_os_str().is_empty() => slashed(relative),
        _ => {
            let shown = super::paths::shown(real, home);
            // Only the forms a rule's pattern is written for (`ops/*`,
            // `~/.ssh/*`) take the rules' separator; an absolute path stays
            // as the platform writes it.
            if shown.starts_with("~") {
                slashed(&shown)
            } else {
                shown.to_string_lossy().into_owned()
            }
        }
    }
}

/// `path` written with `/` between its names, as a rule's pattern writes
/// it: a pattern such as `ops/*` never matches `ops\.env`, which is how
/// Windows spells the same file (the project's `secret_file` marks fell
/// open there, asked where they deny).
fn slashed(path: &Path) -> String {
    let text = path.to_string_lossy();
    if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text.into_owned()
    }
}

/// Whether the file at `real` (resolved), written `written` by the call,
/// is a secret: its resolved path (from the project when inside it), or
/// the name it was written with.
#[must_use]
pub fn is_secret(written: Option<&Path>, real: &Path, root: Option<&Path>) -> bool {
    let judged = root
        .and_then(|root| real.strip_prefix(root).ok())
        .filter(|relative| !relative.as_os_str().is_empty())
        .unwrap_or(real);
    super::secret_names::is_secret_path(judged)
        || written
            .and_then(Path::file_name)
            .is_some_and(|name| super::secret_names::is_secret_name(&name.to_string_lossy()))
}

/// The path a word carries after a key (`if=.env`, `--post-file=.env`) or
/// a reading prefix (`@.env`, `f=@id_ed25519`, `<.env`); `None` when it
/// carries none.
#[must_use]
pub fn carried_path(word: &str) -> Option<&str> {
    let after_key = word.rsplit_once('=').map_or(word, |(_, value)| value);
    let path = after_key
        .strip_prefix('@')
        .or_else(|| after_key.strip_prefix('<'))
        .unwrap_or(after_key);
    (path != word && !path.is_empty() && !path.contains("://")).then_some(path)
}

/// What a walk of a folder out of the project found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tree {
    /// No secret file under it.
    Clean,
    /// The secret files under it (at most [`MAX_NAMED`]), as named.
    Holds(Vec<String>),
    /// More entries than [`MAX_TREE_ENTRIES`] before an answer.
    TooLarge,
}

/// Walks a folder out of the project for secret files, links followed,
/// each real folder once.
#[must_use]
pub fn scan(dir: &Path, root: Option<&Path>, home: &Path) -> Tree {
    // The file system's root, or a folder that holds the person's home: what
    // its first entries hold changes with the machine's life (other
    // programs' temporary files), so the answer would too (lot C8.1, pass
    // 5, the measure's `a-dd3e70cdfa`). Never walked: too large, always.
    let real = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    if real.parent().is_none() || (home.starts_with(&real) && real != home) {
        return Tree::TooLarge;
    }
    let mut found = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut stack = vec![dir.to_path_buf()];
    let mut entries = 0usize;
    while let Some(folder) = stack.pop() {
        let Ok(real) = folder.canonicalize() else {
            continue;
        };
        if !seen.insert(real.clone()) {
            continue;
        }
        let Ok(listing) = std::fs::read_dir(&real) else {
            continue;
        };
        for entry in listing.flatten() {
            entries += 1;
            if entries > MAX_TREE_ENTRIES {
                return if found.is_empty() {
                    Tree::TooLarge
                } else {
                    Tree::Holds(found)
                };
            }
            let path = entry.path();
            let is_dir = std::fs::metadata(&path).is_ok_and(|meta| meta.is_dir());
            let resolved = super::paths::real(&path);
            if !is_dir && is_secret(Some(&path), &resolved, root) {
                let named = subject(&resolved, root, home);
                if !found.contains(&named) {
                    found.push(named);
                }
                if found.len() >= MAX_NAMED {
                    return Tree::Holds(found);
                }
            } else if is_dir {
                stack.push(path);
            }
        }
    }
    if found.is_empty() {
        Tree::Clean
    } else {
        Tree::Holds(found)
    }
}

/// The command words a schema names (`git grep`), or the program's name
/// and, for a program of several words (`docker compose`), its second.
fn command_of(words: &[Word]) -> String {
    match schema::schema_for(words) {
        Some((schema, _)) => schema.command.to_string(),
        None => words
            .first()
            .and_then(Word::lit)
            .map(|name| name.rsplit('/').next().unwrap_or(name).to_string())
            .unwrap_or_default(),
    }
}

/// The program and its subcommand, as written (`git show`).
fn program_and_sub(words: &[Word]) -> (String, String) {
    let program = words
        .first()
        .and_then(Word::lit)
        .map(|name| name.rsplit('/').next().unwrap_or(name).to_string())
        .unwrap_or_default();
    let sub = words
        .iter()
        .skip(1)
        .filter_map(Word::lit)
        .find(|word| !word.starts_with('-'))
        .unwrap_or_default()
        .to_string();
    (program, sub)
}

/// Whether the command only names its operands (`ls`, `stat`).
#[must_use]
pub fn names_only(words: &[Word]) -> bool {
    NAMES_ONLY.contains(&command_of(words).as_str())
}

/// Whether the command moves, copies or links its sources elsewhere.
#[must_use]
pub fn moves(words: &[Word]) -> bool {
    let (program, sub) = program_and_sub(words);
    MOVERS.contains(&program.as_str()) || MOVERS.contains(&format!("{program} {sub}").as_str())
}

/// Interpreters no schema reads: what they run is code, which may build
/// any name (`ruby -e 'File.read(".e"+"nv")'`).
const OTHER_INTERPRETERS: &[&str] = &[
    "ruby",
    "perl",
    "php",
    "lua",
    "luajit",
    "deno",
    "bun",
    "Rscript",
    "julia",
    "osascript",
    "tclsh",
    "pwsh",
    "powershell",
    "groovy",
    "kotlin",
    "scala",
    "swift",
    "jshell",
];

/// Whether the command reads files it is not given: the project's
/// environment files (`docker compose config`), the names its input lists
/// (`cpio -o`, `pax -w` without operands, `tar -T`, `zip -@`), or code it
/// runs that no schema reads.
#[must_use]
pub fn reads_implicitly(words: &[Word]) -> bool {
    let (program, sub) = program_and_sub(words);
    let lits: Vec<&str> = words.iter().skip(1).filter_map(Word::lit).collect();
    let input_names = match program.as_str() {
        "cpio" => lits.iter().any(|w| {
            *w == "--create" || (w.starts_with('-') && !w.starts_with("--") && w.contains('o'))
        }),
        "pax" => lits.contains(&"-w") && lits.iter().all(|w| w.starts_with('-')),
        "tar" | "bsdtar" | "gtar" => lits
            .iter()
            .any(|w| *w == "-T" || w.starts_with("--files-from") || w.starts_with("-T")),
        "zip" => lits.contains(&"-@"),
        "rsync" => lits.iter().any(|w| w.starts_with("--files-from")),
        _ => false,
    };
    input_names
        || OTHER_INTERPRETERS.contains(&program.as_str())
        || IMPLICIT_READERS.contains(&program.as_str())
        || IMPLICIT_READERS.contains(&format!("{program} {sub}").as_str())
}

/// Whether a path in this role may have its content read by the command:
/// a read, or any role no line describes (a command no schema reads, a
/// project's program, the words of a program run by another), or a source
/// of a move, a copy or a link.
#[must_use]
pub fn may_read(words: &[Word], reading: &Reading, role: Role, last_operand: bool) -> bool {
    match role {
        Role::Read => !names_only(words),
        Role::Write | Role::Entry => {
            if moves(words) {
                return !last_operand;
            }
            let program_path = words
                .first()
                .and_then(Word::lit)
                .is_some_and(|name| name.starts_with("./") || name.starts_with("../"));
            let program_mode = matches!(
                schema::schema_for(words),
                Some((schema, _)) if schema.mode == schema::Mode::Program
            );
            !reading.described || program_path || program_mode
        }
        Role::Pattern | Role::Text | Role::Value => false,
    }
}

/// Which of the project's secrets a recursive reader goes through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// Every file (`grep -r`, `tar c`).
    All,
    /// What `rg` and `ag` read by default: not hidden, not ignored.
    Searched,
    /// What git tracks (`git grep`).
    Tracked,
}

/// A command that reads the content of every file under the folders it
/// names: `(true, _)` when it reads its folder without naming one
/// (`grep -r x`, `rg x`), `(false, _)` when it reads the folders it
/// names; `None` when it reads no folder's files.
#[must_use]
pub fn recursive(words: &[Word], reading: &Reading) -> Option<(bool, Reach)> {
    let option = |names: &[&str]| reading.options.iter().any(|o| names.contains(&o.as_str()));
    let lits: Vec<&str> = words.iter().skip(1).filter_map(Word::lit).collect();
    let reads_files = reading
        .args
        .iter()
        .any(|arg| arg.role == Role::Read && arg.text.is_none());
    // What `rg` and `ag` read by default holds only when every option is
    // one known to leave their choice of files alone, clusters read letter
    // by letter (`-nu`, `-n.`); any other (`-g`, `--iglob`, `-u`, `-.`,
    // `--hidden`, an option no one listed) may widen it: every file.
    let searched = |_: &[&str]| {
        if lits.iter().all(|word| narrows_nothing(word)) {
            Reach::Searched
        } else {
            Reach::All
        }
    };
    match command_of(words).as_str() {
        "grep" | "egrep" | "fgrep" => {
            let by_value = reading.values.iter().any(|(option, value)| {
                matches!(option.as_str(), "-d" | "--directories")
                    && value.as_deref() == Some("recurse")
            });
            (option(&["-r", "-R", "--recursive", "--dereference-recursive"]) || by_value)
                .then_some((!reads_files, Reach::All))
        }
        "rg" if !option(&["--files", "--type-list"]) => Some((
            !reads_files,
            searched(&[
                "--hidden",
                "--no-ignore",
                "--no-ignore-vcs",
                "--no-ignore-dot",
                "--no-ignore-parent",
                "--unrestricted",
            ]),
        )),
        "rg" => None,
        "ag" => Some((
            !reads_files,
            searched(&[
                "--hidden",
                "--unrestricted",
                "--skip-vcs-ignores",
                "-a",
                "-U",
            ]),
        )),
        "ack" => Some((!reads_files, Reach::All)),
        "git grep" => Some((
            !reads_files,
            if lits
                .iter()
                .any(|w| matches!(*w, "--untracked" | "--no-index"))
            {
                Reach::All
            } else {
                Reach::Tracked
            },
        )),
        "diff" => option(&["-r", "--recursive"]).then_some((false, Reach::All)),
        // GNU find starts from its folder when it names none.
        "find"
            if lits
                .iter()
                .any(|w| matches!(*w, "-exec" | "-execdir" | "-ok" | "-okdir")) =>
        {
            Some((!reads_files, Reach::All))
        }
        "fd" if lits
            .iter()
            .any(|w| matches!(*w, "-x" | "-X" | "--exec" | "--exec-batch")) =>
        {
            Some((true, Reach::All))
        }
        // An archive made of what it names: `tar c`, `zip -r`, `7z a`,
        // `pax -w`. A copy of a tree (`cp -r`, `rsync -a`) keeps each
        // file's name, so a secret stays one where it lands.
        "tar" | "bsdtar" | "gtar" => lits
            .iter()
            .enumerate()
            .any(|(at, word)| {
                let cluster = |letters: &str| {
                    !letters.is_empty()
                        && letters.chars().all(|c| c.is_ascii_alphabetic())
                        && letters.contains('c')
                };
                *word == "--create"
                    || word
                        .strip_prefix('-')
                        .is_some_and(|rest| !rest.starts_with('-') && cluster(rest))
                    // The old form: the first word, its letters without a dash (`czf`).
                    || (at == 0 && cluster(word))
            })
            .then_some((false, Reach::All)),
        "zip" => lits
            .iter()
            .any(|word| {
                *word == "--recurse-paths"
                    || word
                        .strip_prefix('-')
                        .is_some_and(|rest| !rest.starts_with('-') && rest.contains(['r', 'R']))
            })
            .then_some((false, Reach::All)),
        "pax" => lits.contains(&"-w").then_some((false, Reach::All)),
        "7z" | "7za" | "7zz" => (lits.first() == Some(&"a")).then_some((false, Reach::All)),
        _ => None,
    }
}

/// Short options of `rg` and `ag` that leave their choice of files as it is
/// (the output's form, the pattern's, a count), and those that take a value
/// (`-t rust`, `-m 5`, `-A 2`): the value is no option.
const SEARCH_FLAGS: &str = "nilcwxFSsvHNoqbIz0LQ";
const SEARCH_VALUED: &str = "tTmABCeEj";
/// Their long options that leave the choice of files as it is.
const SEARCH_LONG: &[&str] = &[
    "--line-number",
    "--no-line-number",
    "--ignore-case",
    "--smart-case",
    "--case-sensitive",
    "--files-with-matches",
    "--files-without-match",
    "--count",
    "--count-matches",
    "--word-regexp",
    "--line-regexp",
    "--fixed-strings",
    "--invert-match",
    "--with-filename",
    "--no-filename",
    "--only-matching",
    "--quiet",
    "--heading",
    "--no-heading",
    "--color",
    "--colors",
    "--column",
    "--json",
    "--vimgrep",
    "--trim",
    "--sort",
    "--sortr",
    "--type",
    "--type-not",
    "--max-count",
    "--after-context",
    "--before-context",
    "--context",
    "--regexp",
    "--max-columns",
    "--stats",
    "--multiline",
    "--pcre2",
    "--byte-offset",
    "--null",
    "--literal",
    "--follow",
];

/// Whether one word of an `rg` or `ag` line leaves its choice of files as
/// it is: an operand, a value, or an option of the lists above.
fn narrows_nothing(word: &str) -> bool {
    if let Some(long) = word.strip_prefix("--") {
        let name = format!("--{}", long.split('=').next().unwrap_or(long));
        return long.is_empty() || SEARCH_LONG.contains(&name.as_str());
    }
    let Some(cluster) = word.strip_prefix('-') else {
        return true;
    };
    for (at, letter) in cluster.char_indices() {
        if SEARCH_VALUED.contains(letter) {
            // The rest of the cluster is its value (`-tpy`).
            let _ = at;
            return true;
        }
        if !SEARCH_FLAGS.contains(letter) {
            return false;
        }
    }
    true
}

/// Whether a command line changes, before it reads, what git tracks, what
/// `rg` skips or a file's name: `git add`, `commit`, `stash`, `apply`...;
/// `mv`, `cp`, `ln`; a write to an ignore file or to git's configuration.
/// Its readers are then judged against every secret of the project, not
/// against the state the decision sees (the line has not run yet).
#[must_use]
pub fn line_changes(command: &str) -> bool {
    const GIT: &[&str] = &[
        "add",
        "commit",
        "stash",
        "apply",
        "am",
        "checkout",
        "restore",
        "reset",
        "mv",
        "rm",
        "merge",
        "rebase",
        "cherry-pick",
        "pull",
        "switch",
        "update-index",
        "read-tree",
        "config",
        "worktree",
        "sparse-checkout",
    ];
    const IGNORE_FILES: &[&str] = &[".gitignore", ".ignore", ".rgignore", ".agignore", "exclude"];
    let analysis = super::shell::analyze(command, None, Path::new("/"));
    if analysis.subs.len() < 2 {
        return false;
    }
    analysis.subs.iter().any(|sub| {
        let lits: Vec<&str> = sub.words.iter().filter_map(Word::lit).collect();
        let program = lits.first().map(|w| w.rsplit('/').next().unwrap_or(w));
        let git_changes = program == Some("git")
            && lits
                .iter()
                .skip(1)
                .find(|w| !w.starts_with('-'))
                .is_some_and(|sub| GIT.contains(sub));
        let moves = matches!(
            program,
            Some("mv" | "cp" | "ln" | "install" | "rsync" | "ditto")
        );
        let ignore_written = sub.paths.iter().any(|path| {
            path.write
                && Path::new(path.word.shown())
                    .file_name()
                    .is_some_and(|name| IGNORE_FILES.contains(&name.to_string_lossy().as_ref()))
        }) || lits.iter().any(|w| {
            Path::new(w)
                .file_name()
                .is_some_and(|name| IGNORE_FILES.contains(&name.to_string_lossy().as_ref()))
        });
        git_changes || moves || ignore_written
    })
}

/// The files the person's rules name exactly (`allow secret_file
/// "<path>"`): the jail's kernel leaves them readable. From the rules file
/// beside the runtime's home; a relative path is the working folder's.
#[must_use]
pub fn named_by_the_person(
    hermes_home: &Path,
    working_dir: Option<&Path>,
    home: &Path,
) -> Vec<PathBuf> {
    let Some(dir) = hermes_home.parent() else {
        return Vec::new();
    };
    let set = RuleSet::assemble(Some(&dir.join(super::FILE_NAME)), None);
    set.rules
        .iter()
        .filter(|rule| {
            rule.tool == TOOL
                && rule.source == Source::Person
                && rule.action == Action::Allow
                && !rule.pattern.contains(['*', '?', '\\'])
        })
        .filter_map(|rule| {
            let pattern = rule.pattern.as_str();
            if let Some(rest) = pattern.strip_prefix("~/") {
                Some(home.join(rest))
            } else if pattern.starts_with('/') {
                Some(PathBuf::from(pattern))
            } else {
                working_dir.map(|dir| dir.join(pattern))
            }
        })
        .take(256)
        .collect()
}

/// What a git command shows of files' content.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitRead {
    /// It shows files' content.
    pub shows: bool,
    /// Paths it names surely: `REV:path` (from the repository's top, or
    /// from the command's folder for `REV:./path`) and a pathspec after
    /// `--` (from the command's folder); `true` when from the top.
    pub paths: Vec<(String, bool)>,
    /// Its other words, revisions or paths: a path when one exists in the
    /// command's folder.
    pub words: Vec<String>,
}

/// The git subcommands that show content (`show`, `cat-file`, `diff`,
/// `log -p`, `stash show -p`, `blame`, `grep`, `archive`,
/// `format-patch`): with a path, a read of it; without, a possible read of
/// every tracked secret.
#[must_use]
pub fn git_read(words: &[Word]) -> GitRead {
    let lits: Vec<&str> = words.iter().filter_map(Word::lit).collect();
    if lits.first().map(|w| w.rsplit('/').next().unwrap_or(w)) != Some("git") {
        return GitRead::default();
    }
    let Some(at) = lits.iter().skip(1).position(|w| !w.starts_with('-')) else {
        return GitRead::default();
    };
    let sub = lits[at + 1];
    let mut rest: Vec<&str> = lits[at + 2..].to_vec();
    // A patch is shown by `-p`, `-u`, `-U<n>`, `--unified`, `-W`,
    // `--word-diff`, `--patch-with-stat`, `--cc`, `-c`...
    let patch = rest.iter().any(|w| {
        matches!(
            *w,
            "-u" | "--patch"
                | "--full-diff"
                | "-W"
                | "--function-context"
                | "--cc"
                | "-c"
                | "-m"
                | "--patch-with-stat"
                | "--patch-with-raw"
                | "--diff-merges=on"
        ) || w.starts_with("-p")
            || w.starts_with("-U")
            || w.starts_with("--unified")
            || w.starts_with("--word-diff")
            || w.starts_with("--color-words")
    });
    // Options that show a summary and no line of any file.
    let summary_only = !patch
        && rest.iter().any(|w| {
            matches!(
                *w,
                "--stat"
                    | "--shortstat"
                    | "--numstat"
                    | "--name-only"
                    | "--name-status"
                    | "--quiet"
                    | "--summary"
                    | "-s"
                    | "--no-patch"
                    | "--dirstat"
                    | "--exit-code"
            ) || w.starts_with("--stat=")
                || w.starts_with("--dirstat=")
        });
    let shows = match sub {
        "show" | "diff" | "difftool" | "range-diff" => !summary_only,
        "cat-file" | "grep" | "archive" | "format-patch" | "blame" | "annotate" | "fast-export" => {
            true
        }
        "bundle" => rest.first() == Some(&"create"),
        "log" | "whatchanged" | "reflog" => patch,
        "stash" if rest.first() == Some(&"show") => {
            rest.remove(0);
            patch
        }
        _ => false,
    };
    if !shows {
        return GitRead::default();
    }
    let mut read = GitRead {
        shows: true,
        ..GitRead::default()
    };
    let mut after_dashes = false;
    // `git grep PATTERN`: its first word is no path.
    let mut pattern = sub == "grep" && !rest.iter().any(|w| matches!(*w, "-e" | "-f"));
    for word in rest {
        if word == "--" {
            after_dashes = true;
            continue;
        }
        if word.starts_with('-') && !after_dashes {
            continue;
        }
        if std::mem::take(&mut pattern) {
            continue;
        }
        if after_dashes {
            read.paths.push((word.to_string(), false));
        } else if let Some((_, path)) = word.split_once(':').filter(|_| !word.contains("://")) {
            match path.strip_prefix("./") {
                Some(local) => read.paths.push((local.to_string(), false)),
                None if !path.is_empty() => read.paths.push((path.to_string(), true)),
                None => {}
            }
        } else {
            read.words.push(word.to_string());
        }
    }
    read
}

/// The secret files code written in a call names in quotes (`open('.env')`,
/// `Path.home() / ".ssh"`): each quoted string, and each of its words, read
/// as a path. Code that builds a name (`'.e' + 'nv'`) is not seen here:
/// code in a call is a read the engine cannot resolve, judged as such.
#[must_use]
pub fn quoted(code: &str) -> Vec<String> {
    let mut found = Vec::new();
    let chars: Vec<char> = code.chars().collect();
    let mut at = 0;
    while at < chars.len() {
        let quote = chars[at];
        if matches!(quote, '\'' | '"' | '`') {
            if let Some(end) = chars[at + 1..].iter().position(|c| *c == quote) {
                let inner: String = chars[at + 1..at + 1 + end].iter().collect();
                for piece in std::iter::once(inner.as_str()).chain(inner.split_whitespace()) {
                    let piece = piece.trim();
                    if !piece.is_empty()
                        && piece.len() <= 512
                        && super::secret_names::is_secret_path(Path::new(piece))
                        && !found.iter().any(|f: &String| f == piece)
                    {
                        found.push(piece.to_string());
                    }
                }
                at += end + 2;
                continue;
            }
        }
        at += 1;
    }
    found.truncate(MAX_NAMED);
    found
}

/// The words that may hold code written in the line: every literal word of
/// an interpreter (`python -c CODE`, `node -e CODE`) or of a command no
/// schema reads (`ruby -e`, `perl -e`).
#[must_use]
pub fn code_words(words: &[Word], reading: &Reading) -> Vec<String> {
    if !reading.described || INTERPRETERS.contains(&command_of(words).as_str()) {
        return words
            .iter()
            .skip(1)
            .filter_map(Word::lit)
            .map(str::to_string)
            .collect();
    }
    Vec::new()
}

/// What runs in the process a `process` call writes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Receiver {
    /// A shell: what is written is a command line.
    Shell,
    /// Any other program, or one no one named: an interpreter, a database
    /// client, an editor, a pager, a wrapper that runs another (`sudo`,
    /// `ssh`, `docker exec`, `tmux`): it may read anything.
    Unknown,
    /// One of the few programs known to read nothing of their own (`cat`,
    /// `tee`, `wc`): what is typed into it is text.
    Other,
}

/// Programs that only echo or count what they are given and open no file
/// by themselves: what is typed into them reads nothing.
const READS_NOTHING: &[&str] = &[
    "cat",
    "tee",
    "wc",
    "sort",
    "uniq",
    "tr",
    "head",
    "tail",
    "rev",
    "fold",
    "fmt",
    "nl",
    "sleep",
    "yes",
    "true",
    "false",
    "base64",
    "od",
    "xxd",
    "hexdump",
    "md5sum",
    "shasum",
    "sha256sum",
];

/// Wrappers that run the rest of their line as it is, with their options.
const PLAIN_WRAPPERS: &[&str] = &[
    "env", "exec", "command", "nohup", "time", "nice", "timeout", "stdbuf",
];

/// The program at the head of the command a process runs: a shell, a
/// program from the short list of those that read nothing, or anything
/// else, which may read anything (refused by default: an editor, a pager,
/// `sudo`, `ssh`, `docker exec`, `tmux`, `uv run`, `npx`...).
#[must_use]
pub fn receiver(command: Option<&str>) -> Receiver {
    let Some(command) = command else {
        return Receiver::Unknown;
    };
    let mut words = command.split_whitespace().peekable();
    let mut program = None;
    while let Some(word) = words.next() {
        let name = word.rsplit('/').next().unwrap_or(word);
        if word.contains('=') && program.is_none() {
            continue;
        }
        if PLAIN_WRAPPERS.contains(&name) {
            // Their options and values (`timeout 60`, `nice -n 5`,
            // `stdbuf -oL`): skipped up to the program.
            while let Some(next) = words.peek() {
                if next.starts_with('-')
                    || next
                        .chars()
                        .all(|c| c.is_ascii_digit() || c == '.' || c == 's' || c == 'm')
                {
                    words.next();
                } else {
                    break;
                }
            }
            continue;
        }
        program = Some(name);
        break;
    }
    let Some(name) = program else {
        return Receiver::Unknown;
    };
    match name {
        "bash" | "sh" | "zsh" | "dash" | "ksh" | "fish" | "tcsh" | "csh" => Receiver::Shell,
        _ if READS_NOTHING.contains(&name) => Receiver::Other,
        _ => Receiver::Unknown,
    }
}

// ---------------------------------------------------------------------------
// The model that would read the content
// ---------------------------------------------------------------------------

/// Whether the model that would read a secret runs in a TEE.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tee {
    /// Listed with TEE attestation or end-to-end encryption, on Carpe
    /// Diem's V1 endpoint.
    Confirmed,
    /// The catalog lists it without either, or not at all.
    NotListed,
    /// The Router endpoint, which may serve a request outside Carpe
    /// Diem's confidential network.
    Router,
    /// An endpoint that is not Carpe Diem's (a Venice key, a base pasted
    /// by hand): nothing says where the model runs.
    OtherEndpoint,
    /// The model or the catalog could not be read.
    Unknown,
}

/// What is known of the model that would read a secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelFacts {
    /// The model as the run names it, its reasoning alias taken off; empty
    /// when the runtime did not say.
    pub model: String,
    /// The catalog's name for it.
    pub name: Option<String>,
    pub tee: Tee,
    /// The catalog lists the TEE attestation capability (not only the
    /// end-to-end encrypted privacy).
    pub attested: bool,
    /// The models the catalog lists in a TEE that call tools (an agent
    /// cannot work without), as `name (id)`.
    pub tee_models: Vec<String>,
}

impl ModelFacts {
    /// Nothing known: no secret goes.
    #[must_use]
    pub fn unknown(model: &str) -> Self {
        Self {
            model: bare_model(model).to_string(),
            name: None,
            tee: Tee::Unknown,
            attested: false,
            tee_models: Vec::new(),
        }
    }
}

/// A model id without the reasoning alias the app adds
/// (`kimi-k2-7-code@reasoning-effort=high`).
#[must_use]
pub fn bare_model(model: &str) -> &str {
    let model = model.trim();
    model.split_once('@').map_or(model, |(bare, _)| bare)
}

/// Whether a catalog entry lists the TEE attestation capability.
#[must_use]
pub fn attested(capabilities: &[String]) -> bool {
    capabilities
        .iter()
        .any(|capability| capability.eq_ignore_ascii_case(TEE_ATTESTATION_CAPABILITY))
}

/// Whether a catalog entry runs in a TEE: listed with TEE attestation, or
/// with the end-to-end encrypted privacy.
#[must_use]
pub fn listed_in_tee(privacy: Option<&str>, capabilities: &[String]) -> bool {
    privacy.is_some_and(|privacy| privacy.trim().eq_ignore_ascii_case("e2ee"))
        || attested(capabilities)
}

/// The endpoint a backend's base URL is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Endpoint {
    V1,
    Router,
    Other,
}

/// Carpe Diem's endpoints are recognized by their host (the app's own
/// default), never by the absence of `/router`.
#[must_use]
pub fn endpoint(base_url: &str) -> Endpoint {
    let host = |url: &str| {
        reqwest::Url::parse(url.trim())
            .ok()
            .and_then(|url| url.host_str().map(str::to_ascii_lowercase))
    };
    let ours = host(crate::carpe_diem::branding::CARPE_DIEM_DEFAULT_BASE_URL);
    let Ok(parsed) = reqwest::Url::parse(base_url.trim()) else {
        return Endpoint::Other;
    };
    if parsed.scheme() != "https" || host(base_url) != ours || ours.is_none() {
        return Endpoint::Other;
    }
    let path = parsed.path().trim_end_matches('/');
    if path.ends_with("/router") {
        Endpoint::Router
    } else if path.ends_with("/v1") {
        Endpoint::V1
    } else {
        Endpoint::Other
    }
}

/// The facts about `model` from a text catalog read on the endpoint
/// `base_url` (`None`: no backend in this process).
#[must_use]
pub fn judge_catalog(
    model: &str,
    base_url: Option<&str>,
    catalog: Option<&[crate::june_api::ModelDto]>,
) -> ModelFacts {
    let mut facts = ModelFacts::unknown(model);
    let Some(catalog) = catalog else {
        return facts;
    };
    facts.tee_models = catalog
        .iter()
        .filter(|entry| listed_in_tee(entry.privacy.as_deref(), &entry.capabilities))
        .filter(|entry| {
            entry
                .capabilities
                .iter()
                .any(|c| c.eq_ignore_ascii_case("supportsFunctionCalling"))
        })
        .map(|entry| format!("{} ({})", entry.name, entry.id))
        .take(12)
        .collect();
    let Some(base_url) = base_url else {
        return facts;
    };
    if facts.model.is_empty() {
        return facts;
    }
    let entry = catalog.iter().find(|entry| entry.id == facts.model);
    facts.name = entry.map(|entry| entry.name.clone());
    facts.attested = entry.is_some_and(|entry| attested(&entry.capabilities));
    facts.tee = match endpoint(base_url) {
        Endpoint::Router => Tee::Router,
        Endpoint::Other => Tee::OtherEndpoint,
        Endpoint::V1
            if entry.is_some_and(|entry| {
                listed_in_tee(entry.privacy.as_deref(), &entry.capabilities)
            }) =>
        {
            Tee::Confirmed
        }
        Endpoint::V1 => Tee::NotListed,
    };
    facts
}

/// The base URL the backend of this process was started on (its inference
/// endpoint); `None` before any.
static BACKEND_BASE: Mutex<Option<String>> = Mutex::new(None);

/// Notes the base URL a backend is started on.
pub fn use_backend_base(base_url: &str) {
    *BACKEND_BASE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(base_url.to_string());
}

fn backend_base() -> Option<String> {
    BACKEND_BASE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

type Catalog = Arc<Vec<crate::june_api::ModelDto>>;

/// The text catalog, read through this process's backend: the last one
/// read, and the read in flight that every decision waiting shares. No
/// lock is held across the network.
#[derive(Default)]
struct CatalogState {
    read: Option<(Instant, Catalog)>,
    in_flight: Option<tokio::sync::watch::Receiver<bool>>,
}

static CATALOG: Mutex<Option<CatalogState>> = Mutex::new(None);
const CATALOG_MAX_AGE: Duration = Duration::from_secs(300);
/// A catalog read before, kept when a new read fails.
const CATALOG_STALE_AGE: Duration = Duration::from_secs(3600);
/// How long a decision waits for the catalog: under the plugin's two
/// seconds for a whole decision.
pub const CATALOG_WAIT: Duration = Duration::from_millis(1200);
/// How long the read itself may take, shared by whoever waits.
const CATALOG_READ: Duration = Duration::from_secs(10);

fn catalog_state() -> std::sync::MutexGuard<'static, Option<CatalogState>> {
    CATALOG
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The catalog: the last one read when fresh; otherwise one read started
/// (or joined, when another decision started it), waited for at most
/// [`CATALOG_WAIT`].
async fn catalog_with(
    read: impl FnOnce() -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Option<Vec<crate::june_api::ModelDto>>> + Send>,
    >,
) -> Option<Catalog> {
    let mut waiting = {
        let mut guard = catalog_state();
        let state = guard.get_or_insert_with(CatalogState::default);
        if let Some((at, catalog)) = &state.read {
            if at.elapsed() <= CATALOG_MAX_AGE {
                return Some(catalog.clone());
            }
        }
        match &state.in_flight {
            Some(waiting) => waiting.clone(),
            None => {
                let (done, waiting) = tokio::sync::watch::channel(false);
                state.in_flight = Some(waiting.clone());
                let future = read();
                tokio::spawn(async move {
                    let read = tokio::time::timeout(CATALOG_READ, future)
                        .await
                        .ok()
                        .flatten();
                    let mut guard = catalog_state();
                    let state = guard.get_or_insert_with(CatalogState::default);
                    if let Some(catalog) = read {
                        state.read = Some((Instant::now(), Arc::new(catalog)));
                    }
                    state.in_flight = None;
                    drop(guard);
                    let _ = done.send(true);
                });
                waiting
            }
        }
    };
    let _ = tokio::time::timeout(CATALOG_WAIT, waiting.wait_for(|done| *done)).await;
    let guard = catalog_state();
    guard
        .as_ref()
        .and_then(|state| state.read.as_ref())
        .filter(|(at, _)| at.elapsed() <= CATALOG_STALE_AGE)
        .map(|(_, catalog)| catalog.clone())
}

/// The facts about `model`, from the catalog this process's backend
/// serves. Without a backend, or when the catalog does not answer in
/// time, nothing is known and no secret goes.
pub async fn model_facts(model: &str) -> ModelFacts {
    #[cfg(test)]
    {
        let tee = TEST_TEE_MODELS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .any(|known| known == model);
        if tee {
            return ModelFacts {
                model: model.to_string(),
                name: None,
                tee: Tee::Confirmed,
                attested: true,
                tee_models: Vec::new(),
            };
        }
    }
    let Some(base) = backend_base() else {
        return ModelFacts::unknown(model);
    };
    let catalog =
        catalog_with(|| Box::pin(async { crate::june_api::list_models("text").await.ok() })).await;
    judge_catalog(model, Some(&base), catalog.as_deref().map(Vec::as_slice))
}

/// Models a test plays as running in a TEE (the real turns of
/// `secret_turn_tests`, where the model is played).
#[cfg(test)]
pub static TEST_TEE_MODELS: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[cfg(test)]
pub(super) async fn catalog_for_tests(
    read: impl FnOnce() -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Option<Vec<crate::june_api::ModelDto>>> + Send>,
    >,
) -> Option<Catalog> {
    catalog_with(read).await
}

#[cfg(test)]
pub(super) fn forget_catalog() {
    *catalog_state() = None;
}

/// What the agent is told when a secret would go to a model that is not
/// confirmed to run in a TEE: why, and how the person can change model.
#[must_use]
pub fn refusal(facts: &ModelFacts, secrets: &[String], possible: bool) -> String {
    let files = secrets
        .iter()
        .take(3)
        .map(|file| format!("`{file}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let files = if secrets.is_empty() {
        "the project's secret files".to_string()
    } else if secrets.len() > 3 {
        format!("{files} and {} more", secrets.len() - 3)
    } else {
        files
    };
    let reads = if possible {
        format!("this call may read {files}, which Sub Rosa cannot rule out")
    } else {
        format!("this call reads {files}")
    };
    let model = match (&facts.name, facts.model.is_empty()) {
        (Some(name), _) => format!("{name} ({})", facts.model),
        (None, false) => facts.model.clone(),
        (None, true) => "the model of this run".to_string(),
    };
    let why = match facts.tee {
        Tee::Router => format!(
            "this run uses Carpe Diem's Router endpoint, which may serve {model} outside Carpe Diem's confidential network"
        ),
        Tee::OtherEndpoint => format!(
            "this run's endpoint is not Carpe Diem's V1 endpoint, so nothing says where {model} runs"
        ),
        Tee::NotListed => format!(
            "Carpe Diem's catalog does not list {model} as running in a TEE"
        ),
        Tee::Unknown | Tee::Confirmed => {
            format!("Sub Rosa could not confirm that {model} runs in a TEE")
        }
    };
    let models = if facts.tee_models.is_empty() {
        "a model the catalog lists as running in a TEE".to_string()
    } else {
        format!(
            "a model the catalog lists as running in a TEE, such as {}",
            facts.tee_models.join(", ")
        )
    };
    let endpoint = if matches!(facts.tee, Tee::Router | Tee::OtherEndpoint) {
        "choose Carpe Diem's V1 endpoint in Settings and "
    } else {
        ""
    };
    format!(
        "Sub Rosa refuses this call: {reads}, which may hold secrets, and the content would go to the model, but {why}. Do not read them another way. Tell the person that to let a code run read them, they can {endpoint}pick {models}, then ask again."
    )
}
