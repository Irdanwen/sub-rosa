//! A release runs only a runtime it carries or installed itself (ADR-0006,
//! addendum 2026-12-06, "a runtime the app did not install"): when the
//! bundle is missing and the managed install left nothing, a release
//! refuses where a debug build still tries the person's own Hermes and the
//! `PATH`.

use std::{
    cell::Cell,
    path::{Path, PathBuf},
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

/// The release side, which no test run executes (every test builds with
/// debug assertions on): the launch hands the build's answer to the one
/// fallback, runs a managed runtime only after its own install succeeded,
/// and nothing else in the crate reaches the person's own Hermes or the
/// `PATH`. Read from the source, whitespace removed.
#[test]
fn the_launch_lets_the_build_decide_the_fallback() {
    let squeeze = |text: &str| text.split_whitespace().collect::<String>();
    let bridge = squeeze(include_str!("../hermes_bridge.rs"));
    let production = bridge
        .split("#[cfg(test)]modtests{")
        .next()
        .expect("source");
    for (expected, count) in [
        // The managed runtime only once the app installed it.
        (
            "letinstalled=install_managed_hermes_runtime(app,hermes_home).await;ifinstalled.is_ok()&&managed_command.exists(){",
            1,
        ),
        // The build decides, in the one call of the fallback.
        (
            "fallback_without_an_installed_runtime(installed.err(),cfg!(debug_assertions),user_local_hermes_command,)",
            1,
        ),
        ("fallback_without_an_installed_runtime(", 2),
        // The definition and that argument: no other way to it.
        ("user_local_hermes_command", 2),
        ("HermesCommandSource::UserLocalFallback", 1),
        ("HermesCommandSource::PathFallback", 1),
    ] {
        assert_eq!(production.matches(expected).count(), count, "{expected}");
    }
    // In the fallback, a release returns before anything is looked for.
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

    // No other file of the crate reaches the user-local Hermes.
    fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("source folder").flatten() {
            let path = entry.path();
            if path.is_dir() {
                rust_files(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                out.push(path);
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&root, &mut files);
    assert!(files.len() > 100, "{} files", files.len());
    let this = Path::new("hermes_bridge").join("release_runtime_tests.rs");
    for file in files {
        let relative = file.strip_prefix(&root).unwrap_or(&file).to_path_buf();
        if relative == Path::new("hermes_bridge.rs") || relative == this {
            continue;
        }
        let source = std::fs::read_to_string(&file).expect("source");
        for name in [
            "user_local_hermes_command",
            "UserLocalFallback",
            "PathFallback",
        ] {
            assert!(
                !source.contains(name),
                "{} names {name}",
                relative.display()
            );
        }
    }
}
