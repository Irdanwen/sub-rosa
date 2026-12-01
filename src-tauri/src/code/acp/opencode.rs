//! opencode as an external engine (lot C4.4, ADR-0128 addendum).
//!
//! `opencode acp` speaks the Agent Client Protocol on stdio, so the client
//! of lot C4.3 drives it (`client`, `wire`, `updates`, `permission`); what
//! differs is here, each closure a function with its test:
//!
//! - **Its model**: an OpenAI-compatible provider of the app's naming
//!   ([`PROVIDER_ID`]) whose address is the run's completion proxy (lot
//!   C4.1b: the run's token, a closed list of fields, the run's budget),
//!   never Carpe Diem and never the `cdm_` key ([`config`]).
//! - **Its configuration is the app's alone**: the whole of it travels in
//!   `OPENCODE_CONFIG_CONTENT` ([`config`]); the project's own
//!   (`opencode.json`, `.opencode/`, `AGENTS.md`) is switched off
//!   (`OPENCODE_DISABLE_PROJECT_CONFIG`, [`CONFIG_OFF`]), and the person's
//!   (`~/.config/opencode`, `~/.opencode`, the stored logins) is never
//!   reached: `HOME` and the four XDG folders are new for each run
//!   ([`RunFolders`]). The configuration folder itself is made by the app
//!   OUTSIDE the jail's writable state, so the engine cannot add a plugin,
//!   a tool, an agent or a command to it, nor install a package there.
//! - **A closed list of tools** ([`ENGINE_TOOLS`]): every other tool is
//!   denied by the configuration, which removes it from what the model is
//!   offered (measured with 1.19.5: exactly `bash`, `edit`, `read`,
//!   `write`), the completion proxy refuses a request offering anything
//!   else and stops the run, and the client refuses a call of any other
//!   name.
//! - **One mode**: the `build` agent, every other agent disabled; the
//!   session must say `build` and offer nothing else ([`mode_refusal`]).
//! - **Its own traffic off** ([`TRAFFIC_OFF`]): the model catalog
//!   (models.dev, served from `models.opencode.ai`), the updater, the
//!   default plugins and their npm installs, language server downloads,
//!   sharing. Names read in the 1.19.5 binary.
//! - **Its version**: at least [`MIN_VERSION`], from its package manifest
//!   before it starts when there is one, and from what the engine itself
//!   says at `initialize` always ([`agent_refusal`]).

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::permission::{Classified, RuledCall};

/// The engine's name in `initialize`'s `agentInfo`.
pub const AGENT_NAME: &str = "OpenCode";
/// The oldest opencode measured (2026-11-17, 1.19.5): its switches,
/// configuration keys and ACP shapes are the ones this module names.
pub const MIN_VERSION: (u64, u64, u64) = (1, 19, 5);
/// The npm package the binary comes from, and the platform packages it
/// depends on (`opencode-darwin-arm64`, ...).
pub const PACKAGE: &str = "opencode-ai";
const PLATFORM_PACKAGE_PREFIX: &str = "opencode-";
/// The variable naming the binary, or its package folder (else `opencode`
/// on the person's `PATH`).
pub const BINARY_ENV: &str = "SUBROSA_OPENCODE";
/// The provider the app names, its only one.
pub const PROVIDER_ID: &str = "subrosa";
/// The agent (ACP mode) every session works in.
pub const SESSION_MODE: &str = "build";
/// The agents opencode 1.19.5 brings besides `build`, all disabled.
pub const DISABLED_AGENTS: &[&str] = &["plan", "general", "explore"];

/// The ONLY tools the model is offered. `edit` is the permission of both
/// `edit` and `write`. `glob`, `grep`, `task`, `todowrite`, `skill`,
/// `webfetch` and the rest are left out: the model searches through
/// `bash`, whose commands the rules judge one by one.
pub const ENGINE_TOOLS: &[&str] = &["bash", "read", "edit", "write"];

/// Each tool's closed schema (opencode 1.19.5, the tools' JSON schemas as
/// sent to the model; `description` for `bash` is a harmless text older
/// versions asked for, which models still send): a key off its list
/// refuses the call.
pub const SCHEMAS: &[(&str, &[&str])] = &[
    ("bash", &["command", "timeout", "workdir", "description"]),
    ("read", &["filePath", "offset", "limit"]),
    (
        "edit",
        &["filePath", "oldString", "newString", "replaceAll"],
    ),
    ("write", &["filePath", "content"]),
];

