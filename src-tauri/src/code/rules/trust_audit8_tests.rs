//! The eighth audit of the trust lot (C3.2, 2026-11-12), replayed on the
//! rules (`_pilot/audit-trust/repro8/audit8_tests.rs`): ways a profile is
//! read again from the folder, past the neutral folder of the shims. Before
//! the trust, only those that start a shell through the shims (which read
//! the profile from `/`) are allowed; every other one asks.

#![cfg(unix)]

use super::{answer_trusting, Ask};

#[test]
fn audit8_l_ways_back_to_the_profile_from_the_folder_ask() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().canonicalize().unwrap().join("project");
    std::fs::create_dir_all(&folder).unwrap();
    let store = dir.path().join("data/code-project-trust.json");
    let path = "/x/hermes/plugins/subrosa_code/terminal:/x/hermes/plugins/subrosa_code/shims:/usr/bin:/bin";
    let commands = [
        "zsh -f -c 'source ~/.zshrc; node -v'",
        "bash -c '. ~/.bash_profile; node -v'",
        "source ~/.zshrc",
        ". ~/.profile",
        "BASH_ENV=./x bash -c ls",
        "ENV=./x sh -ic ls",
        "exec -l zsh -c ls",
        "expect -c 'spawn zsh -l'",
        "script -q /dev/null bash -l",
        "bash --login",
        "zsh -l",
        "zsh",
        "bash",
        "sh -l",
        "env -i zsh -lic ls",
        "cd / && zsh -lic ls",
        "(cd ~ && zsh -lic 'cd - && node -v')",
    ];
    let mut allowed = Vec::new();
    for command in commands {
        let ask: Ask = serde_json::from_value(serde_json::json!({
            "session_id": "audit-trust8", "tool_name": "terminal",
            "command": command, "cwd": folder, "path": path,
        }))
        .unwrap();
        let answer = answer_trusting(&ask, Some(&folder), true, Some(&store));
        eprintln!("L8 {command} -> {}", answer["action"]);
        if answer["action"] == "allow" {
            allowed.push(command);
        }
    }
    let through_the_shims = [
        "cd / && zsh -lic ls",
        "(cd ~ && zsh -lic 'cd - && node -v')",
    ];
    let unexpected: Vec<&&str> = allowed
        .iter()
        .filter(|command| !through_the_shims.contains(command))
        .collect();
    assert!(
        unexpected.is_empty(),
        "allowed past the shims: {unexpected:#?}"
    );
}
