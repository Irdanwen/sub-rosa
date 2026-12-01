//! An approval answered from the phone (lot C6.2, ADR-0130 addendum).
//!
//! A supervised code run that waits on the person publishes an **approval
//! request** (`code_approval_requests`, sealed, routing class `artifact`):
//! the run, the call's id, the tool, a readable summary, the hash of the
//! call's full arguments, the nonce the desktop drew and its expiry. The
//! phone answers with an **approval decision** (`code_approval_decisions`,
//! sealed): the same fields, the choice, and an ECDSA P-256 signature by its
//! **approval key**, a key made in the phone's Secure Enclave behind Face ID
//! whose public half was enrolled through the vault (`code_approval_keys`).
//!
//! What counts is never read from the row that arrives. The desktop holds
//! its own record of what the runtime waits on (`code_approvals`, local) and
//! applies a decision only when the run, the call, the hash of the arguments
//! **it** judged, the nonce **it** drew and the expiry by **its** clock are
//! the decision's, the nonce never served, the key is enrolled and of the
//! device the decision names, and the signature verifies over all of it
//! ([`verify`]). Anything else is refused, recorded in
//! `code_approval_verdicts` and logged, and the request stays open at the
//! desk. A refusal never becomes an approval: an invalid "deny" is refused
//! like an invalid "once", and only a verified decision is ever applied.
//!
//! The desktop's side (the record, the claim, the hand-over to the runtime)
//! lives in `desk`; the phone's (list, sign, enroll) is shared.

use serde::Serialize;
use serde_json::{Map, Value};
use sha2::Digest as _;
use sqlx::query::query;
use sqlx::row::Row as _;
use sqlx_sqlite::SqlitePool;

use crate::domain::types::AppError;

#[cfg(desktop)]
pub mod clock;
pub mod desk;
pub mod device_key;

/// The one signature scheme: ECDSA over P-256 with SHA-256, DER-encoded
/// (what `SecKeyCreateSignature` gives for
/// `ecdsaSignatureMessageX962SHA256`), the public key SEC1 uncompressed.
pub const ALGORITHM: &str = "p256-ecdsa-sha256";
/// How an approval key is kept, AS THE DEVICE DECLARES IT: in the Secure
/// Enclave behind biometry, or (a simulator has no enclave) in the keychain
/// behind biometry. Nothing here proves it (an App Attest attestation would);
/// what makes a key count on the desk is the person's acceptance there.
pub const PROTECTIONS: &[&str] = &["secure_enclave_biometry", "keychain_biometry"];
/// What a phone may answer: run it this once, or refuse it. "This session"
/// and "always" stay at the desk, where the card shows the rule they keep.
pub const CHOICES: &[&str] = &["once", "deny"];
/// What a request says of itself.
pub const REQUEST_STATUSES: &[&str] = &["open", "desk_only", "answered", "expired", "gone"];
/// What the runtime made of it, once closed.
pub const OUTCOMES: &[&str] = &["once", "session", "always", "deny", "timeout", "gone"];
/// How long the runtime waits on an approval of a supervised run before it
/// refuses it (`approvals.timeout`, rendered into the runtime's config):
/// longer than thirty minutes of a locked phone.
pub const APPROVAL_WAIT_SECONDS: i64 = 45 * 60;
/// The runtime's approvals, as the app renders them into every runtime's
/// config (`hermes_bridge::render_hermes_config`): asked by hand, cron
/// refused, and the runtime's own wait (60 seconds) before it refuses.
pub const HERMES_APPROVALS: &str = "approvals:\n  mode: manual\n  cron_mode: deny\n";
/// The same block for a supervised run's own runtime (the Code mode runtime
/// of C4.1b, when this desk has accepted an approval key): a wait of
/// [`APPROVAL_WAIT_SECONDS`], so a phone locked for thirty minutes can still
/// answer. No other runtime waits that long.
pub const HERMES_APPROVALS_SUPERVISED: &str =
    "approvals:\n  mode: manual\n  cron_mode: deny\n  timeout: 2700\n";
/// A request expires this long before the runtime gives up, so a decision
/// the desktop accepts always finds the runtime still waiting.
pub const EXPIRY_MARGIN_SECONDS: i64 = 60;
/// The longest summary a request carries, in characters: a call whose
/// shown text would be longer is decided at the desk, never cut.
pub const MAX_SUMMARY_CHARS: usize = 2000;
/// The most a received row of these tables may weigh, serialized.
pub const MAX_ROW_BYTES: usize = 12 * 1024;
/// The tools whose whole effect a summary can show: what they run. A file
/// tool's effect is its content, which the phone is not shown: decided at
/// the desk.
pub const PHONE_TOOLS: &[&str] = &["terminal", "execute_code", "process"];
/// The domain of the signed message, and its version.
pub const SIGNED_DOMAIN: &str = "subrosa-code-approval-v1";

/// The columns of each table that travels: the registry's codec and the
/// receiver's closed list read these.
pub const REQUEST_COLUMNS: &[&str] = &[
    "id",
    "run_id",
    "device_id",
    "call_id",
    "tool",
    "summary",
    "rule",
    "args_sha256",
    "nonce",
    "expires_at",
    "status",
    "outcome",
    "created_at",
    "updated_at",
];
pub const DECISION_COLUMNS: &[&str] = &[
    "id",
    "request_id",
    "run_id",
    "call_id",
    "args_sha256",
    "nonce",
    "expires_at",
    "choice",
    "device_id",
    "key_id",
    "signed_at",
    "signature",
];
pub const KEY_COLUMNS: &[&str] = &[
    "id",
    "device_id",
    "device_name",
    "public_key",
    "algorithm",
    "protection",
    "created_at",
    "revoked_at",
];

