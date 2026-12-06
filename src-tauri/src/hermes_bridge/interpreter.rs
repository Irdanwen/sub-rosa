//! The Python that runs the app's own scripts beside the agent runtime: the
//! built-in MCP servers written into `config.yaml`, and the settings changes
//! made outside the jail (`admin_once`, ADR-0140). It is the runtime's own
//! interpreter, found from the runtime's layout on disk, the way the runtime
//! itself starts, and never the one a `PATH` happens to offer.
//!
//! Two layouts exist (`scripts/bundle-hermes-runtime.sh`, and
//! `bundle-hermes-runtime-windows.ps1` on Windows):
//! - **the bundle's launcher**: `bin/hermes` execs
//!   `python/current/bin/python3.11` (`bin\hermes.exe` and
//!   `python\current\python.exe`); the build removes `hermes-agent/venv/bin`,
//!   so nothing sits beside the launcher;
//! - **a virtual environment** (the managed install, a developer's checkout):
//!   `venv/bin/hermes` with `python3` beside it (`venv\Scripts\hermes.exe`
//!   and `python.exe`).
//!
//! The first version looked only beside the command, which only a venv has,
//! and fell back to a bare `python3`. In the app as shipped every built-in
//! server and every settings change then ran under the system's Python, which
//! lacks the runtime's packages, and which on a Mac without the developer
//! tools opens an installation prompt instead of running. So a release never
//! falls back: a runtime whose interpreter cannot be found fails closed with
//! a sentence the person can act on. Debug builds accept an explicit
//! interpreter in [`OVERRIDE_ENV`], for a runtime Sub Rosa cannot read.

use std::path::{Path, PathBuf};

use crate::domain::types::AppError;

/// Names the interpreter of a runtime whose layout Sub Rosa cannot read (a
/// `hermes` found on the `PATH`, a wrapper script). Read by debug builds only.
pub(super) const OVERRIDE_ENV: &str = "JUNE_HERMES_PYTHON";

/// Which family of layout to read. macOS and Linux share the Unix one (the
/// same build script makes both bundles); passed explicitly so the tests of
/// one machine can check the other family's layout too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Platform {
    Unix,
    Windows,
}

impl Platform {
    /// The family of the machine the app runs on.
    pub(super) const HOST: Self = if cfg!(target_os = "windows") {
        Self::Windows
    } else {
        Self::Unix
    };
}

/// Where the interpreter of the runtime `command` may stand, in the order
/// they are tried: beside the command (a venv), then the bundle's
/// `python/current` above a launcher in `bin/` (on Windows, also beside a
/// launcher at the bundle's root). Pure: nothing is read from the disk.
pub(super) fn candidates(command: &Path, platform: Platform) -> Vec<PathBuf> {
    let Some(dir) = command.parent().filter(|path| !path.as_os_str().is_empty()) else {
        return Vec::new();
    };
    let current = |root: &Path| match platform {
        Platform::Unix => root
            .join("python")
            .join("current")
            .join("bin")
            .join("python3.11"),
        Platform::Windows => root.join("python").join("current").join("python.exe"),
    };
    let mut out = match platform {
        Platform::Unix => vec![dir.join("python3"), dir.join("python")],
        Platform::Windows => vec![dir.join("python.exe")],
    };
    if dir.file_name().is_some_and(|name| name == "bin") {
        if let Some(root) = dir.parent() {
            out.push(current(root));
        }
    }
    if platform == Platform::Windows {
        out.push(current(dir));
    }
    out
}

/// The runtime's interpreter on disk: the first candidate that is a file,
/// for `command` as written, then for the file it links to (a `hermes` in
/// `~/.local/bin` is a link into a venv).
pub(super) fn find(command: &Path, platform: Platform) -> Option<PathBuf> {
    let first_file = |command: &Path| {
        candidates(command, platform)
            .into_iter()
            .find(|path| path.is_file())
    };
    first_file(command).or_else(|| {
        let real = std::fs::canonicalize(command).ok()?;
        (real != command).then(|| first_file(&real)).flatten()
    })
}

