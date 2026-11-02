//! What the engine understands of a command (ADR-0126 addendum,
//! 2026-11-02): **an allow decides only a command understood in full.**
//!
//! A schema lists, for one command (`rg`, `git grep`, `cargo test`), the
//! options known to be harmless: short options alone (`flags`), short
//! options that take a value (`valued`, attached `-e<x>` or apart), long
//! options (`name`, `name=` which takes a value, `name?` whose value can
//! only be attached, `name==` which takes two), and the options that run a
//! program or write a file (`danger`: `rg --pre`, `fd -x`, `sort -o`...).
//! Long options are resolved the way getopt_long does: an unambiguous
//! abbreviation is the option it abbreviates (`--pre` and `--pre-g`), so a
//! prefix of a dangerous option is that option, and an ambiguous one is
//! not understood.
//!
//! [`check`] reads a command against its schema and returns the floors it
//! raises, whatever any rule says:
//!
//! - a computed word (`$x`, `$(...)`) anywhere but as the value of a known
//!   option (it could expand to an option, or to a path no one resolved);
//! - a glob that is not an option's (`*`, `src/*.rs`): a path no one
//!   resolved, which the shell may even expand to `-something`;
//! - a dangerous option, by name;
//! - an option the schema does not list.
//!
//! A command no schema describes is understood only as far as the person's
//! own rule spells it: every option it carries must be written, literally,
//! in the pattern of the allow rule that decides it (`curl -s *` allows
//! `curl -s https://x`, not `curl -o ~/x https://x`). The app's defaults
//! never allow a command without a schema (a test holds every default).

use super::shell::{Floor, Word};

use super::schema_table::{FIND_DANGER, FIND_PRIMARIES, READING};
use super::schema_table_run::RUNNING;

/// Every schema the engine knows.
pub fn schemas() -> impl Iterator<Item = &'static Schema> {
    READING.iter().chain(RUNNING.iter())
}

/// How a command's words after its name are read.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Options anywhere (GNU), operands, `--` ends the options.
    Standard,
    /// Like `Standard` until the first operand, a program or a script
    /// (`node x.js`, `pnpm exec vitest`): what follows is its own.
    Program,
    /// No option and no operand: the command exactly (`git --version`).
    Exact,
    /// Every word is an operand (`test`, `[`, `exit`).
    Operands,
    /// Go's flags: one dash, whole words (`-run`, `-count=1`).
    SingleDash,
    /// `find`: starting points, then an expression of primaries.
    Find,
    /// Words that are text (`echo`): only its substitutions and its
    /// redirections act, and they are judged on their own.
    Text,
}

pub struct Schema {
    /// The command and the words that name it (`git grep`).
    pub command: &'static str,
    pub flags: &'static str,
    pub valued: &'static str,
    pub long: &'static [&'static str],
    pub danger: &'static [&'static str],
    pub mode: Mode,
}

/// The schema for a command's words, and how many words name it.
#[must_use]
pub fn schema_for(words: &[Word]) -> Option<(&'static Schema, usize)> {
    schemas()
        .filter_map(|schema| {
            let parts: Vec<&str> = schema.command.split(' ').collect();
            (parts.len() <= words.len()
                && parts
                    .iter()
                    .zip(words)
                    .all(|(part, word)| word.lit() == Some(*part)))
            .then_some((schema, parts.len()))
        })
        .max_by_key(|(_, len)| *len)
}

/// A program of the project named by its path (`./build.sh`): its words
/// are its own, every one still checked for computed words and globs.
fn is_program_path(word: &Word) -> bool {
    word.lit().is_some_and(|name| {
        name.starts_with("./") || name.starts_with("../") || name.starts_with('/')
    })
}

