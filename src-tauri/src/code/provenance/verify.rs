//! The offline verifier (ADR-0131, "Verifying").
//!
//! It reads a note and nothing else but the keys it is told to trust and,
//! for a commit, the diff git computes for it. It checks, in order, line
//! by line: the note's shape, each line's canonical form, its time and its
//! run, the continuity of `seq` from 1, the chain of hashes, the type and
//! the exact fields of each body (their form included), each condensation
//! against the lines it forgets, each checkpoint's signature, its key and
//! the lines it says were lost; then that the note ends on a checkpoint,
//! and for a commit that the base is the commit's first parent and that
//! every file the diff changes is the state the journal last recorded for
//! it. The first fault ends the verification, and is the verdict. Anything
//! it cannot read, a key it does not trust, a journal that lost lines and a
//! diff it could not compare are faults: it never says "verified" by
//! default.
//!
//! A fault's sentence never quotes what a note says before its signature
//! passed (second pass, E1): a type, a path or a field of a note that did
//! not pass is named by its place, never shown. What it quotes after (a
//! path of the commit's diff) is escaped where it is shown
//! ([`super::format::shown`]).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use ed25519_dalek::{Signature, VerifyingKey};
use serde_json::{Map, Value};

use super::format::{
    self, fingerprint, is_hash, is_oid, is_text, is_word, parse_line, split_note, unb64, Line,
    ATTESTATION, FORGETTABLE, GENESIS, RECEIPT_ABSENT, TYPES,
};

/// The keys a verification trusts: their 32 bytes.
#[derive(Clone, Debug, Default)]
pub struct Trust {
    pub keys: Vec<[u8; 32]>,
}

impl Trust {
    fn trusts(&self, public: &[u8; 32]) -> bool {
        self.keys.iter().any(|key| key == public)
    }
}

/// One file a commit's diff changes, as git computed it: its path from the
/// repository's top, and its mode and object after the commit (`None`
/// when the commit removes it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub path: String,
    pub after: Option<(String, String)>,
}

/// A commit's diff from the base its note names, and the commit's first
/// parent as git reads it (`None` for a root commit).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitFacts {
    pub commit: String,
    pub base: Option<String>,
    pub parent: Option<String>,
    pub changes: Vec<Change>,
}

/// What the verification compares the note with.
#[derive(Clone, Debug, Default)]
pub struct Expect {
    /// The commit the note was read from: its last checkpoint must name it.
    pub commit: Option<String>,
    /// The diff of that commit, when the repository could give it. A note
    /// that ends on a commit checkpoint without it is not verified.
    pub facts: Option<CommitFacts>,
}

/// The first fault: the text line of the note (1 is the first journal
/// line, 0 the note as a whole), the line's seq when it was read, a stable
/// code and a sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault {
    pub line: usize,
    pub seq: Option<u64>,
    pub code: &'static str,
    pub message: String,
}

/// What a verified note says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub run: String,
    pub lines: usize,
    pub checkpoints: usize,
    /// The fingerprints of the keys that signed it.
    pub keys: BTreeSet<String>,
    /// The run's engine, mode and source as its start (or, without one, its
    /// first invocation) recorded them.
    pub engine: Option<String>,
    pub mode: Option<String>,
    pub source: Option<String>,
    pub models: BTreeSet<String>,
    /// Whether the run worked in the jail: `Some(true)` only when the
    /// journal records the jail's mark and never its absence (`sandbox`
    /// lines); `Some(false)` when one says it worked outside; `None` when
    /// nothing says.
    pub sandboxed: Option<bool>,
    pub tool_calls: usize,
    pub writes: usize,
    pub approvals: usize,
    /// The decisions of the rules, the hooks and the engine's permission
    /// requests (`permission` lines).
    pub permissions: usize,
    /// Completions recorded, every one without a receipt (version 1).
    pub completions: usize,
    pub receipts_absent: usize,
    /// What the operator declared of its route, as it declared it.
    pub routes_declared: BTreeSet<String>,
    /// What this journal does not record by design, said with the verdict
    /// (`app_run`: the app's runs record no tool call and no completion).
    pub partial: Vec<&'static str>,
    /// The commit the last checkpoint names, when it names one.
    pub commit: Option<String>,
    /// Files of the diff compared; of them, those last written by the
    /// person (a `hand` step: declared) and those changed before the run.
    pub compared: usize,
    pub by_hand: usize,
    pub before_run: usize,
}

impl Summary {
    /// `verified` only for a run the journal says worked in the jail;
    /// `verified_outside_jail` otherwise (second pass, M2): outside it, the
    /// agent could reach this device's own trust (its keys, its database).
    #[must_use]
    pub fn outcome(&self) -> &'static str {
        if self.sandboxed == Some(true) {
            "verified"
        } else {
            "verified_outside_jail"
        }
    }
}

/// The verdict.
pub type Verdict = Result<Summary, Fault>;

fn fault(line: usize, seq: Option<u64>, code: &'static str, message: impl Into<String>) -> Fault {
    Fault {
        line,
        seq,
        code,
        message: message.into(),
    }
}

