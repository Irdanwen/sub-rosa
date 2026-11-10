//! The read-only git view (lot C3.2, sixth pass): what it runs, and that it
//! runs nothing of the repository, on the repositories a jail can plant
//! (`hermes_bridge::jailed_git::planted`), plus a hooks path, an include
//! that defines a driver, and a submodule's own filter.

use serde_json::Value;

use super::git_view::{arguments, read, GitRead, REFUSED};
use crate::hermes_bridge::jailed_git::planted::{planted_repository, Plant, Planted};

fn ask(command: &str, rev: Option<&str>, path: Option<&str>) -> GitRead {
    GitRead {
        command: command.to_string(),
        rev: rev.map(str::to_string),
        path: path.map(str::to_string),
        ..GitRead::default()
    }
}

/// Every view the agent can ask, each one's answer.
fn every_view(planted: &Planted) -> Vec<Value> {
    [
        ask("status", None, None),
        ask("log", None, None),
        ask("log", Some("HEAD"), Some("a.txt")),
        ask("diff", None, None),
        ask("diff", Some("HEAD"), Some("a.txt")),
        ask("show", None, None),
        ask("show", Some("HEAD"), Some("a.txt")),
        ask("show", Some("HEAD:a.txt"), None),
        GitRead {
            cached: true,
            stat: true,
            ..ask("diff", None, None)
        },
        GitRead {
            name_only: true,
            ..ask("diff", Some("HEAD"), None)
        },
        GitRead {
            all: true,
            ..ask("log", None, None)
        },
        ask("branch", None, None),
        ask("tag", None, None),
        ask("ls-files", None, None),
        ask("blame", None, Some("a.txt")),
        GitRead {
            pattern: Some("one".to_string()),
            ..ask("grep", None, None)
        },
    ]
    .iter()
    .map(|request| read(&planted.repo, request).unwrap())
    .collect()
}

fn outputs(answers: &[Value]) -> Vec<Vec<u8>> {
    answers
        .iter()
        .map(|answer| answer.to_string().into_bytes())
        .collect()
}

#[test]
fn the_view_takes_only_its_own_arguments() {
    for (request, refused) in [
        (ask("config", None, None), true),
        (ask("log", Some("--output=/tmp/x"), None), true),
        (ask("diff", Some("HEAD;ls"), None), true),
        (ask("show", None, Some("../outside")), true),
        (ask("show", None, Some("/etc/passwd")), true),
        (ask("log", None, Some(":(attr:diff=evil)")), true),
        (ask("log", None, Some("-p")), true),
        (ask("status", Some("HEAD"), None), true),
        (ask("log", Some("HEAD~3..HEAD"), Some("src/a.rs")), false),
        (ask("show", Some("v1.2.0"), None), false),
        (ask("show", Some("HEAD:src/main.rs"), None), false),
        (ask("show", Some("HEAD:../outside"), None), true),
        (ask("show", Some("--output=x:a"), None), true),
        (ask("blame", None, None), true),
        (ask("grep", None, None), true),
        (
            GitRead {
                pattern: Some("x".repeat(201)),
                ..ask("grep", None, None)
            },
            true,
        ),
        (
            GitRead {
                pattern: Some("-e".to_string()),
                ..ask("grep", None, None)
            },
            false,
        ),
        (ask("branch", Some("HEAD"), None), true),
        (ask("push", None, None), true),
    ] {
        assert_eq!(arguments(&request).is_err(), refused, "{request:?}");
    }
    let args = arguments(&ask("diff", Some("HEAD"), Some("a.txt"))).unwrap();
    assert!(args.contains(&"--no-ext-diff".to_string()));
    assert!(args.contains(&"--no-textconv".to_string()));
    // The path comes after its separator, the revision before it.
    let separator = args.iter().position(|arg| arg == "--").unwrap();
    assert_eq!(args[separator + 1], "a.txt");
    assert!(args[..separator].contains(&"HEAD".to_string()));
}

/// Settings the view's own configuration outranks (an fsmonitor, a pager,
/// an ssh command, an external diff): each view runs and shows the
/// repository, and nothing planted runs.
#[test]
fn the_view_reads_a_repository_whose_settings_name_programs_and_runs_none() {
    let planted = planted_repository(Plant::Neutralized);
    planted.forget_marks();
    let answers = every_view(&planted);
    planted.assert_untouched(&outputs(&answers));
    let status = answers[0]["output"].as_str().unwrap();
    assert!(status.contains("a.txt"), "{answers:#?}");
    assert!(
        answers[1]["output"].as_str().unwrap().contains("one"),
        "{answers:#?}"
    );
    assert!(
        answers[3]["output"].as_str().unwrap().contains("+two"),
        "{answers:#?}"
    );
    // A pattern that looks like an option is searched as text.
    let grep = read(
        &planted.repo,
        &GitRead {
            pattern: Some("--output=/tmp/x".to_string()),
            ..ask("grep", None, None)
        },
    )
    .unwrap();
    assert_eq!(grep["exit_code"], 1, "{grep}");
}

