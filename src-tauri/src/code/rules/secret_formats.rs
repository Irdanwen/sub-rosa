//! The secret values of a secret file, read the way its format writes them
//! (lot C3.5, sixth pass, ADR-0126 addendum of 2026-11-10, D1a and D1d).
//! The format comes from the agent's table of names
//! (`secret_names::format_of`), and the rule fails closed (ADR-0126
//! addendum of 2026-11-10, the exact rule): every element of a secret
//! file is kept (a value whole; an address whole, its authority, each
//! `k=v` value whole and each piece; each piece cut on blanks; each as
//! written and decoded from percent escapes) from eight characters, four in
//! a field named as a secret. Only a closed list of forms, compared on the
//! whole element, leaves one out ([`excluded_form`]), and never in a field
//! named as a secret. A format not known, or a file that does not read as
//! its format, keeps the tokens of high entropy only, and the log says so.

use std::path::Path;

use base64::Engine as _;

use super::secret_names::{format_of, Format};

/// The shortest value kept, in characters (ADR-0126, 2026-11-10: a common
/// minimum for a password; shorter, the values of a real secret file are
/// flags, ports and hosts, which would refuse ordinary text). A shorter
/// password, a PIN, or a password made of dictionary words is not kept.
pub const MIN_VALUE_CHARS: usize = 8;

/// A token is of high entropy from this length...
pub const ENTROPY_MIN_CHARS: usize = 16;
/// ...and this many bits per character (Shannon), measured
/// (`the_false_positives_are_measured_on_real_repositories`).
pub const ENTROPY_MIN_BITS: f64 = 3.5;

/// The shortest value kept in a field whose name says a secret (and in a
/// secret position: a password, a token): only the length counts there.
pub const NAMED_MIN_CHARS: usize = 4;

/// A scheme alone (`https`, `postgres`): the one piece of an address that
/// names no place and holds nothing. Part of the closed list of
/// [`excluded_form`].
const SCHEMES: &[&str] = &[
    "http",
    "https",
    "ws",
    "wss",
    "ftp",
    "ftps",
    "sftp",
    "ssh",
    "git",
    "file",
    "s3",
    "postgres",
    "postgresql",
    "mysql",
    "mariadb",
    "redis",
    "rediss",
    "mongodb",
    "mongodb+srv",
    "amqp",
    "amqps",
    "smtp",
    "smtps",
    "ldap",
    "ldaps",
    "sqlite",
    "jdbc",
    "mssql",
    "sqlserver",
];

/// What the extraction of one file found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Extraction {
    pub values: Vec<String>,
    /// The file read as its format (else: tokens of high entropy only).
    pub recognized: bool,
}

/// The secret values of the file named `path`, whose text is `text`.
#[must_use]
pub fn extract(path: &Path, text: &str) -> Extraction {
    extract_as(format_of(path), text, MIN_VALUE_CHARS)
}

/// [`extract`] with a format given and another shortest value (for the
/// measure of the threshold).
#[must_use]
pub fn extract_as(format: Format, text: &str, min: usize) -> Extraction {
    let mut out = Kept {
        values: Vec::new(),
        min,
    };
    let recognized = match format {
        Format::Dotenv => {
            dotenv(text, &mut out);
            true
        }
        Format::Ini => {
            ini(text, &mut out);
            true
        }
        Format::Npmrc => {
            npmrc(text, &mut out);
            true
        }
        Format::Netrc => {
            netrc(text, &mut out);
            true
        }
        Format::Pgpass => {
            pgpass(text, &mut out);
            true
        }
        Format::UrlLines => {
            for line in text.lines() {
                out.value(line, false);
            }
            true
        }
        Format::Htpasswd => {
            for line in text.lines() {
                if let Some((_, hash)) = line.trim().split_once(':') {
                    out.secret(hash);
                }
            }
            true
        }
        Format::Json => match serde_json::from_str::<serde_json::Value>(text) {
            Ok(value) => {
                tree(&value, None, &mut out);
                true
            }
            Err(_) => false,
        },
        Format::Yaml => yaml(text, &mut out),
        Format::Pem => {
            pem(text, &mut out);
            true
        }
        Format::Binary => true,
        Format::Unknown => false,
    };
    if !recognized {
        tracing::info!("code rules: a secret file's format was not recognized; its tokens of high entropy are kept");
        for token in text.split(|c: char| c.is_whitespace() || "=:,;\"'()[]{}<>`".contains(c)) {
            if high_entropy(token) {
                out.secret(token);
            }
        }
    }
    Extraction {
        values: out.values,
        recognized,
    }
}

