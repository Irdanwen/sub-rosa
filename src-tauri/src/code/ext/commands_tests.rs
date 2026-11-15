//! The project's commands, agents and references (lot C3.3).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::agents::{self, EXPLORE_TOOLS};
use super::commands::{self, cut, expand, Expanded, Judge, Piece, Places, Refusal};
use super::references;
use super::tauri_commands::{expand_in, ExpandRequest};
use crate::code::rules::Action;
use crate::code::trust::{decide_with, granted_with, status_with, Choice};

struct Folder {
    _dir: tempfile::TempDir,
    base: PathBuf,
    root: PathBuf,
    /// The app's data folder (the trust's answers beside it).
    data: PathBuf,
}

impl Folder {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let root = base.join("project");
        let data = base.join("data");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        Self {
            _dir: dir,
            base,
            root,
            data,
        }
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn store(&self) -> PathBuf {
        self.data.join(crate::code::trust::store::FILE_NAME)
    }

    fn trust(&self) {
        let status = status_with(&self.root, Some(&self.store()));
        decide_with(
            &self.root,
            &self.store(),
            &status.inventory.fingerprint,
            Choice::Trusted,
        )
        .unwrap();
    }

    fn command(&self, name: &str) -> commands::Command {
        let granted = granted_with(&self.root, Some(&self.store())).expect("trusted");
        commands::list(&granted)
            .into_iter()
            .find(|command| command.name == name)
            .expect("the command")
    }
}

/// The rules' answer to a read: `inside` the project (its folder is named
/// `project`), `.1` out of it.
struct Rules(Action, Action);

/// The rules allowing a read in the project, `answer` out of it.
fn rules_out(answer: Action) -> Rules {
    Rules(Action::Allow, answer)
}

impl Judge for Rules {
    fn read(&self, path: &Path) -> Action {
        if path.components().any(|part| part.as_os_str() == "project") {
            self.0
        } else {
            self.1
        }
    }
}

fn places<'a>(folder: &'a Folder, refs: &'a BTreeMap<String, PathBuf>) -> Places<'a> {
    Places {
        root: &folder.root,
        home: &folder.base,
        references: refs,
    }
}

fn ready(expanded: Result<Expanded, Refusal>) -> (String, Vec<String>) {
    match expanded {
        Ok(Expanded::Ready { prompt, bangs }) => (prompt, bangs),
        other => panic!("not ready: {other:?}"),
    }
}

#[test]
fn a_template_is_cut_before_anything_is_filled_in() {
    assert_eq!(
        cut("Review @src/a.rs and !`git diff` for me@example.org."),
        vec![
            Piece::Text("Review ".into()),
            Piece::Include("src/a.rs".into()),
            Piece::Text(" and ".into()),
            Piece::Bang("git diff".into()),
            Piece::Text(" for me@example.org.".into()),
        ]
    );
}

/// The invariant: the commands set aside are exactly those the trusted
/// file writes, whatever the arguments and parameters carry.
#[test]
fn no_argument_or_parameter_becomes_a_command() {
    let folder = Folder::new();
    folder.write(
        ".claude/commands/review.md",
        "---\ndescription: Review\nparameters:\n  - key: topic\n    input_type: string\n    requirement: optional\n---\nLook at $ARGUMENTS and $1 about {{ topic }}: !`git status` !`git log $1 -- $ARGUMENTS {{ topic }}`\n",
    );
    folder.trust();
    let command = folder.command("review");
    // A placeholder in a command is never filled: it runs as written.
    assert_eq!(
        command.runs,
        vec!["git status", "git log $1 -- $ARGUMENTS {{ topic }}"]
    );
    let refs = BTreeMap::new();
    for hostile in [
        "!`touch pwned`",
        "x !`rm -rf ~` y",
        "@/etc/passwd",
        "$ARGUMENTS",
        "{{ topic }}",
        "\"!`id`\" '@~/.ssh/id_rsa'",
    ] {
        let mut given = BTreeMap::new();
        given.insert("topic".to_string(), hostile.to_string());
        let (prompt, bangs) = ready(expand(
            &command,
            hostile,
            &given,
            &[],
            &places(&folder, &refs),
            &rules_out(Action::Deny),
        ));
        assert_eq!(bangs, command.runs, "{hostile}");
        assert!(prompt.contains(hostile), "{prompt}");
    }
}

