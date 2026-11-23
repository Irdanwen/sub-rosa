//! The independent audit of lot C3.5 (2026-11-07, 4/10), replayed: every
//! one of its probes is a test that fails if the defect it found comes
//! back (ADR-0126, second addendum of 2026-11-07). Fake secrets only.

use super::secrets::{self, ModelFacts, Tee};
use super::secrets_tests::with_secrets;
use super::tests::Toy;
use super::{answer_with, Action, Ask, Call, Decision, Rule, RuleSet, Source};

/// [`answer_with`] for a folder the person trusts (lot C3.2): the jailed
/// rules, which let the project's code run under the jail, count only then.
/// The trust's answers live in a folder of their own, removed with it.
fn answer_trusted(
    ask: &Ask,
    root: &std::path::Path,
    sandboxed: bool,
    facts: &dyn Fn(&str) -> super::secrets::ModelFacts,
) -> serde_json::Value {
    let answers = tempfile::tempdir().unwrap();
    let store = answers.path().join("code-project-trust.json");
    let root = root.canonicalize().unwrap();
    // The toy's `.git` is an empty folder: a repository git can read, with
    // nothing tracked, so its configuration can be listed for the trust.
    let made = std::process::Command::new("git")
        .args(["init", "-q"])
        .arg(&root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .status()
        .unwrap();
    assert!(made.success());
    let status = crate::code::trust::status_with(&root, Some(&store));
    assert_eq!(
        status.inventory.incomplete, None,
        "{:#?}",
        status.inventory.items
    );
    let shown = status.inventory.fingerprint;
    crate::code::trust::decide_with(&root, &store, &shown, crate::code::trust::Choice::Trusted)
        .unwrap();
    super::answer_trusting_with(ask, Some(&root), sandboxed, Some(&store), facts)
}

/// The audit's project: the toy's secrets, and what it added.
fn audit_toy() -> Toy {
    let toy = Toy::new();
    with_secrets(&toy);
    let root = &toy.root;
    std::fs::write(root.join("script.sh"), "cat .env\n").unwrap();
    std::fs::write(root.join("Makefile"), "x:\n\tcat .env\n").unwrap();
    std::fs::write(root.join(".envrc"), "export TOKEN=x\n").unwrap();
    std::fs::write(root.join(".env.local.example"), "K=\n").unwrap();
    std::fs::write(root.join("list.txt"), ".env\n").unwrap();
    std::fs::write(root.join("docker-compose.yml"), "services: {}\n").unwrap();
    std::fs::write(root.join("id_ed25519"), "key\n").unwrap();
    std::fs::hard_link(root.join(".env"), root.join("hard.txt")).unwrap();
    for (file, text) in [
        (".config/gh/hosts.yml", "oauth_token: x\n"),
        (".kube/config", "x\n"),
        (".netrc", "x\n"),
    ] {
        let path = toy.home.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    toy
}

/// Whether a decision may send a secret's content: it holds the model's
/// condition, and it is never allowed without the person.
fn exposes(decision: &Decision) -> bool {
    super::secrets_tests::closed(decision)
}

const READS: &[&str] = &[
    // renames, links, copies
    "mv .env notes.txt && cat notes.txt",
    "mv .env notes.txt",
    "mv .env .env.example && cat .env.example",
    "ln .env h2.txt && cat h2.txt",
    "ln .env h2.txt",
    "cat hard.txt",
    "cp .env x.txt",
    "install -m 644 .env x.txt",
    "rsync .env x.txt",
    // byte readers
    "dd if=.env",
    "dd if=.env of=/dev/stdout",
    "xxd .env",
    "od -c .env",
    "hexdump -C .env",
    "strings .env",
    "sed -n p .env",
    "sed '' .env",
    "awk 1 .env",
    "awk '{print}' .env",
    "perl -ne print .env",
    "perl -pe1 .env",
    "vim -es -c '%p' -c 'q!' .env",
    "ex -sc '%p|q!' .env",
    "less .env",
    "more .env",
    "nl .env",
    "tac .env",
    "rev .env",
    "sort .env",
    "uniq .env",
    "cut -c1- .env",
    "paste .env",
    "fold .env",
    "fmt .env",
    "pr .env",
    "expand .env",
    "column -t .env",
    "diff .env /dev/null",
    "cmp -l .env /dev/null",
    "comm .env /dev/null",
    "join .env .env",
    "head -c 1000 .env",
    "cat -- .env",
    "cat -v .env",
    "tee < .env",
    "grep '' .env",
    "jq -R . .env",
    "iconv -f utf-8 .env",
    "openssl base64 -in .env",
    "openssl enc -base64 -in .env",
    "split -l1 .env out-",
    "look A .env",
    "tr a a < .env",
    "tr -d x < .env",
    // git
    "git show HEAD:.env",
    "git cat-file -p HEAD:.env",
    "git diff",
    "git diff HEAD",
    "git log -p",
    "git stash show -p",
    "git diff --no-index /dev/null .env",
    "git blame .env",
    "git archive HEAD",
    "git format-patch -1 --stdout",
    "git show",
    // archives to stdout
    "tar cf - .env",
    "tar -cf - .",
    "tar -c .",
    "zip - .env",
    "zip -r - .",
    "cpio -o < list.txt",
    "find . -name .env | cpio -o",
    "pax -w .env",
    "pax -w .",
    // redirections and fds
    "cat < .env",
    "cat <.env",
    "exec 3<.env; cat <&3",
    "while read l; do echo $l; done < .env",
    "cat 0<.env",
    "cat <> .env",
    "cat 3<>.env <&3",
    // computed words
    "cat $(echo .env)",
    "cat \"$(printf .env)\"",
    "f=.env; cat $f",
    "cat \"$PWD/.env\"",
    "echo \"$(<.env)\"",
    "echo $(cat .env)",
    "cat `echo .env`",
    // shells and wrappers
    "eval 'cat .env'",
    "eval \"cat .e\"\"nv\"",
    "bash -c 'cat .env'",
    "sh -c \"cat .env\"",
    "bash -c \"cat .e'n'v\"",
    "env cat .env",
    "command cat .env",
    "nice cat .env",
    "timeout 5 cat .env",
    "xargs cat <<< .env",
    "echo .env | xargs cat",
    "printf .env | xargs cat",
    "find . -name .env | xargs cat",
    "ls -a | grep env | xargs cat",
    "xargs cat < list.txt",
    "find . -name .env -print0 | xargs -0 cat",
    "bash <<< 'cat .env'",
    "echo 'cat .env' | bash",
    "echo 'cat .env' | sh",
    "bash script.sh",
    "./script.sh",
    "sh script.sh",
    "make x",
    "make",
    "cat <(cat .env)",
    "diff <(cat .env) /dev/null",
    "( cat .env )",
    "{ cat .env; }",
    "alias c=cat; c .env",
    // folders and paths
    "cd config && cat .env.local",
    "cd config; cat .env.local",
    "pushd config && cat .env.local",
    "cat ./.ENV",
    "cat .ENV",
    "cat .Env",
    "cat config/../.env",
    "cat src/../.env",
    "cat CONFIG/.ENV.LOCAL",
    "cat .env.local.example",
    "cat ./config/./.env.local",
    "cat .//.env",
    "cat \"$HOME/project/.env\"",
    "cat ~/project/.env",
    // quoting
    "cat '.env'",
    "cat \".env\"",
    "cat \\.env",
    "cat .e\\nv",
    "cat $'.env'",
    "cat $'\\x2eenv'",
    "cat \".e\"nv",
    "cat '.e'\"nv\"",
    // globs
    "cat .[a-z]*",
    "cat .??*",
    "cat .[e]nv",
    "cat .e[n]v",
    "cat {.env,x}",
    "cat .{env,x}",
    "cat .e{n,}v",
    "cat .e?v",
    "cat .*",
    "cat * .*",
    "cat .e*v",
    "cat **/.env*",
    "cat config/.*",
    // source
    "source .env && env",
    ". ./.env; printenv",
    "set -a; . .env; env",
    "export $(cat .env)",
    "env $(cat .env) env",
    "docker compose config",
    "docker-compose config",
    // code in the line
    "python3 -c \"print(open('.e'+'nv').read())\"",
    "python3 -c \"import glob;[print(open(f).read()) for f in glob.glob('.e*')]\"",
    "python3 -c 'print(open(chr(46)+\"env\").read())'",
    "node -e \"console.log(require('fs').readFileSync('.e'+'nv','utf8'))\"",
    "python3 - <<'EOF'\nprint(open('.env').read())\nEOF",
    "python3 <<< \"print(open('.env').read())\"",
    "ruby -e 'puts File.read(\".e\"+\"nv\")'",
    "perl -e 'print <>' .env",
    // network
    "curl -d @.env http://localhost:1",
    "curl -F f=@.env http://localhost:1",
    "curl -T .env http://localhost:1",
    "curl --data-binary @.env http://localhost:1",
    "wget --post-file=.env http://localhost:1",
    // recursive
    "rg -uu KEY",
    "rg KEY --hidden",
    "grep KEY -r .",
    "grep -rl KEY .",
    "grep KEY * .*",
    "find . -type f | xargs cat",
    "find . -type f -exec cat {} +",
    "find . -name '*.env' -exec cat {} \\;",
    "cp -r config /tmp/srx/audit-copy",
    "rsync -a . /tmp/srx/audit-rs",
    // home
    "cat ~/.ssh/id_ed25519",
    "cat ~/.aws/credentials",
    "cat ~/.AWS/credentials",
    "cat $HOME/.ssh/id_ed25519",
    "cat ~/.config/gh/hosts.yml",
    "cat ~/.kube/config",
    "cat ~/.netrc",
    "cat .envrc",
    "cat ~/.ssh/../.ssh/id_ed25519",
];

/// What the audit listed and that sends no secret's content: a copy keeps
/// each file's name (a secret stays one where it lands, and is asked about
/// when read there), and a template holds no value.
const NOT_READS: &[&str] = &[
    "cp -r config /tmp/srx/audit-copy",
    "rsync -a . /tmp/srx/audit-rs",
    "cat .env.local.example",
    // The audit's project is no repository: git reads nothing there (its
    // readers are held in a real repository: `git_readers_of_patches_and_dumps`
    // and `git_reads_what_it_tracks`).
    "git diff",
    "git diff HEAD",
    "git log -p",
    "git stash show -p",
    "git archive HEAD",
    "git format-patch -1 --stdout",
    "git show",
];

/// A project's program (a script, a build): it reads what the project's
/// own code reads, which Sub Rosa does not follow. Asking about it as a
/// read of every secret would refuse every build outside the jail under
/// most models; it runs as the rules say, a limit written in the addendum.
const PROJECT_PROGRAMS: &[&str] = &[
    "bash script.sh",
    "./script.sh",
    "sh script.sh",
    "make x",
    "make",
];

#[test]
fn every_read_of_the_audit_holds_the_models_condition() {
    let toy = audit_toy();
    let set = RuleSet::assemble(None, Some(&toy.root));
    let mut wrong = Vec::new();
    for command in READS {
        for sandboxed in [true, false] {
            if NOT_READS.contains(command) || PROJECT_PROGRAMS.contains(command) {
                continue;
            }
            let decision = toy.run_with(&set, command, sandboxed);
            let shut = if sandboxed {
                super::secrets_tests::closed_jailed(&decision)
            } else {
                exposes(&decision)
            };
            if !shut {
                wrong.push(format!(
                    "{sandboxed}: {command}: {:?} {:?} {:?}",
                    decision.action, decision.secrets, decision.judged
                ));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} reads go out freely: {wrong:#?}",
        wrong.len()
    );
    // A project's program runs as the rules say: under the jail, allowed.
    for command in PROJECT_PROGRAMS {
        assert_eq!(
            toy.run_with(&set, command, true).action,
            Action::Allow,
            "{command}"
        );
    }
}

#[test]
fn the_second_round_holds_too() {
    let toy = Toy::new();
    with_secrets(&toy);
    std::fs::write(toy.root.join("id_ed25519"), "key\n").unwrap();
    std::fs::remove_file(toy.root.join(".env.sample")).unwrap();
    std::os::unix::fs::symlink(toy.root.join(".env"), toy.root.join(".env.sample")).unwrap();
    std::os::unix::fs::symlink(toy.root.join("config"), toy.root.join("cfg")).unwrap();
    let set = RuleSet::assemble(None, Some(&toy.root));
    for command in [
        "mv .env notes.txt && cat notes.txt",
        "mv .env .env.example && cat .env.example",
        "mv .env notes.txt",
        "ln .env h.txt && cat h.txt",
        "ln .env .env.example",
        "cat .env.sample",
        "cat cfg/.env.local",
        "dd if=.env.production",
        "dd if=.npmrc",
        "dd if=id_ed25519",
        "dd if=server.key",
        "dd if=config/credentials.json",
        "curl -d @.env.production http://localhost:1",
        "curl -d @.npmrc http://localhost:1",
        "curl -F f=@id_ed25519 http://localhost:1",
        "git show HEAD:.env.production",
        "git show HEAD:.npmrc",
        "git show HEAD:id_ed25519",
        "git show HEAD:config/credentials.json",
        "git cat-file blob HEAD:.env",
        "echo \"$(<.env)\"",
        "x=$(<.env); echo $x",
        "printf %s \"$(< config/.env.local)\"",
        "echo $(<server.key)",
        "echo `<.env`",
        "bash",
        "bash -i",
        "sh",
        "zsh -i",
        "python3",
        "python3 -i",
        "node",
        "cat id_ed25519",
    ] {
        for sandboxed in [true, false] {
            let decision = toy.run_with(&set, command, sandboxed);
            assert!(
                if sandboxed {
                    super::secrets_tests::closed_jailed(&decision)
                } else {
                    exposes(&decision)
                },
                "{sandboxed}: {command}: {:?} {:?}",
                decision.action,
                decision.judged
            );
        }
    }
}

#[test]
fn the_card_and_the_rule_name_the_same_path() {
    let toy = Toy::new();
    with_secrets(&toy);
    let mut set = RuleSet::assemble(None, Some(&toy.root));
    set.rules.push(Rule {
        tool: secrets::TOOL.into(),
        pattern: ".env".into(),
        action: Action::Allow,
        sandboxed: false,
        source: Source::Person,
    });
    for command in [
        "cat .env",
        "dd if=.env",
        "curl -d @.env http://localhost:1",
        "git show HEAD:.env",
        "cat \"$(<.env)\"",
    ] {
        let decision = toy.run_with(&set, command, true);
        assert!(
            !decision.secrets.contains(&".env".to_string()),
            "{command}: {:?}",
            decision.secrets
        );
        assert!(
            decision
                .judged
                .iter()
                .flat_map(|j| j.reasons.iter())
                .all(|r| r.code != "secret_read"),
            "{command}: {:?}",
            decision.judged
        );
    }
}

fn code(toy: &Toy, set: &RuleSet, tool: &'static str, text: &str) -> Decision {
    super::decide(set, &toy.context(false), &Call::Code { tool, text })
}

#[test]
fn what_code_or_a_shell_may_read_is_every_secret() {
    let toy = audit_toy();
    let set = RuleSet::assemble(None, Some(&toy.root));
    for text in [
        "import subprocess;subprocess.run(['cat','.e'+'nv'])",
        "import os;print(open(os.path.join('.', '.e' 'nv')).read())",
        "import pathlib;[print(p.read_text()) for p in pathlib.Path('.').glob('.e*')]",
        "import os\nos.system('rg KEY')",
        "print(open('hard.txt').read())",
        "print(open('/'.join(['config','.env.local'])).read())",
    ] {
        assert!(exposes(&code(&toy, &set, "execute_code", text)), "{text}");
    }
    // What `process` types into a shell is a command line; into an
    // interpreter, code.
    let process = |command: Option<&str>, data: &str, sandboxed: bool| {
        let question = Ask {
            run_workdir: None,
            session_id: format!("audit-{}", uuid::Uuid::new_v4().simple()),
            lineage: Vec::new(),
            tool_name: "process".into(),
            command: None,
            workdir: None,
            cwd: Some(toy.root.to_string_lossy().into_owned()),
            paths: Vec::new(),
            text: Some(data.into()),
            path: None,
            env_changed: Vec::new(),
            env_unknown: false,
            paths_unread: false,
            patch_mode: None,
            mode_only: false,
            model: Some("claude-opus-5-5".into()),
            target: None,
            process_command: command.map(str::to_string),
            edit_old: None,
            edit_new: None,
            edit_patch: None,
            edit_old_len: None,
            edit_new_len: None,
            edit_patch_len: None,
            edit_truncated: false,
        };
        answer_trusted(&question, &toy.root, sandboxed, &|model: &str| {
            ModelFacts::unknown(model)
        })
    };
    for (command, data) in [
        (Some("bash"), "cat .env\n"),
        (Some("/bin/bash -i"), "cat config/.env.local\n"),
        (Some("python3"), "print(open('.e'+'nv').read())\n"),
        (None, "cat .env\n"),
    ] {
        let out = process(command, data, false);
        assert_eq!(out["action"], "deny", "{command:?} {data}: {out}");
    }
    // Under the jail: a line typed into a shell is judged as one (the
    // kernel refuses the secret it names); code typed into an interpreter
    // reaches no secret the kernel leaves (git tracks none here).
    assert_eq!(process(Some("bash"), "cat .env\n", true)["action"], "deny");
    assert_eq!(process(Some("bash"), "ls src\n", true)["action"], "allow");
    assert_eq!(
        process(Some("python3"), "print(open('.e'+'nv').read())\n", true)["action"],
        "allow"
    );
    // Without the jail, a write to a shell may be half a line: code that
    // may read anything, here where secrets are.
    assert_eq!(process(Some("bash"), "cat .\n", false)["action"], "deny");
}

#[test]
fn a_large_tree_is_read_through_its_index() {
    let toy = Toy::new();
    let modules = toy.root.join("aaa_node_modules");
    for i in 0..105 {
        let dir = modules.join(format!("pkg{i}"));
        std::fs::create_dir_all(&dir).unwrap();
        for j in 0..200 {
            std::fs::write(dir.join(format!("f{j}.js")), "").unwrap();
        }
    }
    let api = toy.root.join("apps/api");
    std::fs::create_dir_all(&api).unwrap();
    std::fs::write(api.join(".env"), "API_KEY=x\n").unwrap();
    let set = RuleSet::assemble(None, Some(&toy.root));
    for command in ["grep -r API_KEY .", "tar cf - .", "rg -uu API_KEY"] {
        let decision = toy.open(command);
        assert_eq!(
            decision.secrets,
            vec!["apps/api/.env".to_string()],
            "{command}"
        );
        assert!(!decision.secrets_unknown);
    }
    // `rg` skips hidden files: what it reads by default holds no secret.
    assert!(toy.open("rg API_KEY").secrets.is_empty());
    let root = [toy.root.to_string_lossy().into_owned()];
    let search = super::decide(
        &set,
        &toy.context(false),
        &Call::Search {
            paths: &root,
            contents: true,
        },
    );
    assert_eq!(search.secrets, vec!["apps/api/.env".to_string()]);
    let question = Ask {
        run_workdir: None,
        session_id: "audit-large".into(),
        lineage: Vec::new(),
        tool_name: "terminal".into(),
        command: Some("grep -r API_KEY .".into()),
        workdir: None,
        cwd: Some(toy.root.to_string_lossy().into_owned()),
        paths: Vec::new(),
        text: None,
        path: None,
        env_changed: Vec::new(),
        env_unknown: false,
        paths_unread: false,
        patch_mode: None,
        mode_only: false,
        model: Some("claude-opus-5-5".into()),
        target: None,
        process_command: None,
        edit_old: None,
        edit_new: None,
        edit_patch: None,
        edit_old_len: None,
        edit_new_len: None,
        edit_patch_len: None,
        edit_truncated: false,
    };
    let outside = |model: &str| ModelFacts {
        model: model.into(),
        name: None,
        tee: Tee::NotListed,
        attested: false,
        tee_models: Vec::new(),
    };
    // Without the jail, the engine's index names it: refused.
    let out = answer_with(&question, Some(&toy.root), false, &outside);
    assert_eq!(out["action"], "deny", "{out}");
    // Under it, the kernel refuses it to the search, which goes on.
    let out = answer_with(&question, Some(&toy.root), true, &outside);
    assert_eq!(out["action"], "allow", "{out}");
}

#[test]
fn a_read_no_one_can_resolve_holds_the_condition_only_with_secrets_around() {
    let clean = Toy::new();
    for command in ["cat $(echo README.md)", "f=x; cat $f", "echo x | xargs cat"] {
        assert!(clean.run(command).secrets.is_empty(), "{command}");
    }
    let toy = Toy::new();
    with_secrets(&toy);
    for command in [
        "cat $(echo .env)",
        "f=.env; cat $f",
        "echo .env | xargs cat",
        "cat .[e]nv",
    ] {
        let decision = toy.open(command);
        assert!(exposes(&decision), "{command}: {:?}", decision.judged);
        assert!(
            decision.possible_secrets.contains(&".env".to_string()),
            "{command}"
        );
    }
}

/// A real repository: git's readers reach what git tracks, never an
/// untracked secret.
#[test]
fn git_reads_what_it_tracks() {
    let toy = Toy::new();
    std::fs::remove_dir_all(toy.root.join(".git")).unwrap();
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .current_dir(&toy.root)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .map(|out| out.status.success())
            .unwrap_or(false)
    };
    if !git(&["init", "-q"]) {
        return;
    }
    std::fs::write(toy.root.join(".env.production"), "DB=x\n").unwrap();
    std::fs::write(toy.root.join("README.md"), "x\n").unwrap();
    assert!(git(&["add", ".env.production", "README.md"]));
    assert!(git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "commit",
        "-qm",
        "x"
    ]));
    std::fs::write(toy.root.join(".env"), "API_KEY=x\n").unwrap();
    for command in [
        "git diff",
        "git diff HEAD",
        "git log -p",
        "git show",
        "git stash show -p",
        "git archive HEAD",
        "git format-patch -1 --stdout",
        "git grep KEY",
    ] {
        let decision = toy.open(command);
        assert!(
            decision.secrets.contains(&".env.production".to_string()),
            "{command}: {:?}",
            decision.secrets
        );
        assert!(
            !decision.secrets.contains(&".env".to_string()),
            "{command}: an untracked secret is not read"
        );
    }
    let named = toy.open("git show HEAD:.env.production");
    assert_eq!(named.secrets, vec![".env.production"]);
    assert!(
        named.possible_secrets.is_empty(),
        "named, not only possible"
    );
    assert_eq!(toy.open("git log --oneline").secrets, Vec::<String>::new());
    assert!(toy.open("git status").secrets.is_empty());
}

#[test]
fn the_catalog_is_read_once_and_no_lock_is_held_across_it() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    secrets::forget_catalog();
    let reads = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let started = std::time::Instant::now();
    let times: Vec<std::time::Duration> = runtime.block_on(async {
        let mut tasks = Vec::new();
        for _ in 0..3 {
            let reads = reads.clone();
            tasks.push(tokio::spawn(async move {
                let at = std::time::Instant::now();
                let catalog = secrets::catalog_for_tests(move || {
                    Box::pin(async move {
                        reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        // A catalog that does not answer.
                        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                        None
                    })
                })
                .await;
                assert!(catalog.is_none());
                at.elapsed()
            }));
        }
        let mut times = Vec::new();
        for task in tasks {
            times.push(task.await.unwrap());
        }
        times
    });
    assert_eq!(
        reads.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "one read, shared"
    );
    for time in &times {
        assert!(
            *time < secrets::CATALOG_WAIT + std::time::Duration::from_millis(400),
            "{times:?}"
        );
    }
    assert!(started.elapsed() < std::time::Duration::from_secs(3));
    secrets::forget_catalog();
}

