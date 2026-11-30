//! The receiver's check of a mirror, and the writer's check of its own row:
//! one closed list of columns, types and bounds. A row is untrusted input
//! (another device holds the vault key, and may be bugged, compromised or
//! from a later build), so every column is required, typed and bounded
//! before anything is written, and a row that fails is refused with
//! `sync_format_invalid`: the synchronisation sets it aside as an issue and
//! goes on (ADR-0109 addendum of 2026-11-16).

use serde_json::{Map, Value};

use super::filters::{
    is_time, safe_device, safe_model, safe_project, safe_relative, safe_title, safe_tool,
};
use super::{
    object_id, Phase, ATTRIBUTIONS, COLUMNS, ENGINES, MAX_FILES, MAX_NAMES_PER_STEP, MAX_ROW_BYTES,
    MAX_STEPS, MAX_STEPS_BYTES, MAX_STEP_COUNT, MAX_USD, MODES, OPTIONAL_COLUMNS, STATUSES,
};
use crate::domain::types::AppError;

/// The keys of one step of the digest, every one required.
const STEP_KEYS: &[&str] = &["n", "by", "tool", "files", "names", "cost", "at"];

fn invalid() -> AppError {
    AppError::new("sync_format_invalid", "A run mirror was refused.")
}

fn string<'a>(row: &'a Map<String, Value>, key: &str) -> Result<&'a str, AppError> {
    row.get(key).and_then(Value::as_str).ok_or_else(invalid)
}

/// `Ok(None)` for a JSON null, the string otherwise; any other type fails.
fn nullable<'a>(row: &'a Map<String, Value>, key: &str) -> Result<Option<&'a str>, AppError> {
    match row.get(key) {
        Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        _ => Err(invalid()),
    }
}

fn usd(value: Option<&Value>) -> Result<Option<f64>, AppError> {
    match value {
        Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n
            .as_f64()
            .filter(|v| v.is_finite() && (0.0..=MAX_USD).contains(v))
            .map(Some)
            .ok_or_else(invalid),
        _ => Err(invalid()),
    }
}

fn integer(value: Option<&Value>, max: i64) -> Result<i64, AppError> {
    value
        .and_then(Value::as_i64)
        .filter(|n| (0..=max).contains(n))
        .ok_or_else(invalid)
}

fn one_of(value: &str, allowed: &[&str]) -> Result<(), AppError> {
    allowed.contains(&value).then_some(()).ok_or_else(invalid)
}

fn check_step(step: &Value) -> Result<(), AppError> {
    let step = step.as_object().ok_or_else(invalid)?;
    if step.len() != STEP_KEYS.len() || STEP_KEYS.iter().any(|k| !step.contains_key(*k)) {
        return Err(invalid());
    }
    integer(step.get("n"), i64::from(u32::MAX))?;
    integer(step.get("files"), MAX_FILES)?;
    one_of(string(step, "by")?, ATTRIBUTIONS)?;
    if let Some(tool) = nullable(step, "tool")? {
        if safe_tool(tool).as_deref() != Some(tool) {
            return Err(invalid());
        }
    }
    usd(step.get("cost"))?;
    if nullable(step, "at")?.is_some_and(|at| !is_time(at)) {
        return Err(invalid());
    }
    let names = step
        .get("names")
        .and_then(Value::as_array)
        .ok_or_else(invalid)?;
    if names.len() > MAX_NAMES_PER_STEP
        || names.iter().any(|name| {
            name.as_str()
                .is_none_or(|n| safe_relative(n).as_deref() != Some(n))
        })
    {
        return Err(invalid());
    }
    Ok(())
}

/// Admits `row` as the mirror of `object`, or refuses it. `me` is the
/// receiving device: a mirror that names it as the device that runs the run
/// is refused, so no received row can pass for this device's own.
pub fn admit_row(object: &str, row: &Map<String, Value>, me: Option<&str>) -> Result<(), AppError> {
    // Every column, and no other; the closed list OPTIONAL_COLUMNS alone
    // may be absent (a writer from before it, read as unknown).
    let required = COLUMNS.iter().filter(|c| !OPTIONAL_COLUMNS.contains(c));
    if row.keys().any(|k| !COLUMNS.contains(&k.as_str()))
        || required.clone().any(|c| !row.contains_key(*c))
    {
        return Err(invalid());
    }
    if string(row, "id")? != object || object_id(string(row, "run_id")?).as_deref() != Some(object)
    {
        return Err(invalid());
    }
    // Lot C6.4: 0 or 1, or null, or absent (unknown); nothing else, and
    // never read as jailed when it is not 1.
    match row.get("sandboxed") {
        None | Some(Value::Null) => {}
        Some(Value::Number(n)) if matches!(n.as_i64(), Some(0 | 1)) && n.is_i64() => {}
        _ => return Err(invalid()),
    }
    // Lot C7.6: the team's queue, or null, or absent (a writer from before
    // it): one bounded digest, closed like the rest.
    match row.get("team") {
        None | Some(Value::Null) => {}
        Some(Value::String(digest)) => super::team::check(digest)?,
        Some(_) => return Err(invalid()),
    }
    if let Some(device) = nullable(row, "device_id")? {
        if !safe_device(device) || me == Some(device) {
            return Err(invalid());
        }
    }
    let title = string(row, "title")?;
    let project = string(row, "project")?;
    if safe_title(title) != title || safe_project(project) != project {
        return Err(invalid());
    }
    if let Some(model) = nullable(row, "model")? {
        if safe_model(model).as_deref() != Some(model) {
            return Err(invalid());
        }
    }
    one_of(string(row, "engine")?, ENGINES)?;
    one_of(string(row, "mode")?, MODES)?;
    let status = string(row, "status")?;
    one_of(status, STATUSES)?;
    let phase = Phase::parse(string(row, "phase")?).ok_or_else(invalid)?;
    let ended = nullable(row, "ended_at")?;
    // A running run is not ended, an ended one says when.
    let running = status == "running";
    if running == (phase == Phase::Ended) || running == ended.is_some() {
        return Err(invalid());
    }
    if !is_time(string(row, "created_at")?)
        || !is_time(string(row, "updated_at")?)
        || ended.is_some_and(|at| !is_time(at))
    {
        return Err(invalid());
    }
    usd(row.get("budget_usd"))?;
    usd(row.get("spent_usd"))?.ok_or_else(invalid)?;
    integer(row.get("step_count"), MAX_STEP_COUNT)?;
    let steps = string(row, "steps")?;
    if steps.len() > MAX_STEPS_BYTES {
        return Err(invalid());
    }
    let parsed: Vec<Value> = serde_json::from_str(steps).map_err(|_| invalid())?;
    if parsed.len() > MAX_STEPS {
        return Err(invalid());
    }
    parsed.iter().try_for_each(check_step)?;
    let size = serde_json::to_string(row).map_or(usize::MAX, |text| text.len());
    if size > MAX_ROW_BYTES {
        return Err(invalid());
    }
    Ok(())
}
