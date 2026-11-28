//! Pass 4 of lot C3.1 (ADR-0126, fourth addendum), after the re-audit:
//! one test per guard. Each fails when its guard is removed
//! (`_pilot/rules/mutations6.log`).

use super::decide::{decide, Call, Context, Decision};
use super::tests::Toy;
use super::{answer, session, Action, Ask, Kept, RuleSet};

fn codes(decision: &Decision) -> Vec<&'static str> {
    decision
        .judged
        .iter()
        .flat_map(|judged| judged.reasons.iter().map(|reason| reason.code))
        .collect()
}

fn asked(toy: &Toy, command: &str, code: &str) {
    for sandboxed in [true, false] {
        let decision = toy.run_with(
            &RuleSet::assemble(None, Some(&toy.root)),
            command,
            sandboxed,
        );
        assert_ne!(decision.action, Action::Allow, "{command}");
        assert!(
            codes(&decision).contains(&code),
            "{command}: want {code}, {:?}",
            decision.judged
        );
    }
}

fn allowed(toy: &Toy, command: &str) {
    let decision = toy.run(command);
    assert_eq!(
        decision.action,
        Action::Allow,
        "{command}: {:?}",
        decision.judged
    );
}

fn world() -> Toy {
    let toy = Toy::new();
    std::fs::write(toy.root.join("README.md"), "a/b\n").unwrap();
    std::fs::create_dir_all(toy.root.join("meta/objects")).unwrap();
    std::fs::create_dir_all(toy.root.join("meta/refs")).unwrap();
    toy
}

#[test]
fn naming_where_git_finds_its_repository_is_asked() {
    let toy = world();
    for command in [
        "git --git-dir=meta status",
        "git --git-dir meta status",
        "git --git-dir=meta --work-tree=. status",
        "git --work-tree=. status",
        "git --git-dir=meta log -p",
        "git --namespace=x log",
        "git --super-prefix=x/ status",
        "cd meta && git --bare log",
    ] {
        asked(&toy, command, "git_location");
    }
    asked(&toy, "git -c core.pager=x log", "git_config");
    asked(&toy, "git --config-env=core.pager=X log", "git_config");
    asked(&toy, "git --exec-path=/tmp status", "git_exec_path");
    for command in ["GIT_DIR=meta git status", "env GIT_DIR=meta git status"] {
        asked(&toy, command, "env_var");
    }
    asked(&toy, "export GIT_DIR=meta", "export");
    // `-C dir`: judged as a folder read; the runtime's environment keeps
    // git from taking a folder under another name for a repository
    // (`code::git_env`).
    allowed(&toy, "git -C src status");
    allowed(&toy, "git status");
}

fn ask_in(
    session_id: &str,
    command: &str,
    cwd: &std::path::Path,
    env_changed: &[&str],
) -> serde_json::Value {
    let ask: Ask = serde_json::from_value(serde_json::json!({
        "session_id": session_id,
        "tool_name": "terminal",
        "command": command,
        "cwd": cwd.to_string_lossy(),
        "env_changed": env_changed,
    }))
    .unwrap();
    answer(&ask, Some(cwd), false)
}

fn card_id(answer: &serde_json::Value) -> String {
    answer["card"]["card_id"].as_str().unwrap().to_string()
}

#[test]
#[cfg(unix)]
fn an_exact_request_held_for_the_session_lifts_only_the_reasons_it_showed() {
    let toy = world();
    let id = format!("pass4-reasons-{}", uuid::Uuid::new_v4().simple());
    std::fs::create_dir_all(toy.root.join("d")).unwrap();
    let command = "eval ls; touch d/x";
    let first = ask_in(&id, command, &toy.root, &[]);
    assert_eq!(first["action"], "ask");
    assert_eq!(first["card"]["session"], true, "{first}");
    assert_eq!(
        session::keep(
            &card_id(&first),
            &[],
            &crate::code::auto::authority::PersonGesture::for_tests()
        ),
        Ok(1)
    );
    assert_eq!(ask_in(&id, command, &toy.root, &[])["action"], "allow");
    // The same text, and a reason the card did not show: `d` is now a link
    // to the project's history.
    std::fs::remove_dir_all(toy.root.join("d")).unwrap();
    std::os::unix::fs::symlink(".git", toy.root.join("d")).unwrap();
    let again = ask_in(&id, command, &toy.root, &[]);
    assert_eq!(
        again["action"], "ask",
        "a held key lifted a new reason: {again}"
    );
    assert!(again["card"]["subcommands"]
        .to_string()
        .contains("protected_path"));
}

#[test]
fn some_reasons_are_never_lifted_by_an_exact_request() {
    let toy = world();
    let id = format!("pass4-never-{}", uuid::Uuid::new_v4().simple());
    // A floor and a path out of the project, shown together: the card
    // offers no "this session", and none can be kept. (Not a key: a
    // secret file is refused for a model no catalog confirms, lot C3.5.)
    let first = ask_in(&id, "eval ls; cat ~/notes.txt", &toy.root, &[]);
    assert_eq!(first["action"], "ask");
    assert_eq!(first["card"]["session"], false, "{first}");
    assert!(session::keep(
        &card_id(&first),
        &[],
        &crate::code::auto::authority::PersonGesture::for_tests()
    )
    .is_err());
    let unknown: Vec<session::Shown> = vec![("env_changed".to_string(), "PAGER".to_string())];
    assert!(!session::exact_may_be_held(&unknown));
}