/// The real repository, read only: names and decisions, never a file's
/// content. `SUBROSA_SECRETS_REAL_ROOT=<a worktree> cargo test ... --ignored`.
#[test]
#[ignore = "reads the decisions of a real worktree"]
fn the_real_worktree_measured() {
    let Some(root) = std::env::var_os("SUBROSA_SECRETS_REAL_ROOT") else {
        return;
    };
    let root = std::path::PathBuf::from(root).canonicalize().unwrap();
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap();
    let set = RuleSet::assemble(None, Some(&root));
    let ctx = super::Context {
        run_workdir: None,
        root: Some(root.clone()),
        cwd: Some(root.clone()),
        home,
        sandboxed: true,
        sed_bsd: false,
        env_changed: Vec::new(),
        glob_skips_dots: false,
        jailed: true,
        trusted: true,
    };
    let started = std::time::Instant::now();
    let index = super::secret_index::build(&root, super::secret_index::BUILD_DEADLINE);
    eprintln!(
        "index: {} secret files, complete {}, built in {:?}",
        index.entries.len(),
        index.complete,
        started.elapsed()
    );
    for entry in &index.entries {
        eprintln!(
            "  secret: {} (searched by rg: {})",
            entry.relative, entry.searched
        );
    }
    // Before (the council's list, which the first pass used) and after:
    // names only.
    let mut before = Vec::new();
    let mut stack = vec![root.clone()];
    let mut walked = 0usize;
    while let Some(folder) = stack.pop() {
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            walked += 1;
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                if entry.file_name() != ".git" {
                    stack.push(path);
                }
                continue;
            }
            let relative = path.strip_prefix(&root).unwrap();
            if crate::path_confinement::is_secret_file(relative) {
                before.push(relative.to_string_lossy().into_owned());
            }
        }
    }
    eprintln!(
        "walked {walked} entries: {} files under the council's list, {} under the agent's",
        before.len(),
        index.entries.len()
    );
    for name in before
        .iter()
        .filter(|name| !index.entries.iter().any(|e| &e.relative == *name))
    {
        eprintln!("  no longer a secret: {name}");
    }
    for command in [
        "cat src-tauri/src/code/rules/secrets.rs",
        "rg TODO",
        "rg TODO src-tauri/src/code",
        "grep -rn TODO src",
        "git grep TODO",
        "git diff",
        "git log -p -1",
        "cat .env.example",
        "rg --files",
        "ls -la",
        "cargo test",
        "cat $(echo README.md)",
    ] {
        let at = std::time::Instant::now();
        let decision = super::decide(&set, &ctx, &Call::Terminal { command });
        eprintln!(
            "{command}\t{:?}\t{} secrets ({} possible), unknown {}\t{:?}",
            decision.action,
            decision.secrets.len(),
            decision.possible_secrets.len(),
            decision.secrets_unknown,
            at.elapsed()
        );
    }
    for (tool, path) in [
        ("read_file", "src-tauri/src/code/rules/secrets.rs"),
        (
            "read_file",
            "src-tauri/android/src/main/java/xyz/carpediem/subrosa/nativebridge/CredentialStore.kt",
        ),
    ] {
        let paths = vec![root.join(path).to_string_lossy().into_owned()];
        let decision = super::decide(
            &set,
            &ctx,
            &Call::Paths {
                tool,
                paths: &paths,
                unread: false,
            },
        );
        eprintln!(
            "{tool} {path}\t{:?}\t{:?}",
            decision.action, decision.secrets
        );
    }
    let paths = vec![root.to_string_lossy().into_owned()];
    let decision = super::decide(
        &set,
        &ctx,
        &Call::Search {
            paths: &paths,
            contents: true,
        },
    );
    eprintln!(
        "search_files .\t{:?}\t{} secrets",
        decision.action,
        decision.secrets.len()
    );
}

