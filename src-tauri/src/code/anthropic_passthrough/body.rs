//! What of a request is relayed (ADR-0128, second addendum): a closed list.
//! Pure, so every rule is a test.
//!
//! The rule the list keeps: nothing the operator bills outside the tokens
//! it reports may pass, so the request's ceiling is meant to be a maximum. A field
//! off the list (`venice_parameters` and its paid web search, scraping and
//! X search; `mcp_servers`; `container`; `service_tier`; anything new) is
//! REMOVED, by name, and the removal is logged: an engine update that adds
//! a harmless field keeps working, and nothing paid slips through. A tool
//! the operator runs itself (a `type` other than `custom`: web search, web
//! fetch, code execution) is removed the same way. A document or an image
//! read from an address or a stored file is REFUSED rather than removed:
//! removing it would change what the person asked, and its tokens cannot be
//! bounded from the request's bytes.
//!
//! An image carried in the request costs tokens its bytes do not say (a
//! 4 000 by 4 000 PNG of a few kilobytes): it is counted at its worst case
//! ([`IMAGE_TOKENS_FLOOR`] or more), its dimensions read from the file
//! itself, and the request's token bound takes the larger of that and its
//! bytes. An image whose dimensions cannot be read is refused. A PDF is
//! refused, whatever its source or its declared type: its pages cannot be
//! counted safely (compressed object streams, escaped names) and a page's
//! text has no bound. A document in text is counted at its bytes.

use base64::Engine as _;

/// Pixels per token of an image: Anthropic's formula, "tokens = (width px
/// × height px) / 750" (Claude docs, Vision, "Calculate image costs"),
/// taken on the image as sent, before any resizing a model may do.
pub const IMAGE_PIXELS_PER_TOKEN: u64 = 750;
/// The least an image is counted: Anthropic's largest image after its own
/// resizing, "about 1,600 tokens" (same page).
pub const IMAGE_TOKENS_FLOOR: u64 = 1_600;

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
    /// The most input tokens the body can make: its bytes, each image and
    /// image counted at the larger of its bytes and its worst case.
    pub input_bound: u64,
    /// A `cache_control` asks for the one-hour cache, whose writes cost
    /// twice the input price.
    pub long_cache: bool,
    /// The fields and tools removed, by name (never their values).
    pub removed: Vec<String>,
    /// The names of the tools the request offers the model (lot C4.3: a
    /// run with a closed list of tools refuses any other).
    pub tool_names: Vec<String>,
}

/// Why a request is refused as written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rejection {
    NotJson,
    NoModel,
    NoMaxTokens,
    /// A document or image read from an address or a stored file.
    ExternalSource,
    /// An image whose dimensions cannot be read, or a document of a kind
    /// other than text.
    UnreadableMedia,
    /// A content block of a type off the list, or a part of the request
    /// that is not the shape it must be.
    UnknownBlock,
    /// A PDF, which the passthrough never relays.
    Pdf,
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
    // Every level below closed too: a known key at the top could carry
    // anything otherwise.
    close_schema(&mut kept, &mut removed)?;
    for part in ["messages", "system"] {
        if kept.get(part).is_some_and(reads_elsewhere) {
            return Err(Rejection::ExternalSource);
        }
    }
    let mut media = Media::default();
    for part in ["messages", "system"] {
        if let Some(value) = kept.get(part) {
            media.count(value)?;
        }
    }
    let long_cache = kept.values().any(asks_long_cache);
    // A tool's name, or `?` for one without a readable name: a closed list
    // of tools never matches it.
    let tool_names = match kept.get("tools") {
        Some(serde_json::Value::Array(tools)) => tools
            .iter()
            .map(|tool| {
                tool.get("name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("?")
                    .to_string()
            })
            .collect(),
        _ => Vec::new(),
    };
    let body =
        serde_json::to_vec(&serde_json::Value::Object(kept)).map_err(|_| Rejection::NotJson)?;
    let bytes = u64::try_from(body.len()).unwrap_or(u64::MAX);
    let input_bound = bytes
        .saturating_sub(media.bytes)
        .saturating_add(media.bound);
    Ok(Filtered {
        body,
        model,
        max_tokens,
        input_bound,
        long_cache,
        removed,
        tool_names,
    })
}

