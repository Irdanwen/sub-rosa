//! The runtime's own memory, guarded (ADR-0083 and ADR-0084 addenda).
//!
//! The pinned Hermes has a memory tool and a skill writer of its own, and no
//! per-session way to switch them off: `config.set` has no such key,
//! `tools.configure` rewrites the shared `config.yaml` for every chat, and
//! `skip_memory` is read from the process environment. What it does have is a
//! `pre_tool_call` plugin hook, asked on every dispatch path with the id of
//! the session the call belongs to. So the app installs a plugin
//! (`hermes/subrosa_guard.py`), enables it in the `config.yaml` it writes, and
//! keeps a ledger next to it: the temporary chats open right now and the
//! protected-mode switches. The plugin refuses the guarded tools from it.
//!
//! The same hook carries the connectors' rules (ADR-0092 addendum): the
//! ledger names each connector tool's rule, the plugin refuses what is off
//! and sends what asks first through the runtime's approval, and the proxy
//! reads the same ledger back ([`published_connector_rule`]) to check that
//! the plugin knew the rule in force.

use std::collections::BTreeMap;
use std::path::Path;

use crate::domain::types::AppError;

const PLUGIN_NAME: &str = "subrosa_guard";
const PLUGIN_SOURCE: &str = include_str!("../hermes/subrosa_guard.py");
const PLUGIN_MANIFEST: &str = "name: subrosa_guard\n\
version: \"1\"\n\
description: \"Sub Rosa: no memory or skill writes from a temporary chat, none of its words in the runtime log, the protected mode switches, and connector rules.\"\n\
author: Sub Rosa\n\
hooks:\n  - pre_tool_call\n";
const LEDGER_NAME: &str = "subrosa-guard.json";

/// What the app adds to the `config.yaml` it writes: the plugin enabled
/// (Hermes plugins are opt-in), with the code timeline's beside it and the
/// runtime's own checkpoints held off (ADR-0124), and, while protected mode
/// holds memory off, the runtime's own memory switched off too, so it is not
/// even read into a new chat's prompt.
pub(super) fn config_block(memory_off: bool) -> String {
    let mut block = format!(
        "plugins:\n  enabled:\n    - {PLUGIN_NAME}\n    - {}\n{}{}",
        crate::code::plugin::PLUGIN_NAME,
        crate::code::plugin::CONFIG_BLOCK,
        crate::code::guard::CONFIG_BLOCK
    );
    if memory_off {
        block.push_str("memory:\n  memory_enabled: false\n  user_profile_enabled: false\n");
    }
    block
}

/// Writes the plugin under `$HERMES_HOME/plugins/`. Rewritten at every
/// runtime start, so an app update carries its guard with it.
/// The code timeline's plugin goes beside it (ADR-0124).
///
/// Returns how many entries were not the app's (removed, or one of its files
/// that held something else): a gateway already running may have loaded
/// them, and is restarted once (re-audit of the merge, R1).
pub(super) fn install_plugin(hermes_home: &Path) -> std::io::Result<usize> {
    // A link in place of `plugins` or of the plugin's folder (planted before
    // ADR-0140) goes first: nothing is written through it.
    let plugins = hermes_home.join("plugins");
    let mut foreign = 0;
    if plugins
        .symlink_metadata()
        .is_ok_and(|meta| meta.file_type().is_symlink() || !meta.is_dir())
    {
        std::fs::remove_file(&plugins)?;
        foreign += 1;
    }
    foreign += own_plugin_dir(
        &plugins.join(PLUGIN_NAME),
        &[
            ("plugin.yaml", PLUGIN_MANIFEST),
            ("__init__.py", PLUGIN_SOURCE),
        ],
    )?;
    let code = plugins.join(crate::code::plugin::PLUGIN_NAME);
    foreign += own_plugin_dir_with(&code, &crate::code::plugin::files(), CODE_PLUGIN_SUBFOLDERS)?;
    // Its shims, in a folder of their own: made exactly these too.
    let shims = code.join(crate::code::trust::runtime::SHIMS_DIR);
    let written = crate::code::plugin::shims();
    let borrowed: Vec<(&str, &str)> = written
        .iter()
        .map(|(name, contents)| (*name, contents.as_str()))
        .collect();
    foreign += own_plugin_dir(&shims, &borrowed)?;
    crate::code::plugin::make_shims_executable(&shims)?;
    let terminal = code.join(crate::code::trust::runtime::TERMINAL_DIR);
    let terminal_files = crate::code::plugin::terminal_files();
    let borrowed: Vec<(&str, &str)> = terminal_files
        .iter()
        .map(|(name, contents)| (*name, contents.as_str()))
        .collect();
    foreign += own_plugin_dir(&terminal, &borrowed)?;
    crate::code::plugin::make_terminal_executable(&terminal)?;
    Ok(foreign)
}