// ---------------------------------------------------------------------------
// Bodies
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum Kind {
    WordOrNull,
    Text,
    Exact(&'static str),
    Int,
    IntOrNull,
    Bool,
    BoolOrNull,
    Hash,
    HashOrNull,
    OidOrNull,
    PathOrNull,
    Prefix,
    OneOf(&'static [&'static str]),
    OneOfOrNull(&'static [&'static str]),
    Files,
    BeforeRun,
    Opened,
    Receipt,
    Seqs,
    /// A string whose form a later step checks (the checkpoint's key and
    /// signature: `bad_key`, `bad_signature`).
    Str,
    /// A text or null (the auto judge's reason).
    TextOrNull,
    /// An array of words, at most 32 (the auto judge's findings).
    Words,
    /// An array of these words, at most 32 (the auto judge's labels).
    WordsOf(&'static [&'static str]),
    /// A completion's tool calls (ADR-0143 addendum): each exactly its
    /// `tool` (a word), `args` (SHA-256) and `call_key` (keyed print).
    Calls,
}

/// The `permission` line of the auto mode's judge (judge `auto`, lot C8.1,
/// ADR-0131 addendum 2026-11-26): the fields of any `permission` line, then
/// what the judge said. Never the action's text nor the context's.
const AUTO_PERMISSION: &[(&str, Kind)] = &[
    ("action", Kind::OneOf(&["allow", "deny", "ask"])),
    ("by", Kind::OneOfOrNull(&[])),
    ("call_key", Kind::HashOrNull),
    ("cost_micro_usd", Kind::Int),
    ("estimated", Kind::Bool),
    ("findings", Kind::Words),
    ("judge", Kind::OneOf(&["auto"])),
    (
        "labels",
        Kind::WordsOf(&["user", "repo", "web", "agent", "other"]),
    ),
    ("prompt_version", Kind::WordOrNull),
    ("reason", Kind::TextOrNull),
    ("rule_key", Kind::HashOrNull),
    ("tool", Kind::WordOrNull),
    ("trusted", Kind::BoolOrNull),
    ("why", Kind::WordOrNull),
];

/// The git modes a file entry may name.
pub const MODES: &[&str] = &["100644", "100755", "120000", "160000"];

/// The closed list of each type's fields and their form (ADR-0131,
/// "Bodies"). A v1 verifier refuses a field or a type it does not know.
fn schema(kind: &str) -> &'static [(&'static str, Kind)] {
    use Kind::{
        BeforeRun, Bool, BoolOrNull, Calls, Exact, Files, Hash, HashOrNull, Int, IntOrNull,
        OidOrNull, OneOf, OneOfOrNull, Opened, PathOrNull, Prefix, Receipt, Seqs, Str, Text,
        WordOrNull,
    };
    match kind {
        "run.started" => &[
            ("attestation", Exact(ATTESTATION)),
            ("engine", WordOrNull),
            ("mode", WordOrNull),
            ("model", WordOrNull),
            ("source", WordOrNull),
        ],
        "invocation" => &[
            ("engine", WordOrNull),
            ("mode", WordOrNull),
            ("model", WordOrNull),
            ("resumed", Bool),
            ("sandboxed", Bool),
        ],
        "run.status" => &[
            ("cost_incomplete", Bool),
            ("cost_micro_usd", IntOrNull),
            ("status", WordOrNull),
            ("turns", Int),
        ],
        "tool.call" => &[
            ("call_key", HashOrNull),
            ("command_key", HashOrNull),
            ("kind", WordOrNull),
            ("ok", Bool),
            ("path", PathOrNull),
            ("path_key", HashOrNull),
            ("query_key", HashOrNull),
            ("tool", WordOrNull),
        ],
        "write" => &[
            (
                "attribution",
                OneOf(&["start", "tool", "background", "hand", "rewind"]),
            ),
            ("call_key", HashOrNull),
            ("files", Files),
            ("step", Int),
            ("tool", WordOrNull),
            ("tree_key", Hash),
        ],
        "approval" => &[
            ("by", WordOrNull),
            ("command_key", HashOrNull),
            ("decision", WordOrNull),
            ("kind", WordOrNull),
            ("phase", OneOf(&["requested", "resolved"])),
            ("request_key", HashOrNull),
            ("rule_key", HashOrNull),
        ],
        "permission" => &[
            ("action", OneOf(&["allow", "deny", "ask"])),
            ("by", OneOfOrNull(&["policy", "classifier"])),
            ("call_key", HashOrNull),
            ("judge", OneOf(&["rules", "hooks", "engine"])),
            ("rule_key", HashOrNull),
            ("tool", WordOrNull),
            ("trusted", BoolOrNull),
        ],
        "model.usage" => &[
            ("cached_tokens", Int),
            ("cost_micro_usd", IntOrNull),
            ("estimated", Bool),
            ("input_tokens", Int),
            ("model", WordOrNull),
            ("output_tokens", Int),
            ("receipt", Receipt),
            ("route_declared", WordOrNull),
        ],
        // A model's answer a bundle carries (ADR-0143 addendum): its place,
        // the SHA-256 of the answer as the bundle holds it, its calls.
        "completion" => &[
            ("answer", Hash),
            ("calls", Calls),
            ("kind", OneOf(&["main", "aux"])),
            ("n", Int),
            ("turn", Int),
        ],
        "error" => &[
            ("code", WordOrNull),
            ("message_key", HashOrNull),
            ("recoverable", Bool),
        ],
        "sandbox" => &[("sandboxed", Bool)],
        "condensation" => &[("forgotten", Seqs), ("reason", Text)],
        "checkpoint" => &[
            ("alg", OneOf(&["ed25519"])),
            ("base", OidOrNull),
            ("before_run", BeforeRun),
            ("commit", OidOrNull),
            ("head", Hash),
            ("key", Str),
            ("kind", OneOf(&["run_end", "commit"])),
            ("lost", Int),
            ("opened", Opened),
            ("prefix", Prefix),
            ("signature", Str),
            ("signed_seq", Int),
        ],
        _ => &[],
    }
}