/// The interpreter for the runtime `hermes_command`. `override_python` is
/// the explicit choice of [`OVERRIDE_ENV`], honoured only when
/// `allow_override` (debug builds): a release reads the layout and nothing
/// else, and fails closed when it holds no interpreter.
pub(super) fn resolve(
    hermes_command: &str,
    platform: Platform,
    override_python: Option<&str>,
    allow_override: bool,
) -> Result<PathBuf, AppError> {
    if allow_override {
        if let Some(chosen) = override_python
            .map(str::trim)
            .filter(|chosen| !chosen.is_empty())
        {
            return Ok(PathBuf::from(chosen));
        }
    }
    find(Path::new(hermes_command), platform).ok_or_else(|| {
        eprintln!(
            "hermes: no interpreter for the runtime {hermes_command:?}; looked at {:?}{}",
            candidates(Path::new(hermes_command), platform),
            if allow_override {
                format!(" (set {OVERRIDE_ENV} to name one)")
            } else {
                String::new()
            },
        );
        missing()
    })
}

/// What a person reads when the runtime's interpreter is missing: an app
/// whose bundle lost a part, which reinstalling restores. The code is
/// `hermes_python_missing`.
pub(super) fn missing() -> AppError {
    AppError::new(
        "hermes_python_missing",
        "Your assistant's tools cannot run because files they need are missing. Reinstall Sub Rosa, then open it again.",
    )
}

/// [`resolve`] for this machine and this build.
pub(super) fn runtime_python(hermes_command: &str) -> Result<String, AppError> {
    let chosen = std::env::var(OVERRIDE_ENV).ok();
    resolve(
        hermes_command,
        Platform::HOST,
        chosen.as_deref(),
        cfg!(debug_assertions),
    )
    .map(|python| python.to_string_lossy().into_owned())
}

/// Whether `command` names an interpreter that is not a runtime's own: a
/// bare name the `PATH` would resolve, or the system's. What a rendered MCP
/// or settings command must never be; the guard below holds every rendered
/// one to it.
#[cfg(test)]
fn is_bare_or_system_python(command: &str) -> bool {
    // Either separator, whatever the host: a Windows path read on a Mac
    // is still a path.
    let bare = !command.contains(['/', '\\']);
    let system = ["/usr/bin/", "/bin/", "/System/", "/Library/Developer/"]
        .iter()
        .any(|prefix| command.starts_with(prefix));
    bare || system
}

#[cfg(test)]
mod tests {
    use super::*;

    const MISSING_CODE: &str = "hermes_python_missing";

