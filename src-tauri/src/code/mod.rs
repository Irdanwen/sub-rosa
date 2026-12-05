//! Code runs (fork, ADR-0123, ADR-0124).
//!
//! - [`event`]: the neutral contract every engine's run is reported in.
//! - [`hermes_adapter`]: Hermes gateway frames to that contract.
//! - [`mirror`]: what the other devices of the account see of a run, its
//!   state and a bounded digest of its steps, synchronised sealed (lot C6.1,
//!   ADR-0130). Shared: the phone reads it, the desktop writes it.
//! - [`approvals`]: an approval answered from the phone, bound to the
//!   run, the call, the hash of its arguments, a nonce and an expiry, and
//!   signed by the phone's approval key (lot C6.2, ADR-0130 addendum). The
//!   phone lists and signs; the desktop (`approvals::desk`) checks against
//!   its own record and hands the choice to the runtime.
//! - `cli` (desktop): `subrosa-code run`, a run without a window, its events
//!   written as JSON lines (docs/code-cli.md).
//! - `timeline` (desktop): every step of a run, observed in a shadow git
//!   store and attributed to the call (or the person) that made it.
//! - `service` (desktop): the loopback endpoint the runtime's `subrosa_code`
//!   plugin reports each call's beginning and end to.
//! - `confined` (desktop): writes inside a folder the agent can also write,
//!   through descriptors, never carried out of it by a link.
//! - `structure` (desktop): the code service's tree-sitter side, the edit
//!   veto's parse and the `subrosa_code` MCP server's structural search,
//!   rewrite and definitions (ADR-0125 addendum).
//! - `repo_git` (desktop): git on the person's repository, running nothing
//!   it configures.
//! - `runs` (desktop): the `code_runs` and `code_run_steps` rows.
//! - `commands` (desktop): the timeline's Tauri commands.
//! - `toolchain` (desktop): language servers and build toolchains under the
//!   write jail, for the app's runtime and the CLI's (ADR-0125).
//! - `prompts` (desktop): what the agent is told about a code task, by model
//!   family, for the app's Code mode and the CLI alike.
//! - `guard` (desktop): the run's guards (C1.6): a repeated call refused,
//!   the run budget's wrap-up, and where a too long output was kept.
//! - `rules` (desktop): what a call may do without asking, by tool and
//!   pattern, a shell command judged command by command (lot C3.1,
//!   ADR-0126).
//! - `trust` (desktop): what a folder brings that can run or steer the
//!   agent, listed without running anything, and the person's trust in it,
//!   tied to a fingerprint of that content (lot C3.2, ADR-0126 addendum).
//! - `ext` (desktop): what a trusted folder brings, put to work: its hooks
//!   (lot C3.4), commands, agents and references (lot C3.3), each read
//!   through `trust::granted`.
//! - `checks` (desktop): the tests, lints and formatters a working folder
//!   declares, detected for the `subrosa_checks` MCP server and the
//!   formatter the plugin runs after an edit (lots C1.3 and C1.5).
//! - `git_panel` (desktop): the git panel (lots C5.1 and C5.2): status,
//!   staging, a commit the person clicks for, branches, the stash, and
//!   pull requests through the GitHub connector.
//! - `anthropic_passthrough` (desktop): the loopback `/v1/messages` route
//!   an external engine's model requests go through, relayed to Carpe Diem
//!   with the person's key, counted against the run budget (lot C4.2,
//!   ADR-0128).
//! - `acp` (desktop): the ACP client that drives an external engine,
//!   Claude Code first, under the jail and through the passthrough (lot
//!   C4.3, ADR-0128 addendum).
//! - `egress_proxy` (desktop): a run's own proxy on the loopback, the one
//!   way out of its jail, opening only the run's list of hosts (lot C4.1,
//!   ADR-0127).
//! - `auto` (desktop): the auto mode's judge and the injection firewall:
//!   trust labels by source, who may grant, the judge in a TEE answering
//!   what the rules leave to the person (lot C8.1, ADR-0141).
//! - `provenance` (desktop): the run's journal appended to only, chained
//!   by hash and signed by this device's key, exported as a git note and
//!   verified offline (lot C8.2, ADR-0131).
//! - `router` (desktop): the written rules that choose a model per step, never
//!   below the run's privacy, and the `ask_oracle` tool, advice counted to
//!   the run's budget (lot C8.6, ADR-0149).
//! - `bundle` (desktop): a finished run as one encrypted file, replayed or
//!   resumed on another machine (lot C8.8, ADR-0143).
//! - `learned` (desktop): rules distilled from the person's review, proposed
//!   and never applied in silence (lot C8.5, ADR-0145).
//! - `meeting` (desktop): a meeting note's spec, proposed by a model and
//!   accepted by the person, starting a run in Plan whose pull request
//!   cites the note (lot C8.4, ADR-0146).
//! - `studio` (desktop): an icon or an image a run asks the Studio for,
//!   quoted, made on the person's Generate and written as changes to
//!   review (lot C8.9, ADR-0148).
//! - `team` (desktop): the team's roles as data, applied per session at
//!   every `pre_tool_call`, and the task cards made from a council mandate
//!   (lots C7.1 and C7.2, migration 087).

