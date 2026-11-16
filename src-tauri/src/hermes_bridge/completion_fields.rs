//! What a Code mode run's completion proxy relays (lot C4.1b, third pass,
//! audit M1): a closed list of fields, as the Anthropic passthrough keeps
//! its own (`code::anthropic_passthrough::body`).
//!
//! A command holding the run's token could otherwise have the provider
//! search the web or read a page for it (`venice_parameters` and its
//! `enable_web_search`, `enable_web_scraping`; a provider-side tool; an
//! image read from an address): outside the run's list of hosts, outside
//! its ledger, its data in the address. So:
//!
//! - a top-level field off [`FIELDS`] is REMOVED, by name (an engine update
//!   that adds a harmless field keeps working, nothing else passes);
//! - a tool that is not a `function` is removed, and a function keeps its
//!   own keys only;
//! - a content part that reads from an address (an `image_url` that is not
//!   a `data:` URL, a `file` or `input_file` named by address or id) is
//!   REFUSED: removing it would change what was asked.
//!
//! Pure, so every rule is a test.

use serde_json::{Map, Value};

/// The request fields relayed: the chat completion's own, as the runtime
/// sends them.
pub(crate) const FIELDS: &[&str] = &[
    "model",
    "messages",
    "stream",
    "stream_options",
    "temperature",
    "top_p",
    "max_tokens",
    "max_completion_tokens",
    "stop",
    "tools",
    "tool_choice",
    "parallel_tool_calls",
    "reasoning_effort",
    "reasoning",
    "response_format",
    "seed",
    "presence_penalty",
    "frequency_penalty",
    "n",
];

const STREAM_OPTIONS_KEYS: &[&str] = &["include_usage"];
const REASONING_KEYS: &[&str] = &["effort", "max_tokens", "exclude", "enabled"];
const TOOL_KEYS: &[&str] = &["type", "function"];
const FUNCTION_KEYS: &[&str] = &["name", "description", "parameters", "strict"];

/// The body to relay, or why it is refused.
pub(crate) fn filter(raw: &[u8]) -> Result<Vec<u8>, String> {
    let value: Value =
        serde_json::from_slice(raw).map_err(|_| "The request is not JSON.".to_string())?;
    let filtered = filter_value(value)?;
    serde_json::to_vec(&filtered).map_err(|error| error.to_string())
}

pub(crate) fn filter_value(value: Value) -> Result<Value, String> {
    let Value::Object(object) = value else {
        return Err("The request is not a JSON object.".into());
    };
    let mut kept = Map::new();
    let mut removed = Vec::new();
    for (name, value) in object {
        if !FIELDS.contains(&name.as_str()) {
            removed.push(name);
            continue;
        }
        let value = match name.as_str() {
            "stream_options" => keep_keys(value, STREAM_OPTIONS_KEYS),
            "reasoning" => keep_keys(value, REASONING_KEYS),
            "tools" => close_tools(value),
            "messages" => {
                if reads_elsewhere(&value) {
                    return Err("A Code mode run sends no image or file read from an address: put it in the conversation instead.".into());
                }
                value
            }
            _ => value,
        };
        kept.insert(name, value);
    }
    if !removed.is_empty() {
        tracing::info!(fields = ?removed, "a Code mode run's request: fields off the list removed");
    }
    Ok(Value::Object(kept))
}

fn keep_keys(value: Value, keys: &[&str]) -> Value {
    match value {
        Value::Object(object) => Value::Object(
            object
                .into_iter()
                .filter(|(key, _)| keys.contains(&key.as_str()))
                .collect(),
        ),
        other => other,
    }
}