/// The variables that turn opencode's own traffic off (names read in the
/// 1.19.5 binary): the model catalog it fetches every hour, the updater,
/// its default plugins (logins to other services) and every plugin from a
/// package, language servers it would download, the embedded web pages.
pub const TRAFFIC_OFF: &[(&str, &str)] = &[
    ("OPENCODE_DISABLE_MODELS_FETCH", "1"),
    ("OPENCODE_DISABLE_AUTOUPDATE", "1"),
    ("OPENCODE_DISABLE_DEFAULT_PLUGINS", "1"),
    ("OPENCODE_PURE", "1"),
    ("OPENCODE_DISABLE_LSP_DOWNLOAD", "1"),
    ("OPENCODE_DISABLE_EMBEDDED_WEB_UI", "1"),
];

/// The variables that keep every configuration but the app's away: the
/// project's (`opencode.json`, `.opencode/`, its `AGENTS.md`), and what
/// opencode reads of Claude Code's (`~/.claude`, `CLAUDE.md`, skills).
pub const CONFIG_OFF: &[(&str, &str)] = &[
    ("OPENCODE_DISABLE_PROJECT_CONFIG", "1"),
    ("OPENCODE_DISABLE_CLAUDE_CODE", "1"),
    ("OPENCODE_DISABLE_CLAUDE_CODE_PROMPT", "1"),
    ("OPENCODE_DISABLE_CLAUDE_CODE_SKILLS", "1"),
    ("OPENCODE_DISABLE_EXTERNAL_SKILLS", "1"),
];

/// The shell opencode runs its commands with (it takes `$SHELL`, an
/// absolute file named after a shell it knows; its commands inherit its
/// whole environment): `zsh` itself, without the two variables a command
/// must never hold, the local server's password and the configuration
/// that carries the run's token. Written by the app, read-only to the jail.
pub const SHELL_WRAPPER: &str = "#!/bin/sh\n# Sub Rosa (lot C4.4): opencode's commands get neither the engine's\n# server password nor its configuration (the run's token).\nexec /usr/bin/env -u OPENCODE_SERVER_PASSWORD -u OPENCODE_CONFIG_CONTENT /bin/zsh \"$@\"\n";

/// The machine's own opencode configuration, which opencode 1.19.5 reads
/// AFTER the app's (`Config` `Dt()`/`Pt()`): the managed folder and the MDM
/// profile, for the person or for every user. A closed list; anything
/// there could allow what the app asks about, so a run does not start
/// while one exists ([`managed_refusal`]), and the jail refuses to read
/// them ([`managed_profile_section`]).
pub const MANAGED_DIR: &str = "/Library/Application Support/opencode";
pub const MANAGED_PREFERENCES: &str = "/Library/Managed Preferences";
pub const MANAGED_PLIST: &str = "ai.opencode.managed.plist";

/// Why a run cannot start on this machine, if it cannot: one of the
/// managed sources exists under `root` (`/` for the machine; a test names
/// another). The profile is looked for under every user's folder of the
/// managed preferences, not only the person's; a folder that cannot be
/// listed refuses too (what it holds cannot be known).
#[must_use]
pub fn managed_refusal(root: &Path) -> Option<String> {
    let under = |path: &str| root.join(path.trim_start_matches('/'));
    let exists = |path: &Path| std::fs::symlink_metadata(path).is_ok();
    let refusal = |what: &Path| {
        Some(format!(
            "This Mac has a configuration of opencode set by its administrator ({}), which opencode reads after Sub Rosa's and which could allow what Sub Rosa asks about, so the run did not start.",
            what.display()
        ))
    };
    let dir = under(MANAGED_DIR);
    if exists(&dir) {
        return refusal(Path::new(MANAGED_DIR));
    }
    let prefs = under(MANAGED_PREFERENCES);
    if exists(&prefs.join(MANAGED_PLIST)) {
        return refusal(&Path::new(MANAGED_PREFERENCES).join(MANAGED_PLIST));
    }
    match std::fs::read_dir(&prefs) {
        Ok(entries) => {
            for entry in entries {
                let Ok(entry) = entry else {
                    return refusal(Path::new(MANAGED_PREFERENCES));
                };
                if exists(&entry.path().join(MANAGED_PLIST)) {
                    return refusal(
                        &Path::new(MANAGED_PREFERENCES)
                            .join(entry.file_name())
                            .join(MANAGED_PLIST),
                    );
                }
            }
            None
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => refusal(Path::new(MANAGED_PREFERENCES)),
    }
}

/// The engine's profile refuses to read the managed sources (after every
/// grant: the last matching rule wins), so opencode sees none of them.
#[must_use]
pub fn managed_profile_section() -> String {
    let quote = |value: &str| format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""));
    format!(
        "\n;; opencode's machine configuration (lot C4.4, ADR-0128): never read.\n(deny file-read*\n  (subpath {})\n  (regex #\"^/Library/Managed Preferences/(.*/)?ai\\.opencode\\.managed\\.plist$\"))\n",
        quote(MANAGED_DIR)
    )
}

