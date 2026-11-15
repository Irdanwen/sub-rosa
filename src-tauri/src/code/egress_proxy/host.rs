//! A destination as the proxy compares it: a name in its one ASCII form, or
//! an address. Every comparison in the proxy is made on what this module
//! returns, never on what the client typed.

use std::net::IpAddr;

/// What a request names, normalized.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    /// A host name: lower case, no final dot, international names in their
    /// ASCII form (punycode).
    Name(String),
    /// An address written as one (`1.2.3.4`, `[::1]`, and every form the
    /// URL standard reads as an address: `127.1`, `0x7f.0.0.1`,
    /// `2130706433`).
    Ip(IpAddr),
}

impl Target {
    /// The form a ledger row and a card show.
    pub(crate) fn shown(&self) -> String {
        match self {
            Self::Name(name) => name.clone(),
            Self::Ip(IpAddr::V4(ip)) => ip.to_string(),
            Self::Ip(IpAddr::V6(ip)) => format!("[{ip}]"),
        }
    }
}

/// The longest host name DNS carries.
const MAX_NAME: usize = 253;

/// Reads `raw` (a host, without its port) the way the URL standard does:
/// case folded, an international name turned into punycode, a number read
/// as an address in any of its forms. `None` for anything that is not one
/// host: empty, a space, a `/`, a `@`, a percent sign, a label over 63
/// bytes, a name over 253, an empty label (`a..b`).
pub(crate) fn normalize(raw: &str) -> Option<Target> {
    let raw = raw.trim();
    if raw.is_empty()
        || raw
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '/' | '@' | '%' | '\\'))
    {
        return None;
    }
    let parsed = url::Host::parse(raw).ok()?;
    match parsed {
        url::Host::Ipv4(ip) => Some(Target::Ip(IpAddr::V4(ip))),
        url::Host::Ipv6(ip) => Some(Target::Ip(IpAddr::V6(ip))),
        url::Host::Domain(name) => {
            // One final dot is the same name; two are not a name.
            let name = name.strip_suffix('.').unwrap_or(&name).to_ascii_lowercase();
            if name.is_empty() || name.len() > MAX_NAME {
                return None;
            }
            let labels_ok = name.split('.').all(|label| {
                !label.is_empty()
                    && label.len() <= 63
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                    && !label.starts_with('-')
                    && !label.ends_with('-')
            });
            labels_ok.then_some(Target::Name(name))
        }
    }
}

/// Splits a `CONNECT` target (`host:port`, `[v6]:port`) into its host and
/// port. `None` when the port is missing, not a number, or 0.
pub(crate) fn split_authority(authority: &str) -> Option<(&str, u16)> {
    let (host, port) = if let Some(rest) = authority.strip_prefix('[') {
        let (inside, after) = rest.split_once(']')?;
        let port = after.strip_prefix(':')?;
        (&authority[..inside.len() + 2], port)
    } else {
        let (host, port) = authority.rsplit_once(':')?;
        if host.contains(':') {
            return None;
        }
        (host, port)
    };
    if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) || port.len() > 5 {
        return None;
    }
    let port: u16 = port.parse().ok()?;
    (port != 0).then_some((host, port))
}

/// One entry of a run's list: an exact name, or a wildcard for exactly one
/// label more (`*.example.com` is `a.example.com`, never `example.com` nor
/// `a.b.example.com`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Pattern {
    Exact(String),
    OneLabelUnder(String),
}

impl Pattern {
    /// Reads a declared entry. A wildcard is read only here, from the
    /// declared list: what a person adds for a run is an exact name.
    pub(crate) fn declared(entry: &str) -> Option<Self> {
        if let Some(parent) = entry.strip_prefix("*.") {
            match normalize(parent)? {
                // A parent of one label (`*.com`) would open a whole domain.
                Target::Name(parent) if parent.contains('.') => Some(Self::OneLabelUnder(parent)),
                _ => None,
            }
        } else {
            match normalize(entry)? {
                Target::Name(name) => Some(Self::Exact(name)),
                // An address in the declared list is matched as an address.
                Target::Ip(ip) => Some(Self::Exact(Target::Ip(ip).shown())),
            }
        }
    }

    /// Whether `target` is this entry, compared exactly.
    pub(crate) fn matches(&self, target: &Target) -> bool {
        let shown = target.shown();
        match self {
            Self::Exact(name) => *name == shown,
            Self::OneLabelUnder(parent) => match target {
                Target::Name(name) => name
                    .strip_suffix(parent.as_str())
                    .and_then(|head| head.strip_suffix('.'))
                    .is_some_and(|label| !label.is_empty() && !label.contains('.')),
                Target::Ip(_) => false,
            },
        }
    }
}
