//! Request shaping on the provider proxy every Hermes process talks to: the
//! model listing it advertises, and the reasoning-effort alias the desktop
//! encodes into a model name (ADR-0080).

/// The marker the desktop appends to a model id to carry a reasoning effort
/// (`src/lib/reasoning-effort.ts`). Venice and Carpe Diem ids never
/// contain `@`, so a real id cannot be mistaken for an alias.
pub(super) const REASONING_EFFORT_ALIAS_MARKER: &str = "@reasoning-effort=";

/// The efforts Carpe Diem accepts on `reasoning_effort`. The desktop offers
/// only some of them; the proxy forwards any of these so a newer frontend
/// does not need a newer shell.
pub(super) const REASONING_EFFORTS: &[&str] =
    &["none", "minimal", "low", "medium", "high", "xhigh", "max"];

pub(super) fn provider_models_body(
    model: String,
    context_tokens: Option<i64>,
) -> serde_json::Value {
    let mut entry = serde_json::json!({
        "id": model,
        "object": "model",
        "created": 0,
        "owned_by": "june"
    });
    if let Some(context_tokens) = context_tokens {
        entry["context_length"] = serde_json::json!(context_tokens);
    }
    serde_json::json!({ "object": "list", "data": [entry] })
}

/// Turns `model@reasoning-effort=<level>` back into `model` and sets the flat
/// `reasoning_effort` field, which Carpe Diem reads ahead of `reasoning.effort`.
///
/// The pinned Hermes never sends a reasoning field to a loopback provider, and
/// the proxy is shared by every session of a process, so the model name is the
/// only per-session channel there is. Stripping happens here, before the body
/// reaches the sidecar, so the egress ledger, the price table and the cache
/// statistics all see the real id. An unknown level is stripped and dropped:
/// a malformed alias still runs the turn, on the provider's default effort.
pub(super) fn apply_reasoning_effort_alias(body: &mut serde_json::Value) {
    let Some(object) = body.as_object_mut() else {
        return;
    };
    let Some(model) = object.get("model").and_then(serde_json::Value::as_str) else {
        return;
    };
    let Some(index) = model.rfind(REASONING_EFFORT_ALIAS_MARKER) else {
        return;
    };
    if index == 0 {
        return;
    }
    let effort = model[index + REASONING_EFFORT_ALIAS_MARKER.len()..]
        .trim()
        .to_string();
    let bare = model[..index].to_string();
    object.insert("model".to_string(), serde_json::Value::String(bare));
    if REASONING_EFFORTS.contains(&effort.as_str()) {
        object.insert(
            "reasoning_effort".to_string(),
            serde_json::Value::String(effort),
        );
    }
}

/// Answers one `POST /v1/chat/completions` from a runtime: the request shaped
/// like the desktop's, forwarded to the sidecar, success streamed back and an
/// error buffered so an overflow can be rewritten into the wording the
/// runtime recovers from. Shared by the app's proxy and the headless one of
/// the code CLI (ADR-0123), which has no app handle and so no project memory.
pub(super) async fn forward_chat_completions(
    stream: &mut (impl tokio::io::AsyncWrite + Unpin + Send),
    request: &super::HttpRequest,
    app: Option<&tauri::AppHandle>,
    run: Option<&RunScope>,
) -> std::io::Result<()> {
    let request_body = request.body.as_slice();
    // Lot C3.5: a conversation that received a secret's content goes only
    // to a model that runs in a TEE; any other request is refused here, for
    // the app's runtime and the code CLI's alike, from the marks the proxy
    // reads itself (ADR-0126, addendum of 2026-11-10).
    use crate::code::rules::secret_sessions;
    let header = |wanted: &str| {
        request
            .headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(wanted))
            .map(|(_, value)| value.as_str())
    };
    if let Some(app) = app.filter(|_| !secret_sessions::dir_known()) {
        if let Ok(dir) = crate::app_paths::app_data_dir(app) {
            secret_sessions::use_dir(&dir);
        }
    }
    let facts =
        |model: String| async move { crate::code::rules::secrets::model_facts(&model).await };
    let refused = match run {
        // A Code mode run's proxy (fourth pass, M-1): its home and its
        // conversation are the app's to say, never the request's.
        Some(run) => {
            secret_sessions::run_refusal(request_body, &run.home, &run.sessions, facts).await
        }
        None => {
            let named = secret_sessions::Named {
                session: header(secret_sessions::HEADER),
                received: header(secret_sessions::RECEIVED_HEADER),
                home: header(secret_sessions::HOME_HEADER),
            };
            secret_sessions::refusal(request_body, named, facts).await
        }
    };
    if let Some(message) = refused {
        return super::write_json_response(
            stream,
            403,
            serde_json::json!({ "error": { "message": message, "code": "subrosa_secret_session" } }),
        )
        .await;
    }
    let mut body = serde_json::from_slice::<serde_json::Value>(request_body)
        .unwrap_or_else(|_| serde_json::json!({}));
    apply_reasoning_effort_alias(&mut body);
    if let Some(app) = app {
        super::project_memory::apply(app, &mut body).await;
    }
    match crate::june_api::proxy_agent_chat_completions(body).await {
        Ok(response) if response.status >= 400 => {
            // Error bodies are small enough to buffer whole, and buffering is
            // what makes the overflow translation below possible. Success
            // responses keep streaming.
            let status = response.status;
            let content_type = response.content_type.clone();
            let body = response.collect_body().await.unwrap_or_default();
            match super::translate_context_overflow_error(&body) {
                Some(rewritten) => super::write_json_response(stream, status, rewritten).await,
                None => super::write_raw_response(stream, status, &content_type, &body).await,
            }
        }
        Ok(response) => super::write_streaming_response(stream, response).await,
        Err(error) => {
            // A protected-mode refusal is final: a 5xx would be retried.
            let refused = error.code.starts_with("protected_mode");
            super::write_json_response(
                stream,
                if refused { 403 } else { 502 },
                serde_json::json!({
                    "error": {
                        "message": format!("Sub Rosa agent provider failed: {}", error.message),
                        "type": error.code
                    }
                }),
            )
            .await
        }
    }
}