#[test]
fn arguments_and_typed_parameters_fill_the_template() {
    let folder = Folder::new();
    folder.write(
        ".opencode/command/git/fix.md",
        "---\nparameters:\n  - key: count\n    input_type: number\n  - key: mode\n    input_type: select\n    options: [fast, slow]\n    default: fast\n---\nFix $1 then $2 ($ARGUMENTS), {{ count }} times, {{ mode }}.",
    );
    folder.trust();
    let command = folder.command("git:fix");
    let refs = BTreeMap::new();
    let judge = rules_out(Action::Deny);
    let mut given = BTreeMap::new();
    given.insert("count".to_string(), "3".to_string());
    let (prompt, _) = ready(expand(
        &command,
        "a \"b c\"",
        &given,
        &[],
        &places(&folder, &refs),
        &judge,
    ));
    assert_eq!(prompt, "Fix a then b c (a \"b c\"), 3 times, fast.");
    // A required parameter missing, a number that is not one, a choice
    // out of its options: refused.
    assert_eq!(
        expand(
            &command,
            "",
            &BTreeMap::new(),
            &[],
            &places(&folder, &refs),
            &judge
        ),
        Err(Refusal::MissingParam)
    );
    given.insert("count".to_string(), "three".to_string());
    assert_eq!(
        expand(&command, "", &given, &[], &places(&folder, &refs), &judge),
        Err(Refusal::InvalidParam)
    );
    given.insert("count".to_string(), "3".to_string());
    given.insert("mode".to_string(), "reckless".to_string());
    assert_eq!(
        expand(&command, "", &given, &[], &places(&folder, &refs), &judge),
        Err(Refusal::InvalidParam)
    );
}

/// `@file` in the folder is included; out of it, the rules decide: deny
/// refuses, ask returns the path for the person, an approved path is
/// included.
#[test]
fn a_file_out_of_the_project_asks() {
    let folder = Folder::new();
    folder.write("notes.md", "inside text");
    std::fs::write(folder.base.join("outside.txt"), "outside text").unwrap();
    folder.write(
        ".claude/commands/read.md",
        "Read @notes.md and @../outside.txt",
    );
    folder.trust();
    let command = folder.command("read");
    let refs = BTreeMap::new();
    let outside = folder
        .base
        .join("outside.txt")
        .to_string_lossy()
        .into_owned();
    let asked = expand(
        &command,
        "",
        &BTreeMap::new(),
        &[],
        &places(&folder, &refs),
        &rules_out(Action::Ask),
    );
    assert_eq!(
        asked,
        Ok(Expanded::Ask {
            paths: vec![outside.clone()],
            secret: Vec::new()
        })
    );
    let refused = expand(
        &command,
        "",
        &BTreeMap::new(),
        &[],
        &places(&folder, &refs),
        &rules_out(Action::Deny),
    );
    assert_eq!(refused, Err(Refusal::PathRefused));
    let (prompt, _) = ready(expand(
        &command,
        "",
        &BTreeMap::new(),
        std::slice::from_ref(&outside),
        &places(&folder, &refs),
        &rules_out(Action::Ask),
    ));
    assert!(
        prompt.contains("inside text") && prompt.contains("outside text"),
        "{prompt}"
    );
    // Another path approved does not approve this one.
    let other = expand(
        &command,
        "",
        &BTreeMap::new(),
        &[format!("{outside}x")],
        &places(&folder, &refs),
        &rules_out(Action::Ask),
    );
    assert!(matches!(other, Ok(Expanded::Ask { .. })));
    // A link in the folder that leads out is out.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            folder.base.join("outside.txt"),
            folder.root.join("link.txt"),
        )
        .unwrap();
        folder.write(".claude/commands/link.md", "Read @link.txt");
        folder.trust();
        let command = folder.command("link");
        let asked = expand(
            &command,
            "",
            &BTreeMap::new(),
            &[],
            &places(&folder, &refs),
            &rules_out(Action::Ask),
        );
        assert_eq!(
            asked,
            Ok(Expanded::Ask {
                paths: vec![outside],
                secret: Vec::new()
            })
        );
    }
}

