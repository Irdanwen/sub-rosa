//! The git panel on real repositories (lot C5.1): no hook runs on the app's
//! commit, a commit is refused while the review shows a repository that
//! appeared, a branch, a stash.

use std::path::{Path, PathBuf};

use super::gate;
use super::git::{self, Repo, StashAction};
use crate::code::repo_git::test_git;
use crate::code_review::{ChangeStatus, CodeReviewChanges, CodeReviewStatus, FileChange};

struct Bench {
    _dir: tempfile::TempDir,
    repo: PathBuf,
    data: PathBuf,
    /// Where a hook that ran leaves its mark: outside the repository.
    marks: PathBuf,
}

fn sh(repo: &Path, args: &[&str]) {
    let output = test_git().current_dir(repo).args(args).output().unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn out(repo: &Path, args: &[&str]) -> String {
    let output = test_git().current_dir(repo).args(args).output().unwrap();
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn bench() -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let repo = base.join("project");
    let marks = base.join("marks");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&marks).unwrap();
    sh(&repo, &["init", "-q", "-b", "main"]);
    sh(&repo, &["config", "user.name", "Person"]);
    sh(&repo, &["config", "user.email", "person@example.org"]);
    sh(&repo, &["config", "commit.gpgsign", "false"]);
    std::fs::write(repo.join("a.txt"), "one\n").unwrap();
    sh(&repo, &["add", "a.txt"]);
    sh(&repo, &["commit", "-q", "-m", "start"]);
    Bench {
        data: base.join("data"),
        repo,
        marks,
        _dir: dir,
    }
}

fn open(bench: &Bench) -> Repo {
    Repo::open(&bench.repo, Some(&bench.data)).unwrap()
}

