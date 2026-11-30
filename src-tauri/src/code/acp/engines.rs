//! The engines a run can be given (lot C4.5): Sub Rosa's own agent
//! (Hermes, the default), and the external engines found installed, Claude
//! Code's ACP adapter and opencode, each checked as a run would check it
//! (its package, its minimum version). The choice is made per run
//! (`subrosa-code run --engine`); nothing here starts anything.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use serde::Serialize;

/// One engine, as found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Detected {
    /// `hermes`, `claude-code` or `opencode`: the value of `--engine`.
    pub engine: &'static str,
    pub available: bool,
    /// The engine a run gets when it names none.
    pub default: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Why it is not available, in a sentence that says what to do.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// What it cannot do even when available, said before a run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limits: Option<String>,
}

/// opencode's limit, said before any run (lot C4.5, B1 of the audit).
pub const OPENCODE_LIMITS: &str = "Models whose id holds gpt- (other than gpt-4 and the oss models) do not work with opencode in Sub Rosa: opencode gives them apply_patch, which Sub Rosa does not allow yet.";

/// The adapter's command npm puts on the `PATH`.
const ADAPTER_COMMAND: &str = "claude-agent-acp";

/// Claude Code's adapter on `path`: the `claude-agent-acp` command,
/// resolved, then its package folder (the first folder above it whose
/// manifest names the adapter, at most four levels up).
#[must_use]
pub fn adapter_on_path(path: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let found = std::env::split_paths(path?)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(ADAPTER_COMMAND))
        .find(|candidate| candidate.is_file())?
        .canonicalize()
        .ok()?;
    found.ancestors().skip(1).take(4).find_map(|dir| {
        let manifest = super::read_json(&dir.join("package.json"))?;
        (manifest.get("name").and_then(serde_json::Value::as_str) == Some(super::ADAPTER_PACKAGE))
            .then(|| dir.to_path_buf())
    })
}

/// Claude Code's adapter folder: [`super::ADAPTER_ENV`] when set, else the
/// one on `path`.
#[must_use]
pub fn adapter_dir(explicit: Option<OsString>, path: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    match explicit.filter(|value| !value.is_empty()) {
        Some(dir) => Some(PathBuf::from(dir)),
        None => adapter_on_path(path),
    }
}

/// Every engine, `env` the environment it is read in and `data_dir` the
/// app's data folder (where Sub Rosa's own runtime is installed).
pub fn detect(env: impl Fn(&str) -> Option<OsString>, data_dir: Option<&Path>) -> Vec<Detected> {
    detect_on(env, data_dir, Path::new("/"))
}

/// The same, the machine's files under `root` (a test names another).
pub fn detect_on(
    env: impl Fn(&str) -> Option<OsString>,
    data_dir: Option<&Path>,
    root: &Path,
) -> Vec<Detected> {
    let path = env("PATH");
    let hermes_ready = data_dir.is_some_and(|data| {
        data.join("hermes-runtime/hermes-agent/venv/bin/python3")
            .exists()
    });
    let hermes = Detected {
        engine: "hermes",
        available: hermes_ready,
        default: true,
        version: None,
        path: None,
        limits: None,
        reason: (!hermes_ready).then(|| {
            "Sub Rosa's agent is installed by the app at its first start: open Sub Rosa once."
                .to_string()
        }),
    };
    let claude = match adapter_dir(env(super::ADAPTER_ENV), path.as_deref()) {
        None => unavailable(
            "claude-code",
            format!(
                "Install {} with npm (its `{ADAPTER_COMMAND}` on your PATH), or name its folder in {}.",
                super::ADAPTER_PACKAGE,
                super::ADAPTER_ENV
            ),
        ),
        Some(dir) => match super::adapter_at(&dir) {
            Err(reason) => unavailable("claude-code", reason),
            Ok(adapter) => match super::node_in(env(super::NODE_ENV).as_deref(), path.as_deref()) {
                None => unavailable(
                    "claude-code",
                    format!("Install Node.js, or name it in {}.", super::NODE_ENV),
                ),
                Some(_) => Detected {
                    engine: "claude-code",
                    available: true,
                    default: false,
                    version: Some(adapter.version),
                    path: Some(dir.to_string_lossy().into_owned()),
                    reason: None,
                    limits: None,
                },
            },
        },
    };
    let opencode =
        match super::opencode::locate(env(super::opencode::BINARY_ENV).as_deref(), path.as_deref())
        {
            Err(reason) => unavailable("opencode", reason),
            Ok(found) => {
                let managed = super::opencode::managed_refusal(root);
                Detected {
                    engine: "opencode",
                    available: managed.is_none(),
                    default: false,
                    version: found.version,
                    path: Some(found.binary.to_string_lossy().into_owned()),
                    reason: managed,
                    limits: Some(OPENCODE_LIMITS.to_string()),
                }
            }
        };
    vec![hermes, claude, opencode]
}