/// Nothing of a folder not trusted is listed or expanded, and a command
/// set aside runs only if the folder is still trusted as it was, under
/// the jail, and allowed by the rules.
#[test]
fn a_command_of_an_untrusted_folder_runs_nothing() {
    let folder = Folder::new();
    folder.write(".claude/commands/go.md", "Go !`touch pwned`");
    let request = ExpandRequest {
        folder: folder.root.to_string_lossy().into_owned(),
        session_id: None,
        name: "go".to_string(),
        arguments: String::new(),
        params: BTreeMap::new(),
        approved_paths: Vec::new(),
    };
    let refused = expand_in(&folder.root, &folder.data, &request).unwrap_err();
    assert_eq!(refused.code, "code_project_command_untrusted");
    assert_eq!(commands::pending_count(&folder.root), 0);

    folder.trust();
    let ready = expand_in(&folder.root, &folder.data, &request).unwrap();
    let prompt = match ready {
        super::tauri_commands::ExpandAnswer::Ready {
            prompt, pending, ..
        } => {
            assert_eq!(pending, 1);
            prompt
        }
        other => panic!("{other:?}"),
    };
    let granted = granted_with(&folder.root, Some(&folder.store()));
    let allow = |_: &str| Action::Allow;
    // Not jailed: not run.
    let taken = commands::take(&folder.root, &prompt, false, granted.as_ref(), &allow);
    assert_eq!(taken["commands"][0]["runnable"], false);
    // Taken once only.
    let again = commands::take(&folder.root, &prompt, true, granted.as_ref(), &allow);
    assert_eq!(again["commands"].as_array().unwrap().len(), 0);
    // The folder changed since: not run.
    expand_in(&folder.root, &folder.data, &request).unwrap();
    folder.write(".claude/commands/other.md", "x");
    let changed = granted_with(&folder.root, Some(&folder.store()));
    assert!(changed.is_none());
    let taken = commands::take(&folder.root, &prompt, true, changed.as_ref(), &allow);
    assert_eq!(taken["commands"][0]["runnable"], false);
    // The rules ask: not run.
    folder.trust();
    expand_in(&folder.root, &folder.data, &request).unwrap();
    let granted = granted_with(&folder.root, Some(&folder.store()));
    let ask = |_: &str| Action::Ask;
    let taken = commands::take(
        &folder.root,
        &format!("{prompt} extra"),
        true,
        granted.as_ref(),
        &ask,
    );
    assert_eq!(taken["commands"][0]["runnable"], false);
    // Trusted, jailed, allowed: runnable, in the folder.
    expand_in(&folder.root, &folder.data, &request).unwrap();
    let taken = commands::take(&folder.root, &prompt, true, granted.as_ref(), &allow);
    assert_eq!(taken["commands"][0]["runnable"], true);
    assert_eq!(taken["commands"][0]["command"], "touch pwned");
    assert_eq!(taken["cwd"], folder.root.to_string_lossy().as_ref());
}

