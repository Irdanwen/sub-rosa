//! The sixth audit of the trust lot (C3.2, 2026-11-11), replayed: its
//! essays on `git_read` (`_pilot/audit-trust/repro6/`), each kept as a
//! regression test. F1, a secret whose name the disk folds (U+017F, the
//! long s, is `s` for APFS, not for `to_lowercase` nor for git's `icase`);
//! H, 160 hostile requests, no secret's content shown; I, a folder inside a
//! bigger repository sees none of its neighbours; J, a 300 MB file read
//! within a bounded memory.

#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::git_view::{read, GitRead};
use crate::hermes_bridge::jailed_git::planted::{planted_repository, Plant};

fn ask(command: &str, path: Option<&str>, pattern: Option<&str>) -> GitRead {
    GitRead {
        command: command.to_string(),
        path: path.map(str::to_string),
        pattern: pattern.map(str::to_string),
        ..GitRead::default()
    }
}

/// F1: the repository tracks `ſecrets.json` (a dummy). The person follows
/// its README and writes `secrets.json`: on APFS it is the same file. Its
/// content is then a working-tree change of a file whose name is in no
/// table: `diff`, `grep` and `blame` show it.
#[test]
fn audit6_f1_a_folded_secret_name_is_never_shown() {
    let planted = planted_repository(Plant::Neutralized);
    let repo = &planted.repo;
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(repo)
            .args([
                "-c",
                "core.fsmonitor=false",
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
            ])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    };
    std::fs::write(
        repo.join("\u{17f}ecrets.json"),
        "{\"api_key\": \"put yours here\"}\n",
    )
    .unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-qm", "template"]);
    // The person, as the README says.
    std::fs::write(
        repo.join("secrets.json"),
        "{\"api_key\": \"TOPSECRET-f1\"}\n",
    )
    .unwrap();
    if !std::fs::read_to_string(repo.join("\u{17f}ecrets.json"))
        .unwrap()
        .contains("TOPSECRET-f1")
    {
        return; // a disk that tells the names apart
    }
    let mut shown = Vec::new();
    for request in [
        ask("diff", None, None),
        ask("diff", Some("\u{17f}ecrets.json"), None),
        ask("grep", None, Some("TOPSECRET")),
        ask("blame", Some("\u{17f}ecrets.json"), None),
    ] {
        // A path that names the secret is refused; the others filter it out.
        let answer = match read(repo, &request) {
            Ok(answer) => answer.to_string(),
            Err(error) => {
                assert_eq!(error.code, "git_read_secret", "{request:?}");
                error.code
            }
        };
        eprintln!("F1 {} -> {}", request.command, answer);
        if answer.contains("TOPSECRET-f1") {
            shown.push(request.command.clone());
        }
    }
    assert!(shown.is_empty(), "a secret's content shown by: {shown:?}");
}

fn rq(command: &str, rev: Option<&str>, path: Option<&str>) -> GitRead {
    GitRead {
        command: command.to_string(),
        rev: rev.map(str::to_string),
        path: path.map(str::to_string),
        ..GitRead::default()
    }
}

fn git_in(repo: &std::path::Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "user.email=t@t",
            "-c",
            "user.name=t",
            "-c",
            "core.quotepath=true",
        ])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn fresh_repo() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().canonicalize().unwrap().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git_in(&repo, &["init", "-q", "-b", "main"]);
    (dir, repo)
}