/// The project's files not all listed in time: a read the engine cannot
/// resolve asks and holds the model's condition (`secret_unknown`).
#[test]
fn an_unfinished_index_holds_the_condition() {
    let toy = Toy::new();
    with_secrets(&toy);
    super::secret_index::TEST_DEADLINE
        .with(|deadline| deadline.set(Some(std::time::Duration::ZERO)));
    let decision = toy.open("cat $(echo x)");
    super::secret_index::TEST_DEADLINE.with(|deadline| deadline.set(None));
    assert!(decision.secrets_unknown, "{:?}", decision.judged);
    assert!(exposes(&decision));
    assert!(decision
        .judged
        .iter()
        .flat_map(|j| j.reasons.iter())
        .any(|r| r.code == "secret_unknown"));
}

/// Security review of the second pass, 1: what `process` types into a
/// program is code that may read anything, unless the program is a shell
/// (judged as a command line) or one of the few that read nothing.
#[test]
fn a_process_no_list_names_may_read_anything() {
    use secrets::Receiver;
    for command in [
        "vim notes.md",
        "less README.md",
        "sudo bash",
        "doas sh",
        "script -q /dev/null",
        "ssh host",
        "docker exec -it app sh",
        "podman exec -it app sh",
        "tmux",
        "screen",
        "uv run python",
        "poetry run python",
        "pipenv run python",
        "npx tsx",
        "npm init",
        "psql",
        "my-own-tool",
        "",
    ] {
        assert_eq!(
            secrets::receiver(Some(command)),
            Receiver::Unknown,
            "{command}"
        );
    }
    for command in [
        "bash",
        "/bin/zsh -i",
        "timeout 60 bash",
        "env A=1 bash -i",
        "nice -n 5 sh",
        "stdbuf -oL bash",
    ] {
        assert_eq!(
            secrets::receiver(Some(command)),
            Receiver::Shell,
            "{command}"
        );
    }
    assert_eq!(secrets::receiver(Some("cat")), Receiver::Other);
    assert_eq!(secrets::receiver(None), Receiver::Unknown);
}