/// The values kept so far.
struct Kept {
    values: Vec<String>,
    min: usize,
}

impl Kept {
    /// A value in a secret position (a password, a token, a key): kept as a
    /// field named as a secret is.
    fn secret(&mut self, value: &str) {
        self.keep(value, true);
    }

    /// A field's value in a secret file; `named` when its field's name says
    /// a secret.
    fn value(&mut self, value: &str, named: bool) {
        self.keep(value, named);
    }

    /// The set kept for one value (ADR-0126 addendum, the exact rule): the
    /// value whole; for an address, the address whole, its authority, the
    /// value of each `k=v` of its query or fragment whole, and each piece
    /// cut on `/ ? # & = : @ ;`; a value cut on blanks, each piece; every
    /// element as written and decoded from percent escapes. Each element is
    /// then kept by [`worth_keeping`] alone.
    fn keep(&mut self, value: &str, named: bool) {
        let value = unquoted(value.trim());
        if value.contains('\n') {
            for line in value.lines() {
                let line = line.trim();
                if !(line.starts_with("-----") && line.ends_with("-----")) {
                    self.keep(line, named);
                }
            }
            let joined: String = value
                .lines()
                .filter(|line| !line.trim().starts_with("-----"))
                .collect::<String>()
                .split_whitespace()
                .collect();
            self.keep(&joined, named);
            return;
        }
        self.element(value, named);
        self.address_parts(value, named);
        if value.contains(char::is_whitespace) {
            for piece in value.split_whitespace() {
                self.element(piece, named);
                self.address_parts(piece, named);
            }
        }
    }

    /// One element, as written and decoded from percent escapes.
    fn element(&mut self, value: &str, named: bool) {
        self.push(value, named);
        let decoded = percent_decoded(value);
        if decoded != value {
            self.push(&decoded, named);
        }
    }

    fn push(&mut self, value: &str, named: bool) {
        let value = unquoted(value);
        if worth_keeping(value, self.min, named) && !self.values.iter().any(|kept| kept == value) {
            self.values.push(value.to_string());
        }
    }

    /// An address's parts (the address whole is kept by the caller): its
    /// authority, its password (a secret's position), the value of each
    /// `k=v` of its query and fragment whole (a field named as a secret by
    /// its key, or by the address's own field), and each piece.
    fn address_parts(&mut self, value: &str, named: bool) {
        let Some((_, rest)) = value.split_once("://").filter(|_| address(value)) else {
            return;
        };
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        self.element(authority, named);
        if let Some((userinfo, _)) = authority.rsplit_once('@') {
            self.element(userinfo, named);
            if let Some((_, password)) = userinfo.split_once(':') {
                self.element(password, true);
            }
        }
        let after_path = rest.find(['?', '#']).map_or("", |at| &rest[at + 1..]);
        for pair in after_path.split(['?', '#', '&', ';']) {
            if let Some((key, field)) = pair.split_once('=') {
                self.element(field, named || sensitive_key(&percent_decoded(key)));
            }
        }
        for piece in rest.split(['/', '?', '#', '&', '=', ':', '@', ';']) {
            self.element(piece, named);
        }
    }

    /// A field named `key` holding `value`. An address gives its password
    /// whatever its field's name (`DATABASE_URL`).
    fn field(&mut self, key: &str, value: &str) {
        self.value(value, sensitive_key(key));
    }
}

