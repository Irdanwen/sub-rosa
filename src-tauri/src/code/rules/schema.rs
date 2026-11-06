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

/// What a word of a command is to the command (ADR-0126, third
/// addendum): the one reading every other part of the engine (paths,
/// `external_directory`, the protection of `.git`, read or write) uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// A file or folder the command reads.
    Read,
    /// A file or folder the command writes, or writes into.
    Write,
    /// A path whose entry itself the command changes (removes, moves, sets
    /// its mode), or one whose role is unknown: the strictest role.
    Entry,
    /// A pattern, a script or a filter.
    Pattern,
    /// Text the command prints or a name it looks up.
    Text,
    /// A number, a count, a mode.
    Value,
}

/// One word, or the value attached to an option word, and its role.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Arg {
    pub index: usize,
    pub role: Role,
    /// The value when it is attached to its option (`-f/x`, `--file=x`).
    pub text: Option<String>,
}

/// A command read against its schema.
#[derive(Clone, Debug, Default)]
pub struct Reading {
    pub floors: Vec<Floor>,
    /// Whether a schema read it (an allow may then decide it).
    pub described: bool,
    pub args: Vec<Arg>,
    /// The options read, by their full name (`-s`, `--symbolic`): every
    /// other reading of a command's options asks this one.
    pub options: Vec<String>,
    /// The operands, by their place in the words.
    pub operands: Vec<usize>,
    /// The options' values: the option, and its text when known now.
    pub values: Vec<(String, Option<String>)>,
    /// The link the command makes, when it makes one (`ln`, `cp -l`,
    /// `cp -s`).
    pub link: Option<Link>,
}

/// The kind of link a command makes, read from its options.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Symbolic,
    /// A hard link, or a link of a kind the options leave in doubt: the
    /// source gets a second name.
    Hard,
}

/// What [`read`] finds, without the roles.
#[must_use]
pub fn check(words: &[Word]) -> (Vec<Floor>, bool) {
    let reading = read(words);
    (reading.floors, reading.described)
}

/// A word written the way Windows names files (`C:\x`, `\\server`,
/// `\\?\`): not a POSIX path, so never understood.
fn windows_shaped(text: &str) -> bool {
    text.contains('\\')
        || (text.len() >= 2
            && text.as_bytes()[1] == b':'
            && text.as_bytes()[0].is_ascii_alphabetic())
}

/// Reads one command: its floors and the role of each of its words. A path
/// (a word of role read, written or entry) written the way Windows names
/// files is not understood.
#[must_use]
pub fn read(words: &[Word]) -> Reading {
    let mut reading = read_words(words);
    let windows: Vec<String> = reading
        .args
        .iter()
        .filter(|arg| matches!(arg.role, Role::Read | Role::Write | Role::Entry))
        .filter_map(|arg| {
            arg.text
                .clone()
                .or_else(|| words.get(arg.index).and_then(Word::lit).map(str::to_string))
        })
        .filter(|text| windows_shaped(text))
        .collect();
    for text in windows {
        reading.floors.push(Floor::new("windows_path", text));
    }
    reading
}

fn read_words(words: &[Word]) -> Reading {
    let mut reading = Reading {
        described: true,
        ..Reading::default()
    };
    if words.is_empty() {
        return reading;
    }
    if is_program_path(&words[0]) {
        free_words(&words[1..], &mut reading.floors);
        // A project's program: its own words, whose role no one knows.
        for (at, word) in words.iter().enumerate().skip(1) {
            if !word.shown().starts_with('-') {
                reading.args.push(Arg {
                    index: at,
                    role: Role::Write,
                    text: None,
                });
            }
        }
        return reading;
    }
    let Some((schema, start)) = schema_for(words) else {
        // No schema: computed words and globs are still not understood,
        // and every operand is written, as far as anyone knows.
        free_words(&words[1..], &mut reading.floors);
        reading.described = false;
        for (at, word) in words.iter().enumerate().skip(1) {
            match word.lit() {
                Some(text) if text.starts_with('-') => {
                    if let Some((_, value)) = text.split_once('=') {
                        if super::paths::looks_like_path(value) {
                            reading.args.push(Arg {
                                index: at,
                                role: Role::Entry,
                                text: Some(value.to_string()),
                            });
                        }
                    }
                }
                _ => reading.args.push(Arg {
                    index: at,
                    role: Role::Entry,
                    text: None,
                }),
            }
        }
        return reading;
    };
    let rest = &words[start..];
    let mut parsed = Parsed::default();
    match schema.mode {
        Mode::Exact => {
            if let Some(first) = rest.first() {
                reading
                    .floors
                    .push(Floor::new("option_unknown", first.shown()));
            }
        }
        Mode::Operands => {
            free_words(rest, &mut reading.floors);
            for (at, word) in rest.iter().enumerate() {
                if let Word::Lit(text) = word {
                    if text.len() > 1
                        && text.starts_with('-')
                        && !schema.long.contains(&text.as_str())
                    {
                        reading
                            .floors
                            .push(Floor::new("option_unknown", text.clone()));
                        continue;
                    }
                }
                parsed.operands.push(at);
            }
        }
        Mode::Find => find(rest, &mut reading.floors, &mut parsed),
        Mode::Text => {
            parsed.operands.extend(0..rest.len());
        }
        Mode::Standard | Mode::Program | Mode::SingleDash => {
            standard(schema, rest, &mut reading.floors, &mut parsed);
        }
    }
    roles(schema, start, rest, &parsed, &mut reading);
    reading
}

