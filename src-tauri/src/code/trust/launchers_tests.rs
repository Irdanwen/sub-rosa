//! Every place the pinned runtime starts a process, and what holds it before
//! the trust (lot C3.2, seventh pass, after the sixth audit's K): the
//! inventory of ADR-0126's addendum of 2026-11-10, made a test. It reads the
//! installed runtime's source (when it is the pinned commit) for every
//! launch (`subprocess.run|Popen|call|check_call|check_output|getoutput|
//! getstatusoutput(`, `os.system|popen|exec*|spawn*|posix_spawn*|fork(`,
//! `pty.spawn|fork(`, `asyncio.create_subprocess_*(`, a bare `Popen(`), file
//! by file, and fails when a file is not in the table or its number of
//! launches changed: a launch added to the runtime is classified before the
//! pin moves. Only Python files of the runtime are read (not its tests, its
//! web front ends, its virtual environment or its packaging).

#![cfg(unix)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// What holds a launch before the trust.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    /// The agent's terminal, foreground and background: the `PATH` guard,
    /// the shims, read-only `PATH`, the rules on each command.
    Terminal,
    /// A tool the rules ask for before the trust (`execute_code`).
    Asked,
    /// Off in the configuration the app renders before the trust, or always
    /// (`lsp.enabled`, `agent.coding_context`, `agent.environment_probe`,
    /// `checkpoints.enabled`, the `browser` toolset; `skills.inline_shell`
    /// off by the runtime's own default, never set by the app).
    Off,
    /// Git in the folder, which finds no repository before the trust
    /// (`GIT_DIR=/dev/null`).
    Git,
    /// A program the runtime or the person's settings name (`ffmpeg`, a
    /// speech or transcription command, `uv`, `gh`, `tirith`, `cua-driver`,
    /// the MCP servers the app configures, `sudo -n true`), found on the
    /// runtime's own `PATH` (the app's, absolute) and started with a list of
    /// arguments or `/bin/sh -c` without a start-up file: never a file of
    /// the folder by its name, nor a shell that reads the person's profile.
    Program,
    /// Started for the app or the person, not from an agent's tool call in
    /// Code mode: the `hermes` command and its subcommands, the dashboard's
    /// API, the messaging gateway and its platforms, the TUI's own commands
    /// (which Sub Rosa does not send), service management, cron's runs.
    App,
    /// A part of the runtime Sub Rosa neither starts nor configures: other
    /// terminal backends (Docker, SSH, Singularity), other providers'
    /// transports, secret managers, memory providers and plugins it does
    /// not enable, the repository's own scripts.
    Unused,
    /// A skill's own script: it runs only when the agent runs it through
    /// its terminal (`Terminal`).
    Skill,
    /// Not a launch: a pattern or a sentence that names one.
    Text,
}

