//! The built-in MCP servers' entries in `config.yaml`, and the agent
//! browser's relay (ADR-0094). Moved out of `hermes_bridge.rs` so the file
//! the ratchet holds does not grow with each new server.

use std::path::{Path, PathBuf};

use super::{
    write_json_response, yaml_string, JUNE_CONTEXT_MCP_SERVER_NAME, JUNE_MEDIA_MCP_SERVER_NAME,
    JUNE_STUDIO_MCP_SERVER_NAME, JUNE_WEB_MCP_SERVER_NAME,
};

const JUNE_BROWSER_MCP_SERVER_NAME: &str = "june_browser";
/// Health and finances (ADR-0099): the context script again, scoped to the
/// three read-only tools, so a run's tools can name it apart from the notes.
const PERSONAL_DATA_MCP_SERVER_NAME: &str = "june_personal";

/// Every built-in server a routine without its own tools may use: all of
/// them but the personal data. Naming them turns the cron platform's MCP
/// servers into an allowlist (Hermes's `_get_platform_tools`); without a
/// name it would take every enabled server, the personal data included.
const CRON_MCP_SERVERS: &[&str] = &[
    JUNE_CONTEXT_MCP_SERVER_NAME,
    JUNE_WEB_MCP_SERVER_NAME,
    JUNE_MEDIA_MCP_SERVER_NAME,
    JUNE_STUDIO_MCP_SERVER_NAME,
    JUNE_BROWSER_MCP_SERVER_NAME,
    crate::connectors::hermes::SERVER,
];

/// Whether `name` is one of the servers the app writes into every
/// `config.yaml` (a person's own servers are kept apart, ADR-0140).
pub(super) fn is_builtin_server(name: &str) -> bool {
    name == PERSONAL_DATA_MCP_SERVER_NAME || CRON_MCP_SERVERS.contains(&name)
}

/// The `config.yaml` line [`cron_toolsets`] writes, for the bridge's tests.
#[cfg(test)]
pub(super) fn cron_entry(sandboxed: &[&str]) -> String {
    format!("cron: [{}]", cron_toolsets(sandboxed))
}

/// `platform_toolsets.cron`: the sandboxed toolsets, then the servers.
pub(super) fn cron_toolsets(sandboxed: &[&str]) -> String {
    sandboxed
        .iter()
        .chain(CRON_MCP_SERVERS)
        .copied()
        .collect::<Vec<_>>()
        .join(", ")
}
/// The `agent:` line that switches the runtime's own `browser` toolset off
/// (ADR-0094, addendum 2026-10-10). The runtime's browser tools start a
/// browser of their own, which fails inside the app's jail, and the agent
/// tried them first before reaching `june_browser`, the person's browser the
/// app drives with consent. `agent.disabled_toolsets` is the runtime's last
/// word on a platform's toolsets (`_get_platform_tools`), so the model is
/// never offered them. `web_search` stays: the `web` toolset carries it too.
pub(super) const RUNTIME_DISABLED_TOOLSETS: &str = "  disabled_toolsets: [browser]\n";

const JUNE_BROWSER_MCP_SCRIPT_NAME: &str = "june_browser_mcp.py";
pub(super) const JUNE_BROWSER_MCP_SCRIPT: &str = include_str!("../hermes/june_browser_mcp.py");

#[derive(Debug, Clone)]
pub(super) struct JuneContextMcpConfig {
    pub(super) command: String,
    pub(super) script_path: PathBuf,
    pub(super) database_path: PathBuf,
    /// Snapshot of the user's memory master toggle at spawn time: when off,
    /// the MCP is launched with `--memory=off` so the recall tool is not even
    /// advertised to the agent.
    pub(super) memory_enabled: bool,
    /// The provider-proxy coordinates file. The calendar is local data like
    /// the notes, but it lives in EventKit rather than SQLite, so that one
    /// tool round-trips through the app instead of reading the database.
    pub(super) coordinates_path: PathBuf,
    /// Lot C4.1b: in the jail, the server is reached through the app's
    /// loopback relay (`context_relay`), which runs it outside the jail;
    /// `None` runs it as a child of the runtime (no jail).
    pub(super) relay: Option<super::context_relay::Entry>,
}

