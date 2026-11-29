//! The spec's proposer (lot C8.4, ADR-0146): one model, in Carpe Diem's
//! TEE, on the `/v1` rail, asked once when the person asks for it.
//!
//! The transcript goes to that model only, between the tags of a nonce,
//! each turn numbered so the model cites turns rather than times (the app
//! owns the clock, ADR-0027), and each turn and the note's title through
//! the house's masker first (`spec::mask_said`, second pass, M2): a key, a
//! token, a cloud key or a key spelled out never leaves the device. The folder's outline goes with it, names only
//! and no secret file. A failure proposes nothing: no other model is tried
//! and no part of a reply is kept (fail closed).

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use super::spec::{Item, Spec};
use crate::domain::types::AppError;
use crate::longform::chunk::Turn;

/// The one model a spec is asked of: end-to-end encrypted, in a TEE.
pub const MEETING_SPEC_MODEL: &str = "e2ee-deepseek-v4-1-flash-1017";
/// The prompt's version, kept on every proposal.
pub const MEETING_SPEC_PROMPT_VERSION: &str = "meeting-spec-v1";
/// How long the model is waited for.
pub const PROPOSE_TIMEOUT: Duration = Duration::from_secs(90);
/// The longest transcript one spec reads, in characters: past it, the
/// person is told so, never handed a spec of its first part.
pub const MAX_TRANSCRIPT_CHARS: usize = 80_000;

const SYSTEM: &str = include_str!("prompt.md");

/// What the model is asked.
#[derive(Clone, Debug)]
pub struct Prompt {
    pub system: String,
    pub user: String,
    pub nonce: String,
}

fn inert(text: &str) -> String {
    text.replace('<', "\u{2039}").replace('>', "\u{203a}")
}

/// The prompt for `turns` of the meeting titled `title`, with the folder's
/// `outline` (already without secret files).
#[must_use]
pub fn prompt(title: &str, turns: &[Turn], outline: &[String], nonce: &str) -> Prompt {
    let mut user = format!(
        "The note is titled: {}\n\n",
        inert(&super::spec::mask_said(title))
    );
    user.push_str(&format!("<meeting id=\"{nonce}\">\n"));
    // Each turn through the masker, over a window of two turns (third
    // pass, b3: a key cut over two turns).
    for (turn, text) in turns.iter().zip(super::spec::mask_turns(turns)) {
        user.push_str(&format!("[t:{}] {}\n", turn.index, inert(&text)));
    }
    user.push_str(&format!("</meeting id=\"{nonce}\">\n\n"));
    user.push_str(&format!("<files id=\"{nonce}\">\n"));
    for (index, file) in outline.iter().enumerate() {
        user.push_str(&format!("[f:{index}] {}\n", inert(file)));
    }
    user.push_str(&format!("</files id=\"{nonce}\">\n\n"));
    user.push_str("Reply with the JSON object only.");
    Prompt {
        system: SYSTEM.replace("NONCE", nonce),
        user,
        nonce: nonce.to_string(),
    }
}

/// The request body: always the one model, temperature 0.
#[must_use]
pub fn body(prompt: &Prompt) -> serde_json::Value {
    serde_json::json!({
        "model": MEETING_SPEC_MODEL,
        "messages": [
            {"role": "system", "content": prompt.system},
            {"role": "user", "content": prompt.user},
        ],
        "temperature": 0,
        "max_tokens": 2000,
        "reasoning_effort": "low",
        "stream": false,
        "venice_parameters": {"enable_web_search": "off"},
    })
}

/// A reply that is not one object of the schema.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unread;

fn exactly(object: &serde_json::Map<String, serde_json::Value>, keys: &[&str]) -> bool {
    object.len() == keys.len() && keys.iter().all(|key| object.contains_key(*key))
}

fn items(value: &serde_json::Value) -> Result<Vec<Item>, Unread> {
    let list = value.as_array().ok_or(Unread)?;
    let mut out = Vec::new();
    for item in list {
        let object = item.as_object().ok_or(Unread)?;
        if !exactly(object, &["text", "turns"]) {
            return Err(Unread);
        }
        let text = object["text"].as_str().ok_or(Unread)?.to_string();
        let turns = object["turns"]
            .as_array()
            .ok_or(Unread)?
            .iter()
            .map(|turn| {
                turn.as_u64()
                    .and_then(|turn| usize::try_from(turn).ok())
                    .ok_or(Unread)
            })
            .collect::<Result<Vec<_>, _>>()?;
        out.push(Item { text, turns });
    }
    Ok(out)
}

/// The spec a reply proposes: exactly the schema's keys, files read as the
/// outline's numbers (a number it did not give names nothing).
pub fn parse(content: &str, outline: &[String]) -> Result<Spec, Unread> {
    let content = content.trim();
    let content = content
        .strip_prefix("```json")
        .or_else(|| content.strip_prefix("```"))
        .and_then(|inner| inner.strip_suffix("```"))
        .unwrap_or(content);
    let value: serde_json::Value = serde_json::from_str(content.trim()).map_err(|_| Unread)?;
    let object = value.as_object().ok_or(Unread)?;
    if !exactly(
        object,
        &[
            "title",
            "decisions",
            "constraints",
            "acceptance",
            "questions",
            "files",
        ],
    ) {
        return Err(Unread);
    }
    let files = object["files"]
        .as_array()
        .ok_or(Unread)?
        .iter()
        .map(|file| file.as_u64().ok_or(Unread))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .filter_map(|index| outline.get(usize::try_from(index).ok()?).cloned())
        .collect();
    Ok(Spec {
        title: object["title"].as_str().ok_or(Unread)?.to_string(),
        decisions: items(&object["decisions"])?,
        constraints: items(&object["constraints"])?,
        acceptance: items(&object["acceptance"])?,
        questions: items(&object["questions"])?,
        files,
    })
}

