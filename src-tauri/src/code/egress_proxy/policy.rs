//! The run's list and the judgment of one connection. The refusal always
//! wins: a reserved name, an address the proxy never opens, a port outside
//! the two it serves, an address written as one, are refused whatever the
//! list says, the person's additions included.

use std::net::IpAddr;

use super::address;
use super::host::{Pattern, Target};

/// The port a tunnel (`CONNECT`) may open: HTTPS only, since the proxy
/// checks the TLS greeting's name on it.
pub(crate) const TUNNEL_PORT: u16 = 443;
/// The port a plain HTTP request may reach, whose bytes the proxy reads.
pub(crate) const PLAIN_PORT: u16 = 80;

/// Names that never leave the machine's own network, refused before any
/// resolution: the machine itself, the local network's names, the cloud
/// metadata names, and the suffixes reserved for no public use.
const RESERVED_NAMES: &[&str] = &["localhost", "metadata", "instance-data", "wpad"];
const RESERVED_SUFFIXES: &[&str] = &[
    ".localhost",
    ".local",
    ".internal",
    ".home.arpa",
    ".arpa",
    ".lan",
    ".test",
    ".invalid",
    ".example",
    ".onion",
];

/// Why a name is refused before any list is read.
pub(crate) fn reserved_name(name: &str) -> Option<&'static str> {
    if RESERVED_NAMES.contains(&name) || RESERVED_SUFFIXES.iter().any(|s| name.ends_with(s)) {
        return Some("reserved-name");
    }
    // One label: the system's search domains would complete it into a
    // name of the local network.
    if !name.contains('.') {
        return Some("single-label");
    }
    None
}

/// What a run may open: the declared hosts that serve it (wildcards only
/// from there) and the exact names the person added for it.
#[derive(Clone, Debug, Default)]
pub(crate) struct RunList {
    declared: Vec<Pattern>,
    added: Vec<String>,
}

impl RunList {
    /// The list from declared entries, each of which must be a row of
    /// `DECLARED_EGRESS` as written there; `None` when one is not (the run
    /// does not open).
    pub(crate) fn from_declared(entries: &[&str]) -> Option<Self> {
        Self::from_declared_in(entries, crate::egress::DECLARED_EGRESS)
    }

    /// The same against `table`: the tests hand it a declared wildcard,
    /// which the real list does not hold, to show it refused.
    pub(crate) fn from_declared_in(
        entries: &[&str],
        table: &[crate::egress::EgressHost],
    ) -> Option<Self> {
        let mut declared = Vec::new();
        for entry in entries {
            let listed = table.iter().any(|row| row.host == *entry);
            if !listed {
                return None;
            }
            if entry.starts_with("*.") && !PERMITTED_WILDCARDS.contains(entry) {
                return None;
            }
            declared.push(Pattern::declared(entry)?);
        }
        Some(Self {
            declared,
            added: Vec::new(),
        })
    }

    /// Adds a name for this run. Only an exact host name that no refusal
    /// covers: never a wildcard, never an address, never a reserved name.
    pub(crate) fn add(&mut self, raw: &str) -> Result<String, &'static str> {
        if raw.contains('*') {
            return Err("wildcard");
        }
        let name = match super::host::normalize(raw) {
            Some(Target::Name(name)) => name,
            Some(Target::Ip(_)) => return Err("ip-literal"),
            None => return Err("malformed"),
        };
        if let Some(reason) = reserved_name(&name) {
            return Err(reason);
        }
        if !self.added.contains(&name) {
            self.added.push(name.clone());
        }
        Ok(name)
    }

    /// The entries a card shows: declared first, then added.
    pub(crate) fn shown(&self) -> Vec<String> {
        self.declared
            .iter()
            .map(|pattern| match pattern {
                Pattern::Exact(name) => name.clone(),
                Pattern::OneLabelUnder(parent) => format!("*.{parent}"),
            })
            .chain(self.added.iter().cloned())
            .collect()
    }

    /// Judges a target before any resolution: `Ok` with why it is on the
    /// list, or `Err` with why it is refused. The refusals come first.
    pub(crate) fn judge(
        &self,
        target: &Target,
        port: u16,
        tunnel: bool,
    ) -> Result<&'static str, &'static str> {
        let expected = if tunnel { TUNNEL_PORT } else { PLAIN_PORT };
        if port != expected {
            return Err("port");
        }
        match target {
            Target::Ip(ip) => {
                if let Some(reason) = address::refused(*ip) {
                    return Err(reason);
                }
                if self.declared.iter().any(|p| p.matches(target)) {
                    return Ok("declared");
                }
                Err("ip-literal")
            }
            Target::Name(name) => {
                if let Some(reason) = reserved_name(name) {
                    return Err(reason);
                }
                if self.declared.iter().any(|p| p.matches(target)) {
                    Ok("declared")
                } else if self.added.iter().any(|added| added == name) {
                    Ok("added for this run")
                } else {
                    Err("not on the run's list")
                }
            }
        }
    }
}

/// Judges what a name resolved to: every address must pass, or the name is
/// refused whole (a name that answers with one private address among
/// public ones is not trusted with any). Nothing resolved is a refusal.
pub(crate) fn judge_resolved(addresses: &[IpAddr]) -> Result<(), &'static str> {
    if addresses.is_empty() {
        return Err("unresolved");
    }
    for ip in addresses {
        if let Some(reason) = address::refused(*ip) {
            return Err(match reason {
                "loopback" => "resolves to loopback",
                "link-local" => "resolves to link-local",
                "private" => "resolves to a private address",
                "unspecified" => "resolves to 0.0.0.0",
                "ipv4-in-ipv6" => "resolves to an IPv4-in-IPv6 address",
                _ => "resolves to a reserved address",
            });
        }
    }
    Ok(())
}

/// Judges the resolved addresses against this machine's own networks:
/// one of its addresses, or one on the link of an interface, is refused
/// even when its range is public (a home network's global IPv6). Networks
/// that could not be read refuse everything (`None`).
pub(crate) fn judge_local(
    addresses: &[IpAddr],
    networks: Option<&[super::local::Network]>,
) -> Result<(), &'static str> {
    let Some(networks) = networks else {
        return Err("this machine's networks cannot be read");
    };
    if addresses
        .iter()
        .any(|ip| super::local::on_a_local_link(*ip, networks))
    {
        return Err("on this machine's network");
    }
    Ok(())
}

/// The wildcards the declared list may hold, exactly: none. A wildcard
/// opens every name under a parent, and a parent served by a shared front
/// (a CDN) lets a tunnel opened for one customer's name reach another's,
/// which the TLS name check cannot see (ADR-0127). A new one is added here
/// only with the reason it is not a shared front.
pub(crate) const PERMITTED_WILDCARDS: &[&str] = &[];
