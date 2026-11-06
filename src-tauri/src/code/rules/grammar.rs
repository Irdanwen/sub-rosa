//! What a command line may be made of to be understood at all (ADR-0126,
//! third addendum): a **positive grammar** of the tree tree-sitter-bash
//! builds. A closed list of node kinds is accepted; any other node, and
//! any byte of the line no accepted leaf covers, makes the line asked
//! about, with the reason named. Nothing here looks for danger: what is not
//! described is not understood.
//!
//! Accepted: simple commands, lists, pipelines, subshells and `{ }`,
//! negation, `if` and `while` (their commands are judged), `for NAME in
//! WORDS` with a lower-case name no bash variable uses, redirections,
//! here-documents whose body is literal (a quoted delimiter, or a body with
//! no `$`, backquote or backslash), here-strings, single- and
//! double-quoted strings whose content holds no `$` or backquote the
//! parser did not read as a node, `$name` and `${name}` without operator,
//! `$( )` and `<( )` (their commands are judged), `$'...'` with plain
//! escapes, `[ ... ]` (not `[[ ]]`), comments, and `export` of the
//! variables the environment list names.
//!
//! Refused, by name: arithmetic in every form (`(( ))`, `$(( ))`, `$[ ]`,
//! `for (( ))`), `[[ ]]`, `${...}` with an operator or an index, array
//! subscripts and arrays, `declare`, `typeset`, `local`, `readonly`, `let`,
//! `case`, `select`, functions, `unset`, brace and extended globs, `$"..."`,
//! an error node, and any node this list does not know.

use serde::Serialize;
use tree_sitter::Node;

/// Why a line falls outside the grammar.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Outside {
    pub code: &'static str,
    pub detail: String,
}

fn outside(code: &'static str, detail: impl Into<String>) -> Outside {
    Outside {
        code,
        detail: detail.into(),
    }
}

/// Variables a command may be given in its environment (`X=1 cmd`,
/// `export X=1`, `env X=1 cmd`): each changes how a program reports or
/// formats, never which program runs, where it looks for code or
/// configuration, or what file it touches.
pub const ENVIRONMENT: &[&str] = &[
    // A mode flag read by test runners and package scripts to turn off
    // interactivity and colours.
    "CI",
    // Selects a build profile name in Node scripts; no path.
    "NODE_ENV",
    // Rust's logging filter and backtrace switch: output only.
    "RUST_LOG",
    "RUST_BACKTRACE",
    // Colour switches honoured by most tools: output only.
    "NO_COLOR",
    "FORCE_COLOR",
    "CARGO_TERM_COLOR",
    // The terminal type and width: formatting only.
    "TERM",
    "COLUMNS",
    // Locale and time zone: how text and dates are printed.
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "LC_MESSAGES",
    "LC_COLLATE",
    "LC_NUMERIC",
    "LC_TIME",
    "TZ",
    // Python's output buffering and bytecode caching: no path, no code.
    "PYTHONUNBUFFERED",
    "PYTHONDONTWRITEBYTECODE",
    // Cargo's incremental cache switch: a yes or no, in its own target.
    "CARGO_INCREMENTAL",
];

/// Variables bash itself reads or sets: never a loop variable or a name a
/// line may assign, whatever their case.
const BASH_VARIABLES: &[&str] = &["auto_resume", "histchars", "_"];

/// Whether a line may give `name` to a command's environment.
#[must_use]
pub fn environment_allows(name: &str) -> bool {
    ENVIRONMENT.contains(&name)
}

/// The variables of the list whose value may name a file: `TZ` a zone
/// file (or `:path`), `LANG` and `LC_*` a locale folder.
fn names_a_file(name: &str) -> bool {
    name == "TZ" || name == "LANG" || name.starts_with("LC_")
}

/// Whether the list lets `name` take `value` (as written in the line):
/// `TZ`, `LANG` and `LC_*` only a plain name, with no `/`, no `..`, no
/// leading `:` and nothing computed (`$`, a backquote).
#[must_use]
pub fn environment_allows_value(name: &str, value: &str) -> bool {
    environment_allows(name)
        && (!names_a_file(name)
            || !(value.contains(['/', '$', '`'])
                || value.contains("..")
                || value.trim_start_matches(['"', '\'']).starts_with(':')))
}

/// Whether a variable of the list changed in the terminal may be let
/// through by name alone: not one whose value may name a file.
#[must_use]
pub fn environment_change_allowed(name: &str) -> bool {
    environment_allows(name) && !names_a_file(name)
}

/// Whether a line may assign the shell variable `name` (a loop variable,
/// `x=1`, `read x`): lower case and no bash variable. A variable of the
/// environment list is assigned only with its value checked
/// ([`environment_allows_value`]).
#[must_use]
pub fn shell_may_assign(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && name.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
        && !BASH_VARIABLES.contains(&name)
}