// Generated from the pinned runtime by _pilot/trust/k (pass 7), then reviewed.
const LAUNCHERS: &[(&str, usize, Class)] = &[
    ("agent/anthropic_adapter.py", 2, Class::Unused),
    ("agent/coding_context.py", 1, Class::Off),
    ("agent/context_references.py", 2, Class::Git),
    ("agent/copilot_acp_client.py", 1, Class::Unused),
    ("agent/lsp/client.py", 1, Class::Off),
    ("agent/lsp/install.py", 2, Class::Off),
    ("agent/secret_sources/base.py", 1, Class::Unused),
    ("agent/secret_sources/bitwarden.py", 2, Class::Unused),
    ("agent/secret_sources/onepassword.py", 1, Class::Unused),
    ("agent/shell_hooks.py", 1, Class::Program),
    ("agent/skill_preprocessing.py", 2, Class::Off),
    ("agent/trace_upload.py", 1, Class::Git),
    ("agent/transports/codex_app_server.py", 2, Class::Unused),
    ("cli.py", 23, Class::App),
    ("cron/scheduler.py", 1, Class::App),
    ("gateway/platforms/base.py", 1, Class::App),
    ("gateway/platforms/qqbot/adapter.py", 1, Class::App),
    ("gateway/platforms/signal.py", 1, Class::App),
    ("gateway/platforms/webhook.py", 1, Class::App),
    ("gateway/platforms/webhook_filters.py", 1, Class::App),
    ("gateway/platforms/whatsapp_cloud.py", 1, Class::App),
    ("gateway/run.py", 8, Class::App),
    ("gateway/shutdown_forensics.py", 3, Class::App),
    ("gateway/slash_commands.py", 4, Class::App),
    ("gateway/status.py", 3, Class::App),
    ("hermes_cli/_subprocess_compat.py", 6, Class::App),
    ("hermes_cli/banner.py", 7, Class::App),
    ("hermes_cli/browser_connect.py", 1, Class::App),
    ("hermes_cli/claw.py", 4, Class::App),
    ("hermes_cli/cli_commands_mixin.py", 2, Class::App),
    ("hermes_cli/clipboard.py", 12, Class::App),
    ("hermes_cli/commands.py", 1, Class::App),
    ("hermes_cli/config.py", 2, Class::App),
    ("hermes_cli/copilot_auth.py", 1, Class::App),
    ("hermes_cli/dep_ensure.py", 1, Class::App),
    ("hermes_cli/doctor.py", 4, Class::App),
    ("hermes_cli/dump.py", 2, Class::App),
    ("hermes_cli/gateway.py", 42, Class::App),
    ("hermes_cli/gateway_windows.py", 3, Class::App),
    ("hermes_cli/journey.py", 1, Class::App),
    ("hermes_cli/kanban_db.py", 10, Class::App),
    ("hermes_cli/main.py", 98, Class::App),
    ("hermes_cli/managed_uv.py", 6, Class::App),
    ("hermes_cli/mcp_catalog.py", 4, Class::App),
    ("hermes_cli/memory_setup.py", 1, Class::App),
    ("hermes_cli/onepassword_secrets_cli.py", 2, Class::App),
    ("hermes_cli/plugins_cmd.py", 2, Class::App),
    ("hermes_cli/profile_distribution.py", 1, Class::App),
    ("hermes_cli/profiles.py", 6, Class::App),
    ("hermes_cli/relaunch.py", 3, Class::App),
    ("hermes_cli/secrets_cli.py", 2, Class::App),
    ("hermes_cli/service_manager.py", 7, Class::App),
    ("hermes_cli/setup.py", 4, Class::App),
    ("hermes_cli/stdio.py", 1, Class::Text),
    ("hermes_cli/tools_config.py", 13, Class::App),
    ("hermes_cli/uninstall.py", 5, Class::App),
    ("hermes_cli/web_git.py", 2, Class::Git),
    ("hermes_cli/web_server.py", 11, Class::App),
    ("hermes_constants.py", 3, Class::Program),
    (
        "optional-skills/creative/kanban-video-orchestrator/scripts/monitor.py",
        3,
        Class::Skill,
    ),
    (
        "optional-skills/creative/pixel-art/scripts/pixel_art_video.py",
        2,
        Class::Skill,
    ),
    (
        "optional-skills/finance/excel-author/scripts/recalc.py",
        1,
        Class::Skill,
    ),
    (
        "optional-skills/security/unbroker/scripts/cdp.py",
        1,
        Class::Skill,
    ),
    (
        "optional-skills/security/unbroker/scripts/crypto.py",
        3,
        Class::Skill,
    ),
    ("plugins/google_meet/audio_bridge.py", 5, Class::Unused),
    ("plugins/google_meet/process_manager.py", 1, Class::Unused),
    ("plugins/memory/byterover/__init__.py", 1, Class::Unused),
    ("plugins/memory/hindsight/__init__.py", 2, Class::Unused),
    ("plugins/memory/honcho/client.py", 1, Class::Unused),
    ("plugins/memory/mem0/_setup.py", 8, Class::Unused),
    ("plugins/memory/openviking/__init__.py", 1, Class::Unused),
    ("plugins/platforms/discord/adapter.py", 1, Class::App),
    ("plugins/platforms/discord/voice_mixer.py", 1, Class::App),
    ("plugins/platforms/photon/adapter.py", 6, Class::App),
    ("plugins/platforms/photon/cli.py", 2, Class::App),
    ("plugins/platforms/raft/adapter.py", 1, Class::App),
    ("plugins/platforms/simplex/adapter.py", 2, Class::App),
    ("plugins/platforms/telegram/adapter.py", 2, Class::App),
    ("plugins/platforms/whatsapp/adapter.py", 8, Class::App),
    ("plugins/security-guidance/patterns.py", 5, Class::Text),
    ("plugins/teams_pipeline/pipeline.py", 1, Class::Unused),
    ("scripts/benchmark_browser_eval.py", 1, Class::Unused),
    ("scripts/check-windows-footguns.py", 3, Class::Unused),
    ("scripts/check_subprocess_stdin.py", 1, Class::Unused),
    ("scripts/ci/lockfile_diff.py", 2, Class::Unused),
    ("scripts/contributor_audit.py", 2, Class::Unused),
    ("scripts/install_psutil_android.py", 1, Class::Unused),
    ("scripts/iso-certify.py", 1, Class::Unused),
    ("scripts/profile-tui.py", 3, Class::Unused),
    ("scripts/release.py", 4, Class::Unused),
    ("scripts/run_tests_parallel.py", 2, Class::Unused),
    (
        "skills/creative/comfyui/scripts/auto_fix_deps.py",
        1,
        Class::Skill,
    ),
    (
        "skills/creative/comfyui/scripts/hardware_check.py",
        1,
        Class::Skill,
    ),
    (
        "skills/productivity/google-workspace/scripts/google_api.py",
        1,
        Class::Skill,
    ),
    (
        "skills/productivity/google-workspace/scripts/gws_bridge.py",
        1,
        Class::Skill,
    ),
    (
        "skills/productivity/google-workspace/scripts/setup.py",
        2,
        Class::Skill,
    ),
    ("tools/browser_tool.py", 3, Class::Off),
    ("tools/checkpoint_manager.py", 2, Class::Off),
    ("tools/code_execution_tool.py", 2, Class::Asked),
    ("tools/computer_use/cua_backend.py", 2, Class::Program),
    ("tools/computer_use/doctor.py", 1, Class::Program),
    ("tools/computer_use/permissions.py", 2, Class::Program),
    ("tools/env_probe.py", 1, Class::Off),
    ("tools/environments/base.py", 1, Class::Terminal),
    ("tools/environments/docker.py", 21, Class::Unused),
    ("tools/environments/local.py", 7, Class::Terminal),
    ("tools/environments/singularity.py", 4, Class::Unused),
    ("tools/environments/ssh.py", 11, Class::Unused),
    ("tools/lazy_deps.py", 4, Class::Program),
    ("tools/mcp_stdio_watchdog.py", 1, Class::Program),
    ("tools/process_registry.py", 2, Class::Terminal),
    ("tools/registry.py", 1, Class::Text),
    ("tools/skills_guard.py", 2, Class::Text),
    ("tools/skills_hub.py", 1, Class::Program),
    ("tools/terminal_tool.py", 3, Class::Program),
    ("tools/tirith_security.py", 2, Class::Program),
    ("tools/transcription_tools.py", 5, Class::Program),
    ("tools/tts_tool.py", 9, Class::Program),
    ("tools/voice_mode.py", 4, Class::Program),
    ("tui_gateway/compute_host.py", 2, Class::App),
    ("tui_gateway/git_probe.py", 1, Class::Git),
    ("tui_gateway/host_supervisor.py", 3, Class::App),
    ("tui_gateway/server.py", 7, Class::App),
];

