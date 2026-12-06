//! A release runs only a runtime it carries or installed itself (ADR-0006,
//! addendum 2026-12-06, "a runtime the app did not install"): when the
//! bundle is missing and the managed install left nothing, a release
//! refuses where a debug build still tries the person's own Hermes and the
//! `PATH`.

use std::{
    cell::Cell,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
};

use super::*;

const REFUSED_CODE: &str = "hermes_runtime_missing";

fn install_failed() -> AppError {
    AppError::new(
        "hermes_runtime_install_failed",
        "Could not set up the built-in agent runtime. Install log: /x/install.log.",
    )
}

/// A Hermes of the person's own that exists on disk, as a process of the
/// session could leave in `~/.local/bin`.
fn planted() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let command = dir.path().join(".local").join("bin").join("hermes");
    std::fs::create_dir_all(command.parent().expect("parent")).expect("dirs");
    std::fs::write(&command, "#!/bin/sh\n").expect("file");
    (dir, command)
}

#[test]
fn a_release_never_runs_a_runtime_it_did_not_install() {
    let (_dir, command) = planted();
    for install_error in [Some(install_failed()), None] {
        let asked = Cell::new(false);
        let refused = fallback_without_an_installed_runtime(install_error, false, || {
            asked.set(true);
            Some(command.clone())
        })
        .expect_err("a release refuses");
        assert!(!asked.get(), "a release looked for the person's own Hermes");
        assert_eq!(refused.code, REFUSED_CODE);
        // The translated sentence, never the install's own message (its
        // log path is English only and says nothing the person can do).
        assert_eq!(refused.message, interpreter::missing().message);
    }
}

#[test]
fn the_refusal_is_a_sentence_the_catalogs_translate() {
    let sentence = no_installed_runtime().message;
    assert_eq!(sentence, interpreter::missing().message);
    let french = crate::i18n::render(crate::i18n::Locale::Fr, &sentence, &[]);
    assert_ne!(french, sentence, "the sentence has no French");
}

#[test]
fn a_debug_build_keeps_the_developer_fallbacks() {
    let (_dir, command) = planted();
    // The person's own Hermes, whether the install failed or left nothing.
    for install_error in [Some(install_failed()), None] {
        let found =
            fallback_without_an_installed_runtime(install_error, true, || Some(command.clone()))
                .expect("user-local");
        assert_eq!(found.source, HermesCommandSource::UserLocalFallback);
        assert_eq!(found.command, command.to_string_lossy());
    }
    // None of its own: the install's error, as before.
    let error = fallback_without_an_installed_runtime(Some(install_failed()), true, || None)
        .expect_err("install error");
    assert_eq!(error.code, "hermes_runtime_install_failed");
    // No error and nothing installed: a `hermes` of the `PATH`.
    let found = fallback_without_an_installed_runtime(None, true, || None).expect("PATH");
    assert_eq!(found.source, HermesCommandSource::PathFallback);
    assert_eq!(found.command, "hermes");
}

// --- What an install lets the launch run (n1, n3) -------------------------

#[test]
fn the_launch_runs_the_managed_command_only_after_its_install_succeeded() {
    let command = Path::new("/data/hermes-runtime/hermes-agent/venv/bin/hermes");
    let managed = managed_install::after_install(Ok(()), command, true).expect("managed");
    assert_eq!(managed.source, HermesCommandSource::ManagedRuntime);
    assert_eq!(managed.command, command.to_string_lossy());
    // A succeeded install that left no command: nothing, and no error.
    assert!(matches!(
        managed_install::after_install(Ok(()), command, false),
        Err(None)
    ));
    // A failed install, whatever it left: its error, never the command.
    for exists in [true, false] {
        let Err(Some(error)) =
            managed_install::after_install(Err(install_failed()), command, exists)
        else {
            panic!("a failed install ran its command (exists = {exists})");
        };
        assert_eq!(error.code, "hermes_runtime_install_failed");
    }
}

#[test]
fn an_install_succeeds_only_when_its_installer_did_and_left_its_command() {
    let log = Path::new("/data/hermes-runtime/install.log");
    assert!(managed_install::install_outcome(true, true, log).is_ok());
    for (installer, command) in [(false, true), (false, false), (true, false)] {
        let error = managed_install::install_outcome(installer, command, log)
            .expect_err("an install that did not finish");
        assert_eq!(error.code, "hermes_runtime_install_failed");
        assert!(error.message.contains("/data/hermes-runtime/install.log"));
    }
}