fn invalid() -> AppError {
    AppError::new("sync_format_invalid", "An approval row was refused.")
}

fn unavailable() -> AppError {
    AppError::new(
        "code_approval_key_unavailable",
        "This device cannot sign an approval.",
    )
}

fn failed(error: sqlx::error::Error) -> AppError {
    AppError::new("code_approval_failed", error.to_string())
}

// ---------------------------------------------------------------------------
// The binding: what an approval is of
// ---------------------------------------------------------------------------

/// SHA-256 over length-prefixed parts, hex: no part can be read as part of
/// its neighbour.
pub(crate) fn framed_sha256(domain: &str, parts: &[&str]) -> String {
    let mut hasher = sha2::Sha256::new();
    for part in std::iter::once(&domain).chain(parts.iter()) {
        hasher.update((part.len() as u64).to_be_bytes());
        hasher.update(part.as_bytes());
    }
    hex(&hasher.finalize())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// What a call does, as the desktop judged it, bound in one hash: the tool,
/// the hash of its full arguments the plugin computed, and each part of the
/// question the rules answered. An approval is of this, and of nothing a
/// row says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Subject {
    pub tool: String,
    /// SHA-256 (hex) of the call's full arguments, canonical JSON.
    pub full_args_sha256: String,
    pub command: Option<String>,
    pub workdir: Option<String>,
    pub text: Option<String>,
    pub paths: Vec<String>,
    pub process_command: Option<String>,
}

impl Subject {
    /// The canonical hash an approval binds.
    #[must_use]
    pub fn args_sha256(&self) -> String {
        let paths = self.paths.join("\0");
        framed_sha256(
            "subrosa-code-approval-args-v1",
            &[
                &self.tool,
                &self.full_args_sha256,
                self.command.as_deref().unwrap_or("\0none"),
                self.workdir.as_deref().unwrap_or("\0none"),
                self.text.as_deref().unwrap_or("\0none"),
                &paths,
                self.process_command.as_deref().unwrap_or("\0none"),
            ],
        )
    }

    /// What the phone shows, or `None` when the phone may not decide this
    /// call: it is then decided at the desk alone (`desk_only`). Shown is
    /// the whole of what runs, never less: the command (or the code, or what
    /// is written to a process), and the folder it runs in, with the run's
    /// folder written `.` and the home `~` (never expanded). `None` for a
    /// file tool (its content is not shown), for anything longer than
    /// [`MAX_SUMMARY_CHARS`], for anything credential-shaped (nothing is
    /// masked: a masked command is not what runs), for any character outside
    /// [`displayable`] (bidi, zero width, controls, unassigned), and for any
    /// absolute path left once the two prefixes are written short.
    #[must_use]
    pub fn phone_summary(&self, root: Option<&str>, home: Option<&str>) -> Option<String> {
        if !PHONE_TOOLS.contains(&self.tool.as_str()) {
            return None;
        }
        let body = self.command.as_deref().or(self.text.as_deref())?;
        let shorten = |text: &str| -> Option<String> {
            let mut text = text.to_string();
            for (prefix, short) in [(root, "."), (home, "~")] {
                let Some(prefix) = prefix
                    .map(|p| p.trim_end_matches('/'))
                    .filter(|p| p.len() > 1 && p.starts_with('/'))
                else {
                    continue;
                };
                text = shorten_path(&text, prefix, short)?;
            }
            Some(text)
        };
        let mut shown = String::new();
        if let Some(dir) = self.workdir.as_deref().filter(|d| !d.trim().is_empty()) {
            shown.push_str("in ");
            shown.push_str(&shorten(dir)?);
            shown.push('\n');
        }
        if let Some(process) = self.process_command.as_deref() {
            shown.push_str("to ");
            shown.push_str(&shorten(process)?);
            shown.push('\n');
        }
        shown.push_str(&shorten(body)?);
        phone_safe(&shown).then_some(shown)
    }
}

/// What may stand before a path that is shortened: the start, a blank, a
/// quote or a separator of the shell.
const PATH_BEFORE: &str = " \t\n'\"=:(<>|;&`,{[";
/// What may follow it: the end, a `/`, a blank or a quote.
const PATH_AFTER: &str = "/ \t\n'\"";

/// `text` with every occurrence of the folder `prefix` written `short`, but
/// only as a whole path component: something before it that ends a word,
/// something after it that ends the component. `None` when the prefix also
/// occurs anywhere else (inside a word, or followed by more of a name): the
/// call is then the desk's, never shown rewritten in a way that misleads.
#[must_use]
pub fn shorten_path(text: &str, prefix: &str, short: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut before: Option<char> = None;
    while let Some(at) = rest.find(prefix) {
        let left = rest[..at].chars().next_back().or(before);
        let right = rest[at + prefix.len()..].chars().next();
        let starts = left.is_none_or(|c| PATH_BEFORE.contains(c));
        let ends = right.is_none_or(|c| PATH_AFTER.contains(c));
        if !(starts && ends) {
            return None;
        }
        out.push_str(&rest[..at]);
        out.push_str(short);
        before = short.chars().next_back();
        rest = &rest[at + prefix.len()..];
    }
    out.push_str(rest);
    Some(out)
}

/// The most lines a summary shows; the widest a line may be, in columns;
/// the longest run of spaces after a line's indentation; the deepest
/// indentation, in columns; and the most blank columns a line may hold in
/// all. A tab counts as [`TAB_COLUMNS`] and is allowed only in the
/// indentation. Blanks never push what runs out of the screen.
pub const MAX_SUMMARY_LINES: usize = 20;
pub const MAX_LINE_COLUMNS: usize = 160;
pub const MAX_BLANK_RUN: usize = 2;
pub const MAX_INDENT: usize = 16;
pub const MAX_BLANK_COLUMNS: usize = 40;
pub const TAB_COLUMNS: usize = 8;

