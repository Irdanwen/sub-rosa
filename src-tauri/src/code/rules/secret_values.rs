//! The values of the secret files the app let a model read (lot C3.5,
//! fifth pass, ADR-0126 addendum of 2026-11-10, D1), so the provider proxy
//! refuses, outside a TEE, any request that carries one, whatever way it
//! took: the assistant's echo, the runtime's store of conversations
//! (`sessions/`, `state.db`, which the jail must read since the runtime
//! runs there), a note, a file the agent wrote.
//!
//! - **What is kept.** When the app serves an approved read, or a call that
//!   may send a secret's content runs, the secret fields of the files it
//!   named are taken, read as their format writes them (`secret_formats`,
//!   sixth pass): a password, a token, a secret, a private key, an `auth`;
//!   never a region, a host, a bucket or a public identifier.
//! - **Never in clear.** Each value is kept as keyed prints only: a rolling
//!   hash of its first [`ANCHOR`] bytes and an HMAC-SHA256 of the whole,
//!   under a key in [`KEY_FILE_NAME`] (`0600`, beside the marks, refused to
//!   the jail by its kernel), in `code-secret-values.json`. The jail may
//!   read the prints: without the key they say nothing of the values.
//! - **Found as written and encoded.** Each value is kept as written, JSON
//!   escaped, percent-encoded, in hex, in base64 (standard and URL, at each
//!   of the three alignments), without its blanks and, from
//!   [`CASE_BLIND_CHARS`] characters, in lower case. The proxy slides a
//!   window over the body as sent, over the strings its JSON decodes to
//!   without blanks (base64 cut in lines), the same in lower case, and the
//!   hex of a dump made of groups (`xxd`).
//! - **Fails closed.** A file of prints that cannot be read, or a key that
//!   cannot be read while prints exist, refuses every request but a TEE
//!   model's, and says how to reopen (forget them in Settings, Privacy).
//! - **Forgotten on request.** "Forget them" forgets the marks and these
//!   prints: copies already written may then go to any model.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The file of prints, in the marks' folder.
pub const FILE_NAME: &str = "code-secret-values.json";

/// The bytes a window looks at before a value is checked whole.
pub const ANCHOR: usize = 8;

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

/// The key of the prints, beside them in the app's data folder (`0600`),
/// which the jail's kernel refuses to read (ADR-0140, addendum of
/// 2026-11-10): no keychain prompt, and a release build reads it as a
/// debug one does.
pub const KEY_FILE_NAME: &str = "code-secret-values-key";

/// A key for this process only (tests): no file is touched.
#[cfg(test)]
pub fn use_test_key() {
    let mut key = KEY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if key.is_none() {
        *key = Some(rand::random());
    }
}

/// The key of the prints: in this process once read, else from its file,
/// made there when `create` and none exists.
fn key(create: bool) -> Result<[u8; 32], ()> {
    let mut held = KEY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(key) = *held {
        return Ok(key);
    }
    let path = super::secret_sessions::file_in_folder(KEY_FILE_NAME).ok_or(())?;
    let key = key_from_file(&path, create)?;
    *held = Some(key);
    Ok(key)
}

/// Tests read their own key (`use_test_key`) and touch no file here, but
/// the test of the key's file (`TEST_FILE_KEY`, under the folder's lock).
#[cfg(test)]
fn key_from_file(path: &Path, create: bool) -> Result<[u8; 32], ()> {
    if TEST_FILE_KEY.load(std::sync::atomic::Ordering::SeqCst) {
        read_or_make_key(path, create)
    } else {
        Err(())
    }
}

#[cfg(test)]
pub(crate) static TEST_FILE_KEY: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[cfg(not(test))]
fn key_from_file(path: &Path, create: bool) -> Result<[u8; 32], ()> {
    read_or_make_key(path, create)
}

