//! Every host this binary can reach, and why.
//!
//! "Your prompts do not go anywhere else" was an argument about architecture:
//! true, and unmeasured. This is the list that makes it checkable, and it has
//! exactly one copy on purpose. `tests/egress.rs` asserts that no host appears
//! in the source without appearing here, and the Privacy screen in Settings
//! renders the same rows — so a destination that is not in this list is one the
//! build refuses AND one the user would never have been shown.
//!
//! The Carpe Diem base is deliberately not a row. The user types it in
//! Settings, so it is theirs rather than ours; the screen reads it live and
//! shows it first. `validate_base_url` is what bounds it (https for anything
//! that is not loopback), and the local backend is the only thing that ever
//! receives a prompt.

use serde::Serialize;

/// Whether the app contacts a host on its own, or only because the user asked.
///
/// This is the distinction a person actually cares about, and the reason the
/// screen is worth having at all: a flat list of hosts would answer a question
/// nobody asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Reach {
    /// Contacted as part of running normally.
    Always,
    /// Contacted only after the user clicks something, pastes a link, or
    /// enters a key of their own.
    WhenAsked,
}

/// One declared destination.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EgressHost {
    pub host: &'static str,
    pub reach: Reach,
    /// Plain language, addressed to the reader of the settings screen.
    pub reason: &'static str,
}

const fn host(host: &'static str, reach: Reach, reason: &'static str) -> EgressHost {
    EgressHost {
        host,
        reach,
        reason,
    }
}

/// The whole list. Ordered as the screen reads it: what happens without you,
/// then what happens because of you.
pub const DECLARED_EGRESS: &[EgressHost] = &[
    // Also where the code service listens for the agent runtime's plugin
    // (ADR-0124, `code::service`), bound to loopback only.
    host(
        "127.0.0.1",
        Reach::Always,
        "The local backend on your own machine. Your notes, transcripts and recordings go here and stop here.",
    ),
    host(
        "carpe-diem.xyz",
        Reach::Always,
        "The default address for your requests to a model. You can change it in Connection.",
    ),
    host(
        "api.venice.ai",
        Reach::Always,
        "The public list of models, read to show you their names and prices. Your key is not sent.",
    ),
    host(
        "raw.githubusercontent.com",
        Reach::Always,
        "The update manifest, checked against a signing key built into the app.",
    ),
    host(
        "github.com",
        Reach::Always,
        "The agent runtime, downloaded once and checked against a known fingerprint, and GitHub's sign-in when you connect GitHub.",
    ),
    host(
        "objects.githubusercontent.com",
        Reach::Always,
        "Where a download from github.com actually fetches the file.",
    ),
    host(
        "astral.sh",
        Reach::Always,
        "The Python launcher the agent needs on Windows, downloaded once and checked against a known fingerprint.",
    ),
    host(
        "subrosa.furetier.com",
        Reach::WhenAsked,
        "Your optional Sub Rosa account and encrypted sync, only after you choose to connect your devices.",
    ),
    host(
        "api.github.com",
        Reach::WhenAsked,
        "Filing a report, with your own account, when you send one.",
    ),
    host(
        "places.googleapis.com",
        Reach::WhenAsked,
        "Details for a place, only once you have entered a Google Places key of your own.",
    ),
    host(
        "tile.openstreetmap.org",
        Reach::WhenAsked,
        "The map behind a place card.",
    ),
    host(
        "t.me",
        Reach::WhenAsked,
        "The community link, opened in your browser when you click it.",
    ),
    // The agent browser (ADR-0094) has no fixed destination: it goes where
    // the person's task needs, and the bound is the allow list they keep in
    // Settings › Agent. Each page it opens is a row in the egress ledger.
    host(
        "sites you allow",
        Reach::WhenAsked,
        "The agent browser, only on the sites you allow when it asks or in Settings, in a profile of its own in your Chromium browser.",
    ),
    // Connectors (ADR-0092): contacted only once you add one and sign in.
    // The catalog's servers, each read on its vendor's documentation.
    host(
        "mcp.notion.com",
        Reach::WhenAsked,
        "Notion, when you connect it: the assistant searches and edits the pages you allow.",
    ),
    host(
        "mcp.linear.app",
        Reach::WhenAsked,
        "Linear, when you connect it: the assistant reads and updates your issues.",
    ),
    host(
        "mcp.sentry.dev",
        Reach::WhenAsked,
        "Sentry, when you connect it: the assistant looks into your errors and releases.",
    ),
    host(
        "mcp.stripe.com",
        Reach::WhenAsked,
        "Stripe, when you connect it: the assistant looks up customers, payments and invoices.",
    ),
    host(
        "mcp.zapier.com",
        Reach::WhenAsked,
        "Zapier, when you connect it: the assistant runs the actions you set up there.",
    ),
    host(
        "mcp.squareup.com",
        Reach::WhenAsked,
        "Square, when you connect it: the assistant looks up orders and payments.",
    ),
    host(
        "mcp.intercom.com",
        Reach::WhenAsked,
        "Intercom, when you connect it: the assistant searches conversations and contacts.",
    ),
    host(
        "mcp.monday.com",
        Reach::WhenAsked,
        "monday.com, when you connect it: the assistant reads and updates your boards.",
    ),
    host(
        "mcp.webflow.com",
        Reach::WhenAsked,
        "Webflow, when you connect it: the assistant reads and edits your sites.",
    ),
    host(
        "huggingface.co",
        Reach::WhenAsked,
        "Hugging Face, when you connect it: the assistant searches models, datasets and papers.",
    ),
    host(
        "docs.mcp.cloudflare.com",
        Reach::WhenAsked,
        "Cloudflare's documentation, when you connect it. No account is used.",
    ),
    host(
        "api.githubcopilot.com",
        Reach::WhenAsked,
        "GitHub's own MCP server, when you connect GitHub: the assistant reads and updates the repositories you allow.",
    ),
    host(
        "accounts.google.com",
        Reach::WhenAsked,
        "Google's sign-in page, opened in your browser when you connect Google.",
    ),
    host(
        "oauth2.googleapis.com",
        Reach::WhenAsked,
        "Google's token service, when you connect Google or the app renews that access.",
    ),
    host(
        "www.googleapis.com",
        Reach::WhenAsked,
        "Google Calendar and Drive, when you connect Google and ask about them.",
    ),
    host(
        "people.googleapis.com",
        Reach::WhenAsked,
        "Google Contacts, when you connect Google and ask about a contact.",
    ),
    host(
        "gmail.googleapis.com",
        Reach::WhenAsked,
        "Gmail, only once Google's security review is passed and you connect it.",
    ),
    host(
        "login.microsoftonline.com",
        Reach::WhenAsked,
        "Microsoft's sign-in and token service, when you connect Microsoft.",
    ),
    host(
        "graph.microsoft.com",
        Reach::WhenAsked,
        "Outlook calendar and mail and OneDrive, when you connect Microsoft and ask about them.",
    ),
    host(
        "sharepoint.com",
        Reach::WhenAsked,
        "OneDrive file downloads, from the address Microsoft gives for a file you asked to read (its subdomains).",
    ),
];

