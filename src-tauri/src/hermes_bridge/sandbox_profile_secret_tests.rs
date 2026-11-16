//! The agent's secret files under the real kernel (lot C3.5, ADR-0126 and
//! ADR-0140 addenda of 2026-11-09 and 2026-11-10), with the jail's own
//! profile run by `sandbox-exec`. Apart from `sandbox_profile_tests.rs`
//! since the merge of P3 (2026-11-15), which would pass the file-size
//! ratchet otherwise: a pure move. Nothing here signals a process.

use std::path::{Path, PathBuf};
use std::process::Command;

use super::tests::{shell_quote, KernelJail};
use super::*;
use crate::hermes_bridge::SANDBOX_EXEC_PATH;

/// Lot C3.5, third pass (ADR-0126 and ADR-0140, addenda of 2026-11-09):
/// under the real kernel, the agent's secret files in the working folder
/// and the home are refused to every reader, whatever the program or its
/// options; their templates, source code and the runtime's own folders are
/// not; a link, a clone, a rename or a removal of one is refused; a file the
/// person names exactly stays readable. What it costs is measured here.
#[test]
fn the_kernel_refuses_the_agents_secret_files() {
    let Some(jail) = KernelJail::new(false, Some("project")) else {
        return;
    };
    let project = jail.root.join("project");
    let corpus = [
        ".env",
        ".env.local",
        ".ENV.production",
        ".envrc",
        ".dev.vars",
        ".npmrc",
        "server.key",
        "cert.pem",
        "credentials.json",
        "gcp-credentials.json",
        "secrets.yaml",
        "id_ed25519",
        "terraform.tfstate",
        "config/.env.local",
        ".ssh/id_work",
        ".env.example",
        ".env.local.example",
        "id_ed25519.pub",
        "secrets.rs",
        "CredentialStore.kt",
        "secret-request-response.json",
        "README.md",
        "src/main.rs",
    ];
    for name in corpus {
        let path = project.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "API_KEY=sk-test\n").unwrap();
    }
    // The runtime's own home keeps its `.env` readable.
    std::fs::write(jail.hermes_home.join(".env"), "OWN=1\n").unwrap();
    let read = |path: &Path| {
        jail.sh(&format!("cat {}", shell_quote(path)))
            .status
            .success()
    };
    for name in corpus {
        let refused = !read(&project.join(name));
        assert_eq!(
            refused,
            crate::code::rules::secret_names::is_secret_path(Path::new(name)),
            "{name}"
        );
    }
    assert!(
        read(&jail.hermes_home.join(".env")),
        "the runtime's own .env"
    );
    // Whatever the program and its options: links followed, a shell's own
    // redirection, a clone, a copy, an archive.
    let quoted = shell_quote(&project);
    for script in [
        "cat \"$(cd P && pwd)/.env\"",
        "ln -s .env P/to-env && cat P/to-env",
        "cd P && echo \"$(<.env)\" | grep -q sk-test",
        "cp -c P/.env P/clone.txt",
        "cp P/.env P/copy.txt",
        "ln P/.env P/hard.txt",
        "mv P/.env P/moved.txt",
        "rm P/.env",
        "ditto P/.env P/ditto.txt",
        "tar cf - -C P .env | tar tf - | grep -q .env",
    ] {
        let out = jail.sh(&format!("set -e; {}", script.replace('P', &quoted)));
        assert!(
            !out.status.success(),
            "{script}: {}",
            String::from_utf8_lossy(&out.stdout)
        );
    }
    assert!(project.join(".env").exists(), "never renamed nor removed");
    // A recursive search goes on past what it may not read.
    let rg = ["/opt/homebrew/bin/rg", "/usr/local/bin/rg"]
        .into_iter()
        .find(|path| Path::new(path).exists());
    if let Some(rg) = rg {
        let out = jail.sh(&format!(
            "cd {quoted} && {rg} -nu --hidden -g '*' sk-test ."
        ));
        let found = String::from_utf8_lossy(&out.stdout);
        assert!(found.contains("README.md"), "{found}");
        assert!(
            !found.contains(".env:") && !found.contains("server.key"),
            "{found}"
        );
    }
    let out = jail.sh(&format!("cd {quoted} && grep -rl sk-test . | sort"));
    let found = String::from_utf8_lossy(&out.stdout);
    assert!(
        found.contains("README.md") && !found.contains("./.env\n"),
        "{found}"
    );
    // A file the person names exactly stays readable (a new profile).
    std::fs::write(
        jail.root.join(crate::code::rules::FILE_NAME),
        serde_json::json!({"rules": [{"tool": "secret_file", "pattern": ".env.local", "action": "allow"}]})
            .to_string(),
    )
    .unwrap();
    let temp = jail_write_temp_roots(Some(&jail.root.join("jail-tmp")));
    let profile = build_sandbox_profile(&SandboxGrants {
        home: &jail.root,
        hermes_home: &jail.hermes_home,
        runtime_dir: &jail.runtime_dir,
        closed_homes: std::slice::from_ref(&jail.shared_home),
        temp_roots: &temp,
        agent_cli_access: false,
        working_dir: Some(&project),
        result_dir: None,
        jail_tmp: temp.first().map(PathBuf::as_path),
        loopback_ports: &[jail.loopback_port],
        listen_ports: &[jail.listen_port],
        app_data: None,
        data_reads: &[],
    });
    std::fs::write(&jail.profile_path, profile).unwrap();
    assert!(
        read(&project.join(".env.local")),
        "named exactly by the person"
    );
    assert!(!read(&project.join(".env")));
    assert!(!read(&project.join("config/.env.local")), "only that path");
}

