//! Code runs (fork, ADR-0123, ADR-0124).
//!
//! - [`event`]: the neutral contract every engine's run is reported in.
//! - [`hermes_adapter`]: Hermes gateway frames to that contract.
//! - `cli` (desktop): `subrosa-code run`, a run without a window, its events
//!   written as JSON lines (docs/code-cli.md).
//! - `timeline` (desktop): every step of a run, observed in a shadow git
//!   store and attributed to the call (or the person) that made it.
//! - `service` (desktop): the loopback endpoint the runtime's `subrosa_code`
//!   plugin reports each call's beginning and end to.
//! - `runs` (desktop): the `code_runs` and `code_run_steps` rows.
//! - `commands` (desktop): the timeline's Tauri commands.

pub mod event;
pub mod hermes_adapter;

#[cfg(desktop)]
pub mod cli;
#[cfg(desktop)]
pub mod commands;
#[cfg(desktop)]
pub mod plugin;
#[cfg(desktop)]
pub mod runs;
#[cfg(desktop)]
pub mod service;
#[cfg(desktop)]
pub mod timeline;
