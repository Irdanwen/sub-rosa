//! The secret values of a secret file, read the way its format writes them
//! (lot C3.5, sixth pass, ADR-0126 addendum of 2026-11-10, D1a and D1d).
//! The format comes from the agent's table of names
//! (`secret_names::format_of`); each one keeps only its secret fields: a
//! password, a token, a secret, a private key, an `auth`. A region, a host,
//! a bucket's name, a public identifier or a line of structure is never
//! kept: a value kept refuses, outside a TEE, any request that carries it.
//! A format not known, or a file that does not read as its format, keeps
//! the tokens of high entropy only, and the log says so.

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

/// Values that are never a secret, whatever their length.
const BANAL: &[&str] = &[
    "true",
    "false",
    "yes",
    "no",
    "on",
    "off",
    "null",
    "none",
    "undefined",
    "localhost",
    "127.0.0.1",
    "0.0.0.0",
    "development",
    "production",
    "staging",
    "test",
    "debug",
    "info",
    "warning",
    "error",
    "changeme",
    "password",
    "example",
    "secret",
    "default",
    "enabled",
    "disabled",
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
                out.url(line.trim());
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
    /// A value from a secret field: kept unless it says nothing secret.
    fn secret(&mut self, value: &str) {
        let value = unquoted(value.trim());
        if value.contains("://") {
            self.url(value);
            return;
        }
        if worth_keeping(value, self.min) && !self.values.iter().any(|kept| kept == value) {
            self.values.push(value.to_string());
        }
        // A value written over several lines (a private key in a variable):
        // each line, and the whole without its blanks.
        if value.contains('\n') {
            for line in value.lines() {
                let line = line.trim();
                if !(line.starts_with("-----") && line.ends_with("-----")) {
                    self.secret(line);
                }
            }
            let joined: String = value
                .lines()
                .filter(|line| !line.trim().starts_with("-----"))
                .collect::<String>()
                .split_whitespace()
                .collect();
            self.secret(&joined);
        }
    }

    /// A field whose name says nothing: kept only when it reads as a token.
    fn maybe(&mut self, value: &str) {
        let value = unquoted(value.trim());
        if value.contains("://") {
            self.url(value);
        } else if high_entropy(value) {
            self.secret(value);
        }
    }

    /// An address: its password, and the values of its query that name a
    /// token. The address itself names where a service lives.
    fn url(&mut self, value: &str) {
        let Some((_, rest)) = value.split_once("://") else {
            return;
        };
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        if let Some((userinfo, _)) = authority.rsplit_once('@') {
            if let Some((_, password)) = userinfo.split_once(':') {
                let decoded = urlencoding::decode(password)
                    .map(|text| text.into_owned())
                    .unwrap_or_else(|_| password.to_string());
                self.secret(&decoded);
                if decoded != password {
                    self.secret(password);
                }
            } else if high_entropy(userinfo) {
                // `https://<token>@github.com`.
                self.secret(userinfo);
            }
        }
        if let Some((_, query)) = rest.split_once('?') {
            for pair in query.split('&') {
                if let Some((key, value)) = pair.split_once('=') {
                    if sensitive_key(key) {
                        self.secret(value);
                    } else {
                        self.maybe(value);
                    }
                }
            }
        }
        // A token in the path (`hooks.slack.com/services/T00/B00/XXXX`).
        for segment in rest.split(['/', '?', '#', '&', '=']).skip(1) {
            if high_entropy(segment) {
                self.secret(segment);
            }
        }
    }

    /// A field named `key` holding `value`. An address gives its password
    /// whatever its field's name (`DATABASE_URL`).
    fn field(&mut self, key: &str, value: &str) {
        if unquoted(value.trim()).contains("://") {
            self.url(unquoted(value.trim()));
        } else if sensitive_key(key) {
            self.secret(value);
        } else if !public_key(key) {
            self.maybe(value);
        }
    }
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

/// A key whose value is a secret: a password, a token, a secret, a private
/// key, an `auth`.
#[must_use]
pub fn sensitive_key(key: &str) -> bool {
    let key = key
        .trim()
        .trim_start_matches('_')
        .to_ascii_lowercase()
        .replace(['-', '.'], "_");
    if public_key(&key) {
        return false;
    }
    const WORDS: &[&str] = &[
        "secret",
        "passw",
        "pwd",
        "token",
        "private",
        "credential",
        "apikey",
        "api_key",
        "auth",
        "signing",
        "salt",
        "cookie",
        "bearer",
        "jwt",
        "dsn",
        "key_data",
        "passphrase",
    ];
    WORDS.iter().any(|word| key.contains(word))
        || key == "key"
        || key == "pass"
        || key.ends_with("_key")
        || key.ends_with("_pass")
}

/// A key whose value is public by its name: an identifier, a region, a
/// host, a certificate.
fn public_key(key: &str) -> bool {
    let key = key
        .trim()
        .trim_start_matches('_')
        .to_ascii_lowercase()
        .replace(['-', '.'], "_");
    const WORDS: &[&str] = &[
        "public",
        "publishable",
        "certificate",
        "region",
        "host",
        "endpoint",
        "bucket",
        "username",
        "user_name",
        "email",
        "port",
        "url",
        "uri",
        "domain",
        "issuer",
    ];
    WORDS.iter().any(|word| key.contains(word))
        || key.ends_with("_id")
        || key == "id"
        || key == "name"
        || key == "user"
        || key == "type"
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

/// Whether a value from a secret field says something secret.
fn worth_keeping(value: &str, min: usize) -> bool {
    let chars = value.chars().count();
    if chars < min || value.contains('\n') {
        return false;
    }
    let lower = value.to_lowercase();
    if BANAL.contains(&lower.as_str()) || public_value(value) {
        return false;
    }
    if value.chars().all(|c| c.is_ascii_digit()) && chars < 12 {
        return false;
    }
    // A word written for people or programs to read (`service_account`):
    // a setting, not a secret, unless it is long enough to be a phrase.
    let word = value
        .split(['_', '-', '.'])
        .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_lowercase()));
    !(word && chars < 20)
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

/// `.netrc`: the word after `password`; after `login` or `account`, when it
/// reads as a token.
fn netrc(text: &str, out: &mut Kept) {
    let words: Vec<&str> = text.split_whitespace().collect();
    for pair in words.windows(2) {
        match pair[0] {
            "password" => out.secret(pair[1]),
            "login" | "account" => out.maybe(pair[1]),
            _ => {}
        }
    }
}

/// `.pgpass`: the fifth field (`\:` and `\\` escaped).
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
        None => out.maybe(text),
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