/// A filter, a diff command and a textconv the configuration defines,
/// named by `.gitattributes` alone or by `info/attributes` too: the view
/// says it cannot read the repository, and nothing runs.
#[test]
fn the_view_refuses_a_repository_that_defines_programs_and_runs_none() {
    for plant in [Plant::ProgramsInTheTree, Plant::Programs] {
        let planted = planted_repository(plant);
        planted.forget_marks();
        let answers = every_view(&planted);
        planted.assert_untouched(&outputs(&answers));
        for answer in &answers {
            assert_eq!(answer["refused"], true, "{answer}");
            assert_eq!(answer["error"], REFUSED);
        }
    }
}

/// A hooks path full of hooks, and an include that defines a diff driver:
/// the hooks never run (the view's own `core.hooksPath` outranks), and the
/// included driver refuses the repository as one written in place does.
#[test]
fn hooks_and_an_included_driver_run_nothing() {
    let planted = planted_repository(Plant::Neutralized);
    let hooks = planted.repo.join(".git/planted-hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    for hook in [
        "post-index-change",
        "reference-transaction",
        "post-checkout",
        "pre-commit",
        "fsmonitor-watchman",
    ] {
        std::fs::copy(planted.script(), hooks.join(hook)).unwrap();
    }
    let mut config = std::fs::read_to_string(planted.repo.join(".git/config")).unwrap();
    config.push_str(&format!("[core]\n\thooksPath = {}\n", hooks.display()));
    std::fs::write(planted.repo.join(".git/config"), &config).unwrap();
    planted.forget_marks();
    let answers = every_view(&planted);
    planted.assert_untouched(&outputs(&answers));
    assert!(answers[0]["output"].as_str().unwrap().contains("a.txt"));

    let included = planted.repo.join(".git/more.cfg");
    std::fs::write(
        &included,
        format!(
            "[diff \"evil\"]\n\ttextconv = {0}\n\tcommand = {0}\n",
            planted.script().display()
        ),
    )
    .unwrap();
    config.push_str(&format!("[include]\n\tpath = {}\n", included.display()));
    std::fs::write(planted.repo.join(".git/config"), &config).unwrap();
    planted.forget_marks();
    let answers = every_view(&planted);
    planted.assert_untouched(&outputs(&answers));
    assert!(
        answers.iter().all(|answer| answer["refused"] == true),
        "{answers:#?}"
    );
}

/// A submodule whose own configuration defines a filter that its own
/// `info/attributes` names: the view never enters it, and nothing runs.
#[test]
fn a_submodules_own_filter_runs_nothing() {
    let planted = planted_repository(Plant::Neutralized);
    let source = planted.dir.path().join("subsrc");
    std::fs::create_dir_all(&source).unwrap();
    let git = |dir: &std::path::Path, args: &[&str]| {
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "protocol.file.allow=always",
                "-c",
                "user.email=t@example.test",
                "-c",
                "user.name=t",
            ])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    };
    git(&source, &["init", "-q"]);
    std::fs::write(source.join("s.txt"), "s\n").unwrap();
    git(&source, &["add", "-A"]);
    git(&source, &["commit", "-qm", "s"]);
    git(
        &planted.repo,
        &[
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.pager=cat",
            "submodule",
            "-q",
            "add",
            &source.to_string_lossy(),
            "sub",
        ],
    );
    git(
        &planted.repo,
        &["-c", "core.fsmonitor=false", "commit", "-qm", "sub"],
    );
    let modules = planted.repo.join(".git/modules/sub");
    let mut config = std::fs::read_to_string(modules.join("config")).unwrap();
    config.push_str(&format!(
        "[filter \"z\"]\n\tclean = {0}\n\tsmudge = {0}\n[core]\n\tfsmonitor = {0}\n",
        planted.script().display()
    ));
    std::fs::write(modules.join("config"), config).unwrap();
    std::fs::create_dir_all(modules.join("info")).unwrap();
    std::fs::write(modules.join("info/attributes"), "* filter=z\n").unwrap();
    std::fs::write(planted.repo.join("sub/s.txt"), "t\n").unwrap();
    planted.forget_marks();
    let answers = every_view(&planted);
    planted.assert_untouched(&outputs(&answers));
}
