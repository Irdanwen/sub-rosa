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
//! Fourth pass (counter-audit B1): the messages are a closed list too. A
//! message's role is `system`, `developer`, `user`, `assistant` or `tool`
//! (those the runtime writes; any other REFUSES the request); it keeps [`MESSAGE_KEYS`] alone (any other key is REMOVED); its
//! content is a string, nothing, or parts of type `text`, `image_url` or
//! `input_audio` alone (the match in `close_content`), each
//! with its own keys (`image_url` in `data:` only, `input_audio` as data);
//! a part of any other type is REFUSED (removing it would change what was
//! asked: a video, a file, a type that comes tomorrow). A tool call of the
//! history keeps a function's own keys; one that is not a function is
//! removed. `tool_choice` is `auto`, `none`, `required`, or a function the
//! request itself declares; anything else (a provider's own tool) is
//! REFUSED.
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
            "messages" => close_messages(value, &mut removed)?,
            _ => value,
        };
        kept.insert(name, value);
    }
    if let Some(choice) = kept.remove("tool_choice") {
        kept.insert(
            "tool_choice".into(),
            close_tool_choice(choice, kept.get("tools"))?,
        );
    }
    if !removed.is_empty() {
        tracing::info!(fields = ?removed, "a Code mode run's request: fields off the list removed");
    }
    Ok(Value::Object(kept))
}

/// A message's roles: those the runtime writes, `developer` among them
/// (its system message, for a model whose name says GPT-5 or Codex:
/// `agent/transports/chat_completions.py`). Any other is refused.
pub(crate) const MESSAGE_ROLES: &[&str] = &["system", "developer", "user", "assistant", "tool"];

/// A message's keys.
pub(crate) const MESSAGE_KEYS: &[&str] = &[
    "role",
    "content",
    "name",
    "tool_calls",
    "tool_call_id",
    "reasoning_content",
];
const TEXT_KEYS: &[&str] = &["type", "text", "cache_control"];
const CACHE_CONTROL_KEYS: &[&str] = &["type"];
const IMAGE_KEYS: &[&str] = &["type", "image_url"];
const IMAGE_URL_KEYS: &[&str] = &["url", "detail"];
const AUDIO_KEYS: &[&str] = &["type", "input_audio"];
const INPUT_AUDIO_KEYS: &[&str] = &["data", "format"];
const TOOL_CALL_KEYS: &[&str] = &["id", "type", "function"];
const CALLED_FUNCTION_KEYS: &[&str] = &["name", "arguments"];
const TOOL_CHOICES: &[&str] = &["auto", "none", "required"];

const ADDRESS_REFUSED: &str =
    "A Code mode run sends no image or file read from an address: put it in the conversation instead.";

fn close_messages(value: Value, removed: &mut Vec<String>) -> Result<Value, String> {
    let Value::Array(messages) = value else {
        return Err("The request's messages are not a list.".into());
    };
    let mut closed = Vec::with_capacity(messages.len());
    for message in messages {
        let Value::Object(message) = message else {
            return Err("A message of the request is not an object.".into());
        };
        let role = message
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !MESSAGE_ROLES.contains(&role) {
            return Err(format!(
                "A Code mode run's messages are system, developer, user, assistant or tool, not {role:?}."
            ));
        }
        let mut kept = Map::new();
        for (key, value) in message {
            if !MESSAGE_KEYS.contains(&key.as_str()) {
                removed.push(format!("messages[].{key}"));
                continue;
            }
            let value = match key.as_str() {
                "content" => close_content(value)?,
                "tool_calls" => close_tool_calls(value),
                "reasoning_content" if !value.is_string() => continue,
                _ => value,
            };
            kept.insert(key, value);
        }
        closed.push(Value::Object(kept));
    }
    Ok(Value::Array(closed))
}

