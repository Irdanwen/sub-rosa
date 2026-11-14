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
//!
//! An image or a PDF carried in the request costs tokens its bytes do not
//! say: a 4 000 by 4 000 PNG of a few kilobytes, a PDF of two hundred empty
//! pages. Each is counted at its worst case ([`IMAGE_TOKENS_FLOOR`],
//! [`PDF_PAGE_TOKENS`]), read from the file itself, and the request's
//! token bound takes the larger of that and its bytes, block by block. A
//! file whose dimensions or pages cannot be read is refused.

use base64::Engine as _;

/// Pixels per token of an image: Anthropic's formula, "tokens = (width px
/// × height px) / 750" (Claude docs, Vision, "Calculate image costs"),
/// taken on the image as sent, before any resizing a model may do.
pub const IMAGE_PIXELS_PER_TOKEN: u64 = 750;
/// The least an image is counted: Anthropic's largest image after its own
/// resizing, "about 1,600 tokens" (same page).
pub const IMAGE_TOKENS_FLOOR: u64 = 1_600;
/// The most a PDF page is counted: its text, "1,500-3,000 tokens per page",
/// plus the page as an image, up to 1 600 tokens (Claude docs, PDF support,
/// "Estimate your costs").
pub const PDF_PAGE_TOKENS: u64 = 3_000 + IMAGE_TOKENS_FLOOR;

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
    /// PDF counted at the larger of its bytes and its worst case.
    pub input_bound: u64,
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
    /// An image whose dimensions, or a PDF whose pages, cannot be read, or
    /// a document of another kind.
    UnreadableMedia,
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
    let mut media = Media::default();
    for part in ["messages", "system"] {
        if let Some(value) = kept.get(part) {
            media.count(value)?;
        }
    }
    let long_cache = kept.values().any(asks_long_cache);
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
    })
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
                    (Some("document"), Some(data)) => {
                        let media_type = source
                            .and_then(|source| source.get("media_type"))
                            .and_then(serde_json::Value::as_str);
                        if media_type != Some("application/pdf") {
                            return Err(Rejection::UnreadableMedia);
                        }
                        let pages = pdf_pages(&decode(data)?).ok_or(Rejection::UnreadableMedia)?;
                        self.add(data, pages.saturating_mul(PDF_PAGE_TOKENS));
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

/// A PDF's page count, the larger of its page objects and the largest
/// `/Count` it declares; `None` when it is no PDF or names no page (its
/// page tree compressed away, for one).
pub(crate) fn pdf_pages(bytes: &[u8]) -> Option<u64> {
    if !bytes.starts_with(b"%PDF-") {
        return None;
    }
    let mut objects: u64 = 0;
    let mut declared: u64 = 0;
    for at in 0..bytes.len() {
        let rest = &bytes[at..];
        if let Some(after) = rest.strip_prefix(b"/Type") {
            let skipped = after.iter().take_while(|b| b.is_ascii_whitespace()).count();
            let after = &after[skipped..];
            if after.starts_with(b"/Page") && !after.get(5).is_some_and(u8::is_ascii_alphanumeric) {
                objects += 1;
            }
        } else if let Some(after) = rest.strip_prefix(b"/Count") {
            let skipped = after.iter().take_while(|b| b.is_ascii_whitespace()).count();
            let digits: String = after[skipped..]
                .iter()
                .take_while(|b| b.is_ascii_digit())
                .take(9)
                .map(|b| char::from(*b))
                .collect();
            if let Ok(count) = digits.parse::<u64>() {
                declared = declared.max(count);
            }
        }
    }
    let pages = objects.max(declared);
    (pages > 0).then_some(pages)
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