/// The columns a character takes on a phone's screen, over-approximated: a
/// tab [`TAB_COLUMNS`], an ASCII character one, anything else two.
fn columns(c: char) -> usize {
    match c {
        '\t' => TAB_COLUMNS,
        c if c.is_ascii() => 1,
        _ => 2,
    }
}

/// Whether the blanks of `text` stay where a person sees them, counted in
/// columns: at most [`MAX_SUMMARY_LINES`] lines, no two empty lines in a
/// row, no empty first or last line, an empty line truly empty; an
/// indentation of at most [`MAX_INDENT`] columns, the only place a tab may
/// be; after it no run of more than [`MAX_BLANK_RUN`] spaces (the line's end
/// included), at most [`MAX_BLANK_COLUMNS`] blank columns in the line, and
/// the line at most [`MAX_LINE_COLUMNS`] wide.
#[must_use]
pub fn blanks_in_view(text: &str) -> bool {
    let lines: Vec<&str> = text.split('\n').collect();
    if lines.len() > MAX_SUMMARY_LINES {
        return false;
    }
    if lines.first().is_some_and(|l| l.trim().is_empty())
        || lines.last().is_some_and(|l| l.trim().is_empty())
    {
        return false;
    }
    let mut empty_before = false;
    for line in &lines {
        let empty = line.trim().is_empty();
        if empty && (empty_before || !line.is_empty()) {
            return false;
        }
        empty_before = empty;
        let body = line.trim_start_matches([' ', '\t']);
        let indent: usize = line[..line.len() - body.len()].chars().map(columns).sum();
        if indent > MAX_INDENT || body.contains('\t') {
            return false;
        }
        let width: usize = line.chars().map(columns).sum();
        if width > MAX_LINE_COLUMNS {
            return false;
        }
        let blank = indent + body.chars().filter(|c| *c == ' ').count();
        if blank > MAX_BLANK_COLUMNS {
            return false;
        }
        let mut run = 0;
        for c in body.chars() {
            run = if c == ' ' { run + 1 } else { 0 };
            if run > MAX_BLANK_RUN {
                return false;
            }
        }
    }
    true
}

/// The characters a summary may carry: printable ASCII, the line break and
/// the tab (which `blanks_in_view` keeps to the indentation). Nothing else:
/// a letter of another script can pass for an ASCII one (`sеtup.sh` with a
/// Cyrillic `е`, fullwidth `ｒｍ`), right-to-left words are shown in
/// another order without any control character, and a combining mark lands
/// on its neighbour (contre-vérification of C6.2, R1). A call that needs any
/// other character is decided at the desk.
#[must_use]
pub fn displayable(c: char) -> bool {
    matches!(c, ' '..='~' | '\n' | '\t')
}

/// The characters a device's name may carry: printable ASCII and letters
/// and digits of any script, on one line. A name is a label beside the
/// fingerprint, which is what the person compares; it decides nothing.
fn name_char(c: char) -> bool {
    matches!(c, ' '..='~') || (!c.is_ascii() && c.is_alphanumeric())
}

/// Whether `text` is a summary the phone may be shown: every character
/// [`displayable`], at most [`MAX_SUMMARY_CHARS`], nothing credential-shaped,
/// and no absolute path (a `/` that opens a word). Shared by the writer and
/// the receiver's closed list.
#[must_use]
pub fn phone_safe(text: &str) -> bool {
    safe_with(text, displayable)
}

/// [`phone_safe`] over another closed alphabet: what a phone turn and an
/// intent may say (lot C6.3, `code::phone::prose_char`). Every other rule
/// holds: bounded, blanks in view, nothing credential-shaped, no absolute
/// path.
pub(crate) fn safe_with(text: &str, allowed: fn(char) -> bool) -> bool {
    if text.is_empty()
        || text.chars().count() > MAX_SUMMARY_CHARS
        || !text.chars().all(allowed)
        || !blanks_in_view(text)
    {
        return false;
    }
    if text.lines().any(crate::code::mirror::has_secret)
        || text.split_whitespace().any(crate::code::mirror::has_secret)
    {
        return false;
    }
    let mut previous = ' ';
    for c in text.chars() {
        if c == '/' && (previous.is_whitespace() || "'\"=:(<>|;&`,{[".contains(previous)) {
            return false;
        }
        previous = c;
    }
    true
}

/// The fingerprint of an approval key, as both screens show it: the first
/// 128 bits of the SHA-256 of its public point, in eight groups of four hex
/// digits. The person compares the phone's with the desk's before accepting
/// the key on the desk; 128 bits leave no key to be made to match another.
#[must_use]
pub fn fingerprint(public_key: &str) -> Option<String> {
    use base64::Engine as _;
    let point = base64::engine::general_purpose::STANDARD
        .decode(public_key)
        .ok()?;
    let digest = sha2::Sha256::digest(&point);
    let text = hex(&digest[..16]).to_uppercase();
    let groups: Vec<&str> = (0..8).map(|i| &text[i * 4..i * 4 + 4]).collect();
    Some(groups.join("-"))
}

/// A device name as a key row carries it: a label the desk shows next to
/// the fingerprint, at most 64 characters, [`displayable`] on one line.
#[must_use]
pub fn safe_device_name(name: &str) -> bool {
    name.chars().count() <= 64 && name.chars().all(name_char)
}

/// The fields a decision signs, every one of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub id: String,
    pub request_id: String,
    pub run_id: String,
    pub call_id: String,
    pub args_sha256: String,
    pub nonce: String,
    pub expires_at: String,
    pub choice: String,
    pub device_id: String,
    pub key_id: String,
    pub signed_at: String,
    /// Base64 (standard) of the DER signature.
    pub signature: String,
}

