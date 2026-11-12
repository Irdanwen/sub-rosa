//! The secret values of a secret file, read the way its format writes them
//! (lot C3.5, sixth pass, ADR-0126 addendum of 2026-11-10, D1a and D1d).
//! The format comes from the agent's table of names
//! (`secret_names::format_of`), and the rule fails closed, pieces judged
//! by their form, never by a field's name (ADR-0126 addendum of
//! 2026-11-10, the rule decided after the measure):
//! - a field named as a secret keeps its value whole from four characters
//!   unless trivial (a boolean, a number, a scheme alone), and its pieces
//!   cut on blanks from eight;
//! - a field not named keeps a value only when it has a secret's shape: a
//!   known token's prefix, or twenty characters or more at a measured
//!   entropy and not made of words or versions joined by `- . : @ / _`
//!   (D8-1);
//! - an address, whatever its field, is kept whole, with its password from
//!   four, each `k=v` value whole by the two rules above, and any other
//!   piece only when it reads as a token;
//! - every element as written and decoded from percent escapes.
//!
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

/// The shortest value kept in a field whose name says a secret (and in a
/// secret position: a password, a token): only the length counts there.
pub const NAMED_MIN_CHARS: usize = 4;

/// A scheme alone (`https`, `postgres`): the one piece of an address that
/// names no place and holds nothing: a trivial form ([`trivial_form`]).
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
    /// Where each value came from, in the same order as `values`.
    pub origins: Vec<Origin>,
    /// The file read as its format (else: tokens of high entropy only).
    pub recognized: bool,
}

/// Where a value came from: a field named as a secret (or a secret's
/// position: a password, a key's body) or not, and the names of the keys
/// it was found under. The rule "already readable" (`secret_public`) reads
/// it: a value of a field named as a secret is left out only where a line
/// of the project names its key too.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Origin {
    pub named: bool,
    pub keys: Vec<String>,
}

/// The secret values of the file named `path`, whose text is `text`.
#[must_use]
pub fn extract(path: &Path, text: &str) -> Extraction {
    extract_as(format_of(path), text, MIN_VALUE_CHARS)
}

/// The secret values of the file named `path`, from its bytes: a database
/// (`Format::Strings`) is read as its cells, each a field named by its
/// column ([`super::secret_sqlite`]); a cell that is JSON is read as JSON.
/// Its printable strings are read too when the reading was not complete,
/// and instead when it failed (D10-3). Any other format is read as text.
#[must_use]
pub fn extract_bytes(path: &Path, bytes: &[u8]) -> Extraction {
    if format_of(path) == Format::Strings {
        use super::secret_sqlite::Reading;
        let (cells, complete) = match super::secret_sqlite::read(bytes) {
            Reading::Complete(cells) => (cells, true),
            Reading::Partial(cells) => (cells, false),
            Reading::Failed => return extract(path, &String::from_utf8_lossy(bytes)),
        };
        let mut out = Kept::new(MIN_VALUE_CHARS);
        for (column, text) in cells {
            match serde_json::from_str::<serde_json::Value>(&text) {
                Ok(value @ (serde_json::Value::Object(_) | serde_json::Value::Array(_))) => {
                    tree(&value, None, &mut out);
                }
                _ => out.field(&column, &text),
            }
        }
        // A reading that ended early (the cap, an error, a corrupt
        // page, the step budget) is not a reading of the whole file:
        // its printable strings are read too, bounded (D10-3).
        if !complete {
            tracing::info!("code rules: a secret database was read in part; its printable strings are read too");
            high_entropy_tokens(&String::from_utf8_lossy(bytes), true, &mut out);
        }
        Extraction {
            values: out.values,
            origins: out.origins,
            recognized: true,
        }
    } else {
        extract(path, &String::from_utf8_lossy(bytes))
    }
}

/// [`extract`] with a format given and another shortest value (for the
/// measure of the threshold).
#[must_use]
pub fn extract_as(format: Format, text: &str, min: usize) -> Extraction {
    let mut out = Kept::new(min);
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
        Format::Sniff => match sniffed(text) {
            Some(format) => return extract_as(format, text, min),
            None => false,
        },
        // A database: its printable strings, tokens of high entropy only.
        Format::Strings => {
            high_entropy_tokens(text, true, &mut out);
            true
        }
        Format::Unknown => false,
    };
    if !recognized {
        tracing::info!("code rules: a secret file's format was not recognized; its tokens of high entropy are kept");
        high_entropy_tokens(text, false, &mut out);
    }
    Extraction {
        values: out.values,
        origins: out.origins,
        recognized,
    }
}

/// How far into a database's token a glued token is looked for: what
/// precedes a cell in its record is a type byte and the cells before it,
/// short in a credentials store; bounded, the search stays linear.
const GLUED_SPAN: usize = 256;

/// The most header bytes a record may glue in front of a cell's text
/// (D11-2): the suffix of a database's token past them is kept too.
const GLUED_HEADER: usize = 4;

/// The tokens of high entropy of a text (a format not known, a database's
/// printable strings), each kept as a secret. In a database's strings
/// (`glued`), a cell's text touches what comes before it in its record (its
/// header's bytes, the cell before, an account's email): within a token's
/// first [`GLUED_SPAN`] bytes, the token is also kept from a known
/// prefix, from past each `@` and the domain that follows it, and from
/// past [`GLUED_HEADER`] bytes, each suffix when it has a secret's shape
/// on its own (D7-5, D10-3, D11-2). The request matches a part of an echo,
/// so a suffix of the token is enough to find the token alone.
fn high_entropy_tokens(text: &str, glued: bool, out: &mut Kept) {
    let separator = |c: char| {
        c.is_whitespace() || c.is_control() || c == '\u{fffd}' || "=:,;\"'()[]{}<>`".contains(c)
    };
    let min = out.min;
    for token in text.split(separator) {
        if high_entropy(token) {
            out.secret(token);
        }
        if glued {
            if let Some((at, _)) = token
                .char_indices()
                .skip(1)
                .take_while(|(at, _)| *at < GLUED_SPAN)
                .find(|(at, _)| known_token(&token[*at..], min))
            {
                out.secret(&token[at..]);
            }
            for at in glued_cuts(token) {
                out.add(&token[at..], |v| unnamed_value(v, min));
            }
        }
    }
}

