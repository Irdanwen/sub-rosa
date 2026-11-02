//! A shell command split into the commands it runs (ADR-0126), read by
//! tree-sitter-bash: `&&`, `||`, `;`, `|`, subshells, `{ }`, `$( )` and
//! backticks, process substitutions, loops and conditions, redirections and
//! here-documents. Each simple command becomes a [`Sub`], with the words
//! the rules match, the paths it names (arguments and redirections, for
//! `external_directory`), and the constructions that make it impossible to
//! judge ([`Floor`]): what such a command does is decided when it runs, so
//! it is asked about whatever the rules say.
//!
//! The wrappers that run another command (`sudo`, `env`, `command`,
//! `nohup`, `timeout`, `nice`, `time`, `stdbuf`, `xargs`, `watch`, `exec`,
//! `find -exec`, `sh -c '...'`) are taken off, and the command they run is
//! judged as itself. Only bash is read: PowerShell is not parsed, and a
//! command that does not parse as bash is asked about.

use std::path::{Path, PathBuf};

use serde::Serialize;
use tree_sitter::{Node, Parser};

use super::paths::{absolute, looks_like_path};

/// The longest command read; a longer one is asked about.
pub const MAX_COMMAND_BYTES: usize = 64 * 1024;
/// The most commands one command line is split into.
pub const MAX_SUBS: usize = 256;
/// How deep wrappers and nested scripts are followed.
const MAX_DEPTH: usize = 12;

/// One word of a command, as the shell will see it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Word {
    /// Known now: quotes and escapes resolved.
    Lit(String),
    /// Computed when the command runs (a variable, a substitution, a brace
    /// or arithmetic expansion).
    Dyn(Dynamic),
    /// Written with a wildcard the shell expands (`*.rs`, `src/?`): what it
    /// names is only known when the command runs, so it is never a
    /// resolved path, and one that starts with the wildcard may even
    /// become an option.
    Glob(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dynamic {
    /// The word as written.
    pub source: String,
    /// Whether the parts known now contain a `/`.
    pub slash: bool,
    /// Where it points when that is known anyway: `$HOME/x` is `~/x`,
    /// `$PWD/x` and `$(pwd)/x` are `./x`.
    pub anchor: Option<String>,
}

impl Word {
    #[must_use]
    pub fn lit(&self) -> Option<&str> {
        match self {
            Self::Lit(text) => Some(text),
            Self::Dyn(_) | Self::Glob(_) => None,
        }
    }

    #[must_use]
    pub fn shown(&self) -> &str {
        match self {
            Self::Lit(text) | Self::Glob(text) => text,
            Self::Dyn(dynamic) => &dynamic.source,
        }
    }

    fn unknown(source: &str) -> Self {
        Self::Dyn(Dynamic {
            source: source.to_string(),
            slash: false,
            anchor: None,
        })
    }
}

/// Why a command is asked about whatever the rules say.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Floor {
    pub code: &'static str,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
}

impl Floor {
    pub(super) fn new(code: &'static str, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
        }
    }
}

/// A path a command names.
#[derive(Clone, Debug)]
pub struct PathUse {
    pub word: Word,
    /// Written to (a redirection's target, `tee`, `rm`...).
    pub write: bool,
}

/// One command the line runs.
#[derive(Clone, Debug)]
pub struct Sub {
    /// The command and its arguments, wrappers taken off; empty for a
    /// redirection or an assignment alone.
    pub words: Vec<Word>,
    /// The folder it runs in, `None` when it cannot be told.
    pub cwd: Option<PathBuf>,
    pub paths: Vec<PathUse>,
    pub floors: Vec<Floor>,
    /// Whether the command changes the files it names (`rm`, `mv`,
    /// `sed -i`...): the project folder and its history are then protected.
    pub writes: bool,
}

impl Sub {
    /// What the rules match: the words, single spaces between them.
    #[must_use]
    pub fn subject(&self) -> String {
        self.words
            .iter()
            .map(Word::shown)
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The command's words as text, and which of them are known now.
    #[must_use]
    pub fn literal_words(&self) -> (Vec<String>, Vec<bool>) {
        self.words
            .iter()
            .map(|word| (word.shown().to_string(), word.lit().is_some()))
            .unzip()
    }
}

/// A command line, read.
#[derive(Clone, Debug, Default)]
pub struct Analysis {
    pub subs: Vec<Sub>,
    /// About the line as a whole (it does not parse, it is too long).
    pub floors: Vec<Floor>,
}

/// Reads `command`, run in `cwd` (`None`: not known).
#[must_use]
pub fn analyze(command: &str, cwd: Option<PathBuf>, home: &Path) -> Analysis {
    let mut walk = Walk {
        src: command,
        home: home.to_path_buf(),
        cwd,
        depth: 0,
        out: Analysis::default(),
        loops: Vec::new(),
    };
    walk.script();
    if walk.out.subs.len() > MAX_SUBS {
        walk.out.subs.truncate(MAX_SUBS);
        walk.out.floors.push(Floor::new("too_many", ""));
    }
    walk.out
}

// ---------------------------------------------------------------------------
// What the walk knows about commands
// ---------------------------------------------------------------------------

/// Commands whose operands are paths, even without a `/`.
const PATH_COMMANDS: &[&str] = &[
    "cd",
    "pushd",
    "rm",
    "rmdir",
    "cp",
    "mv",
    "ln",
    "mkdir",
    "touch",
    "chmod",
    "chown",
    "chgrp",
    "cat",
    "ls",
    "head",
    "tail",
    "less",
    "more",
    "tee",
    "truncate",
    "stat",
    "file",
    "du",
    "install",
    "rsync",
    "scp",
    "tar",
    "unzip",
    "zip",
    "open",
    "source",
    ".",
    "shred",
    "unlink",
    "wc",
    "diff",
    "cmp",
    "tree",
    "bat",
    "xxd",
    "od",
    "hexdump",
    "strings",
    "md5sum",
    "shasum",
    "sha256sum",
    "sha1sum",
    "md5",
    "nl",
    "realpath",
    "readlink",
];

/// Commands whose first operand is a pattern or a program, not a path.
const PATTERN_FIRST: &[&str] = &[
    "grep", "egrep", "fgrep", "rg", "ag", "sed", "gsed", "awk", "gawk", "mawk", "nawk", "jq", "yq",
];

/// Commands that change the files they name.
const WRITERS: &[&str] = &[
    "rm", "rmdir", "cp", "mv", "ln", "mkdir", "touch", "chmod", "chown", "chgrp", "tee",
    "truncate", "install", "shred", "unlink", "rsync", "dd",
];

/// Commands that never read their words as paths.
const NO_PATHS: &[&str] = &[
    "echo", "printf", "true", "false", "test", "[", "sleep", "seq", "expr", "exit", "return",
    "kill", "date", "which", "type", "command",
];

/// Git's subcommands that change nothing under `.git` or in the folder.
const GIT_READING: &[&str] = &[
    "status",
    "diff",
    "log",
    "show",
    "rev-parse",
    "ls-files",
    "ls-tree",
    "blame",
    "describe",
    "grep",
    "shortlog",
    "reflog",
    "cat-file",
    "merge-base",
    "name-rev",
    "for-each-ref",
    "check-ignore",
    "count-objects",
    "rev-list",
    "diff-tree",
    "help",
    "--version",
    "version",
];

/// Shells whose `-c` script is read as bash.
const POSIX_SHELLS: &[&str] = &[
    "sh", "bash", "zsh", "dash", "ksh", "mksh", "yash", "busybox",
];
/// Shells that are not read at all.
const OTHER_SHELLS: &[&str] = &[
    "fish",
    "csh",
    "tcsh",
    "nu",
    "pwsh",
    "powershell",
    "powershell.exe",
    "pwsh.exe",
    "cmd",
    "cmd.exe",
    "xonsh",
    "elvish",
];

/// Folders whose programs are named by their name alone (`/bin/rm` is `rm`).
const SYSTEM_BINS: &[&str] = &[
    "/bin/",
    "/usr/bin/",
    "/usr/local/bin/",
    "/opt/homebrew/bin/",
    "/sbin/",
    "/usr/sbin/",
];

/// Variables that change which program runs, or what it loads: setting one
/// is asked about.
fn dangerous_variable(name: &str) -> bool {
    const EXACT: &[&str] = &[
        "PATH",
        "BASH_ENV",
        "ENV",
        "PROMPT_COMMAND",
        "IFS",
        "PS4",
        "SHELLOPTS",
        "BASHOPTS",
        "PAGER",
        "EDITOR",
        "VISUAL",
        "PYTHONSTARTUP",
        "PYTHONHOME",
        "PYTHONPATH",
        "PERL5OPT",
        "PERL5LIB",
        "RUBYOPT",
        "RUBYLIB",
        "NODE_OPTIONS",
        "NODE_PATH",
        "LESSOPEN",
        "LESSCLOSE",
        "MANPAGER",
        "BROWSER",
        "SSH_ASKPASS",
        "SUDO_ASKPASS",
        "HOME",
        "ZDOTDIR",
        "RUSTC_WRAPPER",
        "RUSTC",
        "CARGO_BUILD_RUSTC_WRAPPER",
        "CARGO_HOME",
        "CDPATH",
        "GLOBIGNORE",
        "EXECIGNORE",
        "PS0",
        "PS1",
        "PS2",
        "PS3",
        "BASH_XTRACEFD",
        "BASH_LOADABLES_PATH",
        "BASH_COMPAT",
        "INPUTRC",
        "HISTFILE",
        "TERMINFO",
    ];
    const PREFIXES: &[&str] = &[
        "LD_",
        "DYLD_",
        "GIT_",
        "npm_config_",
        "NPM_CONFIG_",
        "BASH_FUNC_",
    ];
    EXACT.contains(&name) || PREFIXES.iter().any(|prefix| name.starts_with(prefix))
}

fn program_name(raw: &str) -> &str {
    for bin in SYSTEM_BINS {
        if let Some(name) = raw.strip_prefix(bin) {
            if !name.is_empty() && !name.contains('/') {
                return name;
            }
        }
    }
    raw
}

/// Takes the leading options off `words` (from index `from`), those in
/// `with_value` taking the next word too; returns where the operands start.
fn skip_options(words: &[Word], from: usize, with_value: &[&str]) -> usize {
    let mut i = from;
    while let Some(word) = words.get(i) {
        let Some(text) = word.lit() else { break };
        if text == "--" {
            return i + 1;
        }
        if !text.starts_with('-') || text == "-" {
            break;
        }
        i += if with_value.contains(&text) { 2 } else { 1 };
    }
    i
}

// ---------------------------------------------------------------------------
// The walk
// ---------------------------------------------------------------------------

struct Walk<'s> {
    src: &'s str,
    home: PathBuf,
    cwd: Option<PathBuf>,
    depth: usize,
    out: Analysis,
    /// `for f in <one word>; do ... "$f" ... done`: while the body is read,
    /// `"$f"` quoted is that word (a glob stays a glob, judged on disk).
    loops: Vec<(String, Word)>,
}