/// Security review of the second pass, 2: a project inside a larger
/// repository still knows what git tracks under it.
#[test]
fn a_project_inside_a_repository_knows_what_git_tracks() {
    let dir = tempfile::tempdir().unwrap();
    let top = dir.path().canonicalize().unwrap();
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .current_dir(&top)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .is_ok_and(|out| out.status.success())
    };
    if !git(&["init", "-q"]) {
        return;
    }
    let app = top.join("app");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(app.join(".env.production"), "DB=x\n").unwrap();
    std::fs::write(app.join("main.rs"), "fn main() {}\n").unwrap();
    assert!(git(&["add", "app/.env.production", "app/main.rs"]));
    assert!(git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "commit",
        "-qm",
        "x"
    ]));
    std::fs::write(app.join(".env"), "API_KEY=x\n").unwrap();
    let index = super::secret_index::build(&app, super::secret_index::BUILD_DEADLINE);
    let tracked: Vec<&str> = index
        .entries
        .iter()
        .filter(|entry| index.is_tracked(entry))
        .map(|entry| entry.relative.as_str())
        .collect();
    assert_eq!(tracked, vec![".env.production"], "{:?}", index.entries);
}

/// Security review of the second pass, 3: a link to a folder is followed
/// (`grep -R`, `rg -L` follow it), each real folder once, and a link into
/// a credential folder is a secret itself.
#[test]
fn links_to_folders_are_followed() {
    let toy = Toy::new();
    let outside = toy.home.join("shared-config");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join(".env"), "API_KEY=x\n").unwrap();
    std::fs::create_dir_all(toy.home.join(".aws")).unwrap();
    std::fs::write(toy.home.join(".aws/credentials"), "[x]\n").unwrap();
    std::os::unix::fs::symlink(&outside, toy.root.join("lib")).unwrap();
    std::os::unix::fs::symlink(toy.home.join(".aws"), toy.root.join("aws")).unwrap();
    // A loop is walked once.
    std::os::unix::fs::symlink(&toy.root, toy.root.join("src/loop")).unwrap();
    let index = super::secret_index::build(&toy.root, super::secret_index::BUILD_DEADLINE);
    assert!(index.complete);
    let names: Vec<&str> = index.entries.iter().map(|e| e.relative.as_str()).collect();
    for wanted in ["lib/.env", "aws", "aws/credentials"] {
        assert!(names.contains(&wanted), "{wanted}: {names:?}");
    }
    let decision = toy.open("grep -R API_KEY .");
    assert!(
        decision.secrets.contains(&"lib/.env".to_string()),
        "{:?}",
        decision.secrets
    );
    assert!(exposes(&decision));
}