/// Percent escapes decoded (`%40` to `@`); the text as written when they do
/// not decode.
fn percent_decoded(text: &str) -> String {
    urlencoding::decode(text).map_or_else(|_| text.to_string(), |decoded| decoded.into_owned())
}

/// An address, the exact form: a scheme (a letter, then letters, digits,
/// `+`, `.` or `-`), `://`, and no blank.
fn address(value: &str) -> bool {
    value.split_once("://").is_some_and(|(scheme, _)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
    }) && !value.contains(char::is_whitespace)
}

fn unquoted(value: &str) -> &str {
    for quote in ['"', '\''] {
        if let Some(inner) = value
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
        {
            return inner;
        }
    }
    value
}

/// Pieces of a key's name that say a secret, looked for anywhere in it
/// (`Authorization`, `PASSWORD1`, `SECRET2`, `clientSecret`). A name only
/// ever adds: a field whose name says a secret keeps its value whatever
/// its form. No name leaves a value out, so a piece found by chance
/// (`monkey`) keeps a value, it never loses one.
const SECRET_NAME_PIECES: &[&str] = &[
    "secret",
    "pass",
    "pwd",
    "token",
    "auth",
    "credential",
    "private",
    "signature",
    "signing",
    "salt",
    "cookie",
    "session",
    "key",
    "bearer",
    "jwt",
    "dsn",
];

/// A key whose name says a secret ([`SECRET_NAME_PIECES`], without case).
#[must_use]
pub fn sensitive_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    SECRET_NAME_PIECES.iter().any(|piece| key.contains(piece))
}

/// Shannon's bits per character.
fn bits(value: &str) -> f64 {
    let mut counts = std::collections::HashMap::new();
    for c in value.chars() {
        *counts.entry(c).or_insert(0usize) += 1;
    }
    let len = value.chars().count() as f64;
    counts
        .values()
        .map(|&n| {
            let p = n as f64 / len;
            -p * p.log2()
        })
        .sum()
}

/// A token as a machine makes it: long, varied, with a digit or both cases.
#[must_use]
pub fn high_entropy(value: &str) -> bool {
    let chars = value.chars().count();
    if chars < ENTROPY_MIN_CHARS || value.chars().any(char::is_whitespace) {
        return false;
    }
    let digit = value.chars().any(|c| c.is_ascii_digit());
    let upper = value.chars().any(|c| c.is_ascii_uppercase());
    let lower = value.chars().any(|c| c.is_ascii_lowercase());
    (digit || (upper && lower)) && bits(value) >= ENTROPY_MIN_BITS && !public_value(value)
}

/// A value public by its shape: a cloud region, a public client
/// identifier, an ARN, a host name, an email address, a path.
fn public_value(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    let region = cloud_region(&lower);
    let host = lower.contains('.')
        && lower
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-')
        && lower
            .split('.')
            .next_back()
            .is_some_and(|tld| tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_lowercase()));
    let email = lower.split_once('@').is_some_and(|(user, domain)| {
        !user.is_empty() && domain.contains('.') && !domain.contains(':')
    });
    region
        || host
        || email
        || lower.ends_with(".apps.googleusercontent.com")
        || (lower.starts_with("arn:") && !lower.contains('/'))
        || lower.starts_with('/')
        || lower.starts_with("./")
        || lower.starts_with("~/")
}

