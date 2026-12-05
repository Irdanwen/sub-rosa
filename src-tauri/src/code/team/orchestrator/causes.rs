//! Why a team's turn did not start, in a sentence the catalog knows (lot
//! C7.6, pass 4 B2 and B4, pass 5 B1, B2 and B4).
//!
//! A turn refused before its run began, or whose run failed before any
//! completion, says why in the words of whatever refused it: a path, a
//! process number, a runtime's own error. Those words are English and, built
//! with `format!`, are in no catalog. The surface needs three things from
//! them, and this module reads all of them:
//!
//! - whether the loop gives up. A data folder that lies where the agent can
//!   write is refused again every time, and a runtime that never launches is
//!   not launched by trying it every minute: both are tried
//!   [`MAX_REFUSED_TRIES`] times, counted for their own cause, and then the
//!   loop stops and says why ([`Kind::bounded`]);
//! - whether waiting can change anything at all ([`Kind::permanent`]: a
//!   folder the agent writes, or a lock that cannot be taken at all, which no
//!   wait ever makes admissible);
//! - a sentence a person reads in their own language. The few causes the app
//!   knows are said by a literal sentence that `pnpm i18n:extract` finds and
//!   the six catalogs carry; any other keeps what the refusal said, as sent.
//!
//! The reading is anchored on the exact forms the app's own refusals begin
//! with (`headless::checked_data_dir`, the run lock, the runtime's readiness
//! error, its failure to spawn and its absence), never on a word met anywhere in a message: a runtime error that
//! happens to say "cannot be resolved" is not a refusal of the folder. It is
//! closed on the cautious side: a reason it does not know is never bounded,
//! so a turn is never given up on a guess.

use crate::domain::types::AppError;

/// A turn refused for a reason that does not pass (or a runtime that does not
/// start) is tried this many times FOR THAT CAUSE, and then the loop stops
/// and says why: nothing was billed, but it is not waiting for anything
/// either.
pub const MAX_REFUSED_TRIES: u64 = 3;

/// What a refusal came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The data folder lies where the agent writes, or cannot be resolved.
    Folder,
    /// Another run holds the data folder's lock: it passes.
    Locked,
    /// The data folder's lock cannot be taken at all (no permission, no
    /// room): no wait changes it (pass 6, D1).
    Lock,
    /// The agent runtime did not become ready, or could not be spawned.
    Runtime,
    /// There is no agent runtime of the pinned version in the data folder: no
    /// wait installs one (pass 6, U1 of the headless audit).
    NotInstalled,
    /// A reason the app does not know.
    Unknown,
}

impl Kind {
    /// The key a line counts its tries under: one counter per cause.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::Locked => "locked",
            Self::Lock => "lock",
            Self::Runtime => "runtime",
            Self::NotInstalled => "not_installed",
            Self::Unknown => "other",
        }
    }

    /// Waiting will not change it: the same refusal comes back every time.
    #[must_use]
    pub fn permanent(self) -> bool {
        matches!(self, Self::Folder | Self::Lock | Self::NotInstalled)
    }

    /// The loop stops after [`MAX_REFUSED_TRIES`] tries of this cause.
    #[must_use]
    pub fn bounded(self) -> bool {
        matches!(
            self,
            Self::Folder | Self::Lock | Self::NotInstalled | Self::Runtime
        )
    }
}

/// What a reason that did not start a turn means for the loop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cause {
    pub kind: Kind,
    /// Waiting will not change it ([`Kind::permanent`]): the view says the
    /// cause is a refusal, not a wait.
    pub permanent: bool,
    /// The sentence the surface says for the wait (a catalog sentence when
    /// the cause is known, what the refusal said otherwise). It says the
    /// cause only: what the wait means is the surface's own sentence.
    pub why: String,
    /// The sentence the loop stops with, when it gives up on this cause.
    pub stopped: String,
}

