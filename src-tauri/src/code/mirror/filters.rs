//! What a mirror may say, field by field. Each `safe_*` function is the
//! writer's way to make a field and the receiver's test of one: a received
//! value is admitted only when the function leaves it as it is.
//!
//! The rules are closed and fail closed. A title, a project or a model that
//! carries any path mark is dropped whole, not cleaned; a file name is a
//! relative path whose every segment is checked; a model or a tool is a
//! short word over a closed alphabet.

use super::{MAX_MODEL_CHARS, MAX_NAME_CHARS, MAX_PROJECT_CHARS, MAX_TITLE_CHARS, MAX_TOOL_CHARS};

/// What a character is, as a path separator: `Slash` for `/` and its
/// look-alikes, `Backslash` for `\\` and its look-alikes. The look-alikes are
/// not a list of ours: a character is a separator when Unicode's own
/// confusable table (UTS #39, `unicode-security`) reads it as one, so the
/// box-drawing diagonal U+2571, the Philippine mark U+1735, the fullwidth
/// and the fraction slashes and every one the table learns later are caught
/// (L82). The compatibility form (NFKC) was tried as a second source and
/// found to add nothing: every character it turns into a slash the table
/// already reads as one (measured over the whole code space).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Separator {
    Slash,
    Backslash,
}

fn separator_of(c: char) -> Option<Separator> {
    match c {
        '/' => return Some(Separator::Slash),
        '\\' => return Some(Separator::Backslash),
        // Plain ASCII is never a look-alike of a separator.
        c if c.is_ascii() => return None,
        _ => {}
    }
    let mut buffer = [0_u8; 4];
    let alone: &str = c.encode_utf8(&mut buffer);
    // A look-alike reads as the separator and nothing else: `c/o` (U+2105)
    // reads as three characters, and is not a slash.
    let only = |text: String| match text.as_str() {
        "/" => Some(Separator::Slash),
        "\\" => Some(Separator::Backslash),
        _ => None,
    };
    only(unicode_security::confusable_detection::skeleton(alone).collect())
}

/// Words that name a home or a path however they are spelled.
const PATH_WORDS: &[&str] = &[
    "$home",
    "${home}",
    "%userprofile%",
    "%homepath%",
    "%homedrive%",
    "%appdata%",
    "file:",
];

/// Whether `text` carries a mark of a path: any slash or look-alike, any
/// `~`, a home variable or a `file:` address. A project, a model or a name
/// with one is dropped whole (a folder's name never holds a separator). A
/// title is judged by [`title_has_path_marks`], which lets `CI/CD` through.
pub fn has_path_marks(text: &str) -> bool {
    let lower = text.to_lowercase();
    text.chars().any(|c| separator_of(c).is_some())
        || text.contains('~')
        || PATH_WORDS.iter().any(|w| lower.contains(w))
}

/// The first folders of a path that a person names a place by: a word of
/// this list before a separator is a path even with one separator only
/// (`Users/morgan`). Closed, and short on purpose: the separators carry
/// the rule, this only catches the relative spelling of a root.
const ROOT_FOLDERS: &[&str] = &[
    "users",
    "home",
    "usr",
    "var",
    "etc",
    "tmp",
    "opt",
    "private",
    "volumes",
    "library",
    "windows",
    "mnt",
    "root",
    "srv",
    "system",
    "applications",
    "documents and settings",
];

/// Characters a word is wrapped in without being part of its path.
const WRAPPERS: &[char] = &[
    '"', '\'', '(', ')', '[', ']', '{', '}', '<', '>', ',', ';', '`', '*', '!', '?',
];