impl Decision {
    /// The message the approval key signs: the account, then every field
    /// but the signature, framed. A decision of one account never verifies
    /// in another.
    #[must_use]
    pub fn signed_message(&self, account_id: &str) -> Vec<u8> {
        framed_sha256(
            SIGNED_DOMAIN,
            &[
                account_id,
                &self.id,
                &self.request_id,
                &self.run_id,
                &self.call_id,
                &self.args_sha256,
                &self.nonce,
                &self.expires_at,
                &self.choice,
                &self.device_id,
                &self.key_id,
                &self.signed_at,
            ],
        )
        .into_bytes()
    }

    fn from_row(row: &Map<String, Value>) -> Result<Self, AppError> {
        let get = |key: &str| {
            row.get(key)
                .and_then(Value::as_str)
                .map(str::to_string)
                .ok_or_else(invalid)
        };
        Ok(Self {
            id: get("id")?,
            request_id: get("request_id")?,
            run_id: get("run_id")?,
            call_id: get("call_id")?,
            args_sha256: get("args_sha256")?,
            nonce: get("nonce")?,
            expires_at: get("expires_at")?,
            choice: get("choice")?,
            device_id: get("device_id")?,
            key_id: get("key_id")?,
            signed_at: get("signed_at")?,
            signature: get("signature")?,
        })
    }
}

// ---------------------------------------------------------------------------
// What counts: the desktop's own record, and the verification
// ---------------------------------------------------------------------------

/// The desktop's own record of an approval the runtime waits on: the only
/// thing a decision is compared with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    pub id: String,
    pub run_id: String,
    pub call_id: String,
    pub args_sha256: String,
    pub nonce: String,
    pub expires_at: chrono::DateTime<chrono::Utc>,
    /// `open`, `claimed` or `closed`.
    pub status: String,
}

/// An enrolled approval key, as this device holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApprovalKey {
    pub id: String,
    pub device_id: String,
    /// SEC1 uncompressed point, base64 (standard).
    pub public_key: String,
    pub revoked: bool,
}

/// Why a decision was refused: a closed list, each the first check that
/// failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// No request of this device has this id.
    UnknownRequest,
    /// The request is not open any more: answered (at the desk or by an
    /// earlier decision), expired, or gone.
    NotOpen,
    RunMismatch,
    CallMismatch,
    ArgsMismatch,
    NonceMismatch,
    ExpiryMismatch,
    /// The desktop's clock is past the request's expiry.
    Expired,
    /// The nonce already served.
    NonceUsed,
    ChoiceInvalid,
    /// No enrolled, unrevoked key has this id.
    UnknownKey,
    /// The key is enrolled, but the person never accepted it on this desk.
    KeyNotAccepted,
    /// The key is another device's than the one the decision names.
    KeyOfAnotherDevice,
    SignatureInvalid,
}

impl Refusal {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UnknownRequest => "unknown_request",
            Self::NotOpen => "not_open",
            Self::RunMismatch => "run_mismatch",
            Self::CallMismatch => "call_mismatch",
            Self::ArgsMismatch => "args_mismatch",
            Self::NonceMismatch => "nonce_mismatch",
            Self::ExpiryMismatch => "expiry_mismatch",
            Self::Expired => "expired",
            Self::NonceUsed => "nonce_used",
            Self::ChoiceInvalid => "choice_invalid",
            Self::UnknownKey => "unknown_key",
            Self::KeyNotAccepted => "key_not_accepted",
            Self::KeyOfAnotherDevice => "key_of_another_device",
            Self::SignatureInvalid => "signature_invalid",
        }
    }
}

/// What a phone may answer, once verified.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Once,
    Deny,
}

impl Choice {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Once => "once",
            Self::Deny => "deny",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "once" => Some(Self::Once),
            "deny" => Some(Self::Deny),
            _ => None,
        }
    }
}