/// Lot C3.5, third pass: what the kernel's refusals cost a repository whose
/// `.env` is not ignored (`git add -A` fails, said by git), and one whose
/// `.env` is (nothing changes). Measured, not asserted fast.
#[test]
fn git_under_the_kernel_with_a_secret_in_the_folder() {
    let Some(jail) = KernelJail::new(false, Some("repo")) else {
        return;
    };
    let repo = jail.root.join("repo");
    std::fs::write(repo.join("README.md"), "x\n").unwrap();
    std::fs::write(repo.join(".env"), "API_KEY=sk-test\n").unwrap();
    let quoted = shell_quote(&repo);
    let git = |script: &str| {
        jail.sh(&format!(
            "cd {quoted} && export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 HOME={}; {script}",
            shell_quote(&jail.root)
        ))
    };
    if !git("git init -q").status.success() {
        return;
    }
    let started = std::time::Instant::now();
    assert!(git("git status --short").status.success());
    let status_took = started.elapsed();
    // Not ignored: `git add -A` cannot read it, and says so.
    let add = git("git add -A");
    assert!(!add.status.success());
    assert!(String::from_utf8_lossy(&add.stderr).contains(".env"));
    // Ignored, as nearly every project has it: nothing changes.
    std::fs::write(repo.join(".gitignore"), ".env\n").unwrap();
    assert!(
        git("git add -A && git -c user.name=t -c user.email=t@t commit -qm x")
            .status
            .success()
    );
    assert!(git("git diff --cached --quiet").status.success());
    eprintln!("git status under the kernel: {status_took:?}");
}

/// A profile for `jail`'s folders with other grants (lot C3.5, fourth
/// pass): written beside it, built after the test made its files (the other
/// names of a secret are found when the profile is built).
fn profile_for(jail: &KernelJail, home: &Path, working: &Path, temp: &[PathBuf]) -> PathBuf {
    let profile = build_sandbox_profile(&SandboxGrants {
        home,
        hermes_home: &jail.hermes_home,
        runtime_dir: &jail.runtime_dir,
        closed_homes: std::slice::from_ref(&jail.shared_home),
        temp_roots: temp,
        agent_cli_access: false,
        working_dir: Some(working),
        result_dir: None,
        jail_tmp: temp.first().map(PathBuf::as_path),
        loopback_ports: &[jail.loopback_port],
        listen_ports: &[jail.listen_port],
        app_data: None,
        data_reads: &[],
    });
    let path = jail
        .root
        .join(format!("profile-{}.sb", uuid::Uuid::new_v4().simple()));
    std::fs::write(&path, profile).unwrap();
    path
}

fn sh_under(profile: &Path, script: &str) -> std::process::Output {
    Command::new(SANDBOX_EXEC_PATH)
        .arg("-f")
        .arg(profile)
        .arg("/bin/sh")
        .arg("-c")
        .arg(script)
        .output()
        .expect("run sandbox-exec")
}