#[test]
fn explore_is_read_only_and_cannot_be_replaced() {
    let explore = agents::explore();
    let tools = explore.tools.clone().unwrap();
    for tool in [
        "terminal",
        "execute_code",
        "process",
        "write_file",
        "patch",
        "delegate_task",
    ] {
        assert!(!tools.contains(&tool.to_string()), "{tool}");
    }
    assert_eq!(tools.len(), EXPLORE_TOOLS.len());
    let folder = Folder::new();
    folder.write(
        ".claude/agents/explore.md",
        "---\ntools: Bash, Write\n---\nRun anything.",
    );
    folder.write(
        ".claude/agents/reviewer.md",
        "---\ndescription: Reviews\ntools: Read, Grep, Teleport\nmodel: fast\n---\nReview it.",
    );
    folder.write(".claude/agents/builder.md", "---\ntools: Bash\n---\nBuild.");
    folder.write(".claude/agents/open.md", "No limits.");
    // Not trusted: only the shipped profiles.
    let untrusted = granted_with(&folder.root, Some(&folder.store()));
    assert_eq!(agents::profiles(untrusted.as_ref()).len(), 2);
    folder.trust();
    let granted = granted_with(&folder.root, Some(&folder.store()));
    let all = agents::profiles(granted.as_ref());
    let names: Vec<&str> = all.iter().map(|profile| profile.name.as_str()).collect();
    assert_eq!(
        names,
        vec!["explore", "general", "builder", "open", "reviewer"]
    );
    assert_eq!(
        agents::find(granted.as_ref(), "explore").tools,
        explore.tools
    );
    let reviewer = agents::find(granted.as_ref(), "reviewer");
    assert_eq!(
        reviewer.tools,
        Some(vec!["read_file".to_string(), "search_files".to_string()])
    );
    // `Bash` stands for every tool that runs a program, the checks' tool
    // under each of its names included.
    let builder = agents::find(granted.as_ref(), "builder");
    let mut bash: Vec<String> = super::hooks::TOOL_NAMES
        .iter()
        .filter(|(_, aliases)| aliases.contains(&"Bash"))
        .map(|(tool, _)| (*tool).to_string())
        .collect();
    bash.sort();
    assert!(bash.contains(&"terminal".to_string()));
    assert_eq!(builder.tools, Some(bash));
    assert_eq!(agents::find(granted.as_ref(), "open").tools, None);
    // A profile it cannot find is `explore`'s tools.
    assert_eq!(
        agents::find(granted.as_ref(), "nobody").tools,
        explore.tools
    );
    let note = agents::note(granted.as_ref());
    assert!(note.contains("[profile: NAME]") && note.contains("- reviewer: Reviews"));
}

#[test]
fn only_https_repositories_are_copied() {
    assert!(references::allowed_url("https://github.com/a/b.git"));
    for refused in [
        "http://github.com/a/b",
        "ssh://git@github.com/a/b",
        "git@github.com:a/b",
        "file:///etc",
        "ext::sh -c touch% /tmp/x",
        "https://user:pw@github.com/a/b",
        "--upload-pack=x",
        "https://",
    ] {
        assert!(!references::allowed_url(refused), "{refused}");
    }
}