/// Whether `decision` may be applied, judged only against what this device
/// holds: its record of the request (`pending`), whether the nonce already
/// served (`nonce_used`, from its own ledger), the key it enrolled under
/// the decision's key id (`key`), its account, and its clock (`now`).
/// Every field the decision carries is compared with the record; none is
/// trusted for itself. Fails closed: any doubt is a refusal.
pub fn verify(
    decision: &Decision,
    pending: Option<&Pending>,
    nonce_used: bool,
    key: Option<&ApprovalKey>,
    account_id: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<Choice, Refusal> {
    let pending = pending.ok_or(Refusal::UnknownRequest)?;
    if pending.id != decision.request_id {
        return Err(Refusal::UnknownRequest);
    }
    if pending.status != "open" {
        return Err(Refusal::NotOpen);
    }
    if decision.run_id != pending.run_id {
        return Err(Refusal::RunMismatch);
    }
    if decision.call_id != pending.call_id {
        return Err(Refusal::CallMismatch);
    }
    if decision.args_sha256 != pending.args_sha256 {
        return Err(Refusal::ArgsMismatch);
    }
    if decision.nonce != pending.nonce {
        return Err(Refusal::NonceMismatch);
    }
    if nonce_used {
        return Err(Refusal::NonceUsed);
    }
    if decision.expires_at != pending.expires_at.to_rfc3339() {
        return Err(Refusal::ExpiryMismatch);
    }
    if now >= pending.expires_at {
        return Err(Refusal::Expired);
    }
    let choice = Choice::parse(&decision.choice).ok_or(Refusal::ChoiceInvalid)?;
    let key = key
        .filter(|key| key.id == decision.key_id && !key.revoked)
        .ok_or(Refusal::UnknownKey)?;
    if key.device_id != decision.device_id {
        return Err(Refusal::KeyOfAnotherDevice);
    }
    if !signature_holds(key, decision, account_id) {
        return Err(Refusal::SignatureInvalid);
    }
    Ok(choice)
}

fn signature_holds(key: &ApprovalKey, decision: &Decision, account_id: &str) -> bool {
    use base64::Engine as _;
    use p256::ecdsa::{signature::Verifier as _, Signature, VerifyingKey};
    let standard = base64::engine::general_purpose::STANDARD;
    let (Ok(point), Ok(der)) = (
        standard.decode(&key.public_key),
        standard.decode(&decision.signature),
    ) else {
        return false;
    };
    let (Ok(verifying), Ok(signature)) = (
        VerifyingKey::from_sec1_bytes(&point),
        Signature::from_der(&der),
    ) else {
        return false;
    };
    verifying
        .verify(&decision.signed_message(account_id), &signature)
        .is_ok()
}

/// Whether `text` is a SEC1 uncompressed P-256 point, base64: what a key
/// row may carry.
#[must_use]
pub fn is_public_key(text: &str) -> bool {
    use base64::Engine as _;
    let Ok(point) = base64::engine::general_purpose::STANDARD.decode(text) else {
        return false;
    };
    point.len() == 65 && p256::ecdsa::VerifyingKey::from_sec1_bytes(&point).is_ok()
}

// ---------------------------------------------------------------------------
// A received row: a closed list
// ---------------------------------------------------------------------------

fn exact_columns(row: &Map<String, Value>, columns: &[&str]) -> Result<(), AppError> {
    if row.len() != columns.len() || columns.iter().any(|c| !row.contains_key(*c)) {
        return Err(invalid());
    }
    let bytes = serde_json::to_vec(row).map_err(|_| invalid())?;
    if bytes.len() > MAX_ROW_BYTES {
        return Err(invalid());
    }
    Ok(())
}

fn text<'a>(row: &'a Map<String, Value>, key: &str) -> Result<&'a str, AppError> {
    row.get(key).and_then(Value::as_str).ok_or_else(invalid)
}

fn nullable<'a>(row: &'a Map<String, Value>, key: &str) -> Result<Option<&'a str>, AppError> {
    match row.get(key) {
        Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        _ => Err(invalid()),
    }
}

/// A word: ASCII letters, digits, `-`, `_`, `:` and `.`, one to `max` long.
/// No line break, so no field can shift the framing of another.
fn word(text: &str, max: usize) -> bool {
    !text.is_empty()
        && text.len() <= max
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':' | b'.'))
}

fn uuid(text: &str) -> bool {
    text.len() == 36 && uuid::Uuid::parse_str(text).is_ok()
}

