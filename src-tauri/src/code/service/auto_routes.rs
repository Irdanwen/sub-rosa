//! The auto mode's routes of the code service (lot C8.1, ADR-0141): the
//! judge's answer for a ticket the rules' answer carried, the results the
//! plugin reports as the judge's context, an approved write the app serves,
//! and the runtime's own approval in Auto. Behind the same spawn-bound
//! tokens as a rule's question, for a run the asker may act on (moved out
//! of `mod.rs` for the file-size ratchet, merge of C8.1).

use serde_json::json;

use super::{http, lineage_of, lookup, may_act, may_act_on, spawn_facts};

/// The runtime's own approval of a call, in Auto (lot C8.1, pass 3): the
/// call's rules question as the plugin sent it, and the runtime's reason.
#[derive(serde::Deserialize)]
struct RuntimeApproval {
    question: crate::code::rules::Ask,
    #[serde(default)]
    description: String,
}

/// The answer to `path`, one of the auto mode's four routes.
pub(super) async fn route(
    path: &str,
    request: &http::Request,
    own_token: &str,
) -> (u16, serde_json::Value) {
    #[derive(serde::Deserialize)]
    struct Judge {
        session_id: String,
        #[serde(default)]
        lineage: Vec<String>,
        ticket: String,
    }
    let (session_id, lineage) = if path == "/auto/serve" {
        match serde_json::from_slice::<crate::code::auto::lock::ServeWrite>(&request.body) {
            Ok(asked) => (asked.session_id, Vec::new()),
            Err(_) => return (400, json!({"error": "a write names its call"})),
        }
    } else if path == "/auto/runtime" {
        match serde_json::from_slice::<RuntimeApproval>(&request.body) {
            Ok(asked) => (
                asked.question.session_id.clone(),
                asked.question.lineage.clone(),
            ),
            Err(_) => return (400, json!({"error": "an approval names its call"})),
        }
    } else if path == "/auto/judge" {
        match serde_json::from_slice::<Judge>(&request.body) {
            Ok(asked) => (asked.session_id, asked.lineage),
            Err(_) => return (400, json!({"error": "a judge's question names a ticket"})),
        }
    } else {
        match serde_json::from_slice::<crate::code::auto::Observed>(&request.body) {
            Ok(seen) => (seen.session_id, seen.lineage),
            Err(_) => return (400, json!({"error": "an observation names its session"})),
        }
    };
    let lineage = lineage_of(&session_id, &lineage);
    let (allowed, run_id, folder) = match lookup(&lineage) {
        Some(run) => (
            may_act(request, own_token, &run, false).await,
            run.run_id.clone(),
            Some(run.folder().to_path_buf()),
        ),
        None => match crate::code::guard::run_following(&lineage) {
            Some(run_id) => (
                may_act_on(request, own_token, &run_id, None, false).await,
                run_id,
                spawn_facts(request, own_token).1,
            ),
            None => return (200, json!({"tracked": false, "action": "unknown"})),
        },
    };
    if !allowed {
        return (200, json!({"tracked": false, "action": "unknown"}));
    }
    if path == "/auto/serve" {
        // An approved edit of a locked check, written by the app
        // (lot C8.1): only the one the floor sent to the person.
        let (Ok(asked), Some(folder)) = (
            serde_json::from_slice::<crate::code::auto::lock::ServeWrite>(&request.body),
            folder,
        ) else {
            return (200, json!({"error": "no folder"}));
        };
        // Pass 10: a write of the run's scratch folder, first.
        if let Some(served) = crate::code::auto::lock::serve_workdir_write(&run_id, &asked) {
            return match served {
                Ok(written) => (200, json!({"written": written})),
                Err(error) => (200, json!({"error": error})),
            };
        }
        return match crate::code::auto::lock::serve_write(&run_id, &folder, &asked) {
            Ok(written) => (200, json!({"written": written})),
            Err(error) => (200, json!({"error": error})),
        };
    }
    if path == "/auto/observe" {
        let mut answer = json!({"tracked": true});
        if let Ok(seen) = serde_json::from_slice::<crate::code::auto::Observed>(&request.body) {
            // The person's message coming back: what the app added
            // to what they typed (an inclusion, a skill, the
            // project's block) is the plugin's to scan and report as
            // a piece of its own (pass 3, N1).
            if let Some(rest) = crate::code::auto::observe(&run_id, &seen) {
                answer["person"] = json!(true);
                answer["rest"] = json!(rest
                    .chars()
                    .take(crate::code::auto::MAX_OBSERVED_CHARS)
                    .collect::<String>());
            }
        }
        return (200, answer);
    }
    if path == "/auto/runtime" {
        // The runtime's own approval of a call the rules let
        // through, in Auto (pass 3): the judge answers it.
        let Ok(asked) = serde_json::from_slice::<RuntimeApproval>(&request.body) else {
            return (400, json!({"error": "an approval names its call"}));
        };
        let verdict = crate::code::auto::arbiter::judge_runtime(
            &run_id,
            &lineage,
            folder,
            &asked.question,
            &asked.description.chars().take(400).collect::<String>(),
        )
        .await;
        return (200, json!({"tracked": true, "verdict": verdict}));
    }
    let Ok(asked) = serde_json::from_slice::<Judge>(&request.body) else {
        return (400, json!({"error": "a judge's question names a ticket"}));
    };
    (
        200,
        crate::code::auto::arbiter::judge(&asked.ticket, &session_id, &lineage).await,
    )
}