/// One of the app's plugin folders, made exactly `files`: a link or a file
/// in its place is removed, and so is anything else in it, `__pycache__`
/// first (a bytecode file compiled unchecked is loaded without its source),
/// then each file is written new (`write_owned`). Before ADR-0140 the jail
/// could write here, and the gateway loads these plugins outside it.
/// Returns how many entries were not the app's.
fn own_plugin_dir(dir: &Path, files: &[(&str, &str)]) -> std::io::Result<usize> {
    own_plugin_dir_with(dir, files, &[])
}

/// The code plugin's own subfolders (its shims and its terminal, C3.2):
/// each is made exactly its files by a call of its own right after, which
/// counts what it finds there. A closed, exact list: only a real folder by
/// one of these names is left for that call; a link or a file in its place
/// is removed and counted like any other entry (merge of C3.2, 2026-11-15).
const CODE_PLUGIN_SUBFOLDERS: &[&str] = &[
    crate::code::trust::runtime::SHIMS_DIR,
    crate::code::trust::runtime::TERMINAL_DIR,
];

/// [`own_plugin_dir`], leaving the real folders named in `subfolders` to
/// the caller (which owns them in turn).
fn own_plugin_dir_with(
    dir: &Path,
    files: &[(&str, &str)],
    subfolders: &[&str],
) -> std::io::Result<usize> {
    let mut foreign = 0;
    if dir
        .symlink_metadata()
        .is_ok_and(|meta| meta.file_type().is_symlink() || !meta.is_dir())
    {
        std::fs::remove_file(dir)?;
        foreign += 1;
    }
    std::fs::create_dir_all(dir)?;
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        if entry.file_type()?.is_dir()
            && subfolders
                .iter()
                .any(|own| name == std::ffi::OsStr::new(own))
        {
            continue;
        }
        if let Some((_, contents)) = files
            .iter()
            .find(|(own, _)| name == std::ffi::OsStr::new(own))
        {
            // One of the app's names: something else in it counts (read
            // only when it is a regular file, never a pipe).
            let same = entry.file_type()?.is_file()
                && std::fs::read(entry.path()).is_ok_and(|bytes| bytes == contents.as_bytes());
            if !same {
                foreign += 1;
            }
            continue;
        }
        // `file_type` does not follow a link, and neither does
        // `remove_dir_all`.
        if entry.file_type()?.is_dir() {
            std::fs::remove_dir_all(entry.path())?;
        } else {
            std::fs::remove_file(entry.path())?;
        }
        foreign += 1;
    }
    for (name, contents) in files {
        super::home_prep::write_owned(&dir.join(name), contents)?;
    }
    Ok(foreign)
}

pub fn render_ledger(
    temporary_sessions: &[String],
    restrictions: &crate::protected_mode::Restrictions,
) -> String {
    render_ledger_with(temporary_sessions, restrictions, &BTreeMap::new())
}

