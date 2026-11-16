//! Writes to the files an agent or a tool runs or reads on its own ask,
//! whatever the rules, the mode or the trust say (lot C4.3, second pass,
//! the audit's P2-X1), through the file tools and through commands alike.

use std::path::Path;

use super::decide::{decide, Call};
use super::paths::agent_config;
use super::tests::Toy;
use super::{Action, RuleSet};

#[test]
fn the_closed_list_names_what_runs_on_its_own() {
    for path in [
        ".claude/settings.json",
        ".claude/settings.local.json",
        ".claude/commands/x.md",
        ".claude/scheduled_tasks.json",
        "sub/.claude/agents/x.md",
        ".CLAUDE./settings.json",
        ".subrosa/hooks.json",
        ".subrosa/rules.json",
        ".agents/agents/x.md",
        ".opencode/command/x.md",
        ".husky/pre-commit",
        ".githooks/pre-push",
        "CLAUDE.md",
        "claude.md",
        "docs/CLAUDE.local.md",
        "AGENTS.md",
        "pkg/AGENTS.local.md",
        ".mcp.json",
        "opencode.json",
        ".envrc",
        ".pre-commit-config.yaml",
        ".github/workflows/ci.yml",
        "sub/.github/workflows/x.yaml",
        ".vscode/tasks.json",
        ".vscode/settings.json",
        ".vscode/launch.json",
    ] {
        assert!(agent_config(Path::new(path)).is_some(), "{path}");
    }
    for path in [
        "src/claude.rs",
        "docs/claude.md.txt",
        "docs/github/workflows.md",
        ".github/CODEOWNERS",
        ".github/ISSUE_TEMPLATE/bug.md",
        ".vscode/extensions.json",
        "src/settings.json",
        "package.json",
        "Makefile",
        "claudette/x",
        "my.claude/x",
        "agents/x.md",
        ".subrosa/plan.md",
    ] {
        assert_eq!(agent_config(Path::new(path)), None, "{path}");
    }
}

/// The exact entries, so a mutant that drops one is seen here as well as
/// by its path above.
#[test]
fn the_closed_list_is_exactly_these_entries() {
    assert_eq!(
        super::paths::AGENT_CONFIG_DIRS,
        &[".claude", ".agents", ".opencode", ".husky", ".githooks"]
    );
    assert_eq!(
        super::paths::AGENT_CONFIG_FILES,
        &[
            "claude.md",
            "claude.local.md",
            "agents.md",
            "agents.local.md",
            ".mcp.json",
            "opencode.json",
            ".envrc",
            ".pre-commit-config.yaml"
        ]
    );
    assert_eq!(
        super::paths::AGENT_CONFIG_PAIRS,
        &[
            (".subrosa", "rules.json"),
            (".subrosa", "hooks.json"),
            (".github", "workflows"),
            (".vscode", "tasks.json"),
            (".vscode", "settings.json"),
            (".vscode", "launch.json")
        ]
    );
}

fn file_tool(toy: &Toy, tool: &str, relative: &str, trusted: bool) -> Action {
    let set = RuleSet::assemble(None, Some(&toy.root));
    let mut ctx = toy.context(true);
    ctx.trusted = trusted;
    let paths = vec![toy.root.join(relative).to_string_lossy().into_owned()];
    decide(
        &set,
        &ctx,
        &Call::Paths {
            tool,
            paths: &paths,
            unread: false,
        },
    )
    .action
}

#[test]
fn a_file_tool_writing_agent_config_asks_even_in_a_trusted_jailed_folder() {
    let toy = Toy::new();
    for relative in [
        ".claude/settings.json",
        ".claude/scheduled_tasks.json",
        ".mcp.json",
        "CLAUDE.md",
        "AGENTS.md",
        ".github/workflows/ci.yml",
        ".vscode/tasks.json",
        ".envrc",
        ".subrosa/hooks.json",
        ".husky/pre-commit",
    ] {
        for tool in ["write_file", "patch"] {
            for trusted in [true, false] {
                // Never allowed: asked, or refused when the file may also
                // hold secrets (`.envrc`, whose content a patch returns).
                assert_ne!(
                    file_tool(&toy, tool, relative, trusted),
                    Action::Allow,
                    "{tool} {relative} trusted={trusted}"
                );
            }
        }
        assert_eq!(
            file_tool(&toy, "write_file", relative, true),
            Action::Ask,
            "write_file {relative}"
        );
    }
    // Ordinary files of the project are written without asking.
    for relative in [
        "src/main.rs",
        "package.json",
        "Makefile",
        "docs/notes.md",
        ".subrosa/plan.md",
    ] {
        assert_eq!(
            file_tool(&toy, "write_file", relative, true),
            Action::Allow,
            "{relative}"
        );
    }
    // Reading them stays as it was.
    assert_eq!(
        file_tool(&toy, "read_file", "CLAUDE.md", true),
        Action::Allow
    );
}

#[test]
fn a_command_writing_agent_config_asks() {
    let toy = Toy::new();
    std::fs::create_dir_all(toy.root.join(".claude")).unwrap();
    for command in [
        "printf x > .claude/settings.json",
        "echo hi >> CLAUDE.md",
        "cp src/main.rs .mcp.json",
        "mv src/main.rs AGENTS.md",
        "rm CLAUDE.md",
        "printf x > .github/workflows/ci.yml",
        "printf x > .envrc",
    ] {
        assert_eq!(toy.run(command).action, Action::Ask, "{command}");
    }
    assert_eq!(toy.run("printf x > src/notes.txt").action, Action::Allow);
    assert_eq!(toy.run("cat CLAUDE.md").action, Action::Allow);
}

/// A link inside the project that points into one of them is judged by
/// where it points.
#[cfg(unix)]
#[test]
fn a_link_to_agent_config_is_judged_where_it_points() {
    let toy = Toy::new();
    std::fs::create_dir_all(toy.root.join(".claude")).unwrap();
    std::os::unix::fs::symlink(toy.root.join(".claude"), toy.root.join("docs")).unwrap();
    assert_eq!(
        file_tool(&toy, "write_file", "docs/settings.json", true),
        Action::Ask
    );
}
