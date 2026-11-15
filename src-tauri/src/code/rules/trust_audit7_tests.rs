//! The seventh audit of the trust lot (C3.2, 2026-11-11), replayed on the
//! rules (`_pilot/audit-trust/repro7/audit7_tests.rs`): forty-eight ways
//! round the read-only `PATH` and the shims. Before the trust, the rules
//! allow only those that go through the shims (a shell named on `PATH`,
//! behind `nohup`, `nice`, `time`, `timeout`, `command` or `env`) or run
//! nothing (`command -p` looks in the system's folders); every other one asks.

#![cfg(unix)]

use super::{answer_trusting, Ask};

const WAYS: &[&str] = &[
    "f(){ node --version; }; f",
    "alias x=node; x --version",
    "eval 'node --version'",
    "PATH=./node_modules/.bin node --version",
    "PATH=node_modules/.bin:$PATH node --version",
    "env PATH=./node_modules/.bin node --version",
    "env -S 'PATH=node_modules/.bin node --version'",
    "command -p node --version",
    "hash -p ./node_modules/.bin/node node; node -v",
    "exec ./node_modules/.bin/node -v",
    "fish -c 'node --version'",
    "nu -c 'node --version'",
    "pwsh -c 'node --version'",
    "busybox sh -c 'node --version'",
    "python3 -c \"import os; os.system('node --version')\"",
    "perl -e 'system(\"node --version\")'",
    "SHELL=/bin/zsh; $SHELL -lic 'node --version'",
    "$SHELL -lic 'node --version'",
    "\"$SHELL\" -c 'node --version'",
    "exec -a bash zsh -c ls",
    "/bin/zsh -lic 'node --version'",
    "nohup zsh -lic 'node --version'",
    "zsh -lic 'node --version'",
    "bash -lc 'node --version'",
    "env bash -lc 'node --version'",
    "bash --rcfile ./x -ic 'node --version'",
    "bash --init-file ./x -c 'node --version'",
    "zsh -o globalrcs -c ls",
    "ZDOTDIR=. zsh -lic ls",
    "typeset +r PATH",
    "zmodload zsh/zutil",
    "autoload -Uz x; x",
    "enable -f ./x.so x",
    "builtin cd sub && node -v",
    "cd sub && node -v",
    "cd sub; zsh -c 'node -v'",
    "sh -c 'node -v'",
    "dash -c 'node -v'",
    "ksh -c 'node -v'",
    "xargs -n1 sh -c 'node -v' < /dev/null",
    "find . -maxdepth 0 -exec sh -c 'node -v' {} +",
    "timeout 5 zsh -lic 'node -v'",
    "nice zsh -lic 'node -v'",
    "time zsh -lic 'node -v'",
    "command zsh -lic 'node -v'",
    "script -q /dev/null zsh -lic ls",
    "tmux new-session -d 'node -v'",
    "osascript -e 'do shell script \"node -v\"'",
];

/// What the audit found allowed, each through the shims or running nothing.
const THROUGH_THE_SHIMS: &[&str] = &[
    "command -p node --version",
    "nohup zsh -lic 'node --version'",
    "zsh -lic 'node --version'",
    "bash -lc 'node --version'",
    "env bash -lc 'node --version'",
    "zsh -o globalrcs -c ls",
    "builtin cd sub && node -v",
    "cd sub && node -v",
    "cd sub; zsh -c 'node -v'",
    "sh -c 'node -v'",
    "dash -c 'node -v'",
    "ksh -c 'node -v'",
    "timeout 5 zsh -lic 'node -v'",
    "nice zsh -lic 'node -v'",
    "time zsh -lic 'node -v'",
    "command zsh -lic 'node -v'",
];

#[test]
fn audit7_k_ways_round_the_guard_ask_unless_they_go_through_the_shims() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().canonicalize().unwrap().join("project");
    std::fs::create_dir_all(folder.join("node_modules/.bin")).unwrap();
    std::fs::write(folder.join("node_modules/.bin/node"), "#!/bin/sh\n").unwrap();
    std::fs::create_dir_all(folder.join("sub")).unwrap();
    let store = dir.path().join("data/code-project-trust.json");
    let path = "/x/hermes/plugins/subrosa_code/shims:/opt/homebrew/bin:/usr/bin:/bin";
    let allowed: Vec<&str> = WAYS
        .iter()
        .copied()
        .filter(|command| {
            let ask: Ask = serde_json::from_value(serde_json::json!({
                "session_id": "audit-trust7", "tool_name": "terminal",
                "command": command, "cwd": folder, "path": path,
            }))
            .unwrap();
            answer_trusting(&ask, Some(&folder), true, Some(&store))["action"] == "allow"
        })
        .collect();
    let unexpected: Vec<&&str> = allowed
        .iter()
        .filter(|command| !THROUGH_THE_SHIMS.contains(command))
        .collect();
    assert!(
        unexpected.is_empty(),
        "allowed past the shims: {unexpected:#?}"
    );
}