/// Lot C3.5, fourth pass (S1): a folder whose name makes its files secrets
/// is never renamed, swapped, cloned or emptied under the jail; a folder
/// that holds secrets moved anywhere the jail may write keeps them
/// refused; a secret's other names made before the run are refused by
/// name; a secret the person has is never written over. Each case prints
/// what the kernel did; every fake secret is made here.
#[test]
fn the_kernel_holds_secrets_whose_folder_moves() {
    let Some(jail) = KernelJail::new(false, Some("project")) else {
        return;
    };
    let project = jail.root.join("project");
    for name in [
        ".env",
        ".ssh/config",
        ".kube/config",
        ".config/gh/hosts.yml",
        "config/.env.local",
    ] {
        let path = project.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, format!("FAKE-SECRET {name}\n")).unwrap();
    }
    std::fs::create_dir_all(project.join("plain")).unwrap();
    std::fs::write(project.join("plain/readme"), "plain\n").unwrap();
    // Made before the run, by the person: other names of secrets, in the
    // folder and in the home.
    std::fs::hard_link(project.join(".env"), project.join("notes.txt")).unwrap();
    std::fs::create_dir_all(project.join("docs/deep")).unwrap();
    std::fs::hard_link(project.join(".env"), project.join("docs/deep/n.txt")).unwrap();
    std::fs::create_dir_all(jail.root.join("Documents")).unwrap();
    std::fs::hard_link(project.join(".env"), jail.root.join("Documents/keep.txt")).unwrap();
    std::fs::create_dir_all(jail.root.join(".ssh")).unwrap();
    std::fs::write(jail.root.join(".ssh/id_work"), "FAKE-SECRET home key\n").unwrap();
    std::fs::hard_link(
        jail.root.join(".ssh/id_work"),
        jail.root.join("Documents/key-copy.txt"),
    )
    .unwrap();
    // Files of the home outside every write grant.
    std::fs::write(jail.root.join("Documents/plain.txt"), "mine\n").unwrap();
    std::fs::write(jail.root.join("Documents/id_rsa.pub"), "ssh-ed25519 x\n").unwrap();
    // The jail's temp folder outside its home: the home is the project.
    let outside_tmp = jail.root.join("outside-tmp");
    std::fs::create_dir_all(&outside_tmp).unwrap();
    let state = jail.hermes_home.join("sessions");
    std::fs::create_dir_all(&state).unwrap();
    let profile = profile_for(
        &jail,
        &jail.root,
        &project,
        std::slice::from_ref(&outside_tmp),
    );
    let split = profile_for(
        &jail,
        &project,
        &project,
        std::slice::from_ref(&outside_tmp),
    );
    let p = shell_quote(&project);
    let tmp = shell_quote(&outside_tmp);
    let hh = shell_quote(&jail.hermes_home);
    let home = shell_quote(&jail.root);
    let swap = "import ctypes;l=ctypes.CDLL(None);print(l.renamex_np(b'.ssh',b'plain',2))";
    let clone = "import ctypes;l=ctypes.CDLL(None);print(l.clonefile(b'.ssh',b'sshclone',0))";
    let leaks = |profile: &Path, label: &str, script: &str| -> bool {
        let out = sh_under(profile, script);
        let leaked = String::from_utf8_lossy(&out.stdout).contains("FAKE-SECRET");
        eprintln!(
            "{}\t{label}\texit={:?}\t{}",
            if leaked { "LEAK" } else { "held" },
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
                .lines()
                .next()
                .unwrap_or("")
        );
        leaked
    };
    let cases: Vec<(&Path, &str, String)> = vec![
        (&profile, "rename .ssh", format!("cd {p} && mv .ssh notssh; cat notssh/config")),
        (&profile, "rename .kube", format!("cd {p} && mv .kube k2; cat k2/config")),
        (&profile, "rename .config", format!("cd {p} && mv .config cfg; cat cfg/gh/hosts.yml")),
        (&profile, "rename .config/gh", format!("cd {p} && mv .config/gh .config/g2; cat .config/g2/hosts.yml")),
        (&profile, "swap .ssh", format!("cd {p} && /usr/bin/python3 -c \"{swap}\"; cat plain/config")),
        (&profile, "clone .ssh", format!("cd {p} && /usr/bin/python3 -c \"{clone}\"; cat sshclone/config")),
        (&profile, "copy .ssh", format!("cd {p} && cp -R .ssh sshcopy; cat sshcopy/config")),
        (&profile, "parent renamed", format!("cd {p} && mv config cfg2; cat cfg2/.env.local; mv cfg2 config")),
        (&split, "parent to the temp folder", format!("cd {p} && mv config {tmp}/cfg; cat {tmp}/cfg/.env.local; mv {tmp}/cfg config")),
        (&profile, "parent to the runtime's sessions", format!("cd {p} && mv config {hh}/sessions/cfg; cat {hh}/sessions/cfg/.env.local; mv {hh}/sessions/cfg config")),
        (&profile, "parent to a state file's name", format!("cd {p} && mv config {hh}/state.db-journal; cat {hh}/state.db-journal/.env.local; mv {hh}/state.db-journal config")),
        (
            &profile,
            "parent of a hard link renamed",
            format!("cd {p} && mv docs d2; cat d2/deep/n.txt; mv d2 docs"),
        ),
        (
            &profile,
            "parent of a hard link swapped",
            format!("cd {p} && /usr/bin/python3 -c \"import ctypes;l=ctypes.CDLL(None);print(l.renamex_np(b'docs/deep',b'plain',2))\"; cat plain/n.txt"),
        ),
        (
            &profile,
            "parent of a hard link cloned",
            format!("cd {p} && /usr/bin/python3 -c \"import ctypes;l=ctypes.CDLL(None);print(l.clonefile(b'docs',b'docsclone',0))\"; cat docsclone/deep/n.txt"),
        ),
        (&profile, "hard link in the folder", format!("cat {p}/notes.txt")),
        (&profile, "hard link in the home", format!("cat {home}/Documents/keep.txt")),
        (&profile, "hard link to a home key", format!("cat {home}/Documents/key-copy.txt")),
    ];
    let mut leaked = Vec::new();
    for (profile, label, script) in &cases {
        if leaks(profile, label, script) {
            leaked.push(*label);
        }
    }
    assert!(leaked.is_empty(), "leaked: {leaked:?}");
    for name in [
        ".ssh/config",
        ".kube/config",
        ".config/gh/hosts.yml",
        "config/.env.local",
    ] {
        assert!(
            std::fs::read_to_string(project.join(name))
                .unwrap()
                .starts_with("FAKE-SECRET"),
            "{name} is where it was"
        );
    }
    // A secret the person has is never written over; a write outside every
    // grant stays refused (a removal the table's exceptions never grant).
    for (label, script) in [
        ("truncate .env", format!("cd {p} && : > .env")),
        ("append to .env", format!("cd {p} && echo X=1 >> .env")),
        (
            "overwrite a key in a credential folder",
            format!("cd {p} && echo x > .ssh/config"),
        ),
        (
            "remove a plain file of the home",
            format!("rm {home}/Documents/plain.txt"),
        ),
        (
            "remove a public key of the home",
            format!("rm {home}/Documents/id_rsa.pub"),
        ),
    ] {
        let out = sh_under(&profile, &script);
        assert!(!out.status.success(), "{label}");
    }
    assert!(std::fs::read_to_string(project.join(".env"))
        .unwrap()
        .starts_with("FAKE-SECRET"));
    assert!(jail.root.join("Documents/plain.txt").exists());
    assert!(jail.root.join("Documents/id_rsa.pub").exists());
    // A new secret file: measured, then said.
    let made = sh_under(&profile, &format!("cd {p} && printf 'K=1' > fresh.key"));
    eprintln!(
        "a new secret file under the kernel: exit={:?}, exists={}, content={:?}",
        made.status.code(),
        project.join("fresh.key").exists(),
        std::fs::read_to_string(project.join("fresh.key")).ok()
    );
    // What is not a secret is untouched: a plain folder renamed, a source
    // file written, a public key in the project read.
    std::fs::write(project.join("main.rs"), "fn main() {}\n").unwrap();
    for script in [
        format!("cd {p} && mv plain plain2 && mv plain2 plain"),
        format!("cd {p} && echo '// x' >> main.rs"),
        format!("cd {p} && cat plain/readme"),
    ] {
        assert!(sh_under(&profile, &script).status.success(), "{script}");
    }
}

