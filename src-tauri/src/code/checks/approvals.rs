//! A confirmed check or project formatter, kept across runtime starts
//! (ADR-0125 addendum).
//!
//! "Allow always" on a check lands in the runtime's own allowlist, the
//! `command_allowlist` of its `config.yaml`, as `plugin_rule:subrosa_checks:
//! <fingerprint>` (`plugin_rule:subrosa_format:` for a formatter). The app
//! rewrites that file at every runtime start; it keeps those entries, and
//! only those, from the file it replaces. Everything else in the old file is
//! dropped as before.
//!
//! The file is in the runtime's home, which a run can write: an entry a run
//! planted there is kept like one the person gave. It allows nothing the
//! run cannot do through its terminal (a check is a command the run could
//! type); P3 (the project's rules and trust) moves the confirmation to a
//! store the app owns.

use std::path::Path;

/// The runtime's pattern keys the app keeps.
pub const KEPT_PREFIXES: &[&str] = &["plugin_rule:subrosa_checks:", "plugin_rule:subrosa_format:"];
/// The most entries carried over.
const MAX_KEPT: usize = 256;

/// The confirmations in an old `config.yaml`: the `command_allowlist`
/// entries with a kept prefix and a fingerprint of 16 hex digits, in order,
/// each once. Block lists (indented or not, as the runtime writes them) and
/// a flow list on the key's line are read.
#[must_use]
pub fn kept_confirmations(config: &str) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    let mut push = |raw: &str| {
        let entry = raw.trim().trim_matches(|c| c == '"' || c == '\'');
        if kept.len() < MAX_KEPT && is_kept(entry) && !kept.iter().any(|known| known == entry) {
            kept.push(entry.to_string());
        }
    };
    let mut lines = config.lines().peekable();
    while let Some(line) = lines.next() {
        let Some(rest) = line.strip_prefix("command_allowlist:") else {
            continue;
        };
        let rest = rest.trim();
        if let Some(flow) = rest.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            flow.split(',').for_each(&mut push);
            continue;
        }
        while let Some(next) = lines.peek() {
            let trimmed = next.trim_start();
            if let Some(item) = trimmed.strip_prefix("- ") {
                push(item);
                lines.next();
            } else if trimmed.is_empty() || next.starts_with(' ') && trimmed.starts_with('#') {
                lines.next();
            } else {
                break;
            }
        }
    }
    kept
}

fn is_kept(entry: &str) -> bool {
    KEPT_PREFIXES.iter().any(|prefix| {
        entry.strip_prefix(prefix).is_some_and(|fingerprint| {
            fingerprint.len() == 16 && fingerprint.chars().all(|c| c.is_ascii_hexdigit())
        })
    })
}

/// The `command_allowlist:` block for `entries`, or nothing.
#[must_use]
pub fn allowlist_block(entries: &[String]) -> String {
    if entries.is_empty() {
        return String::new();
    }
    let mut block = String::from("command_allowlist:\n");
    for entry in entries {
        block.push_str(&format!("  - \"{entry}\"\n"));
    }
    block
}

/// What the app appends to the `config.yaml` it writes, after the plugins:
/// the language servers (ADR-0125) and the confirmations kept from the file
/// it replaces.
#[must_use]
pub fn config_tail(hermes_home: &Path) -> String {
    let kept = kept_block(hermes_home);
    crate::code::toolchain::lsp_config_block(hermes_home) + &kept
}

/// The `command_allowlist:` block of the confirmations in the home's
/// current `config.yaml` (read before it is replaced).
#[must_use]
pub fn kept_block(hermes_home: &Path) -> String {
    let old = std::fs::read_to_string(hermes_home.join("config.yaml")).unwrap_or_default();
    allowlist_block(&kept_confirmations(&old))
}
