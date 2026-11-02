//! Globs named on disk, `echo`'s text and `sed -i` (ADR-0126 addendum,
//! the coordinator's decisions of 2026-11-02): one test per guard.

use std::path::Path;

use super::decide::{decide, Call, Context};
use super::paths::{place, Place, MAX_GLOB_MATCHES};
use super::schema::{read, schemas, Mode, Role};
use super::shell::Word;
use super::tests::Toy;
use super::{Action, RuleSet, Written};

fn codes(decision: &super::Decision) -> Vec<&'static str> {
    decision
        .judged
        .iter()
        .flat_map(|j| j.reasons.iter().map(|r| r.code))
        .collect()
}

fn allow_everything(dir: &Path) -> std::path::PathBuf {
    let file = dir.join("code-rules.json");
    // Every command; not the paths out of the project, which keep the
    // `external_directory` default.
    let rule = Written {
        tool: "terminal".into(),
        pattern: "*".into(),
        action: "allow".into(),
        sandboxed: false,
        matches: Vec::new(),
        not_match: Vec::new(),
        justification: None,
    };
    std::fs::write(&file, serde_json::json!({ "rules": [rule] }).to_string()).unwrap();
    file
}

fn touch(root: &Path, name: &str) {
    let path = root.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, "x\n").unwrap();
}

/// A project whose files are named to trap a glob: options, a link out,
/// spaces and a new line.
fn hostile(toy: &Toy) {
    for name in [
        "-x",
        "--pre=x",
        "--pre",
        "-exec",
        "a b.txt",
        "new\nline.txt",
        "sub/-r",
        "sub/ok.txt",
        "plain.txt",
    ] {
        touch(&toy.root, name);
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(toy.home.join(".ssh"), toy.root.join("out.txt")).unwrap();
        std::os::unix::fs::symlink("../../..", toy.root.join("sub/up")).unwrap();
    }
}

#[test]
fn rg_with_a_file_named_like_its_pre_option_is_asked() {
    let toy = Toy::new();
    touch(&toy.root, "--pre=x");
    let dir = tempfile::tempdir().unwrap();
    let set = RuleSet::assemble(Some(&allow_everything(dir.path())), Some(&toy.root));
    for sandboxed in [true, false] {
        let decision = toy.run_with(&set, "rg foo *", sandboxed);
        assert_eq!(decision.action, Action::Ask, "{:?}", decision.judged);
        assert!(
            codes(&decision).contains(&"glob_word"),
            "{:?}",
            decision.judged
        );
    }
}

#[test]
fn no_glob_over_hostile_names_is_ever_a_false_allow() {
    let toy = Toy::new();
    hostile(&toy);
    let dir = tempfile::tempdir().unwrap();
    let set = RuleSet::assemble(Some(&allow_everything(dir.path())), Some(&toy.root));
    let mut false_allows = Vec::new();
    let mut tried = 0usize;
    for schema in schemas() {
        if matches!(schema.mode, Mode::Text | Mode::Exact) {
            continue;
        }
        for glob in ["*", "./*", "sub/*", "*.txt", "-- *", "-- sub/*"] {
            let command = format!("{} {glob}", schema.command);
            tried += 1;
            let decision = toy.run_with(&set, &command, true);
            if decision.action != Action::Allow {
                continue;
            }
            // What the glob names now, as bash would expand it.
            let pattern = glob.trim_start_matches("-- ");
            let after_dashes = glob.starts_with("-- ");
            let named = match super::paths::expand(pattern, &toy.root, &toy.home) {
                super::paths::Expansion::Matches(found) => found,
                _ => Vec::new(),
            };
            // A name out of the project is a false allow only where the
            // command uses it as a path (read, written, its entry): text
            // and names (`printf`, `which`) are not followed.
            let mut words: Vec<Word> = schema
                .command
                .split(' ')
                .map(|w| Word::Lit(w.to_string()))
                .collect();
            if after_dashes {
                words.push(Word::Lit("--".to_string()));
            }
            words.extend(named.iter().cloned().map(Word::Lit));
            let reading = read(&words);
            let outside = reading.args.iter().any(|arg| {
                matches!(arg.role, Role::Read | Role::Write | Role::Entry)
                    && words[arg.index].lit().is_some_and(|name| {
                        matches!(
                            place(name, &toy.root, &toy.home, Some(&toy.root)),
                            Place::Outside(_)
                        )
                    })
            });
            let option_trap = !after_dashes
                && !schema.danger.is_empty()
                && named.iter().any(|name| name.starts_with('-'));
            if outside || option_trap {
                false_allows.push(command);
            }
        }
    }
    assert!(tried > 500, "only {tried}");
    assert!(false_allows.is_empty(), "false allows: {false_allows:#?}");
    // And the links out are named when a safe prefix reaches them.
    let decision = toy.run("cat ./*.txt");
    assert!(
        codes(&decision).contains(&"external_directory"),
        "{:?}",
        decision.judged
    );
}

#[test]
fn a_glob_with_a_safe_prefix_is_named_on_disk_and_each_file_judged() {
    let toy = Toy::new();
    touch(&toy.root, "src/lib.rs");
    assert_eq!(toy.run("ls src/*.rs").action, Action::Allow);
    assert_eq!(toy.run("wc -l src/*.rs").action, Action::Allow);
    assert_eq!(
        toy.run("grep -rn TODO src --include=*.rs").action,
        Action::Allow
    );
    // Nothing matches: the word stays as written.
    assert_eq!(toy.run("ls src/*.none").action, Action::Allow);
    // A bare glob before `--` may become an option: never understood.
    assert_ne!(toy.run("grep -l x *").action, Action::Allow);
    assert_ne!(toy.run("sort *").action, Action::Allow);
    // After `--`, a bare glob is operands.
    assert_eq!(toy.run("sort -- *").action, Action::Allow);
}

