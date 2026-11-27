//! The judge's decisions, kept (lot C8.1, ADR-0141): one JSON line per
//! decision in `code-auto/<run>.jsonl`, in the folder of the person's rules
//! (the app's data folder, or the CLI's), outside the jail. What a line
//! holds: when, the call's tool, the outcome (allow, deny, or handed to the
//! person, and why), the judge's short reason, the labels it saw and the
//! scanner's findings, the cost, the prompt's version and the judge's model. Never the action's
//! text nor the context's: those may hold what masking missed.
//!
//! Each decision about a call is also a `permission` line of the run's
//! provenance journal (lot C8.2, merged with C8.1): judge `auto`, with the
//! same fields but the time and the run (`provenance::journal::
//! auto_decided`). The CLI and the app write it the same way, from
//! [`write`]: a direct call, so no entry point can leave it unset.

use std::path::PathBuf;
use std::sync::Mutex;

use serde::Serialize;

use super::labels::TrustLabel;

/// One decision.
#[derive(Clone, Debug, Serialize)]
pub struct Decision {
    pub at: String,
    pub run_id: String,
    pub tool: String,
    /// `allow`, `deny` or `person`.
    pub outcome: &'static str,
    /// Why the person decides: `unread`, `failed:<code>`, `signal`,
    /// `handed_back`, `unavailable:<reason>`; empty otherwise.
    pub why: String,
    pub reason: String,
    pub labels: Vec<TrustLabel>,
    pub findings: Vec<String>,
    pub cost_usd: f64,
    pub estimated: bool,
    pub prompt_version: &'static str,
    /// The judge's model (pass 12): the one model it asks, never another.
    pub model: &'static str,
    /// How many requests the judge was sent for it (pass 13: 2 when the
    /// first was late and the same question went again); 0, unwritten,
    /// when the judge was not asked.
    #[serde(skip_serializing_if = "is_zero")]
    pub calls: u8,
    /// The second request (pass 13): `sent`, or `won` when its reply was
    /// the one kept (« couverture »); unwritten with one request.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hedge: Option<&'static str>,
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_zero(calls: &u8) -> bool {
    *calls == 0
}

static DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Tests: the journal goes to one folder of the test process, set once.
#[cfg(test)]
pub fn use_test_dir() -> PathBuf {
    let mut dir = DIR
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(dir) = dir.clone() {
        return dir;
    }
    let made = std::env::temp_dir().join(format!(
        "subrosa-auto-journal-{}",
        uuid::Uuid::new_v4().simple()
    ));
    *dir = Some(made.clone());
    made
}

fn dir() -> Option<PathBuf> {
    if let Some(dir) = DIR
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
    {
        return Some(dir);
    }
    crate::code::rules::person_path()
        .and_then(|file| file.parent().map(|dir| dir.join("code-auto")))
}

/// A run id is a file name only when it is one: letters, digits, `_`, `-`.
fn file_name(run_id: &str) -> Option<String> {
    (!run_id.is_empty()
        && run_id.len() <= 128
        && run_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
    .then(|| format!("{run_id}.jsonl"))
}

/// Writes `decision`; a journal that cannot be written is said in the log,
/// never a reason to allow anything.
pub fn write(decision: &Decision) {
    // The run's provenance journal takes it first (a decision about a
    // call; a taint has no line there).
    crate::code::provenance::journal::auto_decided(decision);
    let (Some(dir), Some(name)) = (dir(), file_name(&decision.run_id)) else {
        tracing::warn!("the auto mode's journal has no folder; a decision was not kept");
        return;
    };
    let Ok(line) = serde_json::to_string(decision) else {
        return;
    };
    let written = (|| -> std::io::Result<()> {
        std::fs::create_dir_all(&dir)?;
        let mut options = std::fs::OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        }
        let mut file = options.open(dir.join(name))?;
        use std::io::Write as _;
        writeln!(file, "{line}")
    })();
    if let Err(error) = written {
        tracing::warn!(%error, "a decision of the auto mode was not kept");
    }
}

/// The run's last decisions, newest last, at most `max`.
#[must_use]
pub fn recent(run_id: &str, max: usize) -> Vec<serde_json::Value> {
    let (Some(dir), Some(name)) = (dir(), file_name(run_id)) else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(dir.join(name)) else {
        return Vec::new();
    };
    let lines: Vec<serde_json::Value> = text
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    lines[lines.len().saturating_sub(max)..].to_vec()
}

/// The judge's blocks in the run's journal, over the run: what a run
/// followed again after a restart starts its count from.
#[must_use]
pub fn blocks_total(run_id: &str) -> u32 {
    recent(run_id, usize::MAX)
        .iter()
        .filter(|line| line.get("outcome").and_then(serde_json::Value::as_str) == Some("deny"))
        .count()
        .try_into()
        .unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_run_id_names_a_file() {
        assert_eq!(file_name("run_01ab").as_deref(), Some("run_01ab.jsonl"));
        for bad in ["", "../x", "a/b", "a.b", "run 1"] {
            assert_eq!(file_name(bad), None, "{bad}");
        }
    }
}