/// The pinned commit, from the fixture copied from it.
fn pinned_commit() -> String {
    let manifest = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hermes-pinned/MANIFEST.txt"),
    )
    .unwrap();
    manifest
        .split_whitespace()
        .map(|word| word.trim_end_matches(','))
        .find(|word| word.len() == 40 && word.chars().all(|c| c.is_ascii_hexdigit()))
        .unwrap()
        .to_string()
}

/// The installed runtime's source, when it is the pinned commit.
fn pinned_runtime() -> Option<PathBuf> {
    let runtime = PathBuf::from(std::env::var_os("HOME")?)
        .join("Library/Application Support/xyz.carpediem.subrosa-dev/hermes-runtime");
    let installed: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(runtime.join("runtime.json")).ok()?).ok()?;
    (installed["commit"].as_str() == Some(pinned_commit().as_str()))
        .then(|| runtime.join("hermes-agent"))
}

/// The folders of the runtime's tree that are not its Python code.
const NOT_READ: &[&str] = &[
    "venv",
    "node_modules",
    "tests",
    "tests-js",
    "website",
    "docs",
    "web",
    "ui-tui",
    "__pycache__",
    ".git",
    "nix",
    "packaging",
    "docker",
    "infographic",
    "datagen-config-examples",
    "assets",
    "locales",
    "contributors",
];

/// Every launch, by file (relative to the source), counted by line.
fn launches(root: &Path) -> BTreeMap<String, usize> {
    let pattern = regex::Regex::new(
        r"\bsubprocess\.(?:run|Popen|call|check_call|check_output|getoutput|getstatusoutput)\(|\bos\.(?:system|popen|execl|execle|execlp|execlpe|execv|execve|execvp|execvpe|spawnl|spawnle|spawnlp|spawnlpe|spawnv|spawnve|spawnvp|spawnvpe|posix_spawn|posix_spawnp|fork|forkpty)\(|\bpty\.(?:spawn|fork)\(|asyncio\.create_subprocess_(?:exec|shell)\(|(?:^|[^\w.])Popen\(",
    )
    .unwrap();
    let mut found = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                if !NOT_READ.contains(&name.as_str()) {
                    stack.push(path);
                }
            } else if kind.is_file() && name.ends_with(".py") {
                let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
                let count = text.lines().filter(|line| pattern.is_match(line)).count();
                if count > 0 {
                    let relative = path
                        .strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .into_owned();
                    found.insert(relative, count);
                }
            }
        }
    }
    found
}

