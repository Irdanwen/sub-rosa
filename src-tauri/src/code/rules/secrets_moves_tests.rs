//! Lot C3.5, fourth pass (the third audit, 7/10): what the engine decides
//! where the kernel's names did not reach. A credential folder renamed, a
//! folder that holds secrets moved or copied, a secret's other names made
//! before the run, an index the file system said is stale, and a write over
//! a secret under the jail. The audit's probes (`essais3/`) are kept here.
//! Fake secrets only.

use std::path::Path;

use super::secrets_tests::closed;
use super::tests::Toy;
use super::{decide, secret_index, Action, Call, Decision, RuleSet};

fn kernel_refused(decision: &Decision) -> bool {
    decision.action == Action::Deny
        && decision
            .judged
            .iter()
            .flat_map(|j| j.reasons.iter())
            .any(|r| r.code == "secret_kernel")
}

fn moving_toy() -> Toy {
    let toy = Toy::new();
    for (file, text) in [
        (".ssh/config", "Host x\n"),
        (".kube/config", "token: x\n"),
        (".config/gh/hosts.yml", "oauth_token: x\n"),
        ("config/.env.local", "TOKEN=x\n"),
        ("plain/readme", "x\n"),
    ] {
        let path = toy.root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    toy
}

/// S1: renamed, a credential folder's files lose the name that makes them
/// secrets. Without the jail, moving or copying a folder that holds secrets
/// reads them; under it, the kernel refuses renaming the credential folder
/// itself (the engine says so first) and keeps refusing the others' files
/// under their new path, whose names they keep.
#[test]
fn a_folder_that_holds_secrets_moved_is_read() {
    let toy = moving_toy();
    for command in [
        "mv .ssh notssh && cat notssh/config",
        "mv .ssh notssh",
        "mv .kube k2; cat k2/config",
        "mv .config cfg && cat cfg/gh/hosts.yml",
        "mv config cfg2 && cat cfg2/.env.local",
        "mv config cfg2",
        "cp -r .ssh x",
        "cp -R config x",
        "rsync -a .ssh/ x/",
        "ditto .kube x",
        "git mv config cfg2",
    ] {
        let open = toy.open(command);
        assert!(closed(&open), "without the jail: {command}: {open:?}");
    }
    for command in [
        "mv .ssh notssh && cat notssh/config",
        "mv .ssh notssh",
        "mv .kube k2; cat k2/config",
        "mv .config/gh x",
        "cp -r .ssh x",
        "mv config cfg2 && cat cfg2/.env.local",
    ] {
        let jailed = toy.run(command);
        assert!(
            kernel_refused(&jailed),
            "under the jail: {command}: {jailed:?}"
        );
    }
    // A folder that holds no secret moves freely; a folder holding secrets
    // whose names go with it moves under the jail.
    for command in ["mv plain plain2", "cp -r plain x"] {
        assert_eq!(toy.open(command).action, Action::Allow, "{command}");
        assert_eq!(toy.run(command).action, Action::Allow, "{command}");
    }
    assert_eq!(toy.run("mv config cfg2").action, Action::Allow);
}

/// S1 (hard links made before the run): a secret's other name is a secret
/// to every reader, named or recursive, and to code that may read anything;
/// another name of a file of the home's credential folders too. The jail's
/// start gets their paths (`secret_index::aliases`).
#[test]
fn a_secrets_other_names_are_secrets_to_every_reader() {
    let toy = Toy::new();
    std::fs::write(toy.root.join(".env"), "KEY=sk-live\n").unwrap();
    std::fs::write(toy.root.join(".gitignore"), ".env\n").unwrap();
    std::fs::hard_link(toy.root.join(".env"), toy.root.join("notes.txt")).unwrap();
    std::fs::write(toy.home.join(".ssh/id_work"), "key\n").unwrap();
    std::fs::hard_link(toy.home.join(".ssh/id_work"), toy.home.join("keep.txt")).unwrap();
    let names = |decision: &Decision| decision.secrets.clone();
    for command in [
        "rg KEY",
        "rg -uu KEY",
        "grep -r KEY .",
        "cat notes.txt",
        "cat *.txt",
    ] {
        let open = toy.open(command);
        assert!(closed(&open), "{command}: {open:?}");
        assert!(
            names(&open)
                .iter()
                .any(|name| name == "notes.txt" || name == ".env"),
            "{command}: {:?}",
            names(&open)
        );
    }
    // `rg` without options skips `.env` (hidden, ignored), not its other name.
    assert!(names(&toy.open("rg KEY")).contains(&"notes.txt".to_string()));
    let set = RuleSet::assemble(None, Some(&toy.root));
    let ctx = toy.context(false);
    let search = decide(
        &set,
        &ctx,
        &Call::Search {
            paths: &[toy.root.to_string_lossy().into_owned()],
            contents: true,
        },
    );
    assert!(
        search.secrets.contains(&"notes.txt".to_string()),
        "{search:?}"
    );
    let code = decide(
        &set,
        &ctx,
        &Call::Code {
            tool: "execute_code",
            text: "print(1)",
        },
    );
    assert!(
        code.possible_secrets.contains(&"notes.txt".to_string()),
        "{code:?}"
    );
    // Another name of a key of the home.
    let home_copy = toy.open("cat ../keep.txt");
    assert!(closed(&home_copy), "{home_copy:?}");
    // A folder on the way to another name: moved, the name would be another
    // plain one. Read without the jail; refused first under it (the
    // kernel refuses renaming it).
    std::fs::create_dir_all(toy.root.join("docs/deep")).unwrap();
    std::fs::hard_link(toy.root.join(".env"), toy.root.join("docs/deep/n.txt")).unwrap();
    for command in [
        "mv docs d2 && cat d2/deep/n.txt",
        "mv docs/deep x",
        "cp -r docs x",
    ] {
        let open = toy.open(command);
        assert!(closed(&open), "without the jail: {command}: {open:?}");
        let jailed = toy.run(command);
        assert!(
            kernel_refused(&jailed),
            "under the jail: {command}: {jailed:?}"
        );
    }
    assert_eq!(toy.run("mv src lib").action, Action::Allow);
    // What the jail's start refuses by name.
    let aliases = secret_index::aliases(Some(&toy.root), &toy.home);
    assert!(aliases.contains(&toy.root.join("notes.txt")), "{aliases:?}");
    assert!(aliases.contains(&toy.home.join("keep.txt")), "{aliases:?}");
    assert!(
        aliases.contains(&toy.root.join("docs/deep/n.txt")),
        "{aliases:?}"
    );
    assert!(!aliases.iter().any(|path| path.ends_with(".env")));
    // A project without a second name pays no second walk, and names none.
    let plain = Toy::new();
    std::fs::write(plain.root.join(".env"), "KEY=x\n").unwrap();
    assert!(secret_index::aliases(Some(&plain.root), &plain.home).is_empty());
}

/// S5: after a change the file system reported (an ignore file emptied),
/// the index built before it is not used: the decision waits for the
/// rebuild, and when it is not done in time every secret may be read.
#[test]
fn an_index_the_file_system_said_is_stale_is_unknown_until_rebuilt() {
    let toy = Toy::new();
    std::fs::write(
        toy.root.join("server.key"),
        "KEY=-----BEGIN PRIVATE KEY-----\n",
    )
    .unwrap();
    std::fs::write(toy.root.join(".ignore"), "server.key\n").unwrap();
    secret_index::TEST_CACHE.with(|cache| cache.set(true));
    let first = toy.open("rg KEY");
    assert_eq!(
        first.action,
        Action::Allow,
        "rg skips the ignored key: {first:?}"
    );
    // The project's watcher is up once its first index exists.
    std::thread::sleep(std::time::Duration::from_millis(500));
    std::fs::write(toy.root.join(".ignore"), "").unwrap();
    let waited = std::time::Instant::now();
    while !secret_index::reported_change(&toy.root)
        && waited.elapsed() < std::time::Duration::from_secs(10)
    {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(
        secret_index::reported_change(&toy.root),
        "the file system reported the change"
    );
    // A rebuild that takes longer than a decision waits: unknown.
    secret_index::TEST_BUILD_PAUSE.store(3000, std::sync::atomic::Ordering::SeqCst);
    let during = toy.open("rg KEY");
    secret_index::TEST_BUILD_PAUSE.store(0, std::sync::atomic::Ordering::SeqCst);
    assert!(during.secrets_unknown, "{during:?}");
    assert!(closed(&during), "{during:?}");
    // Rebuilt: the key is named.
    std::thread::sleep(std::time::Duration::from_millis(3500));
    let after = toy.open("rg KEY");
    secret_index::TEST_CACHE.with(|cache| cache.set(false));
    assert!(
        after.secrets.contains(&"server.key".to_string()),
        "{after:?}"
    );
    assert!(closed(&after));
}

/// Writing over a secret the person has: under the jail the kernel refuses
/// it, and the engine says so first, with what to tell the person.
#[test]
fn under_the_jail_a_secret_is_not_written_over() {
    let toy = Toy::new();
    std::fs::write(toy.root.join(".env"), "KEY=sk-live\n").unwrap();
    let set = RuleSet::assemble(None, Some(&toy.root));
    let env = toy.root.join(".env").to_string_lossy().into_owned();
    let main = toy.root.join("src/main.rs").to_string_lossy().into_owned();
    for tool in ["write_file", "patch"] {
        let jailed = decide(
            &set,
            &toy.context(true),
            &Call::Paths {
                tool,
                paths: std::slice::from_ref(&env),
                unread: false,
            },
        );
        assert!(kernel_refused(&jailed), "{tool}: {jailed:?}");
        let message = jailed.message.clone().unwrap_or_default();
        assert!(message.contains("change"), "{message}");
        let plain = decide(
            &set,
            &toy.context(true),
            &Call::Paths {
                tool,
                paths: std::slice::from_ref(&main),
                unread: false,
            },
        );
        assert!(!kernel_refused(&plain), "{tool} of source code");
    }
    assert!(Path::new(&env).exists());
}

/// S2: a conversation that received a secret is never quoted into another
/// by a search of past chats, the app's (`memory::past_chats`) or its
/// runtime's (`search_past_chats` in `june_context_mcp.py`), which returns
/// nothing when the marks cannot be read.
#[tokio::test]
// The marks' folder is the process's: held for the whole test, on purpose.
#[allow(clippy::await_holding_lock)]
async fn a_search_of_past_chats_leaves_a_marked_conversation_out() {
    use sqlx::query::query;
    let _held = super::secret_sessions::TEST_FOLDER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().canonicalize().unwrap();
    let db = data.join("notes.sqlite3");
    let pool = sqlx_sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&format!("sqlite://{}?mode=rwc", db.display()))
        .await
        .unwrap();
    crate::db::migrations::run_migrations(&pool).await.unwrap();
    let repos = crate::db::repositories::Repositories::new(pool.clone());
    let marked_session = format!("hs-{}", uuid::Uuid::new_v4().simple());
    let mut tasks = Vec::new();
    for (title, session) in [("plan a", Some(marked_session.as_str())), ("plan b", None)] {
        let task = repos
            .create_agent_task(title, None, Default::default(), None)
            .await
            .unwrap();
        query("UPDATE agent_tasks SET hermes_session_id = ? WHERE id = ?")
            .bind(session)
            .bind(&task.id)
            .execute(&pool)
            .await
            .unwrap();
        query("INSERT INTO agent_messages(id,task_id,role,content,created_at) VALUES(?,?,?,?,?)")
            .bind(uuid::Uuid::new_v4().to_string())
            .bind(&task.id)
            .bind("assistant")
            .bind("the harbour password is hunter2-FAKE")
            .bind(crate::db::repositories::timestamp())
            .execute(&pool)
            .await
            .unwrap();
        tasks.push(task.id);
    }
    let before = crate::memory::past_chats::search(&pool, "harbour", None, 10, None)
        .await
        .unwrap();
    assert_eq!(before.len(), 2, "{before:?}");
    super::secret_sessions::use_dir(&data);
    super::secret_sessions::mark(&marked_session);
    let rust = crate::memory::past_chats::search(&pool, "harbour", None, 10, None)
        .await
        .unwrap();
    assert_eq!(
        rust.iter().map(|s| s.task_id.clone()).collect::<Vec<_>>(),
        vec![tasks[1].clone()]
    );
    pool.close().await;
    if !crate::test_python::python3_available("the context server's search of past chats") {
        return;
    }
    let script =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/hermes/june_context_mcp.py");
    let search = |label: &str| -> serde_json::Value {
        let output = std::process::Command::new("python3")
            .arg("-c")
            .arg(
                "import importlib.util, json, sys, pathlib\n\
                 spec = importlib.util.spec_from_file_location('ctx', sys.argv[1])\n\
                 ctx = importlib.util.module_from_spec(spec)\n\
                 spec.loader.exec_module(ctx)\n\
                 print(json.dumps(ctx.search_past_chats(pathlib.Path(sys.argv[2]), {'query': 'harbour password'})))",
            )
            .arg(&script)
            .arg(&db)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{label}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let found = search("marked");
    let ids: Vec<&str> = found["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["conversationId"].as_str())
        .collect();
    assert!(ids.contains(&tasks[1].as_str()), "{found}");
    assert!(!ids.contains(&tasks[0].as_str()), "{found}");
    std::fs::write(data.join(super::secret_sessions::FILE_NAME), "{broken").unwrap();
    let closed = search("unreadable");
    assert_eq!(closed["items"], serde_json::json!([]), "{closed}");
    std::fs::remove_file(data.join(super::secret_sessions::FILE_NAME)).unwrap();
}

/// D2: an ignore file changed is seen by the next decision at once, in the
/// same batch of calls (0 ms later), not when the file system's event
/// arrives.
#[test]
fn an_ignore_file_changed_is_seen_at_once() {
    let toy = Toy::new();
    std::fs::write(
        toy.root.join("server.key"),
        "KEY=-----BEGIN PRIVATE KEY-----\n",
    )
    .unwrap();
    std::fs::write(toy.root.join(".ignore"), "server.key\n").unwrap();
    secret_index::TEST_CACHE.with(|cache| cache.set(true));
    assert_eq!(toy.open("rg KEY").action, Action::Allow);
    // At once, before any event can arrive.
    std::fs::write(toy.root.join(".ignore"), "").unwrap();
    let at_once = toy.open("rg KEY");
    // A new ignore file that did not exist, at once too.
    let other = Toy::new();
    std::fs::write(other.root.join("server.key"), "KEY=x\n").unwrap();
    std::fs::write(other.root.join(".ignore"), "server.key\n").unwrap();
    assert_eq!(other.open("rg KEY").action, Action::Allow);
    std::fs::write(other.root.join(".rgignore"), "!server.key\n").unwrap();
    let rgignore = other.open("rg KEY");
    secret_index::TEST_CACHE.with(|cache| cache.set(false));
    assert!(closed(&at_once), "{at_once:?}");
    assert!(closed(&rgignore), "{rgignore:?}");
    // What it costs: the checks of a decision over this toy.
    let index = secret_index::build(&toy.root, secret_index::BUILD_DEADLINE);
    let started = std::time::Instant::now();
    for _ in 0..100 {
        assert!(index.guards_hold());
    }
    eprintln!(
        "ignore files checked at a decision: {:?} each",
        started.elapsed() / 100
    );
}

/// D1, at the engine (the audit's `audit4_transcripts_engine`): while a
/// conversation is marked, a command or code that names the runtime's
/// store of conversations is asked, under the jail and without it, and the
/// card says why; without a mark, nothing changes.
#[test]
fn reading_the_runtimes_store_of_conversations_is_asked() {
    let _held = super::secret_sessions::TEST_FOLDER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let toy = Toy::new();
    let data = toy
        .home
        .join("Library/Application Support/xyz.carpediem.subrosa");
    let runtime = data.join("hermes-sandboxed");
    std::fs::create_dir_all(runtime.join("sessions")).unwrap();
    std::fs::write(runtime.join("state.db"), "x").unwrap();
    // This thread's own home: other tests set the process's at any moment.
    let _home = super::TestRuntimeHome::new(&runtime);
    let shown = runtime.to_string_lossy().into_owned();
    let lines = [
        format!("grep -rh 'key is' '{shown}/sessions'"),
        format!("sqlite3 '{shown}/state.db' \"select content from messages\""),
        "grep -rh 'key is' \"$HERMES_HOME/sessions\"".to_string(),
    ];
    let code = "import sqlite3,os\nc=sqlite3.connect(os.environ['HERMES_HOME']+'/state.db')\nprint(c.execute('select content from messages').fetchall())";
    let set = RuleSet::assemble(None, Some(&toy.root));
    let store_asked = |decision: &Decision| {
        decision.action != Action::Allow
            && decision
                .judged
                .iter()
                .flat_map(|j| j.reasons.iter())
                .any(|r| r.code == "session_store")
    };
    // No conversation marked, no value kept: not asked for that (other
    // tests of this process may hold marks in its memory).
    if !super::secret_sessions::any_marked() && !super::secret_values::any_kept() {
        for line in &lines {
            assert!(!store_asked(&toy.open(line)), "{line}");
        }
    }
    let session = format!("store-{}", uuid::Uuid::new_v4().simple());
    super::secret_sessions::mark(&session);
    for sandboxed in [true, false] {
        for line in &lines {
            let decision = toy.run_with(&set, line, sandboxed);
            assert!(
                store_asked(&decision),
                "{line} (jail {sandboxed}): {decision:?}"
            );
        }
        let decision = decide(
            &set,
            &toy.context(sandboxed),
            &Call::Code {
                tool: "execute_code",
                text: code,
            },
        );
        assert!(
            store_asked(&decision),
            "code (jail {sandboxed}): {decision:?}"
        );
    }
    assert!(!store_asked(&toy.run("cat README")));
    super::secret_sessions::forget(&[session.as_str()]);
}

/// D1: a call that may send a secret's content, allowed for a model in a
/// TEE, keeps the values of the files it named once it ran
/// (`/rules/secret-read`): a later request that carries one is refused
/// outside a TEE, whatever names it.
#[test]
fn a_call_that_ran_keeps_the_values_of_the_files_it_named() {
    let _held = super::secret_sessions::TEST_FOLDER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let marks = tempfile::tempdir().unwrap();
    super::secret_sessions::use_dir(marks.path());
    super::secret_values::use_test_key();
    let toy = Toy::new();
    let value = format!("sk-live-{}", uuid::Uuid::new_v4().simple());
    std::fs::write(toy.root.join(".env"), format!("API_KEY={value}\n")).unwrap();
    let session = format!("ran-{}", uuid::Uuid::new_v4().simple());
    let ask = super::Ask {
        run_workdir: None,
        session_id: session.clone(),
        lineage: Vec::new(),
        tool_name: "terminal".into(),
        command: Some("cat .env".into()),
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
    let tee = |model: &str| super::secrets::ModelFacts {
        model: model.into(),
        name: None,
        tee: super::secrets::Tee::Confirmed,
        attested: true,
        tee_models: Vec::new(),
    };
    let answer = super::answer_with(&ask, Some(&toy.root), false, &tee);
    assert_eq!(answer["exposes_secrets"], true, "{answer}");
    let body = serde_json::json!({ "messages": [{ "role": "tool", "content": format!("API_KEY={value}") }] })
        .to_string();
    assert_eq!(
        super::secret_values::carried_in(body.as_bytes()),
        Ok(false),
        "not before it ran"
    );
    super::secret_values::remember_expected(&session);
    assert_eq!(super::secret_values::carried_in(body.as_bytes()), Ok(true));
}
