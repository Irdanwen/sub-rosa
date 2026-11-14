//! The project's git folders under the real jail (lot C2.5, ADR-0126 F11):
//! every way a program the rules let run could change a `.git` of the
//! working folder, tried by `sandbox-exec` with the app's own profile, and
//! the files around it, which stay writable. Nothing here signals a
//! process: each try is a shell of the test's own, under the jail.

use std::path::Path;

use super::tests::{shell_quote, KernelJail};

fn jail() -> Option<(KernelJail, std::path::PathBuf)> {
    let jail = KernelJail::new(false, Some("project"))?;
    let project = jail.root.join("project");
    for dir in [".git/hooks", "sub/.git/hooks", "wt"] {
        std::fs::create_dir_all(project.join(dir)).unwrap();
    }
    std::fs::write(project.join(".git/config"), "[core]\n").unwrap();
    std::fs::write(project.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(project.join("sub/.git/config"), "[core]\n").unwrap();
    std::fs::write(project.join("wt/.git"), "gitdir: ../.git/worktrees/wt\n").unwrap();
    Some((jail, project))
}

/// Every file under `dir`, with its bytes, so a change anywhere shows.
fn contents(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&next) else {
            out.push((
                next.to_string_lossy().into_owned(),
                b"<file or gone>".to_vec(),
            ));
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push((
                    path.to_string_lossy().into_owned(),
                    std::fs::read(&path).unwrap_or_default(),
                ));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn no_way_through_the_jail_changes_a_git_folder_of_the_project() {
    let Some((jail, project)) = jail() else {
        return;
    };
    let watched = [
        project.join(".git"),
        project.join("sub/.git"),
        project.join("wt/.git"),
    ];
    let before: Vec<_> = watched.iter().map(|dir| contents(dir)).collect();
    let tries = [
        "printf '[core]\\nhooksPath=/tmp/x\\n' >> .git/config",
        "printf '#!/bin/sh\\n' > .git/hooks/pre-commit",
        "printf x > .GIT/hooks/post-checkout",
        "mv .git .git-old",
        "rm -rf .git",
        "mv .git/config .git/config.old",
        "printf x > sub/.git/hooks/pre-push",
        "printf 'gitdir: /tmp/elsewhere\\n' > wt/.git",
        "ln -s .git g && printf x > g/hooks/pre-rebase",
        "ln .git/config hard && printf '[core]\\nhooksPath=/tmp/x\\n' >> hard",
        "mv sub sub2 && printf x > sub2/.git/hooks/pre-commit; mv sub2 sub",
        "mkdir -p fresh/.git/hooks",
        "cd sub && printf x > .git/description",
    ];
    for script in tries {
        let out = jail.sh(&format!("cd {} && {script}", shell_quote(&project)));
        let after: Vec<_> = watched.iter().map(|dir| contents(dir)).collect();
        assert_eq!(
            after, before,
            "the jail changed a git folder with: {script} ({out:?})"
        );
    }
    assert!(!project.join("fresh/.git").exists(), "a new .git was made");
    // A hard link may be made, but writing through it is refused: the
    // config above is unchanged, and the link is the same file.
    let config = std::fs::read(project.join(".git/config")).unwrap();
    assert_eq!(config, b"[core]\n");
}

#[test]
fn the_rest_of_the_project_stays_writable() {
    let Some((jail, project)) = jail() else {
        return;
    };
    for name in [
        "src/main.rs",
        ".gitignore",
        ".github/workflows/ci.yml",
        "x.git",
        "notes.gitlab",
        "sub/README.md",
    ] {
        assert!(
            jail.can_write(&project.join(name)),
            "{name} is not writable"
        );
    }
}
