//! The code wiki's routes of the code service (lot C8.3, ADR-0144): the
//! runtime's plugin opens the window of a `code_wiki_ask` call before the
//! call and closes it after. The spawn is the plugin's token's, read here,
//! never from the request; the run is the one following the session the
//! runtime reports.

use serde::Deserialize;
use serde_json::{json, Value};

use super::{http, lineage_of, spawn_of};

#[derive(Deserialize)]
struct WikiWindow {
    #[serde(default)]
    session_id: String,
    #[serde(default)]
    lineage: Vec<String>,
    tool_call_id: String,
}

/// `/wiki/open` and `/wiki/close`.
pub(super) async fn route(request: &http::Request, own_token: &str) -> (u16, Value) {
    let Some(spawn) = spawn_of(request, own_token).flatten() else {
        return (
            403,
            json!({"error": "only a runtime's plugin opens a question"}),
        );
    };
    let Ok(body) = serde_json::from_slice::<WikiWindow>(&request.body) else {
        return (400, json!({"error": "a question names its call"}));
    };
    if request.path == "/wiki/close" {
        crate::code::wiki::close_window(&body.tool_call_id, &spawn);
        return (200, json!({"closed": true}));
    }
    let run = crate::code::guard::run_following(&lineage_of(&body.session_id, &body.lineage));
    let opened = match run {
        Some(run) => crate::code::wiki::open_window(&body.tool_call_id, &run, &spawn).await,
        None => false,
    };
    (200, json!({"opened": opened}))
}
