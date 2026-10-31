//! A tool's whole output, as the runtime kept it (`tools/tool_result_storage.py`
//! in the pinned Hermes): above its threshold (100,000 characters for one
//! result, 200,000 for a turn's, less for a small context window) the model
//! gets a preview and the full text goes to
//! `$TMPDIR/hermes-results/<call id, made safe>.txt`, `$TMPDIR` being the
//! runtime's, which it inherits from the app (or the CLI).
//!
//! The app reads that file to show it, and only that file: the name is
//! rebuilt from the call id (never taken from text the model or a tool
//! wrote), the folder and the file are opened without following a link
//! (`confined::Root`), only a regular file is read, and at most
//! [`MAX_SHOWN_BYTES`]. The temporary folder is a write root of the jail,
//! so the agent could have put anything there; the app only displays it.

use std::path::{Path, PathBuf};

use serde::Serialize;

/// The folder the runtime keeps outputs in, under its temporary folder.
pub const RESULTS_DIR: &str = "hermes-results";
/// The most the app reads of one output to show it.
pub const MAX_SHOWN_BYTES: u64 = 1024 * 1024;
/// Longest stem the runtime keeps (`_MAX_RESULT_FILENAME_STEM`).
const MAX_STEM: usize = 120;

/// The file name the runtime gives a call's output (`_safe_result_filename`):
/// every run of characters outside `[A-Za-z0-9_.-]` becomes `_`, leading and
/// trailing `._-` go, and a changed or too long stem gets the first 12 hex
/// digits of the id's SHA-256 appended.
#[must_use]
pub fn result_file_name(tool_call_id: &str) -> String {
    use sha2::Digest as _;
    let raw = if tool_call_id.is_empty() {
        "tool_result"
    } else {
        tool_call_id
    };
    let mut stem = String::with_capacity(raw.len());
    let mut in_run = false;
    for c in raw.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') {
            stem.push(c);
            in_run = false;
        } else if !in_run {
            stem.push('_');
            in_run = true;
        }
    }
    let mut stem = stem
        .trim_matches(|c| matches!(c, '.' | '_' | '-'))
        .to_string();
    let mut changed = stem != raw;
    if stem.is_empty() {
        stem = "tool_result".to_string();
        changed = true;
    }
    if changed || stem.chars().count() > MAX_STEM {
        let digest = sha2::Sha256::digest(raw.as_bytes());
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        let cut: String = stem.chars().take(MAX_STEM).collect();
        let cut = cut.trim_end_matches(['.', '_', '-']);
        let cut = if cut.is_empty() { "tool_result" } else { cut };
        stem = format!("{cut}_{}", &hex[..12]);
    }
    format!("{stem}.txt")
}

/// The runtime's temporary folder, where it keeps outputs: on Windows
/// `HERMES_HOME/cache/terminal` (`LocalEnvironment.get_temp_dir`), elsewhere
/// this process's `$TMPDIR`, which the runtime inherits (the app sets no
/// other), resolved.
#[must_use]
pub fn runtime_temp_dir(hermes_home: &Path) -> PathBuf {
    temp_dir_for(cfg!(windows), hermes_home, std::env::temp_dir())
}

fn temp_dir_for(windows: bool, hermes_home: &Path, temp: PathBuf) -> PathBuf {
    if windows {
        return hermes_home.join("cache").join("terminal");
    }
    temp.canonicalize().unwrap_or(temp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_is_where_the_runtime_keeps_outputs_on_each_system() {
        let home = Path::new("/h/home");
        assert_eq!(
            temp_dir_for(true, home, PathBuf::from("/t")),
            PathBuf::from("/h/home/cache/terminal")
        );
        assert_eq!(
            temp_dir_for(false, home, PathBuf::from("/no/such/tmp")),
            PathBuf::from("/no/such/tmp")
        );
    }
}

/// Where the runtime keeps `tool_call_id`'s output.
#[must_use]
pub fn output_path(temp_dir: &Path, tool_call_id: &str) -> PathBuf {
    temp_dir
        .join(RESULTS_DIR)
        .join(result_file_name(tool_call_id))
}

/// What the app shows of a kept output.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FullOutput {
    pub text: String,
    /// Only the first [`MAX_SHOWN_BYTES`] are shown.
    pub truncated: bool,
}

/// Reads `tool_call_id`'s kept output under `temp_dir`, confined: `None`
/// when there is none, or when what is there is not a regular file (a
/// link, a folder, a FIFO).
#[must_use]
pub fn read_full_output(temp_dir: &Path, tool_call_id: &str, max: u64) -> Option<FullOutput> {
    let root = crate::code::confined::Root::open(temp_dir).ok()?;
    let name = format!("{RESULTS_DIR}/{}", result_file_name(tool_call_id));
    let mut bytes = root.read(&name, max.saturating_add(1))?;
    let truncated = bytes.len() as u64 > max;
    if truncated {
        bytes.truncate(usize::try_from(max).unwrap_or(usize::MAX));
    }
    Some(FullOutput {
        // A cut can fall inside a character; what cannot be decoded shows as
        // a replacement mark.
        text: String::from_utf8_lossy(&bytes).into_owned(),
        truncated,
    })
}
