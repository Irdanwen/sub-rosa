//! The offline verifier (ADR-0131, "Verifying").
//!
//! It reads a note and nothing else but the keys it is told to trust and,
//! for a commit, the diff git computes for it. It checks, in order, line
//! by line: the note's shape, each line's canonical form, the run, the
//! continuity of `seq` from 1, the chain of hashes, the type and the exact
//! fields of each body, each condensation against the lines it forgets,
//! each checkpoint's signature and key; then that the note ends on a
//! checkpoint, and for a commit that every file the diff changes is the
//! state the journal last recorded for it. The first fault ends the
//! verification, and is the verdict. Anything it cannot read, a key it
//! does not trust and a diff it could not compare are faults: it never
//! says "verified" by default.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use ed25519_dalek::{Signature, VerifyingKey};
use serde_json::{Map, Value};

use super::format::{
    self, fingerprint, is_hash, is_oid, parse_line, split_note, unb64, Line, FORGETTABLE, GENESIS,
    RECEIPT_ABSENT, TYPES,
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

/// A commit's diff from the base its note names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitFacts {
    pub commit: String,
    pub base: Option<String>,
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
    pub models: BTreeSet<String>,
    pub tool_calls: usize,
    pub writes: usize,
    pub approvals: usize,
    /// Completions recorded, every one without a receipt (version 1).
    pub completions: usize,
    pub receipts_absent: usize,
    /// What the operator declared of its route, as it declared it.
    pub routes_declared: BTreeSet<String>,
    /// The commit the last checkpoint names, when it names one.
    pub commit: Option<String>,
    /// Files of the diff compared; of them, those last written by the
    /// person (a `hand` step: declared) and those changed before the run.
    pub compared: usize,
    pub by_hand: usize,
    pub before_run: usize,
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
    Str,
    StrOrNull,
    Int,
    IntOrNull,
    Bool,
    HashOrNull,
    Hash,
    OneOf(&'static [&'static str]),
    Files,
    Receipt,
    Seqs,
    Tree,
}

const MODES: &[&str] = &["100644", "100755", "120000", "160000"];

fn schema(kind: &str) -> &'static [(&'static str, Kind)] {
    use Kind::{
        Bool, Files, Hash, HashOrNull, Int, IntOrNull, OneOf, Receipt, Seqs, Str, StrOrNull, Tree,
    };
    match kind {
        "run.started" => &[
            ("attestation", Str),
            ("engine", StrOrNull),
            ("mode", StrOrNull),
            ("model", StrOrNull),
            ("source", StrOrNull),
        ],
        "invocation" => &[
            ("engine", StrOrNull),
            ("mode", StrOrNull),
            ("model", StrOrNull),
            ("resumed", Bool),
            ("sandboxed", Bool),
        ],
        "run.status" => &[
            ("cost_incomplete", Bool),
            ("cost_micro_usd", IntOrNull),
            ("status", StrOrNull),
            ("turns", Int),
        ],
        "tool.call" => &[
            ("call_key", HashOrNull),
            ("command_key", HashOrNull),
            ("kind", StrOrNull),
            ("ok", Bool),
            ("path", StrOrNull),
            ("path_key", HashOrNull),
            ("query_key", HashOrNull),
            ("tool", StrOrNull),
        ],
        "write" => &[
            (
                "attribution",
                OneOf(&["start", "tool", "background", "hand", "rewind"]),
            ),
            ("call_key", HashOrNull),
            ("files", Files),
            ("step", Int),
            ("tool", StrOrNull),
            ("tree", Tree),
        ],
        "approval" => &[
            ("by", StrOrNull),
            ("command_key", HashOrNull),
            ("decision", StrOrNull),
            ("kind", StrOrNull),
            ("phase", OneOf(&["requested", "resolved"])),
            ("request_key", HashOrNull),
            ("rule_key", HashOrNull),
        ],
        "model.usage" => &[
            ("cached_tokens", Int),
            ("cost_micro_usd", IntOrNull),
            ("estimated", Bool),
            ("input_tokens", Int),
            ("model", StrOrNull),
            ("output_tokens", Int),
            ("receipt", Receipt),
            ("route_declared", StrOrNull),
        ],
        "error" => &[
            ("code", StrOrNull),
            ("message_key", HashOrNull),
            ("recoverable", Bool),
        ],
        "condensation" => &[("forgotten", Seqs), ("reason", Str)],
        "checkpoint" => &[
            ("alg", OneOf(&["ed25519"])),
            ("base", StrOrNull),
            ("before_run", Files),
            ("commit", StrOrNull),
            ("head", Hash),
            ("key", Str),
            ("kind", OneOf(&["run_end", "commit"])),
            ("prefix", StrOrNull),
            ("signature", Str),
            ("signed_seq", Int),
        ],
        _ => &[],
    }
}