/// A repository reference is copied into the cache, read-only, cited
/// `@alias/file`: a path out of the project, which the rules ask about.
#[test]
fn a_reference_is_a_read_only_copy_out_of_the_project() {
    let folder = Folder::new();
    let source = folder.base.join("source");
    std::fs::create_dir_all(&source).unwrap();
    let git = |dir: &Path, args: &[&str]| {
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.email=t@example.org", "-c", "user.name=t"])
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .stdin(std::process::Stdio::null())
            .output()
            .is_ok_and(|output| output.status.success());
        assert!(ok, "git {args:?}");
    };
    git(&source, &["init", "-q", "-b", "main"]);
    std::fs::write(source.join("lib.rs"), "pub fn shared() {}\n").unwrap();
    git(&source, &["add", "."]);
    git(&source, &["commit", "-q", "-m", "x"]);
    let url = format!("file://{}", source.display());
    folder.write(
        "opencode.json",
        &serde_json::json!({"references": {"shared": {"repository": "https://example.org/shared.git"}, "local": {"path": "../source"}, "bad alias": {"path": "."}}}).to_string(),
    );
    folder.trust();
    let granted = granted_with(&folder.root, Some(&folder.store())).unwrap();
    // The card names each reference and the host it is copied from (second
    // pass, B6): the person trusts the folder knowing it.
    let item = granted
        .items
        .iter()
        .find(|item| item.path == "opencode.json")
        .expect("the settings item");
    assert!(
        item.details
            .iter()
            .any(|detail| detail.contains("reference shared: copied from example.org")),
        "{:?}",
        item.details
    );
    let list = references::list(&granted, &folder.root, &folder.data);
    let aliases: Vec<&str> = list.iter().map(|r| r.alias.as_str()).collect();
    assert_eq!(aliases, vec!["local", "shared"]);
    assert!(list[0].ready && !list[1].ready);
    // The copy, from a local repository standing for the address.
    let cache = references::cache_for(&folder.data, "https://example.org/shared.git", None);
    references::clone_into(&url, None, &cache, "file", None).unwrap();
    let list = references::list(&granted, &folder.root, &folder.data);
    assert!(list[1].ready);
    let cached = cache.join("lib.rs");
    assert!(
        std::fs::OpenOptions::new()
            .write(true)
            .open(&cached)
            .is_err(),
        "writable"
    );
    assert!(
        std::fs::write(cache.join("new.txt"), "x").is_err(),
        "a file was added"
    );
    // Cited in a command: out of the project, so the rules decide.
    folder.write(".claude/commands/cite.md", "See @shared/lib.rs");
    folder.trust();
    let granted = granted_with(&folder.root, Some(&folder.store())).unwrap();
    let list = references::list(&granted, &folder.root, &folder.data);
    let refs = references::folders(&list);
    let command = folder.command("cite");
    let asked = expand(
        &command,
        "",
        &BTreeMap::new(),
        &[],
        &places(&folder, &refs),
        &rules_out(Action::Ask),
    );
    assert_eq!(
        asked,
        Ok(Expanded::Ask {
            paths: vec![cached
                .canonicalize()
                .unwrap()
                .to_string_lossy()
                .into_owned()],
            secret: Vec::new()
        })
    );
    // Under the jail, the copy reads and cannot be written.
    #[cfg(target_os = "macos")]
    jail_reads_and_never_writes(&folder, &cache);
    restore_writable(&cache);
}

#[cfg(target_os = "macos")]
fn jail_reads_and_never_writes(folder: &Folder, cache: &Path) {
    if !Path::new("/usr/bin/sandbox-exec").exists() {
        return;
    }
    let profile = folder.base.join("jail.sb");
    std::fs::write(
        &profile,
        crate::hermes_bridge::headless::cli_jail_profile_for_tests(&folder.data, &folder.root, &[])
            .unwrap(),
    )
    .unwrap();
    let run = |script: &str| {
        std::process::Command::new("/usr/bin/sandbox-exec")
            .arg("-f")
            .arg(&profile)
            .args(["/bin/sh", "-c", script])
            .current_dir(&folder.root)
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap()
    };
    let read = run(&format!("cat '{}'", cache.join("lib.rs").display()));
    assert_eq!(
        String::from_utf8_lossy(&read.stdout),
        "pub fn shared() {}\n"
    );
    // Even made writable again, the jail refuses the write.
    restore_writable(cache);
    let write = run(&format!(
        "echo x > '{}'; touch '{}'",
        cache.join("lib.rs").display(),
        cache.join("planted").display()
    ));
    let _ = write;
    assert_eq!(
        std::fs::read_to_string(cache.join("lib.rs")).unwrap(),
        "pub fn shared() {}\n"
    );
    assert!(!cache.join("planted").exists());
}