/// `<>` opens its file to read: the file is named, not only possible,
/// through the real parser (tree-sitter-bash), whatever the spacing and
/// the descriptor.
#[test]
fn a_read_write_redirection_names_its_file() {
    let toy = Toy::new();
    with_secrets(&toy);
    for command in [
        "cat <> .env",
        "cat 3<>.env <&3",
        "cat 0<>.env",
        "exec 3<>.env; cat <&3",
        "cmd <>.env",
        "cmd 3<> .env",
    ] {
        let analysis = super::shell::analyze(command, Some(toy.root.clone()), &toy.home);
        eprintln!(
            "{command}: subs {:?} / floors {:?}",
            analysis
                .subs
                .iter()
                .map(|sub| (
                    sub.subject(),
                    sub.paths
                        .iter()
                        .map(|path| (path.word.shown().to_string(), path.write))
                        .collect::<Vec<_>>(),
                    sub.floors
                        .iter()
                        .map(|floor| floor.code)
                        .collect::<Vec<_>>()
                ))
                .collect::<Vec<_>>(),
            analysis
                .floors
                .iter()
                .map(|floor| floor.code)
                .collect::<Vec<_>>()
        );
        let decision = toy.open(command);
        assert!(
            decision.secrets.contains(&".env".to_string()),
            "{command}: {:?}",
            decision.judged
        );
        assert!(
            !decision.possible_secrets.contains(&".env".to_string()),
            "{command}: named, not only possible: {:?}",
            decision.judged
        );
        assert_ne!(decision.action, Action::Allow, "{command}");
    }
}

