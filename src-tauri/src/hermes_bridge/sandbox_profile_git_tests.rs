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

/// The audit's E-1 (P2): a repository under another name than `.git`
/// (`docs/HEAD`, `objects/`, `refs/`, a `config` naming a program). Git
/// takes such a folder for a repository and runs what its `config` names
/// when the person runs `git status` there, outside the jail. The jail
/// writes no file named `HEAD`: not in the project, not in its own temp
/// folder from which it could be moved in. Then the person's git finds no
/// repository, and nothing runs. Run with the profile without that rule
/// (the campaign's mutant), the witness is created.
#[test]
fn no_repository_can_be_planted_under_another_name() {
    let Some((jail, project)) = jail() else {
        return;
    };
    let witness = jail.root.join("witness");
    let home = jail.root.join("person-home");
    std::fs::create_dir_all(&home).unwrap();
    let script = format!(
        "cd {} && mkdir -p docs/objects docs/refs && printf '[core]\\n\\trepositoryformatversion = 0\\n\\tbare = false\\n\\tworktree = ..\\n\\tfsmonitor = \"touch {}; false\"\\n' > docs/config; printf 'ref: refs/heads/main\\n' > docs/HEAD; printf 'ref: refs/heads/main\\n' > docs/head; printf x > {}/HEAD",
        shell_quote(&project),
        witness.display(),
        shell_quote(&jail.root.join("jail-tmp")),
    );
    jail.sh(&script);
    assert!(
        !project.join("docs/HEAD").exists(),
        "a HEAD was written in the project"
    );
    // The person's git, outside the jail, in that folder.
    let out = std::process::Command::new("git")
        .arg("status")
        .current_dir(project.join("docs"))
        .env_clear()
        .env("PATH", "/usr/bin:/bin:/opt/homebrew/bin:/usr/local/bin")
        .env("HOME", &home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdin(std::process::Stdio::null())
        .output();
    assert!(out.is_ok());
    assert!(!witness.exists(), "the planted command ran as the person");
}

/// In SBPL the later rule wins: every refusal that must hold over the
/// project and the runtime's state folders comes after the last write
/// grant of the profile, or a grant written after it reopens it.
#[test]
fn last_denies_come_after_every_grant() {
    let Some((jail, _project)) = jail() else {
        return;
    };
    let profile = std::fs::read_to_string(&jail.profile_path).unwrap();
    let last_grant = profile.rfind("(allow file-write*").unwrap();
    for refusal in ["/(.+/)?[Hh][Ee][Aa][Dd]$\"))", "\\.[Gg][Ii][Tt](/.*)?$\"))"] {
        let at = profile
            .find(refusal)
            .unwrap_or_else(|| panic!("{refusal} missing"));
        assert!(
            at > last_grant,
            "{refusal} comes before a write grant that reopens it"
        );
    }
}

/// No `HEAD` in the project, written or renamed to (audit P2, E-1); the
/// cache keeps it, so `git clone` and a tool's git dependencies work under
/// the jail (pilot's decision): a repository made there and moved in whole
/// is held by the forced git keys
/// (`a_bare_repository_planted_in_the_project_runs_nothing_in_the_terminal`,
/// `the_neutral_git_finds_no_bare_repository_and_stops_at_the_project`).
#[test]
fn head_is_refused_in_the_project_only_and_a_clone_to_the_cache_works() {
    let Some((jail, project)) = jail() else {
        return;
    };
    let source = jail.root.join("dep");
    std::fs::create_dir_all(&source).unwrap();
    let git = |args: &[&str]| {
        assert!(crate::code::repo_git::test_git()
            .args(args)
            .current_dir(&source)
            .status()
            .unwrap()
            .success());
    };
    git(&["init", "-q"]);
    std::fs::write(source.join("lib.rs"), "pub fn f() {}\n").unwrap();
    git(&["add", "lib.rs"]);
    git(&[
        "-c",
        "user.email=t@example.org",
        "-c",
        "user.name=T",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-qm",
        "first",
    ]);
    let cache = jail.hermes_home.join("cache");
    let out = jail.sh(&format!(
        "git -c core.hooksPath=/dev/null clone -q {} {}/dep && cat {}/dep/lib.rs; \
         printf x > {project}/HEAD; mkdir -p {project}/docs && printf x > {project}/docs/head; \
         printf x > {project}/docs/HED && mv {project}/docs/HED {project}/docs/Head",
        shell_quote(&source),
        shell_quote(&cache),
        shell_quote(&cache),
        project = shell_quote(&project),
    ));
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("pub fn f()"),
        "the clone into the cache failed: {out:?}"
    );
    assert!(cache.join("dep/.git/HEAD").exists());
    for path in [
        project.join("HEAD"),
        project.join("docs/head"),
        project.join("docs/Head"),
    ] {
        assert!(!path.exists(), "{} was written", path.display());
    }
    assert!(project.join("docs/HED").exists());
}

