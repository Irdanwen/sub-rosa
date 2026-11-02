//! The small readers of the shell analysis (ADR-0126): escapes, `$'...'`
//! strings, plain variables, and what the scripts of `sed` and `awk` do.
//! Kept apart from `shell` for its size.

use super::shell::{dangerous_variable, Floor, Word};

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

/// Whether every script of `sed -i` is only substitutions, `s` with any
/// one punctuation delimiter, flags among g, p, I and digits, joined by
/// `;` or new lines.
pub(super) fn sed_in_place_script_is_plain(words: &[Word]) -> bool {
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
pub(super) fn sed_runs_or_writes(words: &[Word]) -> bool {
    let Some(scripts) = scripts(words, &["-e", "--expression"], &["-f", "--file"]) else {
        return true;
    };
    scripts
        .iter()
        .any(|script| sed_script_runs_or_writes(script))
}

pub(super) fn sed_script_runs_or_writes(script: &str) -> bool {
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
pub(super) fn awk_runs_or_writes(words: &[Word]) -> bool {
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
pub(super) fn regex_print_redirect(program: &str) -> bool {
    program.match_indices("print").any(|(at, _)| {
        program[at..]
            .chars()
            .take_while(|c| !matches!(c, ';' | '}' | '\n'))
            .any(|c| c == '>')
    })
}