/// Reads the key at `path`, or makes it there (`0600`, never through a
/// link, never over a file) when `create` and none exists.
fn read_or_make_key(path: &Path, create: bool) -> Result<[u8; 32], ()> {
    match std::fs::read_to_string(path) {
        Ok(text) => hex_decode(&text).ok_or(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && create => {
            use std::io::Write as _;
            let key: [u8; 32] = rand::random();
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt as _;
                options.mode(0o600);
            }
            let mut file = options.open(path).map_err(|_| ())?;
            file.write_all(hex(&key).as_bytes()).map_err(|_| ())?;
            Ok(key)
        }
        Err(_) => Err(()),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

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

/// The values of a secret file worth keeping (its format's secret fields,
/// `secret_formats`), named `path`.
#[must_use]
pub fn values_of(path: &Path, text: &str) -> Vec<String> {
    super::secret_formats::extract(path, text).values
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
    // As the views a request is read in write it (D1b): without blanks,
    // and, from sixteen characters, in lower case.
    let squeezed: Vec<u8> = bytes
        .iter()
        .copied()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    out.push(squeezed);
    if value.chars().count() >= CASE_BLIND_CHARS {
        out.push(value.to_lowercase().into_bytes());
    }
    out.retain(|form| form.len() >= ANCHOR);
    out.sort();
    out.dedup();
    out
}

/// From this length a value is also looked for without its case.
pub const CASE_BLIND_CHARS: usize = 16;

fn store_path() -> Option<std::path::PathBuf> {
    super::secret_sessions::file_in_folder(FILE_NAME)
}

fn read_store(path: &Path) -> Result<Store, ()> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).map_err(|_| ()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Store::default()),
        Err(_) => Err(()),
    }
}

/// Keeps the prints of the values of `text`, the content of the secret
/// file `path`. A store that cannot be read is never written over; a key
/// that cannot be read or made keeps nothing, said in the log.
pub fn remember(path: &Path, text: &str) {
    remember_extraction(path, super::secret_formats::extract(path, text));
}

/// [`remember`], from the file's bytes: a database is read as its cells
/// (D7-5).
pub fn remember_bytes(path: &Path, bytes: &[u8]) {
    remember_extraction(path, super::secret_formats::extract_bytes(path, bytes));
}