/// How long a turn of an UNKNOWN cause waits before it is handed again, by
/// the number of tries already made for it: the base wait doubles at each try
/// and stops growing at [`MAX_UNKNOWN_WAIT`]. A cause the app does not know is
/// never given up on, so it must not be tried again at once for ever either
/// (pass 6, D2).
#[must_use]
pub fn unknown_wait(tries: u64, base: std::time::Duration) -> std::time::Duration {
    let doubled = base.saturating_mul(1u32 << tries.saturating_sub(1).min(16));
    doubled.min(MAX_UNKNOWN_WAIT)
}

/// The longest an unknown cause waits between two tries.
pub const MAX_UNKNOWN_WAIT: std::time::Duration = std::time::Duration::from_secs(3_600);

const DATA_FOLDER: &str = "The data folder ";

/// A refusal of `headless::checked_data_dir`: it begins with the folder and
/// carries one of its three fixed phrases.
fn is_folder_refusal(said: &str) -> bool {
    said.starts_with(DATA_FOLDER)
        && (said.contains(" cannot be resolved. Pass an absolute --data-dir.")
            || said.contains(", a folder the agent's jail can write: the step timeline kept there")
            || said.contains(", which the agent writes: the step timeline kept there"))
}

/// The kind of cause a refusal says. The causes of the run come first and
/// each begins the message; the folder is read last.
#[must_use]
pub fn kind_of(said: &str) -> Kind {
    if said.starts_with("Hermes backend did not become ready: ")
        || said.starts_with("Could not start the agent runtime. ")
    {
        Kind::Runtime
    } else if said.starts_with("Another code run is in progress in this data folder") {
        Kind::Locked
    } else if said.starts_with("The run lock could not be taken: ") {
        Kind::Lock
    } else if said.starts_with("The agent runtime is not installed in ") {
        Kind::NotInstalled
    } else if is_folder_refusal(said) {
        Kind::Folder
    } else {
        Kind::Unknown
    }
}

/// Reads what a refusal said.
#[must_use]
pub fn of(said: &str) -> Cause {
    let kind = kind_of(said);
    let known = match kind {
        Kind::Folder => Some((
            AppError::new(
                "code_team_start_folder",
                "The team cannot keep its data in this folder, because the agent could rewrite what is kept there.",
            ),
            AppError::new(
                "code_team_stop_folder",
                "The team cannot keep its data in this folder, because the agent could rewrite what is kept there. Waiting will not change that.",
            ),
        )),
        Kind::Locked => {
            let said = AppError::new(
                "code_team_start_locked",
                "Another run is using the team's data folder.",
            );
            Some((said.clone(), said))
        }
        Kind::Lock => Some((
            AppError::new(
                "code_team_start_lock",
                "The team cannot take the lock of its data folder. Check that the folder can be written.",
            ),
            AppError::new(
                "code_team_stop_lock",
                "The team cannot take the lock of its data folder. Check that the folder can be written. Waiting will not change that.",
            ),
        )),
        Kind::NotInstalled => Some((
            AppError::new(
                "code_team_start_not_installed",
                "The agent runtime is not installed in the team's data folder. Open Sub Rosa once so it installs it.",
            ),
            AppError::new(
                "code_team_stop_not_installed",
                "The agent runtime is not installed in the team's data folder. Open Sub Rosa once so it installs it. Waiting will not change that.",
            ),
        )),
        Kind::Runtime => Some((
            AppError::new(
                "code_team_start_runtime",
                "The agent runtime did not answer when it was started.",
            ),
            AppError::new(
                "code_team_stop_runtime",
                "The agent runtime does not start. The team stopped after a few tries, and nothing was billed.",
            ),
        )),
        Kind::Unknown => None,
    };
    match known {
        Some((why, stopped)) => Cause {
            kind,
            permanent: kind.permanent(),
            why: why.message,
            stopped: stopped.message,
        },
        None => Cause {
            kind,
            permanent: false,
            why: said.to_string(),
            stopped: said.to_string(),
        },
    }
}
