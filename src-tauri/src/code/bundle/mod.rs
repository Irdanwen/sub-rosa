//! A code run shared as one encrypted file, replayed or resumed elsewhere
//! (lot C8.8, idea 11 of the Code plan, ADR-0143, docs/code/bundle.md).
//!
//! A **bundle** carries what a run needs to happen again on another
//! machine and what it takes to check it did: the run's signed provenance
//! journal (C8.2) closed on the expected commit, the base (the run's step 0)
//! as a git bundle, the model's answers completion by completion, the
//! print of the environment, and the expected diff. It is sealed with the
//! account's own envelope under a random key the sender hands over out of
//! band; nothing goes through a server, and no link exists.
//!
//! A **replay** clones the base into a new folder and runs the loop again,
//! the recorded answers served in place of a model: the tools run for real,
//! under the recipient's jail and rules. Its diff is compared with the
//! expected one: identical, or different with the first step that diverged
//! and why. A **resumption** replays, then starts a new run on the result
//! with a real model, under the recipient's budget, its journal naming the
//! bundle.
//!
//! A bundle received is untrusted input: its journal, its base and its diff
//! are checked before anything runs; no approval it records approves
//! anything here; its folder is not trusted until the person says so; a
//! missing answer stops the replay, never asks a model.
//!
//! - [`envelope`]: the file and its encryption.
//! - [`contents`]: the signed manifest and the parts.
//! - [`scrub`]: what never leaves (paths, tokens, secret files' values).
//! - [`record`]: the completions, recorded by the run's proxy and served back.
//! - [`environment`]: the print of the environment.
//! - [`git`]: the bundle's own repositories.
//! - [`export`]: making a bundle.
//! - [`open`]: everything checked before a replay.
//! - [`replay`]: the replay, the verdict, the resumption.
//! - [`cli`]: `subrosa-code bundle`.

pub mod cli;
pub mod commands;
pub mod contents;
pub mod envelope;
pub mod environment;
pub mod export;
pub mod git;
pub mod open;
pub mod record;
pub mod replay;
pub mod scrub;

use std::path::{Path, PathBuf};

pub use envelope::BundleKey;

/// Why a bundle was not made, not opened, or not replayed: a stable code
/// and a sentence for the person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub code: &'static str,
    pub message: String,
}

impl Refusal {
    #[must_use]
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} [{}]", self.message, self.code)
    }
}

impl From<crate::domain::types::AppError> for Refusal {
    fn from(error: crate::domain::types::AppError) -> Self {
        Self::new("failed", error.message)
    }
}

/// Where a bundle's scratch folders live, under a data folder.
pub const SCRATCH_DIR: &str = "code-bundle/tmp";

/// A scratch folder, owner only, removed when dropped.
pub struct Scratch(PathBuf);

impl Scratch {
    /// A new one under `data_dir`.
    pub fn new(data_dir: &Path) -> Result<Self, Refusal> {
        let parent = data_dir.join(SCRATCH_DIR);
        std::fs::create_dir_all(&parent)
            .map_err(|e| Refusal::new("io", format!("A scratch folder cannot be made: {e}")))?;
        let dir = parent.join(uuid::Uuid::now_v7().simple().to_string());
        std::fs::create_dir(&dir)
            .map_err(|e| Refusal::new("io", format!("A scratch folder cannot be made: {e}")))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        }
        Ok(Self(dir))
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A fresh bundle id: 32 lowercase hex digits.
#[must_use]
pub fn new_bundle_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}
