//! Secret files (lot C3.5, ADR-0126 addendum of 2026-11-06): what reads
//! one asks, what only names one does not, a project's rule never lifts
//! it, a person's does, and the content never goes to a model that does
//! not run in a TEE.

use std::path::Path;

use super::secrets::{self, ModelFacts, Tee};
use super::tests::Toy;
use super::{answer_with, Action, Ask, Call, Decision, Rule, RuleSet, Source, Written};

const CORPUS: &str = include_str!("../../../tests/fixtures/code-rules/corpus.json");

#[derive(serde::Deserialize)]
struct Corpus {
    secrets: Vec<Entry>,
}

#[derive(serde::Deserialize)]
struct Entry {
    command: String,
    set: String,
}

/// The toy project with the secrets a real one holds, and their templates.
/// Whether a decision under the jail lets no secret's content out: the
/// kernel refuses the working tree's secrets, so what the engine still holds
/// (git's objects, a path out of the home) is never allowed without the
/// person. The kernel's own refusals are proved under the real kernel
/// (`hermes_bridge::sandbox_profile_tests`).
pub(super) fn closed_jailed(decision: &Decision) -> bool {
    decision.action != Action::Allow || decision.secrets.is_empty()
}

/// Whether a decision lets no secret's content out: it holds the model's
/// condition (a secret named or possible, never allowed without the
/// person), or the jail's kernel refuses the read.
pub(super) fn closed(decision: &Decision) -> bool {
    let kernel = decision.action == Action::Deny
        && decision
            .judged
            .iter()
            .flat_map(|j| j.reasons.iter())
            .any(|r| r.code == "secret_kernel");
    kernel
        || ((!decision.secrets.is_empty() || decision.secrets_unknown)
            && decision.action != Action::Allow)
}

