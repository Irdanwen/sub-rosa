//! What a trusted folder brings to the agent, put to work (lots C3.3 and
//! C3.4, ADR-0126 addendum "the project's hooks, commands and agents").
//!
//! - [`hooks`]: the five hook events of `.claude/settings.json`, planned
//!   and judged here, run by the `subrosa_code` plugin inside the jailed
//!   runtime.
//!
//! Every consumer reads a folder's files through `code::trust::granted`,
//! from the bytes the trust's fingerprint hashed: nothing of a folder the
//! person has not trusted, as it is now, is read, let alone run.

pub mod hooks;

#[cfg(test)]
mod hooks_tests;
#[cfg(test)]
mod plugin_tests;