/// Whether `path` is a plain relative path inside a folder: not empty,
/// no root, no `.` or `..` segment, no empty segment, no backslash, no
/// control character (U+0000 to U+001F, U+007F to U+009F).
#[must_use]
pub fn plain_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.contains('\\')
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

fn exactly(map: &Map<String, Value>, keys: &[&str]) -> bool {
    map.len() == keys.len() && keys.iter().all(|k| map.contains_key(*k))
}

fn int(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .filter(|n| *n <= format::MAX_SAFE_INT)
        .filter(|_| value.is_u64())
}

/// A file of a `write` line: named by its folder-relative path or by its
/// keyed print alone, its state, and for a present file its mode and the
/// commitment of its object.
fn file_ok(entry: &Value) -> Result<(), &'static str> {
    let Value::Object(map) = entry else {
        return Err("a file entry is not an object");
    };
    if !exactly(
        map,
        &[
            "mode",
            "object_key",
            "path",
            "path_key",
            "state",
            "uncertain",
        ],
    ) {
        return Err("a file entry does not have exactly its six fields");
    }
    match (map.get("path"), map.get("path_key")) {
        (Some(Value::String(path)), Some(Value::Null)) if plain_relative(path) => {}
        (Some(Value::String(_)), Some(Value::Null)) => {
            return Err("a file entry's path is not a path inside the run's folder")
        }
        (Some(Value::Null), Some(Value::String(key))) if is_hash(key) => {}
        _ => return Err("a file entry is named neither by its path nor by a print alone"),
    }
    if !map.get("uncertain").is_some_and(Value::is_boolean) {
        return Err("a file entry's uncertain is not a boolean");
    }
    let mode = map.get("mode");
    let object = map.get("object_key");
    match map.get("state").and_then(Value::as_str) {
        Some("present") => {
            let mode_ok = mode
                .and_then(Value::as_str)
                .is_some_and(|m| MODES.contains(&m));
            let object_ok = object.and_then(Value::as_str).is_some_and(is_hash);
            if !(mode_ok && object_ok) {
                return Err("a present file has no mode or object");
            }
        }
        Some("absent" | "unknown") => {
            if !(mode.is_some_and(Value::is_null) && object.is_some_and(Value::is_null)) {
                return Err("an absent or unknown file names an object");
            }
        }
        _ => return Err("a file entry's state is not one of present, absent, unknown"),
    }
    Ok(())
}

/// A file of a checkpoint's `before_run`: a file of the commit's diff, by
/// its path (in the commit, so in clear), as it was when the run started.
fn before_ok(entry: &Value) -> Result<(), &'static str> {
    let Value::Object(map) = entry else {
        return Err("a before_run entry is not an object");
    };
    if !exactly(map, &["mode", "oid", "path", "state"]) {
        return Err("a before_run entry does not have exactly its four fields");
    }
    if !map
        .get("path")
        .and_then(Value::as_str)
        .is_some_and(plain_relative)
    {
        return Err("a before_run entry's path is not a path inside the run's folder");
    }
    let (mode, oid) = (map.get("mode"), map.get("oid"));
    match map.get("state").and_then(Value::as_str) {
        Some("present")
            if mode
                .and_then(Value::as_str)
                .is_some_and(|m| MODES.contains(&m))
                && oid.and_then(Value::as_str).is_some_and(is_oid) => {}
        Some("absent") if mode.is_some_and(Value::is_null) && oid.is_some_and(Value::is_null) => {}
        _ => return Err("a before_run entry is neither present with its object nor absent"),
    }
    Ok(())
}

/// An opening of a checkpoint's `opened`: a file of the commit's diff (its
/// path, in clear), the print the journal names it by when it does not show
/// its path, the write line that holds its last state, and the salt that
/// opens that state's commitment (`null` for an absent file).
fn opened_ok(entry: &Value) -> Result<(), &'static str> {
    let Value::Object(map) = entry else {
        return Err("an opening is not an object");
    };
    if !exactly(map, &["path", "path_key", "salt", "seq"]) {
        return Err("an opening does not have exactly its four fields");
    }
    let ok = map
        .get("path")
        .and_then(Value::as_str)
        .is_some_and(plain_relative)
        && map
            .get("path_key")
            .is_some_and(|k| k.is_null() || k.as_str().is_some_and(is_hash))
        && map
            .get("salt")
            .is_some_and(|k| k.is_null() || k.as_str().is_some_and(is_hash))
        && map.get("seq").and_then(int).is_some_and(|n| n >= 1);
    if ok {
        Ok(())
    } else {
        Err("an opening is not of its form")
    }
}