/// Whether opencode offers `apply_patch` in place of `edit` and `write` to
/// this model (its rule, 1.19.5: the id holds `gpt-`, and neither `oss`
/// nor `gpt-4`): a tool off the run's list, so the run would stop at the
/// first request. Refused before the start, with a sentence.
#[must_use]
pub fn offers_apply_patch(model: &str) -> bool {
    model.contains("gpt-") && !model.contains("oss") && !model.contains("gpt-4")
}

/// The variable carrying the app's whole configuration.
pub const CONFIG_ENV: &str = "OPENCODE_CONFIG_CONTENT";
/// The password of the local server `opencode acp` starts and drives (its
/// HTTP API, on a loopback port the app picks): random for each run, so no
/// other process of the machine can drive the engine through it.
pub const SERVER_PASSWORD_ENV: &str = "OPENCODE_SERVER_PASSWORD";

/// The only `OPENCODE_*` variables the engine may receive: a closed, exact
/// list. Any other (a stored login, another configuration file, a
/// permission override, another catalog address) refuses the start.
#[must_use]
pub fn allowed_variable(name: &str) -> bool {
    name == CONFIG_ENV
        || name == SERVER_PASSWORD_ENV
        || TRAFFIC_OFF
            .iter()
            .chain(CONFIG_OFF)
            .any(|(known, _)| *known == name)
}

/// Why a variable of the engine's command refuses its start, if it does:
/// an `OPENCODE_*` or `OTEL_*` name off the closed list (a telemetry
/// exporter is `OTEL_EXPORTER_OTLP_*`).
#[must_use]
pub fn variable_refusal(name: &str) -> Option<String> {
    let opencode = name.starts_with("OPENCODE_") || name.starts_with("OTEL_");
    (opencode && !allowed_variable(name)).then(|| {
        format!(
            "The engine was about to receive {}, which Sub Rosa does not pass to opencode, so it did not start.",
            name.chars().take(80).collect::<String>()
        )
    })
}

/// The engine found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Located {
    pub binary: PathBuf,
    /// From its package manifest, when there is one beside it.
    pub version: Option<String>,
}

fn platform_package() -> String {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        other => other,
    };
    format!("{PLATFORM_PACKAGE_PREFIX}{os}-{arch}")
}

/// A native executable (Mach-O or ELF), not the npm wrapper script that
/// stands in its place when the package's install script did not run.
fn native(path: &Path) -> bool {
    use std::io::Read as _;
    let mut head = [0u8; 4];
    let read = std::fs::File::open(path).and_then(|mut file| file.read_exact(&mut head));
    read.is_ok()
        && matches!(
            head,
            [0xcf, 0xfa, 0xed, 0xfe]
                | [0xfe, 0xed, 0xfa, 0xcf]
                | [0xca, 0xfe, 0xba, 0xbe]
                | [0x7f, b'E', b'L', b'F']
        )
}

/// The binary inside a package folder: the platform package's own, or the
/// one the `opencode-ai` package depends on.
fn binary_in(dir: &Path) -> Option<PathBuf> {
    let platform = platform_package();
    [
        dir.join("bin").join("opencode"),
        dir.join("node_modules")
            .join(&platform)
            .join("bin")
            .join("opencode"),
        dir.join("..").join(&platform).join("bin").join("opencode"),
    ]
    .into_iter()
    .find(|candidate| candidate.is_file() && native(candidate))
}

/// The version its manifest says: the package folder two levels above the
/// binary (`<pkg>/bin/opencode`), named `opencode-ai` or the platform
/// package. `None` when there is no such manifest (a binary installed
/// otherwise); `Err` when one says an older version.
fn manifest_version(binary: &Path) -> Result<Option<String>, String> {
    let Some(dir) = binary.parent().and_then(Path::parent) else {
        return Ok(None);
    };
    let Some(manifest) = super::read_json(&dir.join("package.json")) else {
        return Ok(None);
    };
    let name = manifest
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if name != PACKAGE && !name.starts_with(PLATFORM_PACKAGE_PREFIX) {
        return Ok(None);
    }
    let version = manifest
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    version_at_least(&version)?;
    Ok(Some(version))
}

fn version_at_least(version: &str) -> Result<(), String> {
    match super::version_of(version) {
        Some(found) if found >= MIN_VERSION => Ok(()),
        _ => {
            let (a, b, c) = MIN_VERSION;
            Err(format!(
                "opencode {} is older than {a}.{b}.{c}, the oldest Sub Rosa was checked with. Update it.",
                version.chars().take(40).collect::<String>()
            ))
        }
    }
}