/// The ledger with the connectors' rules, by the runtime's tool names.
pub fn render_ledger_with(
    temporary_sessions: &[String],
    restrictions: &crate::protected_mode::Restrictions,
    connector_rules: &BTreeMap<String, serde_json::Value>,
) -> String {
    serde_json::json!({
        "temporarySessions": temporary_sessions,
        "memoryOff": restrictions.memory_off,
        "pastChatsOff": restrictions.past_chats_off,
        "connectorRules": connector_rules,
    })
    .to_string()
}

/// The rule the ledger on disk gives a connector tool, as the plugin read it.
pub fn published_connector_rule(hermes_home: &Path, name: &str) -> Option<String> {
    let raw = std::fs::read_to_string(hermes_home.join(LEDGER_NAME)).ok()?;
    let ledger: serde_json::Value = serde_json::from_str(&raw).ok()?;
    ledger
        .pointer("/connectorRules")?
        .get(name)?
        .get("rule")?
        .as_str()
        .map(str::to_string)
}

/// Rewrites the ledger in the background, after a connector changed here or
/// arrived from another device. Best effort: a runtime that reads a stale
/// ledger asks first, and the proxy refuses what it should have asked.
pub fn publish_detached(app: &tauri::AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(error) = publish(&app).await {
            tracing::debug!(code = %error.code, "guard ledger not rewritten");
        }
    });
}

/// Rewrites the ledger from the database and the protected switches. A
/// temporary chat is registered only once this has succeeded, so its first
/// message never reaches a runtime that does not know it is temporary.
pub async fn publish(app: &tauri::AppHandle) -> Result<(), AppError> {
    let hermes_home = super::resolve_june_hermes_home(app)?;
    let pool = crate::commands::repositories(app).await?.pool.clone();
    let sessions = crate::temporary_chat::session_ids(&pool).await?;
    let connector_rules = crate::connectors::hermes::ledger_rules(&pool).await;
    let ledger = render_ledger_with(
        &sessions,
        &crate::protected_mode::restrictions(),
        &connector_rules,
    );
    // Both homes' runtimes read it (ADR-0140); the sandboxed one only once
    // it exists.
    for home in super::home_split::both_homes(&hermes_home) {
        if home.is_dir() {
            write_ledger(&home, &ledger)?;
        }
    }
    Ok(())
}

/// The plugin and a fresh ledger, before a runtime starts.
pub(super) async fn install(app: &tauri::AppHandle, hermes_home: &Path) -> Result<(), AppError> {
    install_plugin(hermes_home).map_err(failed)?;
    // The connectors' MCP server sits beside the other built-in ones.
    super::connectors_mcp::install(app)?;
    publish(app).await
}

/// The plugin and a ledger with no temporary chat and no connector rule, for a
/// runtime the code CLI starts without the app (ADR-0123). The protected-mode
/// switches apply only because the CLI loaded them first
/// (`protected_mode::load_from_config_dir`): `restrictions()` reads an
/// in-process mirror that nothing else fills without an app handle. The rest
/// has nothing to name.
pub(super) fn install_headless(hermes_home: &Path) -> Result<(), AppError> {
    install_plugin(hermes_home).map_err(failed)?;
    write_ledger(
        hermes_home,
        &render_ledger(&[], &crate::protected_mode::restrictions()),
    )
}

fn write_ledger(hermes_home: &Path, contents: &str) -> Result<(), AppError> {
    super::write_june_web_proxy_coordinates(&hermes_home.join(LEDGER_NAME), contents)
        .map_err(failed)
}