fn remember_extraction(path: &Path, extraction: super::secret_formats::Extraction) {
    // What the project already makes readable protects nothing (D6-1a,
    // D7-1, D7-2).
    let (values, _) = super::secret_public::not_readable(path, extraction);
    if values.is_empty() {
        return;
    }
    let Some(store) = store_path() else { return };
    // Never a new key under prints made with another (D6-4): those prints
    // would match nothing again, silently. The key missing while prints
    // exist, every request but a TEE model's stays refused, and "Forget
    // them" is the remedy (it removes the prints and the key together).
    let has_prints = read_store(&store).map_or(true, |kept| !kept.prints.is_empty());
    let Ok(key) = key(!has_prints) else {
        tracing::warn!(
            "code rules: the key of the secret values cannot be read, or is missing while values are kept; nothing more is kept until they are forgotten"
        );
        return;
    };
    let _held = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Ok(mut kept) = read_store(&store) else {
        tracing::warn!(
            "code rules: the secret values' file cannot be read; it is not written over"
        );
        return;
    };
    let base = base(&key);
    let before = kept.prints.len();
    for value in &values {
        for form in forms(value) {
            let print = Print {
                len: u32::try_from(form.len()).unwrap_or(u32::MAX),
                anchor: anchor_of(base, &form[..ANCHOR]),
                mac: hex(&hmac(&key, b"value", &form)),
            };
            if !kept.prints.contains(&print) {
                kept.prints.push(print);
            }
        }
    }
    if kept.prints.len() == before {
        return;
    }
    let excess = kept.prints.len().saturating_sub(MAX_PRINTS);
    kept.prints.drain(..excess);
    let written = serde_json::to_string(&kept)
        .map_err(|error| error.to_string())
        .and_then(|body| {
            let temp = store.with_extension(format!("json.{}.tmp", uuid::Uuid::new_v4().simple()));
            std::fs::write(&temp, body).map_err(|error| error.to_string())?;
            std::fs::rename(&temp, &store).map_err(|error| error.to_string())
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
            remember_bytes(path, &bytes);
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
    let Some(path) = store_path() else {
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

/// The routing fields of a request, at its root, left out of the search
/// when their value is a scalar (D8-1, ADR-0126 addendum of 2026-11-13,
/// turned over after review): they set where and how the request goes, and
/// no model reads them as text; a model's name kept as a value would
/// otherwise refuse every request sent to that model. Everything else is
/// searched, a field unknown today included (`response_format`, `contents`
/// and `systemInstruction` of other APIs, a field yet to come); an object
/// or an array is searched even under one of these names. `stop` is left
/// out only as a boolean, `tool_choice` only as a string.
const ROUTING_FIELDS: &[&str] = &[
    "model",
    "provider",
    "stream",
    "temperature",
    "top_p",
    "top_k",
    "max_tokens",
    "max_completion_tokens",
    "n",
    "seed",
    "stop",
    "tool_choice",
    "stream_options",
    "reasoning_effort",
    "user",
];

/// Whether the root field `name` holding `value` routes the request and is
/// left out of the search ([`ROUTING_FIELDS`]).
fn routing(name: &str, value: &serde_json::Value) -> bool {
    use serde_json::Value;
    ROUTING_FIELDS.contains(&name)
        && match (name, value) {
            ("stop", value) => value.is_boolean(),
            ("tool_choice", value) => value.is_string(),
            (_, Value::Object(_) | Value::Array(_)) => false,
            _ => true,
        }
}

/// The strings of a JSON body, each followed by a NUL, and the names of its
/// fields; the routing fields of its root left out ([`routing`]); `None`
/// when the body is not JSON.
fn decoded_strings(body: &[u8]) -> Option<Vec<u8>> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    let mut out = Vec::new();
    let mut stack: Vec<&serde_json::Value> = match &value {
        serde_json::Value::Object(fields) => fields
            .iter()
            .filter(|(name, field)| !routing(name, field))
            .map(|(name, field)| {
                out.extend_from_slice(name.as_bytes());
                out.push(0);
                field
            })
            .collect(),
        other => vec![other],
    };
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
    // The strings a JSON body decodes to (else the body as sent, read as
    // sent too), without blanks (base64 cut in lines), in lower case (hex,
    // a value in upper case), and the hex of a dump made of groups (`xxd`)
    // (D1b).
    let decoded = match decoded_strings(body) {
        Some(decoded) => decoded,
        None => {
            if found_in(&prints, body) {
                return Ok(true);
            }
            body.to_vec()
        }
    };
    // A recovery phrase however the request writes it: its runs of BIP39
    // words in canonical form, as the phrase is kept (D9-4).
    let phrases = super::secret_formats::bip39_runs(&decoded);
    if !phrases.is_empty() && found_in(&prints, &phrases) {
        return Ok(true);
    }
    let squeezed: Vec<u8> = decoded
        .iter()
        .copied()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if found_in(&prints, &squeezed) {
        return Ok(true);
    }
    if found_in(&prints, &squeezed.to_ascii_lowercase()) {
        return Ok(true);
    }
    Ok(found_in(&prints, &hex_groups(&decoded)))
}

/// The hex of a dump written in groups (`xxd`, `od -x`, `hexdump`): its
/// hex words joined in lower case, offsets and the text column left out.
fn hex_groups(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for word in text.split(|b| b.is_ascii_whitespace()) {
        let hex = word.len() >= 2
            && word.len() <= 8
            && word.len() % 2 == 0
            && word.iter().all(u8::is_ascii_hexdigit);
        if hex {
            out.extend(word.iter().map(u8::to_ascii_lowercase));
        }
    }
    out
}

/// Forgets every value kept (the person's "Forget them"): copies already
/// written (in conversations, in files) may then go to any model.
pub fn forget_all() {
    let Some(path) = store_path() else { return };
    let _held = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // The prints, then their key (D6-4): the next served read makes both
    // anew, never a key under prints it did not make.
    let key_file = super::secret_sessions::file_in_folder(KEY_FILE_NAME);
    for file in std::iter::once(path).chain(key_file) {
        if let Err(error) = std::fs::remove_file(&file) {
            if error.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(%error, "code rules: the secret values were not forgotten");
            }
        }
    }
    *KEY.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
}

/// Whether any value is kept (the prints file holds one).
#[must_use]
pub fn any_kept() -> bool {
    store_path()
        .is_some_and(|path| read_store(&path).map_or(true, |store| !store.prints.is_empty()))
}

#[cfg(test)]
#[path = "secret_values_tests.rs"]
mod tests;