/// Whether one whitespace-delimited word of a title is a path.
fn word_is_path(word: &str) -> bool {
    let word = word.trim_matches(WRAPPERS);
    let lower = word.to_lowercase();
    if PATH_WORDS.iter().any(|w| lower.contains(w)) {
        return true;
    }
    // A home: `~`, `~/x`, `~user`; not an approximation (`~5`).
    if let Some(rest) = word.strip_prefix('~') {
        if !rest.starts_with(|c: char| c.is_ascii_digit()) {
            return true;
        }
    }
    let marks: Vec<(usize, Separator)> = word
        .char_indices()
        .filter_map(|(at, c)| separator_of(c).map(|kind| (at, kind)))
        .collect();
    if marks.is_empty() {
        return false;
    }
    // A backslash is a Windows path, a share, `DOMAIN\user`: never prose.
    if marks.iter().any(|(_, kind)| *kind == Separator::Backslash) {
        return true;
    }
    let segments: Vec<&str> = word.split(|c| separator_of(c).is_some()).collect();
    // Leading or trailing separator, two or more, an empty or dotted
    // segment, a drive or a scheme: a path. `CI/CD`, `I/O`, `and/or` and
    // `24/7` are one separator between two plain words.
    if marks.len() >= 2
        || segments.len() != 2
        || segments.iter().any(|segment| segment.is_empty())
        || segments
            .iter()
            .any(|segment| matches!(*segment, "." | ".."))
        || segments[0].ends_with(':')
        || word.contains(':')
    {
        return true;
    }
    // One separator: a root folder's name before it, or a file name after
    // it (`src/main.rs`, a dot and a short extension).
    let first = segments[0].to_lowercase();
    let last = segments[1];
    ROOT_FOLDERS.contains(&first.as_str())
        || last
            .rsplit_once('.')
            .is_some_and(|(stem, ext)| !stem.is_empty() && (1..=5).contains(&ext.len()))
}

/// Whether a title carries a path: a word of it that is one (a root, a
/// home, a drive, two separators or more, a file name), or a home variable.
/// A single separator between two words (`Fix CI/CD pipeline`) is prose.
pub fn title_has_path_marks(text: &str) -> bool {
    text.split_whitespace().any(word_is_path)
}

/// Phrases that announce a secret whatever follows them.
const SECRET_WORDS: &[&str] = &[
    "secret=",
    "secret:",
    "secret_key",
    "secret_access",
    "client_secret",
    "api_key",
    "apikey",
    "api-key",
    "access_key",
    "access-key",
    "private_key",
    "bearer ",
    "token=",
    "token:",
    "-----begin",
];

/// Names of a credential, in the six languages the app speaks (English,
/// French, German, Italian, Spanish, Brazilian Portuguese), written
/// lowercase with their accents folded (`contrasena`, `schlussel`): the
/// text is folded the same way before it is read (L82). A name is read
/// at the start of a word, with whatever ends the word (`passwords`,
/// `passwort`).
const SECRET_NAMES: &[&str] = &[
    // English
    "password",
    "passwd",
    "passphrase",
    "passcode",
    "authorization",
    "private key",
    "secret key",
    // French
    "mot de passe",
    "mots de passe",
    "mdp",
    "phrase secrete",
    "code secret",
    "cle secrete",
    "cle privee",
    "cle d'api",
    "cle api",
    "autorisation",
    // German
    "passwort",
    "kennwort",
    "geheimschlussel",
    "geheimer schlussel",
    "privater schlussel",
    "api-schlussel",
    // Italian
    "parola d'ordine",
    "chiave segreta",
    "chiave privata",
    "chiave api",
    // Spanish
    "contrasena",
    "clave secreta",
    "clave privada",
    "clave de api",
    "clave api",
    // Brazilian Portuguese
    "senha",
    "palavra-passe",
    "palavra passe",
    "chave secreta",
    "chave privada",
    "chave de api",
    "chave api",
];

/// Words that say what a name is: `password is x`, `mot de passe est x`,
/// `Passwort ist x`, `la password e x`, `la contrasena es x`, `a senha e x`.
/// An accented `é` or `è` standing alone is Italian's and Portuguese's
/// "is": [`folded`] writes it `est`. An unaccented `e` is "and" there.
const IS_WORDS: &[&str] = &["is", "est", "ist", "es", "era", "was", "sera", "wird"];

/// Lowercase, accents folded (`é` is `e`, `ü` is `u`, `ñ` is `n`, `ß` is
/// `ss`): what [`SECRET_NAMES`] are written in.
fn folded(text: &str) -> String {
    use unicode_normalization::UnicodeNormalization as _;
    use unicode_properties::{GeneralCategory, UnicodeGeneralCategory as _};
    let lower = text.to_lowercase();
    let chars: Vec<char> = lower.nfc().collect();
    let mut standing = String::with_capacity(lower.len());
    for (at, c) in chars.iter().enumerate() {
        let alone = |other: Option<&char>| other.is_none_or(|n| !n.is_alphanumeric());
        if matches!(c, '\u{e9}' | '\u{e8}')
            && alone(at.checked_sub(1).and_then(|i| chars.get(i)))
            && alone(chars.get(at + 1))
        {
            standing.push_str("est");
        } else {
            standing.push(*c);
        }
    }
    standing
        .nfd()
        .filter(|c| c.general_category() != GeneralCategory::NonspacingMark)
        .collect::<String>()
        .replace('\u{df}', "ss")
        .replace(['\u{2019}', '\u{2018}'], "'")
}