fn failed(error: std::io::Error) -> AppError {
    AppError::new("hermes_guard_failed", error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Merge of C3.2 with the gateway's restart (R1): the code plugin's
    /// shims and terminal folders are the app's, so a start on a clean home
    /// finds nothing foreign (no restart at every start); something planted
    /// in them, or a link in their place, still counts and goes.
    #[test]
    #[cfg(unix)]
    fn the_code_plugins_own_subfolders_count_only_what_is_planted_in_them() {
        let home = tempfile::tempdir().unwrap();
        install_plugin(home.path()).unwrap();
        assert_eq!(install_plugin(home.path()).unwrap(), 0);
        let code = home
            .path()
            .join("plugins")
            .join(crate::code::plugin::PLUGIN_NAME);
        let shims = code.join(crate::code::trust::runtime::SHIMS_DIR);
        std::fs::write(shims.join(".zshenv"), "export PATH=.").unwrap();
        assert_eq!(install_plugin(home.path()).unwrap(), 1);
        assert!(!shims.join(".zshenv").exists());
        // A link in place of the terminal folder is not one of the app's
        // folders: removed, counted, and the folder made again.
        let terminal = code.join(crate::code::trust::runtime::TERMINAL_DIR);
        let elsewhere = tempfile::tempdir().unwrap();
        std::fs::remove_dir_all(&terminal).unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), &terminal).unwrap();
        assert!(install_plugin(home.path()).unwrap() >= 1);
        assert!(terminal.symlink_metadata().unwrap().is_dir());
        assert_eq!(std::fs::read_dir(elsewhere.path()).unwrap().count(), 0);
        // Any other folder in the code plugin is not exempt.
        std::fs::create_dir_all(code.join("shims2")).unwrap();
        assert_eq!(install_plugin(home.path()).unwrap(), 1);
        assert!(!code.join("shims2").exists());
        assert_eq!(install_plugin(home.path()).unwrap(), 0);
    }

    /// ADR-0140, at the merge with the code plan: the app's plugin folders
    /// are exactly their files at each start; a bytecode cache or a module
    /// planted beside them (when the jail could write there) goes.
    #[test]
    fn the_plugin_folders_hold_only_the_apps_files() {
        let home = tempfile::tempdir().unwrap();
        for plugin in [PLUGIN_NAME, crate::code::plugin::PLUGIN_NAME] {
            let dir = home.path().join("plugins").join(plugin);
            std::fs::create_dir_all(dir.join("__pycache__")).unwrap();
            std::fs::write(dir.join("__pycache__/__init__.cpython-311.pyc"), "x").unwrap();
            std::fs::write(dir.join("planted.py"), "import os").unwrap();
            std::fs::write(dir.join("__init__.py"), "# planted").unwrap();
        }
        install_plugin(home.path()).unwrap();
        let names = |plugin: &str| -> Vec<String> {
            let mut names: Vec<String> =
                std::fs::read_dir(home.path().join("plugins").join(plugin))
                    .unwrap()
                    .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                    .collect();
            names.sort();
            names
        };
        assert_eq!(names(PLUGIN_NAME), vec!["__init__.py", "plugin.yaml"]);
        assert_eq!(
            names(crate::code::plugin::PLUGIN_NAME),
            vec![
                "__init__.py",
                "guards.py",
                "plugin.yaml",
                "secret_names.json",
                "profile_mark.json",
                "shims",
                "terminal",
                "untrusted_path.sh",
            ]
        );
        // A file planted among the shims (a `.zshenv` the empty `ZDOTDIR`
        // would read) is gone at the next start.
        let shims = home
            .path()
            .join("plugins")
            .join(crate::code::plugin::PLUGIN_NAME)
            .join("shims");
        std::fs::write(shims.join(".zshenv"), "export PATH=.").unwrap();
        install_plugin(home.path()).unwrap();
        let mut shim_names: Vec<String> = std::fs::read_dir(&shims)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        shim_names.sort();
        let mut expected: Vec<String> = crate::code::trust::runtime::SHELL_SHIM_NAMES
            .iter()
            .map(|name| (*name).to_string())
            .collect();
        expected.sort();
        assert_eq!(shim_names, expected);
        let source = std::fs::read_to_string(
            home.path()
                .join("plugins")
                .join(PLUGIN_NAME)
                .join("__init__.py"),
        )
        .unwrap();
        assert_eq!(source, PLUGIN_SOURCE);
    }
    use crate::protected_mode::Restrictions;
    use std::process::Command;

    #[test]
    fn the_config_enables_the_plugin_and_can_switch_the_runtime_memory_off() {
        let block = config_block(false);
        assert_eq!(
            block,
            format!(
                "plugins:\n  enabled:\n    - subrosa_guard\n    - subrosa_code\ncheckpoints:\n  enabled: false\n{}",
                crate::code::guard::CONFIG_BLOCK
            )
        );
        let off = config_block(true);
        assert!(off.starts_with(&block));
        assert!(off.contains("memory:\n  memory_enabled: false\n  user_profile_enabled: false\n"));
        // Appended after the rest of the file, it adds top-level keys only.
        let config = format!(
            "{}{}",
            super::super::render_hermes_config(
                "glm",
                "http://127.0.0.1:9/v1",
                "tok",
                "web",
                &[],
                None,
                None,
                None,
                None,
                None
            ),
            off
        );
        assert!(config.contains(&format!(
            "\nplugins:\n  enabled:\n    - subrosa_guard\n    - subrosa_code\ncheckpoints:\n  enabled: false\n{}memory:\n",
            crate::code::guard::CONFIG_BLOCK
        )));
        // The runtime's checkpoints are written once, off (ADR-0124), and
        // its loop guardrails once (lot C1.6).
        assert_eq!(config.matches("\ncheckpoints:").count(), 1);
        assert_eq!(config.matches("\ntool_loop_guardrails:").count(), 1);
    }

    #[test]
    fn the_ledger_names_the_temporary_sessions_and_the_switches() {
        let ledger: serde_json::Value = serde_json::from_str(&render_ledger(
            &["20261007_101010_abc123".to_string()],
            &Restrictions {
                memory_off: true,
                ..Restrictions::default()
            },
        ))
        .unwrap();
        assert_eq!(
            ledger,
            serde_json::json!({
                "temporarySessions": ["20261007_101010_abc123"],
                "memoryOff": true,
                "pastChatsOff": false,
                "connectorRules": {},
            })
        );
    }

    #[test]
    fn the_plugin_is_installed_where_hermes_discovers_user_plugins() {
        let home = tempfile::tempdir().unwrap();
        install_plugin(home.path()).unwrap();
        let dir = home.path().join("plugins").join(PLUGIN_NAME);
        let manifest = std::fs::read_to_string(dir.join("plugin.yaml")).unwrap();
        assert!(manifest.starts_with("name: subrosa_guard\n"));
        assert!(manifest.contains("  - pre_tool_call\n"));
        let source = std::fs::read_to_string(dir.join("__init__.py")).unwrap();
        assert!(source.contains("def register(ctx)"));
        write_ledger(home.path(), &render_ledger(&[], &Restrictions::default())).unwrap();
        assert!(home.path().join(LEDGER_NAME).exists());
    }

    /// Runs the installed plugin's hook against a ledger and a `state.db`, in
    /// a real Python, the way the runtime calls it. Skipped where no
    /// `python3` is on the path, except under CI.
    #[test]
    fn the_plugin_refuses_memory_writes_in_temporary_chats_only() {
        if !crate::test_python::python3_available("the plugin's own test") {
            return;
        }
        let home = tempfile::tempdir().unwrap();
        install_plugin(home.path()).unwrap();
        // A temporary chat, and a continuation the runtime forked from it.
        let state = write_state_db(home.path());
        assert!(state, "state.db fixture");
        write_ledger(
            home.path(),
            &render_ledger(&["temp-1".to_string()], &Restrictions::default()),
        )
        .unwrap();
        let verdicts = run_plugin(
            home.path(),
            &[
                ("memory", "temp-1"),
                ("skill_manage", "temp-1"),
                ("memory", "temp-1-child"),
                ("memory", "ordinary"),
                ("session_search", "temp-1"),
                ("web_search", "temp-1"),
                ("memory", ""),
                // What would land in the synchronised gallery, under either
                // spelling the runtime gives an MCP tool.
                ("mcp_june_media_generate_image", "temp-1"),
                ("mcp__june_media__make_document", "temp-1-child"),
                ("mcp_june_media_check_media", "temp-1"),
                ("mcp_june_media_generate_image", "ordinary"),
                ("mcp_june_media_list_media_models", "temp-1"),
                ("mcp_june_media_generate_video", ""),
            ],
        );
        assert_eq!(
            verdicts,
            [
                "block", "block", "block", "allow", "allow", "allow", "block", "block", "block",
                "block", "allow", "allow", "block"
            ]
        );

        // Protected mode: memory and past chats off everywhere.
        write_ledger(
            home.path(),
            &render_ledger(
                &[],
                &Restrictions {
                    memory_off: true,
                    past_chats_off: true,
                    ..Restrictions::default()
                },
            ),
        )
        .unwrap();
        let verdicts = run_plugin(
            home.path(),
            &[
                ("memory", "ordinary"),
                ("mcp__june_context__search_user_memories", "ordinary"),
                ("session_search", "ordinary"),
                ("mcp__june_context__search_past_chats", "ordinary"),
                ("skill_manage", "ordinary"),
                ("memory", ""),
            ],
        );
        assert_eq!(
            verdicts,
            ["block", "block", "block", "block", "allow", "block"]
        );

        // No ledger: nothing is refused. A damaged one refuses the guarded tools.
        std::fs::remove_file(home.path().join(LEDGER_NAME)).unwrap();
        assert_eq!(run_plugin(home.path(), &[("memory", "temp-1")]), ["allow"]);
        std::fs::write(home.path().join(LEDGER_NAME), "{not json").unwrap();
        assert_eq!(
            run_plugin(home.path(), &[("memory", "x"), ("web_search", "x")]),
            ["block", "allow"]
        );
    }

    /// The runtime's turn log line (`agent/turn_context.py`, at INFO into
    /// `agent.log`) keeps the first words of every message. Through the
    /// installed plugin's `register`, the way the runtime loads it, a
    /// temporary chat's words are replaced and every other chat's are kept.
    #[test]
    fn the_plugin_keeps_a_temporary_chats_words_out_of_the_turn_log() {
        if !crate::test_python::python3_available("the plugin's own test") {
            return;
        }
        let home = tempfile::tempdir().unwrap();
        install_plugin(home.path()).unwrap();
        assert!(write_state_db(home.path()), "state.db fixture");
        write_ledger(
            home.path(),
            &render_ledger(&["temp-1".to_string()], &Restrictions::default()),
        )
        .unwrap();
        let lines = run_turn_log(home.path(), &["temp-1", "temp-1-child", "ordinary", "none"]);
        assert_eq!(lines.len(), 5, "{lines:?}");
        assert!(
            lines[0].contains("session=temp-1 ") && lines[0].ends_with("msg='[temporary chat]'")
        );
        assert!(
            lines[1].ends_with("msg='[temporary chat]'"),
            "a fork counts"
        );
        assert!(
            lines[2].ends_with("msg='Secret words TMPW9'"),
            "an ordinary chat keeps its line"
        );
        assert!(
            lines[3].ends_with("msg='[temporary chat]'"),
            "no session while one is open"
        );
        assert_eq!(
            lines[4], "other line Secret words TMPW9",
            "other records are untouched"
        );

        // No temporary chat open: every line as the runtime wrote it. The
        // filter is installed once even when the plugin registers twice.
        write_ledger(home.path(), &render_ledger(&[], &Restrictions::default())).unwrap();
        let lines = run_turn_log(home.path(), &["temp-1"]);
        assert!(lines[0].ends_with("msg='Secret words TMPW9'"));
        // A damaged ledger keeps the words out.
        std::fs::write(home.path().join(LEDGER_NAME), "{not json").unwrap();
        let lines = run_turn_log(home.path(), &["ordinary"]);
        assert!(lines[0].ends_with("msg='[temporary chat]'"));
    }

    /// Registers the plugin twice with a stand-in context, then logs one turn
    /// line per session in the runtime's own format, and one other record.
    fn run_turn_log(home: &Path, sessions: &[&str]) -> Vec<String> {
        let output = Command::new("python3")
            .arg("-c")
            .arg(
                "import json, sys, io, logging, importlib.util\n\
                 spec = importlib.util.spec_from_file_location('guard', sys.argv[1])\n\
                 guard = importlib.util.module_from_spec(spec)\n\
                 spec.loader.exec_module(guard)\n\
                 class Ctx:\n\
                 \x20   def register_hook(self, name, hook): pass\n\
                 guard.register(Ctx())\n\
                 guard.register(Ctx())\n\
                 assert len(logging.getLogger('agent.turn_context').filters) == 1\n\
                 out = io.StringIO()\n\
                 handler = logging.StreamHandler(out)\n\
                 handler.setFormatter(logging.Formatter('%(message)s'))\n\
                 logging.getLogger().addHandler(handler)\n\
                 logging.getLogger().setLevel(logging.INFO)\n\
                 logger = logging.getLogger('agent.turn_context')\n\
                 for session in json.loads(sys.argv[2]):\n\
                 \x20   logger.info('conversation turn: session=%s model=%s provider=%s platform=%s history=%d msg=%r', session, 'glm', 'custom', 'tui', 0, 'Secret words TMPW9')\n\
                 logger.info('other line %s', 'Secret words TMPW9')\n\
                 sys.stdout.write(out.getvalue())\n",
            )
            .arg(home.join("plugins").join(PLUGIN_NAME).join("__init__.py"))
            .arg(serde_json::to_string(sessions).unwrap())
            .env("HERMES_HOME", home)
            .output()
            .expect("run python3");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// A connector tool runs, is refused or goes to the runtime's approval
    /// as the ledger says, and a name or a ledger it cannot read asks.
    #[test]
    fn the_plugin_applies_the_connector_rules_and_asks_when_unsure() {
        if !crate::test_python::python3_available("the plugin's own test") {
            return;
        }
        let home = tempfile::tempdir().unwrap();
        install_plugin(home.path()).unwrap();
        let mut rules = BTreeMap::new();
        let name = |tool: &str| format!("mcp__subrosa_connectors__linear__{tool}");
        rules.insert(name("search"), serde_json::json!({"rule": "allow"}));
        rules.insert(name("delete"), serde_json::json!({"rule": "deny"}));
        rules.insert(
            name("create"),
            serde_json::json!({"rule": "ask", "message": "Linear wants to run \"create\"."}),
        );
        write_ledger(
            home.path(),
            &render_ledger_with(&[], &Restrictions::default(), &rules),
        )
        .unwrap();
        let verdicts = run_connector_plugin(
            home.path(),
            &[
                name("search"),
                name("delete"),
                name("create"),
                name("unlisted"),
                "web_search".to_string(),
            ],
        );
        assert_eq!(verdicts[0], "none");
        assert!(verdicts[1].starts_with("block|This action is turned off"));
        assert!(
            verdicts[2].starts_with("approve|Linear wants to run \"create\".\n{\"title\": \"x\"}")
        );
        assert!(verdicts[2].ends_with("|subrosa_connector:mcp__subrosa_connectors__linear__create"));
        assert!(verdicts[3].starts_with("approve|"), "an unknown tool asks");
        assert_eq!(
            verdicts[4], "none",
            "other tools are not the connectors' business"
        );
        assert_eq!(
            published_connector_rule(home.path(), &name("delete")).as_deref(),
            Some("deny")
        );
        assert_eq!(
            published_connector_rule(home.path(), &name("unlisted")),
            None
        );

        std::fs::write(home.path().join(LEDGER_NAME), "{not json").unwrap();
        let verdicts = run_connector_plugin(home.path(), &[name("search")]);
        assert!(
            verdicts[0].starts_with("approve|"),
            "an unreadable ledger asks"
        );
    }

    fn run_connector_plugin(home: &Path, tools: &[String]) -> Vec<String> {
        let output = Command::new("python3")
            .arg("-c")
            .arg(
                "import json, sys, importlib.util\n\
                 spec = importlib.util.spec_from_file_location('guard', sys.argv[1])\n\
                 guard = importlib.util.module_from_spec(spec)\n\
                 spec.loader.exec_module(guard)\n\
                 for tool in json.loads(sys.argv[2]):\n\
                 \x20   v = guard._pre_tool_call(tool_name=tool, session_id='s', args={'title': 'x'})\n\
                 \x20   print(json.dumps('none' if v is None else '|'.join([v['action'], v.get('message', ''), v.get('rule_key', '')])))\n",
            )
            .arg(home.join("plugins").join(PLUGIN_NAME).join("__init__.py"))
            .arg(serde_json::to_string(tools).unwrap())
            .env("HERMES_HOME", home)
            .output()
            .expect("run python3");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(|line| serde_json::from_str::<String>(line).unwrap())
            .collect()
    }

    /// The `sessions` table the plugin walks for a session's parents, with a
    /// child forked from `temp-1`. Built by Python's own sqlite3 so the test
    /// needs no SQLite crate of its own.
    fn write_state_db(home: &Path) -> bool {
        Command::new("python3")
            .arg("-c")
            .arg(
                "import sqlite3, sys\n\
                 c = sqlite3.connect(sys.argv[1])\n\
                 c.execute('CREATE TABLE sessions (id TEXT PRIMARY KEY, parent_session_id TEXT)')\n\
                 c.executemany('INSERT INTO sessions VALUES (?, ?)', [('temp-1', None), ('temp-1-child', 'temp-1'), ('ordinary', None)])\n\
                 c.commit()\n",
            )
            .arg(home.join("state.db"))
            .status()
            .is_ok_and(|status| status.success())
    }

    fn run_plugin(home: &Path, calls: &[(&str, &str)]) -> Vec<String> {
        let calls = serde_json::to_string(calls).unwrap();
        let output = Command::new("python3")
            .arg("-c")
            .arg(
                "import json, sys, importlib.util\n\
                 spec = importlib.util.spec_from_file_location('guard', sys.argv[1])\n\
                 guard = importlib.util.module_from_spec(spec)\n\
                 spec.loader.exec_module(guard)\n\
                 for tool, session in json.loads(sys.argv[2]):\n\
                 \x20   verdict = guard._pre_tool_call(tool_name=tool, session_id=session)\n\
                 \x20   print('block' if verdict and verdict['action'] == 'block' else 'allow')\n",
            )
            .arg(home.join("plugins").join(PLUGIN_NAME).join("__init__.py"))
            .arg(calls)
            .env("HERMES_HOME", home)
            .output()
            .expect("run python3");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::to_string)
            .collect()
    }
}

#[cfg(test)]
#[cfg(unix)]
mod plugin_tests {
    use super::*;

    /// Review 4: a link in place of `plugins` is replaced by a real folder;
    /// the plugin is never written where it points.
    #[test]
    fn the_plugin_is_never_written_through_a_linked_plugins_folder() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("hermes");
        let elsewhere = dir.path().join("elsewhere");
        std::fs::create_dir_all(elsewhere.join(PLUGIN_NAME)).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        std::os::unix::fs::symlink(&elsewhere, home.join("plugins")).unwrap();
        install_plugin(&home).unwrap();
        let plugins = home.join("plugins").symlink_metadata().unwrap();
        assert!(plugins.is_dir() && !plugins.file_type().is_symlink());
        assert!(home
            .join("plugins")
            .join(PLUGIN_NAME)
            .join("plugin.yaml")
            .is_file());
        assert!(!elsewhere.join(PLUGIN_NAME).join("plugin.yaml").exists());
    }
}
