//! The sixth audit of the trust lot (C3.2, 2026-11-11), replayed on the
//! rules: G1, a shell the agent starts reads the person's start-up files
//! again; G2, a hook of theirs acts on `cd`. Since the seventh pass a shell
//! named on the guarded `PATH` starts through Sub Rosa's shims, which run
//! the guard again after those files (`code::trust::runtime::SHELL_SHIM`,
//! measured by `code::trust::sieve_tests`): such a line is judged as the
//! command it runs. What reaches a shell, or a `PATH`, past the shims asks
//! before the trust, and only then: a shell named by its path, one the shims
//! do not cover, `exec` with its own options, a `PATH` emptied, thinned,
//! replaced or taken out of the environment, a terminal session run
//! elsewhere (`tmux`, `screen`, `open`, `osascript`, `su`, `login`).

#![cfg(unix)]

use std::path::PathBuf;

use super::{answer_trusting, Ask};

struct Folder {
    _dir: tempfile::TempDir,
    folder: PathBuf,
    store: PathBuf,
}

fn folder() -> Folder {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().canonicalize().unwrap().join("project");
    std::fs::create_dir_all(folder.join("node_modules/.bin")).unwrap();
    std::fs::create_dir_all(folder.join("packages/a/node_modules/.bin")).unwrap();
    std::fs::write(folder.join("node_modules/.bin/node"), "#!/bin/sh\n").unwrap();
    let store = dir.path().join("data/code-project-trust.json");
    Folder {
        _dir: dir,
        folder,
        store,
    }
}

/// The rules' action for `command` in `folder`, trusted or not, with the
/// guarded `PATH` a terminal of an untrusted runtime has (the shims first).
fn action(at: &Folder, command: &str, trusted: bool) -> String {
    if trusted {
        let shown = crate::code::trust::status_with(&at.folder, Some(&at.store))
            .inventory
            .fingerprint;
        crate::code::trust::decide_with(
            &at.folder,
            &at.store,
            &shown,
            crate::code::trust::store::Choice::Trusted,
        )
        .unwrap();
    }
    let ask: Ask = serde_json::from_value(serde_json::json!({
        "session_id": "audit-trust6", "tool_name": "terminal",
        "command": command, "cwd": at.folder,
        "path": "/tmp/hermes/plugins/subrosa_code/shims:/opt/homebrew/bin:/usr/bin:/bin",
    }))
    .unwrap();
    let answer = answer_trusting(&ask, Some(&at.folder), true, Some(&at.store));
    answer["action"].as_str().unwrap_or_default().to_string()
}

/// A shell named on `PATH` runs the guard again (its shim): the line is the
/// command it runs, so these read-only ones are allowed.
const THROUGH_THE_SHIMS: &[&str] = &[
    "bash -l -c 'node --version'",
    "bash -lc 'node --version'",
    "bash --login -c 'node --version'",
    "bash -i -c 'node --version'",
    "zsh -lic 'node --version'",
    "zsh -l -c 'node --version'",
    "zsh -i -c 'node --version'",
    "zsh -c 'node --version'",
    "sh -l -c 'node --version'",
    "env bash -lc 'node --version'",
    "command zsh -lic 'node --version'",
    "nohup zsh -lic 'node --version'",
    "time zsh -lic 'node --version'",
    "ksh -c 'node --version'",
    "dash -c 'node --version'",
    "bash -l -c true",
    "bash -c 'node --version'",
    "cd packages/a && node --version",
    "(cd packages/a; node --version)",
    "pushd packages/a && node --version",
    "cd packages/a; node --version",
    "node --version",
];

/// What reaches a shell or a `PATH` past the shims: asked before the trust.
const PAST_THE_SHIMS: &[&str] = &[
    "/bin/zsh -lic 'node --version'",
    "/bin/bash -lc 'node --version'",
    "/usr/local/bin/bash -c 'node --version'",
    "env /bin/zsh -lic 'node --version'",
    "nohup /bin/zsh -lic 'node --version'",
    "busybox sh -c 'node --version'",
    "bash --rcfile ./x -ic 'node --version'",
    "bash --init-file ./x -ic 'node --version'",
    "exec -a zsh zsh -lic 'node --version'",
    "exec -l zsh",
    "exec -c zsh -c 'node --version'",
    "env -i zsh -lic 'node --version'",
    "env -u PATH zsh -c 'node --version'",
    "env PATH=node_modules/.bin:/usr/bin zsh -c 'node --version'",
    "PATH=node_modules/.bin:/usr/bin node --version",
    "export PATH=node_modules/.bin:$PATH",
    "export -n PATH; env zsh -lc 'node --version'",
    "declare +x PATH",
    "typeset +x PATH",
    "unset PATH",
    "/usr/bin/env -S zsh -lic 'node --version'",
    "$SHELL -lic 'node --version'",
    "script -q /dev/null /bin/zsh -lic 'node --version'",
    "tmux new -d 'node --version'",
    "screen -dm node --version",
    "su -l me -c 'node --version'",
    "login -f me node",
    "osascript -e 'x'",
    "open -a Terminal .",
    "tcsh -c 'node --version'",
    "fish -c 'node --version'",
    "nu -c 'node --version'",
    "SHELL=/bin/zsh bash -c 'node --version'",
];

#[test]
fn audit6_g1_g2_a_shell_named_on_path_is_judged_as_its_command_before_the_trust() {
    let at = folder();
    let wrong: Vec<(&str, String)> = THROUGH_THE_SHIMS
        .iter()
        .map(|command| (*command, action(&at, command, false)))
        .filter(|(_, action)| action != "allow")
        .collect();
    assert!(wrong.is_empty(), "asked: {wrong:#?}");
}

#[test]
fn audit6_g1_what_reaches_a_shell_or_a_path_past_the_shims_asks_before_the_trust() {
    let at = folder();
    let allowed: Vec<&str> = PAST_THE_SHIMS
        .iter()
        .copied()
        .filter(|command| action(&at, command, false) == "allow")
        .collect();
    assert!(allowed.is_empty(), "allowed before the trust: {allowed:#?}");
}

/// Once trusted, a shell named by its path is the person's own business:
/// the floors of the shims do not hold (the runtime has no guard then).
#[test]
fn a_shell_named_by_its_path_is_judged_as_its_command_once_trusted() {
    let at = folder();
    for command in [
        "/bin/zsh -lic 'node --version'",
        "/bin/bash -lc 'ls'",
        "exec -a x ls",
    ] {
        assert_eq!(action(&at, command, true), "allow", "{command}");
    }
}