/// A redirection's target, before it is a path.
struct Redirect {
    word: Word,
    write: bool,
}

impl<'s> Walk<'s> {
    fn text(&self, node: Node) -> &'s str {
        node.utf8_text(self.src.as_bytes()).unwrap_or_default()
    }

    fn script(&mut self) {
        if self.src.len() > MAX_COMMAND_BYTES {
            self.out.floors.push(Floor::new("too_long", ""));
            return;
        }
        let mut parser = Parser::new();
        if parser
            .set_language(&tree_sitter_bash::LANGUAGE.into())
            .is_err()
        {
            self.out.floors.push(Floor::new("unparsed", ""));
            return;
        }
        let Some(tree) = parser.parse(self.src, None) else {
            self.out.floors.push(Floor::new("unparsed", ""));
            return;
        };
        let root = tree.root_node();
        if root.has_error() {
            self.out.floors.push(Floor::new("unparsed", ""));
        }
        self.statement(root);
    }

    fn named_children(node: Node<'_>) -> Vec<Node<'_>> {
        let mut cursor = node.walk();
        node.named_children(&mut cursor).collect()
    }

    fn field<'n>(node: Node<'n>, name: &str) -> Vec<Node<'n>> {
        let mut cursor = node.walk();
        node.children_by_field_name(name, &mut cursor).collect()
    }

    /// Runs `body` with the folder as it is now, and puts it back after:
    /// a subshell's `cd` does not reach what follows it.
    fn scoped(&mut self, body: impl FnOnce(&mut Self)) {
        let saved = self.cwd.clone();
        body(self);
        self.cwd = saved;
    }

    fn statement(&mut self, node: Node) {
        if node.is_error() || node.is_missing() {
            self.push_floor_sub(Floor::new("unparsed", ""));
        }
        match node.kind() {
            "comment" | "heredoc_body" | "heredoc_start" | "heredoc_end" | "heredoc_content" => {}
            "command" => self.command(node, Vec::new()),
            "redirected_statement" => {
                let mut redirects = Vec::new();
                for child in Self::field(node, "redirect") {
                    self.redirect(child, &mut redirects);
                }
                for child in Self::named_children(node) {
                    if child.kind() == "herestring_redirect" {
                        self.redirect(child, &mut redirects);
                    }
                }
                match node.child_by_field_name("body") {
                    Some(body) if body.kind() == "command" => self.command(body, redirects),
                    Some(body) => {
                        self.statement(body);
                        self.redirects_alone(redirects);
                    }
                    None => self.redirects_alone(redirects),
                }
            }
            "variable_assignment" => self.assignments(&[node]),
            "variable_assignments" => {
                let children = Self::named_children(node);
                self.assignments(&children);
            }
            "declaration_command" => {
                let mut floors = Vec::new();
                let mut assignments = Vec::new();
                for child in Self::named_children(node) {
                    match child.kind() {
                        "variable_assignment" => assignments.push(child),
                        "variable_name" => {}
                        "word" => {
                            // `declare -n ref=PATH`: a name that writes another.
                            let text = self.text(child);
                            if text.starts_with('-') && text.contains('n') {
                                floors.push(Floor::new("nameref", text));
                            }
                        }
                        // `export "$X=1"`, `declare $X`: a computed target.
                        _ => {
                            self.harvest(child);
                            floors.push(Floor::new("computed_variable", self.text(child)));
                        }
                    }
                }
                if !floors.is_empty() {
                    self.push(Vec::new(), Vec::new(), floors, false);
                }
                self.assignments(&assignments);
            }
            // `unset NAME...`: a command like any other, judged by its words.
            "unset_command" => {
                let words: Vec<Word> = Self::named_children(node)
                    .into_iter()
                    .map(|child| {
                        self.harvest(child);
                        self.word(child)
                    })
                    .collect();
                let mut all = vec![Word::Lit("unset".to_string())];
                all.extend(words);
                self.run(all, Vec::new(), Vec::new());
            }
            "for_statement" => self.for_loop(node),
            "function_definition" => {
                self.push_floor_sub(Floor::new("function", ""));
            }
            "subshell" | "pipeline" => {
                for child in Self::named_children(node) {
                    self.scoped(|walk| walk.statement(child));
                }
            }
            "program"
            | "list"
            | "compound_statement"
            | "do_group"
            | "if_statement"
            | "elif_clause"
            | "else_clause"
            | "while_statement"
            | "c_style_for_statement"
            | "case_statement"
            | "case_item"
            | "negated_command"
            | "test_command" => {
                for child in Self::named_children(node) {
                    self.statement(child);
                }
            }
            "ERROR" => {
                for child in Self::named_children(node) {
                    self.statement(child);
                }
            }
            _ => self.harvest(node),
        }
    }

    /// `for f in <values>; do <body>; done`. With exactly one value and a
    /// body that never assigns `f`, `"$f"` quoted in the body stands for
    /// one of what that value names; otherwise it stays computed.
    fn for_loop(&mut self, node: Node) {
        let variable = node
            .child_by_field_name("variable")
            .map(|name| self.text(name).to_string());
        let values = Self::field(node, "value");
        let body = node.child_by_field_name("body");
        for value in &values {
            self.harvest(*value);
        }
        let binding = match (&variable, values.as_slice(), body) {
            (Some(variable), [value], Some(body)) => {
                let text = self.text(body);
                let assigned = text.contains(&format!("{variable}="))
                    || text.contains(&format!("read {variable}"))
                    || text.contains(&format!(" {variable} "));
                let word = self.word(*value);
                (!assigned && !matches!(word, Word::Dyn(_))).then(|| (variable.clone(), word))
            }
            _ => None,
        };
        let bound = binding.is_some();
        if let Some(binding) = binding {
            self.loops.push(binding);
        }
        for child in Self::named_children(node) {
            if child.kind() == "do_group" || child.kind() == "compound_statement" {
                self.statement(child);
            }
        }
        if bound {
            self.loops.pop();
        }
    }

    /// The commands a word, a value or an expression runs: its `$( )`,
    /// backticks and `<( )`.
    fn harvest(&mut self, node: Node) {
        match node.kind() {
            "command_substitution" | "process_substitution" => {
                for child in Self::named_children(node) {
                    self.scoped(|walk| walk.statement(child));
                }
            }
            "ERROR" => self.push_floor_sub(Floor::new("unparsed", "")),
            _ => {
                for child in Self::named_children(node) {
                    self.harvest(child);
                }
            }
        }
    }

    fn assignments(&mut self, nodes: &[Node]) {
        let mut floors = Vec::new();
        for node in nodes {
            if let Some(value) = node.child_by_field_name("value") {
                self.harvest(value);
            }
            let name = node
                .child_by_field_name("name")
                .map(|name| self.text(name))
                .unwrap_or_default();
            if dangerous_variable(name) {
                floors.push(Floor::new("env_var", name));
            }
        }
        if !floors.is_empty() {
            self.push(Vec::new(), Vec::new(), floors, false);
        }
    }

    fn redirect(&mut self, node: Node, out: &mut Vec<Redirect>) {
        match node.kind() {
            "file_redirect" => {
                let mut operator = "";
                let mut cursor = node.walk();
                for child in node.children(&mut cursor) {
                    if !child.is_named() {
                        operator = child.kind();
                    }
                }
                for destination in Self::field(node, "destination") {
                    self.harvest(destination);
                    let word = self.word(destination);
                    // `>&2`, `2>&1`, `<&-`: a descriptor, not a file.
                    let duplicate = matches!(operator, ">&" | "<&" | ">&-" | "<&-")
                        && word.lit().is_some_and(|text| {
                            text == "-" || text.chars().all(|c| c.is_ascii_digit())
                        });
                    if duplicate {
                        continue;
                    }
                    out.push(Redirect {
                        word,
                        write: operator != "<",
                    });
                }
            }
            "heredoc_redirect" => {
                for child in Self::named_children(node) {
                    match child.kind() {
                        // An unquoted here-document runs its substitutions.
                        "heredoc_body" => self.harvest(child),
                        "heredoc_start" | "heredoc_end" | "file_descriptor" => {}
                        "file_redirect" | "herestring_redirect" => self.redirect(child, out),
                        // `cat <<EOF | sh`: the grammar keeps what follows the
                        // start inside the here-document's node.
                        _ => self.statement(child),
                    }
                }
            }
            "herestring_redirect" => self.harvest(node),
            _ => self.harvest(node),
        }
    }

    fn redirects_alone(&mut self, redirects: Vec<Redirect>) {
        if redirects.is_empty() {
            return;
        }
        let paths = redirects
            .into_iter()
            .map(|redirect| PathUse {
                word: redirect.word,
                write: redirect.write,
            })
            .collect();
        self.push(Vec::new(), paths, Vec::new(), false);
    }

    fn command(&mut self, node: Node, mut redirects: Vec<Redirect>) {
        let mut assigned = Vec::new();
        for child in Self::named_children(node) {
            match child.kind() {
                "variable_assignment" => assigned.push(child),
                "subshell" => self.scoped(|walk| walk.statement(child)),
                _ => {}
            }
        }
        for child in Self::field(node, "redirect") {
            self.redirect(child, &mut redirects);
        }
        let mut words = Vec::new();
        if let Some(name) = node.child_by_field_name("name") {
            self.harvest(name);
            let inner = Self::named_children(name);
            words.push(match inner.as_slice() {
                [only] => self.word(*only),
                _ => self.word(name),
            });
        }
        for argument in Self::field(node, "argument") {
            self.harvest(argument);
            words.push(self.word(argument));
        }
        let mut floors = Vec::new();
        for assignment in &assigned {
            if let Some(value) = assignment.child_by_field_name("value") {
                self.harvest(value);
            }
            let name = assignment
                .child_by_field_name("name")
                .map(|name| self.text(name))
                .unwrap_or_default();
            if dangerous_variable(name) {
                floors.push(Floor::new("env_var", name));
            }
        }
        let paths: Vec<PathUse> = redirects
            .into_iter()
            .map(|redirect| PathUse {
                word: redirect.word,
                write: redirect.write,
            })
            .collect();
        if words.is_empty() {
            if !paths.is_empty() || !floors.is_empty() {
                self.push(Vec::new(), paths, floors, false);
            }
            return;
        }
        self.run(words, paths, floors);
    }

    // -----------------------------------------------------------------------
    // Words
    // -----------------------------------------------------------------------

    fn word(&mut self, node: Node) -> Word {
        let text = self.text(node);
        match node.kind() {
            "word" => {
                // A brace expansion makes several words, decided at run time.
                if text.contains('{') && (text.contains(',') || text.contains("..")) {
                    return Word::unknown(text);
                }
                if has_wildcard(text) {
                    return Word::Glob(unescape(text));
                }
                // `~user`: another account's home, looked up when the
                // command runs.
                if text.starts_with('~') && text != "~" && !text.starts_with("~/") {
                    return Word::unknown(text);
                }
                Word::Lit(unescape(text))
            }
            "number" if Self::named_children(node).is_empty() => Word::Lit(text.to_string()),
            "raw_string" => Word::Lit(
                text.get(1..text.len().saturating_sub(1))
                    .unwrap_or_default()
                    .to_string(),
            ),
            "ansi_c_string" => match ansi_c(text) {
                Some(decoded) => Word::Lit(decoded),
                None => Word::unknown(text),
            },
            "string" | "translated_string" => self.string(node),
            "concatenation" => {
                // A brace expansion (`{a,b}`, `{--pre,sh}`), which the
                // grammar splits into pieces: several words, decided at run
                // time.
                let unquoted_brace = Self::named_children(node).iter().any(|child| {
                    !matches!(
                        child.kind(),
                        "string" | "raw_string" | "ansi_c_string" | "translated_string"
                    ) && self.text(*child).contains(['{', '}'])
                });
                if unquoted_brace
                    && text.contains('{')
                    && (text.contains(',') || text.contains(".."))
                {
                    return Word::unknown(text);
                }
                let parts: Vec<Word> = Self::named_children(node)
                    .into_iter()
                    .map(|child| self.word(child))
                    .collect();
                self.joined(text, &parts)
            }
            "simple_expansion" | "expansion" => Word::Dyn(Dynamic {
                source: text.to_string(),
                slash: false,
                anchor: plain_variable(text).and_then(|name| anchor_of(name, "")),
            }),
            "command_substitution" => Word::Dyn(Dynamic {
                source: text.to_string(),
                slash: false,
                anchor: matches!(text, "$(pwd)" | "`pwd`").then(|| ".".to_string()),
            }),
            "regex" | "variable_name" => Word::Lit(text.to_string()),
            "extglob_pattern" => Word::Glob(text.to_string()),
            _ => Word::unknown(text),
        }
    }

    fn string(&mut self, node: Node) -> Word {
        let text = self.text(node);
        let children = Self::named_children(node);
        if children
            .iter()
            .all(|child| child.kind() == "string_content")
        {
            let inner = text
                .strip_prefix('$')
                .unwrap_or(text)
                .get(1..text.len().saturating_sub(1))
                .unwrap_or_default();
            return Word::Lit(unescape_double(inner));
        }
        // `"$f"` alone, `f` a loop variable bound to one word: that word.
        if let [only] = children.as_slice() {
            let quoted_alone = text.len() == self.text(*only).len() + 2;
            if quoted_alone && matches!(only.kind(), "simple_expansion" | "expansion") {
                if let Some(name) = plain_variable(self.text(*only)) {
                    if let Some((_, word)) =
                        self.loops.iter().rev().find(|(bound, _)| bound == name)
                    {
                        return word.clone();
                    }
                }
            }
        }
        // The parts known now are the text between the dynamic children.
        let mut parts = Vec::new();
        let start = node.start_byte() + 1;
        let end = node.end_byte().saturating_sub(1);
        let mut at = start;
        for child in children {
            if child.kind() == "string_content" {
                continue;
            }
            if child.start_byte() > at {
                parts.push(Word::Lit(unescape_double(
                    self.src.get(at..child.start_byte()).unwrap_or_default(),
                )));
            }
            parts.push(self.word(child));
            at = child.end_byte();
        }
        if end > at {
            parts.push(Word::Lit(unescape_double(
                self.src.get(at..end).unwrap_or_default(),
            )));
        }
        self.joined(text, &parts)
    }

    fn joined(&self, source: &str, parts: &[Word]) -> Word {
        if parts.iter().all(|part| part.lit().is_some()) {
            return Word::Lit(parts.iter().filter_map(Word::lit).collect());
        }
        if parts.iter().all(|part| !matches!(part, Word::Dyn(_))) {
            return Word::Glob(parts.iter().map(Word::shown).collect());
        }
        let slash = parts
            .iter()
            .filter_map(Word::lit)
            .any(|text| text.contains('/'));
        // `$HOME/x`: a known anchor followed by known text.
        let anchor = match parts.split_first() {
            Some((Word::Dyn(first), rest)) if rest.iter().all(|part| part.lit().is_some()) => {
                first.anchor.as_ref().map(|anchor| {
                    format!(
                        "{anchor}{}",
                        rest.iter().filter_map(Word::lit).collect::<String>()
                    )
                })
            }
            _ => None,
        };
        Word::Dyn(Dynamic {
            source: source.to_string(),
            slash,
            anchor,
        })
    }

    // -----------------------------------------------------------------------
    // Commands
    // -----------------------------------------------------------------------

    fn push(
        &mut self,
        words: Vec<Word>,
        paths: Vec<PathUse>,
        mut floors: Vec<Floor>,
        writes: bool,
    ) {
        if self.cwd.is_none() && !words.is_empty() {
            floors.push(Floor::new("unknown_folder", ""));
        }
        self.out.subs.push(Sub {
            words,
            cwd: self.cwd.clone(),
            paths,
            floors,
            writes,
        });
    }

    fn push_floor_sub(&mut self, floor: Floor) {
        self.push(Vec::new(), Vec::new(), vec![floor], false);
    }

    /// A command with its words: wrappers taken off, special commands read,
    /// then the paths it names collected.
    fn run(&mut self, words: Vec<Word>, paths: Vec<PathUse>, mut floors: Vec<Floor>) {
        if self.depth > MAX_DEPTH {
            floors.push(Floor::new("too_deep", ""));
            self.push(words, paths, floors, false);
            return;
        }
        let Some(raw) = words.first().and_then(Word::lit).map(str::to_string) else {
            floors.push(Floor::new(
                "computed_name",
                words.first().map(Word::shown).unwrap_or_default(),
            ));
            self.push(words, paths, floors, false);
            return;
        };
        let name = program_name(&raw).to_string();
        let rest = |from: usize| -> Vec<Word> {
            words.get(from..).map(<[Word]>::to_vec).unwrap_or_default()
        };
        match name.as_str() {
            "sudo" | "doas" => {
                floors.push(Floor::new("privilege", name.clone()));
                let at = skip_options(
                    &words,
                    1,
                    &["-u", "-g", "-C", "-D", "-h", "-p", "-r", "-t", "-U", "-T"],
                );
                let shell = words[1..at.min(words.len())]
                    .iter()
                    .filter_map(Word::lit)
                    .any(|w| w == "-s" || w == "-i" || w == "--shell" || w == "--login");
                if shell {
                    floors.push(Floor::new("shell_stdin", name));
                }
                self.nest(rest(at), paths, floors, &words);
            }
            "env" => self.env(&words, paths, floors),
            "command" => {
                if words
                    .get(1)
                    .and_then(Word::lit)
                    .is_some_and(|w| w == "-v" || w == "-V")
                {
                    self.push(words, paths, floors, false);
                } else {
                    let at = skip_options(&words, 1, &[]);
                    self.nest(rest(at), paths, floors, &words);
                }
            }
            "builtin" | "nohup" => self.nest(rest(1), paths, floors, &words),
            "exec" => {
                let at = skip_options(&words, 1, &["-a"]);
                if at >= words.len() {
                    self.push(Vec::new(), paths, floors, false);
                } else {
                    self.nest(rest(at), paths, floors, &words);
                }
            }
            "time" => {
                let at = skip_options(&words, 1, &["-f", "-o"]);
                self.nest(rest(at), paths, floors, &words);
            }
            "nice" | "ionice" | "caffeinate" | "stdbuf" => {
                let at = skip_options(&words, 1, &["-n", "-c", "-t", "-w", "-i", "-o", "-e", "-p"]);
                self.nest(rest(at), paths, floors, &words);
            }
            "timeout" | "gtimeout" => {
                let at = skip_options(&words, 1, &["-s", "-k", "--signal", "--kill-after"]);
                // The duration, then the command.
                self.nest(rest(at + 1), paths, floors, &words);
            }
            "xargs" => self.xargs(&words, paths, floors),
            "watch" => self.watch(&words, paths, floors),
            "read" | "mapfile" | "readarray" | "getopts" | "printf" => {
                floors.extend(variable_targets(&name, &words));
                self.generic(&name, words, paths, floors);
            }
            "eval" => {
                floors.push(Floor::new("eval", ""));
                self.push(words, paths, floors, false);
            }
            "source" | "." => {
                floors.push(Floor::new("source", ""));
                self.generic(&name, words, paths, floors);
            }
            "alias"
                if words
                    .iter()
                    .skip(1)
                    .filter_map(Word::lit)
                    .any(|w| w.contains('=')) =>
            {
                floors.push(Floor::new("alias", ""));
                self.push(words, paths, floors, false);
            }
            "trap" | "enable" if words.len() > 1 => {
                floors.push(Floor::new(
                    if name == "trap" {
                        "trap"
                    } else {
                        "builtin_change"
                    },
                    "",
                ));
                self.push(words, paths, floors, false);
            }
            "cd" | "pushd" | "popd" => self.cd(&name, words, paths, floors),
            "find" => self.find(words, paths, floors),
            "git" => self.git(words, paths, floors),
            "sed" | "gsed" => {
                let in_place = words
                    .iter()
                    .filter_map(Word::lit)
                    .any(|w| w.starts_with("-i") || w.starts_with("--in-place"));
                if in_place {
                    // In place, only `s/.../.../` with g, p, I and digits.
                    if !sed_in_place_script_is_plain(&words) {
                        floors.push(Floor::new("sed_script", ""));
                    }
                } else if sed_runs_or_writes(&words) {
                    floors.push(Floor::new("sed_exec", ""));
                }
                let mut sub = self.collect(&name, words, paths, floors);
                sub.writes |= in_place;
                self.push(sub.words, sub.paths, sub.floors, sub.writes);
            }
            "awk" | "gawk" | "mawk" | "nawk" => {
                if awk_runs_or_writes(&words) {
                    floors.push(Floor::new("awk_exec", ""));
                }
                self.generic(&name, words, paths, floors);
            }
            "tar" | "gtar" | "bsdtar" => {
                let runs = words.iter().filter_map(Word::lit).any(|w| {
                    [
                        "--to-command",
                        "--checkpoint-action",
                        "--use-compress-program",
                        "--rsh-command",
                        "--info-script",
                        "--new-volume-script",
                    ]
                    .iter()
                    .any(|option| w.starts_with(option))
                        || w == "-I"
                        || w == "-F"
                });
                if runs {
                    floors.push(Floor::new("tar_exec", ""));
                }
                self.generic(&name, words, paths, floors);
            }
            "rsync" => {
                if words
                    .iter()
                    .filter_map(Word::lit)
                    .any(|w| w == "-e" || w.starts_with("--rsh") || w.starts_with("--rsync-path"))
                {
                    floors.push(Floor::new("rsync_exec", ""));
                }
                self.generic(&name, words, paths, floors);
            }
            shell if POSIX_SHELLS.contains(&shell) => self.shell(words, paths, floors),
            shell if OTHER_SHELLS.contains(&shell) => {
                floors.push(Floor::new("other_shell", shell.to_string()));
                self.push(words, paths, floors, false);
            }
            _ => self.generic(&name, words, paths, floors),
        }
    }

    /// The command a wrapper runs, judged as itself; a wrapper with no
    /// command left is judged as written.
    fn nest(&mut self, inner: Vec<Word>, paths: Vec<PathUse>, floors: Vec<Floor>, whole: &[Word]) {
        if inner.is_empty() {
            let name = whole
                .first()
                .and_then(Word::lit)
                .map(program_name)
                .unwrap_or_default()
                .to_string();
            self.generic(&name, whole.to_vec(), paths, floors);
            return;
        }
        self.depth += 1;
        self.run(inner, paths, floors);
        self.depth -= 1;
    }

    fn env(&mut self, words: &[Word], mut paths: Vec<PathUse>, mut floors: Vec<Floor>) {
        let mut i = 1;
        while let Some(word) = words.get(i) {
            let Some(text) = word.lit() else { break };
            match text {
                "-i" | "--ignore-environment" | "-0" | "--null" | "-v" | "--debug" | "-" => i += 1,
                "-u" | "--unset" => i += 2,
                "-C" | "--chdir" => {
                    if let Some(dir) = words.get(i + 1) {
                        paths.push(PathUse {
                            word: dir.clone(),
                            write: false,
                        });
                    }
                    // The command then runs in a folder named here.
                    floors.push(Floor::new("env_chdir", ""));
                    i += 2;
                }
                "--" => {
                    i += 1;
                    break;
                }
                _ if text.starts_with("-S") || text.starts_with("--split-string") => {
                    floors.push(Floor::new("env_split", ""));
                    i += 1;
                }
                _ if text.starts_with("--unset=") => i += 1,
                _ if text.starts_with("--chdir=") => {
                    floors.push(Floor::new("env_chdir", ""));
                    i += 1;
                }
                // An option env has but no rule reads: not understood.
                _ if text.starts_with('-') => {
                    floors.push(Floor::new("option_unknown", text));
                    i += 1;
                }
                _ => match text.split_once('=') {
                    Some((name, _)) if !name.is_empty() && !name.contains('/') => {
                        if dangerous_variable(name) {
                            floors.push(Floor::new("env_var", name));
                        }
                        i += 1;
                    }
                    _ => break,
                },
            }
        }
        // Assignments given as computed words are not known: `env $X cmd`.
        if words.get(i).is_some_and(|word| word.lit().is_none()) {
            floors.push(Floor::new("computed_name", words[i].shown()));
        }
        // With no command left, env is judged as written, options and all.
        self.nest(words[i.min(words.len())..].to_vec(), paths, floors, words);
    }

    fn xargs(&mut self, words: &[Word], mut paths: Vec<PathUse>, floors: Vec<Floor>) {
        const WITH_VALUE: &[&str] = &["-I", "-L", "-n", "-P", "-s", "-E", "-d", "-a"];
        let mut i = 1;
        while let Some(text) = words.get(i).and_then(Word::lit) {
            if text == "--" {
                i += 1;
                break;
            }
            if !text.starts_with('-') {
                break;
            }
            if text == "-a" || text == "--arg-file" {
                if let Some(file) = words.get(i + 1) {
                    paths.push(PathUse {
                        word: file.clone(),
                        write: false,
                    });
                }
            }
            i += if WITH_VALUE.contains(&text) { 2 } else { 1 };
        }
        let mut inner: Vec<Word> = words[i.min(words.len())..].to_vec();
        if inner.is_empty() {
            inner.push(Word::Lit("echo".to_string()));
        }
        // What xargs adds is read from its input: not known, so the command
        // it runs is never understood in full.
        inner.push(Word::unknown("{input}"));
        let mut floors = floors;
        floors.push(Floor::new("xargs_input", ""));
        self.nest(inner, paths, floors, &words[..1]);
    }

    fn watch(&mut self, words: &[Word], paths: Vec<PathUse>, mut floors: Vec<Floor>) {
        let at = skip_options(words, 1, &["-n", "--interval", "-d", "-q"]);
        let exec = words[1..at.min(words.len())]
            .iter()
            .filter_map(Word::lit)
            .any(|w| w == "-x" || w == "--exec");
        let inner = words[at.min(words.len())..].to_vec();
        if exec {
            self.nest(inner, paths, floors, &words[..1]);
            return;
        }
        // Without -x, watch hands its words to `sh -c`.
        if inner.iter().all(|word| word.lit().is_some()) && !inner.is_empty() {
            let script = inner.iter().map(Word::shown).collect::<Vec<_>>().join(" ");
            self.nested(&script, paths, floors);
        } else {
            floors.push(Floor::new("shell_dynamic", ""));
            self.push(words.to_vec(), paths, floors, false);
        }
    }

    fn shell(&mut self, words: Vec<Word>, paths: Vec<PathUse>, mut floors: Vec<Floor>) {
        let mut i = 1;
        let mut command = false;
        let mut stdin = false;
        while let Some(text) = words.get(i).and_then(Word::lit) {
            if text == "--" {
                i += 1;
                break;
            }
            if ["-o", "+o", "-O", "+O", "--rcfile", "--init-file"].contains(&text) {
                i += 2;
                continue;
            }
            if let Some(flags) = text.strip_prefix('-').or_else(|| text.strip_prefix('+')) {
                if !text.starts_with("--") {
                    command |= flags.contains('c');
                    stdin |= flags.contains('s') || flags.contains('i');
                }
                i += 1;
                continue;
            }
            break;
        }
        if command {
            match words.get(i) {
                Some(Word::Lit(script)) => {
                    let script = script.clone();
                    self.nested(&script, paths, floors);
                }
                Some(other) => {
                    floors.push(Floor::new("shell_dynamic", other.shown()));
                    self.push(words, paths, floors, false);
                }
                None => {
                    floors.push(Floor::new("shell_stdin", ""));
                    self.push(words, paths, floors, false);
                }
            }
            return;
        }
        if stdin || i >= words.len() {
            floors.push(Floor::new("shell_stdin", ""));
            self.push(words, paths, floors, false);
            return;
        }
        // A script file: run like a program of the project.
        let name = words[0]
            .lit()
            .map(program_name)
            .unwrap_or_default()
            .to_string();
        self.generic(&name, words, paths, floors);
    }

    /// A script given as text (`sh -c '...'`, `watch '...'`), read as a
    /// command line of its own, in the same folder.
    fn nested(&mut self, script: &str, paths: Vec<PathUse>, floors: Vec<Floor>) {
        if !paths.is_empty() || !floors.is_empty() {
            self.push(Vec::new(), paths, floors.clone(), false);
        }
        let mut inner = Walk {
            src: script,
            home: self.home.clone(),
            cwd: self.cwd.clone(),
            depth: self.depth + 1,
            out: Analysis::default(),
            loops: self.loops.clone(),
        };
        if inner.depth > MAX_DEPTH {
            self.push_floor_sub(Floor::new("too_deep", ""));
            return;
        }
        inner.script();
        for floor in inner.out.floors {
            self.push_floor_sub(floor);
        }
        for mut sub in inner.out.subs {
            // A wrapper's own reasons (sudo, a variable) hold for each
            // command of its script.
            sub.floors.extend(floors.iter().cloned());
            self.out.subs.push(sub);
        }
    }

    fn cd(&mut self, name: &str, words: Vec<Word>, paths: Vec<PathUse>, floors: Vec<Floor>) {
        let target = words
            .iter()
            .skip(1)
            .find(|word| word.lit().is_none_or(|w| !w.starts_with('-') || w == "-"))
            .cloned();
        let next = match (name, &target, &self.cwd) {
            ("popd", _, _) => None,
            (_, None, _) => Some(self.home.clone()),
            (_, Some(Word::Lit(dir)), Some(cwd)) if dir != "-" => {
                Some(absolute(dir, cwd, &self.home))
            }
            (_, Some(Word::Dyn(dynamic)), Some(cwd)) => dynamic
                .anchor
                .as_ref()
                .map(|anchor| absolute(anchor, cwd, &self.home)),
            _ => None,
        };
        self.generic(name, words, paths, floors);
        self.cwd = next;
    }

    fn find(&mut self, words: Vec<Word>, mut paths: Vec<PathUse>, floors: Vec<Floor>) {
        let mut i = 1;
        // The starting points, before the first expression.
        while let Some(word) = words.get(i) {
            let text = word.shown();
            if text.starts_with('-') || text == "(" || text == "!" {
                break;
            }
            paths.push(PathUse {
                word: word.clone(),
                write: false,
            });
            i += 1;
        }
        // A glob that looks like a primary may become one (`-e*` is
        // `-exec` once the disk has such a file): never resolved.
        for word in &words {
            if let Word::Glob(text) = word {
                if text.starts_with('-') {
                    paths.push(PathUse {
                        word: word.clone(),
                        write: false,
                    });
                }
            }
        }
        let mut inner_commands = Vec::new();
        while i < words.len() {
            let text = words[i].lit().unwrap_or_default();
            if matches!(text, "-exec" | "-execdir" | "-ok" | "-okdir") {
                let mut inner = Vec::new();
                i += 1;
                while let Some(word) = words.get(i) {
                    if matches!(word.lit(), Some(";" | "+")) {
                        break;
                    }
                    inner.push(if word.lit().is_some_and(|w| w.contains("{}")) {
                        Word::unknown(word.shown())
                    } else {
                        word.clone()
                    });
                    i += 1;
                }
                inner_commands.push(inner);
            } else if matches!(text, "-fprint" | "-fprint0" | "-fprintf" | "-fls") {
                if let Some(file) = words.get(i + 1) {
                    paths.push(PathUse {
                        word: file.clone(),
                        write: true,
                    });
                }
            }
            i += 1;
        }
        self.push(words, paths, floors.clone(), false);
        for inner in inner_commands {
            if inner.is_empty() {
                continue;
            }
            self.depth += 1;
            self.run(inner, Vec::new(), floors.clone());
            self.depth -= 1;
        }
    }

    fn git(&mut self, words: Vec<Word>, mut paths: Vec<PathUse>, mut floors: Vec<Floor>) {
        let mut i = 1;
        while let Some(word) = words.get(i) {
            let Some(text) = word.lit() else { break };
            match text {
                "-c" => {
                    floors.push(Floor::new(
                        "git_config",
                        words.get(i + 1).map(Word::shown).unwrap_or_default(),
                    ));
                    i += 2;
                }
                "-C" | "--git-dir" | "--work-tree" | "--namespace" | "--super-prefix" => {
                    if text != "--namespace" {
                        if let Some(dir) = words.get(i + 1) {
                            paths.push(PathUse {
                                word: dir.clone(),
                                write: false,
                            });
                        }
                    }
                    if text == "-C" {
                        floors.extend(self.cwd.is_none().then(|| Floor::new("unknown_folder", "")));
                    }
                    i += 2;
                }
                "--no-pager"
                | "-P"
                | "-p"
                | "--paginate"
                | "--no-optional-locks"
                | "--literal-pathspecs"
                | "--glob-pathspecs"
                | "--noglob-pathspecs"
                | "--icase-pathspecs"
                | "--no-replace-objects"
                | "--bare"
                | "--no-lazy-fetch"
                | "--no-advice" => i += 1,
                _ if text.starts_with("--config-env") => {
                    floors.push(Floor::new("git_config", text));
                    i += 1;
                }
                _ if text.starts_with("--exec-path=") => {
                    floors.push(Floor::new("git_exec_path", ""));
                    i += 1;
                }
                _ if text.starts_with("--git-dir=") || text.starts_with("--work-tree=") => {
                    if let Some((_, dir)) = text.split_once('=') {
                        paths.push(PathUse {
                            word: Word::Lit(dir.to_string()),
                            write: false,
                        });
                    }
                    i += 1;
                }
                _ if text.starts_with("--namespace=") || text.starts_with("--attr-source=") => {
                    i += 1
                }
                _ => break,
            }
        }
        // The rules see `git <subcommand> ...`, the global options taken
        // off (their paths and their danger are kept above).
        let mut subject = vec![words[0].clone()];
        subject.extend(words[i.min(words.len())..].iter().cloned());
        // `git -C dir status` runs in `dir`.
        if let Some(at) = words[..i.min(words.len())]
            .iter()
            .position(|word| word.lit() == Some("-C"))
        {
            let saved = self.cwd.clone();
            self.cwd = match (words.get(at + 1), &self.cwd) {
                (Some(Word::Lit(dir)), Some(cwd)) => Some(absolute(dir, cwd, &self.home)),
                _ => None,
            };
            self.generic("git", subject, paths, floors);
            self.cwd = saved;
            return;
        }
        self.generic("git", subject, paths, floors);
    }

    /// A command with no special reading: its paths collected.
    fn generic(&mut self, name: &str, words: Vec<Word>, paths: Vec<PathUse>, floors: Vec<Floor>) {
        let sub = self.collect(name, words, paths, floors);
        self.push(sub.words, sub.paths, sub.floors, sub.writes);
    }

    fn collect(
        &self,
        name: &str,
        mut words: Vec<Word>,
        mut paths: Vec<PathUse>,
        floors: Vec<Floor>,
    ) -> Sub {
        let writes = WRITERS.contains(&name)
            || (name == "git"
                && words
                    .get(1)
                    .and_then(Word::lit)
                    .is_none_or(|sub| !GIT_READING.contains(&sub)));
        // `ln -s target link`: a relative target is read from the link's
        // folder, whenever the link is used.
        let link_folder = (name == "ln").then(|| {
            let operands: Vec<&Word> = words
                .iter()
                .skip(1)
                .filter(|word| !word.shown().starts_with('-'))
                .collect();
            match operands.as_slice() {
                [_, link] => {
                    let link = link.shown();
                    if link.ends_with('/') {
                        link.trim_end_matches('/').to_string()
                    } else {
                        link.rsplit_once('/')
                            .map_or_else(|| ".".to_string(), |(dir, _)| dir.to_string())
                    }
                }
                _ => ".".to_string(),
            }
        });
        // A program named by its path: `./build.sh`, `bin/x`, `/opt/y/z`.
        if let Some(raw) = words.first().and_then(Word::lit).map(str::to_string) {
            if raw.contains('/') && program_name(&raw) == raw {
                paths.push(PathUse {
                    word: Word::Lit(raw.clone()),
                    write: false,
                });
                if !(raw.starts_with('/') || raw.starts_with('.') || raw.starts_with('~')) {
                    words[0] = Word::Lit(format!("./{raw}"));
                }
            } else if program_name(&raw) != raw {
                words[0] = Word::Lit(program_name(&raw).to_string());
            }
        }
        if !NO_PATHS.contains(&name) {
            let in_place_sed = matches!(name, "sed" | "gsed")
                && words
                    .iter()
                    .filter_map(Word::lit)
                    .any(|w| w.starts_with("-i") || w.starts_with("--in-place"));
            let path_command = PATH_COMMANDS.contains(&name) || in_place_sed;
            // `grep PATTERN file`, `sed SCRIPT file`, `jq FILTER file`: the
            // first operand is a pattern, unless `-e` or `-f` gave it.
            let pattern_given = words.iter().filter_map(Word::lit).any(|w| {
                matches!(w, "-e" | "-f" | "--regexp" | "--expression" | "--file")
                    || w.starts_with("--regexp=")
                    || w.starts_with("--expression=")
            });
            let pattern_first = PATTERN_FIRST.contains(&name) && !pattern_given;
            // `ln -s target link`: a relative target is read from the link's
            // folder, when the link is used; creating it reads nothing.
            let symbolic = name == "ln"
                && words
                    .iter()
                    .filter_map(Word::lit)
                    .any(|w| w.starts_with('-') && !w.starts_with("--") && w.contains('s'));
            let mut operands = 0usize;
            let mut after_dashes = false;
            for word in words.iter().skip(1) {
                match word {
                    Word::Lit(text) => {
                        if !after_dashes && text == "--" {
                            after_dashes = true;
                            continue;
                        }
                        if !after_dashes && text.starts_with('-') && text.len() > 1 {
                            if let Some((_, value)) = text.split_once('=') {
                                if looks_like_path(value) {
                                    paths.push(PathUse {
                                        word: Word::Lit(value.to_string()),
                                        write: writes,
                                    });
                                }
                            }
                            continue;
                        }
                        operands += 1;
                        // `chmod 755 x`, `chown me x`: the first operand is
                        // a mode or an owner. `dd if=x of=y`: the values.
                        if operands == 1
                            && (pattern_first || matches!(name, "chmod" | "chown" | "chgrp"))
                        {
                            continue;
                        }
                        if operands == 1
                            && symbolic
                            && !(text.starts_with('/') || text.starts_with('~'))
                        {
                            let folder = link_folder.clone().unwrap_or_else(|| ".".to_string());
                            paths.push(PathUse {
                                word: Word::Lit(format!("{folder}/{text}")),
                                write: false,
                            });
                            continue;
                        }
                        if name == "dd" {
                            if let Some((key, value)) = text.split_once('=') {
                                if key == "if" || key == "of" {
                                    paths.push(PathUse {
                                        word: Word::Lit(value.to_string()),
                                        write: key == "of",
                                    });
                                }
                            }
                            continue;
                        }
                        if path_command || looks_like_path(text) {
                            paths.push(PathUse {
                                word: word.clone(),
                                write: writes,
                            });
                        }
                    }
                    Word::Glob(text) => {
                        if !after_dashes && text.starts_with('-') {
                            continue;
                        }
                        operands += 1;
                        if operands == 1 && pattern_first {
                            continue;
                        }
                        // A glob names paths no one resolved.
                        paths.push(PathUse {
                            word: word.clone(),
                            write: writes,
                        });
                    }
                    Word::Dyn(dynamic) => {
                        operands += 1;
                        if operands == 1 && pattern_first {
                            continue;
                        }
                        if path_command || dynamic.slash || dynamic.anchor.is_some() {
                            paths.push(PathUse {
                                word: word.clone(),
                                write: writes,
                            });
                        }
                    }
                }
            }
        }
        Sub {
            words,
            cwd: self.cwd.clone(),
            paths,
            floors,
            writes,
        }
    }
}