pub mod approvals;
pub mod event;
pub mod hermes_adapter;
pub mod mirror;
pub mod phone;

#[cfg(desktop)]
pub mod acp;
#[cfg(desktop)]
pub mod anthropic_passthrough;
#[cfg(desktop)]
pub mod auto;
#[cfg(desktop)]
pub mod bundle;
#[cfg(desktop)]
pub mod checks;
#[cfg(desktop)]
pub mod cli;
#[cfg(desktop)]
pub mod commands;
#[cfg(desktop)]
pub mod confined;
#[cfg(desktop)]
pub mod egress_proxy;
#[cfg(desktop)]
pub mod ext;
#[cfg(desktop)]
pub mod git_env;
#[cfg(desktop)]
pub mod git_names;
#[cfg(desktop)]
pub mod git_panel;
#[cfg(desktop)]
pub mod guard;
#[cfg(desktop)]
pub mod learned;
#[cfg(desktop)]
pub mod meeting;
#[cfg(desktop)]
pub mod plugin;
#[cfg(desktop)]
pub mod prompts;
#[cfg(desktop)]
pub mod provenance;
#[cfg(desktop)]
pub mod repo_git;
#[cfg(desktop)]
pub mod router;
#[cfg(desktop)]
pub mod rules;
#[cfg(desktop)]
pub mod runs;
/// Python over the runtime's code in a test, homed in temporary folders
/// only (H1 of the second audit of C8.3).
#[cfg(all(test, unix))]
pub(crate) mod test_runtime_python;
// Unix only: the service's queue, lock and secret store are Unix's (a
// Windows build of the CLI has no `serve`).
#[cfg(all(desktop, unix))]
pub mod server;
#[cfg(desktop)]
pub mod service;
#[cfg(desktop)]
pub mod structure;
#[cfg(desktop)]
pub mod studio;
#[cfg(desktop)]
pub mod surface;
#[cfg(desktop)]
pub mod team;
pub mod text_fold;
#[cfg(desktop)]
pub mod timeline;
#[cfg(desktop)]
pub mod toolchain;
#[cfg(desktop)]
pub mod trust;
#[cfg(desktop)]
pub mod wiki;

/// What the code surface forgets of a desktop chat the person deleted: the
/// secret files it was allowed, and, for the learned rules, that its runs
/// are gone (the rules stay as the person answered them, ADR-0145).
#[cfg(desktop)]
pub async fn forget_deleted_chat(app: &tauri::AppHandle, session_id: &str) {
    rules::secret_sessions::forget(&[session_id]);
    learned::commands::chat_deleted(app, session_id).await;
}
