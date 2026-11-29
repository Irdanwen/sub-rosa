//! The Studio's one paid request for a code run (lot C8.9, ADR-0148): the
//! price read from the operator's public table, and the picture asked of
//! exactly the model the person saw on the card.
//!
//! - **No fallback.** A model the table does not price, a model of the
//!   wrong kind (an edit model for a picture from nothing, a picture model
//!   for an edit), a refusal, an error: said, and nothing else is tried.
//! - **A gesture, in the types.** [`make`] takes the person's
//!   [`PersonGesture`]: nothing reaches the operator's paid routes without
//!   one, and only the window's Generate makes one
//!   (`studio::commands::code_studio_answer`).
//! - **The cost is the operator's.** The `x-carpe-cost-usdc-micro` header
//!   when it comes; otherwise the quote, on a success, on a server error or
//!   when the line was cut after the request left (the operator may have
//!   charged, and the answer says so); a request it refused (4xx) or never
//!   received (the connection was refused) is not charged.
//! - **Nothing the operator wrote reaches the agent** (ADR-0148, second
//!   pass). An error is returned as a code and a status in a sentence of the
//!   app's; the operator's own words (an error body, a model id outside a
//!   plain shape, a transport error) go to the local log, never to the
//!   model.
//! - **Where every Studio request leaves.** The media proxy's client
//!   (`carpe_diem::media`, the declared egress), protected mode's guard
//!   (ADR-0084), the key read from the keychain at the line that sends it.

use base64::Engine as _;
use serde_json::{json, Value};

use crate::code::auto::authority::PersonGesture;
use crate::redacted::Redacted;

/// The largest answer read from the operator.
const MAX_ANSWER_BYTES: usize = 24 * 1024 * 1024;
/// The header the operator states a request's cost in.
pub const COST_HEADER: &str = "x-carpe-cost-usdc-micro";

/// Where the Studio's requests go, and with which key.
#[derive(Clone)]
pub struct Operator {
    /// The stored base (`…/v1` or `…/router`).
    pub base: String,
    pub key: Redacted<String>,
}

#[cfg(test)]
static FOR_TESTS: std::sync::Mutex<Option<Operator>> = std::sync::Mutex::new(None);

/// Tests only: the operator the Studio talks to (a local fake).
#[cfg(test)]
pub fn set_for_tests(operator: Operator) {
    *FOR_TESTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(operator);
}

/// The operator of the stored key. A key that is not Carpe Diem's has no
/// price table for a code run to quote from: refused.
pub fn current() -> Result<Operator, String> {
    #[cfg(test)]
    if let Some(operator) = FOR_TESTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
    {
        return Ok(operator);
    }
    let Some((base, key)) = crate::carpe_diem::settings::credentials() else {
        return Err(
            "No Carpe Diem key is stored in Sub Rosa, so the Studio cannot be asked.".into(),
        );
    };
    if !key.expose_str().starts_with("cdm_") {
        return Err("The Studio of a code run is priced and paid through Carpe Diem; the stored key is not a Carpe Diem key.".into());
    }
    Ok(Operator { base, key })
}

/// The operator's kind for a picture from nothing, and for an edit.
pub const GENERATE_KIND: &str = "image";
pub const EDIT_KIND: &str = "imageEdit";

/// One priced model of the table.
#[derive(Clone, Debug, PartialEq)]
pub struct Priced {
    pub model: String,
    pub kind: String,
    pub usd: f64,
}

/// The table's media models, from its `fixedCost` section.
fn priced(table: &Value) -> Vec<Priced> {
    table
        .get("fixedCost")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let usd = entry
                .get("costUsd")
                .and_then(Value::as_f64)
                .or_else(|| entry.get("costCredits")?.as_f64().map(|c| c / 100.0))?;
            Some(Priced {
                model: entry.get("model")?.as_str()?.to_string(),
                kind: entry.get("type")?.as_str()?.to_string(),
                usd,
            })
            .filter(|p| p.usd.is_finite() && p.usd > 0.0)
        })
        .collect()
}

/// Whether a model id of the operator's table may be repeated to the agent:
/// a plain id (letters, digits, `.`, `_`, `:`, `-`, at most 64), never a
/// sentence. A table is the operator's text: only what has the shape of an
/// id leaves it.
#[must_use]
pub fn plain_model_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'))
}