/// A cloud region's name: `eu-west-1`, `us-gov-west-1`, `ap-southeast-2`
/// (AWS), `europe-west1`, `us-central1` (Google), `westeurope` (Azure).
fn cloud_region(lower: &str) -> bool {
    const DIRECTIONS: &[&str] = &[
        "north",
        "south",
        "east",
        "west",
        "central",
        "northeast",
        "northwest",
        "southeast",
        "southwest",
        "northcentral",
        "southcentral",
        "westcentral",
    ];
    let direction = |part: &str| {
        let word = part.trim_end_matches(|c: char| c.is_ascii_digit());
        DIRECTIONS.contains(&word)
    };
    let parts: Vec<&str> = lower.split('-').collect();
    match parts.as_slice() {
        // AWS: two letters, (gov,) a direction, a number.
        [area, middle @ .., number] if parts.len() >= 3 => {
            area.len() == 2
                && number.chars().all(|c| c.is_ascii_digit())
                && middle.iter().all(|p| *p == "gov" || direction(p))
                && middle.iter().any(|p| direction(p))
        }
        // Google: an area, a direction ending in a digit.
        [area, place] => {
            area.chars().all(|c| c.is_ascii_lowercase())
                && direction(place)
                && place.ends_with(|c: char| c.is_ascii_digit())
        }
        // Azure: a place and a direction in one word.
        [word] => {
            DIRECTIONS
                .iter()
                .any(|d| word.ends_with(d) || word.starts_with(d))
                && word.chars().all(|c| c.is_ascii_lowercase())
                && word.len() <= 20
        }
        _ => false,
    }
}

/// Whether an element of a secret file is kept: from `min` characters
/// ([`NAMED_MIN_CHARS`] in a field named as a secret), on one line, and,
/// outside a field named as a secret, unless its whole is one of the
/// closed list of [`excluded_form`]. A field named as a secret never
/// leaves anything out: only the length counts there.
fn worth_keeping(value: &str, min: usize, named: bool) -> bool {
    let least = if named { min.min(NAMED_MIN_CHARS) } else { min };
    if value.chars().count() < least || value.contains('\n') {
        return false;
    }
    named || !excluded_form(value)
}

/// The closed list of the forms that leave an element out, each compared
/// on the whole element, and nothing else (ADR-0126 addendum of
/// 2026-11-10, the exact rule): a cloud region
/// (`^[a-z]{2}(-gov)?-[a-z]+-\d$`), `true` `false` `yes` `no` `on` `off`
/// `null` (any case), a decimal number, a section line (`[name]`), a public
/// OAuth client (`*.apps.googleusercontent.com`), a scheme alone
/// ([`SCHEMES`]). A host name kept is an accepted false positive.
fn excluded_form(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    aws_region(value)
        || matches!(
            lower.as_str(),
            "true" | "false" | "yes" | "no" | "on" | "off" | "null"
        )
        || number(value)
        || section(value)
        || lower.ends_with(".apps.googleusercontent.com")
        || SCHEMES.contains(&lower.as_str())
}

/// `^[a-z]{2}(-gov)?-[a-z]+-\d$`.
fn aws_region(value: &str) -> bool {
    let parts: Vec<&str> = value.split('-').collect();
    let letters = |part: &str| !part.is_empty() && part.chars().all(|c| c.is_ascii_lowercase());
    let (area, word, digit) = match parts.as_slice() {
        [area, word, digit] => (*area, *word, *digit),
        [area, "gov", word, digit] => (*area, *word, *digit),
        _ => return false,
    };
    area.len() == 2
        && letters(area)
        && letters(word)
        && digit.len() == 1
        && digit.chars().all(|c| c.is_ascii_digit())
}

/// `^[+-]?\d+(\.\d+)?$`.
fn number(value: &str) -> bool {
    let digits = value.strip_prefix(['-', '+']).unwrap_or(value);
    let mut parts = digits.splitn(2, '.');
    let whole = parts.next().unwrap_or_default();
    let fraction = parts.next();
    !whole.is_empty()
        && whole.chars().all(|c| c.is_ascii_digit())
        && fraction.is_none_or(|f| !f.is_empty() && f.chars().all(|c| c.is_ascii_digit()))
}

/// `^\[[^\[\]]+\]$`.
fn section(value: &str) -> bool {
    value
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .is_some_and(|name| !name.is_empty() && !name.contains(['[', ']']))
}

