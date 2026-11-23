//! An editor's session as the runtime's own ACP server (lot C8.7,
//! ADR-0142): where its home, its jail temp folder and its profile are.
//! Everything else about its start is the CLI's (`start_runtime`).

use std::path::{Path, PathBuf};

use super::CODE_CLI_DIR;
use crate::domain::types::AppError;

/// Where an editor's session runs (lot C8.7, ADR-0142). One session, one
/// process, one home: the runtime's ACP server shares `os.environ` between
/// its sessions, so no two editor sessions ever share a runtime.
pub(crate) struct AcpLaunch<'a> {
    /// The session's home: a folder directly in `<data>/code-cli/`, named
    /// [`ACP_HOME_PREFIX`] and a hex id, so its parent is the CLI's folder
    /// and the person's rules, trust answers and confirmed checks are the
    /// CLI's own (`use_home` reads the home's parent).
    pub home: &'a Path,
    /// The session's hex id: its jail temp folder and its profile's name.
    pub id: &'a str,
}

/// The runtime's command line for an editor's session: its ACP server,
/// under the default profile (ADR-0140).
#[must_use]
pub(crate) fn runtime_args() -> [&'static str; 3] {
    [
        super::super::HERMES_PROFILE_FLAG,
        super::super::HERMES_DEFAULT_PROFILE,
        "acp",
    ]
}

/// The name an editor session's home starts with, in `<data>/code-cli/`.
pub(crate) const ACP_HOME_PREFIX: &str = "hermes-acp-";

/// The folder, in the system temp folder, that holds every editor
/// session's jail temp folder: each session reads and writes its own
/// alone (the profile's last file rules).
pub(crate) const ACP_JAIL_TMP_PARENT: &str = "sr-jacp";

/// Whether `id` is an editor session's id: 16 to 32 lowercase hex digits.
#[must_use]
pub(crate) fn acp_id_admissible(id: &str) -> bool {
    (16..=32).contains(&id.len()) && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The home of the editor session `id` under `data_dir`.
#[must_use]
pub(crate) fn acp_home(data_dir: &Path, id: &str) -> PathBuf {
    data_dir
        .join(CODE_CLI_DIR)
        .join(format!("{ACP_HOME_PREFIX}{id}"))
}

/// The jail temp folder's name of the editor session `id`, relative to the
/// system temp folder.
#[must_use]
pub(super) fn acp_jail_tmp_name(id: &str) -> String {
    format!("{ACP_JAIL_TMP_PARENT}/{id}")
}

/// Refuses an ACP launch whose home is not the one its id names (a home
/// elsewhere would read another folder's rules and trust).
pub(super) fn check_acp_launch(data_dir: &Path, acp: &AcpLaunch<'_>) -> Result<(), AppError> {
    if acp_id_admissible(acp.id) && acp.home == acp_home(data_dir, acp.id) {
        return Ok(());
    }
    Err(AppError::new(
        "code_acp_home_refused",
        "The editor session's folder is not one Sub Rosa made, so it did not start.",
    ))
}

/// The profile's lines that keep an editor session out of the others'
/// temp folders: their parent closed to reads and writes, the session's
/// own folder (`jail_tmp`, canonical) reopened after. Pure.
#[cfg(target_os = "macos")]
pub(super) fn acp_tmp_section(jail_tmp: &Path) -> String {
    let Some(parent) = jail_tmp.parent() else {
        return String::new();
    };
    let parent = super::super::sandbox_profile::sbpl_quote(&parent.to_string_lossy());
    let own = super::super::sandbox_profile::sbpl_quote(&jail_tmp.to_string_lossy());
    format!(
        "\n;; Editor sessions (ADR-0142): no session reads or writes another's temp folder.\n(deny file-read* file-write* (subpath {parent}))\n(allow file-read* file-write* (subpath {own}))\n"
    )
}

/// Under the real Seatbelt (`sandbox-exec`, a profile that allows
/// everything else): a session reads and writes its own temp folder, and
/// neither reads nor writes another session's. Every file is one the test
/// made.
#[cfg(all(test, target_os = "macos"))]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn jailed(profile: &str, program: &str, arg: &Path) -> bool {
        std::process::Command::new(super::super::super::SANDBOX_EXEC_PATH)
            .arg("-p")
            .arg(profile)
            .arg(program)
            .arg(arg)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap()
            .success()
    }

    #[test]
    fn a_session_never_reads_or_writes_another_sessions_temp_folder() {
        let base = tempfile::tempdir().unwrap();
        let parent = base
            .path()
            .canonicalize()
            .unwrap()
            .join(ACP_JAIL_TMP_PARENT);
        let (own, other) = (parent.join("a".repeat(16)), parent.join("b".repeat(16)));
        for dir in [&own, &other] {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join("kept"), "x").unwrap();
        }
        let profile = format!("(version 1)\n(allow default)\n{}", acp_tmp_section(&own));
        assert!(jailed(&profile, "/bin/cat", &own.join("kept")));
        assert!(jailed(&profile, "/usr/bin/touch", &own.join("new")));
        assert!(!jailed(&profile, "/bin/cat", &other.join("kept")));
        assert!(!jailed(&profile, "/usr/bin/touch", &other.join("new")));
        assert!(!jailed(&profile, "/bin/ls", &parent));
        assert!(!other.join("new").exists());
    }

    /// D2: under the CLI's real jail, a run neither writes nor reads
    /// either store of the person's answers (the CLI's, the app's): both
    /// sit in the data folder the jail closes.
    #[test]
    fn a_run_reaches_neither_store_of_answers() {
        let data = tempfile::tempdir().unwrap();
        let data_dir = data.path().canonicalize().unwrap();
        let work = tempfile::tempdir().unwrap();
        let working = work.path().canonicalize().unwrap();
        let cli = data_dir
            .join(CODE_CLI_DIR)
            .join(crate::code::trust::store::FILE_NAME);
        let app = data_dir.join(crate::code::trust::store::FILE_NAME);
        std::fs::create_dir_all(cli.parent().unwrap()).unwrap();
        for store in [&cli, &app] {
            std::fs::write(store, "{\"projects\": []}").unwrap();
        }
        let profile = super::super::cli_jail_profile_for_tests(&data_dir, &working, &[]).unwrap();
        for store in [&cli, &app] {
            assert!(
                !jailed(&profile, "/usr/bin/touch", store),
                "{} written",
                store.display()
            );
            assert!(
                !jailed(&profile, "/bin/cat", store),
                "{} read",
                store.display()
            );
        }
        // The jail itself works: its folder is writable.
        assert!(jailed(&profile, "/usr/bin/touch", &working.join("ok")));
        for store in [&cli, &app] {
            assert_eq!(
                std::fs::read_to_string(store).unwrap(),
                "{\"projects\": []}"
            );
        }
    }

    #[test]
    fn a_launch_names_its_own_home_and_id() {
        let data = Path::new("/d");
        let id = "0123456789abcdef0123456789abcdef";
        let home = acp_home(data, id);
        assert!(check_acp_launch(data, &AcpLaunch { home: &home, id }).is_ok());
        let elsewhere = Path::new("/d/code-cli/hermes");
        assert!(check_acp_launch(
            data,
            &AcpLaunch {
                home: elsewhere,
                id
            }
        )
        .is_err());
        assert!(check_acp_launch(
            data,
            &AcpLaunch {
                home: &home,
                id: "../x"
            }
        )
        .is_err());
        assert!(!acp_id_admissible("ABCDEF0123456789"));
        assert!(!acp_id_admissible("0123"));
    }
}