/// The keys each part of a request may carry, below the top level. A key
/// off its list is removed (logged by its path, never its value); a content
/// block of a type off the list refuses the request: a block another API
/// reads from an address (`image_url`, `video_url`, `input_audio`) could be
/// billed outside the tokens it shows.
const MESSAGE_KEYS: &[&str] = &["role", "content"];
const CACHE_CONTROL_KEYS: &[&str] = &["type", "ttl"];
const METADATA_KEYS: &[&str] = &["user_id"];
const THINKING_KEYS: &[&str] = &["type", "budget_tokens"];
const TOOL_CHOICE_KEYS: &[&str] = &["type", "name", "disable_parallel_tool_use"];
/// A client tool; `input_schema` is a schema the model reads, kept whole.
const TOOL_KEYS: &[&str] = &[
    "type",
    "name",
    "description",
    "input_schema",
    "cache_control",
];
const SOURCE_KEYS: &[&str] = &["type", "media_type", "data", "content"];

/// The keys of each content block type relayed. `tool_use.input` is the
/// model's own arguments, kept whole; `tool_result.content` and a
/// `content` source hold blocks, closed in turn.
fn block_keys(kind: &str) -> Option<&'static [&'static str]> {
    Some(match kind {
        "text" => &["type", "text", "cache_control", "citations"],
        "image" => &["type", "source", "cache_control"],
        "document" => &[
            "type",
            "source",
            "title",
            "context",
            "citations",
            "cache_control",
        ],
        "tool_use" => &["type", "id", "name", "input", "cache_control"],
        "tool_result" => &[
            "type",
            "tool_use_id",
            "content",
            "is_error",
            "cache_control",
        ],
        "thinking" => &["type", "thinking", "signature"],
        "redacted_thinking" => &["type", "data"],
        _ => return None,
    })
}

/// Keeps the keys of `object` on `allowed`, recording the others under
/// `path`.
fn keep_keys(
    object: &mut serde_json::Map<String, serde_json::Value>,
    allowed: &[&str],
    path: &str,
    removed: &mut Vec<String>,
) {
    object.retain(|key, _| {
        let kept = allowed.contains(&key.as_str());
        if !kept {
            removed.push(format!("{path}.{key}"));
        }
        kept
    });
}

/// The whole request below its top level, closed: every object reduced to
/// its keys, every content block of a known type.
fn close_schema(
    kept: &mut serde_json::Map<String, serde_json::Value>,
    removed: &mut Vec<String>,
) -> Result<(), Rejection> {
    let objects: [(&str, &[&str]); 3] = [
        ("metadata", METADATA_KEYS),
        ("thinking", THINKING_KEYS),
        ("tool_choice", TOOL_CHOICE_KEYS),
    ];
    for (name, allowed) in objects {
        match kept.get_mut(name) {
            None => {}
            Some(serde_json::Value::Object(object)) => keep_keys(object, allowed, name, removed),
            Some(_) => return Err(Rejection::UnknownBlock),
        }
    }
    if let Some(tools) = kept.get_mut("tools") {
        let serde_json::Value::Array(tools) = tools else {
            return Err(Rejection::UnknownBlock);
        };
        for tool in tools.iter_mut() {
            let serde_json::Value::Object(tool) = tool else {
                return Err(Rejection::UnknownBlock);
            };
            keep_keys(tool, TOOL_KEYS, "tools[]", removed);
            close_cache_control(tool, removed);
        }
    }
    if let Some(system) = kept.get_mut("system") {
        close_content(system, "system", removed)?;
    }
    if let Some(messages) = kept.get_mut("messages") {
        let serde_json::Value::Array(messages) = messages else {
            return Err(Rejection::UnknownBlock);
        };
        for message in messages.iter_mut() {
            let serde_json::Value::Object(message) = message else {
                return Err(Rejection::UnknownBlock);
            };
            keep_keys(message, MESSAGE_KEYS, "messages[]", removed);
            if let Some(content) = message.get_mut("content") {
                close_content(content, "messages[].content", removed)?;
            }
        }
    }
    Ok(())
}