/// Where a database's token may start inside a glued string (D11-2): past
/// each `@` and the domain that follows it (`me@example.com` then the
/// token), and past [`GLUED_HEADER`] bytes; within [`GLUED_SPAN`].
fn glued_cuts(token: &str) -> Vec<usize> {
    let mut cuts = Vec::new();
    for (at, _) in token
        .char_indices()
        .take_while(|(at, _)| *at < GLUED_SPAN)
        .filter(|(_, c)| *c == '@')
    {
        let domain = token[at + 1..]
            .find(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-'))
            .map_or(token.len(), |n| at + 1 + n);
        if domain < token.len() {
            cuts.push(domain);
        }
    }
    if let Some((at, _)) = token.char_indices().nth(GLUED_HEADER) {
        cuts.push(at);
    }
    cuts
}

/// The format a file whose name says none reads as: INI when a line is a
/// `[section]`, dotenv when lines are `KEY=value`, YAML when they are
/// `key: value`; `None` otherwise.
fn sniffed(text: &str) -> Option<Format> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with(['#', ';']))
        .collect();
    let key = |part: &str| {
        let part = part.trim().trim_start_matches("export ").trim();
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c))
    };
    if lines
        .iter()
        .any(|line| line.starts_with('[') && line.ends_with(']'))
    {
        return Some(Format::Ini);
    }
    if !lines.is_empty()
        && lines
            .iter()
            .all(|line| line.split_once('=').is_some_and(|(k, _)| key(k)))
    {
        return Some(Format::Dotenv);
    }
    if !lines.is_empty()
        && lines.iter().all(|line| {
            line.split_once(':')
                .is_some_and(|(k, _)| key(k.trim_start_matches("- ")))
        })
    {
        return Some(Format::Yaml);
    }
    None
}

/// The class of a field's name, which sets which pieces of its value are
/// kept, never how the value is cut (D12-3, ADR-0126 addendum of
/// 2026-11-12, pass 13). The classes are ordered: what one keeps, every
/// class after it keeps too (the invariant of monotony, D11-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Class {
    /// A name that says no secret, or a locating name without a secret's
    /// word (`API_URL`).
    Neutral,
    /// A locating name that holds a weak secret's word (`INVITE_TOKEN_URL`,
    /// `NEXTAUTH_URL`): an address's piece with a digit, or of sixteen
    /// characters, is kept too (V3, A4).
    LocatingWeak,
    /// A name that says a secret (`API_KEY`, `SECRET_URL`).
    Secret,
}

/// The most nested readings of a value (a pair whose value is an inline
/// map whose value is...): past it, the value is kept whole (D12-1).
const MAX_KEEP_DEPTH: usize = 8;

/// The values kept so far, with their origins, and where the reading is.
struct Kept {
    values: Vec<String>,
    origins: Vec<Origin>,
    min: usize,
    /// The value being read is a named field's (or a secret's position).
    named_now: bool,
    /// The key of the field being read.
    key_now: Option<String>,
    /// How deep the reading is ([`MAX_KEEP_DEPTH`]).
    depth: usize,
}

impl Kept {
    fn new(min: usize) -> Self {
        Kept {
            values: Vec::new(),
            origins: Vec::new(),
            min,
            named_now: false,
            key_now: None,
            depth: 0,
        }
    }

    /// A value in a secret position (a password, a token, a key): kept as a
    /// field named as a secret is.
    fn secret(&mut self, value: &str) {
        let key = self.key_now.clone();
        self.under(true, key.as_deref(), |out| out.keep(value, Class::Secret));
    }

    /// A field's value in a secret file; `named` when its field's name says
    /// a secret.
    fn value(&mut self, value: &str, named: bool) {
        self.keep(value, if named { Class::Secret } else { Class::Neutral });
    }

    /// One value of a field, read with the class of its name ([`Class`]).
    /// Past [`MAX_KEEP_DEPTH`] nested readings, the value is kept whole: the
    /// reading fails closed and its cost stays bounded (D12-1).
    fn keep(&mut self, value: &str, class: Class) {
        if self.depth >= MAX_KEEP_DEPTH {
            self.add(value.trim(), |v| !v.is_empty());
            return;
        }
        self.depth += 1;
        self.keep_value(value, class);
        self.depth -= 1;
    }

    /// [`Kept::keep`], one level. An address, whatever its field:
    /// [`Kept::address`]. A field named as a secret: the value whole from
    /// four characters unless trivial ([`trivial_form`]), its pieces cut on
    /// blanks from eight; and always what a neutral name keeps. A field not
    /// named: the value whole and its pieces with a secret's shape
    /// ([`secret_shaped`]). Every element as written and decoded from
    /// percent escapes.
    fn keep_value(&mut self, value: &str, class: Class) {
        let named = class == Class::Secret;
        let value = unquoted(value.trim());
        // A recovery phrase (BIP39) is the worst secret of all: kept under
        // any field, whatever its blanks (D7-3).
        if let Some(canonical) = bip39_phrase(value) {
            // As written, and in its canonical form, which an echo written
            // with single spaces matches (D8-3).
            let key = self.key_now.clone();
            self.under(true, key.as_deref(), |out| {
                out.add(value, |_| true);
                out.add(&canonical, |_| true);
            });
            return;
        }
        if named && !self.named_now {
            let key = self.key_now.clone();
            return self.under(true, key.as_deref(), |out| out.keep_value(value, class));
        }
        if value.contains('\n') {
            for line in value.lines() {
                let line = line.trim();
                if !(line.starts_with("-----") && line.ends_with("-----")) {
                    self.keep(line, class);
                }
            }
            let joined: String = value
                .lines()
                .filter(|line| !line.trim().starts_with("-----"))
                .collect::<String>()
                .split_whitespace()
                .collect();
            self.keep(&joined, class);
            return;
        }
        if address(value) {
            self.address(value, class);
            return;
        }
        // `k=v` pairs joined by `;` or `&` (an ADO.NET connection string,
        // `Server=db;User Id=sa;Password=...`), or one alone: each pair a
        // field of its own, the whole kept as well by the rule of its
        // field. An inline map (`{ password = "x", user = "y" }`, HCL or
        // TOML): its pairs read as fields.
        if let Some(inner) = value
            .strip_prefix('{')
            .and_then(|rest| rest.strip_suffix('}'))
        {
            for pair in inner.split([',', ';', '\n']) {
                if let Some((key, field)) = pair.split_once('=') {
                    self.field(unquoted(key.trim()), unquoted(field.trim()));
                }
            }
        }
        if let Some(pairs) = pairs(value) {
            for (key, field) in pairs {
                self.field(key, field);
            }
        }
        let min = self.min;
        if named {
            self.add(value, |v| named_value(v, min));
        } else {
            self.add(value, |v| unnamed_value(v, min));
        }
        if value.contains(char::is_whitespace) {
            for piece in value.split_whitespace() {
                if address(piece) {
                    self.address(piece, class);
                } else if named {
                    self.add(piece, |v| {
                        unnamed_value(v, min)
                            || (v.chars().count() >= min && !trivial_form(v) && !public_form(v))
                    });
                } else {
                    self.add(piece, |v| unnamed_value(v, min));
                }
            }
        }
    }