#[test]
fn this_session_goes_to_the_session_whose_card_was_answered() {
    let toy = world();
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let (a, b) = (format!("pass4-A-{suffix}"), format!("pass4-B-{suffix}"));
    let command = "curl -s https://example.org/pass4";
    let card_a = ask_in(&a, command, &toy.root, &[]);
    let card_b = ask_in(&b, command, &toy.root, &[]);
    assert_ne!(card_id(&card_a), card_id(&card_b));
    let proposal = &card_a["card"]["proposals"][0];
    let kept = Kept {
        tool: proposal["tool"].as_str().unwrap().to_string(),
        pattern: proposal["pattern"].as_str().unwrap().to_string(),
        subject: proposal["subject"].as_str().unwrap().to_string(),
    };
    assert_eq!(
        session::keep(
            &card_id(&card_a),
            std::slice::from_ref(&kept),
            &crate::code::auto::authority::PersonGesture::for_tests()
        ),
        Ok(1)
    );
    assert_eq!(ask_in(&a, command, &toy.root, &[])["action"], "allow");
    assert_ne!(ask_in(&b, command, &toy.root, &[])["action"], "allow");
    // A card answers once.
    assert!(session::keep(
        &card_id(&card_a),
        &[kept],
        &crate::code::auto::authority::PersonGesture::for_tests()
    )
    .is_err());
}

#[test]
fn the_key_of_a_card_that_proposes_rules_names_the_project_and_the_folder() {
    let toy = world();
    let set = RuleSet::assemble(None, Some(&toy.root));
    let command = "curl -s https://example.org/pass4";
    let here = decide(&set, &toy.context(true), &Call::Terminal { command });
    let elsewhere = decide(
        &set,
        &Context {
            cwd: Some(toy.root.join("src")),
            ..toy.context(true)
        },
        &Call::Terminal { command },
    );
    assert!(here.keepable && elsewhere.keepable);
    assert_ne!(here.rule_key, elsewhere.rule_key);
}

#[test]
fn an_unknown_terminal_environment_asks() {
    let toy = world();
    let ask: Ask = serde_json::from_value(serde_json::json!({
        "session_id": "pass4-unknown",
        "tool_name": "terminal",
        "command": "git status",
        "cwd": toy.root.to_string_lossy(),
        "env_unknown": true,
    }))
    .unwrap();
    let out = answer(&ask, Some(&toy.root), true);
    assert_eq!(out["action"], "ask", "{out}");
    assert!(out["card"]["subcommands"]
        .to_string()
        .contains("env_unknown"));
}

#[test]
fn an_interpreter_reading_its_code_from_the_input_is_asked() {
    let toy = world();
    std::fs::write(toy.root.join("x.py"), "print(1)\n").unwrap();
    for command in [
        "python3 <<'EOF'\nprint(1)\nEOF",
        "echo 'print(1)' | python3",
        "node <<'EOF'\nconsole.log(1)\nEOF",
        "python3 /dev/stdin <<'EOF'\nprint(1)\nEOF",
        "python3 - < x.py",
        "node /dev/fd/0 < x.py",
        "bash /dev/stdin < x.py",
    ] {
        asked(&toy, command, "interpreter_input");
    }
    // A script in the project, or a module, under the jail.
    allowed(&toy, "python3 x.py");
    allowed(&toy, "python3 -m pytest -q");
}

#[test]
fn a_locale_or_a_zone_names_no_file() {
    let toy = world();
    for command in [
        "TZ=/etc/passwd date",
        "TZ=:/etc/localtime date",
        "LANG=../../x ls",
        "LC_ALL=$X ls",
        "env TZ=/etc/passwd date",
    ] {
        asked(&toy, command, "env_var");
    }
    asked(&toy, "export TZ=:/etc/localtime", "export");
    allowed(&toy, "TZ=UTC date");
    allowed(&toy, "LANG=C.UTF-8 ls");
}

#[test]
fn a_checksum_list_is_an_indirect_read() {
    let toy = world();
    for command in [
        "shasum -c sums.txt",
        "shasum --check sums.txt",
        "md5sum -c sums.txt",
        "sha256sum --che sums.txt",
        "shasum -bc sums.txt",
    ] {
        asked(&toy, command, "option_danger");
    }
    allowed(&toy, "shasum README.md");
}

#[test]
fn a_relative_link_into_the_project_is_understood() {
    let toy = world();
    std::fs::create_dir_all(toy.root.join("shared")).unwrap();
    allowed(&toy, "ln -s ../shared src/shared");
    allowed(&toy, "ln -s ../README.md src/readme");
    for command in [
        "ln -s ../missing src/m",
        "ln -s ../../.. src/up",
        "ln -s ../.git src/g",
        "ln -s ../x",
        "ln -s -t src ../shared",
    ] {
        asked(&toy, command, "link_created");
    }
}