/// Finds the engine: [`BINARY_ENV`] (the binary, or its package folder),
/// else `opencode` on `path`, resolved to a native executable. Each
/// refusal says what to do.
pub fn locate(
    explicit: Option<&std::ffi::OsStr>,
    path: Option<&std::ffi::OsStr>,
) -> Result<Located, String> {
    let found = match explicit.filter(|value| !value.is_empty()) {
        Some(given) => {
            let given = PathBuf::from(given);
            if !given.is_absolute() {
                return Err(format!("{BINARY_ENV} must name an absolute path."));
            }
            let given = given
                .canonicalize()
                .map_err(|_| format!("{} does not exist.", given.display()))?;
            if given.is_dir() {
                binary_in(&given)
            } else if native(&given) {
                Some(given)
            } else {
                given.parent().and_then(Path::parent).and_then(binary_in)
            }
        }
        None => path
            .map(std::env::split_paths)
            .into_iter()
            .flatten()
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join("opencode"))
            .find(|candidate| candidate.is_file())
            .and_then(|candidate| candidate.canonicalize().ok())
            .and_then(|binary| {
                if native(&binary) {
                    Some(binary)
                } else {
                    binary.parent().and_then(Path::parent).and_then(binary_in)
                }
            }),
    };
    let binary = found.ok_or_else(|| {
        format!(
            "opencode is not installed here: install {PACKAGE} with npm, or name its binary in {BINARY_ENV}."
        )
    })?;
    let binary = binary.canonicalize().unwrap_or(binary);
    let version = manifest_version(&binary)?;
    Ok(Located { binary, version })
}

/// Why the engine that answered `initialize` is refused, if it is: not
/// opencode, or older than [`MIN_VERSION`] by its own word.
#[must_use]
pub fn agent_refusal(initialize: &Value) -> Option<String> {
    let info = initialize.get("agentInfo");
    let name = info
        .and_then(|info| info.get("name"))
        .and_then(Value::as_str);
    if name != Some(AGENT_NAME) {
        return Some("The engine that started is not opencode.".into());
    }
    let version = info
        .and_then(|info| info.get("version"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    version_at_least(version).err()
}

/// The model's figures the configuration carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub context: u64,
    pub output: u64,
}

impl Limits {
    /// The catalog's window when it says one (else 64 000, the runtime's
    /// own minimum, which only makes opencode compact sooner), and
    /// opencode's own ceiling on an answer (32 000), within the window.
    #[must_use]
    pub fn from_window(window: Option<i64>) -> Self {
        let context = window
            .and_then(|window| u64::try_from(window).ok())
            .filter(|window| *window > 0)
            .unwrap_or(64_000);
        Self {
            context,
            output: 32_000.min(context / 2).max(1),
        }
    }
}

/// The app's whole configuration: one provider (the run's completion
/// proxy at `port`, its token), one model for everything, the `build`
/// agent alone, the closed list of tools asked about one by one, every
/// other permission denied, nothing that reaches out (sharing, updates,
/// language servers, formatters, snapshots, MCP servers, plugins,
/// instructions read from files).
#[must_use]
pub fn config(model: &str, port: u16, token: &str, limits: Limits) -> Value {
    let qualified = format!("{PROVIDER_ID}/{model}");
    let mut agents = serde_json::Map::new();
    for agent in DISABLED_AGENTS {
        agents.insert((*agent).to_string(), json!({"disable": true}));
    }
    json!({
        "model": qualified,
        "small_model": qualified,
        "default_agent": SESSION_MODE,
        "enabled_providers": [PROVIDER_ID],
        "autoupdate": false,
        "share": "disabled",
        "lsp": false,
        "formatter": false,
        "snapshot": false,
        "mcp": {},
        "plugin": [],
        "instructions": [],
        "permission": permission(),
        "agent": agents,
        // A refusal ends the call, not the turn, as with the other engines.
        "experimental": {"continue_loop_on_deny": true},
        "provider": {
            PROVIDER_ID: {
                "npm": "@ai-sdk/openai-compatible",
                "name": "Sub Rosa",
                "options": {
                    "baseURL": format!("http://127.0.0.1:{port}/v1"),
                    "apiKey": token,
                    "includeUsage": true,
                },
                "models": {
                    model: {
                        "name": model,
                        "tool_call": true,
                        "limit": {"context": limits.context, "output": limits.output},
                    }
                }
            }
        }
    })
}

/// Every permission denied (`*`, which also takes the tools off what the
/// model is offered) but the closed list, asked: `bash`, `read`, `edit`
/// (which covers `write`), and `external_directory` (asked before a call
/// reaches outside the folder, judged on the call itself). `doom_loop` is
/// denied: three identical calls in a row are refused, as the app's own
/// guard refuses them for Hermes.
#[must_use]
pub fn permission() -> Value {
    json!({
        "*": "deny",
        "bash": "ask",
        "read": "ask",
        "edit": "ask",
        "external_directory": "ask",
        "doom_loop": "deny",
    })
}

/// The engine's variables beyond the closed list: the switches, the
/// configuration, and the run's own folders as `HOME` and XDG folders.
#[must_use]
pub fn engine_env(config: &Value, folders: &RunFolders, password: &str) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = TRAFFIC_OFF
        .iter()
        .chain(CONFIG_OFF)
        .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
        .collect();
    env.push((CONFIG_ENV.to_string(), config.to_string()));
    env.push((SERVER_PASSWORD_ENV.to_string(), password.to_string()));
    let path = |path: &Path| path.to_string_lossy().into_owned();
    env.push(("HOME".into(), path(&folders.home)));
    env.push(("SHELL".into(), path(&folders.shell)));
    env.push(("XDG_CONFIG_HOME".into(), path(&folders.config)));
    env.push(("XDG_DATA_HOME".into(), path(&folders.data)));
    env.push(("XDG_CACHE_HOME".into(), path(&folders.cache)));
    env.push(("XDG_STATE_HOME".into(), path(&folders.state)));
    env
}

