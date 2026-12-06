//! The run's network in its Seatbelt profile (ADR-0127).
//!
//! Written at the very end of the profile, after every authorization the
//! rest of it gives (`(allow default)` first among them): in SBPL the last
//! rule that matches wins, so nothing written before can reopen what this
//! closes. It refuses every outbound IP connection, the machine's own
//! included, and the system's name resolver, then allows again the run's loopback ports alone: its proxy,
//! the passthrough when its engine uses one, and the app's own ports the
//! runtime already had (its provider proxy, its dashboard, the code
//! service). Measured on macOS 26 under `sandbox-exec`: a refusal that
//! tries to spare the loopback (`require-not`) refuses it too, so the
//! loopback grant has to come after the refusal; `(remote ip "*:*")`
//! covers IPv4 and IPv6, a mapped address (`::ffff:127.0.0.1`) included.

/// What the section opens with: the refusal of everything.
#[cfg(any(target_os = "macos", test))]
pub(crate) const REFUSE_ALL: &str = "(deny network-outbound (remote ip \"*:*\"))";

/// Name resolution closed too: a jailed program could otherwise carry
/// bytes out in the names it asks the system's resolver for (DNS). The
/// proxy resolves outside the jail; `localhost` still resolves from the
/// hosts file. Measured on macOS 26: a public name then fails at once
/// (`EAI_NONAME`), `localhost` and addresses still resolve.
#[cfg(any(target_os = "macos", test))]
pub(crate) const REFUSE_RESOLVER: &str =
    "(deny network-outbound (remote unix-socket (path-literal \"/private/var/run/mDNSResponder\")))";

/// The section: everything refused, then the run's loopback ports.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn network_section(loopback_ports: &[u16]) -> String {
    let mut ports = loopback_ports.to_vec();
    ports.sort_unstable();
    ports.dedup();
    let mut out = String::from(
        "\n;; The run's network (lot C4.1, ADR-0127): its egress proxy, nothing else\n;; outside the machine. Last on purpose: the last matching rule wins.\n",
    );
    out.push_str(REFUSE_ALL);
    out.push('\n');
    out.push_str(REFUSE_RESOLVER);
    out.push('\n');
    if !ports.is_empty() {
        out.push_str("(allow network-outbound\n");
        for port in ports {
            out.push_str(&format!("  (remote ip \"localhost:{port}\")\n"));
        }
        out.push_str(")\n");
    }
    out
}

/// Whether `profile` ends on the run's network: the refusal of everything
/// after every other rule that allows anything, followed only by grants of
/// the loopback ports in `ports`. What the order test asserts.
#[cfg(test)]
pub(crate) fn ends_on_the_runs_network(profile: &str, ports: &[u16]) -> bool {
    let Some(at) = profile.rfind(REFUSE_ALL) else {
        return false;
    };
    let (before, after) = profile.split_at(at);
    let after = &after[REFUSE_ALL.len()..];
    // Before it, at least the broad allow the profile starts from.
    if !before.contains("(allow default)") {
        return false;
    }
    // After it: comments, the grant's own parentheses, and loopback ports
    // of the run. No other rule.
    let mut open = false;
    let mut granted = Vec::new();
    for line in after.lines().map(str::trim) {
        if line.is_empty() || line.starts_with(";;") || line == REFUSE_RESOLVER {
            continue;
        }
        if line == "(allow network-outbound" && !open {
            open = true;
            continue;
        }
        if line == ")" && open {
            open = false;
            continue;
        }
        let port = line
            .strip_prefix("(remote ip \"localhost:")
            .and_then(|rest| rest.strip_suffix("\")"))
            .and_then(|port| port.parse::<u16>().ok());
        match port {
            Some(port) if open && ports.contains(&port) => granted.push(port),
            _ => return false,
        }
    }
    // Every port of the run is granted again after the refusal.
    !open && ports.iter().all(|port| granted.contains(port)) && after.contains(REFUSE_RESOLVER)
}
