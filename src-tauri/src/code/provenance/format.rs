//! The journal's lines, its checkpoints and the note that carries them
//! (ADR-0131, "Format"). Version 1.
//!
//! A line is the canonical JSON of
//! `{"at", "body", "prev", "run", "seq", "type", "v"}`, and its hash is the
//! SHA-256 of those exact bytes, in lowercase hex. `prev` is the hash of the
//! run's line before it, [`GENESIS`] for the first. A checkpoint is a line
//! of type `checkpoint` whose body holds an Ed25519 signature, by the
//! device's provenance key, over [`signed_message`].
//!
//! A note is UTF-8 text: the [`NOTE_HEADER`] line, then one journal line
//! per text line, in order from seq 1, each ended by `\n`, the last a
//! checkpoint.

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde_json::{json, Map, Value};
use sha2::Digest as _;

use super::canonical;

/// The version of the format, in every line (`v`).
pub const FORMAT_VERSION: i64 = 1;
/// The first line of a note.
pub const NOTE_HEADER: &str = "subrosa-provenance/1";
/// The `prev` of a run's first line.
pub const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";
/// What a checkpoint's signature is over starts with these bytes.
pub const SIGNATURE_DOMAIN: &str = "subrosa-provenance/1 checkpoint\n";
/// The git notes ref the journal is exported to.
pub const NOTES_REF: &str = "refs/notes/subrosa-provenance";

/// Every type of line version 1 knows. A verifier refuses any other: a new
/// type is a new version, never something an old verifier passes over.
pub const TYPES: &[&str] = &[
    "run.started",
    "invocation",
    "run.status",
    "tool.call",
    "write",
    "approval",
    "model.usage",
    "error",
    "condensation",
    "checkpoint",
];

/// The types a condensation may forget: what the model was shown, never
/// what the run did to the folder, what was decided or a checkpoint.
pub const FORGETTABLE: &[&str] = &["tool.call", "model.usage", "error"];

/// The only receipt status version 1 admits. Carpe Diem returns no
/// attestation receipt per completion (ADR-0128): a receipt that says
/// anything else is one this format cannot check, and is refused.
pub const RECEIPT_ABSENT: &str = "absent";

/// Lowercase hex.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// SHA-256 of `bytes`, lowercase hex.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&sha2::Sha256::digest(bytes))
}