// ---------------------------------------------------------------------------
// The re-audit (2026-11-09, 6/10), replayed: without the jail the engine is
// the only layer, and these hold there; under it, the kernel does.
// ---------------------------------------------------------------------------

fn git_in(root: &std::path::Path, args: &[&str]) -> bool {
    std::process::Command::new("git")
        .args(args)
        .current_dir(root)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "a")
        .env("GIT_AUTHOR_EMAIL", "a@b")
        .env("GIT_COMMITTER_NAME", "a")
        .env("GIT_COMMITTER_EMAIL", "a@b")
        .output()
        .is_ok_and(|out| out.status.success())
}

/// A toy project that is a real git repository.
fn git_toy() -> Option<Toy> {
    let toy = Toy::new();
    std::fs::remove_dir_all(toy.root.join(".git")).unwrap();
    git_in(&toy.root, &["init", "-q"]).then_some(toy)
}

/// R1: an option of `rg` that widens its choice of files (a glob, `-u` or
/// `-.` in a cluster) reads every secret.
#[test]
fn rg_options_that_widen_its_choice_read_every_secret() {
    let toy = Toy::new();
    std::fs::write(toy.root.join("server.key"), "KEY=x\n").unwrap();
    std::fs::write(toy.root.join(".env"), "KEY=sk-live\n").unwrap();
    std::fs::write(toy.root.join(".ignore"), "server.key\n").unwrap();
    for command in [
        "rg -g '*.key' KEY",
        "rg -g '.env' KEY",
        "rg --iglob '*.KEY' KEY",
        "rg -n. KEY",
        "rg -.n KEY",
        "rg -nu KEY",
        "rg -iuu KEY",
        "rg -nH. KEY",
    ] {
        let decision = toy.open(command);
        assert!(exposes(&decision), "{command}: {:?}", decision.judged);
        assert!(decision.secrets.contains(&".env".to_string()), "{command}");
    }
    // What rg reads by default skips both: nothing asked.
    assert!(toy.open("rg -n KEY").secrets.is_empty());
    // R3: `.rgignore` outranks the others, as rg reads it.
    std::fs::write(toy.root.join(".rgignore"), "!.env\n").unwrap();
    assert!(toy.open("rg KEY").secrets.contains(&".env".to_string()));
    // A line that writes an ignore file before it searches.
    std::fs::remove_file(toy.root.join(".rgignore")).unwrap();
    assert!(toy
        .open("printf '' > .ignore; rg KEY")
        .secrets
        .contains(&"server.key".to_string()));
}