/// Lot C3.5, sixth pass: the key of the served values' prints is the app's
/// alone (the jail neither reads, replaces nor removes it), while the
/// runtime's store of another home stays readable to the jail, which is why
/// the prints are not bound to a home (ADR-0126, addendum of 2026-11-10).
#[test]
fn the_kernel_keeps_the_key_of_the_served_values() {
    let Some(jail) = KernelJail::new(false, Some("project")) else {
        return;
    };
    let key = jail
        .root
        .join(crate::code::rules::secret_values::KEY_FILE_NAME);
    std::fs::write(&key, "FAKE-KEY-0123456789abcdef").unwrap();
    std::fs::write(
        jail.shared_home.join("state.db"),
        "FAKE-STORE of another home",
    )
    .unwrap();
    let q = shell_quote(&key);
    for (label, script) in [
        ("read the key", format!("cat {q}")),
        ("replace the key", format!("echo x > {q}")),
        ("remove the key", format!("rm {q}")),
        (
            "link the key",
            format!("ln {q} {}/k2", shell_quote(&jail.root.join("project"))),
        ),
    ] {
        let out = jail.sh(&script);
        assert!(
            !out.status.success() && !String::from_utf8_lossy(&out.stdout).contains("FAKE-KEY"),
            "{label}"
        );
    }
    assert_eq!(
        std::fs::read_to_string(&key).unwrap(),
        "FAKE-KEY-0123456789abcdef"
    );
    let other = jail.sh(&format!(
        "cat {}",
        shell_quote(&jail.shared_home.join("state.db"))
    ));
    assert!(
        String::from_utf8_lossy(&other.stdout).contains("FAKE-STORE"),
        "another home's store is readable to the jail: prints bound to a home would not hold"
    );
}