// ---------------------------------------------------------------------------
// Small readers
// ---------------------------------------------------------------------------

/// Whether an unquoted word holds a wildcard the shell expands (`*`, `?`,
/// `[`), not escaped.
fn has_wildcard(text: &str) -> bool {
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                chars.next();
            }
            '*' | '?' | '[' => return true,
            _ => {}
        }
    }
    false
}

/// A bare word's escapes: `\;` is `;`, `\ ` a space.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                if next != '\n' {
                    out.push(next);
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// A double-quoted string's escapes: only `\"`, `\\`, `` \` ``, `\$` and a
/// new line lose their backslash.
fn unescape_double(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.peek() {
                Some('"' | '\\' | '`' | '$') => {
                    if let Some(next) = chars.next() {
                        out.push(next);
                    }
                }
                Some('\n') => {
                    chars.next();
                }
                _ => out.push(c),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// A `$'...'` string, when its escapes are the plain ones; any other
/// escape (`\x72`, `\0`, `\u`) leaves it computed.
fn ansi_c(text: &str) -> Option<String> {
    let inner = text.strip_prefix("$'")?.strip_suffix('\'')?;
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        out.push(match chars.next()? {
            'n' => '\n',
            't' => '\t',
            '\\' => '\\',
            '\'' => '\'',
            '"' => '"',
            ' ' => ' ',
            _ => return None,
        });
    }
    Some(out)
}

/// The variables a builtin writes (`read NAME`, `mapfile NAME`, `getopts
/// spec NAME`, `printf -v NAME`): a dangerous or computed one is a floor,
/// and so is `mapfile -C`, which runs a command.
fn variable_targets(name: &str, words: &[Word]) -> Vec<Floor> {
    let mut floors = Vec::new();
    let mut targets: Vec<&Word> = Vec::new();
    let valued: &str = match name {
        "read" => "adinNptu",
        "mapfile" | "readarray" => "dnOsuCc",
        "printf" => "v",
        _ => "",
    };
    let mut i = 1;
    let mut operands: Vec<&Word> = Vec::new();
    let mut options_done = false;
    while let Some(word) = words.get(i) {
        i += 1;
        let text = word.shown();
        if options_done || !text.starts_with('-') || text == "-" || !matches!(word, Word::Lit(_)) {
            if name == "printf" {
                break;
            }
            operands.push(word);
            continue;
        }
        if text == "--" {
            options_done = true;
            continue;
        }
        for (at, c) in text.chars().skip(1).enumerate() {
            if (name == "mapfile" || name == "readarray") && c == 'C' {
                floors.push(Floor::new("variable_callback", text));
            }
            if valued.contains(c) {
                let attached = &text[at + 2..];
                let value = if attached.is_empty() {
                    i += 1;
                    words.get(i - 1)
                } else {
                    None
                };
                if c == 'a' && name == "read" || c == 'v' && name == "printf" {
                    match value {
                        Some(word) => targets.push(word),
                        None if !attached.is_empty() && dangerous_variable(attached) => {
                            floors.push(Floor::new("env_var", attached));
                        }
                        None => {}
                    }
                }
                break;
            }
        }
    }
    match name {
        "read" => targets.extend(operands),
        "mapfile" | "readarray" => targets.extend(operands.first().copied()),
        "getopts" => targets.extend(operands.get(1).copied()),
        _ => {}
    }
    for target in targets {
        match target {
            Word::Lit(variable) if dangerous_variable(variable) => {
                floors.push(Floor::new("env_var", variable.clone()));
            }
            Word::Lit(_) => {}
            other => floors.push(Floor::new("computed_variable", other.shown())),
        }
    }
    floors
}

/// The variable a plain expansion names: `$X` and `${X}`, not `${X:-y}`.
fn plain_variable(text: &str) -> Option<&str> {
    let name = text
        .strip_prefix("${")
        .and_then(|rest| rest.strip_suffix('}'))
        .or_else(|| text.strip_prefix('$'))?;
    (!name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .then_some(name)
}

fn anchor_of(variable: &str, rest: &str) -> Option<String> {
    match variable {
        "HOME" => Some(format!("~{rest}")),
        "PWD" => Some(format!(".{rest}")),
        _ => None,
    }
}

/// The operands of `sed` or `awk` that hold its script: the `-e` and
/// `--expression` values, or the first operand. `None` when the script is
/// read from a file or computed.
fn scripts(words: &[Word], expression_flags: &[&str], file_flags: &[&str]) -> Option<Vec<String>> {
    let mut scripts = Vec::new();
    let mut operands = Vec::new();
    let mut i = 1;
    while let Some(word) = words.get(i) {
        let text = word.shown();
        if expression_flags.contains(&text) {
            scripts.push(words.get(i + 1)?.lit()?.to_string());
            i += 2;
            continue;
        }
        if let Some(value) = expression_flags
            .iter()
            .filter(|flag| flag.starts_with("--"))
            .find_map(|flag| text.strip_prefix(&format!("{flag}=")))
        {
            scripts.push(value.to_string());
            i += 1;
            continue;
        }
        if file_flags
            .iter()
            .any(|flag| text == *flag || text.starts_with(&format!("{flag}=")))
        {
            return None;
        }
        if !text.starts_with('-') || text == "-" {
            operands.push(word.clone());
        } else if text == "-v" {
            // awk's `-v name=value`.
            i += 1;
        }
        i += 1;
    }
    if scripts.is_empty() {
        scripts.push(operands.first()?.lit()?.to_string());
    }
    Some(scripts)
}

/// The scripts of `sed -i` and the words after them, read the way BSD and
/// GNU agree: a separate `-i` takes an empty or dotted suffix after it.
/// `None` when a script is read from a file or computed.
fn sed_in_place_scripts(words: &[Word]) -> Option<Vec<String>> {
    let mut scripts = Vec::new();
    let mut operands = Vec::new();
    let mut i = 1;
    while let Some(word) = words.get(i) {
        i += 1;
        let text = word.lit()?;
        match text {
            "-i" => {
                if words
                    .get(i)
                    .and_then(Word::lit)
                    .is_some_and(|next| next.is_empty() || next.starts_with('.'))
                {
                    i += 1;
                }
            }
            "-e" | "--expression" => {
                scripts.push(words.get(i)?.lit()?.to_string());
                i += 1;
            }
            "-f" | "--file" => return None,
            _ if text.starts_with("--expression=") => {
                scripts.push(text["--expression=".len()..].to_string())
            }
            _ if text.starts_with('-') && text.len() > 1 => {}
            _ => operands.push(text.to_string()),
        }
    }
    if scripts.is_empty() {
        scripts.push(operands.first()?.clone());
    }
    Some(scripts)
}

/// Whether every script of `sed -i` is only substitutions, `s` with any
/// one punctuation delimiter, flags among g, p, I and digits, joined by
/// `;` or new lines.
fn sed_in_place_script_is_plain(words: &[Word]) -> bool {
    let Some(scripts) = sed_in_place_scripts(words) else {
        return false;
    };
    scripts.iter().all(|script| {
        let chars: Vec<char> = script.chars().collect();
        let mut i = 0;
        let mut commands = 0;
        loop {
            while i < chars.len() && matches!(chars[i], ' ' | '\t' | ';' | '\n') {
                i += 1;
            }
            if i >= chars.len() {
                return commands > 0;
            }
            if chars[i] != 's' {
                return false;
            }
            let Some(&delimiter) = chars.get(i + 1) else {
                return false;
            };
            if delimiter.is_alphanumeric() || delimiter.is_whitespace() || delimiter == '\\' {
                return false;
            }
            let mut j = i + 2;
            for _ in 0..2 {
                while j < chars.len() && chars[j] != delimiter {
                    if chars[j] == '\n' {
                        return false;
                    }
                    j += if chars[j] == '\\' { 2 } else { 1 };
                }
                if j >= chars.len() {
                    return false;
                }
                j += 1;
            }
            while j < chars.len()
                && (matches!(chars[j], 'g' | 'p' | 'I') || chars[j].is_ascii_digit())
            {
                j += 1;
            }
            if j < chars.len() && !matches!(chars[j], ';' | '\n' | ' ' | '\t') {
                return false;
            }
            commands += 1;
            i = j;
        }
    })
}

/// Whether a sed script runs a command (`e`, an `s///e`) or writes a file
/// (`w`, `W`, an `s///w`). A script not known now counts as one that does.
fn sed_runs_or_writes(words: &[Word]) -> bool {
    let Some(scripts) = scripts(words, &["-e", "--expression"], &["-f", "--file"]) else {
        return true;
    };
    scripts
        .iter()
        .any(|script| sed_script_runs_or_writes(script))
}

fn sed_script_runs_or_writes(script: &str) -> bool {
    let chars: Vec<char> = script.chars().collect();
    let mut i = 0;
    // At the start of a command (after `;`, a new line, `{` or `}`), past
    // its address.
    let mut at_command = true;
    while i < chars.len() {
        let c = chars[i];
        if at_command {
            match c {
                ' ' | '\t' | ';' | '\n' | '{' | '}' | '!' | ',' | '$' | '0'..='9' | '~' => {
                    i += 1;
                    continue;
                }
                '/' | '\\' => {
                    // A regex address: skip to its closing delimiter.
                    let delimiter = if c == '\\' {
                        chars.get(i + 1).copied().unwrap_or('/')
                    } else {
                        '/'
                    };
                    i += if c == '\\' { 2 } else { 1 };
                    while i < chars.len() && chars[i] != delimiter {
                        i += if chars[i] == '\\' { 2 } else { 1 };
                    }
                    i += 1;
                    continue;
                }
                'e' | 'w' | 'W' => return true,
                's' | 'y' => {
                    let Some(&delimiter) = chars.get(i + 1) else {
                        return false;
                    };
                    let mut j = i + 2;
                    for _ in 0..2 {
                        while j < chars.len() && chars[j] != delimiter {
                            j += if chars[j] == '\\' { 2 } else { 1 };
                        }
                        j += 1;
                    }
                    let mut k = j;
                    while k < chars.len() && chars[k].is_ascii_alphanumeric() {
                        if c == 's' && matches!(chars[k], 'e' | 'w' | 'W') {
                            return true;
                        }
                        k += 1;
                    }
                    i = k;
                    at_command = false;
                    continue;
                }
                _ => {
                    at_command = false;
                }
            }
        }
        if matches!(c, ';' | '\n' | '}') {
            at_command = true;
        }
        i += 1;
    }
    false
}

/// Whether an awk program runs a command or writes a file (`system`, a
/// pipe, `getline` from a command, `print > file`).
fn awk_runs_or_writes(words: &[Word]) -> bool {
    let Some(programs) = scripts(words, &[], &["-f", "--file"]) else {
        return true;
    };
    programs.iter().any(|program| {
        let without_or = program.replace("||", "");
        program.contains("system")
            || without_or.contains('|')
            || program.contains("getline")
            || regex_print_redirect(program)
    })
}

/// `print ... > file` or `printf ... >> file`: a `>` after a print,
/// before the statement ends.
fn regex_print_redirect(program: &str) -> bool {
    program.match_indices("print").any(|(at, _)| {
        program[at..]
            .chars()
            .take_while(|c| !matches!(c, ';' | '}' | '\n'))
            .any(|c| c == '>')
    })
}