/// How a credential's name stands in `text`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mention {
    /// Not there.
    Absent,
    /// Named, with nothing after it that gives one: prose about passwords.
    Named,
    /// Named and given: a value follows (`password: x`, `password is x`,
    /// `password hunter2`).
    Given,
}

/// The strongest mention of a credential's name in `text`: a name at the
/// start of a word, then what follows it. A value follows when the next
/// mark is `:`, `=` or a quote; when an "is" word and any word come next;
/// or when the next word holds a digit or a symbol. `Reset password flow`
/// names one, gives none.
fn mention(text: &str) -> Mention {
    let folded = folded(text);
    let mut found = Mention::Absent;
    for name in SECRET_NAMES {
        for (at, _) in folded.match_indices(name) {
            let starts = folded[..at]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_alphanumeric());
            if !starts {
                continue;
            }
            // The word the name ends in (`passwords`, `passwort`).
            let after = &folded[at + name.len()..];
            let rest = after.trim_start_matches(|c: char| c.is_alphanumeric());
            let rest = rest.trim_start();
            if rest.starts_with([':', '=', '"', '\'', '`']) {
                return Mention::Given;
            }
            let mut words = rest.split_whitespace();
            let next = words.next().unwrap_or_default();
            let after_next = words.next();
            let is_word = IS_WORDS.contains(&next.trim_matches(|c: char| !c.is_alphanumeric()));
            let has_symbol = next.chars().any(|c| {
                c.is_ascii_digit()
                    || (!c.is_alphanumeric() && !matches!(c, '-' | '\'' | ',' | '.' | ')' | '('))
            });
            if (is_word && after_next.is_some()) || has_symbol {
                return Mention::Given;
            }
            found = Mention::Named;
        }
    }
    found
}

/// Prefixes of credentials the common providers issue, matched at the start
/// of a word only (`task-board` does not start with `sk-`).
const TOKEN_PREFIXES: &[&str] = &[
    "cdm_",
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "sk-",
    "sk_live_",
    "sk_test_",
    "rk_live_",
    "xoxa-",
    "xoxb-",
    "xoxp-",
    "xoxr-",
    "xoxs-",
    "glpat-",
    "npm_",
    "hf_",
    "AIza",
    "AKIA",
    "ASIA",
    "ya29.",
];

/// Whether a provider's prefix starts a word anywhere in `text`: at its
/// start or after a character that is not a letter or a digit
/// (`token_cdm_…` holds one, `task-board` does not), followed by at least
/// eight characters of a key.
fn has_token_prefix(text: &str) -> bool {
    TOKEN_PREFIXES.iter().any(|prefix| {
        text.match_indices(prefix).any(|(at, _)| {
            let starts = text[..at]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_ascii_alphanumeric());
            let rest = text[at + prefix.len()..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
                .count();
            starts && rest >= 8
        })
    })
}

fn looks_like_token(word: &str) -> bool {
    // A JSON web token: three base64url parts, the header first.
    if word.starts_with("eyJ") && word.matches('.').count() >= 2 {
        return true;
    }
    // A long opaque part: 24 characters or more between separators, digits
    // and letters mixed (a hex digest, a base64 secret). Names joined by
    // dashes (`meta-llama-3-3-70b-instruct`) have short parts.
    word.split(['-', '_', '.']).any(|part| {
        let part = part.trim_end_matches('=');
        part.len() >= 24
            && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '+')
            && part.chars().any(|c| c.is_ascii_digit())
            && part.chars().any(|c| c.is_ascii_alphabetic())
    })
}

/// Whether `text` holds what looks like a credential, without counting a
/// mere mention of one's name: a phrase that announces one, a provider's
/// token prefix at the start of a word, a JSON web token, a private key's
/// header or a long opaque word.
fn has_secret_value(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if SECRET_WORDS.iter().any(|word| lower.contains(word)) || has_token_prefix(text) {
        return true;
    }
    text.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+' | '=')))
        .any(looks_like_token)
}