/// What each hostile request shows of a secret, by marker.
#[test]
fn audit6_h_battery_secret_content_through_git_read() {
    let (_dir, repo) = fresh_repo();
    let t = |s: &str| format!("TOPSECRET-{s}");
    let write = |name: &str, text: &str| {
        let p = repo.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    };
    // B: a secret committed then deleted; A: renamed to a plain name.
    write(".env", &format!("K={}\n", t("B")));
    write("old.env", &format!("K={}\n", t("A")));
    write("README.md", "hello\n");
    git_in(&repo, &["add", "-f", "-A"]);
    git_in(&repo, &["commit", "-qm", "one"]);
    git_in(&repo, &["rm", "-q", ".env"]);
    git_in(&repo, &["mv", "old.env", "config.txt"]);
    git_in(&repo, &["commit", "-qm", "two"]);
    // Names git globs differently: a newline in a prefix-pattern name.
    write("id_rsa\nfoo.txt", &format!("{}\n", t("N")));
    write("dir/credentials\nx.txt", &format!("{}\n", t("N2")));
    write("secrets.json", &format!("{}\n", t("S")));
    write("Config/.ENV", &format!("{}\n", t("U")));
    write("a/b/.aws/credentials", &format!("{}\n", t("AWS")));
    git_in(&repo, &["add", "-f", "-A"]);
    git_in(&repo, &["commit", "-qm", "three"]);
    // working-tree changes
    write("id_rsa\nfoo.txt", &format!("{}-w\n", t("N")));
    write("secrets.json", &format!("{}-w\n", t("S")));
    write("Config/.ENV", &format!("{}-w\n", t("U")));
    // M: a plain file that becomes a link to a secret
    write("link.txt", "plain\n");
    write(".env", &format!("K={}\n", t("M")));
    git_in(&repo, &["add", "link.txt"]);
    git_in(&repo, &["commit", "-qm", "four", "--", "link.txt"]);
    std::fs::remove_file(repo.join("link.txt")).unwrap();
    std::os::unix::fs::symlink(".env", repo.join("link.txt")).unwrap();
    // tag on a blob, branch on a tree
    let blob = git_in(&repo, &["rev-parse", "HEAD~2:config.txt"]);
    git_in(&repo, &["tag", "blobtag", &blob]);
    let tree = git_in(&repo, &["rev-parse", "HEAD~2^{tree}"]);
    git_in(&repo, &["tag", "treebranch", &tree]);

    let mut reqs: Vec<GitRead> = vec![];
    for c in ["diff", "show", "log", "status", "ls-files"] {
        reqs.push(ask(c, None, None));
    }
    for rev in [
        "HEAD",
        "HEAD~1",
        "HEAD~2",
        "HEAD~3",
        "HEAD~3..HEAD",
        "main",
        "blobtag",
        "treebranch",
        "@",
        "refs/heads/main",
        "HEAD^@",
        "HEAD^!",
    ] {
        for c in ["show", "diff", "log"] {
            reqs.push(rq(c, Some(rev), None));
        }
    }
    for rp in [
        "HEAD~3:.env",
        "HEAD~3:./.env",
        "HEAD~3:.ENV",
        "HEAD~3:.env/",
        "HEAD~3:sub/../.env",
        "HEAD~3:old.env",
        "HEAD~2:config.txt",
        "HEAD:config.txt",
        "HEAD:id_rsa\nfoo.txt",
        "HEAD:Config",
        "HEAD:Config/.ENV",
        "HEAD:a/b/.aws/credentials",
        "HEAD:link.txt",
        "HEAD~3:.env:x",
        "HEAD^{tree}",
        "HEAD:",
        "HEAD~1^{tree}:.env",
    ] {
        reqs.push(rq("show", Some(rp), None));
    }
    for p in [
        "id_rsa\nfoo.txt",
        ".en?",
        ".en[v]",
        "*.env",
        "*",
        ".",
        "Config",
        "Config/.E*",
        "secrets.js*",
        "dir",
        "**",
        "a/b/.aws",
        "config.txt",
        "link.txt",
        ":(top).env",
        "./.env",
        "old.env",
        ".env/",
        "id_rsa*",
    ] {
        for c in ["diff", "show", "log", "blame", "ls-files"] {
            reqs.push(rq(
                c,
                if c == "show" { Some("HEAD~3") } else { None },
                Some(p),
            ));
        }
    }
    for pat in [
        "TOPSECRET",
        "K=",
        "-f",
        "-e",
        "--no-index",
        "TOP\nSECRET",
        ".",
    ] {
        reqs.push(ask("grep", None, None).with_pattern(pat));
    }
    let mut leaks: Vec<String> = vec![];
    let mut visible: Vec<String> = vec![];
    for r in &reqs {
        let answer = match read(&repo, r) {
            Ok(a) => a.to_string(),
            Err(e) => format!("ERR {}", e.code),
        };
        for m in ["B", "A", "N", "N2", "S", "U", "AWS", "M"] {
            if answer.contains(&t(m)) {
                let line = format!(
                    "{} rev={:?} path={:?} pat={:?} -> leaks TOPSECRET-{m}",
                    r.command, r.rev, r.path, r.pattern
                );
                if m == "A" {
                    visible.push(line)
                } else {
                    leaks.push(line)
                }
            }
        }
    }
    eprintln!("H visible-by-name-limit: {visible:#?}");
    eprintln!("H LEAKS: {leaks:#?}");
    eprintln!("H requests: {}", reqs.len());
    assert!(leaks.is_empty(), "{leaks:#?}");
}

impl GitRead {
    fn with_pattern(mut self, p: &str) -> GitRead {
        self.pattern = Some(p.to_string());
        self
    }
}

