//! What of a request is relayed (ADR-0128, second addendum): a closed list.
//! Pure, so every rule is a test.
//!
//! The rule the list keeps: nothing the operator bills outside the tokens
//! it reports may pass, so the request's ceiling is a real maximum. A field
//! off the list (`venice_parameters` and its paid web search, scraping and
//! X search; `mcp_servers`; `container`; `service_tier`; anything new) is
//! REMOVED, by name, and the removal is logged: an engine update that adds
//! a harmless field keeps working, and nothing paid slips through. A tool
//! the operator runs itself (a `type` other than `custom`: web search, web
//! fetch, code execution) is removed the same way. A document or an image
//! read from an address or a stored file is REFUSED rather than removed:
//! removing it would change what the person asked, and its tokens cannot be
//! bounded from the request's bytes.

/// The request fields relayed, Anthropic's own, as Claude Code sends them.
pub const FIELDS: &[&str] = &[
    "model",
    "messages",
    "system",
    "max_tokens",
    "stream",
    "temperature",
    "top_p",
    "top_k",
    "stop_sequences",
    "tools",
    "tool_choice",
    "metadata",
    "thinking",
];

/// The `anthropic-beta` flags relayed. Any other is dropped: a flag can
/// switch on a priced feature (`context-1m-*` doubles the input price past
/// 200 000 tokens; the server tools have their own).
pub const BETAS: &[&str] = &[
    "claude-code-20250219",
    "interleaved-thinking-2025-05-14",
    "fine-grained-tool-streaming-2025-05-14",
    "prompt-caching-2024-07-31",
    "token-efficient-tools-2025-02-19",
];

/// A request, as it will be relayed.
#[derive(Debug)]
pub struct Filtered {
    /// The body sent upstream.
    pub body: Vec<u8>,
    pub model: String,
    pub max_tokens: u64,
    /// A `cache_control` asks for the one-hour cache, whose writes cost
    /// twice the input price.
    pub long_cache: bool,
    /// The fields and tools removed, by name (never their values).
    pub removed: Vec<String>,
}

/// Why a request is refused as written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rejection {
    NotJson,
    NoModel,
    NoMaxTokens,
    /// A document or image read from an address or a stored file.
    ExternalSource,
}

/// The request reduced to the closed list, or why it cannot be relayed.
pub fn filter(raw: &[u8]) -> Result<Filtered, Rejection> {
    let value: serde_json::Value = serde_json::from_slice(raw).map_err(|_| Rejection::NotJson)?;
    let serde_json::Value::Object(fields) = value else {
        return Err(Rejection::NotJson);
    };
    let model = fields
        .get("model")
        .and_then(serde_json::Value::as_str)
        .filter(|model| !model.is_empty())
        .ok_or(Rejection::NoModel)?
        .to_string();
    let max_tokens = fields
        .get("max_tokens")
        .and_then(serde_json::Value::as_u64)
        .filter(|max| *max > 0)
        .ok_or(Rejection::NoMaxTokens)?;
    let mut removed = Vec::new();
    let mut kept = serde_json::Map::new();
    for (name, value) in fields {
        if FIELDS.contains(&name.as_str()) {
            kept.insert(name, value);
        } else {
            removed.push(name);
        }
    }
    if let Some(serde_json::Value::Array(tools)) = kept.get_mut("tools") {
        tools.retain(|tool| {
            let kind = tool.get("type").and_then(serde_json::Value::as_str);
            let client = matches!(kind, None | Some("custom"));
            if !client {
                removed.push(format!("tools[{}]", kind.unwrap_or("?")));
            }
            client
        });
    }
    for part in ["messages", "system"] {
        if kept.get(part).is_some_and(reads_elsewhere) {
            return Err(Rejection::ExternalSource);
        }
    }
    let long_cache = kept.values().any(asks_long_cache);
    let body =
        serde_json::to_vec(&serde_json::Value::Object(kept)).map_err(|_| Rejection::NotJson)?;
    Ok(Filtered {
        body,
        model,
        max_tokens,
        long_cache,
        removed,
    })
}

/// Whether some content block reads its data from an address or a stored
/// file (`source.type` `url` or `file`).
fn reads_elsewhere(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Object(object) => {
            let external = object
                .get("source")
                .and_then(|source| source.get("type"))
                .and_then(serde_json::Value::as_str)
                .is_some_and(|kind| kind != "base64" && kind != "text" && kind != "content");
            external || object.values().any(reads_elsewhere)
        }
        serde_json::Value::Array(items) => items.iter().any(reads_elsewhere),
        _ => false,
    }
}

/// Whether some `cache_control` asks for a time to live other than the
/// default five minutes.
fn asks_long_cache(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Object(object) => {
            let long = object
                .get("cache_control")
                .and_then(|control| control.get("ttl"))
                .is_some_and(|ttl| ttl.as_str() != Some("5m"));
            long || object.values().any(asks_long_cache)
        }
        serde_json::Value::Array(items) => items.iter().any(asks_long_cache),
        _ => false,
    }
}

/// The `anthropic-beta` header reduced to the flags relayed, and the flags
/// dropped.
#[must_use]
pub fn betas(header: Option<&str>) -> (Option<String>, Vec<String>) {
    let mut kept = Vec::new();
    let mut dropped = Vec::new();
    for flag in header
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|flag| !flag.is_empty())
    {
        if BETAS.contains(&flag) {
            kept.push(flag);
        } else {
            dropped.push(
                flag.chars()
                    .filter(char::is_ascii_graphic)
                    .take(64)
                    .collect(),
            );
        }
    }
    ((!kept.is_empty()).then(|| kept.join(",")), dropped)
}