fn unavailable(engine: &'static str, reason: String) -> Detected {
    Detected {
        engine,
        available: false,
        default: false,
        version: None,
        path: None,
        reason: Some(reason),
        limits: None,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn opencode_package(root: &Path) -> PathBuf {
        let platform = root.join("node_modules").join(format!(
            "opencode-{}-{}",
            if cfg!(target_os = "macos") {
                "darwin"
            } else {
                std::env::consts::OS
            },
            if cfg!(target_arch = "aarch64") {
                "arm64"
            } else {
                "x64"
            }
        ));
        std::fs::create_dir_all(platform.join("bin")).unwrap();
        std::fs::write(
            platform.join("package.json"),
            r#"{"name":"opencode-darwin-arm64","version":"1.19.5"}"#,
        )
        .unwrap();
        std::fs::write(platform.join("bin/opencode"), [0xcf, 0xfa, 0xed, 0xfe]).unwrap();
        platform.join("bin")
    }

    #[cfg(unix)]
    fn adapter_package(root: &Path) -> PathBuf {
        let dir = root.join("lib/node_modules/@agentclientprotocol/claude-agent-acp");
        std::fs::create_dir_all(dir.join("dist")).unwrap();
        std::fs::write(
            dir.join("package.json"),
            r#"{"name":"@agentclientprotocol/claude-agent-acp","version":"0.107.0"}"#,
        )
        .unwrap();
        std::fs::write(dir.join("dist/index.js"), "").unwrap();
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::os::unix::fs::symlink(dir.join("dist/index.js"), bin.join(ADAPTER_COMMAND)).unwrap();
        std::fs::write(bin.join("node"), "").unwrap();
        bin
    }

    /// Lot C4.5: what is installed on the PATH is found, Hermes is the
    /// default, an engine missing says what to do.
    #[test]
    #[cfg(unix)]
    fn engines_are_found_on_the_path_and_hermes_is_the_default() {
        let root = tempfile::tempdir().unwrap();
        let opencode_bin = opencode_package(root.path());
        let adapter_bin = adapter_package(root.path());
        let path = std::env::join_paths([adapter_bin, opencode_bin]).unwrap();
        let data = root.path().join("data");
        std::fs::create_dir_all(data.join("hermes-runtime/hermes-agent/venv/bin")).unwrap();
        std::fs::write(
            data.join("hermes-runtime/hermes-agent/venv/bin/python3"),
            "",
        )
        .unwrap();
        let env = |name: &str| (name == "PATH").then(|| path.clone());
        let found = detect_on(env, Some(&data), root.path());
        assert_eq!(
            found.iter().map(|d| d.engine).collect::<Vec<_>>(),
            ["hermes", "claude-code", "opencode"]
        );
        assert!(found.iter().all(|d| d.available), "{found:#?}");
        assert_eq!(found.iter().filter(|d| d.default).count(), 1);
        assert!(found[0].default);
        assert_eq!(found[1].version.as_deref(), Some("0.107.0"));
        assert_eq!(found[2].version.as_deref(), Some("1.19.5"));
        assert!(found[2]
            .limits
            .as_deref()
            .is_some_and(|l| l.contains("gpt-")));
        // A machine configuration of opencode: not available, and why.
        std::fs::create_dir_all(root.path().join("Library/Application Support/opencode")).unwrap();
        let managed = detect_on(env, Some(&data), root.path());
        assert!(!managed[2].available);
        assert!(managed[2]
            .reason
            .as_deref()
            .is_some_and(|r| r.contains("administrator")));

        let nothing = detect(|_| None, None);
        assert!(nothing.iter().all(|d| !d.available && d.reason.is_some()));
        assert!(nothing[0].default);
        assert!(!nothing[1].default && !nothing[2].default);
    }
}
