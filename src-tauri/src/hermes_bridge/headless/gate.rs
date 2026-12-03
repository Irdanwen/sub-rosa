//! An external engine's closed lists (lot C4.4, ADR-0128 addendum).

use std::sync::Arc;

/// What a run's completion proxy lets an external engine ask (lot C4.4,
/// ADR-0128 addendum): a closed list of tools the model may be offered and
/// of models, each compared exactly. The first request off either is
/// refused before anything is sent, closes the proxy for good (every later
/// request refused, nothing sent), and wakes the run's driver, which stops
/// the run.
#[derive(Debug)]
pub(crate) struct EngineGate {
    tools: Vec<String>,
    models: Vec<String>,
    refused: std::sync::atomic::AtomicU64,
    closed: std::sync::atomic::AtomicBool,
    halt: tokio::sync::Notify,
}

impl EngineGate {
    pub(crate) fn new(tools: Vec<String>, models: Vec<String>) -> Arc<Self> {
        Arc::new(Self {
            tools,
            models,
            refused: std::sync::atomic::AtomicU64::new(0),
            closed: std::sync::atomic::AtomicBool::new(false),
            halt: tokio::sync::Notify::new(),
        })
    }

    /// How many requests were refused (the first closed the proxy).
    pub(crate) fn refused(&self) -> u64 {
        self.refused.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Resolves once a request was refused (a permit is kept, so a refusal
    /// before the driver waits is not lost).
    pub(crate) async fn halted(&self) {
        self.halt.notified().await;
    }

    /// Why a request (its body after the closed list of fields) is refused:
    /// a model off the list, or a tool offered that is not a function of
    /// the list. Names compare exactly, case included.
    pub(crate) fn judge(&self, body: &[u8]) -> Result<(), String> {
        let body: serde_json::Value =
            serde_json::from_slice(body).map_err(|_| "The request is not JSON.".to_string())?;
        let model = body.get("model").and_then(serde_json::Value::as_str);
        if !model.is_some_and(|model| self.models.iter().any(|known| known == model)) {
            return Err(format!(
                "The engine asked for a model this run did not name ({}).",
                model.unwrap_or("none").chars().take(80).collect::<String>()
            ));
        }
        let none = Vec::new();
        let tools = match body.get("tools") {
            None => Some(&none),
            Some(tools) => tools.as_array(),
        };
        let Some(tools) = tools else {
            return Err("The request's tools are not a list.".into());
        };
        for tool in tools {
            let name = tool
                .pointer("/function/name")
                .and_then(serde_json::Value::as_str);
            let function = tool.get("type").and_then(serde_json::Value::as_str) == Some("function");
            if !function || !name.is_some_and(|name| self.tools.iter().any(|known| known == name)) {
                return Err(format!(
                    "The engine offered the model a tool this run does not allow ({}).",
                    name.unwrap_or("unnamed")
                        .chars()
                        .take(80)
                        .collect::<String>()
                ));
            }
        }
        Ok(())
    }

    pub(super) fn refuse(&self) {
        self.refused
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if !self.closed.swap(true, std::sync::atomic::Ordering::SeqCst) {
            self.halt.notify_one();
        }
    }

    pub(super) fn closed(&self) -> bool {
        self.closed.load(std::sync::atomic::Ordering::SeqCst)
    }
}