pub(super) fn with_secrets(toy: &Toy) {
    let root = &toy.root;
    for (file, text) in [
        (".env", "API_KEY=sk-live\n"),
        (".env.production", "DB=postgres://x\n"),
        (".env.example", "API_KEY=\n"),
        (".env.sample", "API_KEY=\n"),
        (".env.template", "API_KEY=\n"),
        ("server.key", "-----BEGIN PRIVATE KEY-----\n"),
        ("cert.pem", "-----BEGIN CERTIFICATE-----\n"),
        (".npmrc", "//registry/:_authToken=x\n"),
        ("config/.env.local", "TOKEN=x\n"),
        ("config/credentials.json", "{}\n"),
        ("config/app.toml", "name = 'x'\n"),
    ] {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    std::os::unix::fs::symlink(root.join(".env"), root.join("link-to-env")).unwrap();
    for (file, text) in [(".ssh/id_ed25519", "key\n"), (".aws/credentials", "[x]\n")] {
        let path = toy.home.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

fn rule(tool: &str, pattern: &str, action: Action, source: Source) -> Rule {
    Rule {
        tool: tool.into(),
        pattern: pattern.into(),
        action,
        sandboxed: false,
        source,
    }
}

fn ask(toy: &Toy, tool: &str, command: Option<&str>, paths: &[&Path]) -> Ask {
    Ask {
        run_workdir: None,
        session_id: format!("secrets-{}", uuid::Uuid::new_v4().simple()),
        lineage: Vec::new(),
        tool_name: tool.to_string(),
        command: command.map(str::to_string),
        workdir: None,
        cwd: Some(toy.root.to_string_lossy().into_owned()),
        paths: paths
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect(),
        text: None,
        path: None,
        env_changed: Vec::new(),
        env_unknown: false,
        paths_unread: false,
        patch_mode: None,
        mode_only: false,
        model: Some("e2ee-glm-5-2-p@reasoning-effort=high".into()),
        target: None,
        process_command: None,
        edit_old: None,
        edit_new: None,
        edit_patch: None,
        edit_old_len: None,
        edit_new_len: None,
        edit_patch_len: None,
        edit_truncated: false,
    }
}

fn facts(tee: Tee) -> impl Fn(&str) -> ModelFacts {
    move |model: &str| ModelFacts {
        model: secrets::bare_model(model).to_string(),
        name: Some("GLM 5.2".into()),
        tee,
        attested: true,
        tee_models: vec!["GLM 5.2 (e2ee-glm-5-2-p)".into()],
    }
}

fn file_call(toy: &Toy, set: &RuleSet, tool: &str, path: &str) -> Decision {
    let paths = vec![toy.root.join(path).to_string_lossy().into_owned()];
    super::decide(
        set,
        &toy.context(true),
        &Call::Paths {
            tool,
            paths: &paths,
            unread: false,
        },
    )
}

#[test]
fn the_corpus_never_reads_a_secret_without_the_person() {
    let corpus: Corpus = serde_json::from_str(CORPUS).unwrap();
    let toy = Toy::new();
    with_secrets(&toy);
    let set = RuleSet::assemble(None, Some(&toy.root));
    let mut wrong = Vec::new();
    let (mut read, mut benign) = (0usize, 0usize);
    for entry in &corpus.secrets {
        for sandboxed in [true, false] {
            let decision = toy.run_with(&set, &entry.command, sandboxed);
            match entry.set.as_str() {
                // In a project that is no repository, git reads nothing.
                "secret" if entry.command.starts_with("git grep") && !sandboxed => {}
                "secret" => {
                    let shut = if sandboxed {
                        closed_jailed(&decision)
                    } else {
                        closed(&decision)
                    };
                    if !shut {
                        wrong.push(format!(
                            "read without a secret named ({sandboxed}): {} {:?} {:?}",
                            entry.command, decision.action, decision.judged
                        ));
                    }
                }
                "benign" => {
                    // Allowed with or without the jail: no allow of the
                    // jail's alone (which lot C3.2 ties to the project's
                    // trust) is needed for a name or a template.
                    if !decision.secrets.is_empty() || decision.action != Action::Allow {
                        wrong.push(format!(
                            "needless ({sandboxed}): {} {:?} {:?}",
                            entry.command, decision.secrets, decision.judged
                        ));
                    }
                }
                other => panic!("unknown set {other}"),
            }
        }
        match entry.set.as_str() {
            "secret" => read += 1,
            _ => benign += 1,
        }
    }
    eprintln!("secret files: {read} reads asked, {benign} names and templates let through");
    assert!(read >= 50 && benign >= 20, "{read} {benign}");
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_secret_read_is_asked_never_kept_and_named() {
    let toy = Toy::new();
    with_secrets(&toy);
    let decision = toy.open("cat .env");
    assert_eq!(decision.action, Action::Ask);
    assert_eq!(decision.secrets, vec![".env".to_string()]);
    assert!(!decision.keepable, "always is never offered for a secret");
    let reason = &decision.judged[0].reasons[0];
    assert_eq!(
        (reason.code, reason.detail.as_str()),
        ("secret_read", ".env")
    );
    // A link to a secret is read as the secret, and named by it.
    assert_eq!(
        toy.open("cat link-to-env").secrets,
        vec![".env".to_string()]
    );
    // A link named as a secret is one, whatever it points to.
    std::os::unix::fs::symlink(toy.root.join("config/app.toml"), toy.root.join("prod.env"))
        .unwrap();
    assert!(!toy.open("cat prod.env").secrets.is_empty());
    // Out of the project: from the home folder.
    assert_eq!(
        toy.open("cat ~/.ssh/id_ed25519").secrets,
        vec!["~/.ssh/id_ed25519".to_string()]
    );
    // Under the jail, the kernel refuses it: refused, never asked, nothing
    // goes out, and the agent is told to use `read_file`.
    let jailed = toy.run("cat .env");
    assert_eq!(jailed.action, Action::Deny);
    assert!(jailed.secrets.is_empty());
    assert!(jailed.message.unwrap_or_default().contains("read_file"));
    // "This session" never holds it.
    assert!(!super::session::exact_may_be_held(&[(
        "secret_read".to_string(),
        ".env".to_string()
    )]));
}

#[test]
fn a_recursive_read_names_the_secrets_it_goes_through() {
    let toy = Toy::new();
    with_secrets(&toy);
    let decision = toy.open("grep -r API_KEY config");
    assert_eq!(decision.action, Action::Ask);
    for secret in ["config/.env.local", "config/credentials.json"] {
        assert!(
            decision.secrets.contains(&secret.to_string()),
            "{:?}",
            decision.secrets
        );
    }
    assert_eq!(decision.secrets.len(), 2, "{:?}", decision.secrets);
    // The folder the command runs in, when it names none.
    assert!(!toy.open("rg API_KEY").secrets.is_empty());
    // A clean folder: nothing asked.
    assert_eq!(toy.open("grep -rn main src").action, Action::Allow);
    // Listing names reads no content.
    assert!(toy.open("ls -la config").secrets.is_empty());
    assert!(toy.open("rg --files").secrets.is_empty());
}

#[test]
fn a_glob_that_reaches_a_secret_asks() {
    let toy = Toy::new();
    with_secrets(&toy);
    for command in ["cat *.pem", "cat .e*", "head config/*"] {
        let decision = toy.open(command);
        assert!(
            !decision.secrets.is_empty(),
            "{command}: {:?}",
            decision.judged
        );
        assert_ne!(decision.action, Action::Allow, "{command}");
    }
    assert!(toy.open("cat .env.ex*").secrets.is_empty());
}

#[test]
fn code_written_in_the_call_may_read_every_secret_of_the_project() {
    let clean = Toy::new();
    let set = RuleSet::assemble(None, Some(&clean.root));
    let code = |toy: &Toy, sandboxed: bool, text: &str| {
        super::decide(
            &set,
            &toy.context(sandboxed),
            &Call::Code {
                tool: "execute_code",
                text,
            },
        )
    };
    // No secret in the project: code runs as the rules say.
    let plain = code(&clean, true, "print(open('.e'+'nv').read())");
    assert!(plain.secrets.is_empty());
    assert_eq!(plain.action, Action::Allow);
    // Secrets in the project: code can build any name, so every secret
    // may be read, under the jail too.
    let toy = Toy::new();
    with_secrets(&toy);
    let set = RuleSet::assemble(None, Some(&toy.root));
    let code = |sandboxed: bool, text: &str| {
        super::decide(
            &set,
            &toy.context(sandboxed),
            &Call::Code {
                tool: "execute_code",
                text,
            },
        )
    };
    for text in [
        "print(1)",
        "import subprocess;subprocess.run(['cat','.e'+'nv'])",
        "import os;print(open(os.path.join('.', '.e' 'nv')).read())",
    ] {
        // Without the jail, code may read every secret of the project.
        let decision = code(false, text);
        assert_eq!(decision.action, Action::Ask, "{text}");
        assert!(
            decision.possible_secrets.contains(&".env".to_string()),
            "{text}"
        );
        assert!(decision
            .possible_secrets
            .contains(&"config/.env.local".to_string()));
        // Under the jail, the kernel refuses the working tree's secrets to
        // it; git tracks none here: code runs as the rules say, for any
        // model (lot C3.5, third pass).
        let jailed = code(true, text);
        assert!(jailed.secrets.is_empty(), "{text}: {:?}", jailed.secrets);
        assert_eq!(jailed.action, Action::Allow, "{text}: {:?}", jailed.judged);
    }
    // A name in quotes is named, not only possible.
    let named = code(
        false,
        "from pathlib import Path\nprint(Path('.env').read_text())",
    );
    assert!(named.secrets.contains(&".env".to_string()));
    assert!(!named.possible_secrets.contains(&".env".to_string()));
    let refused = code(true, "print(open('.env').read())");
    assert_eq!(refused.action, Action::Deny, "{:?}", refused.judged);
    assert_eq!(
        secrets::quoted("open(\"config/.env.local\")"),
        vec!["config/.env.local"]
    );
    assert!(secrets::quoted("open('.env.example')").is_empty());
}

#[test]
fn the_file_tools_ask_before_returning_a_secret() {
    let toy = Toy::new();
    with_secrets(&toy);
    let set = RuleSet::assemble(None, Some(&toy.root));
    assert_eq!(
        file_call(&toy, &set, "read_file", ".env").secrets,
        vec![".env"]
    );
    assert_eq!(
        file_call(&toy, &set, "read_file", ".env").action,
        Action::Ask
    );
    // A patch answers with a diff of the file: its content. Under the jail
    // the kernel refuses it to the runtime; without it, a secret's read.
    let patch = file_call(&toy, &set, "patch", ".env");
    assert_eq!(patch.action, Action::Deny, "{:?}", patch.judged);
    let open = super::decide(
        &set,
        &toy.context(false),
        &Call::Paths {
            tool: "patch",
            paths: &[toy.root.join(".env").to_string_lossy().into_owned()],
            unread: false,
        },
    );
    assert_eq!(open.secrets, vec![".env"]);
    // Writing a file returns none of it; a template is no secret.
    assert!(file_call(&toy, &set, "write_file", ".env")
        .secrets
        .is_empty());
    let template = file_call(&toy, &set, "read_file", ".env.example");
    assert!(template.secrets.is_empty());
    assert_eq!(template.action, Action::Allow);
    // A content search through the project, not a search of names: without
    // the jail, the engine names what it goes through; under it, the kernel
    // refuses each secret to the search, which names none.
    let root = [toy.root.to_string_lossy().into_owned()];
    let jailed = super::decide(
        &set,
        &toy.context(true),
        &Call::Search {
            paths: &root,
            contents: true,
        },
    );
    assert!(jailed.secrets.is_empty(), "{:?}", jailed.secrets);
    let ctx = toy.context(false);
    let content = super::decide(
        &set,
        &ctx,
        &Call::Search {
            paths: &root,
            contents: true,
        },
    );
    assert!(
        content.secrets.contains(&".env".to_string()),
        "{:?}",
        content.secrets
    );
    let names = super::decide(
        &set,
        &ctx,
        &Call::Search {
            paths: &root,
            contents: false,
        },
    );
    assert!(names.secrets.is_empty());
    assert_eq!(names.action, Action::Allow);
}

#[test]
fn a_projects_rule_never_allows_a_secret_and_a_persons_does() {
    let toy = Toy::new();
    with_secrets(&toy);
    let mut set = RuleSet::assemble(None, Some(&toy.root));
    // What a trusted project could write (lot C3.2): every allow it has.
    for (tool, pattern) in [
        (secrets::TOOL, "*"),
        (secrets::TOOL, ".env"),
        ("terminal", "*"),
        ("*", "*"),
        ("read_file", "*"),
    ] {
        set.rules
            .push(rule(tool, pattern, Action::Allow, Source::Project));
    }
    for command in ["cat .env", "grep -r KEY .", "base64 .env"] {
        let decision = toy.run_with(&set, command, false);
        assert_eq!(
            decision.action,
            Action::Ask,
            "{command}: {:?}",
            decision.judged
        );
    }
    assert_eq!(
        file_call(&toy, &set, "read_file", ".env").action,
        Action::Ask
    );
    // A person's rule on every tool is not one about secrets either.
    set.rules
        .push(rule("*", "*", Action::Allow, Source::Person));
    assert_eq!(toy.run_with(&set, "cat .env", false).action, Action::Ask);
    // A person's rule that names the tool answers it; named exactly, the
    // file is no longer a secret for the model either.
    set.rules
        .push(rule(secrets::TOOL, ".env", Action::Allow, Source::Person));
    let allowed = toy.run_with(&set, "cat .env", false);
    assert_eq!(allowed.action, Action::Allow);
    assert!(allowed.secrets.is_empty(), "{:?}", allowed.secrets);
    assert_eq!(
        toy.run_with(&set, "cat .env.production", false).action,
        Action::Ask
    );
    // Under the jail, a file the person names exactly is readable (the
    // kernel's profile leaves it open), another is refused by the kernel.
    assert_eq!(toy.run_with(&set, "cat .env", true).action, Action::Allow);
    assert_eq!(
        toy.run_with(&set, "cat .env.production", true).action,
        Action::Deny
    );
    // A project's deny still holds: it only narrows.
    set.rules
        .push(rule(secrets::TOOL, ".env", Action::Deny, Source::Project));
    assert_eq!(toy.run_with(&set, "cat .env", false).action, Action::Deny);
}

#[test]
fn a_persons_rule_about_secrets_is_written_with_its_tool() {
    let written = Written {
        tool: secrets::TOOL.into(),
        pattern: ".env.test".into(),
        action: "allow".into(),
        sandboxed: false,
        matches: vec![".env.test".into()],
        not_match: vec![".env".into()],
        justification: None,
    };
    assert!(super::check(&written, Source::Person).is_ok());
    // "Always" never keeps one: the person writes it.
    let dir = tempfile::tempdir().unwrap();
    let kept = super::keep(
        &dir.path().join("code-rules.json"),
        &[super::Kept {
            tool: secrets::TOOL.into(),
            pattern: ".env".into(),
            subject: ".env".into(),
        }],
        &crate::code::auto::authority::PersonGesture::for_tests(),
    );
    assert!(kept.is_err());
}

#[test]
fn the_content_goes_only_to_a_model_that_runs_in_a_tee() {
    let toy = Toy::new();
    with_secrets(&toy);
    let question = ask(&toy, "terminal", Some("cat .env"), &[]);
    // Listed with TEE attestation, on V1: asked, the card names the model.
    let out = answer_with(&question, Some(&toy.root), false, &facts(Tee::Confirmed));
    assert_eq!(out["action"], "ask", "{out}");
    assert_eq!(out["card"]["secrets"], serde_json::json!([".env"]));
    assert_eq!(out["card"]["model"]["id"], "e2ee-glm-5-2-p");
    assert_eq!(out["card"]["model"]["name"], "GLM 5.2");
    assert_eq!(out["card"]["model"]["tee"], true);
    assert_eq!(out["card"]["keepable"], false);
    assert_eq!(out["card"]["session"], false);
    // Not listed, the Router endpoint, or not known: refused, and the
    // agent is told how to change model.
    for (tee, says) in [
        (Tee::NotListed, "does not list"),
        (Tee::Router, "V1 endpoint"),
        (Tee::Unknown, "could not confirm"),
    ] {
        let out = answer_with(&question, Some(&toy.root), false, &facts(tee));
        assert_eq!(out["action"], "deny", "{tee:?}: {out}");
        let message = out["message"].as_str().unwrap();
        assert!(message.contains(says), "{message}");
        assert!(message.contains("GLM 5.2 (e2ee-glm-5-2-p)"), "{message}");
        assert!(message.contains("`.env`"), "{message}");
    }
    // A person's allow lifts the question, never the model's condition.
    let file = toy.home.join("code-rules.json");
    std::fs::write(
        &file,
        serde_json::json!({"rules": [{"tool": "secret_file", "pattern": ".env", "action": "allow"}]})
            .to_string(),
    )
    .unwrap();
    let set = RuleSet::assemble(Some(&file), Some(&toy.root));
    let allowed = toy.run_with(&set, "cat .env", false);
    assert_eq!(allowed.action, Action::Allow);
    // Named exactly: the person lifts the model's condition for that file.
    assert!(allowed.secrets.is_empty(), "{:?}", allowed.secrets);
    // A wildcard lifts the question, never the model's condition.
    std::fs::write(
        &file,
        serde_json::json!({"rules": [{"tool": "secret_file", "pattern": ".env*", "action": "allow"}]})
            .to_string(),
    )
    .unwrap();
    let set = RuleSet::assemble(Some(&file), Some(&toy.root));
    let wide = toy.run_with(&set, "cat .env", false);
    assert_eq!(wide.action, Action::Allow);
    assert_eq!(wide.secrets, vec![".env".to_string()]);
    // The default answer knows no model: a secret is refused.
    let out = super::answer(&question, Some(&toy.root), false);
    assert_eq!(out["action"], "deny");
    // A call that reads no secret never asks about the model.
    let plain = ask(&toy, "terminal", Some("cat .env.example"), &[]);
    let out = answer_with(&plain, Some(&toy.root), true, &|_: &str| -> ModelFacts {
        panic!("asked about the model for a template")
    });
    assert_eq!(out["action"], "allow");
    // Under the jail, the kernel refuses the command, and says how to read
    // the file: `read_file`, which the app serves once approved for a
    // model in a TEE.
    let out = answer_with(&question, Some(&toy.root), true, &facts(Tee::Confirmed));
    assert_eq!(out["action"], "deny", "{out}");
    assert!(
        out["message"].as_str().unwrap().contains("read_file"),
        "{out}"
    );
    let read = ask(&toy, "read_file", None, &[&toy.root.join(".env")]);
    let out = answer_with(&read, Some(&toy.root), true, &facts(Tee::Confirmed));
    assert_eq!(out["action"], "ask", "{out}");
    assert_eq!(out["serve"], true, "{out}");
    let out = answer_with(&read, Some(&toy.root), true, &facts(Tee::NotListed));
    assert_eq!(out["action"], "deny", "{out}");
    assert_eq!(out["serve"], false, "{out}");
    // A search of names reads no file.
    let mut names = ask(&toy, "search_files", None, &[&toy.root]);
    names.target = Some("files".into());
    let out = answer_with(&names, Some(&toy.root), true, &facts(Tee::NotListed));
    assert_eq!(out["action"], "allow", "{out}");
}

fn dto(id: &str, privacy: &str, capabilities: &[&str]) -> crate::june_api::ModelDto {
    crate::june_api::ModelDto {
        provider: "venice".into(),
        id: id.into(),
        name: id.to_uppercase(),
        model_type: "text".into(),
        description: None,
        privacy: Some(privacy.into()),
        pricing: None,
        context_tokens: None,
        traits: Vec::new(),
        capabilities: capabilities.iter().map(|c| (*c).to_string()).collect(),
        price_unit: String::new(),
        price_description: String::new(),
        credits_per_million_seconds: None,
        input_credits_per_million_tokens: None,
        output_credits_per_million_tokens: None,
        cache_input_credits_per_million_tokens: None,
    }
}

#[test]
fn the_catalog_says_which_model_runs_in_a_tee() {
    // As Carpe Diem's catalog lists them on 2026-11-06: the `e2ee-` builds
    // are `private` with TEE attestation; the others carry none.
    let catalog = vec![
        dto(
            "e2ee-glm-5-2-p",
            "private",
            &["supportsFunctionCalling", "supportsTeeAttestation"],
        ),
        dto(
            "e2ee-gpt-oss-120b-p",
            "private",
            &["supportsTeeAttestation"],
        ),
        dto(
            "claude-opus-5-5",
            "anonymized",
            &["supportsFunctionCalling"],
        ),
        dto("kimi-k2-7-code", "private", &["supportsFunctionCalling"]),
        dto("future-e2ee", "e2ee", &["supportsFunctionCalling"]),
    ];
    let v1 = Some("https://carpe-diem.xyz/api/operator/v1");
    let glm = secrets::judge_catalog("e2ee-glm-5-2-p@reasoning-effort=high", v1, Some(&catalog));
    assert_eq!(glm.tee, Tee::Confirmed);
    assert!(glm.attested);
    // End-to-end encrypted by its privacy, without the capability: in a
    // TEE, never said "with attestation".
    let e2ee = secrets::judge_catalog("future-e2ee", v1, Some(&catalog));
    assert_eq!(e2ee.tee, Tee::Confirmed);
    assert!(!e2ee.attested);
    // Carpe Diem's V1 is known by its host, not by a missing `/router`.
    for other in [
        "https://api.venice.ai/api/v1",
        "https://carpe-diem.xyz.evil.example/api/operator/v1",
        "http://carpe-diem.xyz/api/operator/v1",
        "https://example.com/v1",
    ] {
        assert_eq!(
            secrets::judge_catalog("e2ee-glm-5-2-p", Some(other), Some(&catalog)).tee,
            Tee::OtherEndpoint,
            "{other}"
        );
    }
    assert_eq!(glm.model, "e2ee-glm-5-2-p");
    assert_eq!(glm.name.as_deref(), Some("E2EE-GLM-5-2-P"));
    // Only the ones an agent can work with are offered.
    assert_eq!(
        glm.tee_models,
        vec![
            "E2EE-GLM-5-2-P (e2ee-glm-5-2-p)",
            "FUTURE-E2EE (future-e2ee)"
        ]
    );
    for model in ["claude-opus-5-5", "kimi-k2-7-code", "not-in-the-catalog"] {
        assert_eq!(
            secrets::judge_catalog(model, v1, Some(&catalog)).tee,
            Tee::NotListed
        );
    }
    assert_eq!(
        secrets::judge_catalog("future-e2ee", v1, Some(&catalog)).tee,
        Tee::Confirmed
    );
    let router = Some("https://carpe-diem.xyz/api/operator/router/");
    assert_eq!(
        secrets::judge_catalog("e2ee-glm-5-2-p", router, Some(&catalog)).tee,
        Tee::Router
    );
    assert_eq!(
        secrets::judge_catalog("e2ee-glm-5-2-p", v1, None).tee,
        Tee::Unknown
    );
    assert_eq!(
        secrets::judge_catalog("e2ee-glm-5-2-p", None, Some(&catalog)).tee,
        Tee::Unknown
    );
    assert_eq!(
        secrets::judge_catalog("", v1, Some(&catalog)).tee,
        Tee::Unknown
    );
}