/// Node kinds the walk accepts as they are (their children are checked).
const ACCEPTED: &[&str] = &[
    "program",
    "list",
    "pipeline",
    "subshell",
    "compound_statement",
    "redirected_statement",
    "negated_command",
    "if_statement",
    "elif_clause",
    "else_clause",
    "while_statement",
    "do_group",
    "command",
    "command_name",
    "file_redirect",
    "herestring_redirect",
    "file_descriptor",
    "heredoc_start",
    "heredoc_end",
    "comment",
    "command_substitution",
    "process_substitution",
    "word",
    "number",
    "string",
    "string_content",
    "raw_string",
    "concatenation",
    "simple_expansion",
    "variable_name",
    "special_variable_name",
];

/// Reads `src` (whose tree is `root`) against the grammar.
#[must_use]
pub fn check(src: &str, root: Node) -> Vec<Outside> {
    let mut found = Vec::new();
    for (at, byte) in src.bytes().enumerate() {
        if (byte < 0x20 && byte != b'\n' && byte != b'\t') || byte == 0x7f {
            found.push(outside("control_byte", format!("byte {byte:#04x} at {at}")));
            return found;
        }
    }
    let mut leaves = Vec::new();
    node(src, root, &mut found, &mut leaves);
    if found.is_empty() {
        uncovered(src, &mut leaves, &mut found);
    }
    found
}

fn text<'s>(src: &'s str, node: Node) -> &'s str {
    node.utf8_text(src.as_bytes()).unwrap_or_default()
}

fn children(node: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = node.walk();
    node.children(&mut cursor).collect()
}

/// A word, a string's content or a here-document's content holds a `$` or
/// a backquote the parser did not turn into a node: bash would expand
/// what this reading never saw.
fn hidden_expansion(raw: &str, escapes: bool) -> bool {
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' if escapes => {
                chars.next();
            }
            '$' | '`' => return true,
            _ => {}
        }
    }
    false
}

