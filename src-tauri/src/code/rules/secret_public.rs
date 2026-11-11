//! The values of a served secret file that the project already makes
//! readable (lot C3.5, seventh pass, D6-1a, ADR-0126 addendum of
//! 2026-11-11). A value found in a file git tracks that is not itself a
//! secret file (the code, the docs, a `.env.example`) is readable by any
//! model that reads the repository: keeping it protects nothing, and it
//! would refuse every request that names the project (`Sub Rosa` in the
//! runtime's own identity). So it is not kept, whatever its field.
//!
//! The search runs in the app, when the file is served, through the app's
//! confined git (`git grep -F`), bounded in time. The values go to git on
//! its standard input, never in its arguments (the process list shows
//! those). Tracked secret files (a committed `.env`) are left out of the
//! search, never read. When git cannot say (no repository, a time out, a
//! refusal), nothing is taken as readable: every value is kept.

use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

/// How long the search may take before every value is kept.
pub const SEARCH_LIMIT: Duration = Duration::from_secs(5);

/// The values of `values` found in a tracked, non-secret file of the
/// repository that holds `file`; `Err` when git cannot say.
#[cfg(desktop)]
pub(crate) fn readable_in_project(file: &Path, values: &[String]) -> Result<HashSet<String>, ()> {
    let folder = file
        .parent()
        .filter(|folder| folder.is_absolute())
        .ok_or(())?;
    let patterns: Vec<&str> = values
        .iter()
        .map(String::as_str)
        .filter(|value| !value.is_empty() && !value.contains('\n'))
        .collect();
    if patterns.is_empty() {
        return Ok(HashSet::new());
    }
    let run = |args: &[&str], input: Option<&[u8]>| {
        crate::hermes_bridge::jailed_git::run_within_input(folder, args, input, SEARCH_LIMIT)
            .map_err(|_| ())
    };
    // The tracked secret files, by name only: left out of the search.
    let listed = run(&["ls-files", "-z", "--full-name", "--", ":/"], None)?;
    if !listed.status.success() {
        return Err(());
    }
    let excluded: Vec<String> = listed
        .stdout
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
        .map(|name| String::from_utf8_lossy(name).into_owned())
        .filter(|name| super::secret_names::is_secret_path(Path::new(name)))
        .map(|name| format!(":(top,exclude,literal){name}"))
        .collect();
    let mut args = vec![
        "grep",
        "-F",
        "-I",
        "-o",
        "--null",
        "--full-name",
        "-f",
        "-",
        "--",
        ":/",
    ];
    args.extend(excluded.iter().map(String::as_str));
    let input = patterns.join("\n") + "\n";
    let found = run(&args, Some(input.as_bytes()))?;
    // 1: nothing found; anything else but 0: git could not say.
    match found.status.code() {
        Some(0) => {}
        Some(1) if found.stdout.is_empty() => return Ok(HashSet::new()),
        _ => return Err(()),
    }
    let wanted: HashSet<&str> = patterns.into_iter().collect();
    let mut readable = HashSet::new();
    for line in found.stdout.split(|byte| *byte == b'\n') {
        let Some(at) = line.iter().position(|byte| *byte == 0) else {
            continue;
        };
        // The tracked secret files were left out of the search above:
        // git never read them, so a match is in a readable file.
        let matched = String::from_utf8_lossy(&line[at + 1..]);
        if wanted.contains(matched.as_ref()) {
            readable.insert(matched.into_owned());
        }
    }
    Ok(readable)
}

/// No confined git on this platform: nothing is taken as readable.
#[cfg(not(desktop))]
pub(crate) fn readable_in_project(_file: &Path, _values: &[String]) -> Result<HashSet<String>, ()> {
    Err(())
}

/// `values` without those the project already makes readable; all of them
/// when the search fails. The log says how many were left out, never which.
#[must_use]
pub fn not_readable(file: &Path, mut values: Vec<String>) -> Vec<String> {
    match readable_in_project(file, &values) {
        Ok(readable) if !readable.is_empty() => {
            let before = values.len();
            values.retain(|value| !readable.contains(value));
            tracing::info!(
                left_out = before - values.len(),
                "code rules: values of a secret file already readable in the project's tracked files were not kept"
            );
        }
        Ok(_) => {}
        Err(()) => {
            tracing::info!(
                "code rules: the project could not be searched for the values of a secret file; every value is kept"
            );
        }
    }
    values
}

#[cfg(test)]
#[path = "secret_public_tests.rs"]
mod tests;