#[derive(Debug, Clone)]
pub(super) struct JuneWebMcpConfig {
    pub(super) command: String,
    pub(super) script_path: PathBuf,
    /// Path to the proxy-coordinates JSON the script re-reads per tool call
    /// (see [`JUNE_WEB_MCP_COORDS_NAME`]).
    pub(super) coordinates_path: PathBuf,
}

/// The media MCP shares the provider proxy and its coordinates file with the
/// web MCP; only the script differs.
#[derive(Debug, Clone)]
pub(super) struct JuneMediaMcpConfig {
    pub(super) command: String,
    pub(super) script_path: PathBuf,
    pub(super) coordinates_path: PathBuf,
}

pub(super) struct JuneStudioMcpConfig {
    pub(super) command: String,
    pub(super) script_path: PathBuf,
    pub(super) coordinates_path: PathBuf,
}

/// Renders the `mcp_servers:` block listing every built-in MCP server June
/// registers. All entries live under one key so Hermes deep-merges a single
/// map; an empty map is emitted when none is configured.
pub(super) fn render_mcp_servers_config(
    context: Option<&JuneContextMcpConfig>,
    web: Option<&JuneWebMcpConfig>,
    media: Option<&JuneMediaMcpConfig>,
    studio: Option<&JuneStudioMcpConfig>,
) -> String {
    let mut entries = String::new();
    if let Some(config) = context {
        entries.push_str(&render_context_mcp_entry(config));
        entries.push_str(&render_personal_data_mcp_entry(config));
    }
    if let Some(config) = web {
        entries.push_str(&render_web_mcp_entry(config));
    }
    if let Some(config) = media {
        entries.push_str(&render_media_mcp_entry(config));
    }
    if let Some(config) = studio {
        entries.push_str(&render_studio_mcp_entry(config));
        // The browser rides the studio server's interpreter and coordinates
        // file; only its script differs (ADR-0094).
        entries.push_str(&render_browser_mcp_entry(config));
        // Connectors ride the same interpreter and coordinates file
        // (ADR-0092 addendum).
        entries.push_str(&super::connectors_mcp::entry(config));
        // The code tools ride the same interpreter; their script sits beside
        // the studio's (`write_studio_side_scripts`), and their access comes
        // from the runtime's own ticket, not from the coordinates file.
        entries.push_str(&crate::code::structure::mcp::entry(
            &config.command,
            &beside(
                &config.script_path,
                crate::code::structure::mcp::SCRIPT_NAME,
            ),
        ));
        // A Code mode run's checks (C1.5): the same interpreter, a script
        // beside the studio's, no coordinates (the runtime's plugin hands
        // it what it runs).
        entries.push_str(&crate::code::checks::mcp::entry(
            &config.command,
            &beside(&config.script_path, crate::code::checks::mcp::SCRIPT_NAME),
        ));
    }
    if entries.is_empty() {
        return "mcp_servers: {}\n".to_string();
    }
    format!("mcp_servers:\n{entries}")
}

pub(super) fn render_context_mcp_entry(config: &JuneContextMcpConfig) -> String {
    if let Some(relay) = &config.relay {
        return render_relayed_context_entry(config, relay);
    }
    let memory_arg = crate::memory::past_chats::context_mcp_args(config.memory_enabled);
    format!(
        r#"  {server_name}:
    enabled: true
    command: {command}
    args:
      - {script_path}
      - {database_path}
{memory_arg}      - {proxy_arg}
    env:
      PYTHONUNBUFFERED: "1"
    timeout: 30
    connect_timeout: 10
"#,
        server_name = JUNE_CONTEXT_MCP_SERVER_NAME,
        command = yaml_string(&config.command),
        script_path = yaml_string(&config.script_path.to_string_lossy()),
        database_path = yaml_string(&config.database_path.to_string_lossy()),
        proxy_arg = yaml_string(&format!(
            "--proxy={}",
            config.coordinates_path.to_string_lossy()
        )),
    )
}