/// A run's folders: its state (written by the engine, under the jail's
/// writable `sessions`) and its configuration (written by the app alone,
/// outside what the jail may write).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunFolders {
    /// `sessions/opencode/<run id>`: removed at the end.
    pub state_root: PathBuf,
    /// `HOME`: empty, made by the app, read-only to the jail (opencode
    /// reads `$HOME/.opencode` as a configuration folder: a command of the
    /// run must not be able to plant one).
    pub home: PathBuf,
    /// The shell opencode runs its commands with ([`SHELL_WRAPPER`]),
    /// read-only to the jail.
    pub shell: PathBuf,
    pub data: PathBuf,
    pub cache: PathBuf,
    pub state: PathBuf,
    /// `config-runs/<run id>`: `XDG_CONFIG_HOME`, read-only to the jail.
    pub config: PathBuf,
}

/// The state folder the jail writes (one of `RUNTIME_STATE_DIRS`) and the
/// folder the app keeps the configurations in, which is not one.
const STATE_PARENT: &[&str] = &["sessions", "opencode"];
const CONFIG_PARENT: &str = "config-runs";

fn plain_id(run_id: &str) -> bool {
    !run_id.is_empty()
        && run_id.len() <= 64
        && run_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// `run_id`'s folders under `engine_home`.
#[must_use]
pub fn folders_of(engine_home: &Path, run_id: &str) -> RunFolders {
    let mut state_root = engine_home.to_path_buf();
    for part in STATE_PARENT {
        state_root.push(part);
    }
    let state_root = state_root.join(run_id);
    let config = engine_home.join(CONFIG_PARENT).join(run_id);
    RunFolders {
        home: config.join("home"),
        shell: config.join("shell").join("zsh"),
        data: state_root.join("data"),
        cache: state_root.join("cache"),
        state: state_root.join("state"),
        config,
        state_root,
    }
}

/// Where a run's kept session database goes: beside the engine's home,
/// outside anything its jail may write.
#[must_use]
pub fn kept_dir(engine_home: &Path, run_id: &str) -> PathBuf {
    engine_home.with_file_name("opencode-kept").join(run_id)
}

/// Makes `run_id`'s folders new (each folder on the way a real folder, a
/// link or a file in its place removed, never followed), and writes the
/// configuration folder: the folder's instructions (`instructions`, a
/// trusted folder's, read by the app) as the only `AGENTS.md` opencode
/// reads, the manifest of the one package opencode would otherwise
/// install there, marked present so it installs nothing, and the
/// `.gitignore` it would otherwise write: the jail lets it write nothing
/// there.
pub fn prepare(
    engine_home: &Path,
    run_id: &str,
    instructions: Option<&str>,
) -> std::io::Result<RunFolders> {
    if !plain_id(run_id) {
        return Err(std::io::Error::other("a run id names a folder"));
    }
    // The engine's home itself, made here on a first run (each folder below
    // it is then checked to be a real folder).
    std::fs::create_dir_all(engine_home)?;
    let mut dir = engine_home.to_path_buf();
    for part in STATE_PARENT {
        dir.push(part);
        super::config::real_dir(&dir)?;
    }
    super::config::real_dir(&engine_home.join(CONFIG_PARENT))?;
    let folders = folders_of(engine_home, run_id);
    super::config::remove_whatever(&folders.state_root)?;
    super::config::remove_whatever(&folders.config)?;
    std::fs::create_dir(&folders.state_root)?;
    for dir in [&folders.data, &folders.cache, &folders.state] {
        std::fs::create_dir(dir)?;
    }
    std::fs::create_dir_all(&folders.home)?;
    if let Some(dir) = folders.shell.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&folders.shell, SHELL_WRAPPER)?;
    // An engine runs only under the macOS jail (`engine_run::drive`); a
    // mode is a Unix permission.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&folders.shell, std::fs::Permissions::from_mode(0o755))?;
    }
    let own = folders.config.join("opencode");
    std::fs::create_dir_all(own.join("node_modules"))?;
    let version = format!("{}.{}.{}", MIN_VERSION.0, MIN_VERSION.1, MIN_VERSION.2);
    std::fs::write(
        own.join("package.json"),
        json!({"dependencies": {"@opencode-ai/plugin": version}}).to_string(),
    )?;
    std::fs::write(
        own.join("package-lock.json"),
        json!({"packages": {"": {"dependencies": {"@opencode-ai/plugin": version}}}}).to_string(),
    )?;
    // opencode writes this file when it is missing (`Config.ensureGitignore`,
    // 1.19.5), and a refusal of the jail stops it: the app writes it first,
    // with opencode's own content.
    std::fs::write(
        own.join(".gitignore"),
        "node_modules\npackage.json\npackage-lock.json\nbun.lock\n.gitignore",
    )?;
    if let Some(text) = instructions {
        std::fs::write(own.join("AGENTS.md"), text)?;
    }
    Ok(folders)
}

