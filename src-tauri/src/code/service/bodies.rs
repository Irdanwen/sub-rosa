//! The bodies the code service's routes read (`/hooks/*`, `/guard/*`).
//! Moved out of `mod.rs` as is.

use serde::Deserialize;

#[derive(Deserialize)]
pub(super) struct Begin {
    pub(super) session_id: String,
    #[serde(default)]
    pub(super) lineage: Vec<String>,
    pub(super) tool_call_id: String,
    pub(super) tool_name: String,
    #[serde(default)]
    pub(super) args_digest: Option<String>,
    #[serde(default)]
    pub(super) paths: Vec<String>,
    #[serde(default)]
    pub(super) strategy: Option<String>,
    #[serde(default)]
    pub(super) runtime_pid: Option<u32>,
    /// For a `structural_rewrite_apply` call, the id of the preview it
    /// applies: its step is opened for that rewrite only.
    #[serde(default)]
    pub(super) rewrite_id: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct TurnEnd {
    pub(super) session_id: String,
    #[serde(default)]
    pub(super) lineage: Vec<String>,
    /// The turn's user message and its final reply, bounded by the plugin:
    /// read only when a phone instruction holds the run (lot C6.3), as the
    /// intent it states. Never kept otherwise.
    #[serde(default)]
    pub(super) user_message: Option<String>,
    #[serde(default)]
    pub(super) reply: Option<String>,
}

/// Who a guard's question comes from (every `/guard/*` body names it).
#[derive(Deserialize)]
pub(super) struct Asker {
    pub(super) session_id: String,
    #[serde(default)]
    pub(super) lineage: Vec<String>,
}

#[derive(Deserialize)]
pub(super) struct Background {
    #[serde(default)]
    pub(super) process_id: Option<String>,
    #[serde(default)]
    pub(super) pid: Option<u32>,
}

#[derive(Deserialize)]
pub(super) struct End {
    pub(super) session_id: String,
    #[serde(default)]
    pub(super) lineage: Vec<String>,
    pub(super) tool_call_id: String,
    #[serde(default)]
    pub(super) tool_name: Option<String>,
    #[serde(default)]
    pub(super) background: Option<Background>,
}