/// `KEY=value` lines, `export`, quotes, and a quoted value over several
/// lines.
fn dotenv(text: &str, out: &mut Kept) {
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line).trim();
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let mut value = value.trim().to_string();
        // A quoted value over several lines.
        for quote in ['"', '\''] {
            if value.starts_with(quote) && (value.len() == 1 || !value.ends_with(quote)) {
                for more in lines.by_ref() {
                    value.push('\n');
                    value.push_str(more);
                    if more.trim_end().ends_with(quote) {
                        break;
                    }
                }
            }
        }
        if !value.starts_with(['"', '\'']) {
            if let Some(cut) = value.find(" #") {
                value.truncate(cut);
            }
        }
        let value = value.trim();
        let value = if value.starts_with('"') {
            unescaped(unquoted(value))
        } else {
            unquoted(value).to_string()
        };
        out.field(key.trim(), &value);
    }
}

/// A double-quoted dotenv value: `\n`, `\"` and `\\` read as written.
fn unescaped(value: &str) -> String {
    let mut out = String::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `[section]` then `key = value` (or `key: value`).
fn ini(text: &str, out: &mut Kept) {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(['#', ';', '[']) {
            continue;
        }
        let Some(at) = line.find(['=', ':']) else {
            continue;
        };
        out.field(line[..at].trim(), line[at + 1..].trim());
    }
}

/// `.npmrc`: `key=value`, with a registry prefix (`//host/path/:key=value`).
fn npmrc(text: &str, out: &mut Kept) {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.rsplit(':').next().unwrap_or(key).trim();
        let value = unquoted(value.trim());
        out.field(key, value);
        // `_auth` and `_password` hold base64: the decoded text too, and
        // the password after `user:`.
        if matches!(key, "_auth" | "_password") {
            if let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(value) {
                let decoded = String::from_utf8_lossy(&decoded).into_owned();
                out.secret(&decoded);
                if let Some((_, password)) = decoded.split_once(':') {
                    out.secret(password);
                }
            }
        }
    }
}

/// `.netrc`: the word after `password`, a secret; the word after
/// `machine`, `login` or `account`, a field's value.
fn netrc(text: &str, out: &mut Kept) {
    let words: Vec<&str> = text.split_whitespace().collect();
    for pair in words.windows(2) {
        match pair[0] {
            "password" => out.secret(pair[1]),
            "machine" | "login" | "account" => out.value(pair[1], false),
            _ => {}
        }
    }
}

/// `.pgpass`: the fifth field, a secret, and the four before it, values
/// (`\:` and `\\` escaped).
fn pgpass(text: &str, out: &mut Kept) {
    for line in text.lines() {
        if line.trim_start().starts_with('#') {
            continue;
        }
        let mut fields = vec![String::new()];
        let mut chars = line.chars();
        while let Some(c) = chars.next() {
            match c {
                '\\' => {
                    if let (Some(next), Some(field)) = (chars.next(), fields.last_mut()) {
                        field.push(next);
                    }
                }
                ':' if fields.len() < 5 => fields.push(String::new()),
                _ => {
                    if let Some(field) = fields.last_mut() {
                        field.push(c);
                    }
                }
            }
        }
        if let Some(password) = fields.get(4) {
            out.secret(password);
            for field in &fields[..4] {
                out.value(field, false);
            }
        }
    }
}

/// A JSON or YAML tree, leaf by leaf, each under the name of its field.
/// `auth` (`.docker/config.json`) holds base64 of `user:password`: kept
/// encoded, decoded, and the password alone. An object `sensitive: true`
/// (`*.tfstate`) keeps its `value`.
fn tree(value: &serde_json::Value, key: Option<&str>, out: &mut Kept) {
    match value {
        serde_json::Value::Object(fields) => {
            let sensitive = fields.get("sensitive") == Some(&serde_json::Value::Bool(true));
            for (name, field) in fields {
                if sensitive && name == "value" {
                    leaves(field, out);
                } else {
                    tree(field, Some(name), out);
                }
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                tree(item, key, out);
            }
        }
        serde_json::Value::String(text) => string_field(key, text, out),
        _ => {}
    }
}