/// A content: a string, or a list of blocks of known types.
fn close_content(
    content: &mut serde_json::Value,
    path: &str,
    removed: &mut Vec<String>,
) -> Result<(), Rejection> {
    match content {
        serde_json::Value::String(_) => Ok(()),
        serde_json::Value::Array(blocks) => blocks
            .iter_mut()
            .try_for_each(|block| close_block(block, path, removed)),
        _ => Err(Rejection::UnknownBlock),
    }
}

fn close_block(
    block: &mut serde_json::Value,
    path: &str,
    removed: &mut Vec<String>,
) -> Result<(), Rejection> {
    let serde_json::Value::Object(block) = block else {
        return Err(Rejection::UnknownBlock);
    };
    let kind = block
        .get("type")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string();
    let keys = block_keys(&kind).ok_or(Rejection::UnknownBlock)?;
    let path = format!("{path}[{kind}]");
    keep_keys(block, keys, &path, removed);
    close_cache_control(block, removed);
    match block.get_mut("source") {
        None => {}
        Some(serde_json::Value::Object(source)) => {
            keep_keys(source, SOURCE_KEYS, &format!("{path}.source"), removed);
            if let Some(inner) = source.get_mut("content") {
                close_content(inner, &format!("{path}.source.content"), removed)?;
            }
        }
        Some(_) => return Err(Rejection::UnknownBlock),
    }
    if kind == "tool_result" {
        if let Some(inner) = block.get_mut("content") {
            close_content(inner, &format!("{path}.content"), removed)?;
        }
    }
    Ok(())
}

fn close_cache_control(
    object: &mut serde_json::Map<String, serde_json::Value>,
    removed: &mut Vec<String>,
) {
    if let Some(serde_json::Value::Object(control)) = object.get_mut("cache_control") {
        keep_keys(control, CACHE_CONTROL_KEYS, "cache_control", removed);
    }
}

/// The images and documents a body carries: their bytes, and the larger of
/// their bytes and their worst case, summed.
#[derive(Default)]
struct Media {
    bytes: u64,
    bound: u64,
}

impl Media {
    fn count(&mut self, value: &serde_json::Value) -> Result<(), Rejection> {
        match value {
            serde_json::Value::Object(object) => {
                let kind = object.get("type").and_then(serde_json::Value::as_str);
                let source = object.get("source");
                let encoded = source
                    .filter(|source| {
                        source.get("type").and_then(serde_json::Value::as_str) == Some("base64")
                    })
                    .and_then(|source| source.get("data"))
                    .and_then(serde_json::Value::as_str);
                match (kind, encoded) {
                    (Some("image"), Some(data)) => {
                        let tokens = image_tokens(&decode(data)?)?;
                        self.add(data, tokens);
                    }
                    (Some("document"), _) => {
                        check_document(source, encoded)?;
                        for child in object.values() {
                            self.count(child)?;
                        }
                    }
                    // An image block that carries no data of its own.
                    (Some("image"), None) => return Err(Rejection::UnreadableMedia),
                    _ => {
                        for child in object.values() {
                            self.count(child)?;
                        }
                    }
                }
                Ok(())
            }
            serde_json::Value::Array(items) => items.iter().try_for_each(|item| self.count(item)),
            _ => Ok(()),
        }
    }

    fn add(&mut self, data: &str, tokens: u64) {
        let bytes = u64::try_from(data.len()).unwrap_or(u64::MAX);
        self.bytes = self.bytes.saturating_add(bytes);
        self.bound = self.bound.saturating_add(bytes.max(tokens));
    }
}

fn decode(data: &str) -> Result<Vec<u8>, Rejection> {
    base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|_| Rejection::UnreadableMedia)
}