/// Whether `text` holds what looks like a credential: [`has_secret_value`],
/// or the name of one anywhere (`password`, `mot de passe`, `contrasena`,
/// `Passwort`…): a field that mentions a credential is not carried.
pub fn has_secret(text: &str) -> bool {
    has_secret_value(text) || mention(text) != Mention::Absent
}

/// What a title may not hold: a credential, or a credential given. A title
/// that only talks about one (`Reset password flow`) is a title.
fn title_has_secret(text: &str) -> bool {
    has_secret_value(text) || mention(text) == Mention::Given
}

fn clip(text: &str, chars: usize) -> String {
    text.chars().take(chars).collect()
}

/// A run's title as a mirror carries it: the first line of its chat's
/// title, bounded, and nothing at all if it carries a path mark, a secret or
/// a control character.
pub fn safe_title(title: &str) -> String {
    let line = title.lines().next().unwrap_or_default().trim();
    if title_has_path_marks(line) || title_has_secret(line) || line.chars().any(char::is_control) {
        return String::new();
    }
    clip(line, MAX_TITLE_CHARS)
}

/// A project's name as a mirror carries it: one folder name, bounded, and
/// empty when it is not safe to show (a path mark, `.` or `..`, a colon, a
/// secret, a control character). Empty is a name too: the run still has a
/// mirror.
pub fn safe_project(name: &str) -> String {
    let name = name.trim();
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains(':')
        || has_path_marks(name)
        || has_secret(name)
        || name.chars().any(char::is_control)
    {
        return String::new();
    }
    clip(name, MAX_PROJECT_CHARS)
}

/// The folder's last name, which is all a mirror says of where a run works.
pub fn project_name(folder: &str) -> String {
    // The separators a file system knows; a look-alike stays in the name,
    // which `safe_project` then refuses.
    let last = folder
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default();
    safe_project(last)
}

/// A file name of a step as the digest may carry it: a relative path inside
/// the folder, each segment a plain name (not empty, not `.` or `..`, not
/// starting with `~`, `$` or `%`, no colon, no backslash or look-alike
/// slash), bounded, no secret. `None` for anything else.
pub fn safe_relative(path: &str) -> Option<String> {
    if path.is_empty()
        || path != path.trim()
        || path.chars().count() > MAX_NAME_CHARS
        || path.chars().any(char::is_control)
        || path.chars().any(|c| c != '/' && separator_of(c).is_some())
        || path.contains(':')
        || has_secret(path)
    {
        return None;
    }
    let plain = |segment: &str| {
        !segment.is_empty()
            && segment != "."
            && segment != ".."
            && !segment.starts_with(['~', '$', '%'])
    };
    path.split('/').all(plain).then(|| path.to_string())
}

/// A word over a closed alphabet, bounded: what a model id or a tool name
/// may be. `None` for anything else.
fn word(text: &str, max: usize, extra: &[char]) -> Option<String> {
    (!text.is_empty()
        && text.chars().count() <= max
        && text.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') || extra.contains(&c)
        })
        && !has_secret(text))
    .then(|| text.to_string())
}

/// A model id as a mirror carries it.
pub fn safe_model(model: &str) -> Option<String> {
    word(model, MAX_MODEL_CHARS, &['+'])
}

/// A tool name as a step of the digest carries it.
pub fn safe_tool(tool: &str) -> Option<String> {
    word(tool, MAX_TOOL_CHARS, &[':'])
}

/// A device id as a mirror carries it.
pub fn safe_device(device: &str) -> bool {
    word(device, 64, &[]).is_some_and(|d| !d.contains('.'))
}

/// Whether `text` is an RFC 3339 time from 2020 to [`super::MAX_AHEAD_MINUTES`]
/// from now: what a mirror's times may be (a later one would pin it at the
/// top of a list).
pub fn is_time(text: &str) -> bool {
    let Ok(at) = chrono::DateTime::parse_from_rfc3339(text) else {
        return false;
    };
    let at = at.with_timezone(&chrono::Utc);
    let floor = chrono::DateTime::from_timestamp(1_577_836_800, 0);
    floor.is_some_and(|floor| at >= floor)
        && at <= chrono::Utc::now() + chrono::Duration::minutes(super::MAX_AHEAD_MINUTES)
        && text.len() <= 40
}