/// Copies the run's session database out (`opencode.db` and its SQLite
/// side files, plain files under 256 MiB, read without following a link),
/// then removes the run's two folders. Returns how many files were kept.
pub fn finish(engine_home: &Path, run_id: &str) -> std::io::Result<usize> {
    if !plain_id(run_id) {
        return Ok(0);
    }
    let folders = folders_of(engine_home, run_id);
    let from = folders.data.join("opencode");
    let to = kept_dir(engine_home, run_id);
    let mut kept = 0;
    for name in ["opencode.db", "opencode.db-wal", "opencode.db-shm"] {
        let path = from.join(name);
        let plain = std::fs::symlink_metadata(&path)
            .is_ok_and(|meta| meta.is_file() && meta.len() <= 256 * 1024 * 1024);
        if plain
            && std::fs::create_dir_all(&to).is_ok()
            && std::fs::copy(&path, to.join(name)).is_ok()
        {
            kept += 1;
        }
    }
    super::config::remove_whatever(&folders.state_root)?;
    super::config::remove_whatever(&folders.config)?;
    // What earlier runs kept does not pile up for ever (L86): the run just
    // finished stays whatever its age.
    if let Some(root) = to.parent() {
        tidy_kept(root, run_id, std::time::SystemTime::now());
    }
    Ok(kept)
}

/// The most runs whose kept database stays: the newest, by their folder's
/// time.
pub const KEPT_RUNS: usize = 20;
/// How long a run's kept database stays, at most.
pub const KEPT_DAYS: u64 = 30;

/// Removes the kept databases of runs past [`KEPT_RUNS`] (the newest stay)
/// or older than [`KEPT_DAYS`], never `keep` (the run that just ended).
/// Only real folders of `root` are looked at, and a link is never
/// followed; what cannot be removed is left, and said nowhere: a ménage
/// that fails costs disk, never a run.
pub fn tidy_kept(root: &Path, keep: &str, now: std::time::SystemTime) {
    let mut runs: Vec<(std::time::SystemTime, PathBuf, bool)> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let meta = std::fs::symlink_metadata(entry.path()).ok()?;
            meta.is_dir().then(|| {
                (
                    meta.modified().unwrap_or(now),
                    entry.path(),
                    entry.file_name() == std::ffi::OsStr::new(keep),
                )
            })
        })
        .collect();
    // Newest first.
    runs.sort_by_key(|run| std::cmp::Reverse(run.0));
    let oldest_kept = now
        .checked_sub(std::time::Duration::from_secs(KEPT_DAYS * 24 * 3600))
        .unwrap_or(std::time::UNIX_EPOCH);
    for (rank, (modified, path, is_keep)) in runs.into_iter().enumerate() {
        if !is_keep && (rank >= KEPT_RUNS || modified < oldest_kept) {
            let _ = std::fs::remove_dir_all(path);
        }
    }
}