/// A string under the field `key` of a JSON or YAML tree.
fn string_field(key: Option<&str>, text: &str, out: &mut Kept) {
    match key {
        Some("auth") => {
            out.secret(text);
            if let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(text) {
                let decoded = String::from_utf8_lossy(&decoded).into_owned();
                out.secret(&decoded);
                if let Some((_, password)) = decoded.split_once(':') {
                    out.secret(password);
                }
            }
        }
        Some(key) => out.field(key, text),
        None => out.value(text, false),
    }
}

/// YAML as secret files write it (a kubeconfig, gh's `hosts.yml`,
/// `secrets.yaml`), read line by line: `key: value` (in a list or not,
/// quoted or not, a comment after it), a block scalar (`key: |`) whole, and
/// a document written as JSON. The app ships no YAML parser (the one its
/// tests use is deprecated), and these files need no more. Recognized when
/// a field was read.
fn yaml(text: &str, out: &mut Kept) -> bool {
    let trimmed = text.trim_start();
    if trimmed.starts_with(['{', '[']) {
        return match serde_json::from_str::<serde_json::Value>(trimmed) {
            Ok(value) => {
                tree(&value, None, out);
                true
            }
            Err(_) => false,
        };
    }
    let lines: Vec<&str> = text.lines().collect();
    let mut fields = 0usize;
    let mut at = 0;
    while at < lines.len() {
        let line = lines[at];
        at += 1;
        let indent = line.len() - line.trim_start().len();
        let mut body = line.trim();
        while let Some(rest) = body.strip_prefix("- ") {
            body = rest.trim_start();
        }
        if body.is_empty() || body.starts_with('#') || body == "---" || body == "..." {
            continue;
        }
        let (key, value) = match body.split_once(": ") {
            Some((key, value)) => (key, value.trim()),
            None => match body.strip_suffix(':') {
                Some(key) => (key, ""),
                None => continue,
            },
        };
        let key = unquoted(key.trim());
        fields += 1;
        if value.starts_with(['|', '>']) {
            // A block scalar: the lines indented under the key.
            let mut block = Vec::new();
            while at < lines.len() {
                let next = lines[at];
                let next_indent = next.len() - next.trim_start().len();
                if !next.trim().is_empty() && next_indent <= indent {
                    break;
                }
                block.push(next.trim());
                at += 1;
            }
            let joined = block.join("\n");
            string_field(Some(key), joined.trim(), out);
            continue;
        }
        let value = yaml_scalar(value);
        if !value.is_empty() {
            string_field(Some(key), &value, out);
        }
    }
    fields > 0 || text.trim().is_empty()
}

/// A YAML scalar: double-quoted (its escapes read), single-quoted (`''`
/// read), or plain (a comment after ` #` left out).
fn yaml_scalar(value: &str) -> String {
    if value.starts_with('"') {
        if let Ok(text) = serde_json::from_str::<String>(value) {
            return text;
        }
    }
    if let Some(inner) = value
        .strip_prefix('\'')
        .and_then(|rest| rest.strip_suffix('\''))
    {
        return inner.replace("''", "'");
    }
    let plain = value.split(" #").next().unwrap_or_default().trim();
    unquoted(plain).to_string()
}

/// Every string under a value Terraform says is sensitive.
fn leaves(value: &serde_json::Value, out: &mut Kept) {
    match value {
        serde_json::Value::String(text) => out.secret(text),
        serde_json::Value::Array(items) => items.iter().for_each(|item| leaves(item, out)),
        serde_json::Value::Object(fields) => fields.values().for_each(|item| leaves(item, out)),
        _ => {}
    }
}

/// A key in PEM (or PuTTY) text: each line of its body, and the body whole
/// without blanks.
fn pem(text: &str, out: &mut Kept) {
    let mut body = String::new();
    for line in text.lines() {
        let line = line.trim();
        let header = (line.starts_with("-----") && line.ends_with("-----"))
            || line.contains(": ")
            || line.is_empty();
        if header {
            continue;
        }
        out.secret(line);
        body.push_str(line);
    }
    out.secret(&body);
}

#[cfg(test)]
#[path = "secret_formats_tests.rs"]
mod tests;
