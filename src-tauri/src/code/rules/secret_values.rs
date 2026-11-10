//! The values of the secret files the app let a model read (lot C3.5,
//! fifth pass, ADR-0126 addendum of 2026-11-10, D1), so the provider proxy
//! refuses, outside a TEE, any request that carries one, whatever way it
//! took: the assistant's echo, the runtime's store of conversations
//! (`sessions/`, `state.db`, which the jail must read since the runtime
//! runs there), a note, a file the agent wrote.
//!
//! - **What is kept.** When the app serves an approved read, or a call that
//!   may send a secret's content runs, the values of the files it named are
//!   taken: the value of each `KEY=value` (or `KEY: value`, `"key": "value"`),
//!   and each other line of the file (a private key's body, a token alone).
//!   A value shorter than [`MIN_VALUE_CHARS`] or a banal one (`true`,
//!   `localhost`, a short number) is left out: it would refuse ordinary
//!   text, and it is not what a secret file holds a secret as.
//! - **Never in clear.** Each value is kept as keyed prints only: a rolling
//!   hash of its first [`ANCHOR`] bytes and an HMAC-SHA256 of the whole,
//!   both under a key the app keeps in the system keychain, in
//!   `code-secret-values.json` beside the marks. The jail may read the file:
//!   without the key it says nothing of the values.
//! - **Found as written and encoded.** Each value is kept as written, JSON
//!   escaped, percent-encoded, in hex (both cases) and in base64 (standard
//!   and URL, at each of the three alignments, so a value inside a longer
//!   base64 text is found). The proxy slides a window over the body as sent
//!   and over the strings its JSON decodes to (`\n`, `\"`, `\u…`).
//! - **Fails closed.** A file of prints that cannot be read, or a key the
//!   keychain will not give while prints exist, refuses every request but a
//!   TEE model's.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The file of prints, in the marks' folder.
pub const FILE_NAME: &str = "code-secret-values.json";

/// The shortest value kept, in characters (ADR-0126, 2026-11-10: a common
/// minimum for a password, and below it the values of a real `.env` are
/// flags, ports and hosts, which would refuse ordinary text).
pub const MIN_VALUE_CHARS: usize = 8;

/// The bytes a window looks at before a value is checked whole.
pub const ANCHOR: usize = 8;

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

/// The largest number of prints kept (the oldest go first).
const MAX_PRINTS: usize = 65_536;