/// The floors one command raises from what the engine understands of it;
/// `true` when a schema read it (an allow may then decide it, when no
/// floor came back).
#[must_use]
pub fn check(words: &[Word]) -> (Vec<Floor>, bool) {
    let mut floors = Vec::new();
    if words.is_empty() {
        return (floors, true);
    }
    if is_program_path(&words[0]) {
        free_words(&words[1..], &mut floors);
        return (floors, true);
    }
    let Some((schema, start)) = schema_for(words) else {
        // No schema: computed words and globs are still not understood.
        free_words(&words[1..], &mut floors);
        return (floors, false);
    };
    let rest = &words[start..];
    match schema.mode {
        Mode::Exact => {
            if let Some(first) = rest.first() {
                floors.push(Floor::new("option_unknown", first.shown()));
            }
        }
        Mode::Operands => {
            free_words(rest, &mut floors);
            for word in rest {
                if let Word::Lit(text) = word {
                    if text.len() > 1
                        && text.starts_with('-')
                        && !schema.long.contains(&text.as_str())
                    {
                        floors.push(Floor::new("option_unknown", text.clone()));
                    }
                }
            }
        }
        Mode::Find => find(rest, &mut floors),
        Mode::Text => {}
        Mode::Standard | Mode::Program | Mode::SingleDash => standard(schema, rest, &mut floors),
    }
    (floors, true)
}

/// Words that are not options: a computed word or a glob is not
/// understood.
fn free_words(words: &[Word], floors: &mut Vec<Floor>) {
    for word in words {
        match word {
            Word::Dyn(_) => floors.push(Floor::new("computed_word", word.shown())),
            // A glob is never understood, an option-looking one included
            // (`-e*` may expand to `-exec`).
            Word::Glob(text) => floors.push(Floor::new("glob_word", text.clone())),
            Word::Lit(_) => {}
        }
    }
}

/// The option an option word names: exact, or the one option a
/// getopt_long abbreviation stands for. Returns the entry and whether it
/// is dangerous; `Err` with the floor otherwise.
fn long_option<'a>(schema: &'a Schema, name: &str, dash: &str) -> Result<&'a str, Floor> {
    let shown = format!("{dash}{name}");
    let bare = |entry: &'a str| entry.trim_end_matches(['=', '?']);
    let danger_names: Vec<&str> = schema
        .danger
        .iter()
        .filter_map(|entry| entry.strip_prefix(dash))
        .filter(|entry| dash == "-" || !entry.starts_with('-'))
        .filter(|entry| dash != "-" || entry.len() > 1 || schema.mode == Mode::SingleDash)
        .collect();
    // A dangerous option first, by its name or by an abbreviation of it:
    // the harmless list never overrides the dangerous one.
    if danger_names.iter().any(|danger| danger.starts_with(name)) {
        return Err(Floor::new("option_danger", shown));
    }
    if let Some(entry) = schema.long.iter().find(|entry| bare(entry) == name) {
        return Ok(entry);
    }
    let safe: Vec<&str> = schema
        .long
        .iter()
        .copied()
        .filter(|entry| bare(entry).starts_with(name))
        .collect();
    match safe.as_slice() {
        // An abbreviation of one option only, as getopt_long reads it (Go's
        // flags take no abbreviation).
        [one] if !name.is_empty() && schema.mode != Mode::SingleDash => Ok(one),
        _ => Err(Floor::new("option_unknown", shown)),
    }
}

