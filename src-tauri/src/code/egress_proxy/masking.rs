//! Credentials a run's commands see only as a stand-in (the design of
//! sandbox-runtime, Apache-2.0, reimplemented: no code is taken from it).
//!
//! What this module does, exactly (ADR-0127):
//!
//! - a variable the person's environment holds a credential in (npm's and
//!   GitHub's by default, and the names the person declares) reaches the
//!   runtime and its commands as a stand-in, `subrosa-masked-<name>-<hex>`,
//!   made for the run. The real value never enters the jail;
//! - the proxy reads the bytes of a plain HTTP request (port 80): a
//!   stand-in there is refused, whatever the host, and the refusal is a
//!   ledger row. To a host not approved for that credential the reason says
//!   so; to an approved one too, since a real credential sent in clear
//!   would cross the network readable by anyone on the way;
//! - the proxy never puts the real value back. In a tunnel (HTTPS) it sees
//!   only the TLS greeting, never a header: putting a value in would mean
//!   decrypting the connection with a certificate of the app's own (a
//!   man in the middle), which the app does not do. A command that needs
//!   the real credential (a private package, a push) cannot have it from
//!   the jail; the person's own tools, outside it, can.

/// What every stand-in starts with.
pub(crate) const PREFIX: &str = "subrosa-masked-";

/// The credentials masked in every run, with the hosts approved for each.
pub(crate) const DEFAULT_MASKED: &[(&str, &[&str])] = &[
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

/// Whether `name` may be masked: a variable name (letters, digits, `_`),
/// never one the proxy itself sets.
pub(crate) fn maskable(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && !name.to_ascii_uppercase().ends_with("_PROXY")
}

/// The stand-ins of a run: one per name in `names` that `present` says the
/// environment holds. `names` pairs a variable with its approved hosts.
pub(crate) fn stand_ins(
    names: &[(String, Vec<String>)],
    present: impl Fn(&str) -> bool,
) -> Vec<Masked> {
    names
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

/// Finds a stand-in in bytes that pass, across the chunks they come in.
#[derive(Default)]
pub(crate) struct Scanner {
    tail: Vec<u8>,
    found: Option<Vec<u8>>,
}

impl Scanner {
    /// Reads one more chunk; `true` once a stand-in's prefix was seen.
    pub(crate) fn feed(&mut self, chunk: &[u8]) -> bool {
        if self.found.is_some() {
            return true;
        }
        let mut window = std::mem::take(&mut self.tail);
        window.extend_from_slice(chunk);
        if let Some(at) = find(&window, PREFIX.as_bytes()) {
            self.found = Some(
                window[at..]
                    .iter()
                    .take(PREFIX.len() + 160)
                    .copied()
                    .collect(),
            );
            return true;
        }
        let keep = PREFIX.len().saturating_sub(1).min(window.len());
        self.tail = window[window.len() - keep..].to_vec();
        false
    }

    /// The bytes from the stand-in's prefix on, when one was seen.
    pub(crate) fn found(&self) -> Option<&[u8]> {
        self.found.as_deref()
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// The reason a request carrying a stand-in to `host` is refused: which of
/// the run's credentials it is, and whether `host` is approved for it.
pub(crate) fn refusal(masked: &[Masked], seen: &[u8], host: &str) -> &'static str {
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
    head.lines()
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
