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

use super::paths::absolute;
use super::shell_readers::{
    anchor_of, ansi_c, awk_program_is_plain, has_wildcard, plain_variable, sed_scripts_are_plain,
    set_is_plain, unescape, unescape_double, variable_targets,
};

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
    /// The words as bash will run them (wrappers taken off, global options
    /// and program paths kept as written): what the differential oracle
    /// compares with what bash runs.
    pub argv: Vec<Word>,
    /// Inside `for NAME in GLOB`, the loop's variable and its glob: a word
    /// `"$NAME"` of this command stands for one of the names the glob
    /// gives, so the command is judged once per name (`decide::unroll`).
    pub binding: Option<(String, String)>,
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

/// The word a process substitution becomes: a descriptor's path (bash 3.2
/// starts at 63).
pub const PROCESS_SUBSTITUTION: &str = "/dev/fd/63";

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
    /// Words tree-sitter keeps after the target (`cmd < in x`): bash gives
    /// them to the command as arguments, by their place in the line.
    extra: Vec<(usize, Word)>,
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
        // Understood only within the positive grammar.
        for outside in super::grammar::check(self.src, root) {
            self.out
                .floors
                .push(Floor::new(outside.code, outside.detail));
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
                    self.push(Vec::new(), Vec::new(), floors);
                }
                self.assignments(&assignments);
                // `export NAME=value`: a command the rules judge, never a
                // line allowed for want of one.
                if self.text(node).starts_with("export") {
                    let mut words = vec![Word::Lit("export".to_string())];
                    for child in Self::named_children(node) {
                        let shown = self.text(child);
                        words.push(match child.kind() {
                            "variable_name" => Word::Lit(shown.to_string()),
                            "variable_assignment" => {
                                let name = child
                                    .child_by_field_name("name")
                                    .map(|name| self.text(name).to_string())
                                    .unwrap_or_default();
                                match child
                                    .child_by_field_name("value")
                                    .map(|value| self.word(value))
                                {
                                    None => Word::Lit(format!("{name}=")),
                                    Some(Word::Lit(value)) => Word::Lit(format!("{name}={value}")),
                                    Some(_) => Word::unknown(shown),
                                }
                            }
                            _ => Word::unknown(shown),
                        });
                    }
                    self.generic("export", words, Vec::new(), Vec::new());
                }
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
            // `$(<file)`, `` `<file` ``: bash reads the file and gives its
            // content (lot C3.5): a redirection with no command is a read.
            "file_redirect" | "herestring_redirect" => {
                let mut redirects = Vec::new();
                self.redirect(node, &mut redirects);
                self.redirects_alone(redirects);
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
                (!assigned
                    && !matches!(word, Word::Dyn(_))
                    && super::grammar::shell_may_assign(variable))
                .then(|| (variable.clone(), word))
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
            // A variable of this shell: lower case and no bash variable, or
            // one of the environment list with a plain value.
            let value = node
                .child_by_field_name("value")
                .map(|value| self.text(value))
                .unwrap_or_default();
            if !super::grammar::shell_may_assign(name)
                && !super::grammar::environment_allows_value(name, value)
            {
                floors.push(Floor::new("env_var", name));
            }
        }
        if !floors.is_empty() {
            self.push(Vec::new(), Vec::new(), floors);
        }
    }

    fn redirect(&mut self, node: Node, out: &mut Vec<Redirect>) {
        match node.kind() {
            "file_redirect" => {
                let mut operator = "";
                let mut at = 0;
                let mut cursor = node.walk();
                for child in node.children(&mut cursor) {
                    if !child.is_named() {
                        operator = child.kind();
                        at = child.start_byte();
                    }
                }
                // `<>` (read and write): tree-sitter-bash has no such
                // operator; it keeps the `>` as this redirection and the `<`
                // as a parse error beside it. The file is read too (lot C3.5).
                let read_write =
                    operator == ">" && at > 0 && self.src.as_bytes().get(at - 1) == Some(&b'<');
                let destinations = Self::field(node, "destination");
                let mut extra = Vec::new();
                for destination in destinations.iter().skip(1) {
                    self.harvest(*destination);
                    extra.push((destination.start_byte(), self.word(*destination)));
                }
                if let Some(destination) = destinations.first() {
                    self.harvest(*destination);
                    let word = self.word(*destination);
                    // `>&2`, `2>&1`, `<&-`: a descriptor, not a file.
                    let duplicate = matches!(operator, ">&" | "<&" | ">&-" | "<&-")
                        && word.lit().is_some_and(|text| {
                            text == "-" || text.chars().all(|c| c.is_ascii_digit())
                        });
                    if read_write {
                        out.push(Redirect {
                            word: word.clone(),
                            write: false,
                            extra: Vec::new(),
                        });
                    }
                    out.push(Redirect {
                        word: if duplicate {
                            Word::Lit("/dev/null".to_string())
                        } else {
                            word
                        },
                        write: !duplicate && operator != "<",
                        extra,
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
        // Words after a target with no command to give them to: not read.
        let floors = if redirects.iter().any(|redirect| !redirect.extra.is_empty()) {
            vec![Floor::new("unparsed", "")]
        } else {
            Vec::new()
        };
        let paths = redirects
            .into_iter()
            .map(|redirect| PathUse {
                word: redirect.word,
                write: redirect.write,
            })
            .collect();
        self.push(Vec::new(), paths, floors);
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
        // The arguments, and the words tree-sitter keeps inside a
        // redirection after its target, in the order of the line.
        let mut arguments = Vec::new();
        for argument in Self::field(node, "argument") {
            self.harvest(argument);
            arguments.push((argument.start_byte(), self.word(argument)));
        }
        for redirect in &mut redirects {
            arguments.append(&mut redirect.extra);
        }
        arguments.sort_by_key(|(at, _)| *at);
        words.extend(arguments.into_iter().map(|(_, word)| word));
        let mut floors = Vec::new();
        for assignment in &assigned {
            if let Some(value) = assignment.child_by_field_name("value") {
                self.harvest(value);
            }
            let name = assignment
                .child_by_field_name("name")
                .map(|name| self.text(name))
                .unwrap_or_default();
            // In a command's environment: only the environment list, with
            // a plain value.
            let value = assignment
                .child_by_field_name("value")
                .map(|value| self.text(value))
                .unwrap_or_default();
            if !super::grammar::environment_allows_value(name, value) {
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
                self.push(Vec::new(), paths, floors);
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
                // `~` unquoted at the start of a word: bash gives the home
                // folder there (a quoted one stays as written).
                if let Some(rest) = text.strip_prefix('~') {
                    return Word::Lit(format!("{}{}", self.home.display(), unescape(rest)));
                }
                Word::Lit(unescape(text))
            }
            "number" if Self::named_children(node).is_empty() => Word::Lit(text.to_string()),
            // `<(cmd)`, `>(cmd)`: bash gives the command a descriptor's
            // path, `/dev/fd/63` and down; the command inside is judged on
            // its own (`harvest`).
            "process_substitution" => Word::Lit(PROCESS_SUBSTITUTION.to_string()),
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
                        // A glob: one name per run of the body, given when
                        // the command is judged on disk.
                        if let Word::Glob(glob) = word {
                            return Word::Dyn(Dynamic {
                                source: text.to_string(),
                                slash: glob.contains('/'),
                                anchor: None,
                            });
                        }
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

    fn push(&mut self, words: Vec<Word>, paths: Vec<PathUse>, mut floors: Vec<Floor>) {
        if self.cwd.is_none() && !words.is_empty() {
            floors.push(Floor::new("unknown_folder", ""));
        }
        self.out.subs.push(Sub {
            argv: words.clone(),
            words,
            cwd: self.cwd.clone(),
            paths,
            floors,
            binding: self.binding(),
        });
    }

    fn push_floor_sub(&mut self, floor: Floor) {
        self.push(Vec::new(), Vec::new(), vec![floor]);
    }

    /// A command with its words: wrappers taken off, special commands read,
    /// then the paths it names collected.
    fn run(&mut self, words: Vec<Word>, paths: Vec<PathUse>, mut floors: Vec<Floor>) {
        if self.depth > MAX_DEPTH {
            floors.push(Floor::new("too_deep", ""));
            self.push(words, paths, floors);
            return;
        }
        let Some(raw) = words.first().and_then(Word::lit).map(str::to_string) else {
            floors.push(Floor::new(
                "computed_name",
                words.first().map(Word::shown).unwrap_or_default(),
            ));
            self.push(words, paths, floors);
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
                    self.push(words, paths, floors);
                } else {
                    let at = skip_options(&words, 1, &[]);
                    self.nest(rest(at), paths, floors, &words);
                }
            }
            "builtin" | "nohup" => self.nest(rest(1), paths, floors, &words),
            "exec" => {
                let at = skip_options(&words, 1, &["-a"]);
                // `-a`, `-l`, `-c`: another name, a login shell, an emptied
                // environment for what it runs (before the trust, past the
                // shims and the guarded PATH).
                if at > 1 {
                    floors.push(Floor::new("exec_options", ""));
                }
                if at >= words.len() {
                    self.push(Vec::new(), paths, floors);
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
                self.push(words, paths, floors);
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
                self.push(words, paths, floors);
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
                self.push(words, paths, floors);
            }
            "cd" | "pushd" | "popd" => self.cd(&name, words, paths, floors),
            "find" => self.find(words, paths, floors),
            "git" => self.git(words, paths, floors),
            "sed" | "gsed" => {
                // Its scripts, read by a positive grammar: `s` with its
                // delimiters and bracket classes, `p`, `d`, `=`, addresses.
                if !sed_scripts_are_plain(&words) {
                    floors.push(Floor::new("sed_script", ""));
                }
                self.generic(&name, words, paths, floors);
            }
            "awk" | "gawk" | "mawk" | "nawk" => {
                // Its program, read by a tokenizer that knows strings and
                // regexes: no redirection, pipe, getline, system, close,
                // ARGV or ENVIRON.
                if !awk_program_is_plain(&words) {
                    floors.push(Floor::new("awk_program", ""));
                }
                self.generic(&name, words, paths, floors);
            }
            "set" => {
                if !set_is_plain(&words) {
                    floors.push(Floor::new("set_option", ""));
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
            shell if POSIX_SHELLS.contains(&shell) => {
                // Before the trust a shell starts through Sub Rosa's shims,
                // which run the PATH guard again after its start-up files
                // (lot C3.2, seventh pass): one named by its path would read
                // them unguarded. (`busybox sh` is read as a script named
                // `sh`, a file of the folder, which asks already.)
                if raw.contains('/') {
                    floors.push(Floor::new("shell_by_path", raw.clone()));
                }
                self.shell(words, paths, floors);
            }
            shell if OTHER_SHELLS.contains(&shell) => {
                floors.push(Floor::new("other_shell", shell.to_string()));
                self.push(words, paths, floors);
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
                "-0" | "--null" | "-v" | "--debug" => i += 1,
                // An emptied or thinned environment: the command is then
                // found in another `PATH` (env's default) than the run's.
                "-i" | "--ignore-environment" | "-" | "-u" | "--unset" => {
                    floors.push(Floor::new("env_split", text));
                    i += if matches!(text, "-u" | "--unset") {
                        2
                    } else {
                        1
                    };
                }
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
                _ if text.starts_with("--unset=") => {
                    floors.push(Floor::new("env_split", text));
                    i += 1;
                }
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
                    Some((name, value)) if !name.is_empty() && !name.contains('/') => {
                        if !super::grammar::environment_allows_value(name, value) {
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
            self.push(words.to_vec(), paths, floors);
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
                // A start-up file named on the line is run before anything
                // the guard could do (lot C3.2, seventh pass).
                if text.starts_with("--") {
                    let file = words.get(i + 1).map(Word::shown).unwrap_or_default();
                    floors.push(Floor::new("shell_rcfile", file));
                }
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
                    self.push(words, paths, floors);
                }
                None => {
                    floors.push(Floor::new("shell_stdin", ""));
                    self.push(words, paths, floors);
                }
            }
            return;
        }
        if stdin || i >= words.len() {
            floors.push(Floor::new("shell_stdin", ""));
            self.push(words, paths, floors);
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
            self.push(Vec::new(), paths, floors.clone());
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
        // The starting points, before the first expression (their roles
        // are read by the schema).
        while let Some(word) = words.get(i) {
            let text = word.shown();
            if text.starts_with('-') || text == "(" || text == "!" {
                break;
            }
            i += 1;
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
        self.push(words, paths, floors.clone());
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
                // Where git finds its repository, its work tree or its
                // refs: a folder named here is a repository under any name,
                // and git runs what its configuration names. Always asked.
                "--git-dir" | "--work-tree" | "--namespace" | "--super-prefix" => {
                    floors.push(Floor::new("git_location", text));
                    i += 2;
                }
                // `--bare` takes the folder the command runs in for the
                // repository: a folder under any name, named explicitly.
                "--bare" => {
                    floors.push(Floor::new("git_location", text));
                    i += 1;
                }
                // `-C dir`: git looks for a repository from `dir` as from
                // the folder a command runs in. The runtime's environment
                // forbids a bare repository found that way
                // (`code::git_env`), and a `.git` in `dir` is protected by
                // the rules: judged as a folder read.
                "-C" => {
                    if let Some(dir) = words.get(i + 1) {
                        paths.push(PathUse {
                            word: dir.clone(),
                            write: false,
                        });
                    }
                    floors.extend(self.cwd.is_none().then(|| Floor::new("unknown_folder", "")));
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
                _ if [
                    "--git-dir=",
                    "--work-tree=",
                    "--namespace=",
                    "--super-prefix=",
                ]
                .iter()
                .any(|option| text.starts_with(option)) =>
                {
                    floors.push(Floor::new("git_location", text));
                    i += 1;
                }
                // Where git reads attributes from: they name filters and
                // drivers, which are programs.
                _ if text.starts_with("--attr-source=") => {
                    floors.push(Floor::new("git_config", text));
                    i += 1;
                }
                "--attr-source" => {
                    floors.push(Floor::new("git_config", text));
                    i += 2;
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
            if let Some(last) = self.out.subs.last_mut() {
                last.argv = words;
            }
            return;
        }
        self.generic("git", subject, paths, floors);
        if let Some(last) = self.out.subs.last_mut() {
            last.argv = words;
        }
    }

    /// A command with no special reading: its paths collected.
    fn generic(&mut self, name: &str, words: Vec<Word>, paths: Vec<PathUse>, floors: Vec<Floor>) {
        let mut sub = self.collect(name, words, paths, floors);
        if self.cwd.is_none() && !sub.words.is_empty() {
            sub.floors.push(Floor::new("unknown_folder", ""));
        }
        self.out.subs.push(sub);
    }

    /// A command's words and the paths the shell itself gives it (its
    /// redirections, a program named by its path). What its operands and
    /// option values are is read in one place, `schema::read`.
    fn collect(
        &self,
        _name: &str,
        mut words: Vec<Word>,
        mut paths: Vec<PathUse>,
        floors: Vec<Floor>,
    ) -> Sub {
        let argv = words.clone();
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
        Sub {
            argv,
            words,
            cwd: self.cwd.clone(),
            paths,
            floors,
            binding: self.binding(),
        }
    }

    /// The innermost loop over a glob, when there is one.
    fn binding(&self) -> Option<(String, String)> {
        match self.loops.last() {
            Some((name, Word::Glob(glob))) => Some((name.clone(), glob.clone())),
            _ => None,
        }
    }
}