/// What the option reader found, by position in the words after the
/// command's name.
#[derive(Default)]
struct Parsed {
    operands: Vec<usize>,
    /// Option values: the position of the word that holds it, the option
    /// (`-f`, `--file`), and the value when attached.
    values: Vec<(usize, String, Option<String>)>,
    /// Options seen, by their full name.
    options: Vec<String>,
    /// After the program of a `Program` command: its own words.
    program_rest: Option<usize>,
}

/// The roles of a command's operands and option values, from its line of
/// [`super::schema_roles::ROLES`]. A command with no line, or an operand
/// past what its line describes, takes the strictest role, `Entry`.
fn roles(schema: &Schema, start: usize, rest: &[Word], parsed: &Parsed, reading: &mut Reading) {
    let line = super::schema_roles::roles_of(schema.command);
    let given_by_option = parsed
        .options
        .iter()
        .any(|option| line.pattern_by.contains(&option.as_str()));
    let mut tokens: Vec<&str> = line.operands.split_whitespace().collect();
    // An interpreter whose program no option gives: its first operand is
    // its script. None, or one that names the standard input, and the code
    // comes from the input: `python3 <<EOF`, `echo x | node`,
    // `python3 /dev/stdin`. The code written in the line is asked about,
    // and so is the code it feeds.
    if tokens.first() == Some(&"S") && !given_by_option {
        let script = parsed.operands.first().and_then(|at| rest.get(*at));
        let from_input = match script {
            None => true,
            Some(Word::Lit(text)) => {
                text == "-" || text == "/dev/stdin" || text.starts_with("/dev/fd/")
            }
            Some(_) => false,
        };
        if from_input {
            reading.floors.push(Floor::new(
                "interpreter_input",
                script.map(Word::shown).unwrap_or_default(),
            ));
        }
    }
    if given_by_option && matches!(tokens.first(), Some(&"P" | &"S")) {
        tokens.remove(0);
    }
    let in_place = schema.command == "sed"
        && parsed
            .options
            .iter()
            .any(|o| o == "-i" || o == "--in-place");
    // The link the command makes, from the options this reading found
    // (a cluster read letter by letter, stopping at an option that takes a
    // value: `-Ss` is `-S s`, a suffix, not `-s`). A hard link gives the
    // source a second name: written as far as the rules know. In doubt, a
    // link is hard.
    let option = |names: &[&str]| parsed.options.iter().any(|o| names.contains(&o.as_str()));
    reading.link = match schema.command {
        "ln" if option(&["-s", "--symbolic"]) => Some(Link::Symbolic),
        "ln" => Some(Link::Hard),
        "cp" if option(&["-l", "--link"]) => Some(Link::Hard),
        "cp" if option(&["-s", "--symbolic-link"]) => Some(Link::Symbolic),
        _ => None,
    };
    let symbolic = reading.link == Some(Link::Symbolic);
    let hard = reading.link == Some(Link::Hard);
    reading.options = parsed.options.clone();
    reading.operands = parsed.operands.iter().map(|at| start + at).collect();
    for (at, option, attached) in &parsed.values {
        let text = attached
            .clone()
            .or_else(|| rest.get(*at).and_then(Word::lit).map(str::to_string));
        reading.values.push((option.clone(), text));
    }
    let count = parsed.operands.len();
    for (n, &at) in parsed.operands.iter().enumerate() {
        let mut role = operand_role(&tokens, n, count);
        if (in_place || hard) && role == Role::Read {
            role = Role::Write;
        }
        // A symbolic link's relative target: asked about by the shell's
        // reading (`link_created`), never resolved from here.
        if symbolic && role == Role::Read && !rest[at].lit().is_some_and(|t| t.starts_with('/')) {
            role = Role::Text;
        }
        reading.args.push(Arg {
            index: start + at,
            role,
            text: None,
        });
    }
    if let Some(from) = parsed.program_rest {
        // The program's own words: their role is the program's.
        for (at, word) in rest.iter().enumerate().skip(from) {
            if !word.shown().starts_with('-') {
                reading.args.push(Arg {
                    index: start + at,
                    role: Role::Write,
                    text: None,
                });
            }
        }
    }
    for (at, option, attached) in &parsed.values {
        // An option's value computed when the command runs: one word when
        // quoted (`-m "$(cat msg)"`), its role judges it; unquoted, bash
        // splits it into words that may be operands (`head -n $x` with
        // `x='1 /etc/passwd'`), so it is not understood. A glob neither.
        if attached.is_none() {
            match rest.get(*at) {
                Some(word @ Word::Dyn(dynamic))
                    if !(dynamic.source.len() >= 2
                        && dynamic.source.starts_with('"')
                        && dynamic.source.ends_with('"')) =>
                {
                    reading
                        .floors
                        .push(Floor::new("computed_word", word.shown()));
                }
                Some(Word::Glob(text)) => {
                    reading.floors.push(Floor::new("glob_word", text.clone()))
                }
                _ => {}
            }
        }
        let value = attached
            .clone()
            .or_else(|| rest.get(*at).map(|w| w.shown().to_string()));
        let role = if line.reads.contains(&option.as_str()) {
            Role::Read
        } else if line.writes.contains(&option.as_str()) {
            Role::Write
        } else if value.as_deref().is_some_and(super::paths::looks_like_path) {
            // A value no line names, written like a path: read as one.
            Role::Read
        } else {
            Role::Value
        };
        reading.args.push(Arg {
            index: start + at,
            role,
            text: attached.clone(),
        });
    }
}

