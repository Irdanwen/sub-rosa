//! The `/structure/oracle` route: the `ask_oracle` tool's call, behind the
//! folder token. The run it is charged to is the one live run of that
//! folder; zero or several is a refusal that says so (a folder token names
//! no run).

use std::path::Path;

use serde_json::{json, Value};

use super::oracle::{self, Request};

/// The one live run whose folder is `folder`.
fn run_of(folder: &Path) -> Result<String, String> {
    let wanted = folder.canonicalize().unwrap_or_else(|_| folder.to_path_buf());
    let mut found: Vec<String> = crate::code::service::live_run_ids()
        .into_iter()
        .filter(|id| {
            crate::code::service::run_by_id(id).is_some_and(|run| {
                run.folder().canonicalize().unwrap_or_else(|_| run.folder().to_path_buf())
                    == wanted
            })
        })
        .collect();
    found.sort();
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => Err(crate::tr!("The oracle needs a run in this folder, and none is live.")),
        _ => Err(crate::tr!(
            "Several runs are live in this folder, so the oracle cannot tell which budget to count the question against."
        )),
    }
}

/// Answers one question of the oracle for the run of `folder`.
pub async fn ask(folder: &Path, raw: &[u8]) -> (u16, Value) {
    let request: Request = match serde_json::from_slice(raw) {
        Ok(request) => request,
        Err(error) => return (400, json!({"error": format!("bad request: {error}")})),
    };
    let run_id = match run_of(folder) {
        Ok(id) => id,
        Err(why) => return (409, json!({"error": why})),
    };
    let Some(guard) = crate::code::guard::guard_of_run(&run_id) else {
        return (409, json!({"error": oracle::Error::NoBudget.sentence()}));
    };
    let author = super::author::of(&run_id).unwrap_or_default();
    let sessions = crate::code::service::sessions_of(&run_id);
    let operator = super::transport::installed();
    match oracle::ask(operator.as_ref(), &run_id, &guard, &author, &sessions, &request).await {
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
