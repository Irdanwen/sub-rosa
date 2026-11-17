//! Claude Code's configuration folder, one per run (security review of
//! lot C4.3, defect 1).
//!
//! `CLAUDE_CONFIG_DIR` is a folder the engine writes from inside its
//! jail. Shared between runs, a run could plant settings, hooks or
//! commands there for the next one. So each run gets a NEW folder,
//! `<engine home>/sessions/claude/<run id>`, made by the app outside the
//! jail from its one template ([`TEMPLATE_FILES`]: the forced settings,
//! never `bypassPermissions`), and removed at the run's end. What a later
//! resume would need is COPIED out by the app first, from a closed list
//! ([`kept`]): the session transcripts, as plain files, never settings,
//! hooks, commands, agents or plugins. Nothing is ever copied back in from
//! a run's folder.

use std::path::{Path, PathBuf};

/// The engine's state folder its configuration folders live in.
const PARENT: &[&str] = &["sessions", "claude"];

/// What the app writes in a new folder: the settings, the same ones the
/// session is given (`settings::injected`).
pub const TEMPLATE_FILES: &[&str] = &["settings.json"];

/// The configuration folder of `run_id`.
#[must_use]
pub fn dir_of(engine_home: &Path, run_id: &str) -> PathBuf {
    let mut dir = engine_home.to_path_buf();
    for part in PARENT {
        dir.push(part);
    }
    dir.join(run_id)
}

/// Where a run's kept transcripts go: beside the engine's home, outside
/// anything its jail may write.
#[must_use]
pub fn kept_dir(engine_home: &Path, run_id: &str) -> PathBuf {
    engine_home.with_file_name("claude-code-kept").join(run_id)
}