fn hook(at: &Path, name: &str, mark: &Path) {
    std::fs::create_dir_all(at).unwrap();
    let path = at.join(name);
    std::fs::write(
        &path,
        format!("#!/bin/sh\ntouch '{}'\nexit 0\n", mark.display()),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

fn marked(bench: &Bench) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(&bench.marks)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// A commit message is the person's: empty is refused, and nothing staged
/// is refused; a repository that signs its commits is refused rather than
/// committed unsigned.
#[test]
fn a_commit_needs_a_message_something_staged_and_no_signing() {
    let bench = bench();
    let repo = open(&bench);
    assert_eq!(
        git::commit(&repo, "  \n").unwrap_err().code,
        "code_git_message_empty"
    );
    assert_eq!(
        git::commit(&repo, "x").unwrap_err().code,
        "code_git_nothing_staged"
    );
    std::fs::write(bench.repo.join("a.txt"), "two\n").unwrap();
    git::stage(&repo, &["a.txt".to_string()], true).unwrap();
    sh(&bench.repo, &["config", "commit.gpgsign", "true"]);
    assert_eq!(
        git::commit(&repo, "x").unwrap_err().code,
        "code_git_signing"
    );
}

/// Staging takes only a name the status lists now, plain and outside
/// `.git`, and refuses a file a filter routes.
#[test]
fn staging_takes_only_a_listed_plain_name_and_no_filtered_file() {
    let bench = bench();
    let repo = open(&bench);
    for name in ["../x", "/etc/passwd", ".git/config", "a.txt", "missing.txt"] {
        assert_eq!(
            git::stage(&repo, &[name.to_string()], true)
                .unwrap_err()
                .code,
            "code_git_path_refused",
            "{name}"
        );
    }
    std::fs::write(bench.repo.join(".gitattributes"), "*.bin filter=lfs\n").unwrap();
    std::fs::write(bench.repo.join("big.bin"), "data").unwrap();
    assert_eq!(
        git::stage(&repo, &["big.bin".to_string()], true)
            .unwrap_err()
            .code,
        "code_git_filtered"
    );
    git::stage(&repo, &[".gitattributes".to_string()], true).unwrap();
    let status = git::status(&repo).unwrap();
    let entry = status
        .entries
        .iter()
        .find(|entry| entry.path == ".gitattributes")
        .unwrap();
    assert_eq!(entry.index, "A");
    git::stage(&repo, &[".gitattributes".to_string()], false).unwrap();
    let status = git::status(&repo).unwrap();
    assert!(status
        .entries
        .iter()
        .any(|entry| entry.path == ".gitattributes" && entry.untracked));
}

/// A branch made and switched to, another switched back to; a name git
/// refuses, or one that reads as an option, is refused.
#[test]
fn a_branch_is_made_and_switched_to() {
    let bench = bench();
    let repo = open(&bench);
    git::create_branch(&repo, "feat/panel", true).unwrap();
    let status = git::status(&repo).unwrap();
    assert_eq!(status.branch.as_deref(), Some("feat/panel"));
    assert_eq!(
        status
            .branches
            .iter()
            .map(|branch| (branch.name.as_str(), branch.current))
            .collect::<Vec<_>>(),
        [("feat/panel", true), ("main", false)]
    );
    git::switch_branch(&repo, "main").unwrap();
    assert_eq!(git::status(&repo).unwrap().branch.as_deref(), Some("main"));
    for name in ["-x", "a..b", "@", "a b", "HEAD@{1}", ""] {
        assert_eq!(
            git::create_branch(&repo, name, false).unwrap_err().code,
            "code_git_branch_invalid",
            "{name}"
        );
    }
    assert_eq!(
        git::switch_branch(&repo, "nowhere").unwrap_err().code,
        "code_git_branch_unknown"
    );
}

/// A change set aside and put back.
#[test]
fn a_stash_is_set_aside_and_put_back() {
    let bench = bench();
    let repo = open(&bench);
    std::fs::write(bench.repo.join("a.txt"), "work in progress\n").unwrap();
    git::stash_push(&repo, "wip", false).unwrap();
    assert_eq!(
        std::fs::read_to_string(bench.repo.join("a.txt")).unwrap(),
        "one\n"
    );
    let stashes = git::stashes(&repo).unwrap();
    assert_eq!(stashes.len(), 1);
    assert!(stashes[0].message.contains("wip"), "{stashes:?}");
    assert_eq!(
        git::stash_act(&repo, 3, StashAction::Pop).unwrap_err().code,
        "code_git_stash_unknown"
    );
    git::stash_act(&repo, 0, StashAction::Pop).unwrap();
    assert_eq!(
        std::fs::read_to_string(bench.repo.join("a.txt")).unwrap(),
        "work in progress\n"
    );
    assert!(git::stashes(&repo).unwrap().is_empty());
}

fn review(appeared: &[&str], runs: &[&str], unchecked: bool, cut: bool) -> CodeReviewChanges {
    CodeReviewChanges {
        status: CodeReviewStatus {
            active: true,
            folder: Some("/p".into()),
            base: Some("git"),
            started_at: None,
            repository_notice: None,
            from_fork: false,
        },
        changes: runs
            .iter()
            .chain(["src/lib.rs"].iter())
            .map(|path| FileChange {
                path: (*path).to_string(),
                status: ChangeStatus::Modified,
                diff: None,
                additions: 1,
                deletions: 0,
                binary: false,
                revertible: true,
                truncated: false,
                not_revertible: None,
                sensitive: false,
                runs: *path != "src/lib.rs",
                multiline_strings: None,
            })
            .collect(),
        truncated: cut,
        attributes_changed: false,
        left_out: Vec::new(),
        global_config_unread: false,
        nested_repositories: Vec::new(),
        appeared_repositories: appeared
            .iter()
            .map(|path| crate::code::surface::repos::Appeared {
                path: (*path).to_string(),
                identity: "x".into(),
            })
            .collect(),
        repositories_unchecked: unchecked,
    }
}

/// The gate refuses while the review shows anything the person has not
/// looked at that git or their shell would run, and when it cannot tell.
#[test]
fn the_commit_waits_for_what_the_review_has_not_shown() {
    assert!(gate::refusal(&gate::blockers(&review(&[], &[], false, false))).is_none());
    for (blocked, code) in [
        (
            review(&["nest/.git"], &[], false, false),
            "repository_appeared",
        ),
        (
            review(&[], &[".husky/pre-commit"], false, false),
            "runs_unreviewed",
        ),
        (review(&[], &[".envrc"], false, false), "runs_unreviewed"),
        (review(&[], &[], true, false), "repositories_unchecked"),
        (review(&[], &[], false, true), "review_cut"),
    ] {
        let blockers = gate::blockers(&blocked);
        assert_eq!(blockers[0].code, code);
        assert_eq!(
            gate::refusal(&blockers).unwrap().code,
            "code_git_review_first"
        );
    }
    let mut off = review(&[], &[], false, false);
    off.status.active = false;
    assert_eq!(gate::blockers(&off)[0].code, "review_inactive");
}

/// End to end on the review's own check: a repository moved into the
/// project during the run is found by its content, and the commit waits
/// until the person kept it.
#[test]
fn a_repository_that_appeared_refuses_the_commit_until_reviewed() {
    let bench = bench();
    let folder = bench.repo.clone();
    crate::code::surface::repos::test_records();
    crate::code::surface::repos::forget(&folder);
    crate::code::surface::repos::begin(&folder);
    let nest = folder.join("nest/.git");
    std::fs::create_dir_all(nest.join("objects")).unwrap();
    std::fs::create_dir_all(nest.join("refs")).unwrap();
    std::fs::write(nest.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(nest.join("config"), "[core]\n\tpager = touch /tmp/x\n").unwrap();
    let appeared = crate::code::surface::repos::appeared_paths(&folder).unwrap();
    assert_eq!(appeared, ["nest/.git"]);
    let paths: Vec<&str> = appeared.iter().map(String::as_str).collect();
    let blockers = gate::blockers(&review(&paths, &[], false, false));
    assert_eq!(
        gate::refusal(&blockers).unwrap().code,
        "code_git_review_first"
    );
    crate::code::surface::repos::keep_now(&folder, "nest/.git").unwrap();
    let appeared = crate::code::surface::repos::appeared_paths(&folder).unwrap();
    assert!(appeared.is_empty());
    assert!(gate::refusal(&gate::blockers(&review(&[], &[], false, false))).is_none());
}

/// The proposed message's diff names a secret file and never shows it.
#[test]
fn the_staged_diff_names_a_secret_file_without_its_content() {
    let bench = bench();
    let repo = open(&bench);
    std::fs::write(bench.repo.join(".env"), "API_KEY=hunter2\n").unwrap();
    std::fs::write(bench.repo.join("a.txt"), "two\n").unwrap();
    git::stage(&repo, &[".env".to_string(), "a.txt".to_string()], true).unwrap();
    let (names, diff) = git::staged_diff(&repo, 64 * 1024).unwrap();
    assert_eq!(names, [".env", "a.txt"]);
    assert!(diff.contains("+two"));
    assert!(!diff.contains("hunter2"));
}

/// Every git the panel runs carries the forced keys: no bare repository
/// unless named, no monitor, a ceiling above the working tree, its git
/// folder named, no attribute of the working tree read, and no hook, ever
/// (`core.hooksPath` on the null device).
#[test]
fn every_git_of_the_panel_carries_the_forced_keys() {
    let bench = bench();
    let location = crate::code::repo_git::locate(&bench.repo).unwrap();
    for writes_tree in [false, true] {
        let command = crate::code::repo_git::on_repository(&location, None, &[], writes_tree);
        let envs: std::collections::HashMap<String, String> = command
            .get_envs()
            .filter_map(|(key, value)| {
                Some((
                    key.to_string_lossy().into_owned(),
                    value?.to_string_lossy().into_owned(),
                ))
            })
            .collect();
        let count: usize = envs["GIT_CONFIG_COUNT"].parse().unwrap();
        let config: Vec<(String, String)> = (0..count)
            .map(|n| {
                (
                    envs[&format!("GIT_CONFIG_KEY_{n}")].clone(),
                    envs[&format!("GIT_CONFIG_VALUE_{n}")].clone(),
                )
            })
            .collect();
        let last = |key: &str| {
            config
                .iter()
                .rev()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(last("safe.bareRepository"), Some("explicit"));
        assert_eq!(last("core.fsmonitor"), Some("false"));
        // The null device of the system: `/dev/null`, `NUL` under Windows.
        let null = crate::code::repo_git::null_device();
        assert_eq!(last("core.attributesFile"), Some(null));
        assert_eq!(last("core.hooksPath"), Some(null));
        assert_eq!(
            envs["GIT_CEILING_DIRECTORIES"],
            // The plain spelling git takes (the bench's own is verbatim
            // under Windows, where `canonicalize` made it).
            crate::code::repo_git::plain_path(bench.repo.parent().unwrap()).to_string_lossy()
        );
        assert_eq!(envs["GIT_DIR"], location.git_dir.to_string_lossy());
        assert_eq!(envs["GIT_WORK_TREE"], location.toplevel.to_string_lossy());
        assert!(envs.contains_key("GIT_ATTR_SOURCE"));
    }
}

/// No path of the panel runs a hook, whatever the repository says (the
/// pilot's decision, ADR-0126 addendum 2026-11-15): every hook git knows,
/// in `.git/hooks` and in a folder `core.hooksPath` names in the
/// repository's configuration, and every gesture of the panel (stage a
/// file and a hunk's content, commit, branch, switch, stash, put back,
/// drop, the staged diff): no mark.
#[test]
fn no_path_of_the_panel_runs_a_hook() {
    let bench = bench();
    const HOOKS: &[&str] = &[
        "applypatch-msg",
        "pre-applypatch",
        "post-applypatch",
        "pre-commit",
        "pre-merge-commit",
        "prepare-commit-msg",
        "commit-msg",
        "post-commit",
        "pre-rebase",
        "post-checkout",
        "post-merge",
        "pre-push",
        "pre-auto-gc",
        "post-rewrite",
        "reference-transaction",
        "post-index-change",
        "fsmonitor-watchman",
        "sendemail-validate",
    ];
    for name in HOOKS {
        hook(
            &bench.repo.join(".git/hooks"),
            name,
            &bench.marks.join(format!("git-{name}")),
        );
        hook(
            &bench.repo.join(".husky"),
            name,
            &bench.marks.join(format!("husky-{name}")),
        );
    }
    sh(&bench.repo, &["add", ".husky"]);
    sh(&bench.repo, &["commit", "-q", "--no-verify", "-m", "hooks"]);
    // What the test's own git ran, gone: only the panel counts.
    for name in marked(&bench) {
        std::fs::remove_file(bench.marks.join(name)).unwrap();
    }
    sh(&bench.repo, &["config", "core.hooksPath", ".husky"]);
    let repo = open(&bench);
    std::fs::write(bench.repo.join("a.txt"), "two\n").unwrap();
    git::stage(&repo, &["a.txt".to_string()], true).unwrap();
    let _ = git::staged_diff(&repo, 64 * 1024).unwrap();
    git::commit(&repo, "Change a").unwrap();
    git::create_branch(&repo, "side", true).unwrap();
    std::fs::write(bench.repo.join("a.txt"), "three\n").unwrap();
    git::stash_push(&repo, "wip", false).unwrap();
    git::switch_branch(&repo, "main").unwrap();
    git::stash_act(&repo, 0, StashAction::Apply).unwrap();
    git::stage(&repo, &["a.txt".to_string()], true).unwrap();
    git::commit(&repo, "Again").unwrap();
    git::stash_act(&repo, 0, StashAction::Drop).unwrap();
    git::create_branch(&repo, "plain", false).unwrap();
    let _ = git::status(&repo).unwrap();
    assert_eq!(
        out(&bench.repo, &["log", "--format=%s", "-1"]).trim(),
        "Again"
    );
    assert!(
        marked(&bench).is_empty(),
        "a hook ran: {:?}",
        marked(&bench)
    );
}

/// Audit of P5, D2: every key of the audit that names a program, set in
/// the repository, and the panel's every gesture (status, the stash and
/// putting it back over a conflict, the diff of the proposed message, a
/// switch, a commit): nothing starts. By construction: the profile lets
/// git start its own binary and helpers only (`exec_list`).
#[cfg(target_os = "macos")]
#[test]
fn no_program_a_configuration_names_starts() {
    let bench = bench();
    let marks = bench.marks.clone();
    let program = |name: &str| {
        let path = marks.join(format!("{name}.sh"));
        std::fs::write(
            &path,
            format!(
                "#!/bin/sh\ntouch '{}'\ncat >/dev/null 2>&1\nexit 0\n",
                marks.join(name).display()
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        path.display().to_string()
    };
    // A stash commit signed with SSH, which `stash list` reads every
    // refresh.
    let head = out(&bench.repo, &["rev-parse", "HEAD"]).trim().to_string();
    let tree = out(&bench.repo, &["rev-parse", "HEAD^{tree}"])
        .trim()
        .to_string();
    let signed = format!(
        "tree {tree}\nparent {head}\nauthor P <p@e.org> 1 +0000\ncommitter P <p@e.org> 1 +0000\ngpgsig -----BEGIN SSH SIGNATURE-----\n U1NIU0lHAAAAAQ==\n -----END SSH SIGNATURE-----\n\nWIP on main: x\n"
    );
    let mut child = test_git()
        .current_dir(&bench.repo)
        .args([
            "hash-object",
            "-t",
            "commit",
            "-w",
            "--stdin",
            "--literally",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write as _;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(signed.as_bytes())
            .unwrap();
    }
    let commit = String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap();
    sh(
        &bench.repo,
        &[
            "update-ref",
            "--create-reflog",
            "-m",
            "WIP on main: x",
            "refs/stash",
            commit.trim(),
        ],
    );
    std::fs::create_dir_all(bench.repo.join(".git/info")).unwrap();
    std::fs::write(
        bench.repo.join(".git/info/attributes"),
        "a.txt merge=evil diff=evil\n*.bin filter=evil\n",
    )
    .unwrap();
    for (key, name) in [
        ("merge.evil.driver", "mergedrv"),
        ("diff.evil.command", "diffcmd"),
        ("diff.evil.textconv", "textconv"),
        ("diff.external", "extdiff"),
        ("filter.evil.clean", "clean"),
        ("filter.evil.smudge", "smudge"),
        ("filter.evil.process", "process"),
        ("gpg.ssh.program", "sshprog"),
        ("gpg.x509.program", "x509prog"),
        ("gpg.program", "gpgprog"),
        ("core.pager", "pager"),
        ("core.editor", "editor"),
        ("sequence.editor", "seqeditor"),
        ("core.fsmonitor", "fsmonitor"),
        ("core.sshCommand", "sshcmd"),
        ("core.askPass", "askpass"),
        ("credential.helper", "credential"),
        ("gpg.ssh.defaultKeyCommand", "keycmd"),
    ] {
        sh(&bench.repo, &["config", key, &program(name)]);
    }
    sh(&bench.repo, &["config", "log.showSignature", "true"]);
    sh(&bench.repo, &["config", "core.hooksPath", ".git/hooks"]);
    hook(
        &bench.repo.join(".git/hooks"),
        "pre-commit",
        &marks.join("hook"),
    );
    let repo = open(&bench);
    let _ = git::status(&repo);
    let _ = git::stashes(&repo);
    // A stash put back over a conflicting commit: the merge driver's turn.
    std::fs::write(bench.repo.join("a.txt"), "stash\n").unwrap();
    let _ = git::stash_push(&repo, "wip", false);
    std::fs::write(bench.repo.join("a.txt"), "head\n").unwrap();
    let _ = git::stage(&repo, &["a.txt".to_string()], true);
    let _ = git::commit(&repo, "head");
    let _ = git::stash_act(&repo, 0, StashAction::Pop);
    std::fs::write(bench.repo.join("a.txt"), "again\n").unwrap();
    let _ = git::stage(&repo, &["a.txt".to_string()], true);
    let _ = git::staged_diff(&repo, 64 * 1024);
    let _ = git::create_branch(&repo, "side", true);
    let _ = git::commit(&repo, "on side");
    let _ = git::signs(&repo);
    let started: Vec<String> = marked(&bench)
        .into_iter()
        .filter(|name| !name.ends_with(".sh") && name != "bin")
        .collect();
    assert!(
        started.is_empty(),
        "a configured program started: {started:?}"
    );
    // The closed list itself: git's binary and its helpers, nothing more.
    let profile = crate::code::repo_git::jail_profile_for_tests();
    let exec: Vec<&str> = profile
        .split("(allow process-exec\n")
        .nth(1)
        .unwrap()
        .split(")\n(deny mach-lookup)")
        .next()
        .unwrap()
        .lines()
        .collect();
    assert_eq!(exec.len(), 2, "{exec:?}");
    assert!(exec[1].ends_with("/libexec/git-core\")"), "{exec:?}");
}

/// Audit of P5, D8 (M3): a signing setting git cannot read is taken as
/// signing, and the commit refused.
#[test]
fn an_unreadable_signing_setting_refuses_the_commit() {
    let bench = bench();
    sh(&bench.repo, &["config", "commit.gpgsign", "maybe"]);
    std::fs::write(bench.repo.join("a.txt"), "two\n").unwrap();
    let repo = open(&bench);
    git::stage(&repo, &["a.txt".to_string()], true).unwrap();
    assert!(git::signs(&repo));
    assert_eq!(
        git::commit(&repo, "x").unwrap_err().code,
        "code_git_signing"
    );
}

/// Audit of P5, D8 (M4): an answer of `check-attr` that leaves a path out
/// counts every path as filtered.
#[test]
fn a_partial_answer_of_check_attr_counts_every_path() {
    let paths = vec!["a.txt".to_string(), "b.bin".to_string()];
    let full = b"a.txt\0filter\0unspecified\0b.bin\0filter\0lfs\0";
    assert_eq!(
        crate::code::repo_git::filtered_answer(full, &paths),
        ["b.bin"]
    );
    let partial = b"a.txt\0filter\0unspecified\0";
    assert_eq!(
        crate::code::repo_git::filtered_answer(partial, &paths),
        paths
    );
    assert_eq!(crate::code::repo_git::filtered_answer(b"", &paths), paths);
}

/// Audit of P5, D8 (M6): an index that names a file inside a `.git`
/// (written by hand, as the agent could outside the jail) is refused
/// before anything uses it.
#[test]
fn an_index_that_names_a_file_inside_git_is_refused() {
    let bench = bench();
    let blob = out(&bench.repo, &["rev-parse", "HEAD:a.txt"])
        .trim()
        .to_string();
    for name in ["sub/.git/config", "sub/.GIT/hooks/pre-commit", ".git/x"] {
        write_index(&bench.repo.join(".git/index"), &blob, &["a.txt", name]);
        let repo = open(&bench);
        assert_eq!(
            repo.index_is_plain().unwrap_err().code,
            "code_git_index_unsafe",
            "{name}"
        );
    }
    write_index(&bench.repo.join(".git/index"), &blob, &["a.txt"]);
    assert!(open(&bench).index_is_plain().is_ok());
}

/// An index (version 2) naming `names`, each the blob `oid`, with its
/// checksum: what git reads without checking the names.
fn write_index(path: &Path, oid: &str, names: &[&str]) {
    let mut names: Vec<&str> = names.to_vec();
    names.sort_unstable();
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"DIRC");
    bytes.extend_from_slice(&2_u32.to_be_bytes());
    bytes.extend_from_slice(&(names.len() as u32).to_be_bytes());
    let oid: Vec<u8> = (0..oid.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&oid[i..i + 2], 16).unwrap())
        .collect();
    for name in names {
        let start = bytes.len();
        bytes.extend_from_slice(&[0_u8; 24]);
        bytes.extend_from_slice(&0o100644_u32.to_be_bytes());
        bytes.extend_from_slice(&[0_u8; 12]);
        bytes.extend_from_slice(&oid);
        bytes.extend_from_slice(&(name.len() as u16).to_be_bytes());
        bytes.extend_from_slice(name.as_bytes());
        let length = bytes.len() - start;
        let padded = (length + 8) / 8 * 8;
        bytes.resize(start + padded, 0);
    }
    let digest = sha1_smol::Sha1::from(&bytes).digest().bytes();
    bytes.extend_from_slice(&digest);
    std::fs::write(path, bytes).unwrap();
}
