//! What a trusted folder brings to the agent, put to work (lots C3.3 and
//! C3.4, ADR-0126 addendum "the project's hooks, commands and agents").
//!
//! - [`hooks`]: the five hook events of `.claude/settings.json`, planned
//!   and judged here, run by the `subrosa_code` plugin inside the jailed
//!   runtime (lot C3.4).
//! - [`commands`]: the project's commands (`commands/*.md`), expanded here;
//!   their `` !`cmd` `` set aside and run by the plugin in the jail when
//!   the prompt's turn begins (lot C3.3).
//! - [`agents`]: the delegation profiles, `explore` shipped with the app
//!   and a trusted folder's `agents/*.md` (lot C3.3).
//! - [`references`]: other repositories cited `@alias/file` (lot C3.3).
//!
//! Every consumer reads a folder's files through `code::trust::granted`,
//! from the bytes the trust's fingerprint hashed: nothing of a folder the
//! person has not trusted, as it is now, is read, let alone run.

pub mod agents;
pub mod commands;
pub mod front;
pub mod hooks;
pub mod references;
pub mod tauri_commands;

#[cfg(test)]
mod audit_tests;
#[cfg(test)]
mod commands_tests;
#[cfg(test)]
mod hooks_tests;
#[cfg(test)]
mod plugin_tests;