fn node<'t>(
    src: &str,
    node_: Node<'t>,
    found: &mut Vec<Outside>,
    leaves: &mut Vec<(usize, usize)>,
) {
    if !found.is_empty() {
        return;
    }
    if node_.is_missing() {
        found.push(outside("unparsed", "a token is missing"));
        return;
    }
    if node_.child_count() == 0 {
        leaves.push((node_.start_byte(), node_.end_byte()));
    }
    if !node_.is_named() {
        return;
    }
    let kind = node_.kind();
    let shown = text(src, node_);
    match kind {
        "word" | "number" => {
            if hidden_expansion(shown, true) {
                found.push(outside("unparsed_expansion", shown));
                return;
            }
        }
        "string_content" => {
            if hidden_expansion(shown, true) {
                found.push(outside("unparsed_expansion", shown));
                return;
            }
        }
        "raw_string" => {}
        // `((` opening a command and `$((` are arithmetic in bash, even
        // where tree-sitter reads nested parentheses.
        "subshell" if shown.starts_with("((") => {
            found.push(outside(
                "arithmetic",
                shown.lines().next().unwrap_or_default(),
            ));
            return;
        }
        "compound_statement" if shown.starts_with("((") => {
            found.push(outside(
                "arithmetic",
                shown.lines().next().unwrap_or_default(),
            ));
            return;
        }
        // Inside backquotes, bash reads backslashes its own way: `\``
        // opens a nested substitution the tree does not show.
        "command_substitution" if shown.starts_with('`') && shown.contains('\\') => {
            found.push(outside(
                "unparsed_expansion",
                shown.lines().next().unwrap_or_default(),
            ));
            return;
        }
        "command_substitution" if shown.starts_with("$((") => {
            found.push(outside(
                "arithmetic",
                shown.lines().next().unwrap_or_default(),
            ));
            return;
        }
        "expansion" => {
            // `${name}` only: no operator, no index, no indirection.
            let named: Vec<Node> = children(node_).into_iter().filter(Node::is_named).collect();
            let plain = matches!(named.as_slice(), [only] if only.kind() == "variable_name")
                && shown
                    == format!(
                        "${{{}}}",
                        named.first().map(|n| text(src, *n)).unwrap_or_default()
                    );
            if !plain {
                found.push(outside("expansion_operator", shown));
                return;
            }
            for child in children(node_) {
                if child.child_count() == 0 {
                    leaves.push((child.start_byte(), child.end_byte()));
                }
            }
            return;
        }
        "ansi_c_string" => {
            if crate::code::rules::shell_readers::ansi_c(shown).is_none() {
                found.push(outside("ansi_c_escape", shown));
                return;
            }
            leaves.push((node_.start_byte(), node_.end_byte()));
            return;
        }
        "variable_assignment" => {
            let name = node_.child_by_field_name("name");
            if name.is_none_or(|name| name.kind() != "variable_name") {
                found.push(outside("subscript", shown));
                return;
            }
            if let Some(value) = node_.child_by_field_name("value") {
                if value.kind() == "array" {
                    found.push(outside("array", shown));
                    return;
                }
            }
        }
        "variable_assignments" => {}
        "for_statement" => {
            if children(node_)
                .first()
                .is_none_or(|first| first.kind() != "for")
            {
                found.push(outside("select", shown.lines().next().unwrap_or_default()));
                return;
            }
            let variable = node_
                .child_by_field_name("variable")
                .map(|v| text(src, v))
                .unwrap_or_default();
            if !shell_may_assign(variable) {
                found.push(outside("loop_variable", variable));
                return;
            }
        }
        "test_command" => {
            if shown.starts_with("[[") {
                found.push(outside("double_bracket", ""));
                return;
            }
            // `[ ... ]` is the `test` builtin: its words are strings and
            // operators, never arithmetic (bash evaluates arithmetic only
            // inside `[[ ]]`).
            test_parts(src, node_, found, leaves);
            return;
        }
        "declaration_command" => {
            if !shown.starts_with("export") {
                found.push(outside(
                    "declaration",
                    shown.split_whitespace().next().unwrap_or_default(),
                ));
                return;
            }
            for child in children(node_).into_iter().filter(Node::is_named) {
                let named = match child.kind() {
                    "variable_assignment" => child
                        .child_by_field_name("name")
                        .filter(|n| n.kind() == "variable_name")
                        .map(|n| {
                            let value = child.child_by_field_name("value").map(|v| text(src, v));
                            (text(src, n), value.unwrap_or_default())
                        }),
                    "variable_name" => Some((text(src, child), "")),
                    _ => None,
                };
                match named {
                    Some((name, value)) if environment_allows_value(name, value) => {}
                    _ => {
                        found.push(outside("export", text(src, child)));
                        return;
                    }
                }
            }
        }
        "heredoc_redirect" => {
            let quoted = children(node_)
                .iter()
                .find(|c| c.kind() == "heredoc_start")
                .is_some_and(|start| {
                    let t = text(src, *start);
                    t.contains(['\'', '"', '\\'])
                });
            // Bash ends a here-document only on a line that holds its
            // delimiter alone: a delimiter tree-sitter reads with more on
            // its line (`EOF; ls`) ends nothing for bash.
            for end in children(node_).iter().filter(|c| c.kind() == "heredoc_end") {
                let line_start = src[..end.start_byte()].rfind('\n').map_or(0, |at| at + 1);
                let line_end = src[end.end_byte()..]
                    .find('\n')
                    .map_or(src.len(), |at| end.end_byte() + at);
                let line = &src[line_start..line_end];
                let delimiter = text(src, *end);
                if line.trim_start_matches('\t') != delimiter {
                    found.push(outside("unparsed", line));
                    return;
                }
            }
            for child in children(node_) {
                if child.kind() == "heredoc_body" {
                    let body = text(src, child);
                    if !quoted && body.contains(['$', '`', '\\']) {
                        found.push(outside("heredoc_expansion", ""));
                        return;
                    }
                    // A literal body: covered as a whole.
                    leaves.push((child.start_byte(), child.end_byte()));
                    continue;
                }
                self::node(src, child, found, leaves);
            }
            return;
        }
        "heredoc_body" | "heredoc_content" => {
            leaves.push((node_.start_byte(), node_.end_byte()));
            return;
        }
        "ERROR" => {
            found.push(outside("unparsed", ""));
            return;
        }
        other if ACCEPTED.contains(&other) => {}
        other => {
            found.push(outside(
                reason_for(other),
                shown
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .take(80)
                    .collect::<String>(),
            ));
            return;
        }
    }
    for child in children(node_) {
        self::node(src, child, found, leaves);
    }
}

/// The parts of a `[ ... ]`: the expressions tree-sitter builds over the
/// `test` builtin's words, its operators, and words read as usual.
fn test_parts(src: &str, node_: Node, found: &mut Vec<Outside>, leaves: &mut Vec<(usize, usize)>) {
    for child in children(node_) {
        if !found.is_empty() {
            return;
        }
        match child.kind() {
            "unary_expression"
            | "binary_expression"
            | "parenthesized_expression"
            | "negated_expression" => {
                test_parts(src, child, found, leaves);
            }
            "test_operator" => leaves.push((child.start_byte(), child.end_byte())),
            _ => node(src, child, found, leaves),
        }
    }
}