    /// An address, under any name, is never kept whole as written (unless
    /// its reading is in doubt): it is cut once by [`url_pieces`], the
    /// same cut under every name, and its class only chooses which pieces
    /// are kept (D12-3).
    fn address(&mut self, value: &str, class: Class) {
        let Some(pieces) = url_pieces(value) else {
            // Nested too deep: the value whole (D12-1).
            self.add(value, |v| !v.is_empty());
            return;
        };
        let min = self.min;
        for piece in pieces {
            match piece {
                UrlPiece::Whole(text) => {
                    self.add(&text, |v| !v.is_empty());
                }
                UrlPiece::Password(text) => {
                    let key = self.key_now.clone();
                    self.under(true, key.as_deref(), |out| {
                        out.add(&text, |v| v.chars().count() >= NAMED_MIN_CHARS)
                    });
                }
                UrlPiece::Tail(text) => {
                    if class == Class::Secret {
                        self.add(&text, |v| !v.is_empty());
                    }
                }
                UrlPiece::Part(text) => {
                    self.add(&text, |v| url_piece(v, class, min));
                }
                UrlPiece::Param(key, text) => {
                    if secret_param(&key) {
                        self.under(true, Some(&key), |out| {
                            out.add(&text, |v| named_value(v, min))
                        });
                    } else {
                        self.under(class == Class::Secret, Some(&key), |out| {
                            out.add(&text, |v| url_piece(v, class, min))
                        });
                    }
                }
            }
        }
    }

    /// An element as written and decoded from percent escapes, each kept
    /// when `keep` says so; whether either was.
    fn add(&mut self, value: &str, keep: impl Fn(&str) -> bool) -> bool {
        let value = unquoted(value);
        let decoded = percent_decoded(value);
        let mut any = false;
        for element in [value, decoded.as_str()] {
            if element.contains('\n') || default_credential(element) || !keep(element) {
                continue;
            }
            any = true;
            let at = match self.values.iter().position(|kept| kept == element) {
                Some(at) => at,
                None => {
                    self.values.push(element.to_string());
                    self.origins.push(Origin::default());
                    self.values.len() - 1
                }
            };
            let origin = &mut self.origins[at];
            origin.named |= self.named_now;
            if let Some(key) = &self.key_now {
                if !origin.keys.contains(key) {
                    origin.keys.push(key.clone());
                }
            }
        }
        any
    }

    /// Reads with `named` and `key` as the reading's origin, then puts the
    /// former back.
    fn under<T>(&mut self, named: bool, key: Option<&str>, read: impl FnOnce(&mut Self) -> T) -> T {
        let named = std::mem::replace(&mut self.named_now, named);
        let key = std::mem::replace(&mut self.key_now, key.map(str::to_string));
        let out = read(self);
        self.named_now = named;
        self.key_now = key;
        out
    }

    /// A field named `key` holding `value`. An address gives its password
    /// whatever its field's name (`DATABASE_URL`). A name a framework
    /// publishes ([`published_name`]) holds a public value
    /// ([`Kept::published`]); the others read with their class
    /// ([`class_of`]).
    fn field(&mut self, key: &str, value: &str) {
        if published_name(key) {
            return self.under(false, Some(key), |out| out.published(value));
        }
        let class = class_of(key);
        self.under(class == Class::Secret, Some(key), |out| {
            out.keep(value, class)
        });
    }

    /// A value under a name a framework publishes (D9-1, D10-1, ADR-0126
    /// addenda of 2026-11-12): the framework's convention declares public
    /// every variable under such a prefix, and the framework writes into
    /// the client's code those that this code reads. Kept if and only if it
    /// carries an explicit marker of a secret, from a closed list:
    /// - a token whose prefix is a secret's ([`secret_token`]);
    /// - a PEM private key (`-----BEGIN ... PRIVATE KEY-----`);
    /// - the password of an address's `user:pass@`;
    /// - a `password=` or `pwd=` parameter, in any case, of an address or a
    ///   connection string ([`PASSWORD_PARAMS`]);
    /// - a recovery phrase (BIP39);
    /// - a JWT whose payload's `role` is not exactly `anon` ([`jwt_kept`]).
    ///
    /// The value is cut exactly as under any other name ([`url_pieces`],
    /// [`pairs`]); only the choice of the pieces differs. The rule of
    /// entropy alone never applies here: by naming the value so, the
    /// person declared it public.
    fn published(&mut self, value: &str) {
        let value = unquoted(value.trim());
        if bip39_phrase(value).is_some() || private_key_pem(value) {
            return self.keep(value, Class::Neutral);
        }
        let min = self.min;
        if !address(value) {
            for (key, field) in pairs(value).unwrap_or_default() {
                if PASSWORD_PARAMS.contains(&key.to_ascii_lowercase().as_str()) {
                    self.under(true, Some(key), |out| {
                        out.add(field, |v| named_value(v, min))
                    });
                }
            }
        }
        for piece in std::iter::once(value).chain(value.split_whitespace()) {
            if address(piece) {
                self.published_address(piece);
            } else {
                self.add(piece, |v| published_secret(v, min));
            }
        }
    }

    /// An address under a published name: the same cut as under any name
    /// ([`url_pieces`]), the markers kept.
    fn published_address(&mut self, value: &str) {
        let Some(pieces) = url_pieces(value) else {
            self.add(value, |v| !v.is_empty());
            return;
        };
        let min = self.min;
        for piece in pieces {
            match piece {
                UrlPiece::Whole(text) => {
                    self.add(&text, |v| !v.is_empty());
                }
                UrlPiece::Password(text) => {
                    let key = self.key_now.clone();
                    self.under(true, key.as_deref(), |out| {
                        out.add(&text, |v| v.chars().count() >= NAMED_MIN_CHARS)
                    });
                }
                UrlPiece::Tail(_) => {}
                UrlPiece::Part(text) => {
                    self.add(&text, |v| published_secret(v, min));
                }
                UrlPiece::Param(key, text) => {
                    if PASSWORD_PARAMS.contains(&key.to_ascii_lowercase().as_str()) {
                        self.under(true, Some(&key), |out| {
                            out.add(&text, |v| named_value(v, min))
                        });
                    } else {
                        self.add(&text, |v| published_secret(v, min));
                    }
                }
            }
        }
    }
}

/// The parameters that hold a password, compared without case (D10-1).
pub(crate) const PASSWORD_PARAMS: &[&str] = &["password", "pwd"];

/// The publishable forms, never a secret's marker under a published name
/// (D10-1): Stripe's publishable keys, a Mapbox public token (`pk.`), a
/// Google browser key, a PostHog project key. A JWT of role `anon` is the
/// other ([`jwt_kept`]). A closed list, tested.
pub(crate) const PUBLISHABLE_MARKERS: &[&str] = &["pk_live_", "pk_test_", "pk.", "AIza", "phc_"];

/// Whether `value`, under a published name, is a token that marks a
/// secret: a secret's prefix, or a JWT that [`jwt_kept`] keeps; never one
/// of the [`PUBLISHABLE_MARKERS`]. Always a token a neutral name would keep
/// ([`known_token`]: the invariant of D11-1).
fn published_secret(value: &str, min: usize) -> bool {
    !PUBLISHABLE_MARKERS
        .iter()
        .any(|marker| value.starts_with(marker))
        && (secret_token(value, min)
            || (value.starts_with("eyJ") && known_token(value, min) && jwt_kept(value)))
}