const MERSENNE: u64 = (1 << 61) - 1;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
struct Print {
    /// The value's length in bytes, as written in this form.
    len: u32,
    /// The keyed rolling hash of its first [`ANCHOR`] bytes.
    anchor: u64,
    /// HMAC-SHA256 of the whole, hex.
    mac: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Store {
    #[serde(default)]
    prints: Vec<Print>,
}

static LOCK: Mutex<()> = Mutex::new(());
static KEY: Mutex<Option<[u8; 32]>> = Mutex::new(None);

#[cfg(all(not(debug_assertions), not(test)))]
const KEYCHAIN_SERVICE: &str = "xyz.carpediem.subrosa.code-secret-values";
#[cfg(all(debug_assertions, not(test)))]
const KEYCHAIN_SERVICE: &str = "xyz.carpediem.subrosa-dev.code-secret-values";
#[cfg(not(test))]
const KEYCHAIN_ACCOUNT: &str = "hmac-key";

/// A key for this process only (tests): the keychain is never touched.
#[cfg(test)]
pub fn use_test_key() {
    let mut key = KEY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if key.is_none() {
        *key = Some(rand::random());
    }
}

/// The key of the prints: in this process once read, else from the
/// keychain, made there when `create` and none exists.
fn key(create: bool) -> Result<[u8; 32], ()> {
    let mut held = KEY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(key) = *held {
        return Ok(key);
    }
    let key = keychain_key(create)?;
    *held = Some(key);
    Ok(key)
}

/// Tests never touch the keychain: no key unless [`use_test_key`].
#[cfg(test)]
fn keychain_key(_create: bool) -> Result<[u8; 32], ()> {
    Err(())
}

#[cfg(not(test))]
fn keychain_key(create: bool) -> Result<[u8; 32], ()> {
    let entry = keyring::Entry::new(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT).map_err(|_| ())?;
    match entry.get_password() {
        Ok(text) => hex_decode(&text).ok_or(()),
        Err(keyring::Error::NoEntry) if create => {
            let key: [u8; 32] = rand::random();
            entry.set_password(&hex(&key)).map_err(|_| ())?;
            Ok(key)
        }
        Err(_) => Err(()),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg_attr(test, allow(dead_code))]
fn hex_decode(text: &str) -> Option<[u8; 32]> {
    let text = text.trim();
    if text.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (at, pair) in text.as_bytes().chunks(2).enumerate() {
        out[at] = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

fn hmac(key: &[u8; 32], label: &[u8], message: &[u8]) -> [u8; 32] {
    let mut block = [0u8; 64];
    block[..32].copy_from_slice(key);
    let inner_key: Vec<u8> = block.iter().map(|b| b ^ 0x36).collect();
    let outer_key: Vec<u8> = block.iter().map(|b| b ^ 0x5c).collect();
    let mut inner = Sha256::new();
    inner.update(&inner_key);
    inner.update(label);
    inner.update(message);
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(&outer_key);
    outer.update(inner);
    outer.finalize().into()
}

/// The rolling hash's base, from the key: in `[2, MERSENNE)`.
fn base(key: &[u8; 32]) -> u64 {
    let bytes = hmac(key, b"anchor", b"");
    let raw = u64::from_le_bytes(bytes[..8].try_into().unwrap_or([0; 8]));
    2 + raw % (MERSENNE - 2)
}

fn mul(a: u64, b: u64) -> u64 {
    let product = u128::from(a) * u128::from(b);
    let low = (product & u128::from(MERSENNE)) as u64;
    let high = (product >> 61) as u64;
    let sum = low + high;
    if sum >= MERSENNE {
        sum - MERSENNE
    } else {
        sum
    }
}

fn add(a: u64, b: u64) -> u64 {
    let sum = a + b;
    if sum >= MERSENNE {
        sum - MERSENNE
    } else {
        sum
    }
}

fn sub(a: u64, b: u64) -> u64 {
    if a >= b {
        a - b
    } else {
        a + MERSENNE - b
    }
}

/// The keyed hash of `ANCHOR` bytes (the byte plus one, so a zero counts).
fn anchor_of(base: u64, bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(0, |hash, byte| add(mul(hash, base), u64::from(*byte) + 1))
}

/// The values of a secret file worth keeping.
#[must_use]
pub fn values(text: &str) -> Vec<String> {
    values_at_least(text, MIN_VALUE_CHARS)
}

fn values_at_least(text: &str, min: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty()
            || line.starts_with('#')
            || line.starts_with("//")
            || line.starts_with(';')
            || (line.starts_with("-----") && line.ends_with("-----"))
        {
            continue;
        }
        let value = assigned(line).unwrap_or(line);
        let value = unquoted(value);
        if worth_keeping(value, min) && !out.iter().any(|kept| kept == value) {
            out.push(value.to_string());
        }
    }
    out
}

/// The value of `KEY=value`, `export KEY=value`, `KEY: value`, `"key": "value"`.
fn assigned(line: &str) -> Option<&str> {
    let line = line.strip_prefix("export ").unwrap_or(line);
    let at = line.find(['=', ':'])?;
    let key = line[..at].trim().trim_matches('"').trim_matches('\'');
    let named = !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    if !named {
        return None;
    }
    let mut value = line[at + 1..].trim();
    value = value.trim_end_matches(',').trim();
    // A comment after an unquoted value.
    if !value.starts_with(['"', '\'']) {
        if let Some(cut) = value.find(" #") {
            value = value[..cut].trim();
        }
    }
    Some(value)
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

fn worth_keeping(value: &str, min: usize) -> bool {
    let chars = value.chars().count();
    if chars < min {
        return false;
    }
    // An address with no credential in it (no `user:pass@`, no query) is
    // where a service lives, not a secret: refusing it would refuse any
    // request that names the service.
    if let Some((_, rest)) = value.split_once("://") {
        if !rest.contains('@') && !rest.contains('?') && !rest.contains(char::is_whitespace) {
            return false;
        }
    }
    let lower = value.to_lowercase();
    if BANAL.contains(&lower.as_str()) {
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
    if word && chars < 20 {
        return false;
    }
    let local = [
        "http://localhost",
        "https://localhost",
        "http://127.0.0.1",
        "http://0.0.0.0",
    ];
    !local
        .iter()
        .any(|prefix| lower.starts_with(prefix) && lower.len() <= prefix.len() + 6)
}

/// The forms a value is looked for in.
#[must_use]
pub fn forms(value: &str) -> Vec<Vec<u8>> {
    let bytes = value.as_bytes();
    let mut out: Vec<Vec<u8>> = vec![bytes.to_vec()];
    if let Ok(json) = serde_json::to_string(value) {
        out.push(json.as_bytes()[1..json.len() - 1].to_vec());
    }
    out.push(urlencoding::encode(value).as_bytes().to_vec());
    out.push(hex(bytes).into_bytes());
    out.push(hex(bytes).to_uppercase().into_bytes());
    for engine in [
        &base64::engine::general_purpose::STANDARD_NO_PAD,
        &base64::engine::general_purpose::URL_SAFE_NO_PAD,
    ] {
        for lead in 0..3usize {
            let mut padded = vec![0u8; lead];
            padded.extend_from_slice(bytes);
            let encoded = engine.encode(&padded);
            // The characters that depend on the value's bytes alone.
            let from = (8 * lead).div_ceil(6);
            let to = (8 * (lead + bytes.len())) / 6;
            if to > from {
                out.push(encoded.as_bytes()[from..to].to_vec());
            }
        }
    }
    out.retain(|form| form.len() >= ANCHOR);
    out.sort();
    out.dedup();
    out
}

fn path() -> Option<std::path::PathBuf> {
    super::secret_sessions::file_in_folder(FILE_NAME)
}

fn read_store(path: &Path) -> Result<Store, ()> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).map_err(|_| ()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Store::default()),
        Err(_) => Err(()),
    }
}

/// Keeps the prints of the values of `text` (a secret file's content).
/// A store that cannot be read is never written over; a key the keychain
/// will not give keeps nothing, said in the log.
pub fn remember(text: &str) {
    let values = values(text);
    if values.is_empty() {
        return;
    }
    let Some(path) = path() else { return };
    let Ok(key) = key(true) else {
        tracing::warn!(
            "code rules: the keychain gave no key; the values of a secret file were not kept"
        );
        return;
    };
    let _held = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Ok(mut store) = read_store(&path) else {
        tracing::warn!(
            "code rules: the secret values' file cannot be read; it is not written over"
        );
        return;
    };
    let base = base(&key);
    let before = store.prints.len();
    for value in &values {
        for form in forms(value) {
            let print = Print {
                len: u32::try_from(form.len()).unwrap_or(u32::MAX),
                anchor: anchor_of(base, &form[..ANCHOR]),
                mac: hex(&hmac(&key, b"value", &form)),
            };
            if !store.prints.contains(&print) {
                store.prints.push(print);
            }
        }
    }
    if store.prints.len() == before {
        return;
    }
    let excess = store.prints.len().saturating_sub(MAX_PRINTS);
    store.prints.drain(..excess);
    let written = serde_json::to_string(&store)
        .map_err(|error| error.to_string())
        .and_then(|body| {
            let temp = path.with_extension(format!("json.{}.tmp", uuid::Uuid::new_v4().simple()));
            std::fs::write(&temp, body).map_err(|error| error.to_string())?;
            std::fs::rename(&temp, &path).map_err(|error| error.to_string())
        });
    if let Err(error) = written {
        tracing::warn!(%error, "code rules: the values of a secret file were not written");
    }
}

/// Keeps the prints of the values of the secret files at `paths` (read by
/// the app's confined reader, bounded).
pub fn remember_files(paths: &[std::path::PathBuf]) {
    for path in paths {
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            continue;
        };
        if let Ok((bytes, _)) = crate::confined_read::read_prefix_beneath(
            folder,
            Path::new(name),
            super::secret_sessions::MAX_SERVED_BYTES as u64,
        ) {
            remember(&String::from_utf8_lossy(&bytes));
        }
    }
}

/// The secret files a session's pending call may read, kept until the call
/// ran (`/rules/secret-read`): their values are kept then.
static EXPECTED: std::sync::LazyLock<Mutex<HashMap<String, Vec<std::path::PathBuf>>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

/// The service let `session` run a call that may send the content of the
/// secret files at `paths`.
pub fn expect(session: &str, paths: Vec<std::path::PathBuf>) {
    if session.is_empty() || paths.is_empty() {
        return;
    }
    let mut expected = EXPECTED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if expected.len() >= 1024 {
        expected.clear();
    }
    expected
        .entry(session.to_string())
        .or_default()
        .extend(paths);
}

/// The call of `session` ran: the values of the files it may have sent are
/// kept.
pub fn remember_expected(session: &str) {
    let paths = EXPECTED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(session)
        .unwrap_or_default();
    remember_files(&paths);
}

/// The prints, ready to look for, keyed by anchor.
struct Prints {
    key: [u8; 32],
    base: u64,
    by_anchor: HashMap<u64, Vec<(usize, String)>>,
    /// One bit per anchor's low bits: most windows are passed over without
    /// a lookup.
    seen: Vec<u64>,
}

const SEEN_BITS: u64 = 1 << 20;

fn load() -> Result<Option<Prints>, ()> {
    let Some(path) = path() else {
        // No folder known: nothing can be said.
        return Err(());
    };
    let store = read_store(&path)?;
    if store.prints.is_empty() {
        return Ok(None);
    }
    prints_of(store, key(false))
}

fn prints_of(store: Store, key: Result<[u8; 32], ()>) -> Result<Option<Prints>, ()> {
    let key = key?;
    let mut by_anchor: HashMap<u64, Vec<(usize, String)>> = HashMap::new();
    for print in store.prints {
        by_anchor
            .entry(print.anchor)
            .or_default()
            .push((print.len as usize, print.mac));
    }
    let mut seen = vec![0u64; (SEEN_BITS / 64) as usize];
    for anchor in by_anchor.keys() {
        let bit = anchor % SEEN_BITS;
        seen[(bit / 64) as usize] |= 1 << (bit % 64);
    }
    Ok(Some(Prints {
        base: base(&key),
        key,
        by_anchor,
        seen,
    }))
}

fn found_in(prints: &Prints, text: &[u8]) -> bool {
    if text.len() < ANCHOR {
        return false;
    }
    let mut power = 1u64;
    for _ in 1..ANCHOR {
        power = mul(power, prints.base);
    }
    let mut hash = anchor_of(prints.base, &text[..ANCHOR]);
    let mut at = 0usize;
    loop {
        let bit = hash % SEEN_BITS;
        let maybe = prints.seen[(bit / 64) as usize] & (1 << (bit % 64)) != 0;
        if let Some(candidates) = maybe.then(|| prints.by_anchor.get(&hash)).flatten() {
            for (len, mac) in candidates {
                if at + len <= text.len() {
                    let got = hex(&hmac(&prints.key, b"value", &text[at..at + len]));
                    if bool::from(subtle::ConstantTimeEq::ct_eq(
                        got.as_bytes(),
                        mac.as_bytes(),
                    )) {
                        return true;
                    }
                }
            }
        }
        if at + ANCHOR >= text.len() {
            return false;
        }
        let out = u64::from(text[at]) + 1;
        let into = u64::from(text[at + ANCHOR]) + 1;
        hash = add(mul(sub(hash, mul(out, power)), prints.base), into);
        at += 1;
    }
}

/// The strings a JSON body decodes to, joined.
fn decoded_strings(body: &[u8]) -> Option<Vec<u8>> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    let mut out = Vec::new();
    let mut stack = vec![&value];
    while let Some(value) = stack.pop() {
        match value {
            serde_json::Value::String(text) => {
                out.extend_from_slice(text.as_bytes());
                out.push(0);
            }
            serde_json::Value::Array(items) => stack.extend(items.iter()),
            serde_json::Value::Object(fields) => {
                for (name, field) in fields {
                    out.extend_from_slice(name.as_bytes());
                    out.push(0);
                    stack.push(field);
                }
            }
            _ => {}
        }
    }
    Some(out)
}

/// The prints, or their key, could not be read: nothing can be said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unreadable;

/// Whether `body` carries a value the app served: `Ok(false)` when none
/// is kept; [`Unreadable`] when the prints or their key cannot be read.
pub fn carried_in(body: &[u8]) -> Result<bool, Unreadable> {
    let Some(prints) = load().map_err(|()| Unreadable)? else {
        return Ok(false);
    };
    if found_in(&prints, body) {
        return Ok(true);
    }
    Ok(decoded_strings(body).is_some_and(|text| found_in(&prints, &text)))
}

/// Whether any value is kept (the prints file holds one).
#[must_use]
pub fn any_kept() -> bool {
    path().is_some_and(|path| read_store(&path).map_or(true, |store| !store.prints.is_empty()))
}

#[cfg(test)]
#[path = "secret_values_tests.rs"]
mod tests;