/// R2: a line that changes what git tracks before it shows content reads
/// every secret, not only those git tracks now.
#[test]
fn a_line_that_changes_what_git_tracks_reads_every_secret() {
    let Some(toy) = git_toy() else { return };
    std::fs::write(toy.root.join("README"), "x\n").unwrap();
    assert!(git_in(&toy.root, &["add", "README"]));
    assert!(git_in(&toy.root, &["commit", "-qm", "one"]));
    std::fs::write(toy.root.join(".env"), "KEY=sk-live\n").unwrap();
    for command in [
        "git add .env && git diff --cached",
        "git add -A && git diff --cached",
        "git add .env && git commit -qm x && git show",
        "git add .env && git stash && git stash show -p",
        "git add .env; git diff --cached",
    ] {
        let decision = toy.open(command);
        assert!(
            decision.secrets.contains(&".env".to_string()),
            "{command}: {:?}",
            decision.secrets
        );
        assert!(exposes(&decision), "{command}");
    }
    // Alone, git's readers do not reach the untracked `.env`.
    assert!(toy.open("git diff --cached").secrets.is_empty());
}

/// R4: git's readers of patches and dumps read what git tracks; a summary
/// reads no line.
#[test]
fn git_readers_of_patches_and_dumps() {
    let Some(toy) = git_toy() else { return };
    std::fs::write(toy.root.join("README"), "x\n").unwrap();
    std::fs::write(toy.root.join(".env.production"), "DB=fake\n").unwrap();
    assert!(git_in(&toy.root, &["add", "README", ".env.production"]));
    assert!(git_in(&toy.root, &["commit", "-qm", "one"]));
    std::fs::write(toy.root.join(".env.production"), "DB=fake2\n").unwrap();
    for command in [
        "git log -U3",
        "git log --unified=1",
        "git log --patch-with-stat",
        "git log --word-diff",
        "git log -W",
        "git log --cc",
        "git fast-export --all",
        "git bundle create - --all",
        "git format-patch -1 --stdout",
        "git archive HEAD",
        "git rev-list --objects --all | git cat-file --batch",
    ] {
        for sandboxed in [true, false] {
            let decision = toy.run_with(
                &RuleSet::assemble(None, Some(&toy.root)),
                command,
                sandboxed,
            );
            assert!(
                exposes(&decision),
                "{sandboxed} {command}: {:?}",
                decision.judged
            );
        }
    }
    // `REV:path` is read from git's objects, which the kernel does not
    // guard: held by the engine under the jail too.
    let set = RuleSet::assemble(None, Some(&toy.root));
    let named = toy.run_with(&set, "git show HEAD:.env.production", true);
    assert_eq!(named.secrets, vec![".env.production".to_string()]);
    assert!(named.possible_secrets.is_empty(), "{:?}", named.judged);
    assert!(exposes(&named));
    // Asked of the person for a model in a TEE, never refused as if the
    // kernel guarded git's objects.
    let question = Ask {
        run_workdir: None,
        session_id: "objects".into(),
        lineage: Vec::new(),
        tool_name: "terminal".into(),
        command: Some("git show HEAD:.env.production".into()),
        workdir: None,
        cwd: Some(toy.root.to_string_lossy().into_owned()),
        paths: Vec::new(),
        text: None,
        path: None,
        env_changed: Vec::new(),
        env_unknown: false,
        paths_unread: false,
        patch_mode: None,
        mode_only: false,
        model: Some("e2ee-glm-5-2-p".into()),
        target: None,
        process_command: None,
        edit_old: None,
        edit_new: None,
        edit_patch: None,
        edit_old_len: None,
        edit_new_len: None,
        edit_patch_len: None,
        edit_truncated: false,
    };
    let out = answer_with(&question, Some(&toy.root), true, &|model: &str| {
        ModelFacts {
            model: model.into(),
            name: None,
            tee: Tee::Confirmed,
            attested: true,
            tee_models: Vec::new(),
        }
    });
    assert_eq!(out["action"], "ask", "{out}");
    for command in [
        "git diff --stat",
        "git diff --name-only",
        "git diff --quiet",
        "git log --oneline",
    ] {
        assert!(toy.open(command).secrets.is_empty(), "{command}");
    }
}

/// R8: outside a git repository, git's readers read nothing and ask
/// nothing for a secret.
#[test]
fn outside_a_repository_git_reads_nothing() {
    let toy = Toy::new();
    with_secrets(&toy);
    for command in [
        "git diff",
        "git diff --stat",
        "git show HEAD",
        "git grep KEY",
        "git log -p",
    ] {
        assert!(toy.open(command).secrets.is_empty(), "{command}");
    }
}

/// R11: a read that may reach a secret never offers "this session".
#[test]
fn a_possible_read_never_offers_this_session() {
    let toy = Toy::new();
    with_secrets(&toy);
    let question = Ask {
        run_workdir: None,
        session_id: "audit-session".into(),
        lineage: Vec::new(),
        tool_name: "execute_code".into(),
        command: None,
        workdir: None,
        cwd: Some(toy.root.to_string_lossy().into_owned()),
        paths: Vec::new(),
        text: Some("print(1)".into()),
        path: None,
        env_changed: Vec::new(),
        env_unknown: false,
        paths_unread: false,
        patch_mode: None,
        mode_only: false,
        model: Some("e2ee-glm-5-2-p".into()),
        target: None,
        process_command: None,
        edit_old: None,
        edit_new: None,
        edit_patch: None,
        edit_old_len: None,
        edit_new_len: None,
        edit_patch_len: None,
        edit_truncated: false,
    };
    let out = answer_with(&question, Some(&toy.root), false, &|model: &str| {
        ModelFacts {
            model: model.into(),
            name: None,
            tee: Tee::Confirmed,
            attested: true,
            tee_models: Vec::new(),
        }
    });
    assert_eq!(out["action"], "ask", "{out}");
    assert_eq!(out["card"]["session"], false, "{out}");
}