/// The reason a node kind outside the grammar is named by.
fn reason_for(kind: &str) -> &'static str {
    match kind {
        "arithmetic_expansion"
        | "c_style_for_statement"
        | "binary_expression"
        | "unary_expression"
        | "parenthesized_expression"
        | "postfix_expression"
        | "ternary_expression" => "arithmetic",
        "subscript" | "array" => "subscript",
        "case_statement" | "case_item" => "case",
        "function_definition" => "function",
        "unset_command" => "unset",
        "brace_expression" | "extglob_pattern" | "regex" => "pattern_syntax",
        "translated_string" => "translated_string",
        _ => "grammar",
    }
}

/// Bytes between the accepted leaves: only blanks, new lines and line
/// continuations.
fn uncovered(src: &str, leaves: &mut [(usize, usize)], found: &mut Vec<Outside>) {
    leaves.sort_unstable();
    let bytes = src.as_bytes();
    let mut at = 0usize;
    let check_gap = |from: usize, to: usize, found: &mut Vec<Outside>| {
        let mut i = from;
        while i < to {
            match bytes[i] {
                b' ' | b'\t' | b'\n' => i += 1,
                b'\\' if bytes.get(i + 1) == Some(&b'\n') => i += 2,
                other => {
                    found.push(outside(
                        "uncovered_byte",
                        format!("{:?} at {i}", other as char),
                    ));
                    return false;
                }
            }
        }
        true
    };
    for &(start, end) in leaves.iter() {
        if start > at && !check_gap(at, start, found) {
            return;
        }
        at = at.max(end);
    }
    if at < bytes.len() {
        check_gap(at, bytes.len(), found);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(line: &str) -> Vec<&'static str> {
        let mut parser = tree_sitter::Parser::new();
        parser
            .set_language(&tree_sitter_bash::LANGUAGE.into())
            .unwrap();
        let tree = parser.parse(line, None).unwrap();
        check(line, tree.root_node())
            .into_iter()
            .map(|o| o.code)
            .collect()
    }

    /// Every byte of the line is covered by an accepted leaf, or is a
    /// blank, a new line or a line continuation.
    #[test]
    fn a_byte_no_accepted_leaf_covers_is_named() {
        let mut found = Vec::new();
        uncovered("ls x \\\n y", &mut [(0, 2)], &mut found);
        assert_eq!(
            found.first().map(|o| o.code),
            Some("uncovered_byte"),
            "{found:?}"
        );
        let mut found = Vec::new();
        uncovered("ls \\\n  y", &mut [(0, 2), (7, 8)], &mut found);
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn the_grammar_accepts_plain_lines_and_names_the_rest() {
        for line in [
            "ls -la src",
            "git status && cargo test 2>&1 | tail -n 20",
            "echo \"$HOME\" ${PWD}",
            "cat <<'EOF' > x\n$(literal)\nEOF",
            "cat <<EOF > notes.md\n# Notes\nEOF",
            "for f in src/*.rs; do wc -l \"$f\"; done",
            "if [ -f Cargo.toml ]; then cargo check; fi",
            "[ -n \"$x\" ] && [ a = b ] || [ ! -d src ]",
            "RUST_LOG=debug cargo run",
            "export CI=1",
            "(cd src && ls)",
            "cat <(ls)",
            "echo $'a\\tb'",
            "ls # comment",
            "echo $( (ls) )",
            "( (ls) )",
        ] {
            assert!(read(line).is_empty(), "{line}: {:?}", read(line));
        }
        for (line, code) in [
            ("echo $((1+1))", "arithmetic"),
            ("(( x ))", "arithmetic"),
            ("((x))", "arithmetic"),
            ("echo $((x))", "arithmetic"),
            ("[[ -n x ]]", "double_bracket"),
            ("[ $((1)) -eq 1 ]", "arithmetic"),
            ("echo ${x:-y}", "expansion_operator"),
            ("echo ${x:-`ls`}", "expansion_operator"),
            ("echo ${!x}", "expansion_operator"),
            ("x[1]=2", "subscript"),
            ("a=(1 2)", "array"),
            ("declare -i y=x", "declaration"),
            ("local x=1", "declaration"),
            ("export PATH=/tmp", "export"),
            ("case x in x) ls;; esac", "case"),
            ("f() { ls; }", "function"),
            ("for PATH in x; do ls; done", "loop_variable"),
            ("for HOME in x; do ls; done", "loop_variable"),
            ("ls\rtouch x", "control_byte"),
            ("unset x", "unset"),
            ("cat <<EOF\n$(id)\nEOF", "heredoc_expansion"),
            ("for ((i=0;i<1;i++)); do ls; done", "arithmetic"),
            ("echo `echo \\`ls\\``", "unparsed_expansion"),
            ("cat <<'EOF' > x\nplain\nEOF; ls", "unparsed"),
        ] {
            let got = read(line);
            assert!(got.contains(&code), "{line}: want {code}, got {got:?}");
        }
    }
}
