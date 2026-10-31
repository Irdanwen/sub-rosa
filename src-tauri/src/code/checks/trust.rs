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

/// What the approval card showed the person, from the request's details.
#[derive(Clone, Debug, serde::Deserialize)]
pub struct Card {
    pub folder: String,
    pub kind: String,
    pub id: String,
    pub command: String,
    pub fingerprint: String,
}

/// The rule to keep for `card`, once checked against the folder as it is
/// now: the request's rule must be the card's, and a fresh detection of the
/// folder must find that check (or project formatter) with that id, that
/// command and that fingerprint. The runtime that asked never decides what
/// is kept: a rule it made up, or a card that does not match the folder,
/// keeps nothing.
pub fn verified_rule(rule: &str, card: &Card) -> Result<String, AppError> {
    let refused = |why: &str| AppError::new("code_trust_refused", why.to_string());
    let format = card.kind == "format";
    let expected = rule_for(format, &card.fingerprint);
    if !is_rule(rule) || rule != expected {
        return Err(refused("This approval is not one Sub Rosa keeps."));
    }
    let root = Path::new(&card.folder)
        .canonicalize()
        .map_err(|_| refused("The folder of this check is not there any more."))?;
    let samples = super::format::samples_for_entry(&root, &card.id);
    let detection = super::detect_with(&root, &samples);
    let found = detection.checks.iter().find(|check| {
        check.id == card.id
            && check.fingerprint == card.fingerprint
            && check.argv.join(" ") == card.command
            && (check.kind == super::CheckKind::Format) == format
    });
    let Some(found) = found else {
        return Err(refused(
            "This check is no longer what the folder declares, so it was not kept.",
        ));
    };
    if !found.origin.keepable() {
        return Err(refused(
            "What this check runs cannot all be shown or followed, so it is confirmed each time.",
        ));
    }
    Ok(expected)
}

/// The person answered "always" to a check's or a project formatter's
/// approval in the app's window: keep it for good, once checked against the
/// folder ([`verified_rule`]).
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn code_trust_confirm(
    app: tauri::AppHandle,
    rule: String,
    folder: String,
    kind: String,
    id: String,
    command: String,
    fingerprint: String,
) -> Result<(), AppError> {
    let card = Card {
        folder,
        kind,
        id,
        command,
        fingerprint,
    };
    let kept = verified_rule(&rule, &card).and_then(|rule| {
        let dir = crate::app_paths::app_data_dir(&app)
            .map_err(|error| AppError::new("code_trust_failed", error.to_string()))?;
        confirm(&dir.join(FILE_NAME), &rule)
    });
    if let Err(error) = &kept {
        tracing::warn!(code = %error.code, id = %card.id, "a check's \"always\" was not kept");
    }
    kept
}