/// A JWT kept under a published name: every JWT but one whose payload
/// decodes to an object whose `role` is exactly `anon` (Supabase's
/// anonymous key). A closed, exact exemption that fails closed: no role
/// (`NEXT_PUBLIC_PINATA_JWT`, an API key), another role, a payload that
/// does not decode are kept (D11-4).
fn jwt_kept(value: &str) -> bool {
    let payload = value
        .split('.')
        .nth(1)
        .and_then(|part| {
            base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(part.trim_end_matches('='))
                .ok()
        })
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
    let anon = payload
        .as_ref()
        .and_then(|payload| payload.get("role"))
        .and_then(serde_json::Value::as_str)
        == Some("anon");
    // One `role` key only, as written: a parser that keeps the last of two
    // must not decide the exemption (D12-2).
    let once = value
        .split('.')
        .nth(1)
        .and_then(|part| {
            base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(part.trim_end_matches('='))
                .ok()
        })
        .is_some_and(|bytes| String::from_utf8_lossy(&bytes).matches("\"role\"").count() == 1);
    !(anon && once)
}

/// A PEM private key: a `-----BEGIN ... PRIVATE KEY-----` line.
fn private_key_pem(value: &str) -> bool {
    value.lines().any(|line| {
        let line = line.trim();
        line.starts_with("-----BEGIN ") && line.ends_with("PRIVATE KEY-----")
    })
}

/// Words that say a secret in an address's parameter only (D10-4): `sig`
/// (a shared access signature), `signature` (a signed URL), `code` (an
/// OAuth code). Too common in a variable's name (`ZIP_CODE`) to name a
/// field.
const PARAM_SECRET_WORDS: &[&str] = &["sig", "signature", "code"];

/// Whether an address's parameter named `key` holds a secret: its name
/// says one ([`sensitive_key`], [`PARAM_SECRET_WORDS`]).
fn secret_param(key: &str) -> bool {
    sensitive_key(key)
        || key_words(key)
            .iter()
            .any(|word| PARAM_SECRET_WORDS.contains(&word.as_str()))
}

/// The prefixes of the names a framework declares public (D9-1, D10-5): by
/// its convention every variable under such a prefix is public, and it
/// writes into the client's code those that this code reads. Next.js, Vite,
/// Create React App, Expo, Nuxt, SvelteKit and Astro (`PUBLIC_`), Gatsby. A
/// closed list, tested; case counts, as the frameworks compare it.
pub(crate) const PUBLISHED_NAME_PREFIXES: &[&str] = &[
    "NEXT_PUBLIC_",
    "VITE_",
    "REACT_APP_",
    "EXPO_PUBLIC_",
    "NUXT_PUBLIC_",
    "PUBLIC_",
    "GATSBY_",
];

/// Whether `key` is a name a framework publishes: one of
/// [`PUBLISHED_NAME_PREFIXES`] followed by at least one character.
fn published_name(key: &str) -> bool {
    PUBLISHED_NAME_PREFIXES
        .iter()
        .any(|prefix| key.len() > prefix.len() && key.starts_with(prefix))
}

/// The token prefixes left out of [`secret_token`] (D9-1, D10-1): a JWT,
/// which a published name keeps only by its payload ([`jwt_kept`]), and a
/// Google browser key (`AIza`, Firebase's web key), publishable.
pub(crate) const PUBLISHABLE_TOKEN_PREFIXES: &[&str] = &["eyJ", "AIza"];

/// Percent escapes decoded (`%40` to `@`); the text as written when they do
/// not decode.
fn percent_decoded(text: &str) -> String {
    urlencoding::decode(text).map_or_else(|_| text.to_string(), |decoded| decoded.into_owned())
}

/// The `k=v` pairs of a value joined by `;` or `&`, one alone included
/// (`Password=x`), each with a key of a name's characters and a value;
/// `None` when it holds none. The one cut of a value that is not an
/// address, under every name (D12-3).
fn pairs(value: &str) -> Option<Vec<(&str, &str)>> {
    if !value.contains('=') {
        return None;
    }
    let pairs: Vec<(&str, &str)> = value
        .split([';', '&'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.split_once('='))
        .filter(|(key, _)| {
            let key = key.trim();
            !key.is_empty()
                && key
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || " _-.".contains(c))
        })
        .map(|(key, field)| (key.trim(), field.trim()))
        .filter(|(_, field)| !field.is_empty())
        .collect();
    (!pairs.is_empty()).then_some(pairs)
}