/// The context server through the app's relay (lot C4.1b): the jail runs
/// only the relay's script, which names the server; what runs for it, the
/// database included, is the app's to decide (`context_relay`).
pub(super) fn render_relayed_context_entry(
    config: &JuneContextMcpConfig,
    relay: &super::context_relay::Entry,
) -> String {
    format!(
        r#"  {server_name}:
    enabled: true
    command: {command}
    args:
      - {script_path}
      - "{port}"
      - {server_name}
    env:
      PYTHONUNBUFFERED: "1"
      {token_env}: {token}
    timeout: 30
    connect_timeout: 10
"#,
        server_name = JUNE_CONTEXT_MCP_SERVER_NAME,
        command = yaml_string(&config.command),
        script_path = yaml_string(&relay.script.to_string_lossy()),
        port = relay.port,
        token_env = super::context_relay::TOKEN_ENV,
        token = yaml_string(&relay.token),
    )
}

/// The context script, serving only the health and finance tools. It needs
/// the proxy, which answers them, and nothing of the memory switches.
fn render_personal_data_mcp_entry(config: &JuneContextMcpConfig) -> String {
    format!(
        r#"  {server_name}:
    enabled: true
    command: {command}
    args:
      - {script_path}
      - {database_path}
      - "--scope=personal-data"
      - {proxy_arg}
    env:
      PYTHONUNBUFFERED: "1"
    timeout: 30
    connect_timeout: 10
"#,
        server_name = PERSONAL_DATA_MCP_SERVER_NAME,
        command = yaml_string(&config.command),
        script_path = yaml_string(&config.script_path.to_string_lossy()),
        database_path = yaml_string(&config.database_path.to_string_lossy()),
        proxy_arg = yaml_string(&format!(
            "--proxy={}",
            config.coordinates_path.to_string_lossy()
        )),
    )
}

/// The web MCP gets the path to the proxy-coordinates file as its argument,
/// not the proxy URL/token themselves: the script re-reads that file on every
/// tool call, so a server hosted by the long-lived Hermes gateway keeps
/// working after the app relaunches on a new ephemeral proxy port. The token
/// lives in the (0600) coordinates file rather than argv or env.
fn render_web_mcp_entry(config: &JuneWebMcpConfig) -> String {
    format!(
        r#"  {server_name}:
    enabled: true
    command: {command}
    args:
      - {script_path}
      - {coordinates_path}
    env:
      PYTHONUNBUFFERED: "1"
    timeout: 30
    connect_timeout: 10
"#,
        server_name = JUNE_WEB_MCP_SERVER_NAME,
        command = yaml_string(&config.command),
        script_path = yaml_string(&config.script_path.to_string_lossy()),
        coordinates_path = yaml_string(&config.coordinates_path.to_string_lossy()),
    )
}

/// Same coordinates-file contract as the web MCP. The timeout is much higher
/// than the web tools': a synchronous image generation legitimately runs up
/// to the backend's ~60 s edge cap (plus the queue fallback), and completing
/// a video/music job downloads the file before returning.
/// Same coordinates-file contract again. The studio surface is typed actions
/// against the app's own commands, so 300 seconds is generous: the slowest of
/// them starts a background reading and returns immediately.
fn render_studio_mcp_entry(config: &JuneStudioMcpConfig) -> String {
    format!(
        r#"  {server_name}:
    enabled: true
    command: {command}
    args:
      - {script_path}
      - {coordinates_path}
    env:
      PYTHONUNBUFFERED: "1"
    timeout: 300
    connect_timeout: 10
"#,
        server_name = JUNE_STUDIO_MCP_SERVER_NAME,
        command = yaml_string(&config.command),
        script_path = yaml_string(&config.script_path.to_string_lossy()),
        coordinates_path = yaml_string(&config.coordinates_path.to_string_lossy()),
    )
}