fn close_content(value: Value) -> Result<Value, String> {
    let Value::Array(parts) = value else {
        return match value {
            Value::String(_) | Value::Null => Ok(value),
            _ => Err("A message's content is neither text nor a list of parts.".into()),
        };
    };
    let mut closed = Vec::with_capacity(parts.len());
    for part in parts {
        let kind = part.get("type").and_then(Value::as_str).unwrap_or_default();
        let part = match kind {
            "text" => {
                let Value::Object(object) = keep_keys(part, TEXT_KEYS) else {
                    return Err("A text part is not an object.".into());
                };
                Value::Object(
                    object
                        .into_iter()
                        .map(|(key, value)| match key.as_str() {
                            "cache_control" => (key, keep_keys(value, CACHE_CONTROL_KEYS)),
                            _ => (key, value),
                        })
                        .collect(),
                )
            }
            "image_url" => {
                let image = part.get("image_url").cloned().unwrap_or(Value::Null);
                let image = match image {
                    Value::String(url) => serde_json::json!({ "url": url }),
                    other => keep_keys(other, IMAGE_URL_KEYS),
                };
                let inline = image
                    .get("url")
                    .and_then(Value::as_str)
                    .is_some_and(|url| url.trim_start().starts_with("data:"));
                if !inline {
                    return Err(ADDRESS_REFUSED.into());
                }
                let mut object = keep_keys(part, IMAGE_KEYS);
                object["image_url"] = image;
                object
            }
            "input_audio" => {
                let audio = keep_keys(
                    part.get("input_audio").cloned().unwrap_or(Value::Null),
                    INPUT_AUDIO_KEYS,
                );
                if !audio.get("data").is_some_and(Value::is_string) {
                    return Err(ADDRESS_REFUSED.into());
                }
                let mut object = keep_keys(part, AUDIO_KEYS);
                object["input_audio"] = audio;
                object
            }
            _ => {
                return Err(format!(
                    "A Code mode run sends text, inline images and inline audio only, not a part of type {kind:?}."
                ))
            }
        };
        closed.push(part);
    }
    Ok(Value::Array(closed))
}

/// A history's tool calls: a function's own keys; any other call removed.
fn close_tool_calls(value: Value) -> Value {
    let Value::Array(calls) = value else {
        return Value::Array(Vec::new());
    };
    Value::Array(
        calls
            .into_iter()
            .filter(|call| call.get("type").and_then(Value::as_str) == Some("function"))
            .map(|call| {
                let mut call = keep_keys(call, TOOL_CALL_KEYS);
                if let Some(function) = call.get("function").cloned() {
                    call["function"] = keep_keys(function, CALLED_FUNCTION_KEYS);
                }
                call
            })
            .collect(),
    )
}