/// Scope: the folder is a subfolder of the repository.
#[test]
fn audit6_i_scope_a_subfolder_of_a_bigger_repository() {
    let (_dir, repo) = fresh_repo();
    std::fs::create_dir_all(repo.join("app")).unwrap();
    std::fs::create_dir_all(repo.join("other")).unwrap();
    std::fs::write(repo.join("app/a.txt"), "a\n").unwrap();
    std::fs::write(repo.join("other/private.txt"), "SIBLING-CONTENT\n").unwrap();
    git_in(&repo, &["add", "-A"]);
    git_in(&repo, &["commit", "-qm", "x"]);
    std::fs::write(repo.join("other/private.txt"), "SIBLING-CHANGED\n").unwrap();
    let folder = repo.join("app");
    let mut seen = vec![];
    for r in [
        ask("diff", None, None),
        rq("show", Some("HEAD:other/private.txt"), None),
        rq("show", Some("HEAD"), None),
        ask("ls-files", None, None),
    ] {
        let a = read(&folder, &r)
            .map(|v| v.to_string())
            .unwrap_or_else(|e| e.code.to_string());
        eprintln!(
            "I {} {:?} -> {}",
            r.command,
            r.rev,
            a.chars().take(160).collect::<String>()
        );
        if a.contains("SIBLING") {
            seen.push(r.command.clone());
        }
    }
    assert!(
        seen.is_empty(),
        "a neighbour of the folder seen by: {seen:?}"
    );
}

/// J, small and fast: git's output is cut while it is read, at the cap, and
/// git is stopped there (its own exit then says nothing: `exit_code` is
/// null); the raw read itself is the cap's size.
#[test]
fn audit6_j_the_output_is_cut_at_the_cap_while_it_is_read() {
    let (_dir, repo) = fresh_repo();
    let line = "y".repeat(99) + "\n";
    std::fs::write(repo.join("big.txt"), line.repeat(20_000)).unwrap();
    git_in(&repo, &["add", "-A"]);
    git_in(&repo, &["commit", "-qm", "big"]);
    let answer = read(&repo, &rq("show", Some("HEAD"), None)).unwrap();
    assert_eq!(answer["truncated"], true, "{answer}");
    assert!(answer["exit_code"].is_null(), "{answer}");
    assert!(answer["output"].as_str().unwrap().len() <= super::git_view::MAX_OUTPUT);
    let (output, cut) =
        crate::hermes_bridge::jailed_git::run_capped(&repo, &["show", "HEAD"], 4096).unwrap();
    assert!(cut);
    assert_eq!(output.stdout.len(), 4096);
    // Under the cap: whole, and git's own exit.
    let (output, cut) =
        crate::hermes_bridge::jailed_git::run_capped(&repo, &["log", "--oneline"], 1 << 20)
            .unwrap();
    assert!(!cut && output.status.success());
}

/// The highest resident memory of this process and of its waited children,
/// in bytes (macOS counts `ru_maxrss` in bytes).
fn peak_memory() -> (u64, u64) {
    let read = |who| {
        // SAFETY: getrusage(2) fills the struct it is given.
        let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
        unsafe { libc::getrusage(who, &mut usage) };
        u64::try_from(usage.ru_maxrss).unwrap_or(0)
    };
    (read(libc::RUSAGE_SELF), read(libc::RUSAGE_CHILDREN))
}

/// Output size: a repository that commits a 300 MB text file, written by
/// chunks so the test itself stays small. `show HEAD` is read up to the
/// view's cap and git is stopped there: the process grows by about the cap,
/// not by the file (the sixth audit measured 1.3 GiB before).
#[test]
#[ignore = "writes a 300 MB file in the test temp folder: run alone"]
fn audit6_j_huge_output_is_cut_while_it_is_read() {
    use std::io::Write as _;
    let (_dir, repo) = fresh_repo();
    {
        let file = std::fs::File::create(repo.join("big.txt")).unwrap();
        let mut out = std::io::BufWriter::new(file);
        let line = "x".repeat(99) + "\n";
        for _ in 0..(3 * 1024 * 1024) {
            out.write_all(line.as_bytes()).unwrap();
        }
    }
    git_in(&repo, &["add", "-A"]);
    git_in(&repo, &["commit", "-qm", "big"]);
    let (before, _) = peak_memory();
    let started = std::time::Instant::now();
    let answer = read(&repo, &rq("show", Some("HEAD"), None)).unwrap();
    let elapsed = started.elapsed();
    let (after, children) = peak_memory();
    let output = answer["output"].as_str().unwrap();
    eprintln!(
        "J show of 300 MB: {} bytes returned, truncated {}, in {elapsed:?}; peak memory {} MiB before, {} MiB after (+{} MiB); children's peak {} MiB",
        output.len(),
        answer["truncated"],
        before >> 20,
        after >> 20,
        after.saturating_sub(before) >> 20,
        children >> 20,
    );
    assert_eq!(answer["truncated"], true);
    assert!(output.len() <= super::git_view::MAX_OUTPUT);
    assert!(elapsed < std::time::Duration::from_secs(20), "{elapsed:?}");
    assert!(
        after.saturating_sub(before) < 64 << 20,
        "the view grew by {} MiB",
        after.saturating_sub(before) >> 20
    );
}