/// An image's worst case in tokens, from the dimensions in its own header
/// (PNG, JPEG, GIF, WebP); unreadable dimensions are refused.
fn image_tokens(image: &[u8]) -> Result<u64, Rejection> {
    let (width, height) = image_size(image).ok_or(Rejection::UnreadableMedia)?;
    if width == 0 || height == 0 {
        return Err(Rejection::UnreadableMedia);
    }
    let pixels = u64::from(width).saturating_mul(u64::from(height));
    Ok(pixels
        .div_ceil(IMAGE_PIXELS_PER_TOKEN)
        .max(IMAGE_TOKENS_FLOOR))
}

/// Width and height from an image's header.
pub(crate) fn image_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let byte = |at: usize| bytes.get(at).copied();
    let be16 = |at: usize| Some(u32::from(u16::from_be_bytes([byte(at)?, byte(at + 1)?])));
    let le16 = |at: usize| Some(u32::from(u16::from_le_bytes([byte(at)?, byte(at + 1)?])));
    let le24 = |at: usize| {
        Some(u32::from_le_bytes([
            byte(at)?,
            byte(at + 1)?,
            byte(at + 2)?,
            0,
        ]))
    };
    let be32 = |at: usize| {
        Some(u32::from_be_bytes([
            byte(at)?,
            byte(at + 1)?,
            byte(at + 2)?,
            byte(at + 3)?,
        ]))
    };
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") && bytes.get(12..16) == Some(b"IHDR") {
        return Some((be32(16)?, be32(20)?));
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some((le16(6)?, le16(8)?));
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return match bytes.get(12..16)? {
            b"VP8X" => Some((le24(24)? + 1, le24(27)? + 1)),
            b"VP8L" => {
                let (b0, b1, b2, b3) = (
                    u32::from(byte(21)?),
                    u32::from(byte(22)?),
                    u32::from(byte(23)?),
                    u32::from(byte(24)?),
                );
                let width = 1 + (((b1 & 0x3F) << 8) | b0);
                let height = 1 + (((b3 & 0x0F) << 10) | (b2 << 2) | ((b1 & 0xC0) >> 6));
                Some((width, height))
            }
            b"VP8 " => Some((le16(26)? & 0x3FFF, le16(28)? & 0x3FFF)),
            _ => None,
        };
    }
    if bytes.starts_with(&[0xFF, 0xD8]) {
        let mut at = 2;
        while at + 3 < bytes.len() {
            if bytes[at] != 0xFF {
                return None;
            }
            let marker = bytes[at + 1];
            if marker == 0xFF {
                at += 1;
                continue;
            }
            let frame = (0xC0..=0xCF).contains(&marker) && ![0xC4, 0xC8, 0xCC].contains(&marker);
            if frame {
                return Some((be16(at + 7)?, be16(at + 5)?));
            }
            at += 2 + usize::try_from(be16(at + 2)?).ok()?;
        }
    }
    None
}

/// A document is relayed only as text: never a PDF, whatever it says it is
/// (a declared `application/pdf`, or data that begins as one, encoded or
/// not), never another declared kind. Text is counted at its bytes, which
/// are in the body already.
fn check_document(
    source: Option<&serde_json::Value>,
    encoded: Option<&str>,
) -> Result<(), Rejection> {
    let field = |name: &str| {
        source
            .and_then(|source| source.get(name))
            .and_then(serde_json::Value::as_str)
    };
    if field("media_type").is_some_and(|kind| kind.to_ascii_lowercase().contains("pdf")) {
        return Err(Rejection::Pdf);
    }
    if let Some(data) = encoded {
        if decode(data)?.starts_with(b"%PDF") {
            return Err(Rejection::Pdf);
        }
        if field("media_type") != Some("text/plain") {
            return Err(Rejection::UnreadableMedia);
        }
    } else if field("data").is_some_and(|data| data.trim_start().starts_with("%PDF")) {
        return Err(Rejection::Pdf);
    }
    Ok(())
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