/// Function tools only, each with its own keys.
fn close_tools(value: Value) -> Value {
    let Value::Array(tools) = value else {
        return Value::Array(Vec::new());
    };
    Value::Array(
        tools
            .into_iter()
            .filter(|tool| tool.get("type").and_then(Value::as_str) == Some("function"))
            .map(|tool| {
                let Value::Object(object) = keep_keys(tool, TOOL_KEYS) else {
                    return Value::Null;
                };
                let object: Map<String, Value> = object
                    .into_iter()
                    .map(|(key, value)| {
                        if key == "function" {
                            (key, keep_keys(value, FUNCTION_KEYS))
                        } else {
                            (key, value)
                        }
                    })
                    .collect();
                Value::Object(object)
            })
            .filter(|tool| !tool.is_null())
            .collect(),
    )
}

/// Whether a content part reads from an address or a stored file.
fn reads_elsewhere(value: &Value) -> bool {
    match value {
        Value::Object(object) => {
            let kind = object.get("type").and_then(Value::as_str);
            let image_by_address = object
                .get("image_url")
                .map(|image| {
                    image
                        .get("url")
                        .or(Some(image))
                        .and_then(Value::as_str)
                        .is_none_or(|url| !url.trim_start().starts_with("data:"))
                })
                .unwrap_or(false);
            let file_elsewhere = matches!(kind, Some("file" | "input_file"))
                && ["file_url", "file_id", "url"].iter().any(|key| {
                    object.contains_key(*key)
                        || object.get("file").and_then(|file| file.get(*key)).is_some()
                });
            let audio_by_address = object
                .get("input_audio")
                .and_then(|audio| audio.get("url"))
                .is_some();
            image_by_address
                || file_elsewhere
                || audio_by_address
                || object.values().any(reads_elsewhere)
        }
        Value::Array(items) => items.iter().any(reads_elsewhere),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_listed_fields_are_relayed() {
        let body = serde_json::json!({
            "model": "m",
            "messages": [{"role": "user", "content": "hi"}],
            "stream": true,
            "stream_options": {"include_usage": true, "extra": 1},
            "venice_parameters": {"enable_web_search": "on", "enable_web_scraping": true},
            "web_search_options": {},
            "plugins": [{"id": "web"}],
            "provider": {"order": ["x"]},
            "reasoning": {"effort": "high", "web": true},
            "tools": [
                {"type": "function", "function": {"name": "f", "parameters": {}, "x": 1}, "y": 2},
                {"type": "web_search"},
                {"type": "web_search_preview", "search_context_size": "high"}
            ],
        });
        let out = filter_value(body).unwrap();
        let keys: Vec<&String> = out.as_object().unwrap().keys().collect();
        for key in &keys {
            assert!(FIELDS.contains(&key.as_str()), "{key}");
        }
        assert!(out.get("venice_parameters").is_none());
        assert!(out.get("plugins").is_none());
        assert_eq!(
            out["stream_options"],
            serde_json::json!({"include_usage": true})
        );
        assert_eq!(out["reasoning"], serde_json::json!({"effort": "high"}));
        assert_eq!(
            out["tools"],
            serde_json::json!([{"type": "function", "function": {"name": "f", "parameters": {}}}])
        );
        assert!(!serde_json::to_string(&out).unwrap().contains("web"));
    }

    #[test]
    fn a_part_read_from_an_address_is_refused() {
        for part in [
            serde_json::json!({"type": "image_url", "image_url": {"url": "https://example.org/x.png"}}),
            serde_json::json!({"type": "image_url", "image_url": "http://example.org/x.png"}),
            serde_json::json!({"type": "file", "file": {"file_id": "f1"}}),
            serde_json::json!({"type": "input_file", "file_url": "https://example.org/a.pdf"}),
        ] {
            let body = serde_json::json!({"model": "m", "messages": [{"role": "user", "content": [part]}]});
            assert!(filter_value(body).is_err());
        }
        let inline = serde_json::json!({"model": "m", "messages": [{"role": "user", "content": [
            {"type": "image_url", "image_url": {"url": "data:image/png;base64,AAAA"}},
            {"type": "text", "text": "what is at https://example.org?"}
        ]}]});
        assert!(filter_value(inline).is_ok());
    }
}
