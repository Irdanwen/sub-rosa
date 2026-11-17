//! What a mirror may say, field by field. Each `safe_*` function is the
//! writer's way to make a field and the receiver's test of one: a received
//! value is admitted only when the function leaves it as it is.
//!
//! The rules are closed and fail closed. A title, a project or a model that
//! carries any path mark is dropped whole, not cleaned; a file name is a
//! relative path whose every segment is checked; a model or a tool is a
//! short word over a closed alphabet.

use super::{MAX_MODEL_CHARS, MAX_NAME_CHARS, MAX_PROJECT_CHARS, MAX_TITLE_CHARS, MAX_TOOL_CHARS};

/// Every character a path separator could be written with, the look-alikes
/// included (fullwidth solidus, division slash, fraction slash, big solidus
/// and their backslash cousins).
const SLASHES: &[char] = &[
    '/', '\\', '\u{FF0F}', '\u{FF3C}', '\u{2215}', '\u{2216}', '\u{2044}', '\u{29F8}', '\u{29F9}',
];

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

/// Whether `text` carries a mark of a path: any slash, any `~`, a home
/// variable or a `file:` address. A title, a project or a model with one is
/// dropped whole.
pub fn has_path_marks(text: &str) -> bool {
    let lower = text.to_lowercase();
    text.contains(SLASHES) || text.contains('~') || PATH_WORDS.iter().any(|w| lower.contains(w))
}

/// Phrases that announce a secret whatever follows them.
const SECRET_WORDS: &[&str] = &[
    "password",
    "passwd",
    "passphrase",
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
    "private key",
    "private_key",
    "bearer ",
    "authorization",
    "token=",
    "token:",
    "-----begin",
];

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

/// Whether `text` holds what looks like a credential: a phrase that
/// announces one, a provider's token prefix at the start of a word, a JSON
/// web token, a private key's header or a long opaque word.
pub fn has_secret(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if SECRET_WORDS.iter().any(|word| lower.contains(word)) || has_token_prefix(text) {
        return true;
    }
    text.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+' | '=')))
        .any(looks_like_token)
}

fn clip(text: &str, chars: usize) -> String {
    text.chars().take(chars).collect()
}

/// A run's title as a mirror carries it: the first line of its chat's
/// title, bounded, and nothing at all if it carries a path mark, a secret or
/// a control character.
pub fn safe_title(title: &str) -> String {
    let line = title.lines().next().unwrap_or_default().trim();
    if has_path_marks(line) || has_secret(line) || line.chars().any(char::is_control) {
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
        || path.contains(|c: char| c != '/' && SLASHES.contains(&c))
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