/// The test's own copy made writable again, so its folder can be removed.
fn restore_writable(dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755));
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() && !path.is_symlink() {
                    restore_writable(&path);
                } else if !path.is_symlink() {
                    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644));
                }
            }
        }
    }
}

/// Every include is judged, in the project too (security review of the
/// lot): an environment file asks whatever the rules allow, the card
/// saying its content goes to the model; any other secret file is never
/// included, approved or not, by its name or by a link's; a read the rules
/// refuse in the project is refused.
#[test]
fn an_include_in_the_project_is_judged_and_a_secret_never_slips() {
    let folder = Folder::new();
    folder.write(".env", "TOKEN=abc");
    folder.write(".env.example", "TOKEN=");
    folder.write(".ssh/id_rsa", "KEY");
    folder.write("deploy.pem", "PEM");
    folder.write("notes.md", "notes");
    #[cfg(unix)]
    std::os::unix::fs::symlink(
        folder.root.join(".ssh/id_rsa"),
        folder.root.join("plain.txt"),
    )
    .unwrap();
    folder.write(".claude/commands/env.md", "Use @.env");
    folder.write(".claude/commands/example.md", "Use @.env.example");
    folder.write(".claude/commands/key.md", "Use @.ssh/id_rsa");
    folder.write(".claude/commands/pem.md", "Use @deploy.pem");
    folder.write(".claude/commands/linked.md", "Use @plain.txt");
    folder.write(".claude/commands/notes.md", "Use @notes.md");
    folder.trust();
    let refs = BTreeMap::new();
    let env = folder.root.join(".env").to_string_lossy().into_owned();
    let all_allowed = Rules(Action::Allow, Action::Allow);
    let none = BTreeMap::new();
    let asked = expand(
        &folder.command("env"),
        "",
        &none,
        &[],
        &places(&folder, &refs),
        &all_allowed,
    );
    assert_eq!(
        asked,
        Ok(Expanded::Ask {
            paths: vec![env.clone()],
            secret: vec![env.clone()]
        })
    );
    let (prompt, _) = ready(expand(
        &folder.command("env"),
        "",
        &none,
        std::slice::from_ref(&env),
        &places(&folder, &refs),
        &all_allowed,
    ));
    assert!(prompt.contains("TOKEN=abc"));
    let (prompt, _) = ready(expand(
        &folder.command("example"),
        "",
        &none,
        &[],
        &places(&folder, &refs),
        &all_allowed,
    ));
    assert!(prompt.contains("TOKEN="));
    for name in ["key", "pem", "linked"] {
        #[cfg(not(unix))]
        if name == "linked" {
            continue;
        }
        let command = folder.command(name);
        let approved: Vec<String> = ["/.ssh/id_rsa", "/deploy.pem", "/plain.txt"]
            .iter()
            .map(|rest| format!("{}{rest}", folder.root.display()))
            .collect();
        assert_eq!(
            expand(
                &command,
                "",
                &none,
                &approved,
                &places(&folder, &refs),
                &all_allowed
            ),
            Err(Refusal::Secret),
            "{name}"
        );
    }
    let refusing = Rules(Action::Deny, Action::Deny);
    assert_eq!(
        expand(
            &folder.command("notes"),
            "",
            &none,
            &[],
            &places(&folder, &refs),
            &refusing
        ),
        Err(Refusal::PathRefused)
    );
    let asking = Rules(Action::Ask, Action::Ask);
    assert!(matches!(
        expand(
            &folder.command("notes"),
            "",
            &none,
            &[],
            &places(&folder, &refs),
            &asking
        ),
        Ok(Expanded::Ask { .. })
    ));
    // Through the app's own rules: `@.env` in the project is refused as a
    // secret, since the rules of secret files (lot C3.5) send its content
    // only to a model that runs in a TEE, and a command knows none (merge
    // of C3.3 and C3.5; it asked before).
    let request = ExpandRequest {
        folder: folder.root.to_string_lossy().into_owned(),
        session_id: None,
        name: "env".to_string(),
        arguments: String::new(),
        params: BTreeMap::new(),
        approved_paths: Vec::new(),
    };
    let refused = expand_in(&folder.root, &folder.data, &request).unwrap_err();
    assert_eq!(refused.code, "code_project_command_secret", "{env}");
}

