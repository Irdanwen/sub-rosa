//! The team (plan section 8, palier P7): a mode of a code run where a lead,
//! a builder and checks share a mandate the council issued. The app
//! orchestrates; no model chooses who acts next.
//!
//! Here, lots C7.1 and C7.2:
//! - [`roles`]: the roles and the two compositions, as data
//!   (`roles.json`), validated whole;
//! - [`pins`]: the person's model per seat, refused when it breaks a family
//!   constraint;
//! - [`guard`]: each session's role, applied by the code service at every
//!   `pre_tool_call`, read where the agent cannot write;
//! - [`cards`]: the task cards made from a mandate (migration 087), the
//!   request word for word, the log appended to only;
//! - [`orchestrator`]: the loop of the seven phases on durable rows, the
//!   budget by role and the restart (lot C7.5);
//! - [`commands`]: the desktop's commands.
//!
//! Why `code::` and not `council::`: a team is a mode of a code run, its
//! roles are judged by the code service's `/rules/decide`, and the council
//! stays what ADR-0034 made it (it is reused, never doubled: its families,
//! its mandate rows, its seats). Desktop only: there is no runtime on the
//! phone, which will see the team's queue through the run's sealed mirror
//! (lot C7.6, ADR-0130), never through these commands.

pub mod cards;
pub mod commands;
pub mod guard;
pub mod orchestrator;
pub mod parallel;
pub mod pins;
pub mod roles;

#[cfg(test)]
mod plugin_tests;