/// An address, the exact form: a scheme (a letter, then letters, digits,
/// `+`, `.` or `-`), `://`, and no blank.
fn address(value: &str) -> bool {
    // A scheme, or schemes joined by `:` (`jdbc:postgresql`).
    value.split_once("://").is_some_and(|(scheme, _)| {
        scheme.split(':').all(|part| {
            part.starts_with(|c: char| c.is_ascii_alphabetic())
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
        })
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

/// Words that name a secret, compared whole (after the trailing digits of
/// a word are removed: `PASSWORD1`, `SECRET2`).
///
/// Not here, after a review of the key names of four repositories' source
/// (ADR-0126 addendum): `session` (`sessionId`, `SESSION_DRIVER`,
/// `MAX_SIWE_SESSION_AGE_MS`) and `signature` (`signature` of a wallet's
/// message, `DIEM_STAKED_EVENT_SIGNATURE`, `SignatureCheck`) name settings
/// and public values far more than secrets; `SESSION_SECRET` and
/// `SIGNATURE_KEY` stay named by their other word. `cookie` and `salt`
/// name the secret itself (`sessionCookie`, `LOG_SALT`) and stay.
const SECRET_WORDS: &[&str] = &[
    "secret",
    "secrets",
    "token",
    "tokens",
    "password",
    "passwords",
    "passwd",
    "pwd",
    "pass",
    "passphrase",
    "key",
    "keys",
    "apikey",
    "auth",
    "credential",
    "credentials",
    "private",
    "privatekey",
    "signing",
    "salt",
    "seed",
    "mnemonic",
    "cookie",
    "pw",
    "passcode",
    "pin",
    "psk",
    "bearer",
    "jwt",
    "dsn",
];

/// Roots that name a secret inside a word (`Authorization`, `clientsecret`,
/// `authtoken`, `apikey`).
const SECRET_ROOTS: &[&str] = &[
    "passw",
    "pwd",
    "secret",
    "token",
    "auth",
    "credential",
    "apikey",
    "accesskey",
    "privatekey",
];

/// Strong roots also found glued at a word's start or end (`DBPASS`,
/// `USERPASS`, `PASSCODE`, `ACCESSKEY`): `pass` alone is too common inside
/// a word to be looked for anywhere (`compass` ends with it, and counts;
/// `bypassed` does not). D7-3.
const GLUED_ROOTS: &[&str] = &[
    "pass",
    "passwd",
    "secret",
    "token",
    "apikey",
    "accesskey",
    "privatekey",
    "credential",
];

/// The words of a key: cut on what is not a letter or a digit and where a
/// lower case letter or a digit meets a capital, in lower case, trailing
/// digits removed.
fn key_words(key: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut previous: Option<char> = None;
    for c in key.chars() {
        if !c.is_ascii_alphanumeric() {
            if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
            previous = None;
            continue;
        }
        if c.is_ascii_uppercase()
            && previous.is_some_and(|p| p.is_ascii_lowercase() || p.is_ascii_digit())
            && !word.is_empty()
        {
            words.push(std::mem::take(&mut word));
        }
        word.push(c.to_ascii_lowercase());
        previous = Some(c);
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
        .into_iter()
        .map(|word| {
            word.trim_end_matches(|c: char| c.is_ascii_digit())
                .to_string()
        })
        .filter(|word| !word.is_empty())
        .collect()
}

/// A key named as a secret: one of its words is a secret's word, or holds
/// a secret's root. A name only lowers the threshold; it never leaves a
/// value out.
#[must_use]
pub fn sensitive_key(key: &str) -> bool {
    key_words(key).iter().any(|word| {
        SECRET_WORDS.contains(&word.as_str())
            || SECRET_ROOTS.iter().any(|root| word.contains(root))
            || GLUED_ROOTS
                .iter()
                .any(|root| word.starts_with(root) || word.ends_with(root))
    })
}

/// Default or very common passwords, the ones an attacker tries first:
/// never kept, even under a field named as a secret, compared on the whole
/// value without case (D7-2). They are not protected because they appear
/// everywhere: keeping them would refuse every text that holds them
/// (`postgres`, `admin`, `changeme`) (D9-5). A closed list, cited whole in
/// the ADR-0126 addendum of 2026-11-12.
const DEFAULT_CREDENTIALS: &[&str] = &[
    "password",
    "passwd",
    "pass",
    "changeme",
    "changeit",
    "postgres",
    "postgresql",
    "mysql",
    "root",
    "toor",
    "admin",
    "administrator",
    "secret",
    "example",
    "default",
    "test",
    "testing",
    "guest",
    "user",
    "demo",
    "sample",
    "dummy",
    "letmein",
    "welcome",
    "qwerty",
    "123456",
    "1234567",
    "12345678",
    "123456789",
    "password1",
    "password123",
    "admin123",
    "secret123",
    "pa55word",
    "p@ssw0rd",
    "passw0rd",
    "hunter2",
    "foobar",
    "redis",
    "rabbitmq",
];

/// Whether `value` is a default credential ([`DEFAULT_CREDENTIALS`]).
fn default_credential(value: &str) -> bool {
    DEFAULT_CREDENTIALS.contains(&value.to_ascii_lowercase().as_str())
}

/// The English wordlist of BIP39, as published with the standard
/// (github.com/bitcoin/bips, `bip-0039/english.txt`; sha256
/// `2f5eed53a4727b4bf8880d8f3f199efc90e58503646d9ff8eff3a2ed3b24dbda`,
/// held by a test).
pub(crate) const BIP39_ENGLISH: &str = include_str!("bip39_english.txt");

/// A recovery phrase: 12, 15, 18, 21 or 24 words of the BIP39 English list,
/// however written (numbered, with commas, hyphens, line breaks, quotes,
/// markup or any blank between them, in any case: [`Bip39Words`]), and its
/// canonical form: the words in lower case, separated by single spaces
/// (D8-3, D10-2).
fn bip39_phrase(value: &str) -> Option<String> {
    let list = bip39_list();
    let mut words = Vec::new();
    for (word, joined) in Bip39Words::new(value.as_bytes()) {
        if !joined && !words.is_empty() {
            return None;
        }
        words.push(bip39_word(list, word)?);
    }
    matches!(words.len(), 12 | 15 | 18 | 21 | 24).then(|| words.join(" "))
}

/// The BIP39 English words, as a set.
fn bip39_list() -> &'static std::collections::HashSet<&'static str> {
    static LIST: std::sync::OnceLock<std::collections::HashSet<&'static str>> =
        std::sync::OnceLock::new();
    LIST.get_or_init(|| BIP39_ENGLISH.lines().collect())
}

/// `word` (ASCII letters) as a word of the list, in lower case; `None` when
/// it is not one (no word of the list is longer than eight letters).
fn bip39_word(list: &std::collections::HashSet<&'static str>, word: &[u8]) -> Option<&'static str> {
    let mut lower = [0u8; 8];
    if word.len() > lower.len() {
        return None;
    }
    for (to, from) in lower.iter_mut().zip(word) {
        *to = from.to_ascii_lowercase();
    }
    std::str::from_utf8(&lower[..word.len()])
        .ok()
        .and_then(|word| list.get(word).copied())
}

/// The fewest words of a recovery phrase.
const BIP39_MIN_WORDS: usize = 12;

/// The most bytes between two words of one phrase (D10-2).
pub(crate) const BIP39_MAX_GAP: usize = 16;

/// The words of a text as a phrase reads them (D10-2), in one pass over its
/// bytes: each run of ASCII letters is a word, and what lies between two
/// words is a gap, any bytes that are not ASCII letters (a blank of any
/// kind, Unicode's included, numbers, punctuation, quotes, JSON, Markdown),
/// where an HTML tag or entity (`<li>`, `&nbsp;`) and a JSON escape (`\n`,
/// `\u00a0`) count as gap too. Each word comes with whether it is joined to
/// the one before: false for the first, and after a gap of more than
/// [`BIP39_MAX_GAP`] bytes.
pub(crate) struct Bip39Words<'a> {
    text: &'a [u8],
    at: usize,
    first: bool,
}

impl<'a> Bip39Words<'a> {
    pub(crate) fn new(text: &'a [u8]) -> Self {
        Bip39Words {
            text,
            at: 0,
            first: true,
        }
    }

    /// The length of the gap's piece at `at`: a tag, an entity, an escape,
    /// or one byte.
    fn piece(&self, at: usize) -> usize {
        let text = self.text;
        let within = |close: u8, allowed: fn(u8) -> bool| {
            let end = (at + BIP39_MAX_GAP).min(text.len());
            text[at + 1..end]
                .iter()
                .position(|b| *b == close)
                .filter(|n| text[at + 1..at + 1 + n].iter().all(|b| allowed(*b)))
                .map(|n| n + 2)
        };
        match text[at] {
            b'<' => within(b'>', |b| b != b'<').unwrap_or(1),
            b'&' => within(b';', |b| b.is_ascii_alphanumeric() || b == b'#').unwrap_or(1),
            b'\\' => match text.get(at + 1) {
                Some(b'u')
                    if text
                        .get(at + 2..at + 6)
                        .is_some_and(|hex| hex.iter().all(u8::is_ascii_hexdigit)) =>
                {
                    6
                }
                Some(b'n' | b'r' | b't' | b'b' | b'f') => 2,
                _ => 1,
            },
            _ => 1,
        }
    }
}

impl<'a> Iterator for Bip39Words<'a> {
    type Item = (&'a [u8], bool);

    fn next(&mut self) -> Option<Self::Item> {
        let mut gap = 0usize;
        while self.at < self.text.len() && !self.text[self.at].is_ascii_alphabetic() {
            let piece = self.piece(self.at);
            gap += piece;
            self.at += piece;
        }
        if self.at >= self.text.len() {
            return None;
        }
        let start = self.at;
        while self.at < self.text.len() && self.text[self.at].is_ascii_alphabetic() {
            self.at += 1;
        }
        let joined = !self.first && gap <= BIP39_MAX_GAP;
        self.first = false;
        Some((&self.text[start..self.at], joined))
    }
}

/// The request's side of [`bip39_phrase`] (D9-4, D10-2): every run of
/// [`BIP39_MIN_WORDS`] BIP39 words or more in `text`, read as a phrase reads
/// them ([`Bip39Words`]), written in the canonical form a phrase is kept in
/// (lower case, single spaces), each run followed by a NUL. A run is
/// broken by a word not in the list and by a gap of more than
/// [`BIP39_MAX_GAP`] bytes; a kept phrase of 12, 15, 18, 21 or 24 words is
/// then found as a part of a run, which is every window of those lengths
/// at once. One pass over the bytes, the words written as they come and
/// taken back when their run ends short: the cost is linear.
#[must_use]
pub(crate) fn bip39_runs(text: &[u8]) -> Vec<u8> {
    let list = bip39_list();
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut count = 0usize;
    let end = |out: &mut Vec<u8>, start: &mut usize, count: &mut usize| {
        if *count >= BIP39_MIN_WORDS {
            out.push(0);
        } else {
            out.truncate(*start);
        }
        *start = out.len();
        *count = 0;
    };
    for (word, joined) in Bip39Words::new(text) {
        let found = bip39_word(list, word);
        if !joined || found.is_none() {
            end(&mut out, &mut start, &mut count);
        }
        if let Some(word) = found {
            if count > 0 {
                out.push(b' ');
            }
            out.extend_from_slice(word.as_bytes());
            count += 1;
        }
    }
    end(&mut out, &mut start, &mut count);
    out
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

/// A value of a field named as a secret: kept from four characters
/// (`min` when lower), unless it is a trivial form or a public form
/// ([`public_form`]: public under any name, D10-4); and always when a
/// neutral name would keep it ([`unnamed_value`]: a secret's name never
/// protects less, D11-1).
fn named_value(value: &str, min: usize) -> bool {
    unnamed_value(value, min)
        || (value.chars().count() >= min.min(NAMED_MIN_CHARS)
            && !trivial_form(value)
            && !public_form(value))
}

/// A value of a field not named as a secret: kept only when it has a
/// secret's shape ([`secret_shaped`]). (The public forms of the earlier
/// passes, a region, a host, words in lower case, a section line, a public
/// OAuth client, have none since the ninth: they were removed.) A phrase
/// (`Sub Rosa`), a name, a word is never kept here (ADR-0126 addendum of
/// 2026-11-11, D6-1).
fn unnamed_value(value: &str, min: usize) -> bool {
    secret_shaped(value, min) && !public_form(value)
}

/// The public identifiers that have a token's shape, public under any
/// name (D9-2 under a neutral name, D10-4 under every name, ADR-0126
/// addenda of 2026-11-12): a closed list of exact forms, anchored at both
/// ends, tested. No known token is written as one of them, and a key
/// whose name says a secret is not made secret by its name alone:
/// - an EVM address: `0x` and exactly 40 hex (a private key has 64: it
///   stays kept);
/// - an image digest: `sha256:` and 64 lower case hex, after an image's
///   name and `@` or alone;
/// - an IPFS CID: `Qm` and 44 base58 (v0), or `bafy` and 55 base32 in lower
///   case (v1, the 59 characters of a SHA-256 CID);
/// - a Firebase app identifier: `1:<digits>:(web|ios|android):<hex>`.
///
/// A bare 40 hex (a commit, and the old GitHub tokens) and a UUID (a
/// Heroku API key is one) are not here: they stay kept.
fn public_form(value: &str) -> bool {
    let hex =
        |text: &str, len: usize| text.len() == len && text.chars().all(|c| c.is_ascii_hexdigit());
    let lower_hex =
        |text: &str, len: usize| hex(text, len) && !text.chars().any(|c| c.is_ascii_uppercase());
    let evm = value.strip_prefix("0x").is_some_and(|rest| hex(rest, 40));
    let digest = {
        let (image, digest) = value.rsplit_once('@').unwrap_or(("", value));
        let image_ok = image
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._/:-".contains(c));
        image_ok
            && digest
                .strip_prefix("sha256:")
                .is_some_and(|rest| lower_hex(rest, 64))
    };
    let cid_v0 = value.strip_prefix("Qm").is_some_and(|rest| {
        rest.len() == 44
            && rest
                .chars()
                .all(|c| c.is_ascii_alphanumeric() && !"0OIl".contains(c))
    });
    let cid_v1 = value.strip_prefix("bafy").is_some_and(|rest| {
        rest.len() == 55
            && rest
                .chars()
                .all(|c| c.is_ascii_lowercase() || ('2'..='7').contains(&c))
    });
    let firebase = {
        let parts: Vec<&str> = value.split(':').collect();
        matches!(parts.as_slice(), ["1", number, platform, id]
            if !number.is_empty()
                && number.chars().all(|c| c.is_ascii_digit())
                && matches!(*platform, "web" | "ios" | "android")
                && !id.is_empty()
                && lower_hex(id, id.len()))
    };
    evm || digest || cid_v0 || cid_v1 || firebase
}

/// The shape of a secret under a field not named (D8-1, ADR-0126 addendum
/// of 2026-11-13), one of two:
/// - a known token's prefix ([`TOKEN_PREFIXES`]) followed by at least
///   `min` characters of a token;
/// - twenty characters or more, at [`UNNAMED_MIN_BITS`] per character or
///   more (measured: `the_unnamed_threshold_is_measured`), and not made of
///   segments that read as words or versions joined by `- . : @ / _`
///   ([`segmented_identifier`]): `kimi-k2-7-code`, `postgres:16-alpine`,
///   `web@1.4.2` never pass.
///
/// A blank, or a single word in lower case, never is (D1b).
fn secret_shaped(value: &str, min: usize) -> bool {
    if value.contains(char::is_whitespace) {
        return false;
    }
    if known_token(value, min) {
        return true;
    }
    if value.chars().all(|c| c.is_ascii_lowercase()) {
        return false;
    }
    value.chars().count() >= UNNAMED_MIN_CHARS
        && bits(value) >= UNNAMED_MIN_BITS
        && !segmented_identifier(value)
}

/// Under a field not named, a value without a token's prefix is kept from
/// this length...
pub const UNNAMED_MIN_CHARS: usize = 20;
/// ...and this many bits per character (Shannon), measured on generated
/// tokens of known shapes and on the public settings of `.env.example`
/// files (`the_unnamed_threshold_is_measured`, ADR-0126 addendum of
/// 2026-11-13): 3.5 let through only 89 % of the generated tokens (a hex
/// token of twenty characters sits lower), and between 2.8 and 3.5 the
/// public settings kept were the same nine contract addresses.
pub const UNNAMED_MIN_BITS: f64 = 3.0;

/// The prefixes of known tokens, derived from the public rules of gitleaks
/// (`config/gitleaks.toml`, the rules of the v8 series, each prefix as its
/// rule anchors it), plus this app's own (`cdm_`). A closed list, tested.
pub(crate) const TOKEN_PREFIXES: &[&str] = &[
    // AWS access keys.
    "AKIA",
    "ASIA",
    "ABIA",
    "ACCA",
    // GitHub.
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    // GitLab.
    "glpat-",
    "gldt-",
    "glptt-",
    "glrt-",
    "glsoat-",
    "glcbt-",
    // Slack.
    "xoxb-",
    "xoxa-",
    "xoxp-",
    "xoxr-",
    "xoxs-",
    "xoxe-",
    "xapp-",
    // Stripe (secret and restricted keys, webhook secrets; never `pk_`).
    "sk_live_",
    "sk_test_",
    "rk_live_",
    "rk_test_",
    "whsec_",
    // OpenAI, Anthropic.
    "sk-",
    "sk-proj-",
    "sk-ant-",
    // Google: API keys, OAuth access and refresh tokens.
    "AIza",
    "ya29.",
    "1//0",
    // SendGrid, Hugging Face, npm, PyPI.
    "SG.",
    "hf_",
    "npm_",
    "pypi-",
    // Shopify, DigitalOcean, Doppler, Linear, Postman, Databricks.
    "shpat_",
    "shpss_",
    "shpca_",
    "shppa_",
    "dop_v1_",
    "doo_v1_",
    "dor_v1_",
    "dp.pt.",
    "lin_api_",
    "PMAK-",
    "dapi",
    // Sentry, Grafana, Atlassian, Pulumi, HashiCorp Vault, age.
    "sntrys_",
    "sntryu_",
    "glc_",
    "glsa_",
    "ATATT",
    "pul-",
    "hvs.",
    "hvb.",
    "AGE-SECRET-KEY-1",
    // A JSON Web Token.
    "eyJ",
    // Carpe Diem.
    "cdm_",
];

/// Whether `value` starts with a known token's prefix followed by at least
/// `min` characters of a token (letters, digits, `_ - . / + =`).
fn known_token(value: &str, min: usize) -> bool {
    TOKEN_PREFIXES
        .iter()
        .any(|prefix| token_after(value, prefix, min))
}

/// [`known_token`], a publishable prefix left out
/// ([`PUBLISHABLE_TOKEN_PREFIXES`]): a secret's token (D9-1).
fn secret_token(value: &str, min: usize) -> bool {
    TOKEN_PREFIXES
        .iter()
        .filter(|prefix| !PUBLISHABLE_TOKEN_PREFIXES.contains(prefix))
        .any(|prefix| token_after(value, prefix, min))
}

/// Whether `value` is `prefix` followed by at least `min` characters of a
/// token (letters, digits, `_ - . / + =`).
fn token_after(value: &str, prefix: &str, min: usize) -> bool {
    value.strip_prefix(prefix).is_some_and(|rest| {
        rest.chars().count() >= min
            && rest
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_-./+=".contains(c))
    })
}

/// A piece of an address other than its scheme, host, port and password,
/// kept by the class of its field's name (D11-1, D12-4, V3; ADR-0126
/// addenda of 2026-11-12). Every class keeps first what a neutral name
/// keeps (a secret's shape, [`unnamed_value`]); the classes after it keep
/// more, never less (the invariant of monotony):
/// - a locating name with a weak secret's word (`INVITE_TOKEN_URL`): a
///   named value of eight characters or more (a shorter one is never
///   looked for), not public by its shape ([`public_value`]: a host, a
///   public client), that holds a digit or is sixteen characters or more;
/// - a secret's name: a named value that holds a digit or a symbol, unless
///   it is words in lower case joined by `-` or `_` (`x-access-token`), or
///   that is sixteen characters or more.
fn url_piece(piece: &str, class: Class, min: usize) -> bool {
    let long = piece.chars().count() >= ENTROPY_MIN_CHARS;
    unnamed_value(piece, min)
        || (class >= Class::LocatingWeak
            && named_value(piece, min)
            && piece.chars().count() >= min
            && !public_value(piece)
            && (long || piece.chars().any(|c| c.is_ascii_digit())))
        || (class == Class::Secret
            && named_value(piece, min)
            && piece.chars().any(|c| !c.is_ascii_alphabetic())
            && !lower_case_words(piece))
}

/// Words in lower case joined by `-` or `_` (`x-access-token`,
/// `client_credentials`): a symbol that marks no secret (D12-4).
fn lower_case_words(piece: &str) -> bool {
    piece.contains(['-', '_'])
        && piece
            .split(['-', '_'])
            .all(|word| !word.is_empty() && word.chars().all(|c| c.is_ascii_lowercase()))
}

/// The most levels of addresses nested in a parameter that are read: past
/// it, the value is kept whole (D12-1).
pub(crate) const MAX_NESTED_ADDRESSES: usize = 2;

/// A piece of an address, as [`url_pieces`] cuts it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum UrlPiece {
    /// The address whole: its reading is in doubt (D12-5).
    Whole(String),
    /// The password of `user:pass@`, or of each reading in doubt.
    Password(String),
    /// The path, `;` parameters, query and fragment whole.
    Tail(String),
    /// The user, a segment of the path, a piece of the query or fragment
    /// without `=`.
    Part(String),
    /// A `k=v` of the path's `;` parameters, the query or the fragment: its
    /// key (decoded) and value.
    Param(String, String),
}

/// The one cut of an address into its pieces (D12-3, ADR-0126 addendum of
/// 2026-11-12, pass 13), the same under every name; `None` when it holds
/// addresses nested deeper than [`MAX_NESTED_ADDRESSES`] (then kept whole,
/// D12-1). The scheme, the host and the port are never pieces. The cost is
/// linear in the value: each level is read once, and at most two are.
///
/// - The authority ends at the first `/ ? # ;`; its userinfo ends at its
///   last `@`, and gives a user and a password.
/// - Without an `@` there, a later `@` after a `:` of the authority (a
///   password written with a `/` or a `#`, or an `@` in the path after a
///   port) is a doubt (D11-3, D12-5): the address whole is a piece, each
///   such reading's password is one, and the path is read as if there were
///   no user, so that a token in it stands alone.
/// - The path's `;` parameters are read before its `/`: a
///   `;password=Hunt3r/2024` gives `Hunt3r/2024` (D12-3).
/// - A segment of the path is never a `k=v` (a base64 with its `=` stays
///   whole); the query and the fragment are cut on `&` and `;`.
/// - An address in a parameter's value (decoded) is read too, one level.
fn url_pieces(value: &str) -> Option<Vec<UrlPiece>> {
    let mut pieces = Vec::new();
    url_pieces_into(value, 1, &mut pieces).then_some(pieces)
}

fn url_pieces_into(value: &str, level: usize, pieces: &mut Vec<UrlPiece>) -> bool {
    let Some((_, rest)) = value.split_once("://") else {
        return true;
    };
    let end = rest.find(['/', '?', '#', ';']).unwrap_or(rest.len());
    let after = match rest[..end].rfind('@') {
        Some(at) => {
            let info = &rest[..at];
            let (user, password) = match info.split_once(':') {
                Some((user, password)) => (user, Some(password)),
                None => (info, None),
            };
            if !user.is_empty() {
                pieces.push(UrlPiece::Part(user.to_string()));
            }
            if let Some(password) = password {
                pieces.push(UrlPiece::Password(password.to_string()));
            }
            &rest[at + 1..]
        }
        None => {
            let colon = rest[..end].find(':');
            let doubts: Vec<&str> = rest
                .char_indices()
                .filter(|(at, c)| *c == '@' && *at > end && colon.is_some())
                .map(|(at, _)| &rest[..at])
                .collect();
            if !doubts.is_empty() {
                pieces.push(UrlPiece::Whole(value.to_string()));
                for info in doubts {
                    if let Some((_, password)) = info.split_once(':') {
                        pieces.push(UrlPiece::Password(password.to_string()));
                    }
                }
            }
            rest
        }
    };
    let tail = after
        .find(['/', '?', '#', ';'])
        .map_or("", |at| &after[at..]);
    if !tail.is_empty() && tail != "/" {
        pieces.push(UrlPiece::Tail(tail.to_string()));
    }
    let (before_fragment, fragment) = tail.split_once('#').unwrap_or((tail, ""));
    let (path, query) = before_fragment
        .split_once('?')
        .unwrap_or((before_fragment, ""));
    let (segments, parameters) = path.split_once(';').unwrap_or((path, ""));
    for segment in segments.split('/').filter(|segment| !segment.is_empty()) {
        pieces.push(UrlPiece::Part(segment.to_string()));
    }
    let parts = parameters
        .split(';')
        .chain(query.split(['&', ';']))
        .chain(fragment.split(['&', ';']))
        .filter(|part| !part.is_empty());
    for part in parts {
        match part.split_once('=') {
            Some((key, field)) => {
                let inner = percent_decoded(field);
                if address(&inner) {
                    if level >= MAX_NESTED_ADDRESSES {
                        return false;
                    }
                    if !url_pieces_into(&inner, level + 1, pieces) {
                        return false;
                    }
                }
                pieces.push(UrlPiece::Param(percent_decoded(key), field.to_string()));
            }
            None => pieces.push(UrlPiece::Part(part.to_string())),
        }
    }
    true
}

/// The class of a field's name ([`Class`]): a secret's name when it says a
/// secret, unless its last word locates and it holds no strong word; then
/// a weak locating name; a neutral name otherwise.
fn class_of(key: &str) -> Class {
    if !sensitive_key(key) {
        Class::Neutral
    } else if locating_name(key) && !strong_name(key) {
        Class::LocatingWeak
    } else {
        Class::Secret
    }
}

/// The last words of a name that say it locates something rather than
/// holds it (D11-1, pass 12): a closed list, tested. `REDIRECT_URI` and
/// `BASE_URL` end in one of them.
pub(crate) const LOCATING_WORDS: &[&str] = &[
    "url", "uri", "issuer", "endpoint", "host", "domain", "callback", "origin",
];

/// The words that keep a locating name a secret's name (`SECRET_URL`): a
/// closed list, tested.
pub(crate) const STRONG_WORDS: &[&str] = &[
    "secret",
    "password",
    "passwd",
    "pwd",
    "private",
    "credential",
];

/// Whether `key`'s last word locates ([`LOCATING_WORDS`]): such a name is
/// judged as a neutral one (`NEXTAUTH_URL`, `CARPE_OAUTH_ISSUER`,
/// `AUTH_CALLBACK`, `TOKEN_ENDPOINT`), unless it holds a strong word
/// ([`strong_name`]).
fn locating_name(key: &str) -> bool {
    key_words(key)
        .last()
        .is_some_and(|word| LOCATING_WORDS.contains(&word.as_str()))
}

/// Whether one of `key`'s words holds a strong word ([`STRONG_WORDS`]).
fn strong_name(key: &str) -> bool {
    key_words(key)
        .iter()
        .any(|word| STRONG_WORDS.iter().any(|strong| word.contains(strong)))
}

/// A value made of segments that read as words or versions, joined by
/// `- . : @ / _ ~` (`kimi-k2-7-code`, `postgres:16-alpine`, `web@1.4.2`,
/// `~/.hermes/skills`), each segment one of (D8-1, narrowed after review):
/// - a word: letters only;
/// - a version: digits, or `v` then digits (`1.4.2` cut on its dots);
/// - a short tag mixing letters and digits, three characters at most
///   (`k2`, `4o`, `x86`);
/// - a known word that mixes them ([`KNOWN_SEGMENTS`]: `arm64`, `utf8`).
///
/// A segment of four characters or more mixing letters and digits that is
/// none of those (`ab12x9`) makes the value not public: it then follows
/// the rule of twenty characters and the entropy.
fn segmented_identifier(value: &str) -> bool {
    let segments: Vec<&str> = value.split(['-', '.', ':', '@', '/', '_', '~']).collect();
    segments.len() >= 2
        && segments.iter().all(|segment| {
            let lower = segment.to_ascii_lowercase();
            let version = lower.strip_prefix('v').unwrap_or(&lower);
            segment.chars().all(|c| c.is_ascii_alphabetic())
                || (!version.is_empty() && version.chars().all(|c| c.is_ascii_digit()))
                || (segment.chars().count() <= 3
                    && segment.chars().all(|c| c.is_ascii_alphanumeric()))
                || KNOWN_SEGMENTS.contains(&lower.as_str())
        })
}

/// Known words of names, images and versions that mix letters and digits
/// (architectures, encodings, digests, runtimes): a closed list.
const KNOWN_SEGMENTS: &[&str] = &[
    "arm64", "amd64", "aarch64", "armv7", "armv8", "i386", "i686", "s390x", "ppc64le", "win32",
    "win64", "utf8", "utf16", "base32", "base64", "sha1", "sha256", "sha384", "sha512", "h264",
    "h265", "oauth2", "http2", "http3", "ipv4", "ipv6", "node18", "node20", "node22", "py311",
    "py312", "py313", "ubuntu22", "ubuntu24", "debian11", "debian12", "alpine3",
];

/// The trivial forms, which leave out even a value named as a secret: a
/// boolean or `null`, a decimal number, a scheme alone. So a PIN or a short
/// numeric password is not kept (D1c).
fn trivial_form(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "true" | "false" | "yes" | "no" | "on" | "off" | "null"
    ) || number(value)
        || SCHEMES.contains(&lower.as_str())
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
#[path = "secret_formats_form_tests.rs"]
mod form_tests;
#[cfg(test)]
#[path = "secret_formats_split_tests.rs"]
mod split_tests;
#[cfg(test)]
#[path = "secret_formats_tests.rs"]
mod tests;