#[test]
fn every_launch_of_the_pinned_runtime_is_classified() {
    let Some(root) = pinned_runtime() else {
        eprintln!("no installed runtime at the pinned commit: the inventory is not read");
        return;
    };
    let found = launches(&root);
    let table: BTreeMap<String, usize> = LAUNCHERS
        .iter()
        .map(|(file, count, _)| ((*file).to_string(), *count))
        .collect();
    let unclassified: Vec<(&String, &usize)> = found
        .iter()
        .filter(|(file, count)| table.get(*file) != Some(*count))
        .collect();
    let gone: Vec<&String> = table
        .keys()
        .filter(|file| !found.contains_key(*file))
        .collect();
    assert!(
        unclassified.is_empty() && gone.is_empty(),
        "launches not in the table (or whose number changed): {unclassified:#?}; in the table but gone: {gone:#?}"
    );
    let sites: usize = found.values().sum();
    eprintln!(
        "launchers: {} files, {sites} launches, all classified",
        found.len()
    );
}

/// The launches classified `Terminal`, `Asked`, `Off` hold by what the app
/// does; this pins each to it.
#[test]
fn what_the_classes_rest_on_is_in_place() {
    let home = tempfile::tempdir().unwrap();
    // Off before the trust: the language servers, the workspace snapshot
    // (`shaped`), the environment probe (the rendered config), the
    // checkpoints (the code plugin's block), the browser toolset (always).
    let untrusted = super::runtime::shaped("agent:\n  max_turns: 3\n", home.path(), false);
    let parsed: serde_yaml::Value = serde_yaml::from_str(&untrusted).unwrap();
    assert_eq!(parsed["agent"]["coding_context"].as_str(), Some("off"));
    assert_eq!(
        parsed["lsp"]["enabled"].as_bool(),
        Some(false),
        "{untrusted}"
    );
    assert!(crate::code::plugin::CONFIG_BLOCK.contains("checkpoints:\n  enabled: false"));
    let bridge = include_str!("../../hermes_bridge.rs");
    assert!(bridge.contains("  environment_probe: false\n"));
    let builtin = include_str!("../../hermes_bridge/builtin_mcp.rs");
    assert!(builtin.contains("disabled_toolsets: [browser]"));
    // Git finds no repository, and the terminal's shells are the shims.
    assert!(super::runtime::untrusted_env()
        .iter()
        .any(|(name, value)| *name == "GIT_DIR" && value == "/dev/null"));
    let terminal = super::runtime::terminal_config_block(home.path(), false);
    assert!(
        terminal.contains(super::runtime::PATH_GUARD_NAME),
        "{terminal}"
    );
    // Every class is used, and no file is classified twice.
    for class in [
        Class::Terminal,
        Class::Asked,
        Class::Off,
        Class::Git,
        Class::Program,
        Class::App,
        Class::Unused,
        Class::Skill,
        Class::Text,
    ] {
        assert!(LAUNCHERS.iter().any(|(_, _, c)| *c == class), "{class:?}");
    }
    let mut files: Vec<&str> = LAUNCHERS.iter().map(|(file, _, _)| *file).collect();
    files.sort_unstable();
    files.dedup();
    assert_eq!(files.len(), LAUNCHERS.len());
}

/// How the terminal finds its shells (seventh audit, L1): the snapshot's
/// and every command's `bash` by `shutil.which("bash")` on the runtime's own
/// `PATH` (the terminal's `bash` first there), a background process's by
/// `$SHELL` (the shim). Read in the pinned source the fixture copies; a
/// runtime that found them otherwise fails here.
#[test]
fn the_terminal_finds_its_shells_on_the_path_and_in_shell() {
    let local = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/hermes-pinned/tools/environments/local.py"),
    )
    .unwrap();
    let body = |name: &str| -> String {
        let start = local.find(&format!("\ndef {name}(")).unwrap();
        let rest = &local[start + 1..];
        let end = rest.find("\ndef ").unwrap_or(rest.len());
        rest[..end].to_string()
    };
    let bash = body("_find_bash");
    let posix = &bash[..bash.find("candidates").unwrap()];
    assert!(posix.contains("shutil.which(\"bash\")"), "{posix}");
    assert!(
        posix.find("shutil.which(\"bash\")") < posix.find("/bin/bash"),
        "{posix}"
    );
    let shell = body("_find_shell");
    assert!(shell.contains("os.environ.get(\"SHELL\")"), "{shell}");
    // Every other launch of the table that starts a shell names it by its
    // path without a start-up file (`/bin/sh -c`, `shell=True`), or by its
    // name on that same `PATH`, where the shims are.
}