/// The price of `model` for `kind`, or why it has none: the cheapest of
/// that kind named, so the agent can choose one (never chosen for it).
pub fn price_of(table: &Value, model: &str, kind: &str) -> Result<f64, String> {
    let all = priced(table);
    if let Some(found) = all.iter().find(|p| p.model == model) {
        if found.kind == kind {
            return Ok(found.usd);
        }
        // The kind is the operator's word: named only when it is one of ours.
        let said = match found.kind.as_str() {
            GENERATE_KIND | EDIT_KIND => found.kind.as_str(),
            _ => "different",
        };
        return Err(format!(
            "{model} is a {said} model; this request needs a {kind} model."
        ));
    }
    let mut same: Vec<&Priced> = all
        .iter()
        .filter(|p| p.kind == kind && plain_model_id(&p.model))
        .collect();
    same.sort_by(|a, b| a.usd.total_cmp(&b.usd));
    let named: Vec<String> = same
        .iter()
        .take(10)
        .map(|p| format!("{} (${:.4})", p.model, p.usd))
        .collect();
    Err(format!(
        "{model} has no published price for a {kind} model, so it is not used. Choose one of: {}.",
        named.join(", ")
    ))
}

/// The operator's price table (public, no key).
pub async fn table(operator: &Operator) -> Result<Value, String> {
    let url = format!(
        "{}/pricing",
        crate::carpe_diem::settings::operator_root_of(&operator.base)
    );
    let response = crate::carpe_diem::media::media_http_client()
        .get(&url)
        .send()
        .await
        .map_err(|error| {
            tracing::warn!(%error, "studio: the price table could not be read");
            "the price table could not be read".to_string()
        })?;
    if !response.status().is_success() {
        return Err(format!(
            "the price table could not be read (status {})",
            response.status().as_u16()
        ));
    }
    response.json::<Value>().await.map_err(|error| {
        tracing::warn!(%error, "studio: the price table is not readable");
        "the price table could not be read".to_string()
    })
}

/// The tier the operator's catalog gives `model` (`standard`, `premium`),
/// or `None` when it cannot be read: never guessed. A `standard` picture
/// carries the operator's watermark (measured on the gate's run, lot C8.9:
/// `hide_watermark` did not lift it), which an icon a person ships cannot.
pub async fn tier(operator: &Operator, model: &str) -> Option<String> {
    let url = format!(
        "{}/models",
        crate::carpe_diem::settings::catalog_base_url_of(&operator.base)
    );
    let response = crate::carpe_diem::media::media_http_client()
        .get(&url)
        .bearer_auth(operator.key.expose_str())
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let catalog = response.json::<Value>().await.ok()?;
    tier_in(&catalog, model)
}

/// [`tier`]'s reading of the catalog (`data` or a bare list).
#[must_use]
pub fn tier_in(catalog: &Value, model: &str) -> Option<String> {
    catalog
        .get("data")
        .unwrap_or(catalog)
        .as_array()?
        .iter()
        .find(|entry| entry.get("id").and_then(Value::as_str) == Some(model))?
        .get("tier")?
        .as_str()
        .map(str::to_string)
}