/// Whether `path` is a plain relative path inside a folder: not empty,
/// no root, no `.` or `..` segment, no empty segment, no backslash or
/// control character.
fn plain_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', '\0'])
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

fn file_ok(entry: &Value) -> Result<(), String> {
    let Value::Object(map) = entry else {
        return Err("a file entry is not an object".into());
    };
    let keys = ["mode", "oid", "path", "path_key", "state", "uncertain"];
    if map.len() != keys.len() || !keys.iter().all(|k| map.contains_key(*k)) {
        return Err("a file entry does not have exactly its six fields".into());
    }
    // A file is named by its folder-relative path, or by a keyed print
    // only (a name that is not shown): exactly one of the two.
    match (map.get("path"), map.get("path_key")) {
        (Some(Value::String(path)), Some(Value::Null)) => {
            if !plain_relative(path) {
                return Err(format!(
                    "the file entry \"{path}\" is not a path inside the run's folder"
                ));
            }
        }
        (Some(Value::Null), Some(Value::String(key))) if is_hash(key) => {}
        _ => return Err("a file entry is named neither by its path nor by a print alone".into()),
    }
    if !map.get("uncertain").is_some_and(Value::is_boolean) {
        return Err("a file entry's uncertain is not a boolean".into());
    }
    let mode = map.get("mode");
    let oid = map.get("oid");
    match map.get("state").and_then(Value::as_str) {
        Some("present") => {
            let mode_ok = mode
                .and_then(Value::as_str)
                .is_some_and(|m| MODES.contains(&m));
            let oid_ok = oid.and_then(Value::as_str).is_some_and(is_oid);
            if !(mode_ok && oid_ok) {
                return Err("a present file has no mode or object".into());
            }
        }
        Some("absent" | "unknown") => {
            if !(mode.is_some_and(Value::is_null) && oid.is_some_and(Value::is_null)) {
                return Err("an absent or unknown file names an object".into());
            }
        }
        _ => return Err("a file entry's state is not one of present, absent, unknown".into()),
    }
    Ok(())
}