/// The `mode` and `model` options a session says it has
/// (`configOptions`, 1.19.5), each as (current, every option offered).
fn option_of<'a>(options: &'a Value, id: &str) -> Option<(Option<&'a str>, Vec<&'a str>)> {
    let option = options
        .as_array()?
        .iter()
        .find(|option| option.get("id").and_then(Value::as_str) == Some(id))?;
    let offered = option
        .get("options")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .map(|entry| entry.get("value").and_then(Value::as_str).unwrap_or("?"))
                .collect()
        })
        .unwrap_or_default();
    Some((option.get("currentValue").and_then(Value::as_str), offered))
}

/// Why a session's options are refused, if they are: its mode is not
/// [`SESSION_MODE`] or it offers another, its model is not the run's or
/// it offers another. `options` is `configOptions`; `None` (said nothing)
/// is refused.
#[must_use]
pub fn options_refusal(options: Option<&Value>, model: &str) -> Option<String> {
    let Some(options) = options else {
        return Some(
            "The engine did not say which mode its session is in, so the run did not start.".into(),
        );
    };
    let qualified = format!("{PROVIDER_ID}/{model}");
    match option_of(options, "mode") {
        Some((Some(SESSION_MODE), offered)) if offered == [SESSION_MODE] => {}
        Some((current, _)) => {
            return Some(format!(
                "The engine opened its session in {} mode or offers another, which Sub Rosa did not open, so the run stopped.",
                current.unwrap_or("another").chars().take(40).collect::<String>()
            ))
        }
        None => {
            return Some("The engine did not say which mode its session is in, so the run did not start.".into())
        }
    }
    match option_of(options, "model") {
        Some((Some(current), offered)) if current == qualified && offered == [qualified.as_str()] => None,
        _ => Some("The engine's session uses or offers a model this run did not name, so the run stopped.".into()),
    }
}

/// Why the session opened is refused, if it is ([`options_refusal`], and a
/// `modes` block, should one be there, naming another mode).
#[must_use]
pub fn session_refusal(opened: &Value, model: &str) -> Option<String> {
    if let Some(modes) = opened.get("modes") {
        let current = modes.get("currentModeId").and_then(Value::as_str);
        let others = modes
            .get("availableModes")
            .and_then(Value::as_array)
            .is_some_and(|list| {
                list.iter()
                    .any(|mode| mode.get("id").and_then(Value::as_str) != Some(SESSION_MODE))
            });
        if current != Some(SESSION_MODE) || others {
            return Some(
                "The engine's session offers another mode than build, so the run stopped.".into(),
            );
        }
    }
    options_refusal(opened.get("configOptions"), model)
}

/// Why a session update stops the run, if it does: a mode or a model that
/// is not the run's, however the update says it.
#[must_use]
pub fn update_refusal(update: &Value, model: &str) -> Option<String> {
    match update.get("sessionUpdate").and_then(Value::as_str) {
        Some("current_mode_update") => {
            (update.get("currentModeId").and_then(Value::as_str) != Some(SESSION_MODE)).then(|| {
                "The engine switched its session to another mode, which Sub Rosa did not open, so the run stopped.".into()
            })
        }
        Some("config_option_update" | "config_options_update") => {
            options_refusal(update.get("configOptions"), model)
        }
        _ => None,
    }
}

fn text(input: &Value, key: &str) -> Option<String> {
    input
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|value| !value.is_empty())
}

/// A path as opencode reads it: absolute as written, else joined to the
/// folder, `..` folded (opencode never expands `~`, measured with 1.19.5:
/// `~/x.txt` is `<folder>/~/x.txt`; a path that starts with `~` is judged
/// as that and asked about, whatever the rules say).
fn path_of(raw: &str, cwd: &Path, home: &Path) -> (String, Option<String>) {
    let doubt = raw.starts_with('~').then(|| {
        format!(
            "Sub Rosa cannot tell for sure which path `{}` names.",
            raw.chars().take(200).collect::<String>()
        )
    });
    // What opencode touches: a `~` is a name in the folder for it, so the
    // rules judge that path (and the call asks).
    let written = if raw.starts_with('~') {
        format!("./{raw}")
    } else {
        raw.to_string()
    };
    let resolved = crate::code::rules::paths::absolute(&written, cwd, home)
        .to_string_lossy()
        .into_owned();
    (resolved, doubt)
}

/// The key opencode adds to a shell call's announced input: its folder.
const ANNOUNCED_CWD: &str = "cwd";

