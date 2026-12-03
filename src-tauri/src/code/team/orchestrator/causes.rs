//! Why a team's turn did not start, in a sentence the catalog knows (lot
//! C7.6, pass 4, B2 and B4).
//!
//! A turn refused before its run began, or whose run failed before any
//! completion, says why in the words of whatever refused it: a path, a
//! process number, a runtime's own error. Those words are English and, built
//! with `format!`, are in no catalog. The surface needs two things from
//! them, and this module reads both:
//!
//! - whether waiting can change anything. A data folder that lies where the
//!   agent can write is refused again every time, and a team that tries it
//!   every minute forever is not waiting for anything ([`Cause::permanent`]);
//! - a sentence a person reads in their own language. The few causes the app
//!   knows are said by a literal sentence that `pnpm i18n:extract` finds and
//!   the six catalogs carry; any other keeps what the refusal said, as sent.
//!
//! The reading is closed on the cautious side: a reason it does not know is
//! never permanent, so a turn is never given up on a guess.

use crate::domain::types::AppError;

/// A turn that was refused for a reason that does not pass is tried this many
/// times, and then the loop stops and says why: nothing was billed, but it
/// is not waiting for anything either.
pub const MAX_REFUSED_TRIES: u64 = 3;

/// What a reason that did not start a turn means for the loop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cause {
    /// Waiting will not change it: the same refusal comes back every time.
    pub permanent: bool,
    /// The sentence the surface says (a catalog sentence when the cause is
    /// known, what the refusal said otherwise).
    pub why: String,
}

/// Reads what a refusal said.
#[must_use]
pub fn of(said: &str) -> Cause {
    let known = if said.contains("a folder the agent's jail can write")
        || said.contains("which the agent writes")
        || said.contains("cannot be resolved")
    {
        Some((
            true,
            AppError::new(
                "code_team_start_folder",
                "The team cannot keep its data in this folder, because the agent could rewrite what is kept there. Waiting will not change that.",
            ),
        ))
    } else if said.contains("Another code run is in progress in this data folder")
        || said.contains("The run lock could not be taken")
    {
        Some((
            false,
            AppError::new(
                "code_team_start_locked",
                "Another run is using the team's data folder. The turn is tried again when it ends.",
            ),
        ))
    } else if said.contains("did not become ready") {
        Some((
            false,
            AppError::new(
                "code_team_start_runtime",
                "The agent runtime did not start. The turn is tried again.",
            ),
        ))
    } else {
        None
    };
    match known {
        Some((permanent, error)) => Cause {
            permanent,
            why: error.message,
        },
        None => Cause {
            permanent: false,
            why: said.to_string(),
        },
    }
}