/// A reply of the proposer.
#[derive(Clone, Debug, Default)]
pub struct Reply {
    pub content: String,
    pub cost_usd: f64,
    pub model: String,
}

/// Why the proposer did not answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    NoKey,
    Unreachable,
    Timeout,
    /// The operator no longer serves the model: no other is tried.
    ModelRefused,
    Status(u16),
    Unreadable,
}

impl Failure {
    /// What the person is told, as an error whose sentence the catalog
    /// translates. Nothing was proposed, whatever the failure.
    #[must_use]
    pub fn error(self) -> AppError {
        match self {
            Self::NoKey => AppError::new(
                "code_meeting_unanswered",
                "Add your Carpe Diem key in Settings to propose a spec.",
            ),
            Self::Unreachable | Self::Timeout => AppError::new(
                "code_meeting_unanswered",
                "Carpe Diem could not be reached, so no spec was proposed. Try again.",
            ),
            Self::ModelRefused => AppError::new(
                "code_meeting_model_refused",
                "Carpe Diem no longer serves the model meeting specs use, so no spec was proposed. No other model was tried.",
            ),
            Self::Status(_) => AppError::new(
                "code_meeting_unanswered",
                "The model did not answer, so no spec was proposed. Try again.",
            ),
            Self::Unreadable => AppError::new(
                "code_meeting_unanswered",
                "The model's answer could not be read as a spec, so nothing was proposed. Try again.",
            ),
        }
    }
}

pub type Proposed<'a> = Pin<Box<dyn Future<Output = Result<Reply, Failure>> + Send + 'a>>;

/// Something that answers a spec's prompt.
pub trait Proposer: Send + Sync + 'static {
    fn propose<'a>(&'a self, prompt: &'a Prompt) -> Proposed<'a>;
}

/// The proposer on Carpe Diem, with the person's key.
pub struct CarpeProposer {
    credentials: Box<crate::code::auto::judge::Credentials>,
}

impl CarpeProposer {
    /// The app's: the person's key and base, read when it proposes.
    #[must_use]
    pub fn app() -> Arc<dyn Proposer> {
        Arc::new(Self {
            credentials: Box::new(crate::carpe_diem::settings::credentials),
        })
    }
}

impl Proposer for CarpeProposer {
    fn propose<'a>(&'a self, prompt: &'a Prompt) -> Proposed<'a> {
        Box::pin(async move {
            let Some((base, key)) = (self.credentials)() else {
                return Err(Failure::NoKey);
            };
            // `/v1` only: the operator's TEE route, never `/router`.
            let Some(url) = crate::code::auto::judge::endpoint(&base) else {
                return Err(Failure::Unreachable);
            };
            let client = crate::http_client::credentialed(PROPOSE_TIMEOUT)
                .build()
                .map_err(|_| Failure::Unreachable)?;
            let request = body(prompt);
            let request_bytes = request.to_string().len() as u64;
            let started = std::time::Instant::now();
            let sent = client
                .post(&url)
                .bearer_auth(key.expose_str())
                .json(&request)
                .send()
                .await;
            // A direct call joins the egress ledger (ADR-0043): its shape,
            // never what it carried.
            crate::egress_ledger::record(crate::egress_ledger::EgressEntry {
                at: chrono::Utc::now().to_rfc3339(),
                host: reqwest::Url::parse(&url)
                    .ok()
                    .and_then(|url| url.host_str().map(str::to_string))
                    .unwrap_or_default(),
                purpose: "code meeting spec".to_string(),
                method: "POST".to_string(),
                request_bytes,
                response_bytes: 0,
                status: sent.as_ref().ok().map(|r| r.status().as_u16()),
                duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                model: Some(MEETING_SPEC_MODEL.to_string()),
                note_id: None,
            });
            let response = sent.map_err(|error| {
                if error.is_timeout() {
                    Failure::Timeout
                } else {
                    Failure::Unreachable
                }
            })?;
            let status = response.status();
            if !status.is_success() {
                let code = status.as_u16();
                let said = response.bytes().await.unwrap_or_default();
                let said = String::from_utf8_lossy(&said[..said.len().min(8192)]);
                if crate::code::auto::judge::model_refused(code, &said, MEETING_SPEC_MODEL) {
                    return Err(Failure::ModelRefused);
                }
                return Err(Failure::Status(code));
            }
            let billed = crate::code::auto::judge::billed_micro(response.headers());
            let value: serde_json::Value =
                response.json().await.map_err(|_| Failure::Unreadable)?;
            let reply = crate::code::auto::judge::reply_of(&crate::code::auto::judge::with_billed(
                value, billed,
            ))
            .ok_or(Failure::Unreadable)?;
            Ok(Reply {
                content: reply.content,
                cost_usd: reply.cost_usd,
                model: MEETING_SPEC_MODEL.to_string(),
            })
        })
    }
}

/// The transcript's length, for the bound.
#[must_use]
pub fn transcript_chars(turns: &[Turn]) -> usize {
    turns.iter().map(|turn| turn.text.chars().count()).sum()
}

#[cfg(test)]
#[path = "propose_tests.rs"]
mod tests;