/// What one request asks.
#[derive(Clone, Debug)]
pub struct Ask {
    pub model: String,
    pub prompt: String,
    /// An edit's picture, with its media type.
    pub source: Option<(Vec<u8>, &'static str)>,
    pub quoted_usd: f64,
}

/// The route and the body the operator is sent, exactly.
#[must_use]
pub fn request(ask: &Ask) -> (&'static str, Value) {
    match &ask.source {
        None => (
            "/image/generate",
            json!({
                "model": ask.model,
                "prompt": ask.prompt,
                "variants": 1,
                "width": super::preset::ASKED_SIDE,
                "height": super::preset::ASKED_SIDE,
                "format": "png",
                "hide_watermark": true,
            }),
        ),
        Some((bytes, mime)) => (
            "/image/edit",
            json!({
                "model": ask.model,
                "prompt": ask.prompt,
                "image": format!(
                    "data:{mime};base64,{}",
                    base64::engine::general_purpose::STANDARD.encode(bytes)
                ),
            }),
        ),
    }
}

/// What the operator answered.
#[derive(Debug)]
pub struct Answer {
    /// The picture, when it made one.
    pub picture: Result<Vec<u8>, String>,
    /// What the request cost, counted in the run.
    pub cost_usd: f64,
    /// The cost is the quote, the operator stated none.
    pub estimated: bool,
    /// The request left and the operator never said what it cost, nor that
    /// it refused: it may have charged (a server error, a line cut after
    /// the send). Said to the person and to the agent.
    pub maybe_billed: bool,
}

/// The cost of an answer of `status` that stated `stated` micro-dollars.
#[must_use]
pub fn cost_of(status: u16, stated: Option<u64>, quoted: f64) -> (f64, bool) {
    match stated {
        Some(micro) => (micro as f64 / 1_000_000.0, false),
        None if (400..500).contains(&status) => (0.0, false),
        None => (quoted, true),
    }
}

/// Whether a request that left may have been charged although the operator
/// stated nothing: not an answer of success (the picture says it was made),
/// not a refusal of its own (4xx), and no cost header.
#[must_use]
pub fn may_have_billed(status: Option<u16>, stated: Option<u64>) -> bool {
    match (status, stated) {
        (_, Some(_)) => false,
        (None, None) => true,
        (Some(status), None) => !(200..500).contains(&status),
    }
}

/// The agent's sentence for an answer that was not a picture: the code and
/// the status, in words of the app's. The operator's own text is for the
/// local log (never for the model).
fn refusal_said(status: u16, bytes: &[u8]) -> String {
    let logged: String = String::from_utf8_lossy(bytes).chars().take(300).collect();
    tracing::warn!(status, answer = %logged, "studio: the operator did not make the picture");
    let (code, what) = if (400..500).contains(&status) {
        ("studio_refused", "refused the request")
    } else {
        ("studio_failed", "failed on the request")
    };
    format!("The Studio {what} (code {code}, status {status}). No other model was tried.")
}

fn picture_of(status: u16, content_type: &str, bytes: &[u8]) -> Result<Vec<u8>, String> {
    let json = serde_json::from_slice::<Value>(bytes).ok();
    if !(200..300).contains(&status) {
        return Err(refusal_said(status, bytes));
    }
    if content_type.contains("json") || json.is_some() {
        let encoded = json
            .as_ref()
            .and_then(crate::carpe_diem::media::image_result)
            .ok_or_else(|| {
                let logged: String = String::from_utf8_lossy(bytes).chars().take(300).collect();
                tracing::warn!(answer = %logged, "studio: an answer without a picture");
                "The Studio answered without a picture (code studio_no_picture). No other model was tried.".to_string()
            })?;
        let encoded = encoded.split_once("base64,").map_or(encoded, |(_, b)| b);
        return base64::engine::general_purpose::STANDARD
            .decode(encoded.trim())
            .map_err(|_| "The Studio's picture could not be read.".to_string());
    }
    Ok(bytes.to_vec())
}

/// Asks the operator for the picture, once, with the model asked: the
/// person's gesture is the only way here.
pub async fn make(_gesture: &PersonGesture, operator: &Operator, ask: &Ask) -> Answer {
    let (path, body) = request(ask);
    let failed = |message: String| Answer {
        picture: Err(message),
        cost_usd: 0.0,
        estimated: false,
        maybe_billed: false,
    };
    // Protected mode applies here as on every Studio request (ADR-0084).
    let guarded = match crate::protected_mode::guard_media_request(path, Some(&body)) {
        Ok(guarded) => guarded.unwrap_or(body),
        Err(error) => return failed(error.message),
    };
    let url = format!(
        "{}{path}",
        crate::carpe_diem::settings::catalog_base_url_of(&operator.base)
    );
    let response = match crate::carpe_diem::media::media_http_client()
        .post(&url)
        .bearer_auth(operator.key.expose_str())
        .json(&guarded)
        .send()
        .await
    {
        Ok(response) => response,
        // A connection that was never made, or a request never built:
        // nothing left, nothing was charged. Any other failure came after
        // the request was on its way (a timeout, a line cut while the
        // operator worked): the operator may have charged.
        Err(error) => {
            tracing::warn!(%error, "studio: the request to the operator failed");
            if error.is_connect() || error.is_builder() {
                return failed(
                    "The Studio could not be reached (code studio_unreachable): nothing was sent and nothing was charged. No other model was tried."
                        .into(),
                );
            }
            return Answer {
                picture: Err("The answer of the Studio never came (code studio_cut): the request had left, so the operator may have charged for it, and the quoted price is counted in the run's budget. No other model was tried.".into()),
                cost_usd: ask.quoted_usd,
                estimated: true,
                maybe_billed: true,
            };
        }
    };
    let status = response.status().as_u16();
    let stated = response
        .headers()
        .get(COST_HEADER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok());
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let (cost_usd, estimated) = cost_of(status, stated, ask.quoted_usd);
    let maybe_billed = may_have_billed(Some(status), stated);
    let bytes = match response.bytes().await {
        Ok(bytes) if bytes.len() <= MAX_ANSWER_BYTES => bytes,
        Ok(_) => {
            return Answer {
                picture: Err("The Studio's answer is too large to read.".into()),
                cost_usd,
                estimated,
                maybe_billed,
            }
        }
        Err(error) => {
            tracing::warn!(%error, "studio: the answer could not be read");
            return Answer {
                picture: Err(
                    "The Studio's answer could not be read (code studio_unreadable).".into(),
                ),
                cost_usd,
                estimated,
                maybe_billed: estimated,
            };
        }
    };
    let picture = picture_of(status, &content_type, &bytes).map_err(|said| {
        if maybe_billed {
            format!("{said} The operator gave no cost: it may have charged the quoted price, which is counted in the run's budget.")
        } else {
            said
        }
    });
    Answer {
        picture,
        cost_usd,
        estimated,
        maybe_billed,
    }
}