fn render_media_mcp_entry(config: &JuneMediaMcpConfig) -> String {
    format!(
        r#"  {server_name}:
    enabled: true
    command: {command}
    args:
      - {script_path}
      - {coordinates_path}
    env:
      PYTHONUNBUFFERED: "1"
    timeout: 300
    connect_timeout: 10
"#,
        server_name = JUNE_MEDIA_MCP_SERVER_NAME,
        command = yaml_string(&config.command),
        script_path = yaml_string(&config.script_path.to_string_lossy()),
        coordinates_path = yaml_string(&config.coordinates_path.to_string_lossy()),
    )
}

/// Writes the scripts that ride the studio server's directory and
/// interpreter: the browser relay, the code tools' server (lot C1.5,
/// structural) and the code checks server (lot C1.5, `run_checks`).
pub(super) fn write_studio_side_scripts(mcp_dir: &Path) -> std::io::Result<()> {
    std::fs::write(
        mcp_dir.join(JUNE_BROWSER_MCP_SCRIPT_NAME),
        JUNE_BROWSER_MCP_SCRIPT,
    )?;
    crate::code::structure::mcp::write_script(mcp_dir)?;
    crate::code::checks::mcp::install(mcp_dir).map(|_| ())
}

/// `name` in the directory of `script`.
fn beside(script: &Path, name: &str) -> PathBuf {
    script
        .parent()
        .map(|dir| dir.join(name))
        .unwrap_or_else(|| PathBuf::from(name))
}

/// The browser's timeout covers a consent card the person may take minutes
/// to answer, on top of the page itself.
fn render_browser_mcp_entry(studio: &JuneStudioMcpConfig) -> String {
    let script_path = beside(&studio.script_path, JUNE_BROWSER_MCP_SCRIPT_NAME);
    format!(
        r#"  {server_name}:
    enabled: true
    command: {command}
    args:
      - {script_path}
      - {coordinates_path}
    env:
      PYTHONUNBUFFERED: "1"
    timeout: 300
    connect_timeout: 10
"#,
        server_name = JUNE_BROWSER_MCP_SERVER_NAME,
        command = yaml_string(&studio.command),
        script_path = yaml_string(&script_path.to_string_lossy()),
        coordinates_path = yaml_string(&studio.coordinates_path.to_string_lossy()),
    )
}