#[test]
fn a_glob_past_the_ceiling_is_asked() {
    let toy = Toy::new();
    for i in 0..=MAX_GLOB_MATCHES {
        touch(&toy.root, &format!("many/f{i}"));
    }
    let decision = toy.run("ls many/*");
    assert_eq!(decision.action, Action::Ask);
    assert!(
        codes(&decision).contains(&"glob_too_many"),
        "{:?}",
        decision.judged
    );
}

#[test]
fn a_loop_over_one_glob_binds_its_quoted_variable() {
    let toy = Toy::new();
    touch(&toy.root, "src/lib.rs");
    assert_eq!(
        toy.run("for f in src/*.rs; do wc -l \"$f\"; done").action,
        Action::Allow
    );
    // Unquoted, or changed in the body: computed.
    assert_ne!(
        toy.run("for f in src/*.rs; do wc -l $f; done").action,
        Action::Allow
    );
    assert_ne!(
        toy.run("for f in src/*.rs; do f=~/x; wc -l \"$f\"; done")
            .action,
        Action::Allow
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(toy.home.join(".ssh"), toy.root.join("src/keys.rs")).unwrap();
        let decision = toy.run("for f in src/*.rs; do cat \"$f\"; done");
        assert!(
            codes(&decision).contains(&"external_directory"),
            "{:?}",
            decision.judged
        );
    }
}

#[test]
fn echos_words_are_text_but_its_redirections_are_judged() {
    let toy = Toy::new();
    assert_eq!(toy.run("echo $PATH").action, Action::Allow);
    assert_eq!(toy.run("echo \"$HOME\" *").action, Action::Allow);
    let decision = toy.run("echo $VAR > \"$X\"");
    assert_ne!(decision.action, Action::Allow);
    assert!(
        codes(&decision).contains(&"unresolved_path"),
        "{:?}",
        decision.judged
    );
    // printf -v stays a floor.
    assert_ne!(toy.run("printf -v PATH x").action, Action::Allow);
}

fn sed_context(toy: &Toy, bsd: bool) -> Context {
    Context {
        sed_bsd: bsd,
        env_changed: Vec::new(),
        ..toy.context(true)
    }
}

fn sed(toy: &Toy, command: &str, bsd: bool) -> super::Decision {
    decide(
        &RuleSet::assemble(None, Some(&toy.root)),
        &sed_context(toy, bsd),
        &Call::Terminal { command },
    )
}

#[test]
fn sed_in_place_is_allowed_only_where_bsd_and_gnu_read_it_alike() {
    let toy = Toy::new();
    touch(&toy.root, "f");
    for bsd in [false, true] {
        // Attached suffix: the same everywhere.
        assert_eq!(
            sed(&toy, "sed -i.bak 's/a/b/' f", bsd).action,
            Action::Allow,
            "bsd {bsd}"
        );
        assert_eq!(
            sed(&toy, "sed -i.bak -e 's/a/b/g' -e 's|c|d|2' f", bsd).action,
            Action::Allow
        );
        // `-i -e`: BSD takes `-e` as the suffix.
        let decision = sed(&toy, "sed -i -e 's/a/b/' f", bsd);
        assert_eq!(
            decision.action,
            Action::Ask,
            "bsd {bsd}: {:?}",
            decision.judged
        );
        // A script that writes, runs or reads: asked.
        for script in [
            "'s/a/b/w /tmp/x'",
            "'s/a/b/e'",
            "'1d'",
            "'r /etc/passwd'",
            "'s/a/b/;w x'",
        ] {
            let command = format!("sed -i.bak {script} f");
            assert_eq!(sed(&toy, &command, bsd).action, Action::Ask, "{command}");
        }
        // GNU reads the script as the suffix here: asked.
        assert_eq!(sed(&toy, "sed -i 's/foo/bar/g' f", bsd).action, Action::Ask);
        // A file out of the project.
        assert_eq!(
            sed(&toy, "sed -i.bak 's/a/b/' ../f", bsd).action,
            Action::Ask
        );
    }
    // Apart, an empty or dotted suffix: only with the BSD sed.
    assert_eq!(sed(&toy, "sed -i '' 's/a/b/' f", false).action, Action::Ask);
    assert_eq!(
        sed(&toy, "sed -i '' 's/a/b/' f", true).action,
        Action::Allow
    );
    assert_eq!(
        sed(&toy, "sed -i .bak 's/a/b/' f", true).action,
        Action::Allow
    );
    assert!(super::sed_is_bsd(Some("/usr/bin:/bin")) == Path::new("/usr/bin/sed").exists());
    assert!(!super::sed_is_bsd(None));
}

#[test]
fn a_run_with_no_folder_is_asked_in_production_code() {
    let toy = Toy::new();
    let ctx = Context {
        root: None,
        ..toy.context(true)
    };
    let set = RuleSet::assemble(None, None);
    let decision = decide(&set, &ctx, &Call::Terminal { command: "ls" });
    assert_eq!(decision.action, Action::Ask, "{:?}", decision.judged);
    assert!(codes(&decision).contains(&"external_directory"));
}