/// HMAC-SHA256 (RFC 2104) of `message` under `key`, lowercase hex: the
/// keyed print a line carries for what a bare SHA-256 would give away to a
/// dictionary (a command, a message, a rule, a name that is not shown).
/// Written out here over `sha2` rather than adding a crate; checked
/// against RFC 4231.
#[must_use]
pub fn hmac_sha256_hex(key: &[u8], message: &[u8]) -> String {
    const BLOCK: usize = 64;
    let mut block = [0u8; BLOCK];
    if key.len() > BLOCK {
        block[..32].copy_from_slice(&sha2::Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = sha2::Sha256::new();
    inner.update(block.map(|b| b ^ 0x36));
    inner.update(message);
    let inner = inner.finalize();
    let mut outer = sha2::Sha256::new();
    outer.update(block.map(|b| b ^ 0x5c));
    outer.update(inner);
    hex(&outer.finalize())
}

/// Whether `text` is an exact git object name: 40 or 64 lowercase hex
/// digits, nothing git could read as an option or a revision expression.
#[must_use]
pub fn is_oid(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Whether `text` is 64 lowercase hex digits.
#[must_use]
pub fn is_hash(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Standard base64, padded.
#[must_use]
pub fn b64(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

/// Standard base64 back to bytes, only in its canonical spelling.
#[must_use]
pub fn unb64(text: &str) -> Option<Vec<u8>> {
    let bytes = STANDARD.decode(text).ok()?;
    (b64(&bytes) == text).then_some(bytes)
}

/// The fingerprint of a public key: SHA-256 of its 32 bytes, hex.
#[must_use]
pub fn fingerprint(public: &[u8; 32]) -> String {
    sha256_hex(public)
}

/// One line of the journal, parsed.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub at: String,
    pub body: Value,
    pub prev: String,
    pub run: String,
    pub seq: u64,
    pub kind: String,
    /// The line's bytes, canonical.
    pub text: String,
    /// SHA-256 of `text`, hex.
    pub hash: String,
}

/// Why a line could not be made or read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Malformed(pub String);

/// Makes the line of `body` at `seq` after `prev`.
pub fn line(
    run: &str,
    seq: u64,
    kind: &str,
    at: &str,
    body: Value,
    prev: &str,
) -> Result<Line, Malformed> {
    let seq_value = i64::try_from(seq).map_err(|_| Malformed("seq out of range".into()))?;
    let value = json!({
        "at": at,
        "body": body,
        "prev": prev,
        "run": run,
        "seq": seq_value,
        "type": kind,
        "v": FORMAT_VERSION,
    });
    let text = canonical::to_string(&value).map_err(|e| Malformed(e.0.to_string()))?;
    let hash = sha256_hex(text.as_bytes());
    Ok(Line {
        at: at.to_string(),
        body,
        prev: prev.to_string(),
        run: run.to_string(),
        seq,
        kind: kind.to_string(),
        text,
        hash,
    })
}

/// The canonical text of a body alone (what the database's `body` holds).
pub fn body_text(body: &Value) -> Result<String, Malformed> {
    canonical::to_string(body).map_err(|e| Malformed(e.0.to_string()))
}

/// Reads one line of a note: canonical, its fields exactly the seven of
/// version 1, each of its type.
pub fn parse_line(text: &str) -> Result<Line, Malformed> {
    let value = canonical::parse(text).map_err(|e| Malformed(e.0.to_string()))?;
    let Value::Object(map) = value else {
        return Err(Malformed("a line is an object".into()));
    };
    let expected = ["at", "body", "prev", "run", "seq", "type", "v"];
    if map.len() != expected.len() || !expected.iter().all(|key| map.contains_key(*key)) {
        return Err(Malformed("a line has exactly seven fields".into()));
    }
    if map.get("v").and_then(Value::as_i64) != Some(FORMAT_VERSION) {
        return Err(Malformed("a line of another version".into()));
    }
    let string = |key: &str| -> Result<String, Malformed> {
        map.get(key)
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| Malformed(format!("`{key}` is not a string")))
    };
    let seq = map
        .get("seq")
        .and_then(Value::as_u64)
        .filter(|seq| *seq >= 1)
        .ok_or_else(|| Malformed("`seq` is not a number from 1".into()))?;
    let body = map
        .get("body")
        .filter(|body| body.is_object())
        .cloned()
        .ok_or_else(|| Malformed("`body` is not an object".into()))?;
    let prev = string("prev")?;
    if !is_hash(&prev) {
        return Err(Malformed("`prev` is not a hash".into()));
    }
    Ok(Line {
        at: string("at")?,
        body,
        prev,
        run: string("run")?,
        seq,
        kind: string("type")?,
        text: text.to_string(),
        hash: sha256_hex(text.as_bytes()),
    })
}

/// What a checkpoint's signature is over: [`SIGNATURE_DOMAIN`], then the
/// canonical JSON of `{"body": <the body without "signature">, "run",
/// "seq", "v"}`, `seq` being the checkpoint line's own.
pub fn signed_message(run: &str, seq: u64, body: &Value) -> Result<Vec<u8>, Malformed> {
    let Value::Object(map) = body else {
        return Err(Malformed("a checkpoint's body is an object".into()));
    };
    let mut unsigned: Map<String, Value> = map.clone();
    unsigned.remove("signature");
    let seq = i64::try_from(seq).map_err(|_| Malformed("seq out of range".into()))?;
    let value =
        json!({"body": Value::Object(unsigned), "run": run, "seq": seq, "v": FORMAT_VERSION});
    let text = canonical::to_string(&value).map_err(|e| Malformed(e.0.to_string()))?;
    let mut message = SIGNATURE_DOMAIN.as_bytes().to_vec();
    message.extend_from_slice(text.as_bytes());
    Ok(message)
}

/// Writes a note from the lines of one run, in order.
#[must_use]
pub fn render_note(lines: &[Line]) -> String {
    let mut out = String::with_capacity(lines.iter().map(|l| l.text.len() + 1).sum::<usize>() + 32);
    out.push_str(NOTE_HEADER);
    out.push('\n');
    for line in lines {
        out.push_str(&line.text);
        out.push('\n');
    }
    out
}

/// The text lines of a note after its header, or why it is not one: no
/// header, not ended by a new line (a cut note), an empty line.
pub fn split_note(note: &str) -> Result<Vec<&str>, (usize, Malformed)> {
    let Some(rest) = note
        .strip_prefix(NOTE_HEADER)
        .and_then(|r| r.strip_prefix('\n'))
    else {
        return Err((0, Malformed("not a provenance note of version 1".into())));
    };
    if rest.is_empty() {
        return Err((1, Malformed("the note holds no line".into())));
    }
    let Some(body) = rest.strip_suffix('\n') else {
        let count = rest.split('\n').count();
        return Err((
            count,
            Malformed("the note is cut: its last line does not end".into()),
        ));
    };
    let lines: Vec<&str> = body.split('\n').collect();
    if let Some(i) = lines.iter().position(|l| l.is_empty()) {
        return Err((i + 1, Malformed("an empty line".into())));
    }
    Ok(lines)
}