/// The declared destinations, for the Privacy screen.
///
/// A command rather than a bundled constant in the frontend, so there is one
/// list and the test that guards it guards the same rows the user reads.
#[tauri::command]
pub fn declared_egress() -> Vec<EgressHost> {
    DECLARED_EGRESS.to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_readable_and_has_no_duplicates() {
        let mut hosts: Vec<&str> = DECLARED_EGRESS.iter().map(|entry| entry.host).collect();
        let before = hosts.len();
        hosts.sort_unstable();
        hosts.dedup();
        assert_eq!(before, hosts.len(), "a host is declared twice");

        for entry in DECLARED_EGRESS {
            assert!(!entry.host.is_empty());
            assert!(
                entry.reason.len() > 25,
                "{} needs a reason a person can read, not a label",
                entry.host
            );
            assert!(
                entry.reason.ends_with('.'),
                "{} reads on a settings screen, so it is a sentence",
                entry.host
            );
        }
    }

    #[test]
    fn both_kinds_of_reach_are_represented() {
        // A list that was all "Always" would be hiding the distinction it
        // exists to show.
        assert!(DECLARED_EGRESS
            .iter()
            .any(|entry| entry.reach == Reach::Always));
        assert!(DECLARED_EGRESS
            .iter()
            .any(|entry| entry.reach == Reach::WhenAsked));
    }

    #[test]
    fn the_loopback_row_comes_first() {
        // The answer to "where does my data go" is the first line, not the
        // eleventh.
        assert_eq!(DECLARED_EGRESS[0].host, "127.0.0.1");
    }
}
