//! Trust labels (lot C8.1, idea 10, ADR-0141): where a piece of the run's
//! context came from, set by the app from its SOURCE, never from what it
//! says.
//!
//! - `user`: the person's own words, and only as the app recorded them
//!   itself where the agent does not write (the window's composer, a signed
//!   turn from the phone, the CLI's prompt): [`super::state::PersonWords`].
//!   No piece the runtime delivers is ever `user`, the turns it submits
//!   itself included (a background process's end, an async delegation's
//!   result, `clarify`, whose question the agent wrote): pass 2, D1;
//! - `repo`: what a tool read or wrote in the working folder;
//! - `web`: a search, a page, a connector's content;
//! - `agent`: another agent's words (a delegated child's answer, another
//!   session, a message a parent agent handed a child);
//! - `other`: anything else, a command's output among them (a command may
//!   print what it fetched), and every tool this table does not name.
//!
//! The table is `src/lib/code/trust-sources.json`, read here and by the
//! webview, so the window frames exactly what the judge is told. A label is
//! a function of the tool's name (or of the message's origin) and nothing
//! else: no argument of [`label_of`] holds content, and a test proves that
//! a result claiming to be the person's stays what its tool makes it.

use std::collections::HashMap;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

/// Where a piece of context came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustLabel {
    User,
    Repo,
    Web,
    Agent,
    Other,
}

impl TrustLabel {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Repo => "repo",
            Self::Web => "web",
            Self::Agent => "agent",
            Self::Other => "other",
        }
    }

    /// Only the person's own words are trusted, and even they never grant
    /// anything (the person grants through the window or the phone only,
    /// [`super::authority`]): they say what the task is.
    #[must_use]
    pub fn trusted(self) -> bool {
        self == Self::User
    }

    fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "user" => Self::User,
            "repo" => Self::Repo,
            "web" => Self::Web,
            "agent" => Self::Agent,
            "other" => Self::Other,
            _ => return None,
        })
    }
}

/// The shared table, as written.
const TABLE: &str = include_str!("../../../../src/lib/code/trust-sources.json");

#[derive(Deserialize)]
struct Table {
    exact: HashMap<String, String>,
    prefixes: Vec<(String, String)>,
    default: String,
}

struct Sources {
    exact: HashMap<String, TrustLabel>,
    prefixes: Vec<(String, TrustLabel)>,
    default: TrustLabel,
}

/// The table read once. A table that cannot be read labels everything
/// `other`: the label never becomes more trusted than its source warrants.
static SOURCES: LazyLock<Sources> = LazyLock::new(|| {
    let Ok(table) = serde_json::from_str::<Table>(TABLE) else {
        return Sources {
            exact: HashMap::new(),
            prefixes: Vec::new(),
            default: TrustLabel::Other,
        };
    };
    Sources {
        exact: table
            .exact
            .into_iter()
            .filter_map(|(tool, label)| Some((tool, TrustLabel::parse(&label)?)))
            .collect(),
        prefixes: table
            .prefixes
            .into_iter()
            .filter_map(|(prefix, label)| Some((prefix, TrustLabel::parse(&label)?)))
            .collect(),
        default: TrustLabel::parse(&table.default).unwrap_or(TrustLabel::Other),
    }
});

/// The label of a tool's result, by the tool's name alone.
#[must_use]
pub fn label_of(tool: &str) -> TrustLabel {
    let sources = &*SOURCES;
    if let Some(label) = sources.exact.get(tool) {
        return *label;
    }
    sources
        .prefixes
        .iter()
        .find(|(prefix, _)| tool.starts_with(prefix.as_str()))
        .map_or(sources.default, |(_, label)| *label)
}

/// The label of a turn's message as the runtime delivers it: another
/// agent's for a delegated child (whose "message" its parent wrote),
/// `other` for the run's own session. Never the person's: Hermes submits
/// turns of its own (a background process's notification, an async
/// delegation's result) through the same path a typed message takes, so a
/// delivered turn says nothing of who wrote it. The person's words are the
/// app's own record ([`super::state::PersonWords`]), never this.
#[must_use]
pub fn label_of_message(from_child: bool) -> TrustLabel {
    if from_child {
        TrustLabel::Agent
    } else {
        TrustLabel::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_reads_and_names_each_source() {
        assert_eq!(label_of("read_file"), TrustLabel::Repo);
        assert_eq!(label_of("search_files"), TrustLabel::Repo);
        assert_eq!(label_of("web_search"), TrustLabel::Web);
        assert_eq!(label_of("web_extract"), TrustLabel::Web);
        assert_eq!(label_of("browser_navigate"), TrustLabel::Web);
        assert_eq!(
            label_of("mcp__subrosa_connectors__github_issue"),
            TrustLabel::Web
        );
        assert_eq!(label_of("delegate_task"), TrustLabel::Agent);
        // `clarify`'s result holds the question the agent wrote.
        assert_eq!(label_of("clarify"), TrustLabel::Other);
        // A command's output may be anything it fetched: a doubt.
        assert_eq!(label_of("terminal"), TrustLabel::Other);
        assert_eq!(label_of("execute_code"), TrustLabel::Other);
        assert_eq!(label_of("a_tool_nobody_knows"), TrustLabel::Other);
        assert_eq!(label_of(""), TrustLabel::Other);
        assert_eq!(label_of_message(false), TrustLabel::Other);
        assert_eq!(label_of_message(true), TrustLabel::Agent);
    }

    #[test]
    fn only_the_person_is_trusted() {
        for label in [
            TrustLabel::Repo,
            TrustLabel::Web,
            TrustLabel::Agent,
            TrustLabel::Other,
        ] {
            assert!(!label.trusted(), "{label:?}");
        }
        assert!(TrustLabel::User.trusted());
    }

    #[test]
    fn a_name_that_looks_like_a_source_is_not_one() {
        // Exact names and prefixes, never a substring: a tool that merely
        // contains "read_file" or "web" is other.
        assert_eq!(label_of("read_file_from_user"), TrustLabel::Other);
        assert_eq!(label_of("my_web_search"), TrustLabel::Other);
        assert_eq!(label_of("user"), TrustLabel::Other);
    }

    /// Pass 2, D1: no tool, no delivered turn, is ever the person's.
    #[test]
    fn nothing_the_runtime_delivers_is_the_persons() {
        let sources = &*SOURCES;
        assert_ne!(sources.default, TrustLabel::User);
        for (tool, label) in &sources.exact {
            assert_ne!(*label, TrustLabel::User, "{tool}");
        }
        for (prefix, label) in &sources.prefixes {
            assert_ne!(*label, TrustLabel::User, "{prefix}");
        }
        for child in [false, true] {
            assert_ne!(label_of_message(child), TrustLabel::User);
        }
    }
}