/// The role of the `n`-th of `count` operands under a line's tokens
/// (`R*`, `P R*`, `R W`, `R* W`, `D*`); past them, the strictest role.
fn operand_role(tokens: &[&str], n: usize, count: usize) -> Role {
    let parse = |token: &str| match token.trim_end_matches('*') {
        "R" => Role::Read,
        "P" => Role::Pattern,
        "T" => Role::Text,
        "V" => Role::Value,
        "W" => Role::Write,
        "S" => Role::Read,
        _ => Role::Entry,
    };
    let Some(at) = tokens.iter().position(|t| t.ends_with('*')) else {
        return tokens.get(n).map_or(Role::Entry, |t| parse(t));
    };
    let after = tokens.len() - at - 1;
    if n < at {
        parse(tokens[n])
    } else if count >= after && n >= count - after {
        parse(tokens[at + 1 + (n - (count - after))])
    } else {
        parse(tokens[at])
    }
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

fn standard(schema: &Schema, words: &[Word], floors: &mut Vec<Floor>, parsed: &mut Parsed) {
    let mut i = 0;
    let mut operands_only = false;
    while i < words.len() {
        let word = &words[i];
        i += 1;
        // A computed word or a glob is never understood; it is still an
        // operand where it stands, so the path it may name is judged too
        // (and named on the card) when its role is a path's.
        let text = match word {
            Word::Dyn(_) => {
                floors.push(Floor::new("computed_word", word.shown()));
                parsed.operands.push(i - 1);
                continue;
            }
            Word::Glob(text) => {
                floors.push(Floor::new("glob_word", text.clone()));
                parsed.operands.push(i - 1);
                continue;
            }
            Word::Lit(text) => text.as_str(),
        };
        if operands_only || text == "-" || !text.starts_with('-') {
            parsed.operands.push(i - 1);
            if schema.mode == Mode::Program && !operands_only {
                // The program: what follows is its own.
                free_words(&words[i..], floors);
                parsed.program_rest = Some(i);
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
                    let full = format!("{dash}{}", entry.trim_end_matches(['=', '?']));
                    parsed.options.push(full.clone());
                    if entry.ends_with("==") {
                        // `--arg name value`: a name, then a value.
                        parsed.values.push((i + 1, full, None));
                        i += 2;
                    } else if entry.ends_with('=') {
                        match value {
                            Some(value) => {
                                parsed.values.push((i - 1, full, Some(value.to_string())))
                            }
                            None => {
                                parsed.values.push((i, full, None));
                                i += 1;
                            }
                        }
                    } else if entry.ends_with('?') {
                        if let Some(value) = value {
                            parsed.values.push((i - 1, full, Some(value.to_string())));
                        }
                    } else if value.is_some() {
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
                parsed.options.push(short.clone());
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
                parsed.options.push(short);
                continue;
            }
            if schema.valued.contains(*c) {
                parsed.options.push(short.clone());
                if attached {
                    let value: String = cluster[at + 1..].iter().collect();
                    parsed.values.push((i - 1, short.clone(), Some(value)));
                } else {
                    parsed.values.push((i, short.clone(), None));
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
                    parsed.program_rest = Some(i);
                    return;
                }
                break;
            }
            floors.push(Floor::new("option_unknown", short));
            break;
        }
    }
}

fn find(words: &[Word], floors: &mut Vec<Floor>, parsed: &mut Parsed) {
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
        parsed.operands.push(i);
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
            Some((name, takes)) => {
                for _ in 0..*takes {
                    parsed.values.push((i, (*name).to_string(), None));
                    i += 1;
                }
            }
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
