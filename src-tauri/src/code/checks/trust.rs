//! The person's lasting confirmations of a folder's checks and project
//! formatters (ADR-0125 addendum, F2 pass).
//!
//! When the person answers "always" to a `run_checks` approval, the app's
//! window, which relayed that answer to the runtime itself, records the
//! approval's rule (`plugin_rule:subrosa_checks:<fingerprint>` or
//! `plugin_rule:subrosa_format:<fingerprint>`) here, in a file of the app's
//! data folder: outside the runtime's home, so outside the jail. The code
//! service reads it and marks each detected check and project formatter
//! `confirmed`; the runtime's plugin then neither asks again nor waits.
//! Nothing here is read from, or written to, the runtime's own config: an
//! entry planted there grants nothing. The code CLI records nothing: its
//! `--approvals checks` answers once per call.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::domain::types::AppError;

/// The file, in the app's data folder (the runtime's home's parent).
pub const FILE_NAME: &str = "code-trust.json";
pub const CHECK_PREFIX: &str = "plugin_rule:subrosa_checks:";
pub const FORMAT_PREFIX: &str = "plugin_rule:subrosa_format:";
const MAX_RULES: usize = 1024;

static FILE: Mutex<Option<PathBuf>> = Mutex::new(None);

fn file() -> std::sync::MutexGuard<'static, Option<PathBuf>> {
    FILE.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The file this process's code service reads, set at each runtime spawn:
/// the app's data folder for the app, the CLI's own folder for the code CLI
/// (which never writes it).
pub fn use_home(hermes_home: &Path) {
    if let Some(dir) = hermes_home.parent() {
        *file() = Some(dir.join(FILE_NAME));
    }
}

/// Whether `rule` is a confirmation this registry keeps.
#[must_use]
pub fn is_rule(rule: &str) -> bool {
    [CHECK_PREFIX, FORMAT_PREFIX].iter().any(|prefix| {
        rule.strip_prefix(prefix).is_some_and(|fingerprint| {
            fingerprint.len() == 16 && fingerprint.chars().all(|c| c.is_ascii_hexdigit())
        })
    })
}

/// The rule a check or a project formatter is confirmed under.
#[must_use]
pub fn rule_for(format: bool, fingerprint: &str) -> String {
    let prefix = if format { FORMAT_PREFIX } else { CHECK_PREFIX };
    format!("{prefix}{fingerprint}")
}

/// The confirmed rules in `file`.
#[must_use]
pub fn read(file: &Path) -> BTreeSet<String> {
    let Ok(text) = std::fs::read_to_string(file) else {
        return BTreeSet::new();
    };
    serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|value| value.get("confirmed").cloned())
        .and_then(|list| serde_json::from_value::<Vec<String>>(list).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|rule| is_rule(rule))
        .collect()
}

/// The confirmed rules of this process's file.
#[must_use]
pub fn confirmed() -> BTreeSet<String> {
    let path = file().clone();
    path.map(|path| read(&path)).unwrap_or_default()
}

/// Adds `rule` to `file` (owner only, replaced atomically).
pub fn confirm(file: &Path, rule: &str) -> Result<(), AppError> {
    if !is_rule(rule) {
        return Err(AppError::new(
            "code_trust_invalid",
            "This approval is not one Sub Rosa keeps.",
        ));
    }
    let mut rules = read(file);
    rules.insert(rule.to_string());
    let rules: Vec<String> = rules.into_iter().take(MAX_RULES).collect();
    let body = serde_json::json!({ "confirmed": rules }).to_string();
    let failed = |error: std::io::Error| AppError::new("code_trust_failed", error.to_string());
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(failed)?;
    }
    let temp = file.with_extension(format!("json.{}.tmp", uuid::Uuid::new_v4().simple()));
    std::fs::write(&temp, body).map_err(failed)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o600)).map_err(failed)?;
    }
    std::fs::rename(&temp, file).map_err(failed)
}

/// The person answered "always" to a check's or a project formatter's
/// approval in the app's window: keep it for good.
#[tauri::command]
pub fn code_trust_confirm(app: tauri::AppHandle, rule: String) -> Result<(), AppError> {
    let dir = crate::app_paths::app_data_dir(&app)
        .map_err(|error| AppError::new("code_trust_failed", error.to_string()))?;
    confirm(&dir.join(FILE_NAME), &rule)
}