/// A list of entries checked by `each`, each path at most once, sorted.
fn entries_ok(
    value: &Value,
    each: fn(&Value) -> Result<(), &'static str>,
) -> Result<bool, &'static str> {
    let Value::Array(items) = value else {
        return Ok(false);
    };
    for item in items {
        each(item)?;
    }
    let paths: Vec<&str> = items
        .iter()
        .filter_map(|i| i.get("path").and_then(Value::as_str))
        .collect();
    if paths.windows(2).any(|w| w[0] >= w[1]) {
        return Err("a list of files is not sorted by path, each once");
    }
    Ok(true)
}

/// Tests: whether `body` is one a `kind` line of version 1 may carry.
#[cfg(test)]
pub(crate) fn body_ok_for_tests(kind: &str, body: &Value) -> Result<(), String> {
    body_ok(kind, body.as_object().ok_or("not an object")?)
}

fn body_ok(kind: &str, body: &Map<String, Value>) -> Result<(), String> {
    let fields =
        if kind == "permission" && body.get("judge").and_then(Value::as_str) == Some("auto") {
            AUTO_PERMISSION
        } else {
            schema(kind)
        };
    if body.len() != fields.len() || !fields.iter().all(|(key, _)| body.contains_key(*key)) {
        let expected: Vec<&str> = fields.iter().map(|(k, _)| *k).collect();
        return Err(format!(
            "a {kind} line's body has other fields than {}",
            expected.join(", ")
        ));
    }
    for (key, want) in fields {
        let value = body.get(*key).unwrap_or(&Value::Null);
        let ok = match want {
            Kind::WordOrNull => value.is_null() || value.as_str().is_some_and(is_word),
            Kind::Text => value.as_str().is_some_and(is_text),
            Kind::Exact(text) => value.as_str() == Some(*text),
            Kind::Int => int(value).is_some(),
            Kind::IntOrNull => value.is_null() || int(value).is_some(),
            Kind::Bool => value.is_boolean(),
            Kind::BoolOrNull => value.is_null() || value.is_boolean(),
            Kind::Hash => value.as_str().is_some_and(is_hash),
            Kind::HashOrNull => value.is_null() || value.as_str().is_some_and(is_hash),
            Kind::OidOrNull => value.is_null() || value.as_str().is_some_and(is_oid),
            Kind::PathOrNull => value.is_null() || value.as_str().is_some_and(plain_relative),
            Kind::Prefix => {
                value.is_null()
                    || value
                        .as_str()
                        .is_some_and(|p| p.is_empty() || plain_relative(p))
            }
            Kind::OneOf(words) => value.as_str().is_some_and(|w| words.contains(&w)),
            Kind::OneOfOrNull(words) => {
                value.is_null() || value.as_str().is_some_and(|w| words.contains(&w))
            }
            Kind::Str => value.is_string(),
            Kind::TextOrNull => value.is_null() || value.as_str().is_some_and(is_text),
            Kind::Words => value.as_array().is_some_and(|items| {
                items.len() <= 32 && items.iter().all(|w| w.as_str().is_some_and(is_word))
            }),
            Kind::WordsOf(words) => value.as_array().is_some_and(|items| {
                items.len() <= 32
                    && items
                        .iter()
                        .all(|w| w.as_str().is_some_and(|w| words.contains(&w)))
            }),
            Kind::Files => match value {
                Value::Array(items) => {
                    for item in items {
                        file_ok(item).map_err(str::to_string)?;
                    }
                    true
                }
                _ => false,
            },
            Kind::Calls => value.as_array().is_some_and(|calls| {
                calls.iter().all(|call| {
                    call.as_object().is_some_and(|call| {
                        exactly(call, &["args", "call_key", "tool"])
                            && call
                                .get("args")
                                .and_then(Value::as_str)
                                .is_some_and(is_hash)
                            && call
                                .get("call_key")
                                .and_then(Value::as_str)
                                .is_some_and(is_hash)
                            && call
                                .get("tool")
                                .and_then(Value::as_str)
                                .is_some_and(is_word)
                    })
                })
            }),
            Kind::BeforeRun => entries_ok(value, before_ok).map_err(str::to_string)?,
            Kind::Opened => entries_ok(value, opened_ok).map_err(str::to_string)?,
            Kind::Receipt => {
                // Version 1 knows one receipt: none. Any other is one this
                // format cannot check, invented or not.
                let Value::Object(receipt) = value else {
                    return Err("a completion's receipt is not an object".into());
                };
                if receipt.get("status").and_then(Value::as_str) != Some(RECEIPT_ABSENT)
                    || !exactly(receipt, &["reason", "status"])
                    || !receipt
                        .get("reason")
                        .and_then(Value::as_str)
                        .is_some_and(is_text)
                {
                    return Err(
                        "a completion carries a receipt this format cannot check: Carpe Diem gives none, so it was not the operator's"
                            .into(),
                    );
                }
                true
            }
            Kind::Seqs => match value {
                Value::Array(items) => {
                    !items.is_empty()
                        && items.iter().all(|i| int(i).is_some_and(|n| n >= 1))
                        && items.windows(2).all(|w| int(&w[0]) < int(&w[1]))
                }
                _ => false,
            },
        };
        if !ok {
            return Err(format!(
                "a {kind} line's `{key}` is not what version 1 writes"
            ));
        }
    }
    // A tool call names its file one way at most.
    if kind == "tool.call"
        && !body.get("path").is_some_and(Value::is_null)
        && !body.get("path_key").is_some_and(Value::is_null)
    {
        return Err("a tool.call line names its file by its path and its print both".into());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// The verification
// ---------------------------------------------------------------------------

/// The last state the journal recorded for a file, and where.
#[derive(Clone)]
struct Recorded {
    entry: Value,
    line: usize,
    seq: u64,
    by_hand: bool,
}

/// The last state of every file, by its path and by its print.
#[derive(Default)]
struct Records {
    by_path: HashMap<String, Recorded>,
    by_print: HashMap<String, Recorded>,
}

/// Whether `public` is a key version 1 admits: the canonical encoding of
/// an Ed25519 point (its `y` under the field's prime, no sign on a zero
/// `x`: re-encoding the point gives the same bytes), not of small order
/// (third pass, N4: a weak key is refused as a key, `bad_key`, before any
/// signature is looked at). With `verify_strict` (an `R` of small order
/// refused, `S` under the group's order), what ADR-0131 calls strict.
pub(crate) fn canonical_point(public: &[u8; 32]) -> Option<VerifyingKey> {
    let key = VerifyingKey::from_bytes(public).ok()?;
    (key.to_edwards().compress().to_bytes() == *public && !key.is_weak()).then_some(key)
}

/// [`canonical_point`], for a test.
#[cfg(test)]
pub(super) fn canonical_key_for_tests(public: &[u8; 32]) -> Option<VerifyingKey> {
    canonical_point(public)
}

fn signature_ok(
    line: &Line,
    body: &Map<String, Value>,
    trust: &Trust,
) -> Result<[u8; 32], (&'static str, String)> {
    let not_a_key = || {
        (
            "bad_key",
            "the checkpoint's key is not an Ed25519 public key".to_string(),
        )
    };
    let public = body
        .get("key")
        .and_then(Value::as_str)
        .and_then(super::key::decode_public)
        .ok_or_else(not_a_key)?;
    let key = canonical_point(&public).ok_or_else(not_a_key)?;
    let signature = body
        .get("signature")
        .and_then(Value::as_str)
        .and_then(unb64)
        .and_then(|bytes| <[u8; 64]>::try_from(bytes.as_slice()).ok())
        .ok_or((
            "bad_signature",
            "the checkpoint's signature is not one".to_string(),
        ))?;
    let message = format::signed_message(&line.run, line.seq, &line.body)
        .map_err(|e| ("bad_signature", e.0))?;
    key.verify_strict(&message, &Signature::from_bytes(&signature))
        .map_err(|_| {
            (
                "bad_signature",
                "the checkpoint's signature does not match what it signs".to_string(),
            )
        })?;
    if !trust.trusts(&public) {
        return Err((
            "untrusted_key",
            format!(
                "the checkpoint is signed by a key this verification does not trust (fingerprint {})",
                fingerprint(&public)
            ),
        ));
    }
    Ok(public)
}

/// A note whose shape, chain and signatures passed: what the diff check
/// still needs.
struct Checked {
    summary: Summary,
    records: Records,
    checkpoint_line: usize,
    checkpoint: Line,
}

/// Verifies `note` against `trust` and `expect`.
pub fn verify(note: &str, trust: &Trust, expect: &Expect) -> Verdict {
    let Checked {
        mut summary,
        records,
        checkpoint_line,
        checkpoint,
    } = journal(note, trust)?;
    let body = checkpoint.body.as_object().cloned().unwrap_or_default();
    let kind = body.get("kind").and_then(Value::as_str).unwrap_or_default();
    let named_commit = body
        .get("commit")
        .and_then(Value::as_str)
        .map(str::to_string);
    if let Some(expected) = &expect.commit {
        if named_commit.as_deref() != Some(expected.as_str()) {
            return Err(fault(
                checkpoint_line,
                Some(checkpoint.seq),
                "commit",
                "the note's last checkpoint does not name the commit it is attached to",
            ));
        }
    }
    summary.commit.clone_from(&named_commit);
    if kind == "commit" {
        let Some(facts) = &expect.facts else {
            return Err(fault(
                checkpoint_line,
                Some(checkpoint.seq),
                "diff_not_compared",
                "the note closes a commit, and its diff could not be compared: open its repository",
            ));
        };
        compare(
            &body,
            facts,
            &records,
            checkpoint_line,
            checkpoint.seq,
            &mut summary,
        )?;
    }
    Ok(summary)
}

/// The commit a note's last checkpoint closes, and the base its diff is
/// taken from, read only once the note's shape, chain and signatures by a
/// trusted key passed (`None` for a note that closes no commit). The names
/// are exact object names (`checkpoint_shape`), never anything git could
/// read as an option: only then may the caller ask git for the diff.
pub fn commit_to_compare(
    note: &str,
    trust: &Trust,
) -> Result<Option<(String, Option<String>)>, Fault> {
    let checked = journal(note, trust)?;
    let body = &checked.checkpoint.body;
    if body.get("kind").and_then(Value::as_str) != Some("commit") {
        return Ok(None);
    }
    let commit = body
        .get("commit")
        .and_then(Value::as_str)
        .filter(|c| is_oid(c));
    let base = body.get("base").and_then(Value::as_str);
    match (commit, base) {
        (Some(commit), None) => Ok(Some((commit.to_string(), None))),
        (Some(commit), Some(base)) if is_oid(base) => {
            Ok(Some((commit.to_string(), Some(base.to_string()))))
        }
        _ => Err(fault(
            checked.checkpoint_line,
            Some(checked.checkpoint.seq),
            "checkpoint",
            "the checkpoint names a commit that is not an object name",
        )),
    }
}

/// Verifies `note` in full, asking `diff` for the commit's diff only once
/// the note passed without it ([`commit_to_compare`]): git never sees a
/// name from a note that did not pass.
pub fn verify_with(
    note: &str,
    trust: &Trust,
    attached_to: Option<String>,
    diff: impl FnOnce(&str, Option<&str>) -> Option<CommitFacts>,
) -> Verdict {
    let facts = match commit_to_compare(note, trust)? {
        Some((commit, base)) => diff(&commit, base.as_deref()),
        None => None,
    };
    verify(
        note,
        trust,
        &Expect {
            commit: attached_to,
            facts,
        },
    )
}

/// Records each file of a `write` line as its last state.
fn record_files(body: &Map<String, Value>, n: usize, seq: u64, records: &mut Records) {
    let by_hand = body.get("attribution").and_then(Value::as_str) == Some("hand");
    let Some(Value::Array(files)) = body.get("files") else {
        return;
    };
    for file in files {
        let recorded = Recorded {
            entry: file.clone(),
            line: n,
            seq,
            by_hand,
        };
        if let Some(path) = file.get("path").and_then(Value::as_str) {
            records.by_path.insert(path.to_string(), recorded);
        } else if let Some(key) = file.get("path_key").and_then(Value::as_str) {
            records.by_print.insert(key.to_string(), recorded);
        }
    }
}

/// The note's shape, its lines, its chain, its bodies, its condensations
/// and its signatures, ending on a checkpoint: everything but the diff.
#[allow(clippy::too_many_lines)]
fn journal(note: &str, trust: &Trust) -> Result<Checked, Fault> {
    let texts = split_note(note).map_err(|(line, why)| fault(line, None, "malformed", why.0))?;
    let mut summary = Summary {
        lines: texts.len(),
        ..Summary::default()
    };
    let mut prev = GENESIS.to_string();
    let mut kinds: Vec<String> = Vec::with_capacity(texts.len());
    let mut forgotten: BTreeSet<u64> = BTreeSet::new();
    let mut records = Records::default();
    let mut last_checkpoint: Option<(usize, Line)> = None;
    let mut jail: Option<bool> = None;
    let mut started = false;
    for (i, text) in texts.iter().enumerate() {
        let n = i + 1;
        let line = parse_line(text).map_err(|why| fault(n, None, "malformed", why.0))?;
        let seq = Some(line.seq);
        if n == 1 {
            summary.run.clone_from(&line.run);
        } else if line.run != summary.run {
            return Err(fault(
                n,
                seq,
                "other_run",
                "this line belongs to another run",
            ));
        }
        if line.seq != n as u64 {
            return Err(fault(
                n,
                seq,
                "seq",
                format!(
                    "line {n} carries seq {}: a line is missing, added or moved",
                    line.seq
                ),
            ));
        }
        if line.prev != prev {
            return Err(fault(
                n,
                seq,
                "chain",
                "this line does not follow the hash of the line before it",
            ));
        }
        if !TYPES.contains(&line.kind.as_str()) {
            // Never quoted: the type of a line no signature covered yet.
            return Err(fault(
                n,
                seq,
                "type",
                "this line is of a type version 1 does not know",
            ));
        }
        let Value::Object(body) = &line.body else {
            return Err(fault(n, seq, "malformed", "a body is not an object"));
        };
        body_ok(&line.kind, body).map_err(|why| fault(n, seq, "body", why))?;
        let word = |key: &str| body.get(key).and_then(Value::as_str).map(str::to_string);
        match line.kind.as_str() {
            "write" => {
                summary.writes += 1;
                record_files(body, n, line.seq, &mut records);
            }
            "tool.call" => summary.tool_calls += 1,
            "approval" => summary.approvals += 1,
            "permission" => summary.permissions += 1,
            "sandbox" => {
                let said = body.get("sandboxed").and_then(Value::as_bool) == Some(true);
                jail = Some(jail.unwrap_or(true) && said);
            }
            "model.usage" => {
                summary.completions += 1;
                summary.receipts_absent += 1;
                if let Some(model) = word("model") {
                    summary.models.insert(model);
                }
                if let Some(route) = word("route_declared") {
                    summary.routes_declared.insert(route);
                }
            }
            "run.started" | "invocation" => {
                if let Some(model) = word("model") {
                    summary.models.insert(model);
                }
                if line.kind == "run.started" || !started {
                    summary.engine = word("engine").or(summary.engine.take());
                    summary.mode = word("mode").or(summary.mode.take());
                }
                if line.kind == "run.started" {
                    started = true;
                    summary.source = word("source");
                }
            }
            "condensation" => {
                let Some(Value::Array(seqs)) = body.get("forgotten") else {
                    return Err(fault(
                        n,
                        seq,
                        "condensation",
                        "a condensation forgets nothing",
                    ));
                };
                for forgot in seqs.iter().filter_map(Value::as_u64) {
                    // `kinds` holds exactly the lines before this one: a
                    // seq it does not hold is this line or a later one.
                    let index = usize::try_from(forgot - 1).unwrap_or(usize::MAX);
                    let Some(kind) = kinds.get(index) else {
                        return Err(fault(
                            n,
                            seq,
                            "condensation",
                            format!("the condensation forgets line {forgot}, which does not come before it"),
                        ));
                    };
                    if !FORGETTABLE.contains(&kind.as_str()) {
                        return Err(fault(
                            n,
                            seq,
                            "condensation",
                            format!("the condensation forgets line {forgot}, a {kind} line, which is never forgotten"),
                        ));
                    }
                    if !forgotten.insert(forgot) {
                        return Err(fault(
                            n,
                            seq,
                            "condensation",
                            format!("the condensation forgets line {forgot} a second time"),
                        ));
                    }
                }
            }
            "checkpoint" => {
                if body.get("signed_seq").and_then(Value::as_u64) != Some(line.seq - 1)
                    || body.get("head").and_then(Value::as_str) != Some(line.prev.as_str())
                {
                    return Err(fault(
                        n,
                        seq,
                        "checkpoint",
                        "the checkpoint does not sign the line right before it",
                    ));
                }
                if line.seq == 1 {
                    return Err(fault(n, seq, "checkpoint", "a checkpoint signs nothing"));
                }
                checkpoint_shape(body).map_err(|why| fault(n, seq, "checkpoint", why))?;
                let public = signature_ok(&line, body, trust)
                    .map_err(|(code, why)| fault(n, seq, code, why))?;
                // Lines the device could not write (a queue full, a task
                // fallen, an append refused) make the journal incomplete,
                // whatever it holds (second pass, M3).
                let lost = body.get("lost").and_then(Value::as_u64).unwrap_or(0);
                if lost > 0 {
                    return Err(fault(
                        n,
                        seq,
                        "incomplete",
                        format!("the device lost {lost} line(s) of this journal before this checkpoint: it is incomplete"),
                    ));
                }
                summary.keys.insert(fingerprint(&public));
                summary.checkpoints += 1;
                last_checkpoint = Some((n, line.clone()));
            }
            _ => {}
        }
        kinds.push(line.kind.clone());
        prev = line.hash.clone();
    }
    let Some((checkpoint_line, checkpoint)) = last_checkpoint else {
        return Err(fault(
            0,
            None,
            "unsigned",
            "the note has no checkpoint: nothing in it is signed",
        ));
    };
    if checkpoint_line != texts.len() {
        return Err(fault(
            checkpoint_line + 1,
            Some(checkpoint.seq + 1),
            "unsigned",
            "lines follow the last checkpoint: they are signed by no one",
        ));
    }
    summary.sandboxed = jail;
    if summary.source.as_deref() == Some("app") {
        summary.partial.push("app_run");
    }
    Ok(Checked {
        summary,
        records,
        checkpoint_line,
        checkpoint,
    })
}

fn checkpoint_shape(body: &Map<String, Value>) -> Result<(), &'static str> {
    let commit = body.get("commit").and_then(Value::as_str);
    let prefix = body.get("prefix");
    let empty = |key: &str| {
        body.get(key)
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
    };
    match body.get("kind").and_then(Value::as_str) {
        Some("commit") => {
            if !commit.is_some_and(is_oid) {
                return Err("a commit checkpoint names no commit");
            }
            if !prefix.is_some_and(Value::is_string) {
                return Err("a commit checkpoint's folder is not a relative path");
            }
            Ok(())
        }
        _ => {
            if commit.is_some()
                || !body.get("base").is_some_and(Value::is_null)
                || !prefix.is_some_and(Value::is_null)
                || !empty("before_run")
                || !empty("opened")
            {
                return Err("a run's end checkpoint names a commit");
            }
            Ok(())
        }
    }
}

fn state_of(entry: &Value) -> Option<Option<(String, String)>> {
    match entry.get("state").and_then(Value::as_str)? {
        "present" => Some(Some((
            entry.get("mode")?.as_str()?.to_string(),
            entry.get("oid")?.as_str()?.to_string(),
        ))),
        "absent" => Some(None),
        _ => None,
    }
}

/// Whether the journal's recorded `entry`, opened by `salt`, is the
/// commit's `after`.
fn opens_to(entry: &Value, salt: Option<&str>, after: Option<&(String, String)>) -> bool {
    match (entry.get("state").and_then(Value::as_str), salt, after) {
        (Some("present"), Some(salt), Some((mode, oid))) => {
            entry.get("mode").and_then(Value::as_str) == Some(mode.as_str())
                && entry.get("object_key").and_then(Value::as_str)
                    == Some(format::object_key(salt, mode, oid).as_str())
        }
        (Some("absent"), None, None) => true,
        _ => false,
    }
}

/// `path` relative to the run's folder `prefix` (`""`: the repository's
/// top), when it lies in it: the prefix, then `/`, then the rest.
#[must_use]
pub fn inside(prefix: &str, path: &str) -> Option<String> {
    if prefix.is_empty() {
        return Some(path.to_string());
    }
    path.strip_prefix(prefix)
        .and_then(|rest| rest.strip_prefix('/'))
        .filter(|rest| !rest.is_empty())
        .map(str::to_string)
}

#[allow(clippy::too_many_lines)]
fn compare(
    body: &Map<String, Value>,
    facts: &CommitFacts,
    records: &Records,
    checkpoint_line: usize,
    checkpoint_seq: u64,
    summary: &mut Summary,
) -> Result<(), Fault> {
    let at = |code: &'static str, line: usize, message: String| {
        fault(
            line,
            Some(checkpoint_seq).filter(|_| line == checkpoint_line),
            code,
            message,
        )
    };
    let named_base = body.get("base").and_then(Value::as_str).map(str::to_string);
    if facts.base != named_base
        || Some(facts.commit.as_str()) != body.get("commit").and_then(Value::as_str)
    {
        return Err(at(
            "commit",
            checkpoint_line,
            "the diff compared is not the one the checkpoint names".into(),
        ));
    }
    // The diff is the commit's own: from its first parent (second pass, B3).
    if facts.parent != named_base {
        return Err(at(
            "commit",
            checkpoint_line,
            "the checkpoint's base is not the commit's first parent: the diff it names is not the commit's own".into(),
        ));
    }
    let prefix = body
        .get("prefix")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let listed = |key: &str| -> BTreeMap<String, Value> {
        body.get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|e| Some((e.get("path")?.as_str()?.to_string(), e.clone())))
            .collect()
    };
    let before = listed("before_run");
    let opened = listed("opened");
    if let Some(both) = opened.keys().find(|p| before.contains_key(*p)) {
        return Err(at(
            "before_run",
            checkpoint_line,
            format!(
                "{} is said both written by the run and changed before it",
                format::quoted(both)
            ),
        ));
    }
    let mut used: BTreeSet<String> = BTreeSet::new();
    for change in &facts.changes {
        let Some(relative) = inside(prefix, &change.path) else {
            return Err(at(
                "undeclared_change",
                checkpoint_line,
                format!(
                    "{} changed in the commit, outside the run's folder: a change the journal does not declare",
                    format::quoted(&change.path)
                ),
            ));
        };
        if let Some(opening) = opened.get(&relative) {
            used.insert(relative.clone());
            // The journal's last state of the file, by its path or by the
            // print the opening names it by (second pass, M5).
            let recorded = match opening.get("path_key").and_then(Value::as_str) {
                None => records.by_path.get(&relative),
                Some(_) if records.by_path.contains_key(&relative) => None,
                Some(key) => records.by_print.get(key),
            };
            let Some(recorded) = recorded else {
                return Err(at(
                    "opened",
                    checkpoint_line,
                    format!(
                        "the checkpoint opens {} as a file the journal records, and it records none by that name",
                        format::quoted(&change.path)
                    ),
                ));
            };
            if opening.get("seq").and_then(Value::as_u64) != Some(recorded.seq) {
                return Err(at(
                    "opened",
                    checkpoint_line,
                    format!(
                        "the checkpoint opens another state of {} than the last one the journal records",
                        format::quoted(&change.path)
                    ),
                ));
            }
            if recorded.entry.get("state").and_then(Value::as_str) == Some("unknown") {
                return Err(at(
                    "undeclared_change",
                    recorded.line,
                    format!(
                        "the journal could not read what {} held, so its change is not declared",
                        format::quoted(&change.path)
                    ),
                ));
            }
            let salt = opening.get("salt").and_then(Value::as_str);
            if !opens_to(&recorded.entry, salt, change.after.as_ref()) {
                return Err(at(
                    "undeclared_change",
                    recorded.line,
                    format!(
                        "{} in the commit is not what the journal last recorded: a change it does not declare",
                        format::quoted(&change.path)
                    ),
                ));
            }
            summary.compared += 1;
            if recorded.by_hand {
                summary.by_hand += 1;
            }
            continue;
        }
        if let Some(entry) = before.get(&relative) {
            used.insert(relative.clone());
            if state_of(entry).as_ref() != Some(&change.after) {
                return Err(at(
                    "undeclared_change",
                    checkpoint_line,
                    format!(
                        "{} in the commit is not what it was when the run started: a change the journal does not declare",
                        format::quoted(&change.path)
                    ),
                ));
            }
            summary.compared += 1;
            summary.before_run += 1;
            continue;
        }
        if records.by_path.contains_key(&relative) {
            return Err(at(
                "opened",
                checkpoint_line,
                format!(
                    "the checkpoint does not open the journal's last state of {}, which the commit changes",
                    format::quoted(&change.path)
                ),
            ));
        }
        return Err(at(
            "undeclared_change",
            checkpoint_line,
            format!(
                "{} changed in the commit and the journal records no write of it: a change it does not declare",
                format::quoted(&change.path)
            ),
        ));
    }
    if before.keys().any(|path| !used.contains(path)) {
        return Err(at(
            "before_run",
            checkpoint_line,
            "the checkpoint says a file changed before the run that the diff does not change"
                .into(),
        ));
    }
    if opened.keys().any(|path| !used.contains(path)) {
        return Err(at(
            "opened",
            checkpoint_line,
            "the checkpoint opens a file the diff does not change".into(),
        ));
    }
    Ok(())
}

/// The lines a display shows: every line but those a condensation forgot
/// (ADR-0131: the display is rebuilt from the journal).
#[must_use]
pub fn view(lines: &[Line]) -> Vec<&Line> {
    let forgotten: BTreeSet<u64> = lines
        .iter()
        .filter(|line| line.kind == "condensation")
        .filter_map(|line| line.body.get("forgotten").and_then(Value::as_array))
        .flatten()
        .filter_map(Value::as_u64)
        .collect();
    lines
        .iter()
        .filter(|line| !forgotten.contains(&line.seq))
        .collect()
}