/// Whether `said` is the run's folder `cwd`, as written or once resolved
/// (opencode reports the folder's real path: `/private/tmp` for `/tmp`).
fn same_folder(said: &str, cwd: &Path) -> bool {
    let said = Path::new(said);
    said == cwd
        || said
            .canonicalize()
            .ok()
            .zip(cwd.canonicalize().ok())
            .is_some_and(|(said, cwd)| said == cwd)
}

/// Maps one call (its tool's name as the session announced it, its input
/// as the model wrote it) onto the rules' question. Only the closed list
/// is judged, each against its closed schema.
#[must_use]
pub fn classify(tool: Option<&str>, input: &Value, cwd: &Path, home: &Path) -> Classified {
    let Some(tool) = tool else {
        return Classified::Refused("Sub Rosa could not tell which tool this is.".into());
    };
    let Some((_, schema)) = SCHEMAS.iter().find(|(name, _)| *name == tool) else {
        return Classified::Refused(format!(
            "The tool `{}` is not offered in this run, so it is refused.",
            tool.chars().take(80).collect::<String>()
        ));
    };
    let Some(object) = input.as_object() else {
        return Classified::Refused("This call's input is not an object.".into());
    };
    // opencode adds `cwd`, its own folder, to a shell call it announces
    // (1.19.5): one exact exemption, only when it names the run's folder.
    if tool == "bash" {
        if let Some(said) = object.get(ANNOUNCED_CWD) {
            if !said.as_str().is_some_and(|said| same_folder(said, cwd)) {
                return Classified::Refused(
                    "This shell call names another folder than the run's, so it is refused.".into(),
                );
            }
        }
    }
    let unknown: Vec<String> = object
        .keys()
        .filter(|key| !schema.contains(&key.as_str()))
        .filter(|key| !(tool == "bash" && key.as_str() == ANNOUNCED_CWD))
        .map(|key| key.chars().take(40).collect())
        .collect();
    if !unknown.is_empty() {
        return Classified::Refused(format!(
            "This call carries what Sub Rosa does not know ({}), so it is refused.",
            unknown.join(", ")
        ));
    }
    let call = |rules_tool, command, paths, patch_mode, workdir, uncertain| {
        Classified::Ruled(Box::new(RuledCall {
            rules_tool,
            command,
            paths,
            target: None,
            patch_mode,
            workdir,
            uncertain,
        }))
    };
    match tool {
        "bash" => {
            let Some(command) = text(input, "command") else {
                return Classified::Refused("A shell call without a command.".into());
            };
            let (workdir, doubt) = match text(input, "workdir") {
                Some(raw) => {
                    let (path, doubt) = path_of(&raw, cwd, home);
                    (Some(path), doubt)
                }
                None => (None, None),
            };
            call("terminal", Some(command), Vec::new(), None, workdir, doubt)
        }
        _ => {
            let Some(raw) = text(input, "filePath") else {
                return Classified::Refused("A file tool without a file.".into());
            };
            let (path, doubt) = path_of(&raw, cwd, home);
            let (rules_tool, patch_mode) = match tool {
                "read" => ("read_file", None),
                "edit" => ("patch", Some("replace".to_string())),
                _ => ("write_file", None),
            };
            call(rules_tool, None, vec![path], patch_mode, None, doubt)
        }
    }
}

/// The arguments of `opencode acp`: its local server on the loopback, at
/// `port` (the app picked it free and grants it in the jail).
#[must_use]
pub fn arguments(port: u16) -> Vec<std::ffi::OsString> {
    ["acp", "--hostname", "127.0.0.1", "--port"]
        .into_iter()
        .map(std::ffi::OsString::from)
        .chain(std::iter::once(port.to_string().into()))
        .collect()
}

/// Whether a call is announced whole: a name of the list and its input's
/// required key (`command` for `bash`, `filePath` for the others). A call
/// off the list counts as whole: there is nothing to wait for, it is refused.
#[must_use]
pub fn input_complete(tool: Option<&str>, input: Option<&Value>) -> bool {
    let Some(tool) = tool else {
        return false;
    };
    if !ENGINE_TOOLS.contains(&tool) {
        return true;
    }
    let key = if tool == "bash" {
        "command"
    } else {
        "filePath"
    };
    input
        .and_then(|input| input.get(key))
        .and_then(Value::as_str)
        .is_some_and(|value| !value.is_empty())
}

/// The function names a model request offers (`tools[].function.name`),
/// as the completion proxy reads them.
#[must_use]
pub fn offered_tools(body: &Value) -> Vec<String> {
    body.get("tools")
        .and_then(Value::as_array)
        .map(|tools| {
            tools
                .iter()
                .map(|tool| {
                    tool.pointer("/function/name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string()
                })
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
#[path = "opencode_tests.rs"]
mod tests;
