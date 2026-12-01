//! The two calls the wiki makes (lot C8.3, ADR-0144): a chat completion on
//! Carpe Diem's `/v1` rail, the route its TEE models are served on, never
//! `/router`; and BGE-M3 vectors through the direct `/embeddings` call
//! (ADR-0008's pattern, as memory and "Ask your notes" make it, never the
//! sidecar). Both join the egress ledger with the shape of the request,
//! never its text. A test hands fakes that record what they were sent.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

pub use crate::code::auto::judge::{Credentials, Reply};

/// The model that reads the repository and answers about it: one listed
/// with TEE attestation, chosen by the measure of ADR-0144.
pub const WIKI_MODEL: &str = "e2ee-glm-5-3-flash";
/// The embedding model (the one memory and the notes use).
pub const EMBEDDING_MODEL: &str = "text-embedding-bge-m3";
const CHAT_TIMEOUT: Duration = Duration::from_secs(120);
const EMBED_TIMEOUT: Duration = Duration::from_secs(45);
/// Embedding price per million tokens on 2026-11-27, doubled as a margin,
/// for the cost a reply does not report.
const EMBED_USD_PER_M: f64 = 0.0825 * 2.0;

pub type Answered<'a> = Pin<Box<dyn Future<Output = Result<Reply, String>> + Send + 'a>>;
pub type Embedded<'a> =
    Pin<Box<dyn Future<Output = Result<(Vec<Vec<f32>>, f64), String>> + Send + 'a>>;

/// Something that completes a prompt.
pub trait Reader: Send + Sync {
    fn complete<'a>(&'a self, system: &'a str, user: &'a str, max_tokens: u32) -> Answered<'a>;
    /// The model it asks, as the wiki records it.
    fn model(&self) -> String;
}

/// Something that turns texts into vectors, in input order, with the cost.
pub trait Embedder: Send + Sync {
    fn embed<'a>(&'a self, texts: &'a [String]) -> Embedded<'a>;
}

/// The reader on Carpe Diem.
pub struct CarpeReader {
    pub credentials: Box<Credentials>,
    pub model: String,
}

/// The embedder on Carpe Diem.
pub struct CarpeEmbedder {
    pub credentials: Box<Credentials>,
}

fn host_of(url: &str) -> String {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_string))
        .unwrap_or_default()
}

fn ledger(
    url: &str,
    purpose: &str,
    model: &str,
    request_bytes: u64,
    status: Option<u16>,
    started: std::time::Instant,
) {
    crate::egress_ledger::record(crate::egress_ledger::EgressEntry {
        at: chrono::Utc::now().to_rfc3339(),
        host: host_of(url),
        purpose: purpose.to_string(),
        method: "POST".to_string(),
        request_bytes,
        response_bytes: 0,
        status,
        duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        model: Some(model.to_string()),
        note_id: None,
    });
}

/// The `/v1` request body of a completion.
#[must_use]
pub fn chat_body(model: &str, system: &str, user: &str, max_tokens: u32) -> serde_json::Value {
    serde_json::json!({
        "model": model,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": user},
        ],
        "temperature": 0.1,
        "max_tokens": max_tokens,
        "reasoning_effort": "low",
        "stream": false,
    })
}

impl Reader for CarpeReader {
    fn model(&self) -> String {
        self.model.clone()
    }