fn body_ok(kind: &str, body: &Map<String, Value>) -> Result<(), String> {
    let fields = schema(kind);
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
            Kind::Str => value.is_string(),
            Kind::StrOrNull => value.is_string() || value.is_null(),
            Kind::Int => value.as_i64().is_some_and(|n| n >= 0),
            Kind::IntOrNull => value.is_null() || value.as_i64().is_some_and(|n| n >= 0),
            Kind::Bool => value.is_boolean(),
            Kind::Hash => value.as_str().is_some_and(is_hash),
            Kind::HashOrNull => value.is_null() || value.as_str().is_some_and(is_hash),
            Kind::OneOf(words) => value.as_str().is_some_and(|w| words.contains(&w)),
            Kind::Tree => value.as_str().is_some_and(is_oid),
            Kind::Files => match value {
                Value::Array(items) => {
                    for item in items {
                        file_ok(item)?;
                    }
                    true
                }
                _ => false,
            },
            Kind::Receipt => {
                // Version 1 knows one receipt: none. Any other is one this
                // format cannot check, invented or not.
                let Value::Object(receipt) = value else {
                    return Err("a completion's receipt is not an object".into());
                };
                let status = receipt.get("status").and_then(Value::as_str);
                if status != Some(RECEIPT_ABSENT)
                    || receipt.len() != 2
                    || !receipt.get("reason").is_some_and(Value::is_string)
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
                        && items.iter().all(|i| i.as_u64().is_some_and(|n| n >= 1))
                        && items.windows(2).all(|w| w[0].as_u64() < w[1].as_u64())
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
    by_hand: bool,
}

fn signature_ok(
    line: &Line,
    body: &Map<String, Value>,
    trust: &Trust,
) -> Result<[u8; 32], (&'static str, String)> {
    let public = body
        .get("key")
        .and_then(Value::as_str)
        .and_then(super::key::decode_public)
        .ok_or((
            "bad_key",
            "the checkpoint's key is not an Ed25519 public key".to_string(),
        ))?;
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
    let key = VerifyingKey::from_bytes(&public).map_err(|_| {
        (
            "bad_key",
            "the checkpoint's key is not an Ed25519 public key".to_string(),
        )
    })?;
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
    recorded: HashMap<String, Recorded>,
    checkpoint_line: usize,
    checkpoint: Line,
}

/// Verifies `note` against `trust` and `expect`.
pub fn verify(note: &str, trust: &Trust, expect: &Expect) -> Verdict {
    let Checked {
        mut summary,
        recorded,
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
            &recorded,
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

/// The note's shape, its lines, its chain, its bodies, its condensations
/// and its signatures, ending on a checkpoint: everything but the diff.
fn journal(note: &str, trust: &Trust) -> Result<Checked, Fault> {
    let texts = split_note(note).map_err(|(line, why)| fault(line, None, "malformed", why.0))?;
    let mut summary = Summary {
        lines: texts.len(),
        ..Summary::default()
    };
    let mut prev = GENESIS.to_string();
    let mut kinds: Vec<String> = Vec::with_capacity(texts.len());
    let mut forgotten: BTreeSet<u64> = BTreeSet::new();
    let mut recorded: HashMap<String, Recorded> = HashMap::new();
    let mut last_checkpoint: Option<(usize, Line)> = None;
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
            return Err(fault(
                n,
                seq,
                "type",
                format!("version 1 knows no line of type `{}`", line.kind),
            ));
        }
        let Value::Object(body) = &line.body else {
            return Err(fault(n, seq, "malformed", "a body is not an object"));
        };
        body_ok(&line.kind, body).map_err(|why| fault(n, seq, "body", why))?;
        match line.kind.as_str() {
            "write" => {
                summary.writes += 1;
                let by_hand = body.get("attribution").and_then(Value::as_str) == Some("hand");
                if let Some(Value::Array(files)) = body.get("files") {
                    for file in files {
                        if let Some(sha) = file.get("path").and_then(Value::as_str) {
                            recorded.insert(
                                sha.to_string(),
                                Recorded {
                                    entry: file.clone(),
                                    line: n,
                                    by_hand,
                                },
                            );
                        }
                    }
                }
            }
            "tool.call" => summary.tool_calls += 1,
            "approval" => summary.approvals += 1,
            "model.usage" => {
                summary.completions += 1;
                summary.receipts_absent += 1;
                if let Some(model) = body.get("model").and_then(Value::as_str) {
                    summary.models.insert(model.to_string());
                }
                if let Some(route) = body.get("route_declared").and_then(Value::as_str) {
                    summary.routes_declared.insert(route.to_string());
                }
            }
            "invocation" | "run.started" => {
                if let Some(model) = body.get("model").and_then(Value::as_str) {
                    summary.models.insert(model.to_string());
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
                    if forgot >= line.seq {
                        return Err(fault(
                            n,
                            seq,
                            "condensation",
                            format!("the condensation forgets line {forgot}, which comes after it"),
                        ));
                    }
                    let index = usize::try_from(forgot - 1).unwrap_or(usize::MAX);
                    let Some(kind) = kinds.get(index) else {
                        return Err(fault(
                            n,
                            seq,
                            "condensation",
                            format!("the condensation forgets line {forgot}, which does not exist"),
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
    Ok(Checked {
        summary,
        recorded,
        checkpoint_line,
        checkpoint,
    })
}

fn checkpoint_shape(body: &Map<String, Value>) -> Result<(), String> {
    let commit = body.get("commit").and_then(Value::as_str);
    let base = body.get("base");
    let prefix = body.get("prefix");
    let before = body.get("before_run").and_then(Value::as_array);
    match body.get("kind").and_then(Value::as_str) {
        Some("commit") => {
            if !commit.is_some_and(is_oid) {
                return Err("a commit checkpoint names no commit".into());
            }
            if !base.is_some_and(|b| b.is_null() || b.as_str().is_some_and(is_oid)) {
                return Err("a commit checkpoint's base is not a commit".into());
            }
            if !prefix
                .and_then(Value::as_str)
                .is_some_and(|p| p.is_empty() || crate::code::mirror::safe_relative(p).is_some())
            {
                return Err("a commit checkpoint's folder is not a relative path".into());
            }
            Ok(())
        }
        _ => {
            if commit.is_some()
                || !base.is_some_and(Value::is_null)
                || !prefix.is_some_and(Value::is_null)
                || before.is_none_or(|b| !b.is_empty())
            {
                return Err("a run's end checkpoint names a commit".into());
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

fn compare(
    body: &Map<String, Value>,
    facts: &CommitFacts,
    recorded: &HashMap<String, Recorded>,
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
    let prefix = body
        .get("prefix")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let mut before: BTreeMap<String, Value> = BTreeMap::new();
    if let Some(Value::Array(entries)) = body.get("before_run") {
        for entry in entries {
            if let Some(sha) = entry.get("path").and_then(Value::as_str) {
                before.insert(sha.to_string(), entry.clone());
            }
        }
    }
    let mut used_before: BTreeSet<String> = BTreeSet::new();
    for change in &facts.changes {
        let relative = if prefix.is_empty() {
            Some(change.path.as_str())
        } else {
            change
                .path
                .strip_prefix(prefix)
                .and_then(|rest| rest.strip_prefix('/'))
        };
        let Some(relative) = relative else {
            return Err(at(
                "undeclared_change",
                checkpoint_line,
                format!(
                    "\"{}\" changed in the commit, outside the run's folder: a modification the journal does not declare",
                    change.path
                ),
            ));
        };
        // Matched by its path: a file the journal names only by a print
        // matches nothing, and its change is not declared.
        let sha = relative.to_string();
        let (entry, line, by_hand) = match recorded.get(&sha) {
            Some(found) => (found.entry.clone(), found.line, found.by_hand),
            None => match before.get(&sha) {
                Some(entry) => {
                    used_before.insert(sha.clone());
                    (entry.clone(), checkpoint_line, false)
                }
                None => {
                    return Err(at(
                        "undeclared_change",
                        checkpoint_line,
                        format!(
                            "\"{}\" changed in the commit and the journal records no write of it: a human modification it does not declare",
                            change.path
                        ),
                    ))
                }
            },
        };
        let Some(state) = state_of(&entry) else {
            return Err(at(
                "undeclared_change",
                line,
                format!(
                    "the journal could not read what \"{}\" held, so its change is not declared",
                    change.path
                ),
            ));
        };
        if state != change.after {
            return Err(at(
                "undeclared_change",
                line,
                format!(
                    "\"{}\" in the commit is not what the journal last recorded: a modification it does not declare",
                    change.path
                ),
            ));
        }
        summary.compared += 1;
        if by_hand {
            summary.by_hand += 1;
        }
        if before.contains_key(&sha) && !recorded.contains_key(&sha) {
            summary.before_run += 1;
        }
    }
    if let Some(extra) = before.keys().find(|sha| !used_before.contains(*sha)) {
        let _ = extra;
        return Err(at(
            "before_run",
            checkpoint_line,
            "the checkpoint says a file changed before the run that the diff does not change"
                .into(),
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
