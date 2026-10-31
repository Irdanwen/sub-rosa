//! What the app does to a run's turn when its guard asks (lot C1.6): steer
//! it to conclude when the budget is just reached, stop it when the agent
//! went on after it was refused. From Rust, through the app's own gateway
//! client, for every run the app follows, whether or not its chat is on
//! screen: the window only shows the cards. The same calls as the code CLI
//! (`session.steer`, `session.interrupt`) and as the Stop button.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use serde_json::{json, Value};
use tauri::{AppHandle, Manager as _};

use crate::code::cli::gateway::Gateway;
use crate::domain::types::AppError;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

type Answer<'a> = Pin<Box<dyn Future<Output = Result<Value, AppError>> + Send + 'a>>;

/// A gateway the guard can call: the app's client, or a test's.
pub(crate) trait Calls: Send {
    fn call<'a>(&'a mut self, method: &'a str, params: Value) -> Answer<'a>;
}

impl Calls for Gateway {
    fn call<'a>(&'a mut self, method: &'a str, params: Value) -> Answer<'a> {
        Box::pin(self.request(method, params, REQUEST_TIMEOUT))
    }
}

/// The runtime's id of the live session whose stored id is `stored`, in an
/// answer of `session.active_list`.
pub(crate) fn runtime_session(list: &Value, stored: &str) -> Option<String> {
    list.get("sessions")?
        .as_array()?
        .iter()
        .find(|row| row.get("session_key").and_then(Value::as_str) == Some(stored))
        .and_then(|row| row.get("id").and_then(Value::as_str))
        .map(str::to_string)
}

/// Finds the live session `stored` on `gateway` and steers it, stops it, or
/// both (the steer first). `false` when this gateway does not have it.
pub(crate) async fn act_on(
    gateway: &mut impl Calls,
    stored: &str,
    steer: Option<&str>,
    stop: bool,
) -> Result<bool, AppError> {
    let list = gateway.call("session.active_list", json!({})).await?;
    let Some(session) = runtime_session(&list, stored) else {
        return Ok(false);
    };
    if let Some(text) = steer {
        gateway
            .call(
                "session.steer",
                json!({ "session_id": session, "text": text }),
            )
            .await?;
    }
    if stop {
        gateway
            .call("session.interrupt", json!({ "session_id": session }))
            .await?;
    }
    Ok(true)
}

/// Steers or stops the turn of `stored` in whichever of the app's runtimes
/// (sandboxed, unrestricted) has it. Fire and forget: a turn that ended
/// meanwhile has nothing to stop, and the refusals still hold its tools.
pub(crate) fn act(app: &AppHandle, stored: String, steer: Option<String>, stop: bool) {
    if steer.is_none() && !stop {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let bridge = app.state::<crate::hermes_bridge::HermesBridge>();
        let Ok(status) = crate::hermes_bridge::hermes_bridge_status(bridge).await else {
            return;
        };
        for connection in status.connections {
            let path = format!("/api/ws?token={}", urlencoding::encode(&connection.token));
            let Ok(mut gateway) = Gateway::connect(connection.port, &path).await else {
                continue;
            };
            let done = act_on(&mut gateway, &stored, steer.as_deref(), stop).await;
            let _ = tokio::time::timeout(Duration::from_secs(2), gateway.close()).await;
            match done {
                Ok(true) => return,
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(code = %error.code, "a run's turn could not be steered or stopped");
                }
            }
        }
    });
}
