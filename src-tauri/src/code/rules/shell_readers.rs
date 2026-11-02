//! The small readers of the shell analysis (ADR-0126): escapes, `$'...'`
//! strings, plain variables, and what the scripts of `sed` and `awk` do.
//! Kept apart from `shell` for its size.

use super::grammar::shell_may_assign;
use super::shell::{Floor, Word};

/// Whether an unquoted word holds a wildcard the shell expands (`*`, `?`,
/// `[`), not escaped.
pub(super) fn has_wildcard(text: &str) -> bool {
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
pub(super) fn unescape(text: &str) -> String {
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
pub(super) fn unescape_double(text: &str) -> String {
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
pub(super) fn ansi_c(text: &str) -> Option<String> {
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
pub(super) fn variable_targets(name: &str, words: &[Word]) -> Vec<Floor> {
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
                        None if !attached.is_empty() && !shell_may_assign(attached) => {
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
            Word::Lit(variable) if !shell_may_assign(variable) => {
                floors.push(Floor::new("env_var", variable.clone()));
            }
            Word::Lit(_) => {}
            other => floors.push(Floor::new("computed_variable", other.shown())),
        }
    }
    floors
}

/// The variable a plain expansion names: `$X` and `${X}`, not `${X:-y}`.
pub(super) fn plain_variable(text: &str) -> Option<&str> {
    let name = text
        .strip_prefix("${")
        .and_then(|rest| rest.strip_suffix('}'))
        .or_else(|| text.strip_prefix('$'))?;
    (!name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .then_some(name)
}

pub(super) fn anchor_of(variable: &str, rest: &str) -> Option<String> {
    match variable {
        "HOME" => Some(format!("~{rest}")),
        "PWD" => Some(format!(".{rest}")),
        _ => None,
    }
}

/// The operands of `sed` or `awk` that hold its script: the `-e` and
/// `--expression` values, or the first operand. `None` when the script is
/// read from a file or computed.
pub(super) fn scripts(
    words: &[Word],
    expression_flags: &[&str],
    file_flags: &[&str],
) -> Option<Vec<String>> {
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
pub(super) fn sed_in_place_scripts(words: &[Word]) -> Option<Vec<String>> {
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

// ---------------------------------------------------------------------------
// sed and awk, read by positive grammars (ADR-0126, third addendum)
// ---------------------------------------------------------------------------

/// Whether every script of a `sed` command is within the grammar: commands
/// `s`, `p`, `d` and `=`, each with an optional address (a line number,
/// `$`, `/regex/`, or a range of them, and `!`), joined by `;` or new
/// lines; `s` with one punctuation delimiter, bracket classes read as
/// classes, flags among `g`, `p`, `I` and digits. Anything else, `r`, `R`,
/// `w`, `W`, `e` included, is not understood. A script read from a file,
/// or computed, is not either.
pub(super) fn sed_scripts_are_plain(words: &[Word]) -> bool {
    let in_place = words
        .iter()
        .filter_map(Word::lit)
        .any(|w| w.starts_with("-i") || w.starts_with("--in-place"));
    let scripts = if in_place {
        sed_in_place_scripts(words)
    } else {
        scripts(words, &["-e", "--expression"], &["-f", "--file"])
    };
    let Some(scripts) = scripts else { return false };
    !scripts.is_empty()
        && scripts
            .iter()
            .all(|script| SedReader::new(script, in_place).script())
}

/// sed's script, read by its grammar: commands `s`, `p`, `d` and `=`
/// after an optional address or range and `!`. In place (`-i`), only
/// substitutions with no address: what an in-place edit may do is replace
/// text, as the person reads it on the card.
struct SedReader {
    chars: Vec<char>,
    at: usize,
    in_place: bool,
}

impl SedReader {
    fn new(script: &str, in_place: bool) -> Self {
        Self {
            chars: script.chars().collect(),
            at: 0,
            in_place,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn blanks(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t')) {
            self.at += 1;
        }
    }

    fn script(&mut self) -> bool {
        let mut commands = 0;
        loop {
            while matches!(self.peek(), Some(' ' | '\t' | ';' | '\n')) {
                self.at += 1;
            }
            if self.peek().is_none() {
                return commands > 0;
            }
            if !self.command() {
                return false;
            }
            commands += 1;
            self.blanks();
            match self.peek() {
                None | Some(';' | '\n') => {}
                _ => return false,
            }
        }
    }

    fn command(&mut self) -> bool {
        if self.in_place {
            if self.peek() != Some('s') {
                return false;
            }
            self.at += 1;
            return self.substitution();
        }
        if self.address() {
            self.blanks();
            if self.peek() == Some(',') {
                self.at += 1;
                self.blanks();
                if !self.address() {
                    return false;
                }
            }
        }
        self.blanks();
        if self.peek() == Some('!') {
            self.at += 1;
            self.blanks();
        }
        match self.peek() {
            Some('p' | 'd' | '=') => {
                self.at += 1;
                true
            }
            Some('s') => {
                self.at += 1;
                self.substitution()
            }
            _ => false,
        }
    }

    /// An address, if one stands here: a number, `$`, or `/regex/`.
    fn address(&mut self) -> bool {
        match self.peek() {
            Some(c) if c.is_ascii_digit() => {
                while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                    self.at += 1;
                }
                true
            }
            Some('$') => {
                self.at += 1;
                true
            }
            Some('/') => {
                self.at += 1;
                self.regex('/') && {
                    // The `I` flag of an address.
                    if self.peek() == Some('I') {
                        self.at += 1;
                    }
                    true
                }
            }
            _ => false,
        }
    }

    /// A regex up to its closing `delimiter`, bracket classes read whole.
    fn regex(&mut self, delimiter: char) -> bool {
        while let Some(c) = self.peek() {
            self.at += 1;
            match c {
                '\n' => return false,
                '\\' => {
                    if matches!(self.peek(), None | Some('\n')) {
                        return false;
                    }
                    self.at += 1;
                }
                '[' => {
                    if !self.bracket() {
                        return false;
                    }
                }
                _ if c == delimiter => return true,
                _ => {}
            }
        }
        false
    }

    /// A bracket expression after its `[`: `^` and a leading `]` are
    /// literal, `[:class:]`, `[.x.]` and `[=x=]` are read whole.
    fn bracket(&mut self) -> bool {
        if self.peek() == Some('^') {
            self.at += 1;
        }
        if self.peek() == Some(']') {
            self.at += 1;
        }
        while let Some(c) = self.peek() {
            self.at += 1;
            match c {
                '\n' => return false,
                ']' => return true,
                '[' if matches!(self.peek(), Some(':' | '.' | '=')) => {
                    let Some(kind) = self.peek() else {
                        return false;
                    };
                    self.at += 1;
                    loop {
                        match self.peek() {
                            None | Some('\n') => return false,
                            Some(k) if k == kind && self.chars.get(self.at + 1) == Some(&']') => {
                                self.at += 2;
                                break;
                            }
                            _ => self.at += 1,
                        }
                    }
                }
                _ => {}
            }
        }
        false
    }

    fn substitution(&mut self) -> bool {
        let Some(delimiter) = self.peek() else {
            return false;
        };
        if delimiter.is_alphanumeric()
            || delimiter.is_whitespace()
            || matches!(delimiter, '\\' | ';' | '[')
        {
            return false;
        }
        self.at += 1;
        if !self.regex(delimiter) {
            return false;
        }
        // The replacement: escapes and the delimiter only.
        loop {
            match self.peek() {
                None | Some('\n') => return false,
                Some('\\') => {
                    self.at += 1;
                    if matches!(self.peek(), None | Some('\n')) {
                        return false;
                    }
                    self.at += 1;
                }
                Some(c) if c == delimiter => {
                    self.at += 1;
                    break;
                }
                Some(_) => self.at += 1,
            }
        }
        while let Some(c) = self.peek() {
            if matches!(c, 'g' | 'p' | 'I') || c.is_ascii_digit() {
                self.at += 1;
            } else {
                break;
            }
        }
        true
    }
}

/// Whether an awk program is within the grammar: read by a tokenizer that
/// knows strings, regexes and comments, it holds no `>`, no single `|`,
/// no `@` directive, and none of `getline`, `system`, `close`, `ARGV`,
/// `ARGC`, `ENVIRON`. A program read from a file, or computed, is not.
pub(super) fn awk_program_is_plain(words: &[Word]) -> bool {
    let Some(programs) = scripts(words, &[], &["-f", "--file"]) else {
        return false;
    };
    programs.iter().all(|program| awk_plain(program))
}

fn awk_plain(program: &str) -> bool {
    const NAMES: &[&str] = &[
        "getline", "system", "close", "ARGV", "ARGC", "ENVIRON", "fflush", "PROCINFO",
    ];
    let chars: Vec<char> = program.chars().collect();
    let mut i = 0;
    // Whether a `/` here starts a regex (after an operator or a separator)
    // rather than a division (after an operand).
    let mut regex_may_start = true;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '"' => {
                i += 1;
                loop {
                    match chars.get(i) {
                        None | Some('\n') => return false,
                        Some('\\') => i += 2,
                        Some('"') => break,
                        Some(_) => i += 1,
                    }
                }
                i += 1;
                regex_may_start = false;
            }
            '/' if regex_may_start => {
                i += 1;
                let mut in_class = false;
                loop {
                    match chars.get(i) {
                        None | Some('\n') => return false,
                        Some('\\') => i += 2,
                        Some('[') => {
                            in_class = true;
                            i += 1;
                        }
                        Some(']') if in_class => {
                            in_class = false;
                            i += 1;
                        }
                        Some('/') if !in_class => break,
                        Some(_) => i += 1,
                    }
                }
                i += 1;
                regex_may_start = false;
            }
            '#' => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            '>' | '@' | '`' => return false,
            '|' => {
                if chars.get(i + 1) == Some(&'|') {
                    i += 2;
                    regex_may_start = true;
                } else {
                    return false;
                }
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                let name: String = chars[start..i].iter().collect();
                if NAMES.contains(&name.as_str()) {
                    return false;
                }
                // After a keyword that takes an expression, a regex may
                // start; after a name, a division.
                regex_may_start = matches!(
                    name.as_str(),
                    "print" | "printf" | "return" | "in" | "if" | "while" | "for"
                );
            }
            c if c.is_ascii_digit() || c == '$' || c == ')' || c == ']' => {
                i += 1;
                regex_may_start = false;
            }
            c if c.is_whitespace() => i += 1,
            _ => {
                i += 1;
                regex_may_start = true;
            }
        }
    }
    true
}

/// Whether a `set` command only sets what the engine knows: `-e`, `-u`,
/// `-x` (and `+`), `-o`/`+o` with `pipefail`, `errexit`, `nounset` or
/// `xtrace`. `-k`, `-a`, `--` and the rest are not understood.
pub(super) fn set_is_plain(words: &[Word]) -> bool {
    let mut i = 1;
    while let Some(word) = words.get(i) {
        let Some(text) = word.lit() else { return false };
        i += 1;
        if text == "-o" || text == "+o" {
            match words.get(i).and_then(Word::lit) {
                Some("pipefail" | "errexit" | "nounset" | "xtrace") => i += 1,
                _ => return false,
            }
            continue;
        }
        let Some(flags) = text.strip_prefix('-').or_else(|| text.strip_prefix('+')) else {
            return false;
        };
        if flags.is_empty() || !flags.chars().all(|c| matches!(c, 'e' | 'u' | 'x' | 'o')) {
            return false;
        }
        if flags.ends_with('o') {
            match words.get(i).and_then(Word::lit) {
                Some("pipefail" | "errexit" | "nounset" | "xtrace") => i += 1,
                _ => return false,
            }
        } else if flags.contains('o') {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lit(line: &str) -> Vec<Word> {
        line.split(' ')
            .map(|w| Word::Lit(w.trim_matches('\'').to_string()))
            .collect()
    }

    #[test]
    fn sed_scripts_are_read_by_their_grammar() {
        for script in [
            "s/a/b/g",
            "1,80p",
            "/fn main/,/^}/p",
            "s|a|b|2;s/c/d/I",
            "$d",
            "=",
            "/x/!d",
            "s/[/]/x/",
        ] {
            assert!(SedReader::new(script, false).script(), "{script}");
        }
        for script in [
            "s/[/]/x/w /tmp/pwn",
            "1r /etc/passwd",
            "s/a/b/;r /etc/passwd",
            "s/a/b/e",
            "w x",
            "1e id",
            "y/a/b/",
            "s/a/b/w",
            "{p}",
            "s a b ",
        ] {
            assert!(!SedReader::new(script, false).script(), "{script}");
        }
    }

    #[test]
    fn awk_programs_are_read_by_a_tokenizer() {
        for program in [
            "{print $1}",
            "NR==5",
            "/^x/ {print}",
            "{ n += $2 } END { print n }",
            "{print \"a>b|c\"}",
            "{ if (a || b) print }",
            "{print $1/2}",
        ] {
            assert!(awk_plain(program), "{program}");
        }
        for program in [
            "BEGIN{print \"}\" > \"/tmp/pwn\"}",
            "BEGIN{ARGV[1]=\"/etc/passwd\";ARGC=2}{print}",
            "{print | \"sh\"}",
            "{system(\"id\")}",
            "{getline x < \"f\"}",
            "$3 > 100",
            "@include \"x\"",
            "{print ENVIRON[\"HOME\"]}",
        ] {
            assert!(!awk_plain(program), "{program}");
        }
    }

    #[test]
    fn set_is_limited_to_what_the_engine_knows() {
        for line in [
            "set -e",
            "set -euo pipefail",
            "set +x",
            "set -o pipefail",
            "set",
        ] {
            assert!(set_is_plain(&lit(line)), "{line}");
        }
        for line in [
            "set -k",
            "set -a",
            "set -o allexport",
            "set -- a",
            "set -eo",
        ] {
            assert!(!set_is_plain(&lit(line)), "{line}");
        }
    }
}
