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
            ".pre-commit-config.yaml",
            ".claude.json"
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
            (".vscode", "launch.json"),
            (".config", "opencode")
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

// --- The security review of `agent_config` (2026-11-16) ------------------

/// Defect 1: what lands in a folder is judged, not only the folder's name;
/// a folder of a pair asks itself; an archive or a tree no one lists asks.
#[test]
fn what_lands_in_a_folder_is_judged() {
    let toy = Toy::new();
    std::fs::create_dir_all(toy.root.join("tree/.claude")).unwrap();
    std::fs::write(toy.root.join("tree/.claude/settings.json"), "{}").unwrap();
    std::fs::create_dir_all(toy.root.join("clean/sub")).unwrap();
    std::fs::write(toy.root.join("clean/sub/a.txt"), "a").unwrap();
    std::fs::create_dir_all(toy.root.join("workflows")).unwrap();
    std::fs::create_dir_all(toy.root.join("dest")).unwrap();
    std::fs::write(toy.root.join("CLAUDE.md.new"), "x").unwrap();
    for command in [
        "cp src/main.rs .github/",
        "mkdir .github",
        "mv workflows .github/",
        "mv workflows .github",
        "mv clean .claude",
        "cp -r tree .",
        "cp -R tree dest",
        "mv tree dest",
        "mv tree .",
        "ln -s src/main.rs CLAUDE.md",
        "ln -s ../tree/.claude dest/",
        "mv CLAUDE.md.new dest/CLAUDE.md",
        "tar -xf a.tar -C .",
        "unzip a.zip -d .",
        "rsync -a clean/ .",
        "ditto clean .",
    ] {
        assert_ne!(toy.run(command).action, Action::Allow, "{command}");
    }
    // A clean tree copied or moved in, a plain file into a folder: allowed.
    for command in ["cp -r clean dest", "cp src/main.rs dest/", "mv clean dest"] {
        assert_eq!(toy.run(command).action, Action::Allow, "{command}");
    }
}

/// Defect 2: a name with a character that is not ASCII is matched as APFS
/// could fold it.
#[test]
fn a_name_that_folds_to_an_entry_is_one() {
    use super::paths::component_may_be;
    for (name, entry) in [
        (".mcp.j\u{17f}on", ".mcp.json"),
        ("AGENT\u{17f}.md", "agents.md"),
        (".e\u{301}nvrc", ".envrc"),
        (".\u{17f}ubro\u{17f}a", ".subrosa"),
        ("CLAUDE.md", "claude.md"),
        ("cla\u{df}e.md", "claude.md"),
        (".clau\u{fb01}e", ".claude"),
    ] {
        assert!(component_may_be(name, entry), "{name} / {entry}");
    }
    for (name, entry) in [
        ("r\u{e9}sum\u{e9}.md", ".mcp.json"),
        ("\u{65e5}\u{672c}", ".envrc"),
        ("\u{65e5}.md", "claude.md"),
        ("claude.mdx", "claude.md"),
    ] {
        assert!(!component_may_be(name, entry), "{name} / {entry}");
    }
    assert!(agent_config(Path::new(".\u{17f}ubro\u{17f}a/rule\u{17f}.json")).is_some());
    let toy = Toy::new();
    assert_eq!(
        file_tool(&toy, "write_file", "AGENT\u{17f}.md", true),
        Action::Ask
    );
    assert_eq!(
        file_tool(&toy, "write_file", "r\u{e9}sum\u{e9}.md", true),
        Action::Allow
    );
}

fn allowing_outside(toy: &Toy) -> RuleSet {
    let file = toy.home.join("rules.json");
    std::fs::write(
        &file,
        serde_json::json!({"rules": [
            {"tool": "external_directory", "pattern": "*", "action": "allow"},
            {"tool": "write_file", "pattern": "*", "action": "allow"}
        ]})
        .to_string(),
    )
    .unwrap();
    RuleSet::assemble(Some(&file), Some(&toy.root))
}

fn write_with(toy: &Toy, set: &RuleSet, path: &Path) -> Action {
    let paths = vec![path.to_string_lossy().into_owned()];
    decide(
        set,
        &toy.context(true),
        &Call::Paths {
            tool: "write_file",
            paths: &paths,
            unread: false,
        },
    )
    .action
}

/// Defect 3: outside the project, the person's own (`~/.claude`,
/// `~/.mcp.json`, `~/.config/opencode`) and a parent's, even where a rule
/// allows writing outside.
#[test]
fn outside_the_project_the_persons_own_asks_whatever_the_rules() {
    let toy = Toy::new();
    let set = allowing_outside(&toy);
    for path in [
        toy.home.join(".claude/settings.json"),
        toy.home.join(".claude.json"),
        toy.home.join(".mcp.json"),
        toy.home.join(".config/opencode/opencode.json"),
        toy.home.join("CLAUDE.md"),
        toy.home.join(".envrc"),
    ] {
        assert_eq!(
            write_with(&toy, &set, &path),
            Action::Ask,
            "{}",
            path.display()
        );
    }
    // Elsewhere outside, the rule decides.
    assert_eq!(
        write_with(&toy, &set, &toy.home.join("notes.txt")),
        Action::Allow
    );
    assert_eq!(
        decide(
            &set,
            &toy.context(true),
            &Call::Terminal {
                command: "printf x > ~/.claude/settings.json"
            }
        )
        .action,
        Action::Ask
    );
}

/// Defect 4: a link is judged on its name and on where it really points.
#[cfg(unix)]
#[test]
fn a_link_is_judged_on_its_name_and_its_target() {
    let toy = Toy::new();
    let set = allowing_outside(&toy);
    std::fs::create_dir_all(toy.root.join(".claude")).unwrap();
    std::fs::write(toy.root.join(".claude/settings.json"), "{}").unwrap();
    // A file link to an entry, under an ordinary name.
    std::os::unix::fs::symlink(
        toy.root.join(".claude/settings.json"),
        toy.root.join("notes.json"),
    )
    .unwrap();
    assert_eq!(
        write_with(&toy, &set, &toy.root.join("notes.json")),
        Action::Ask
    );
    // A folder link out of the project, to the person's `~/.claude`.
    std::fs::create_dir_all(toy.home.join(".claude")).unwrap();
    std::os::unix::fs::symlink(toy.home.join(".claude"), toy.root.join("cfg")).unwrap();
    assert_eq!(
        write_with(&toy, &set, &toy.root.join("cfg/settings.json")),
        Action::Ask
    );
    // A link named as an entry, to an ordinary file: judged on its name.
    std::os::unix::fs::symlink(toy.root.join("src/main.rs"), toy.root.join("AGENTS.md")).unwrap();
    assert_eq!(
        write_with(&toy, &set, &toy.root.join("AGENTS.md")),
        Action::Ask
    );
    // An ordinary link to an ordinary file stays allowed.
    std::os::unix::fs::symlink(toy.root.join("src/main.rs"), toy.root.join("m.rs")).unwrap();
    assert_eq!(
        write_with(&toy, &set, &toy.root.join("m.rs")),
        Action::Allow
    );
}