/// `/v1/browser/request`: one named browser action, run by the app.
pub(super) async fn forward_browser_request(
    app: &tauri::AppHandle,
    stream: &mut tokio::net::TcpStream,
    request_body: &[u8],
) -> std::io::Result<()> {
    let payload = serde_json::from_slice::<serde_json::Value>(request_body).unwrap_or_default();
    let action = payload
        .get("action")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string();
    let params = payload
        .get("params")
        .cloned()
        .unwrap_or_else(|| serde_json::json!({}));
    match crate::agent_browser::dispatch(app.clone(), &action, params).await {
        Ok(value) => write_json_response(stream, 200, value).await,
        Err(error) => {
            write_json_response(
                stream,
                400,
                serde_json::json!({ "error": { "code": error.code, "message": error.message } }),
            )
            .await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_browser_server_is_registered_beside_the_studio_one() {
        let studio = JuneStudioMcpConfig {
            command: "/venv/bin/python".to_string(),
            script_path: PathBuf::from("/data/hermes-mcp/june_studio_mcp.py"),
            coordinates_path: PathBuf::from("/data/hermes-mcp/coords.json"),
        };
        let block = render_mcp_servers_config(None, None, None, Some(&studio));
        assert!(block.contains("  june_browser:\n"));
        assert!(block.contains("/data/hermes-mcp/june_browser_mcp.py"));
        assert!(block.contains("/data/hermes-mcp/coords.json"));
        // The code tools beside it, their ticket taken from the runtime's
        // own environment.
        let parsed: serde_json::Value = serde_yaml::from_str(&block).unwrap();
        let code = &parsed["mcp_servers"]["subrosa_code"];
        assert_eq!(
            code["args"],
            serde_json::json!(["/data/hermes-mcp/subrosa_code_mcp.py"])
        );
        assert_eq!(
            code["env"]["SUBROSA_CODE_MCP_TICKET"],
            "${SUBROSA_CODE_MCP_TICKET}"
        );
    }

    #[test]
    fn the_personal_data_is_a_server_of_its_own_that_routines_leave_out() {
        let context = JuneContextMcpConfig {
            command: "/venv/bin/python".to_string(),
            script_path: PathBuf::from("/data/hermes-mcp/june_context_mcp.py"),
            database_path: PathBuf::from("/data/notes.sqlite3"),
            memory_enabled: true,
            coordinates_path: PathBuf::from("/data/hermes-mcp/coords.json"),
            relay: None,
        };
        let studio = JuneStudioMcpConfig {
            command: "/venv/bin/python".to_string(),
            script_path: PathBuf::from("/data/hermes-mcp/june_studio_mcp.py"),
            coordinates_path: PathBuf::from("/data/hermes-mcp/coords.json"),
        };
        let web = JuneWebMcpConfig {
            command: "/venv/bin/python".to_string(),
            script_path: PathBuf::from("/data/hermes-mcp/june_web_mcp.py"),
            coordinates_path: PathBuf::from("/data/hermes-mcp/coords.json"),
        };
        let media = JuneMediaMcpConfig {
            command: "/venv/bin/python".to_string(),
            script_path: PathBuf::from("/data/hermes-mcp/june_media_mcp.py"),
            coordinates_path: PathBuf::from("/data/hermes-mcp/coords.json"),
        };
        let block =
            render_mcp_servers_config(Some(&context), Some(&web), Some(&media), Some(&studio));
        let parsed: serde_json::Value = serde_yaml::from_str(&block).unwrap();
        let servers = parsed["mcp_servers"].as_object().unwrap();
        assert_eq!(
            servers["june_personal"]["args"],
            serde_json::json!([
                "/data/hermes-mcp/june_context_mcp.py",
                "/data/notes.sqlite3",
                "--scope=personal-data",
                "--proxy=/data/hermes-mcp/coords.json"
            ])
        );
        // The context server itself is never scoped to the personal data.
        assert!(!servers["june_context"]["args"]
            .to_string()
            .contains("--scope"));
        // The toolset a run's "personal data" group names.
        assert_eq!(
            crate::assignments::prompt::PERSONAL_DATA_TOOLSET,
            format!("mcp-{PERSONAL_DATA_MCP_SERVER_NAME}")
        );

        // A routine keeps every built-in server but this one and the code
        // A routine keeps every built-in server but this one and the two
        // code servers (a routine has no working folder and is never a Code
        // mode run, where alone they work), so a server added later cannot
        // drop out of routines unnoticed.
        let cron = cron_toolsets(&["web", "todo"]);
        assert!(cron.starts_with("web, todo, "));
        let listed: Vec<&str> = cron.split(", ").collect();
        for name in servers.keys() {
            assert_eq!(
                listed.contains(&name.as_str()),
                name != PERSONAL_DATA_MCP_SERVER_NAME
                    && name != crate::code::checks::mcp::SERVER
                    && name != crate::code::structure::mcp::SERVER_NAME,
                "{name} in the routines' servers"
            );
        }
    }

    #[test]
    fn the_relay_names_every_action_the_app_dispatches() {
        for action in [
            "open_url",
            "snapshot",
            "click",
            "type",
            "select",
            "scroll",
            "back",
            "wait_for",
            "extract_text",
            "screenshot",
            "close",
        ] {
            assert!(
                JUNE_BROWSER_MCP_SCRIPT.contains(&format!("\"{action}\"")),
                "{action} is not relayed"
            );
        }
        // The relay never handles a page itself.
        assert!(!JUNE_BROWSER_MCP_SCRIPT.contains("remote-debugging"));
    }
}