    fn complete<'a>(&'a self, system: &'a str, user: &'a str, max_tokens: u32) -> Answered<'a> {
        Box::pin(async move {
            let (base, key) = (self.credentials)().ok_or("no key")?;
            // The `/v1` rail, whatever the base names (`/router` included).
            let url = crate::code::auto::judge::endpoint(&base).ok_or("no TEE endpoint")?;
            let client = crate::http_client::credentialed(CHAT_TIMEOUT)
                .build()
                .map_err(|error| error.to_string())?;
            let body = chat_body(&self.model, system, user, max_tokens);
            let request_bytes = body.to_string().len() as u64;
            let started = std::time::Instant::now();
            let sent = client
                .post(&url)
                .bearer_auth(key.expose_str())
                .json(&body)
                .send()
                .await;
            ledger(
                &url,
                "code wiki",
                &self.model,
                request_bytes,
                sent.as_ref().ok().map(|r| r.status().as_u16()),
                started,
            );
            let response = sent.map_err(|error| error.to_string())?;
            let status = response.status();
            if !status.is_success() {
                return Err(format!("status {}", status.as_u16()));
            }
            let billed = crate::code::auto::judge::billed_micro(response.headers());
            let value: serde_json::Value =
                response.json().await.map_err(|error| error.to_string())?;
            let value = crate::code::auto::judge::with_billed(value, billed);
            // A reply billed with no message (its reasoning took every
            // token) is an empty reply that cost what it cost, never a
            // failure that cost nothing (second pass, B1).
            Ok(
                crate::code::auto::judge::reply_of(&value).unwrap_or_else(|| {
                    let (cost_usd, estimated) = crate::code::auto::judge::usd_of(&value);
                    Reply {
                        cost_usd,
                        estimated,
                        ..Reply::default()
                    }
                }),
            )
        })
    }
}

/// The `/v1/embeddings` address of the operator whose base is `base`.
#[must_use]
pub fn embeddings_url(base: &str) -> Option<String> {
    crate::code::auto::judge::endpoint(base)
        .map(|chat| chat.replace("/chat/completions", "/embeddings"))
}

impl Embedder for CarpeEmbedder {
    fn embed<'a>(&'a self, texts: &'a [String]) -> Embedded<'a> {
        Box::pin(async move {
            let (base, key) = (self.credentials)().ok_or("no key")?;
            let url = embeddings_url(&base).ok_or("no endpoint")?;
            let client = crate::http_client::credentialed(EMBED_TIMEOUT)
                .build()
                .map_err(|error| error.to_string())?;
            let body = serde_json::json!({
                "model": EMBEDDING_MODEL,
                "input": texts,
                "encoding_format": "float",
            });
            let request_bytes = body.to_string().len() as u64;
            let started = std::time::Instant::now();
            let sent = client
                .post(&url)
                .bearer_auth(key.expose_str())
                .json(&body)
                .send()
                .await;
            ledger(
                &url,
                "embeddings",
                EMBEDDING_MODEL,
                request_bytes,
                sent.as_ref().ok().map(|r| r.status().as_u16()),
                started,
            );
            let response = sent.map_err(|error| error.to_string())?;
            if !response.status().is_success() {
                return Err(format!("status {}", response.status().as_u16()));
            }
            let billed = crate::code::auto::judge::billed_micro(response.headers());
            let value: serde_json::Value =
                response.json().await.map_err(|error| error.to_string())?;
            let vectors = vectors_of(&value).ok_or("no vectors")?;
            if vectors.len() != texts.len() {
                return Err("vectors do not match the inputs".to_string());
            }
            let cost = billed.map_or_else(
                || {
                    let tokens = value
                        .pointer("/usage/prompt_tokens")
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or_else(|| texts.iter().map(|t| t.len() as u64 / 3).sum());
                    tokens as f64 * EMBED_USD_PER_M / 1_000_000.0
                },
                |micro| micro as f64 / 1_000_000.0,
            );
            Ok((vectors, cost))
        })
    }
}

/// The vectors of an `/embeddings` reply, in input order.
#[must_use]
pub fn vectors_of(value: &serde_json::Value) -> Option<Vec<Vec<f32>>> {
    let mut indexed: Vec<(usize, Vec<f32>)> = value
        .get("data")?
        .as_array()?
        .iter()
        .filter_map(|entry| {
            let index = entry.get("index")?.as_u64()? as usize;
            let vector: Vec<f32> = entry
                .get("embedding")?
                .as_array()?
                .iter()
                .filter_map(|v| v.as_f64().map(|v| v as f32))
                .collect();
            (!vector.is_empty()).then_some((index, vector))
        })
        .collect();
    indexed.sort_by_key(|(index, _)| *index);
    Some(indexed.into_iter().map(|(_, vector)| vector).collect())
}