fn standard(schema: &Schema, words: &[Word], floors: &mut Vec<Floor>) {
    let mut i = 0;
    let mut operands_only = false;
    while i < words.len() {
        let word = &words[i];
        i += 1;
        let text = match word {
            Word::Dyn(_) => {
                floors.push(Floor::new("computed_word", word.shown()));
                continue;
            }
            Word::Glob(text) => {
                floors.push(Floor::new("glob_word", text.clone()));
                continue;
            }
            Word::Lit(text) => text.as_str(),
        };
        if operands_only || text == "-" || !text.starts_with('-') {
            if schema.mode == Mode::Program && !operands_only {
                // The program: what follows is its own.
                free_words(&words[i..], floors);
                return;
            }
            continue;
        }
        if text == "--" {
            operands_only = true;
            continue;
        }
        let long = schema.mode == Mode::SingleDash || text.starts_with("--");
        if long {
            let dash = if text.starts_with("--") { "--" } else { "-" };
            let body = &text[dash.len()..];
            let (name, value) = match body.split_once('=') {
                Some((name, value)) => (name, Some(value)),
                None => (body, None),
            };
            match long_option(schema, name, dash) {
                Err(floor) => floors.push(floor),
                Ok(entry) => {
                    if entry.ends_with("==") {
                        // `--arg name value`.
                        i += 2;
                    } else if entry.ends_with('=') {
                        if value.is_none() {
                            i += 1;
                        }
                    } else if !entry.ends_with('?') && value.is_some() {
                        floors.push(Floor::new("option_unknown", text));
                    }
                }
            }
            continue;
        }
        // A cluster of short options: `-rn`, `-n20`, `-e<script>`.
        let cluster: Vec<char> = text.chars().skip(1).collect();
        for (at, c) in cluster.iter().enumerate() {
            let attached = at + 1 < cluster.len();
            let short = format!("-{c}");
            if schema.danger.contains(&short.as_str()) {
                floors.push(Floor::new("option_danger", short));
                break;
            }
            if attached && schema.danger.contains(&format!("-{c}<").as_str()) {
                floors.push(Floor::new("option_danger", text));
                break;
            }
            // `sed -i`: read alike by BSD and GNU only with its suffix
            // attached (`-i.bak`); apart, BSD takes the next word as the
            // suffix and GNU as the script.
            if *c == 'i' && schema.command == "sed" {
                if attached {
                    let suffix: String = cluster[at + 1..].iter().collect();
                    if suffix.contains('/') {
                        floors.push(Floor::new("sed_in_place_ambiguous", text));
                    }
                } else {
                    match words.get(i).and_then(Word::lit) {
                        Some(next)
                            if next.is_empty()
                                || (next.starts_with('.') && !next.contains('/')) =>
                        {
                            floors.push(Floor::new("sed_in_place_apart", text));
                            i += 1;
                        }
                        _ => floors.push(Floor::new("sed_in_place_ambiguous", text)),
                    }
                }
                break;
            }
            if schema.flags.contains(*c) {
                continue;
            }
            if schema.valued.contains(*c) {
                if !attached {
                    i += 1;
                }
                // `python -m pytest`: the module is the program, and what
                // follows is its own.
                if schema.mode == Mode::Program && *c == 'm' {
                    let value = if attached { None } else { words.get(i - 1) };
                    if matches!(value, Some(Word::Dyn(_) | Word::Glob(_))) {
                        floors.push(Floor::new(
                            "computed_word",
                            value.map(Word::shown).unwrap_or_default(),
                        ));
                    }
                    free_words(&words[i..], floors);
                    return;
                }
                break;
            }
            floors.push(Floor::new("option_unknown", short));
            break;
        }
    }
}

fn find(words: &[Word], floors: &mut Vec<Floor>) {
    // A computed word or a glob anywhere in `find`'s words: a starting
    // point no one resolved, or a primary it may become (`-e*` is `-exec`
    // once the disk has a file named so).
    free_words(words, floors);
    let mut i = 0;
    // The starting points.
    while let Some(word) = words.get(i) {
        let text = word.shown();
        if text.starts_with('-') || text == "(" || text == "!" {
            break;
        }
        i += 1;
    }
    while let Some(word) = words.get(i) {
        i += 1;
        let Some(text) = word.lit() else { continue };
        if FIND_DANGER.contains(&text) {
            floors.push(Floor::new("option_danger", text));
            if text.starts_with("-exec") || text.starts_with("-ok") {
                while let Some(next) = words.get(i) {
                    i += 1;
                    if matches!(next.lit(), Some(";" | "+")) {
                        break;
                    }
                }
            }
            continue;
        }
        match FIND_PRIMARIES.iter().find(|(name, _)| *name == text) {
            Some((_, takes)) => i += takes,
            None => floors.push(Floor::new("option_unknown", text)),
        }
    }
}