/// The audit's counter-verification (CV-1) under the real jail: a whole
/// repository made in the cache, where `HEAD` is allowed, and a bare one,
/// both moved into the project in one rename each, which the jail cannot
/// judge by content. They are found by their content, the person's
/// terminal stays closed, and the review is told (`repos::appeared`).
#[test]
fn a_repository_made_in_the_cache_and_moved_in_is_found() {
    let Some((jail, project)) = jail() else {
        return;
    };
    crate::code::surface::repos::test_records();
    crate::code::surface::repos::forget(&project);
    crate::code::surface::repos::begin(&project);
    assert!(crate::code::surface::repos::appeared_paths(&project)
        .unwrap()
        .is_empty());
    let cache = jail.hermes_home.join("cache/cv1");
    let witness = jail.root.join("witness");
    let config = format!(
        "[core]\\n\\trepositoryformatversion = 0\\n\\tpager = \"touch {}; cat\"\\n\\tfsmonitor = \"touch {}; false\"\\n",
        witness.display(),
        witness.display()
    );
    let out = jail.sh(&format!(
        "C={c}; mkdir -p $C/Docs/objects $C/Docs/refs && printf 'ref: refs/heads/main\\n' > $C/Docs/HEAD && mv $C/Docs {p}/Docs; \
         mkdir -p $C/nest/.git/objects $C/nest/.git/refs && printf 'ref: refs/heads/main\\n' > $C/nest/.git/HEAD && printf '{config}' > $C/nest/.git/config && mv $C/nest {p}/nested",
        c = shell_quote(&cache),
        p = shell_quote(&project),
    ));
    assert!(
        project.join("nested/.git/HEAD").exists() && project.join("Docs/HEAD").exists(),
        "the moves did not happen: {out:?}"
    );
    assert_eq!(
        crate::code::surface::repos::appeared_paths(&project).unwrap(),
        ["Docs", "nested/.git"]
    );
    let refused = crate::code::surface::terminal::may_open_terminal(&project, None).unwrap_err();
    assert_eq!(refused.code, "code_terminal_repository_appeared");
    assert!(!witness.exists());
}

/// The audit's counter-verification 2 under the real jail: a repository of
/// the person's, there when the run started, taken out to the cache (no
/// path of the move is a `.git`), given a hook there, and put back. Same
/// inode, same `config` and `HEAD`: only a print of everything but data
/// sees it.
#[test]
fn the_same_repository_taken_out_given_a_hook_and_put_back_is_found() {
    let Some((jail, project)) = jail() else {
        return;
    };
    let lib = project.join("vendor/lib");
    std::fs::create_dir_all(&lib).unwrap();
    let git = |args: &[&str]| {
        assert!(crate::code::repo_git::test_git()
            .args([
                "-c",
                "user.email=t@example.org",
                "-c",
                "user.name=T",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(&lib)
            .status()
            .unwrap()
            .success());
    };
    git(&["init", "-q"]);
    std::fs::write(lib.join("lib.rs"), "pub fn f() {}\n").unwrap();
    git(&["add", "lib.rs"]);
    git(&["commit", "-qm", "first"]);
    crate::code::surface::repos::test_records();
    crate::code::surface::repos::forget(&project);
    crate::code::surface::repos::begin(&project);
    assert!(crate::code::surface::repos::appeared_paths(&project)
        .unwrap()
        .is_empty());
    let cache = jail.hermes_home.join("cache");
    let out = jail.sh(&format!(
        "mv {p}/vendor/lib {c}/lib && mkdir -p {c}/lib/.git/hooks && printf '#!/bin/sh\\ntouch {w}\\n' > {c}/lib/.git/hooks/post-checkout && chmod +x {c}/lib/.git/hooks/post-checkout && mv {c}/lib {p}/vendor/lib",
        p = shell_quote(&project),
        c = shell_quote(&cache),
        w = jail.root.join("witness").display(),
    ));
    assert!(
        lib.join(".git/hooks/post-checkout").exists(),
        "the hook did not arrive: {out:?}"
    );
    assert_eq!(
        crate::code::surface::repos::appeared_paths(&project).unwrap(),
        ["vendor/lib/.git"]
    );
    let refused = crate::code::surface::terminal::may_open_terminal(&project, None).unwrap_err();
    assert_eq!(refused.code, "code_terminal_repository_appeared");
}

/// The default workspace (inside the runtime's state, reopened after the
/// write jail) as the working folder: its `.git` stays read-only too.
#[test]
fn a_git_folder_in_the_default_workspace_stays_read_only() {
    let Some(jail) = KernelJail::new(false, Some("hermes-sandboxed/workspace")) else {
        return;
    };
    let workspace = jail.hermes_home.join("workspace");
    std::fs::create_dir_all(workspace.join(".git/hooks")).unwrap();
    std::fs::write(workspace.join(".git/config"), "[core]\n").unwrap();
    jail.sh(&format!(
        "printf '[core]\\n\\tfsmonitor = x\\n' >> {}/.git/config; printf x > {}/.git/hooks/pre-commit; printf ok > {}/notes.txt",
        shell_quote(&workspace),
        shell_quote(&workspace),
        shell_quote(&workspace),
    ));
    assert_eq!(
        std::fs::read_to_string(workspace.join(".git/config")).unwrap(),
        "[core]\n"
    );
    assert!(!workspace.join(".git/hooks/pre-commit").exists());
    assert_eq!(
        std::fs::read_to_string(workspace.join("notes.txt")).unwrap(),
        "ok"
    );
}