    /// A runtime laid out on disk under a temporary folder.
    struct Fixture {
        temp: tempfile::TempDir,
        command: PathBuf,
        python: PathBuf,
    }

    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
        std::fs::write(path, "").expect("file");
    }

    /// The bundle as `bundle-hermes-runtime.sh` (macOS, Linux) or its
    /// Windows twin leaves it under `Resources/native/hermes`: a launcher in
    /// `bin/`, the interpreter in `python/current`, the source in
    /// `hermes-agent/` whose `venv/bin` was removed.
    fn bundle(platform: Platform) -> Fixture {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir
            .path()
            .join("Sub Rosa.app/Contents/Resources/native/hermes");
        let (command, python) = match platform {
            Platform::Unix => (
                root.join("bin/hermes"),
                root.join("python/current/bin/python3.11"),
            ),
            Platform::Windows => (
                root.join("bin").join("hermes.exe"),
                root.join("python").join("current").join("python.exe"),
            ),
        };
        touch(&command);
        touch(&python);
        // What else the bundle holds: none of it is an interpreter to run.
        touch(&root.join("hermes-agent/run_agent.py"));
        touch(&root.join("hermes-agent/venv/lib/python3.11/site-packages/x.py"));
        touch(&root.join("python/current/bin/pip3"));
        Fixture {
            temp: dir,
            command,
            python,
        }
    }

    /// The managed install (`hermes-runtime`) or a developer's checkout: a
    /// venv, its interpreter beside its script.
    fn venv(platform: Platform) -> Fixture {
        let dir = tempfile::tempdir().expect("tempdir");
        let source = dir.path().join("hermes-runtime/hermes-agent");
        let (command, python) = match platform {
            Platform::Unix => (
                source.join("venv/bin/hermes"),
                source.join("venv/bin/python3"),
            ),
            Platform::Windows => (
                source.join("venv").join("Scripts").join("hermes.exe"),
                source.join("venv").join("Scripts").join("python.exe"),
            ),
        };
        touch(&command);
        touch(&python);
        Fixture {
            temp: dir,
            command,
            python,
        }
    }

    fn resolved(fixture: &Fixture, platform: Platform) -> PathBuf {
        resolve(&fixture.command.to_string_lossy(), platform, None, false)
            .expect("the runtime's interpreter")
    }

    #[test]
    fn the_macos_and_linux_bundle_runs_its_own_python_3_11() {
        let bundle = bundle(Platform::Unix);
        let python = resolved(&bundle, Platform::Unix);
        assert_eq!(python, bundle.python);
        assert!(python.ends_with("native/hermes/python/current/bin/python3.11"));
    }

    #[test]
    fn the_windows_bundle_runs_its_own_python_exe() {
        let bundle = bundle(Platform::Windows);
        assert_eq!(resolved(&bundle, Platform::Windows), bundle.python);
    }

    #[test]
    fn a_windows_launcher_at_the_bundle_root_finds_the_same_python() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("native").join("hermes");
        let command = root.join("hermes.exe");
        let python = root.join("python").join("current").join("python.exe");
        touch(&command);
        touch(&python);
        assert_eq!(
            resolve(&command.to_string_lossy(), Platform::Windows, None, false)
                .expect("interpreter"),
            python
        );
    }

    #[test]
    fn a_venv_runs_the_python_beside_its_script() {
        for platform in [Platform::Unix, Platform::Windows] {
            let venv = venv(platform);
            assert_eq!(resolved(&venv, platform), venv.python, "{platform:?}");
        }
    }

    #[test]
    fn a_venv_with_only_python_runs_that_one() {
        let dir = tempfile::tempdir().expect("tempdir");
        let command = dir.path().join("venv/bin/hermes");
        let python = dir.path().join("venv/bin/python");
        touch(&command);
        touch(&python);
        assert_eq!(
            resolve(&command.to_string_lossy(), Platform::Unix, None, false).expect("python"),
            python
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_command_runs_the_python_of_the_venv_it_links_to() {
        let venv = venv(Platform::Unix);
        let local_bin = venv.temp.path().join("home/.local/bin");
        std::fs::create_dir_all(&local_bin).expect("dirs");
        let link = local_bin.join("hermes");
        std::os::unix::fs::symlink(&venv.command, &link).expect("link");
        let python = resolve(&link.to_string_lossy(), Platform::Unix, None, false)
            .expect("the venv's python");
        assert_eq!(
            std::fs::canonicalize(python).expect("real"),
            std::fs::canonicalize(&venv.python).expect("real")
        );
    }

    #[test]
    fn a_release_fails_closed_with_a_sentence_and_never_falls_back() {
        let dir = tempfile::tempdir().expect("tempdir");
        // A launcher whose interpreter is gone, a bare `hermes` from the PATH.
        let launcher = dir.path().join("native/hermes/bin/hermes");
        touch(&launcher);
        for command in [
            launcher.to_string_lossy().into_owned(),
            "hermes".to_string(),
        ] {
            for chosen in [None, Some("python3"), Some("/usr/bin/python3")] {
                let error = resolve(&command, Platform::HOST, chosen, false)
                    .expect_err("a release never falls back");
                assert_eq!(error.code, MISSING_CODE);
                assert_eq!(
                    error.message,
                    "Your assistant's tools cannot run because files they need are \
                     missing. Reinstall Sub Rosa, then open it again."
                );
            }
        }
    }

    #[test]
    fn the_missing_sentence_is_one_the_catalogs_translate() {
        // The literal reaches the screen through `messageFromError` and
        // `t()`, so it must sit in the French catalog (pnpm i18n:check).
        let sentence = missing().message;
        let french = crate::i18n::render(crate::i18n::Locale::Fr, &sentence, &[]);
        assert_ne!(french, sentence, "the sentence has no French");
    }

    #[test]
    fn a_debug_build_honours_only_an_explicit_choice() {
        let dir = tempfile::tempdir().expect("tempdir");
        let launcher = dir.path().join("bin/hermes");
        touch(&launcher);
        let command = launcher.to_string_lossy();
        assert_eq!(
            resolve(&command, Platform::Unix, Some("python3"), true).expect("explicit"),
            PathBuf::from("python3")
        );
        // Nothing chosen: no fallback in a debug build either.
        assert_eq!(
            resolve(&command, Platform::Unix, Some("  "), true)
                .expect_err("nothing chosen")
                .code,
            MISSING_CODE
        );
    }

    #[test]
    fn the_explicit_choice_wins_over_the_layout_in_a_debug_build() {
        let bundle = bundle(Platform::Unix);
        let command = bundle.command.to_string_lossy();
        assert_eq!(
            resolve(&command, Platform::Unix, Some("/opt/py/bin/python3"), true).expect("explicit"),
            PathBuf::from("/opt/py/bin/python3")
        );
        assert_eq!(
            resolve(&command, Platform::Unix, Some("/opt/py/bin/python3"), false).expect("layout"),
            bundle.python
        );
    }

    /// The release side of [`OVERRIDE_ENV`], which no test run can execute
    /// (every test builds with debug assertions on, where honouring it is
    /// right): the one production call of [`resolve`] lets the build decide,
    /// nothing else reads the variable, and no release profile turns the
    /// assertions back on. Read from the source, whitespace removed.
    #[test]
    fn a_release_never_honours_the_interpreter_override() {
        let squeeze = |text: &str| text.split_whitespace().collect::<String>();
        let source = squeeze(include_str!("interpreter.rs"));
        let production = source
            .split("#[cfg(test)]modtests{")
            .next()
            .expect("source");
        assert!(
            production.contains(
                "resolve(hermes_command,Platform::HOST,chosen.as_deref(),cfg!(debug_assertions),)"
            ),
            "runtime_python lets the build decide"
        );
        // The definition and that one call.
        assert_eq!(production.matches("resolve(").count(), 2);
        assert_eq!(production.matches("cfg!(debug_assertions)").count(), 1);
        assert_eq!(production.matches("std::env::var(OVERRIDE_ENV)").count(), 1);
        assert_eq!(production.matches("env::var").count(), 1);
        // No other file reads the variable or calls `resolve`.
        let bridge = squeeze(include_str!("../hermes_bridge.rs"));
        assert!(!bridge.contains("JUNE_HERMES_PYTHON"));
        assert!(!bridge.contains("interpreter::resolve"));
        // A release build keeps its debug assertions off: no profile, flag
        // or variable of the release build turns them on.
        let manifest = include_str!("../../Cargo.toml");
        let workflow = include_str!("../../../.github/workflows/release.yml");
        for (name, text) in [("Cargo.toml", manifest), ("release.yml", workflow)] {
            let lower = text.to_ascii_lowercase();
            for needle in ["debug-assertions", "debug_assertions"] {
                assert!(!lower.contains(needle), "{name} names {needle}");
            }
        }
    }

    /// The layout of a real build, not a fixture: point
    /// `SUBROSA_REAL_HERMES_BUNDLE` at an app's `Resources/native/hermes`
    /// (or a copy of it) and run with `--ignored`.
    #[test]
    #[ignore = "needs a built bundle in SUBROSA_REAL_HERMES_BUNDLE"]
    fn a_real_bundle_runs_its_own_python() {
        let root = PathBuf::from(
            std::env::var("SUBROSA_REAL_HERMES_BUNDLE").expect("SUBROSA_REAL_HERMES_BUNDLE"),
        );
        let (command, python) = match Platform::HOST {
            Platform::Unix => (root.join("bin/hermes"), "python/current/bin/python3.11"),
            Platform::Windows => (
                root.join("bin").join("hermes.exe"),
                r"python\current\python.exe",
            ),
        };
        let resolved = resolve(&command.to_string_lossy(), Platform::HOST, None, false)
            .expect("the bundle's interpreter");
        eprintln!("{} -> {}", command.display(), resolved.display());
        assert_eq!(resolved, root.join(python));
    }

    #[test]
    fn bare_and_system_interpreters_are_named_as_such() {
        for bad in [
            "python3",
            "python",
            "python.exe",
            "/usr/bin/python3",
            "/Library/Developer/CommandLineTools/usr/bin/python3",
        ] {
            assert!(is_bare_or_system_python(bad), "{bad}");
        }
        for own in [
            "/Applications/Sub Rosa.app/Contents/Resources/native/hermes/python/current/bin/python3.11",
            r"C:\Program Files\Sub Rosa\native\hermes\python\current\python.exe",
            "/Users/me/Library/Application Support/x/hermes-runtime/hermes-agent/venv/bin/python3",
        ] {
            assert!(!is_bare_or_system_python(own), "{own}");
        }
    }

    /// The guard: every built-in MCP server the app writes into
    /// `config.yaml`, for the runtime as shipped, runs the bundle's
    /// interpreter. Restore the old bare `python3` fallback and this fails.
    #[test]
    fn every_rendered_mcp_command_is_the_bundles_python() {
        let bundle = bundle(Platform::HOST);
        let python = super::super::hermes_python_command(&bundle.command.to_string_lossy())
            .expect("the bundle's interpreter");
        let mcp = bundle.temp.path().join("data/hermes-mcp");
        let coordinates = mcp.join("june_web_proxy.json");
        // The context server runs as the runtime's child, or (in the jail,
        // lot C4.1b) through the app's relay: the relay's script runs on
        // the same interpreter.
        let relayed = super::super::context_relay::Entry {
            port: 1,
            token: "token".into(),
            script: mcp.join("june_context_relay.py"),
        };
        for relay in [None, Some(relayed)] {
            let config = super::super::render_mcp_servers_config(
                Some(&super::super::JuneContextMcpConfig {
                    command: python.clone(),
                    script_path: mcp.join("june_context_mcp.py"),
                    database_path: mcp.join("notes.sqlite3"),
                    memory_enabled: true,
                    coordinates_path: coordinates.clone(),
                    relay,
                }),
                Some(&super::super::JuneWebMcpConfig {
                    command: python.clone(),
                    script_path: mcp.join("june_web_mcp.py"),
                    coordinates_path: coordinates.clone(),
                }),
                Some(&super::super::JuneMediaMcpConfig {
                    command: python.clone(),
                    script_path: mcp.join("june_media_mcp.py"),
                    coordinates_path: coordinates.clone(),
                }),
                Some(&super::super::JuneStudioMcpConfig {
                    command: python.clone(),
                    script_path: mcp.join("june_studio_mcp.py"),
                    coordinates_path: coordinates.clone(),
                }),
            );
            let commands: Vec<&str> = config
                .lines()
                .filter_map(|line| line.trim_start().strip_prefix("command: "))
                .collect();
            // context, personal data, web, media, studio, browser, connectors,
            // and this line's Code tools and checks (`subrosa_code`,
            // `subrosa_checks`).
            assert_eq!(commands.len(), 9, "{config}");
            for command in commands {
                let command: String = serde_json::from_str(command).expect("a quoted yaml string");
                assert!(!is_bare_or_system_python(&command), "{command}");
                assert_eq!(Path::new(&command), bundle.python);
            }
        }
    }

    /// The other half of the guard: the four configs the start writes take
    /// their interpreter from [`resolve`] and nowhere else, and the settings
    /// changes run it too. Read from the source, since those functions need
    /// a running app.
    #[test]
    fn every_built_in_server_and_settings_change_takes_the_resolved_python() {
        let bridge = include_str!("../hermes_bridge.rs");
        let production = bridge.split("\nmod tests {").next().expect("source");
        assert_eq!(
            production
                .matches("command: hermes_python_command(hermes_command)?,")
                .count(),
            4,
            "context, web, media and studio"
        );
        for config in [
            "JuneContextMcpConfig {",
            "JuneWebMcpConfig {",
            "JuneMediaMcpConfig {",
            "JuneStudioMcpConfig {",
        ] {
            assert_eq!(production.matches(config).count(), 1, "{config}");
        }
        assert!(!production.contains("default_python_command"));
        let admin = include_str!("admin_once.rs");
        // `run`, `read_on` and `sync_bundled_skills`.
        assert_eq!(admin.matches("hermes_python_command(").count(), 3);
        assert!(!admin.contains("Command::new(\"python"));
    }
}