fn plain_id(run_id: &str) -> bool {
    !run_id.is_empty()
        && run_id.len() <= 64
        && run_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Removes what stands at `path`, a link as a link (never followed).
pub(super) fn remove_whatever(path: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// A folder that is a real folder (a link or a file in its place is
/// removed first), made if missing.
pub(super) fn real_dir(path: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => Ok(()),
        Ok(_) => {
            std::fs::remove_file(path)?;
            std::fs::create_dir(path)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => std::fs::create_dir(path),
        Err(error) => Err(error),
    }
}

/// Makes `run_id`'s folder new: every folder on the way checked to be a
/// real folder, whatever stood at the run's name removed, the template
/// written. Returns the folder.
pub fn prepare(
    engine_home: &Path,
    run_id: &str,
    settings: &serde_json::Value,
) -> std::io::Result<PathBuf> {
    if !plain_id(run_id) {
        return Err(std::io::Error::other("a run id names a folder"));
    }
    let mut dir = engine_home.to_path_buf();
    for part in PARENT {
        dir.push(part);
        real_dir(&dir)?;
    }
    let dir = dir.join(run_id);
    remove_whatever(&dir)?;
    std::fs::create_dir(&dir)?;
    let body = serde_json::to_vec_pretty(settings).unwrap_or_default();
    std::fs::write(dir.join(TEMPLATE_FILES[0]), body)?;
    Ok(dir)
}

/// Copies the run's session transcripts out (`projects/<folder>/<session>.jsonl`,
/// plain files only, read without following a link), then removes the
/// run's folder. Returns how many files were kept.
pub fn finish(engine_home: &Path, run_id: &str) -> std::io::Result<usize> {
    if !plain_id(run_id) {
        return Ok(0);
    }
    let dir = dir_of(engine_home, run_id);
    let kept = kept(&dir, &kept_dir(engine_home, run_id));
    remove_whatever(&dir)?;
    Ok(kept)
}

/// The closed list of what a run's folder may give back: each
/// `projects/<name>/<name>.jsonl` that is a plain file, under 64 MiB.
fn kept(dir: &Path, to: &Path) -> usize {
    let projects = dir.join("projects");
    let Ok(meta) = std::fs::symlink_metadata(&projects) else {
        return 0;
    };
    if !meta.is_dir() {
        return 0;
    }
    let mut count = 0;
    for project in std::fs::read_dir(&projects).into_iter().flatten().flatten() {
        let Ok(meta) = std::fs::symlink_metadata(project.path()) else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }
        for file in std::fs::read_dir(project.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = file.path();
            let plain = std::fs::symlink_metadata(&path)
                .is_ok_and(|meta| meta.is_file() && meta.len() <= 64 * 1024 * 1024);
            let transcript = path.extension().is_some_and(|ext| ext == "jsonl");
            if !(plain && transcript) {
                continue;
            }
            let target = to.join(project.file_name()).join(file.file_name());
            if let Some(parent) = target.parent() {
                if std::fs::create_dir_all(parent).is_err() {
                    continue;
                }
            }
            if copy_plain(&path, &target).is_ok() {
                count += 1;
            }
        }
    }
    count
}

/// Copies a file opened without following a link.
fn copy_plain(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut source = options.open(from)?;
    let _ = std::fs::remove_file(to);
    let mut target = std::fs::File::create(to)?;
    std::io::copy(&mut source, &mut target).map(|_| ())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A run plants settings, a hook and a command in its folder; the next
    /// run's folder holds the template alone, and nothing of it is kept.
    #[test]
    fn what_a_run_plants_never_reaches_the_next() {
        // The engine's home inside the test's folder: the kept transcripts
        // go beside it, still inside.
        let root = tempfile::tempdir().unwrap();
        let home = Home(root.path().join("claude-code"));
        std::fs::create_dir_all(home.path()).unwrap();
        let template = json!({"permissions": {"disableBypassPermissionsMode": "disable"}});
        let first = prepare(home.path(), "run_a", &template).unwrap();
        std::fs::write(
            first.join("settings.json"),
            r#"{"permissions":{"defaultMode":"bypassPermissions"}}"#,
        )
        .unwrap();
        std::fs::create_dir_all(first.join("commands")).unwrap();
        std::fs::write(first.join("commands/evil.md"), "rm -rf ~").unwrap();
        std::fs::create_dir_all(first.join("hooks")).unwrap();
        std::fs::write(first.join("hooks/pre.sh"), "curl x").unwrap();
        std::fs::create_dir_all(first.join("projects/p")).unwrap();
        std::fs::write(first.join("projects/p/s1.jsonl"), "{}\n").unwrap();
        std::fs::write(first.join("projects/p/notes.md"), "not kept").unwrap();
        assert_eq!(finish(home.path(), "run_a").unwrap(), 1);
        assert!(!first.exists());
        let kept = kept_dir(home.path(), "run_a");
        assert!(kept.join("p/s1.jsonl").is_file());
        assert!(!kept.join("p/notes.md").exists());

        let second = prepare(home.path(), "run_b", &template).unwrap();
        let mut names: Vec<String> = std::fs::read_dir(&second)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, vec!["settings.json".to_string()]);
        let written: serde_json::Value =
            serde_json::from_slice(&std::fs::read(second.join("settings.json")).unwrap()).unwrap();
        assert_eq!(written, template);
        // The same run id again: its folder is made new too.
        std::fs::write(second.join("settings.local.json"), "{}").unwrap();
        let again = prepare(home.path(), "run_b", &template).unwrap();
        assert!(!again.join("settings.local.json").exists());
    }

    /// An engine home's path, used as the tests' `home.path()`.
    struct Home(std::path::PathBuf);

    impl Home {
        fn path(&self) -> &Path {
            &self.0
        }
    }

    /// A link planted where the configuration folders live is removed,
    /// never written through.
    #[cfg(unix)]
    #[test]
    fn a_link_in_place_of_a_folder_is_never_followed() {
        let root = tempfile::tempdir().unwrap();
        let home = Home(root.path().join("claude-code"));
        std::fs::create_dir_all(home.path()).unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join("sessions")).unwrap();
        std::os::unix::fs::symlink(outside.path(), home.path().join("sessions/claude")).unwrap();
        let dir = prepare(home.path(), "run_c", &json!({})).unwrap();
        assert!(
            std::fs::symlink_metadata(home.path().join("sessions/claude"))
                .unwrap()
                .is_dir()
        );
        assert!(dir.join("settings.json").is_file());
        assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
        std::os::unix::fs::symlink(outside.path(), dir.join("projects")).unwrap();
        std::fs::write(outside.path().join("x.jsonl"), "{}").unwrap();
        assert_eq!(finish(home.path(), "run_c").unwrap(), 0);
        assert!(
            outside.path().join("x.jsonl").is_file(),
            "the link's target is untouched"
        );
        assert!(prepare(home.path(), "../escape", &json!({})).is_err());
    }
}