/// Whether a glob that starts the way `prefix` does, in `words`, can only
/// ever be read as a harmless option or an operand, whatever file appears
/// between the decision and the run (ADR-0126 addendum):
///
/// - a prefix that is not empty and does not start with `-` (`src/*.rs`,
///   `./*`): every result starts with it, so none is an option;
/// - `--name=` where `--name` is a harmless option of the schema that takes
///   a value (`--include=*.rs`): every result is that option;
/// - an empty prefix (`*.rs`) only after `--`, where every result is an
///   operand. Not before it, even for a command whose schema lists no
///   dangerous option: a file created between the decision and the run
///   could turn into an option the schema never listed, which no one read.
#[must_use]
pub fn glob_prefix_is_safe(words: &[Word], prefix: &str, after_dashes: bool) -> bool {
    if !prefix.is_empty() && !prefix.starts_with('-') {
        return true;
    }
    if prefix.is_empty() {
        return after_dashes;
    }
    let Some((schema, _)) = schema_for(words) else {
        return false;
    };
    if let Some(option) = prefix
        .strip_prefix("--")
        .and_then(|rest| rest.strip_suffix('='))
    {
        return !option.contains('=')
            && long_option(schema, option, "--")
                .is_ok_and(|entry| entry.ends_with('=') || entry.ends_with('?'));
    }
    false
}

/// Whether every option of `words` is written, literally, in `pattern`
/// (a person's rule about a command no schema describes).
#[must_use]
pub fn options_in_pattern(words: &[Word], pattern: &str) -> Option<String> {
    let written: Vec<&str> = pattern.split(' ').collect();
    let mut after_dashes = false;
    for word in words.iter().skip(1) {
        let Some(text) = word.lit() else {
            // A computed word or a glob where options are read is an
            // option the rule does not list.
            if after_dashes {
                continue;
            }
            return Some(word.shown().to_string());
        };
        if text == "--" {
            after_dashes = true;
            continue;
        }
        if !after_dashes && text.starts_with('-') && text != "-" && !written.contains(&text) {
            return Some(text.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The dangerous list is read before the harmless one: a name in both
    /// is dangerous.
    #[test]
    fn the_dangerous_list_is_read_first() {
        let schema = Schema {
            command: "tool",
            flags: "",
            valued: "",
            long: &["install-types", "pre"],
            danger: &["--install-types", "--pre-glob"],
            mode: Mode::Standard,
        };
        assert!(long_option(&schema, "install-types", "--").is_err());
        // `--pre` abbreviates `--pre-glob` as much as it names `pre`.
        assert!(long_option(&schema, "pre", "--").is_err());
    }

    /// No option is both harmless and dangerous for one command: the
    /// engine reads the dangerous list first, and a name in both would
    /// say the schema was written carelessly.
    #[test]
    fn no_option_is_both_harmless_and_dangerous() {
        let mut both = Vec::new();
        for schema in schemas() {
            for danger in schema.danger {
                if danger.ends_with('<') {
                    // `-e<`: only the attached form of a valued option.
                    continue;
                }
                let long = danger.strip_prefix("--").or_else(|| {
                    (schema.mode == Mode::SingleDash).then(|| danger.trim_start_matches('-'))
                });
                match long {
                    Some(name) => {
                        if schema
                            .long
                            .iter()
                            .any(|entry| entry.trim_end_matches(['=', '?']) == name)
                        {
                            both.push(format!("{}: {danger}", schema.command));
                        }
                    }
                    None => {
                        let short = danger.trim_start_matches(['-', '+']);
                        let mut chars = short.chars();
                        if let (Some(c), None) = (chars.next(), chars.next()) {
                            if schema.flags.contains(c) || schema.valued.contains(c) {
                                both.push(format!("{}: {danger}", schema.command));
                            }
                        } else if schema.long.contains(danger) {
                            both.push(format!("{}: {danger}", schema.command));
                        }
                    }
                }
            }
        }
        for danger in FIND_DANGER {
            if FIND_PRIMARIES.iter().any(|(name, _)| name == danger) {
                both.push(format!("find: {danger}"));
            }
        }
        assert!(both.is_empty(), "harmless and dangerous at once: {both:#?}");
    }
}