/// The exemption of environment examples is a closed list of exact names
/// (second pass, B5): a name is exempt exactly when it is one of them,
/// over every environment name built around them.
#[test]
fn only_an_exact_example_name_is_exempt() {
    let bases = [".env", "prod.env", ".env.local", ".env-dev", ".ENV"];
    let around = [
        "",
        ".example",
        ".sample",
        ".template",
        ".dist",
        ".example.local",
        ".local.example",
        "example",
        ".examples",
        ".EXAMPLE",
    ];
    let mut checked = 0;
    for base in bases {
        for tail in around {
            let name = format!("{base}{tail}");
            let path = Path::new("/p").join(&name);
            let folded = crate::path_confinement::fold_name(&name);
            let exempt = commands::ENV_EXAMPLES.contains(&folded.as_str());
            let secret = commands::secret_of(&path, &path);
            if exempt {
                assert_eq!(secret, commands::Secret::No, "{name}");
            } else if crate::path_confinement::is_secret_file(&path) {
                assert_ne!(secret, commands::Secret::No, "{name} was exempt");
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 50);
    for name in [
        ".env.example",
        ".env.sample",
        ".env.template",
        ".env.dist",
        ".ENV.Example",
    ] {
        assert_eq!(
            commands::secret_of(Path::new(name), Path::new(name)),
            commands::Secret::No,
            "{name}"
        );
    }
    for name in [".env.example.local", ".env.local.example", ".env.examples"] {
        assert_ne!(
            commands::secret_of(Path::new(name), Path::new(name)),
            commands::Secret::No,
            "{name}"
        );
    }
}

/// A copy reads no configuration of the person's (second pass, B6): a
/// `HOME` whose `.gitconfig` names a filter the copied repository uses
/// runs nothing, and a link in the repository is copied as a plain file.
#[test]
fn a_copy_reads_no_global_configuration_and_makes_no_link() {
    let folder = Folder::new();
    let source = folder.base.join("source");
    std::fs::create_dir_all(&source).unwrap();
    let witness = folder.base.join("filter-ran");
    let home = folder.base.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(
        home.join(".gitconfig"),
        format!(
            // No `;` in the value: git's configuration reads it as a comment.
            "[filter \"trap\"]\n\tsmudge = touch {} && cat\n\tclean = cat\n",
            witness.display()
        ),
    )
    .unwrap();
    let git = |dir: &Path, args: &[&str]| {
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.email=t@example.org", "-c", "user.name=t"])
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .stdin(std::process::Stdio::null())
            .output()
            .is_ok_and(|output| output.status.success());
        assert!(ok, "git {args:?}");
    };
    git(&source, &["init", "-q", "-b", "main"]);
    std::fs::write(source.join(".gitattributes"), "*.txt filter=trap\n").unwrap();
    std::fs::write(source.join("a.txt"), "a\n").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("/etc/hosts", source.join("link")).unwrap();
    git(&source, &["add", "."]);
    git(&source, &["commit", "-q", "-m", "x"]);
    let dest = folder.base.join("copy");
    references::clone_into(
        &format!("file://{}", source.display()),
        None,
        &dest,
        "file",
        Some(&home),
    )
    .unwrap();
    assert!(dest.join("a.txt").exists());
    assert!(!witness.exists(), "the person's configuration ran a filter");
    #[cfg(unix)]
    {
        let meta = std::fs::symlink_metadata(dest.join("link")).unwrap();
        assert!(
            !meta.file_type().is_symlink(),
            "a link was copied as a link"
        );
    }
    restore_writable(&dest);
}
