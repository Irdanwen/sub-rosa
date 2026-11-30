//! The `/structure/oracle` route: the `ask_oracle` tool's call, behind the
//! folder token. The run it is charged to is the caller's, never a guess
//! from the folder: [`super::window`] names it from the call the plugin
//! reported, bound to the spawn this token was bought for. An unknown
//! caller is refused, in a sentence, before anything is asked.

use serde_json::{json, Value};

use super::oracle::{self, Request};
use super::window::{self, Unknown};

/// Answers one question of the oracle for the caller of `spawn`'s call.
pub async fn ask(spawn: Option<String>, raw: &[u8]) -> (u16, Value) {
    let request: Request = match serde_json::from_slice(raw) {
        Ok(request) => request,
        Err(error) => return (400, json!({"error": format!("bad request: {error}")})),
    };
    let Some(spawn) = spawn else {
        return (409, json!({"error": unknown_sentence(Unknown::None)}));
    };
    // The window of THIS question: the one whose print is the hash of what
    // the call began with (lot C8.6, second pass).
    let print = serde_json::from_slice::<Value>(raw)
        .ok()
        .and_then(|arguments| window::fingerprint(&arguments));
    let Some(print) = print else {
        return (409, json!({"error": unknown_sentence(Unknown::Changed)}));
    };
    let caller = match window::take(&spawn, &print) {
        Ok(caller) => caller,
        Err(why) => return (409, json!({"error": unknown_sentence(why)})),
    };
    let Some(guard) = crate::code::guard::guard_of_run(&caller.run_id) else {
        return (409, json!({"error": oracle::Error::NoBudget.sentence()}));
    };
    let author = super::author::of(&caller.run_id).unwrap_or_default();
    // The caller's sessions, and the run's other sessions: a secret read in
    // any of them sends the question to a TEE only.
    let mut sessions = caller.lineage.clone();
    sessions.extend(crate::code::service::sessions_of(&caller.run_id));
    let operator = super::transport::installed();
    match oracle::ask(
        operator.as_ref(),
        &caller.run_id,
        &guard,
        &author,
        &sessions,
        &request,
    )
    .await
    {
        Ok(answer) => (
            200,
            json!({
                "text": answer.text,
                "model": answer.model,
                "cost_usd": answer.cost_usd,
                "passed_over": answer.skipped,
                "label": answer.label,
            }),
        ),
        Err(error) => (422, json!({"error": error.sentence()})),
    }
}

fn unknown_sentence(why: Unknown) -> String {
    match why {
        Unknown::None => crate::tr!(
            "The oracle could not tell which run is asking, so it asked nothing and charged nothing. Try the question again."
        ),
        Unknown::Changed => crate::tr!(
            "This question is not the one the oracle's call began with, so the oracle asked nothing and charged nothing. Ask it again as you wrote it."
        ),
        Unknown::Several => crate::tr!(
            "Several oracle questions are open at once, so the oracle cannot tell which run each belongs to. Ask them one at a time."
        ),
    }
}