/// What a Code mode run's completion proxy serves, as the app made it
/// (lot C4.1b, fourth pass, M-1): its home and its conversation's sessions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RunScope {
    pub(crate) home: String,
    pub(crate) sessions: Vec<String>,
}

/// The reason phrase of a status the proxies answer with.
pub(super) fn http_status_reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        402 => "Payment Required",
        403 => "Forbidden",
        404 => "Not Found",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        _ => "OK",
    }
}

/// The runtime's `config.yaml` with every request it sends naming its home
/// (`model.default_headers`, which the runtime applies to its side
/// requests too: a compression, a summary), for the provider proxy to hold
/// a home where a conversation received a secret's content (lot C3.5,
/// fourth pass).
pub(super) fn with_home_header(config: &str, hermes_home: &std::path::Path) -> String {
    let line = "  api_mode: chat_completions\n";
    let header = format!(
        "{line}  default_headers:\n    X-Subrosa-Home: {}\n",
        super::yaml_string(&hermes_home.to_string_lossy())
    );
    config.replacen(line, &header, 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_says_forbidden_and_every_request_names_its_home() {
        assert_eq!(http_status_reason(403), "Forbidden");
        let config = "model:\n  default: x\n  api_mode: chat_completions\nagent:\n";
        let with = with_home_header(config, std::path::Path::new("/data/hermes-sandboxed"));
        let parsed: serde_yaml::Value = serde_yaml::from_str(&with).unwrap();
        assert_eq!(
            parsed["model"]["default_headers"]["X-Subrosa-Home"].as_str(),
            Some("/data/hermes-sandboxed")
        );
        assert_eq!(
            parsed["model"]["api_mode"].as_str(),
            Some("chat_completions")
        );
    }
}

#[cfg(test)]
mod tests_shaping {
    use super::*;

    #[test]
    fn models_listing_advertises_the_context_window_when_known() {
        let body = provider_models_body("zai-org-glm-5".to_string(), Some(202_752));

        let entry = &body["data"][0];
        assert_eq!(entry["id"], "zai-org-glm-5");
        // The key hermes-agent's _CONTEXT_LENGTH_KEYS reads; renaming it
        // silently puts the agent back on reactive overflow recovery.
        assert_eq!(entry["context_length"], 202_752);
    }

    #[test]
    fn models_listing_omits_the_context_window_when_unknown() {
        // Offline or signed out: the listing must still serve (hermes needs
        // it to enumerate the model at all) and just skip the window, which
        // returns hermes to its own probing.
        let body = provider_models_body("zai-org-glm-5".to_string(), None);

        let entry = &body["data"][0];
        assert_eq!(entry["id"], "zai-org-glm-5");
        assert!(entry.get("context_length").is_none());
    }

    #[test]
    fn an_effort_alias_becomes_the_real_model_and_a_flat_reasoning_effort() {
        let mut body = serde_json::json!({
            "model": "zai-org-glm-5-2@reasoning-effort=high",
            "messages": [{ "role": "user", "content": "hi" }],
            "stream": true,
        });

        apply_reasoning_effort_alias(&mut body);

        assert_eq!(body["model"], "zai-org-glm-5-2");
        assert_eq!(body["reasoning_effort"], "high");
        assert_eq!(body["stream"], true);
        assert_eq!(body["messages"][0]["content"], "hi");
    }

    #[test]
    fn the_alias_overrides_an_effort_the_runtime_may_have_sent() {
        let mut body = serde_json::json!({
            "model": "kimi-k2-6@reasoning-effort=low",
            "reasoning_effort": "medium",
        });

        apply_reasoning_effort_alias(&mut body);

        assert_eq!(body["model"], "kimi-k2-6");
        assert_eq!(body["reasoning_effort"], "low");
    }

    #[test]
    fn a_plain_model_is_left_alone() {
        let mut body = serde_json::json!({ "model": "zai-org-glm-5-2", "max_tokens": 10 });
        let before = body.clone();

        apply_reasoning_effort_alias(&mut body);

        assert_eq!(body, before);
        assert!(body.get("reasoning_effort").is_none());
    }

    #[test]
    fn an_unknown_effort_is_stripped_but_never_forwarded() {
        let mut body = serde_json::json!({ "model": "zai-org-glm-5-2@reasoning-effort=turbo" });

        apply_reasoning_effort_alias(&mut body);

        assert_eq!(body["model"], "zai-org-glm-5-2");
        assert!(body.get("reasoning_effort").is_none());
    }

    #[test]
    fn a_body_without_a_model_or_a_bare_marker_is_untouched() {
        let mut missing = serde_json::json!({ "messages": [] });
        apply_reasoning_effort_alias(&mut missing);
        assert_eq!(missing, serde_json::json!({ "messages": [] }));

        // A marker with nothing before it names no model: forwarding it as is
        // lets the sidecar refuse it, instead of inventing an empty id.
        let mut bare = serde_json::json!({ "model": "@reasoning-effort=high" });
        apply_reasoning_effort_alias(&mut bare);
        assert_eq!(bare["model"], "@reasoning-effort=high");
        assert!(bare.get("reasoning_effort").is_none());
    }
}