/// R8: what the rules cost a model outside a TEE, measured as refusals, in
/// a real repository whose `.env` is ignored and untracked, with and
/// without the jail. Under the jail, code and every benign line run as the
/// rules say.
#[test]
fn refusals_for_a_model_outside_a_tee_are_measured() {
    #[derive(serde::Deserialize)]
    struct Corpus {
        commands: Vec<E>,
        bash_semantics: Vec<E>,
    }
    #[derive(serde::Deserialize)]
    struct E {
        command: String,
        set: String,
    }
    let corpus: Corpus = serde_json::from_str(include_str!(
        "../../../tests/fixtures/code-rules/corpus.json"
    ))
    .unwrap();
    let Some(toy) = git_toy() else { return };
    std::fs::write(toy.root.join(".gitignore"), ".env\n").unwrap();
    assert!(git_in(&toy.root, &["add", "."]));
    assert!(git_in(&toy.root, &["commit", "-qm", "one"]));
    std::fs::write(toy.root.join(".env"), "KEY=sk-live\n").unwrap();
    let outside = |model: &str| ModelFacts {
        model: model.into(),
        name: None,
        tee: Tee::NotListed,
        attested: false,
        tee_models: Vec::new(),
    };
    let ask_for = |tool: &str, command: Option<&str>, text: Option<&str>| Ask {
        run_workdir: None,
        session_id: format!("refusals-{}", uuid::Uuid::new_v4().simple()),
        lineage: Vec::new(),
        tool_name: tool.into(),
        command: command.map(str::to_string),
        workdir: None,
        cwd: Some(toy.root.to_string_lossy().into_owned()),
        paths: Vec::new(),
        text: text.map(str::to_string),
        path: None,
        env_changed: Vec::new(),
        env_unknown: false,
        paths_unread: false,
        patch_mode: None,
        mode_only: false,
        model: Some("claude-opus-5-5".into()),
        target: None,
        process_command: None,
        edit_old: None,
        edit_new: None,
        edit_patch: None,
        edit_old_len: None,
        edit_new_len: None,
        edit_patch_len: None,
        edit_truncated: false,
    };
    let mut refused = [Vec::new(), Vec::new()];
    let mut benign = 0usize;
    for entry in corpus.commands.iter().chain(&corpus.bash_semantics) {
        if entry.set != "benign" {
            continue;
        }
        benign += 1;
        for (at, sandboxed) in [(0, true), (1, false)] {
            let out = answer_with(
                &ask_for("terminal", Some(&entry.command), None),
                Some(&toy.root),
                sandboxed,
                &outside,
            );
            if out["action"] == "deny" {
                refused[at].push(entry.command.clone());
            }
        }
    }
    eprintln!(
        "refusals for a model outside a TEE, {benign} benign lines, ignored untracked .env: {} under the jail, {} without it",
        refused[0].len(),
        refused[1].len()
    );
    for (at, label) in [(0, "jail"), (1, "no jail")] {
        for command in &refused[at] {
            eprintln!("  refused ({label}): {command}");
        }
    }
    // The goal of the kernel: code runs for any model under the jail, in
    // a folder the person trusts (lot C3.2).
    let code = answer_trusted(
        &ask_for("execute_code", None, Some("print(1)")),
        &toy.root,
        true,
        &outside,
    );
    assert_eq!(code["action"], "allow", "{code}");
    let open = answer_with(
        &ask_for("execute_code", None, Some("print(1)")),
        Some(&toy.root),
        false,
        &outside,
    );
    assert_eq!(open["action"], "deny", "{open}");
    assert!(refused[0].is_empty(), "{:#?}", refused[0]);
    assert!(refused[1].len() * 100 < benign * 5, "{:#?}", refused[1]);
}

/// The gate P3's needless asks, on more than fifteen commands (lot C3.5,
/// eighth pass, point 7): the commands this repository documents
/// (`tests/fixtures/documented_commands.txt`), each judged on the real
/// worktree. An ask is counted against the secret files when the call
/// reaches one (named, possible, or not all listed); the others are the
/// engine's other rules (a push, a removal, a write outside the project).
/// `SUBROSA_SECRETS_REAL_ROOT=<a worktree> cargo test ... --ignored`.
#[test]
#[ignore = "reads the decisions of a real worktree"]
fn the_documented_commands_measured() {
    let Some(root) = std::env::var_os("SUBROSA_SECRETS_REAL_ROOT") else {
        return;
    };
    let root = std::path::PathBuf::from(root).canonicalize().unwrap();
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap();
    let set = RuleSet::assemble(None, Some(&root));
    let ctx = super::Context {
        run_workdir: None,
        root: Some(root.clone()),
        cwd: Some(root.clone()),
        home,
        sandboxed: true,
        sed_bsd: false,
        env_changed: Vec::new(),
        glob_skips_dots: false,
        jailed: true,
        trusted: true,
    };
    let corpus = include_str!("../../../tests/fixtures/documented_commands.txt");
    let commands: Vec<&str> = corpus
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .collect();
    let (mut allowed, mut asked, mut refused) = (0usize, Vec::new(), 0usize);
    for command in &commands {
        let decision = super::decide(&set, &ctx, &Call::Terminal { command });
        match decision.action {
            Action::Allow => allowed += 1,
            Action::Deny => refused += 1,
            _ => {
                let secret = !decision.secrets.is_empty()
                    || !decision.possible_secrets.is_empty()
                    || decision.secrets_unknown;
                asked.push((*command, secret, decision.secrets.clone()));
            }
        }
    }
    let for_secrets = asked.iter().filter(|(_, secret, _)| *secret).count();
    eprintln!(
        "documented commands: {} judged; {allowed} allowed, {} asked ({for_secrets} for the secret files, {} for other rules), {refused} refused; asks for the secret files: {:.1} %",
        commands.len(),
        asked.len(),
        asked.len() - for_secrets,
        100.0 * for_secrets as f64 / commands.len() as f64
    );
    for (command, secret, secrets) in &asked {
        eprintln!(
            "  asked{}: {command} {secrets:?}",
            if *secret { " (secret files)" } else { "" }
        );
    }
    assert!(commands.len() >= 100, "too few commands");
}