// --- The marker (n2, B1) ---------------------------------------------------

/// A data folder whose managed runtime has its command, and, if given, a
/// marker naming `commit` and `patches`; its runtime folder.
fn managed_tree(data: &Path, marker: Option<(&str, &str)>) -> PathBuf {
    let runtime_dir = data.join("hermes-runtime");
    let command = runtime_layout::managed(&runtime_dir).command;
    std::fs::create_dir_all(command.parent().expect("bin")).expect("dirs");
    std::fs::write(&command, "#!/bin/sh\n").expect("command");
    std::fs::create_dir_all(runtime_dir.join(managed_install::PYTHON_DIR)).expect("python");
    if let Some((commit, patches)) = marker {
        std::fs::write(
            runtime_dir.join(managed_install::MARKER),
            format!(r#"{{"commit":"{commit}","patches":"{patches}"}}"#),
        )
        .expect("marker");
    }
    runtime_dir
}

#[test]
fn the_managed_runtime_is_taken_only_with_its_marker_at_the_pin() {
    for (marker, what) in [
        (None, "no marker"),
        (Some(("0000", HERMES_MANAGED_PATCHES)), "another commit"),
        (
            Some((HERMES_AGENT_INSTALL_COMMIT, "cron-shadow")),
            "older patches",
        ),
    ] {
        let data = tempfile::tempdir().expect("tempdir");
        managed_tree(data.path(), marker);
        assert!(
            runtime_layout::installed_at(None, None, Some(data.path())).is_none(),
            "{what}: a managed tree was taken"
        );
    }
    let data = tempfile::tempdir().expect("tempdir");
    let runtime_dir = managed_tree(
        data.path(),
        Some((HERMES_AGENT_INSTALL_COMMIT, HERMES_MANAGED_PATCHES)),
    );
    let installed =
        runtime_layout::installed_at(None, None, Some(data.path())).expect("at the pin");
    assert_eq!(installed.from, runtime_layout::InstalledFrom::Managed);
    assert_eq!(
        installed.command,
        runtime_layout::managed(&runtime_dir).command
    );
}

/// A runtime installed before its venv was built on its own CPython (its
/// marker lists the patches of then) is reinstalled, not kept.
#[cfg(not(target_os = "windows"))]
#[test]
fn a_runtime_installed_before_its_own_python_is_reinstalled() {
    let data = tempfile::tempdir().expect("tempdir");
    let runtime_dir = managed_tree(
        data.path(),
        Some((
            HERMES_AGENT_INSTALL_COMMIT,
            "cron-shadow,ws-origin,service-label",
        )),
    );
    assert!(!headless::runtime_current(&runtime_dir));
    assert!(runtime_layout::installed_at(None, None, Some(data.path())).is_none());
    assert!(HERMES_MANAGED_PATCHES
        .split(',')
        .any(|patch| patch == "own-python"));
}

#[test]
fn a_reinstall_starts_without_the_marker_of_the_last_install() {
    // At the pin, the command gone missing: the tree is kept for the
    // installer, the marker is not, and until a new one is written the
    // tree is not taken, whatever the installer leaves.
    let data = tempfile::tempdir().expect("tempdir");
    let runtime_dir = managed_tree(
        data.path(),
        Some((HERMES_AGENT_INSTALL_COMMIT, HERMES_MANAGED_PATCHES)),
    );
    assert!(runtime_layout::installed_at(None, None, Some(data.path())).is_some());
    managed_install::prepare_reinstall(&runtime_dir).expect("prepared");
    assert!(!runtime_dir.join(managed_install::MARKER).exists());
    assert!(
        runtime_layout::managed(&runtime_dir).command.exists(),
        "the tree at the pin is kept"
    );
    assert!(runtime_dir.join(managed_install::PYTHON_DIR).exists());
    assert!(
        runtime_layout::installed_at(None, None, Some(data.path())).is_none(),
        "a tree without its new marker was taken"
    );

    // Not at the pin: the tree and its interpreter go too.
    let data = tempfile::tempdir().expect("tempdir");
    let runtime_dir = managed_tree(data.path(), Some(("0000", HERMES_MANAGED_PATCHES)));
    managed_install::prepare_reinstall(&runtime_dir).expect("prepared");
    assert!(!runtime_dir.join(managed_install::MARKER).exists());
    assert!(!runtime_dir.join("hermes-agent").exists());
    assert!(!runtime_dir.join(managed_install::PYTHON_DIR).exists());

    // Nothing there yet: the folder is made.
    let data = tempfile::tempdir().expect("tempdir");
    let runtime_dir = data.path().join("hermes-runtime");
    managed_install::prepare_reinstall(&runtime_dir).expect("prepared");
    assert!(runtime_dir.is_dir());
}

// --- One install at a time (B2) --------------------------------------------

#[tokio::test]
async fn one_install_at_a_time_and_the_second_caller_finds_the_first_ones() {
    let (lock, installed, running, runs, overlapped) = (
        &tokio::sync::Mutex::new(()),
        &AtomicBool::new(false),
        &AtomicUsize::new(0),
        &AtomicUsize::new(0),
        &AtomicBool::new(false),
    );
    let turn = move || {
        managed_install::install_once(
            lock,
            move || {
                installed
                    .load(SeqCst)
                    .then_some("the first install's runtime")
            },
            move || async move {
                runs.fetch_add(1, SeqCst);
                if running.fetch_add(1, SeqCst) > 0 {
                    overlapped.store(true, SeqCst);
                }
                for _ in 0..16 {
                    tokio::task::yield_now().await;
                }
                installed.store(true, SeqCst);
                running.fetch_sub(1, SeqCst);
                Ok(())
            },
        )
    };
    let (first, second) = tokio::join!(turn(), turn());
    assert!(!overlapped.load(SeqCst), "two installs ran at once");
    assert_eq!(runs.load(SeqCst), 1, "the second caller installed again");
    let mut ran = 0;
    let mut found = 0;
    for outcome in [first, second] {
        match outcome {
            managed_install::InstallTurn::Ran(result) => {
                assert!(result.is_ok());
                ran += 1;
            }
            managed_install::InstallTurn::Installed(runtime) => {
                assert_eq!(runtime, "the first install's runtime");
                found += 1;
            }
        }
    }
    assert_eq!((ran, found), (1, 1));
}

// --- The managed runtime's own interpreter (M1) -----------------------------

/// The Unix installer builds the venv on a CPython of the runtime's own
/// folder, as the Windows one does: nothing of uv's or Python's setting
/// comes from the environment, uv finds and installs a CPython only in
/// `hermes-runtime/python`, and the install fails, before its marker, when
/// the venv's interpreter lies anywhere else.
#[test]
fn the_unix_installer_builds_the_venv_on_its_own_python() {
    let script = MANAGED_HERMES_INSTALL_SCRIPT;
    let at = |needle: &str| {
        script
            .find(needle)
            .unwrap_or_else(|| panic!("the script lacks {needle:?}"))
    };
    let own_dir = format!(
        r#"python_dir="$runtime_dir/{}""#,
        managed_install::PYTHON_DIR
    );
    let first_stage = at("run_stage venv\n");
    let unset = at(r#"unset "$inherited""#);
    let case = &script[at("for inherited in $(compgen -e); do")..unset];
    for pattern in [
        "UV_*",
        "PYTHON*",
        "VIRTUAL_ENV",
        "CONDA_PREFIX",
        "TERMUX_VERSION",
        "PREFIX",
    ] {
        assert!(case.contains(pattern), "{pattern} is inherited");
    }
    let mut last = unset;
    for setting in [
        own_dir.as_str(),
        "export UV_NO_CONFIG=1\n",
        "export UV_PYTHON_INSTALL_DIR=\"$python_dir\"\n",
        "export UV_PYTHON_PREFERENCE=only-managed\n",
        "export UV_PYTHON_INSTALL_BIN=0\n",
        "export UV_LINK_MODE=copy\n",
    ] {
        let found = at(setting);
        assert_eq!(script.matches(setting).count(), 1, "{setting}");
        assert!(found < first_stage, "{setting} comes after the first stage");
        if found > unset {
            assert!(found > last, "{setting} out of order");
            last = found;
        }
    }
    assert!(
        at(&own_dir) < unset,
        "the folder is named before the settings"
    );
    for setting in ["UV_PYTHON_INSTALL_DIR", "UV_PYTHON_PREFERENCE"] {
        assert_eq!(script.matches(setting).count(), 1, "{setting} is set again");
    }
    // No interpreter is named to uv or to the upstream installer.
    assert!(!script.contains("--python"));
    assert!(!script.contains("UV_PYTHON="));
    // The venv is checked as soon as it exists, and again just before the
    // marker, which is written last.
    assert!(script.contains("run_stage venv\ncheck_own_python\n"));
    let check = script.rfind("check_own_python\n").expect("the last check");
    let marker = at(r#"cat > "$runtime_dir/runtime.json""#);
    assert!(script[check..marker].trim() == "check_own_python");
    let body = &script[at("check_own_python() {")..at("\n}\n")];
    for needle in [
        r#"own="$(cd -P "$python_dir" && pwd)""#,
        "os.path.realpath(sys.executable)",
        "os.path.realpath(sys.base_prefix)",
        r#""$own"/*) ;;"#,
        "return 1",
    ] {
        assert!(body.contains(needle), "the check lacks {needle:?}");
    }
    // The Windows installer's interpreter folder is the same one.
    assert!(include_str!("managed_install.ps1").contains(&format!(
        r#"Join-Path $runtimeDir "{}""#,
        managed_install::PYTHON_DIR
    )));
}

// --- The source guard (B3) ---------------------------------------------------

/// The crate's Rust sources, test files left out, and each file's text cut
/// before its `#[cfg(test)] mod tests` block.
fn production_sources() -> Vec<(PathBuf, String)> {
    fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("source folder").flatten() {
            let path = entry.path();
            if path.is_dir() {
                if path.file_name().is_some_and(|name| name != "tests") {
                    rust_files(&path, out);
                }
            } else if path.extension().is_some_and(|ext| ext == "rs")
                && !path.to_string_lossy().ends_with("tests.rs")
            {
                out.push(path);
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&root, &mut files);
    assert!(files.len() > 100, "{} files", files.len());
    files
        .into_iter()
        .map(|file| {
            let text = std::fs::read_to_string(&file).expect("source");
            let production = text
                .split("#[cfg(test)]\nmod tests {")
                .next()
                .expect("text")
                .to_string();
            (
                file.strip_prefix(&root).unwrap_or(&file).to_path_buf(),
                production,
            )
        })
        .collect()
}

fn squeeze(text: &str) -> String {
    text.split_whitespace().collect()
}

/// The expression given to `command:` from `at`, up to its comma.
fn command_expression(text: &str, at: usize) -> &str {
    let start = at + text[at..].find("command:").expect("a command field") + "command:".len();
    let mut depth = 0i32;
    for (offset, c) in text[start..].char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth == 0 => return &text[start..start + offset],
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => return &text[start..start + offset],
            _ => {}
        }
    }
    &text[start..]
}

/// No command in production is a name for the `PATH` to resolve: every
/// `HermesCommandResolution` the crate builds outside the debug branch of
/// `fallback_without_an_installed_runtime` takes its command from a path,
/// with no literal in it. Whatever it is labelled.
#[test]
fn a_release_command_is_always_a_path() {
    let mut paths = 0;
    let mut bare = Vec::new();
    for (file, text) in production_sources() {
        let text = squeeze(&text);
        // The debug branch of the fallback: past the release's refusal.
        let debug_branch = text
            .find("fnfallback_without_an_installed_runtime(")
            .map(|start| {
                let refused = start
                    + text[start..]
                        .find("returnErr(no_installed_runtime());}")
                        .expect("the release refuses first");
                let end = start
                    + text[start..]
                        .find("fnno_installed_runtime()")
                        .expect("next");
                refused..end
            });
        for (at, _) in text.match_indices("HermesCommandResolution{") {
            let before = &text[..at];
            if before.ends_with("struct") || before.ends_with("->") {
                continue;
            }
            let expression = command_expression(&text, at);
            let in_debug = debug_branch
                .as_ref()
                .is_some_and(|range| range.contains(&at));
            if expression.contains('"') || !expression.ends_with(".to_string_lossy().into_owned()")
            {
                bare.push((file.clone(), expression.to_string(), in_debug));
            } else {
                paths += 1;
            }
        }
    }
    assert!(paths >= 3, "{paths} commands from a path");
    assert_eq!(
        bare,
        vec![(
            PathBuf::from("hermes_bridge.rs"),
            r#""hermes".to_string()"#.to_string(),
            true
        )],
        "a command that is not a path, outside the debug fallback"
    );
}

/// Wherever the crate runs a managed install script, the function returns
/// the outcome of that installer's own exit status: a failed installer is
/// never an install that succeeded.
#[test]
fn every_managed_installer_answers_with_its_exit_status() {
    let mut installers = 0;
    for (file, text) in production_sources() {
        for (at, _) in text.match_indices("MANAGED_HERMES_INSTALL_SCRIPT") {
            let line_start = text[..at].rfind('\n').map_or(0, |n| n + 1);
            let line = text[line_start..].lines().next().unwrap_or("").trim_start();
            if line.starts_with("const ") || line.starts_with("//") {
                continue;
            }
            installers += 1;
            let end = at
                + text[at..]
                    .find("\n}\n")
                    .unwrap_or_else(|| panic!("{}: the end of the installer", file.display()));
            let body = squeeze(&text[at..end]);
            let status = body
                .rfind(".status()")
                .unwrap_or_else(|| panic!("{}: the installer is not waited for", file.display()));
            let after = &body[status..];
            assert!(
                after.ends_with(
                    r#"managed_install::install_outcome(status.success(),hermes_venv_command(&install_dir.join("venv")).exists(),&install_log,)"#
                ),
                "{}: the installer's status is not its answer: {after}",
                file.display()
            );
            assert!(!after.contains("return"), "{}: {after}", file.display());
        }
    }
    assert_eq!(installers, 2, "the Unix and the Windows installers");
}

/// The launch hands the build's answer and the install's own result on: one
/// call of the fallback, with `cfg!(debug_assertions)`, after the managed
/// runtime was refused with the result the install gave; in the fallback a
/// release returns before anything is looked for; and nothing else in the
/// crate reaches the person's own Hermes or the `PATH`.
#[test]
fn the_launch_lets_the_build_decide_the_fallback() {
    let bridge = squeeze(include_str!("../hermes_bridge.rs"));
    let production = bridge
        .split("#[cfg(test)]modtests{")
        .next()
        .expect("source");
    for (expected, count) in [
        (
            "managed_install::InstallTurn::Ran(installed)=>installed,};matchmanaged_install::after_install(installed,&managed_command,managed_command.exists()){Ok(managed)=>Ok(managed),Err(install_error)=>fallback_without_an_installed_runtime(install_error,cfg!(debug_assertions),user_local_hermes_command,),}",
            1,
        ),
        ("fallback_without_an_installed_runtime(", 2),
        ("managed_install::after_install(", 1),
        ("user_local_hermes_command", 2),
        ("HermesCommandSource::UserLocalFallback", 1),
        ("HermesCommandSource::PathFallback", 1),
    ] {
        assert_eq!(production.matches(expected).count(), count, "{expected}");
    }
    let body = production
        .split("fnfallback_without_an_installed_runtime(")
        .nth(1)
        .expect("definition");
    let body = &body[..body
        .find("fnno_installed_runtime()")
        .expect("the next function")];
    let refused = body
        .find("if!debug{")
        .expect("the release branch opens the function");
    let returned = body
        .find("returnErr(no_installed_runtime());}")
        .expect("the release refuses");
    let looked = body.find("user_local()").expect("the debug fallback");
    assert!(refused < returned && returned < looked, "{body}");
    assert!(!body[refused..returned].contains("user_local"));
    assert!(!body[refused..returned].contains("Ok("));

    for (file, text) in production_sources() {
        if file == Path::new("hermes_bridge.rs") {
            continue;
        }
        for name in [
            "user_local_hermes_command",
            "UserLocalFallback",
            "PathFallback",
        ] {
            assert!(!text.contains(name), "{} names {name}", file.display());
        }
    }
}
