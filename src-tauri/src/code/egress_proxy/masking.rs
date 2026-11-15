//! What of the person's environment a run sees, and the credentials it sees
//! only as a stand-in (the design of sandbox-runtime, Apache-2.0,
//! reimplemented: no code is taken from it).
//!
//! What this module does, exactly (ADR-0127 and its addendum):
//!
//! - the run's environment is a closed list (`child_env::closed`, the
//!   runtime's own named needs, and what the app sets); nothing else of
//!   the person's environment enters the jail, whatever its name;
//! - a variable the person declares for the run passes: as written when it
//!   is declared plain, as a stand-in `subrosa-masked-<name>-<hex>` when it
//!   is declared secret. The real value of a secret never enters the jail;
//! - the proxy reads the bytes of a plain HTTP request (port 80): a
//!   stand-in there, as written, in capitals, percent-encoded or in base64
//!   (standard or URL alphabet), is refused, whatever the host, and the
//!   refusal is a ledger row;
//! - the proxy never puts the real value back. In a tunnel (HTTPS) it sees
//!   only the TLS greeting: putting a value in would mean decrypting the
//!   connection with a certificate of the app's own (a man in the middle),
//!   which the app does not do.

/// What every stand-in starts with.
pub(crate) const PREFIX: &str = "subrosa-masked-";

/// The hosts approved for a credential the person declares secret, when
/// its name is a known one: only to word the refusal (a stand-in is refused
/// everywhere the proxy can read it).
pub(crate) const KNOWN_APPROVED: &[(&str, &[&str])] = &[
    ("NPM_TOKEN", &["registry.npmjs.org"]),
    ("NODE_AUTH_TOKEN", &["registry.npmjs.org"]),
    ("GH_TOKEN", &["github.com", "api.github.com"]),
    ("GITHUB_TOKEN", &["github.com", "api.github.com"]),
];

/// One masked credential of a run.
#[derive(Clone, Debug)]
pub(crate) struct Masked {
    pub(crate) name: String,
    pub(crate) stand_in: String,
    pub(crate) approved: Vec<String>,
}

/// Whether `name` may be declared: a variable name (letters, digits, `_`),
/// never one the proxy or the app sets for the run.
pub(crate) fn maskable(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    !name.is_empty()
        && name.len() <= 128
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !upper.ends_with("_PROXY")
        && upper != "NODE_USE_ENV_PROXY"
        && !upper.starts_with("HERMES_")
        && !upper.starts_with("SUBROSA_")
}

/// The stand-ins of a run: one per name in `secrets` that `present` says the
/// environment holds.
pub(crate) fn stand_ins(
    secrets: &[(String, Vec<String>)],
    present: impl Fn(&str) -> bool,
) -> Vec<Masked> {
    secrets
        .iter()
        .filter(|(name, _)| maskable(name) && present(name))
        .map(|(name, approved)| Masked {
            name: name.clone(),
            stand_in: format!(
                "{PREFIX}{}-{}",
                name.to_ascii_lowercase().replace('_', "-"),
                super::random_hex(12)
            ),
            approved: approved.clone(),
        })
        .collect()
}

/// The approved hosts of a known credential name.
pub(crate) fn approved_for(name: &str) -> Vec<String> {
    KNOWN_APPROVED
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, hosts)| hosts.iter().map(|h| (*h).to_string()).collect())
        .unwrap_or_default()
}

/// The forms of the prefix in base64, at the three alignments a value can
/// start at inside an encoded text, in both alphabets: only the characters
/// the prefix alone decides.
fn base64_forms() -> Vec<Vec<u8>> {
    use base64::Engine as _;
    let mut forms = Vec::new();
    for offset in 0..3usize {
        let mut input = vec![b'x'; offset];
        input.extend_from_slice(PREFIX.as_bytes());
        let encoded = base64::engine::general_purpose::STANDARD_NO_PAD.encode(&input);
        let start = (offset * 8).div_ceil(6);
        let end = ((offset + PREFIX.len()) * 8) / 6;
        let stable = encoded.as_bytes()[start..end].to_vec();
        let url: Vec<u8> = stable
            .iter()
            .map(|b| match b {
                b'+' => b'-',
                b'/' => b'_',
                other => *other,
            })
            .collect();
        forms.push(stable);
        forms.push(url);
    }
    forms
}

/// Percent-decodes and folds to lower case (a `%xx` that is not one stays).
fn normalized(bytes: &[u8]) -> Vec<u8> {
    let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((high << 4 | low).to_ascii_lowercase());
                i += 3;
                continue;
            }
        }
        out.push(bytes[i].to_ascii_lowercase());
        i += 1;
    }
    out
}

/// Where a stand-in was seen, and in what form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Seen {
    /// As written: the bytes from the prefix on.
    Written(Vec<u8>),
    /// In capitals, percent-encoded or in base64.
    Encoded,
}

/// Finds a stand-in in bytes that pass, across the chunks they come in.
#[derive(Default)]
pub(crate) struct Scanner {
    tail: Vec<u8>,
    found: Option<Seen>,
}

/// How much of the previous chunks is kept: a fully percent-encoded prefix.
const KEPT: usize = PREFIX.len() * 3 + 8;

impl Scanner {
    /// Reads one more chunk; `true` once a stand-in's prefix was seen.
    pub(crate) fn feed(&mut self, chunk: &[u8]) -> bool {
        if self.found.is_some() {
            return true;
        }
        let mut window = std::mem::take(&mut self.tail);
        window.extend_from_slice(chunk);
        if let Some(at) = find(&window, PREFIX.as_bytes()) {
            self.found = Some(Seen::Written(
                window[at..]
                    .iter()
                    .take(PREFIX.len() + 160)
                    .copied()
                    .collect(),
            ));
            return true;
        }
        let encoded = find(&normalized(&window), PREFIX.as_bytes()).is_some()
            || base64_forms()
                .iter()
                .any(|form| find(&window, form).is_some());
        if encoded {
            self.found = Some(Seen::Encoded);
            return true;
        }
        let keep = KEPT.min(window.len());
        self.tail = window[window.len() - keep..].to_vec();
        false
    }

    pub(crate) fn found(&self) -> Option<&Seen> {
        self.found.as_ref()
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// The reason a request carrying a stand-in to `host` is refused.
pub(crate) fn refusal(masked: &[Masked], seen: Option<&Seen>, host: &str) -> &'static str {
    let Some(Seen::Written(seen)) = seen else {
        return "masked credential, encoded";
    };
    let ours = masked
        .iter()
        .find(|m| seen.starts_with(m.stand_in.as_bytes()));
    match ours {
        Some(m) if m.approved.iter().any(|approved| approved == host) => {
            "masked credential in clear text"
        }
        _ => "masked credential to a host not approved for it",
    }
}

/// The values of `Authorization` and `Proxy-Authorization` headers in
/// `Basic` form, decoded: a stand-in hidden in base64 is found there too.
pub(crate) fn decoded_basic(head: &str) -> Vec<Vec<u8>> {
    use base64::Engine as _;
    head.split("\r\n")
        .filter_map(|line| line.split_once(':'))
        .filter(|(name, _)| name.trim().eq_ignore_ascii_case("authorization"))
        .filter_map(|(_, value)| {
            let value = value.trim();
            let (scheme, data) = value.split_once(' ')?;
            scheme.eq_ignore_ascii_case("basic").then(|| {
                base64::engine::general_purpose::STANDARD
                    .decode(data.trim())
                    .unwrap_or_default()
            })
        })
        .collect()
}