fn hex64(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn nonce(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// An RFC 3339 time from 2020, at most `ahead` from now.
fn time(text: &str, ahead: chrono::Duration) -> bool {
    let Ok(at) = chrono::DateTime::parse_from_rfc3339(text) else {
        return false;
    };
    let at = at.with_timezone(&chrono::Utc);
    let floor = chrono::DateTime::from_timestamp(1_577_836_800, 0);
    text.len() <= 40 && floor.is_some_and(|floor| at >= floor) && at <= chrono::Utc::now() + ahead
}

fn soon() -> chrono::Duration {
    chrono::Duration::minutes(crate::code::mirror::MAX_AHEAD_MINUTES)
}

fn until_expiry() -> chrono::Duration {
    chrono::Duration::seconds(APPROVAL_WAIT_SECONDS) + soon()
}

fn not_me(device: &str, me: Option<&str>) -> Result<(), AppError> {
    if me == Some(device) {
        return Err(invalid());
    }
    Ok(())
}

/// A received request: written by the device that runs the run, never by
/// this one; every column present and bounded; a summary the writer's mask
/// leaves as it is.
pub fn admit_request(
    object: &str,
    row: &Map<String, Value>,
    me: Option<&str>,
) -> Result<(), AppError> {
    exact_columns(row, REQUEST_COLUMNS)?;
    let id = text(row, "id")?;
    if id != object || !uuid(id) {
        return Err(invalid());
    }
    if crate::code::mirror::object_id(text(row, "run_id")?).is_none() {
        return Err(invalid());
    }
    let device = nullable(row, "device_id")?.ok_or_else(invalid)?;
    if !word(device, 64) {
        return Err(invalid());
    }
    not_me(device, me)?;
    if !word(text(row, "call_id")?, 128) || !word(text(row, "tool")?, 64) {
        return Err(invalid());
    }
    // What the writer shows, or nothing for a call decided at the desk.
    let summary = text(row, "summary")?;
    let status = text(row, "status")?;
    // A phone turn and an intent are prose (lot C6.3): their own closed
    // alphabet, the Latin script's accented letters included; every other
    // request shows what runs, printable ASCII only.
    let rule_of_row = text(row, "rule")?;
    let shown = if rule_of_row == crate::code::phone::OUTCOME_RULE {
        // What the desk says of a phone turn: a word of a closed list,
        // never a request to answer (pass 2 of C6.3).
        crate::code::phone::OUTCOMES.contains(&summary) && status == "answered"
    } else if crate::code::phone::is_prose_rule(rule_of_row) {
        crate::code::phone::prose_safe(summary)
    } else {
        phone_safe(summary)
    };
    if (!summary.is_empty() && !shown) || (status == "open" && summary.is_empty()) {
        return Err(invalid());
    }
    let rule = text(row, "rule")?;
    if !rule.is_empty() && !word(rule, 64) {
        return Err(invalid());
    }
    if !hex64(text(row, "args_sha256")?) || !nonce(text(row, "nonce")?) {
        return Err(invalid());
    }
    if !time(text(row, "expires_at")?, until_expiry())
        || !time(text(row, "created_at")?, soon())
        || !time(text(row, "updated_at")?, soon())
    {
        return Err(invalid());
    }
    if !REQUEST_STATUSES.contains(&text(row, "status")?) {
        return Err(invalid());
    }
    if let Some(outcome) = nullable(row, "outcome")? {
        if !OUTCOMES.contains(&outcome) {
            return Err(invalid());
        }
    }
    Ok(())
}

/// A received decision: shaped, and never this device's own. Whether it may
/// be applied is a separate question, answered by [`verify`] against this
/// device's record; a decision of the right shape is kept so that its
/// refusal is recorded.
pub fn admit_decision(
    object: &str,
    row: &Map<String, Value>,
    me: Option<&str>,
) -> Result<(), AppError> {
    exact_columns(row, DECISION_COLUMNS)?;
    let decision = Decision::from_row(row)?;
    if decision.id != object || !uuid(&decision.id) || !uuid(&decision.request_id) {
        return Err(invalid());
    }
    if crate::code::mirror::object_id(&decision.run_id).is_none() {
        return Err(invalid());
    }
    if !word(&decision.call_id, 128)
        || !hex64(&decision.args_sha256)
        || !nonce(&decision.nonce)
        || !CHOICES.contains(&decision.choice.as_str())
        || !word(&decision.device_id, 64)
        || !uuid(&decision.key_id)
    {
        return Err(invalid());
    }
    not_me(&decision.device_id, me)?;
    if !time(&decision.expires_at, until_expiry()) || !time(&decision.signed_at, soon()) {
        return Err(invalid());
    }
    if decision.signature.len() > 200
        || base64::Engine::decode(
            &base64::engine::general_purpose::STANDARD,
            &decision.signature,
        )
        .is_err()
    {
        return Err(invalid());
    }
    Ok(())
}

/// A received approval key: a P-256 point, of another device.
pub fn admit_key(object: &str, row: &Map<String, Value>, me: Option<&str>) -> Result<(), AppError> {
    exact_columns(row, KEY_COLUMNS)?;
    let id = text(row, "id")?;
    if id != object || !uuid(id) {
        return Err(invalid());
    }
    let device = text(row, "device_id")?;
    if !word(device, 64) {
        return Err(invalid());
    }
    not_me(device, me)?;
    if !safe_device_name(text(row, "device_name")?) {
        return Err(invalid());
    }
    if !is_public_key(text(row, "public_key")?)
        || text(row, "algorithm")? != ALGORITHM
        || !PROTECTIONS.contains(&text(row, "protection")?)
        || !time(text(row, "created_at")?, soon())
    {
        return Err(invalid());
    }
    if let Some(revoked) = nullable(row, "revoked_at")? {
        if !time(revoked, soon()) {
            return Err(invalid());
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// The phone's side: read a request, sign a decision, enroll a key
// ---------------------------------------------------------------------------

/// A request, as the phone reads it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalRequest {
    pub id: String,
    pub run_id: String,
    pub device_id: Option<String>,
    pub call_id: String,
    pub tool: String,
    pub summary: String,
    pub rule: String,
    pub expires_at: String,
    pub status: String,
    pub outcome: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    /// Whether this device already sent a decision for it.
    pub answered_here: bool,
}

/// This device's id and its account's, as the synchronisation holds them.
pub(crate) async fn me(pool: &SqlitePool) -> Result<(Option<String>, Option<String>), AppError> {
    let row = query("SELECT device_id, account_id FROM account_sync_control WHERE id=1")
        .fetch_optional(pool)
        .await
        .map_err(failed)?;
    Ok(match row {
        Some(row) => (
            row.try_get("device_id").ok().flatten(),
            row.try_get("account_id").ok().flatten(),
        ),
        None => (None, None),
    })
}

/// The requests this device holds, the newest first, at most 100: what the
/// last synchronisation brought. Read again on `subrosa://sync-updated`,
/// never on a clock.
pub async fn list_requests(pool: &SqlitePool) -> Result<Vec<ApprovalRequest>, AppError> {
    let (me, _) = me(pool).await?;
    let rows = query(
        "SELECT r.*, EXISTS(SELECT 1 FROM code_approval_decisions d WHERE d.request_id=r.id AND d.device_id IS ?1) AS answered
         FROM code_approval_requests r WHERE r.rule IS NOT ?2 AND r.rule IS NOT ?3 ORDER BY r.updated_at DESC, r.id LIMIT 100",
    )
    .bind(me.as_deref())
    // A phone turn (lot C6.3) is this phone's own word to a run, and its
    // outcome the desk's answer about it, listed by `code_phone_turns_list`;
    // neither is a request to answer.
    .bind(crate::code::phone::TURN_RULE)
    .bind(crate::code::phone::OUTCOME_RULE)
    .fetch_all(pool)
    .await
    .map_err(failed)?;
    Ok(rows
        .iter()
        .filter_map(|row| {
            Some(ApprovalRequest {
                id: row.try_get("id").ok()?,
                run_id: row.try_get("run_id").ok()?,
                device_id: row.try_get("device_id").ok()?,
                call_id: row.try_get("call_id").ok()?,
                tool: row.try_get("tool").ok()?,
                summary: row.try_get("summary").ok()?,
                rule: row.try_get("rule").ok()?,
                expires_at: row.try_get("expires_at").ok()?,
                status: row.try_get("status").ok()?,
                outcome: row.try_get("outcome").ok()?,
                created_at: row.try_get("created_at").ok()?,
                updated_at: row.try_get("updated_at").ok()?,
                answered_here: row.try_get::<i64, _>("answered").ok()? == 1,
            })
        })
        .collect())
}

/// This device's own approval key, enrolled and not revoked.
pub async fn own_key(pool: &SqlitePool) -> Result<Option<String>, AppError> {
    let (Some(me), _) = me(pool).await? else {
        return Ok(None);
    };
    Ok(query(
        "SELECT id FROM code_approval_keys WHERE device_id=?1 AND revoked_at IS NULL ORDER BY created_at DESC, id LIMIT 1",
    )
    .bind(me)
    .fetch_optional(pool)
    .await
    .map_err(failed)?
    .map(|row| row.get("id")))
}

/// Signs and writes this device's decision on an open request. The
/// request's fields are copied as this device received them (the desktop
/// compares them with its own); the choice is "once" or "deny"; the
/// signature is the approval key's (`signer`, which asks for Face ID on a
/// phone). The row leaves with the next pass, which `wake` starts at once.
pub async fn decide(
    pool: &SqlitePool,
    request_id: &str,
    choice: &str,
    signer: std::sync::Arc<dyn device_key::Signer>,
    now: chrono::DateTime<chrono::Utc>,
    wake: impl Fn(),
) -> Result<String, AppError> {
    let choice = Choice::parse(choice).ok_or_else(|| {
        AppError::new(
            "code_approval_choice_invalid",
            "A decision is to run it once or to refuse it.",
        )
    })?;
    // A clock the desk would not accept an answer from says so here, not
    // after the answer was set aside without a word (L101).
    clock::guard()?;
    let (Some(me), Some(account)) = me(pool).await? else {
        return Err(AppError::new(
            "account_not_connected",
            "Connect your account to answer from this device.",
        ));
    };
    let key_id = own_key(pool).await?.ok_or_else(|| {
        AppError::new(
            "code_approval_key_missing",
            "Set up approvals on this device first.",
        )
    })?;
    let row = query("SELECT * FROM code_approval_requests WHERE id=?1")
        .bind(request_id)
        .fetch_optional(pool)
        .await
        .map_err(failed)?
        .ok_or_else(|| {
            AppError::new("code_approval_not_found", "This request is no longer here.")
        })?;
    let status: String = row.get("status");
    if status == "desk_only" {
        return Err(AppError::new(
            "code_approval_desk_only",
            "Decide this one on your Mac.",
        ));
    }
    let expires_at: String = row.get("expires_at");
    let expired = chrono::DateTime::parse_from_rfc3339(&expires_at)
        .map_or(true, |at| now >= at.with_timezone(&chrono::Utc));
    if status != "open" || expired {
        return Err(AppError::new(
            "code_approval_closed",
            "This request was already answered or has expired.",
        ));
    }
    let mut decision = Decision {
        id: uuid::Uuid::new_v4().to_string(),
        request_id: request_id.to_string(),
        run_id: row.get("run_id"),
        call_id: row.get("call_id"),
        args_sha256: row.get("args_sha256"),
        nonce: row.get("nonce"),
        expires_at,
        choice: choice.as_str().to_string(),
        device_id: me,
        key_id: key_id.clone(),
        signed_at: now.to_rfc3339(),
        signature: String::new(),
    };
    // Off the async runtime: on a phone the key asks for Face ID first.
    let message = decision.signed_message(&account);
    let signing_key = key_id.clone();
    let der = tokio::task::spawn_blocking(move || signer.sign(&signing_key, &message))
        .await
        .map_err(|_| unavailable())??;
    decision.signature = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, der);
    query(
        "INSERT INTO code_approval_decisions(id,request_id,run_id,call_id,args_sha256,nonce,expires_at,choice,device_id,key_id,signed_at,signature)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
    )
    .bind(&decision.id)
    .bind(&decision.request_id)
    .bind(&decision.run_id)
    .bind(&decision.call_id)
    .bind(&decision.args_sha256)
    .bind(&decision.nonce)
    .bind(&decision.expires_at)
    .bind(&decision.choice)
    .bind(&decision.device_id)
    .bind(&decision.key_id)
    .bind(&decision.signed_at)
    .bind(&decision.signature)
    .execute(pool)
    .await
    .map_err(failed)?;
    wake();
    Ok(decision.id)
}

/// Makes this device's approval key and enrolls its public half: a row of
/// `code_approval_keys`, sealed under the vault key, so only a device
/// admitted to the vault can enroll one (ADR-0050). An earlier key of this
/// device is revoked.
pub async fn enroll(
    pool: &SqlitePool,
    maker: std::sync::Arc<dyn device_key::KeyMaker>,
    device_name: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<String, AppError> {
    let device_name = device_name.trim();
    if !safe_device_name(device_name) {
        return Err(AppError::new(
            "code_approval_device_name_invalid",
            "Name this device in one short line.",
        ));
    }
    let (Some(me), Some(_)) = me(pool).await? else {
        return Err(AppError::new(
            "account_not_connected",
            "Connect your account to answer from this device.",
        ));
    };
    let key_id = uuid::Uuid::new_v4().to_string();
    let tag = key_id.clone();
    let made = tokio::task::spawn_blocking(move || maker.make(&tag))
        .await
        .map_err(|_| unavailable())??;
    let public_key = base64::Engine::encode(
        &base64::engine::general_purpose::STANDARD,
        &made.public_sec1,
    );
    if !is_public_key(&public_key) || !PROTECTIONS.contains(&made.protection) {
        return Err(unavailable());
    }
    let mut tx = pool.begin().await.map_err(failed)?;
    query("UPDATE code_approval_keys SET revoked_at=?1 WHERE device_id=?2 AND revoked_at IS NULL")
        .bind(now.to_rfc3339())
        .bind(&me)
        .execute(&mut *tx)
        .await
        .map_err(failed)?;
    query(
        "INSERT INTO code_approval_keys(id,device_id,device_name,public_key,algorithm,protection,created_at,revoked_at) VALUES(?1,?2,?7,?3,?4,?5,?6,NULL)",
    )
    .bind(&key_id)
    .bind(&me)
    .bind(&public_key)
    .bind(ALGORITHM)
    .bind(made.protection)
    .bind(now.to_rfc3339())
    .bind(device_name)
    .execute(&mut *tx)
    .await
    .map_err(failed)?;
    tx.commit().await.map_err(failed)?;
    Ok(key_id)
}

/// Revokes an approval key, this device's or another's: it signs nothing
/// from then on, on every device the revocation reaches.
pub async fn revoke_key(
    pool: &SqlitePool,
    key_id: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<(), AppError> {
    let mut tx = pool.begin().await.map_err(failed)?;
    query("UPDATE code_approval_keys SET revoked_at=?1 WHERE id=?2 AND revoked_at IS NULL")
        .bind(now.to_rfc3339())
        .bind(key_id)
        .execute(&mut *tx)
        .await
        .map_err(failed)?;
    // Kept here for good, whatever row arrives later (pass 2 of C6.2).
    query("INSERT INTO code_approval_key_trust(key_id, revoked_at) VALUES(?1, ?2) ON CONFLICT(key_id) DO UPDATE SET revoked_at=COALESCE(code_approval_key_trust.revoked_at, excluded.revoked_at)")
        .bind(key_id)
        .bind(now.to_rfc3339())
        .execute(&mut *tx)
        .await
        .map_err(failed)?;
    tx.commit().await.map_err(failed)?;
    Ok(())
}

/// An enrolled key, as a screen lists it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyListing {
    pub id: String,
    pub device_id: String,
    pub device_name: String,
    /// What the device says of its key; nothing here proves it.
    pub declared_protection: String,
    /// The fingerprint both screens show before the desk accepts the key.
    pub fingerprint: String,
    pub created_at: String,
    /// Revoked in its row, or ever seen revoked by this device.
    pub revoked_at: Option<String>,
    /// The key is this device's own.
    pub here: bool,
    /// The person accepted this key on this device (a desk), the only
    /// thing that makes it sign anything here.
    pub accepted_here: bool,
}

pub async fn list_keys(pool: &SqlitePool) -> Result<Vec<KeyListing>, AppError> {
    let (me, _) = me(pool).await?;
    let rows = query(
        "SELECT k.*, COALESCE(k.revoked_at, t.revoked_at) AS gone,
                (t.accepted_at IS NOT NULL AND t.public_key = k.public_key AND t.device_id = k.device_id) AS accepted
         FROM code_approval_keys k LEFT JOIN code_approval_key_trust t ON t.key_id = k.id
         ORDER BY k.created_at DESC, k.id LIMIT 100",
    )
    .fetch_all(pool)
    .await
    .map_err(failed)?;
    Ok(rows
        .iter()
        .filter_map(|row| {
            let device_id: String = row.try_get("device_id").ok()?;
            let public_key: String = row.try_get("public_key").ok()?;
            Some(KeyListing {
                id: row.try_get("id").ok()?,
                here: me.as_deref() == Some(device_id.as_str()),
                device_id,
                device_name: row.try_get("device_name").ok()?,
                declared_protection: row.try_get("protection").ok()?,
                fingerprint: fingerprint(&public_key)?,
                created_at: row.try_get("created_at").ok()?,
                revoked_at: row.try_get("gone").ok()?,
                accepted_here: row.try_get::<Option<i64>, _>("accepted").ok()?.unwrap_or(0) == 1,
            })
        })
        .collect())
}

// ---------------------------------------------------------------------------
// Commands, shared: the phone's screens of C6.3 call these
// ---------------------------------------------------------------------------

async fn pool_of(app: &tauri::AppHandle) -> Result<SqlitePool, AppError> {
    Ok(crate::commands::repositories(app).await?.pool.clone())
}

/// The approval requests this device holds. Read again when
/// `subrosa://sync-updated` says a pass brought something; never on a clock.
#[tauri::command]
pub async fn code_approval_requests_list(
    app: tauri::AppHandle,
) -> Result<Vec<ApprovalRequest>, AppError> {
    list_requests(&pool_of(&app).await?).await
}

/// Answers an open request from this device: signed by its approval key
/// (Face ID on a phone), sent with a pass started at once.
#[tauri::command]
pub async fn code_approval_decide(
    app: tauri::AppHandle,
    request_id: String,
    choice: String,
) -> Result<String, AppError> {
    let pool = pool_of(&app).await?;
    decide(
        &pool,
        &request_id,
        &choice,
        std::sync::Arc::new(device_key::Platform),
        chrono::Utc::now(),
        crate::account::poke,
    )
    .await
}

/// Makes and enrolls this device's approval key.
#[tauri::command]
pub async fn code_approval_key_enroll(
    app: tauri::AppHandle,
    device_name: String,
) -> Result<String, AppError> {
    let pool = pool_of(&app).await?;
    let id = enroll(
        &pool,
        std::sync::Arc::new(device_key::Platform),
        &device_name,
        chrono::Utc::now(),
    )
    .await?;
    crate::account::poke();
    Ok(id)
}

/// The approval keys of the account this device holds.
#[tauri::command]
pub async fn code_approval_keys_list(app: tauri::AppHandle) -> Result<Vec<KeyListing>, AppError> {
    list_keys(&pool_of(&app).await?).await
}

/// Revokes an approval key.
#[tauri::command]
pub async fn code_approval_key_revoke(
    app: tauri::AppHandle,
    key_id: String,
) -> Result<(), AppError> {
    let pool = pool_of(&app).await?;
    revoke_key(&pool, &key_id, chrono::Utc::now()).await?;
    crate::account::poke();
    Ok(())
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

#[cfg(all(test, desktop))]
#[path = "plugin_tests.rs"]
mod plugin_tests;