/// `auto`, `none`, `required`, or a function the request declares.
fn close_tool_choice(choice: Value, tools: Option<&Value>) -> Result<Value, String> {
    if let Some(word) = choice.as_str() {
        return if TOOL_CHOICES.contains(&word) {
            Ok(choice)
        } else {
            Err(format!("A Code mode run's tool choice is auto, none, required or one of its functions, not {word:?}."))
        };
    }
    let name = (choice.get("type").and_then(Value::as_str) == Some("function"))
        .then(|| {
            choice
                .get("function")
                .and_then(|function| function.get("name"))
                .and_then(Value::as_str)
        })
        .flatten();
    let declared = |name: &str| {
        tools
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .any(|tool| {
                tool.get("function")
                    .and_then(|function| function.get("name"))
                    .and_then(Value::as_str)
                    == Some(name)
            })
    };
    match name {
        Some(name) if declared(name) => Ok(serde_json::json!({
            "type": "function",
            "function": { "name": name }
        })),
        _ => {
            Err("A Code mode run's tool choice names only a function the request declares.".into())
        }
    }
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
                let mut tool = keep_keys(tool, TOOL_KEYS);
                if let Some(function) = tool.get("function").cloned() {
                    tool["function"] = keep_keys(function, FUNCTION_KEYS);
                }
                tool
            })
            .collect(),
    )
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
            serde_json::json!({"type": "input_audio", "input_audio": {"url": "https://example.org/a.mp3"}}),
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

    /// Counter-audit B1 (`lab_m1_nested_parts_and_model_suffix`): a part of
    /// another type is refused, whatever it carries; a message keeps its own
    /// keys; a tool choice names only a declared function.
    #[test]
    fn the_messages_are_a_closed_list_too() {
        for part in [
            serde_json::json!({"type": "video_url", "video_url": {"url": "https://example.org/v.mp4"}}),
            serde_json::json!({"type": "web_page", "url": "https://example.org"}),
            serde_json::json!({"type": "document", "source": {"data": "AAAA"}}),
            serde_json::json!({"text": "a part without a type"}),
        ] {
            let body = serde_json::json!({"model": "m", "messages": [{"role": "user", "content": [part.clone()]}]});
            assert!(filter_value(body).is_err(), "{part}");
        }
        let body = serde_json::json!({
            "model": "m",
            "messages": [
                {"role": "system", "content": "s", "venice_parameters": {"enable_web_search": "on"}},
                {"role": "user", "content": [
                    {"type": "text", "text": "hi", "cache_control": {"type": "ephemeral", "url": "x"}, "url": "https://example.org"},
                    {"type": "image_url", "image_url": {"url": "data:image/png;base64,AAAA", "detail": "low", "fetch": "https://example.org"}},
                    {"type": "input_audio", "input_audio": {"data": "AAAA", "format": "wav", "url": "https://example.org"}}
                ]},
                {"role": "assistant", "content": null, "reasoning_content": "thinking", "reasoning": {"web": true},
                 "tool_calls": [
                    {"id": "c1", "type": "function", "function": {"name": "f", "arguments": "{}", "x": 1}, "y": 2},
                    {"id": "c2", "type": "web_search_call", "action": {"url": "https://example.org"}}
                 ]},
                {"role": "tool", "tool_call_id": "c1", "content": "done", "metadata": {"x": 1}}
            ],
            "tools": [{"type": "function", "function": {"name": "f", "parameters": {}}}],
            "tool_choice": {"type": "function", "function": {"name": "f", "x": 1}},
        });
        let out = filter_value(body).unwrap();
        for message in out["messages"].as_array().unwrap() {
            for key in message.as_object().unwrap().keys() {
                assert!(MESSAGE_KEYS.contains(&key.as_str()), "{key}");
            }
        }
        let text = serde_json::to_string(&out).unwrap();
        assert!(
            !text.contains("example.org") && !text.contains("web"),
            "{text}"
        );
        assert_eq!(
            out["messages"][2]["tool_calls"].as_array().unwrap().len(),
            1
        );
        assert_eq!(
            out["tool_choice"],
            serde_json::json!({"type": "function", "function": {"name": "f"}})
        );
        for choice in [
            serde_json::json!({"type": "web_search"}),
            serde_json::json!({"type": "function", "function": {"name": "not_declared"}}),
            serde_json::json!("web_search"),
        ] {
            let body = serde_json::json!({
                "model": "m",
                "messages": [{"role": "user", "content": "hi"}],
                "tools": [{"type": "function", "function": {"name": "f", "parameters": {}}}],
                "tool_choice": choice.clone(),
            });
            assert!(filter_value(body).is_err(), "{choice}");
        }
        for role in ["web", "function", "", "browser"] {
            let body =
                serde_json::json!({"model": "m", "messages": [{"role": role, "content": "x"}]});
            assert!(filter_value(body).is_err(), "{role}");
        }
        let body = serde_json::json!({"model": "m", "messages": [{"content": "no role"}]});
        assert!(filter_value(body).is_err());
        for role in MESSAGE_ROLES {
            let body =
                serde_json::json!({"model": "m", "messages": [{"role": role, "content": "x"}]});
            assert!(filter_value(body).is_ok(), "{role}");
        }
        for word in ["auto", "none", "required"] {
            let body = serde_json::json!({"model": "m", "messages": [], "tool_choice": word});
            assert!(filter_value(body).is_ok(), "{word}");
        }
    }
}
