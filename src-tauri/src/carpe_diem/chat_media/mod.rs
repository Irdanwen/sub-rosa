//! The chat's Carpe Diem media set (ADR-0173): what the desktop agent's
//! `june_media` tools and the phone's general chat need from the app beyond
//! the allowlisted media proxy. One price for both shells ([`quote`]), the
//! balance read only, a voice that may be the person's own (ADR-0077), a
//! transcription through the app's own model, and a gallery picture read
//! back by name.
//!
//! The desktop reaches these as `/v1/media/<route>` on the agent's loopback
//! proxy; the phone's general chat as the `quote_media` and `media_balance`
//! tools ([`agent_tool`]). Every paid request the desktop tools add leaves
//! through here (`paid`, `speech`, `transcribe`), and none leaves unless the
//! ceiling the caller names covers the app's own price. Nothing here ever
//! offers to change the payment rail: that is the person's money.

pub mod quote;

use crate::carpe_diem::media;
use crate::domain::types::AppError;
use base64::Engine as _;
use serde_json::{json, Value};
use tauri::AppHandle;

/// The routes below, as the loopback proxy names them.
const ROUTE_PREFIX: &str = "/v1/media/";
/// A chat transcription is a clip, not a recording: beyond this the person
/// imports the file as a note, which chunks, resumes and summarises.
pub const MAX_TRANSCRIPTION_SECONDS: f64 = 600.0;
/// How many gallery pictures a listing names.
const RECENT_IMAGES: usize = 12;
/// How many models a listing names.
const LISTED_MODELS: usize = 25;
/// A source picture the operator takes (about 5 MB, 256 px a side at least).
pub const MAX_SOURCE_IMAGE_BYTES: u64 = 5 * 1024 * 1024;
pub const MIN_SOURCE_SIDE: u32 = 256;
/// The most a gallery read answers: a clip to transcribe, not a film.
const MAX_GALLERY_READ_BYTES: u64 = 32 * 1024 * 1024;
/// The catalog a quote reads may be this old: prices move daily at most.
const CATALOG_MAX_AGE: std::time::Duration = std::time::Duration::from_secs(300);

/// What the agent reads after a balance: the figure is the person's, and so
/// is the decision to move money.
pub const BALANCE_NOTE: &str = "Read only. Report the balance when asked or before a large spend. Never suggest switching the payment rail or topping up: that decision is the user's, in Settings.";

fn failure(status: u16, message: impl Into<String>) -> (u16, Value) {
    (status, json!({ "error": { "message": message.into() } }))
}

fn from_error(error: AppError) -> (u16, Value) {
    let status = if error.code.starts_with("protected_mode") {
        403
    } else {
        400
    };
    failure(status, error.message)
}

/// The loopback proxy's answer for one of this module's routes, `None` for
/// any other path. Reached from the proxy's last route
/// ([`crate::personal_data::proxy_route`]), so the agent's proxy needed no
/// new arm while the 1.98.0 work held `hermes_bridge.rs`.
pub async fn proxy_route(app: &AppHandle, path: &str, body: &[u8]) -> Option<(u16, Value)> {
    let route = path.strip_prefix(ROUTE_PREFIX)?;
    if !matches!(
        route,
        "quote" | "balance" | "paid" | "speech" | "transcribe" | "voices" | "gallery"
    ) {
        return None;
    }
    let args: Value = if body.is_empty() {
        json!({})
    } else {
        match serde_json::from_slice(body) {
            Ok(args) => args,
            Err(_) => return Some(failure(400, "The request is not valid JSON.")),
        }
    };
    let answer = match route {
        "quote" => quote_route(app, &args, false).await,
        "balance" => balance().await,
        "paid" => paid(&args).await,
        "speech" => speech(app, &args).await,
        "transcribe" => transcribe(&args).await,
        "voices" => voices(app).await,
        _ => gallery_image(app, &args).await,
    };
    Some(match answer {
        Ok(value) => (200, value),
        Err(error) => from_error(error),
    })
}

/// The phone's general chat: `quote_media` and `media_balance`. `None` hands
/// any other tool back to the loop.
pub async fn agent_tool(app: &AppHandle, name: &str, args: &Value) -> Option<String> {
    let answer = match name {
        "quote_media" => quote_route(app, args, true).await,
        "media_balance" => balance().await,
        _ => return None,
    };
    Some(match answer {
        Ok(value) => value.to_string(),
        Err(error) => error.message,
    })
}

fn invalid(message: &str) -> AppError {
    AppError::new("chat_media_invalid", message)
}

/// `quote_media`: without a model, the models of a kind with their prices
/// (and, for an edit or an enlargement, the gallery's latest pictures to
/// choose sources from); with one, the price of that exact request. The
/// phone proposes a video from its prompt only, so it lists only those.
async fn quote_route(app: &AppHandle, args: &Value, phone: bool) -> Result<Value, AppError> {
    let kind = args["kind"].as_str().unwrap_or_default();
    if !quote::KINDS.contains(&kind) {
        return Err(invalid(
            "kind must be image, edit, upscale, video, music, speech or transcription.",
        ));
    }
    let mut catalog = media::recent_media_catalog(CATALOG_MAX_AGE).await?;
    if phone && kind == "video" {
        catalog.models.retain(|m| {
            !quote::does(m, "video")
                || (m.media_type == "video"
                    && crate::assistants::media_settings::prompt_video(&m.id))
        });
    }
    let requested = args["model"].as_str().map(str::trim).unwrap_or_default();
    let transcription_model = crate::providers::transcription_model();
    // A transcription is priced by its length: without one, the per-minute
    // listing is the honest answer.
    let unmeasured = kind == "transcription" && args["duration_seconds"].as_f64().is_none();
    if unmeasured || (requested.is_empty() && args["price_default"] != true) {
        let mut listed = quote::listing(&catalog, kind, LISTED_MODELS);
        if matches!(kind, "edit" | "upscale") {
            listed["recent_images"] = json!(recent_images(app).await);
        }
        if kind == "transcription" {
            // transcribe_audio runs the app's own model, chosen in Settings.
            listed["model_used"] = json!(transcription_model);
        }
        listed["note"] = json!("Spends nothing. Quote the exact request (with model) before asking the user to agree to its price.");
        return Ok(listed);
    }
    let model = if requested.is_empty() {
        quote::default_model(&catalog, kind, &transcription_model)
    } else {
        catalog
            .models
            .iter()
            .find(|m| m.id == requested && quote::does(m, kind))
    }
    .ok_or_else(|| invalid("That model is not available for this kind of work. Call quote_media with only the kind to list them."))?;
    let input = quote::QuoteInput::from_args(args);
    let multiplier = catalog.price_multiplier.unwrap_or(1.0);
    let mut priced = quote::price(model, kind, multiplier, &input);
    if kind == "video" {
        if let Some(credits) = quote_video(&model.id, args, multiplier).await {
            priced = quote::Price {
                credits: Some(credits),
                basis: "the operator's quote for these settings",
            };
        }
    }
    let mut answer = json!({
        "kind": kind,
        "model": model.id,
        "credits": priced.credits,
        "usd": priced.credits.map(|c| (c / 100.0 * 10_000.0).round() / 10_000.0),
        "basis": priced.basis,
        "spent": 0,
    });
    if kind == "edit" && input.images.unwrap_or(1) >= 2 {
        answer["route"] = json!("multi-edit");
    }
    if let Some(privacy) = &model.privacy {
        answer["privacy"] = json!(privacy);
    }
    answer["note"] = json!(match priced.credits {
        Some(_) => "Spends nothing. Tell the user this price and wait for their agreement before starting the work.",
        None => "This model publishes no price, yet it costs credits. Say so, and ask before starting the work.",
    });
    Ok(answer)
}

/// The operator's free `/video/quote` for these settings, in credits, the
/// same reading as `videoQuoteCredits` in `src/lib/studio/video-quote.ts`.
/// The phone's proposal card prices a video with it too.
pub(crate) async fn quote_video(model: &str, args: &Value, multiplier: f64) -> Option<f64> {
    let lowered = model.to_lowercase();
    if lowered.starts_with("ltx")
        || lowered.contains("video-to-video")
        || lowered.contains("video-upscale")
    {
        return None;
    }
    let mut body = json!({
        "model": model,
        "prompt": args["prompt"].as_str().filter(|p| !p.trim().is_empty()).unwrap_or("a clip"),
    });
    for field in ["duration", "aspect_ratio", "resolution"] {
        if let Some(value) = args[field].as_str().filter(|v| !v.is_empty()) {
            body[field] = json!(value);
        }
    }
    // A length given as a number is seconds: priced as asked, never as the
    // model's shortest clip.
    if let Some(seconds) = args["duration"].as_f64().filter(|s| *s > 0.0) {
        body["duration"] = json!(format!("{}s", seconds.round() as u64));
    }
    if args["audio"] == false {
        body["audio"] = json!(false);
    }
    let response = media::send("POST", "/video/quote", Some(&body))
        .await
        .ok()?;
    let answer = response.json.filter(|_| response.ok)?;
    video_quote_credits(&answer, multiplier)
}

fn video_quote_credits(answer: &Value, multiplier: f64) -> Option<f64> {
    let round_up = |credits: f64| (credits * 100.0 - 1e-9).ceil() / 100.0;
    if let Some(cost) = answer["cost_usdc"].as_f64().filter(|c| *c > 0.0) {
        return Some(round_up(cost * 100.0));
    }
    let quote = answer["quote"].as_f64().filter(|q| *q > 0.0)?;
    if answer["venice_quote_usd"].is_number() {
        Some(round_up(quote * 100.0))
    } else {
        Some(round_up(quote * 100.0 * multiplier))
    }
}

/// The gallery's latest pictures, newest first, by the name a tool takes.
async fn recent_images(app: &AppHandle) -> Vec<Value> {
    let Ok(mut entries) = media::carpe_diem_media_list_artifacts(app.clone()).await else {
        return Vec::new();
    };
    entries.retain(|entry| {
        let lowered = entry.file_name.to_lowercase();
        [".png", ".jpg", ".jpeg", ".webp"]
            .iter()
            .any(|ext| lowered.ends_with(ext))
    });
    entries.sort_by_key(|entry| std::cmp::Reverse(entry.modified_ms));
    entries
        .into_iter()
        .take(RECENT_IMAGES)
        .map(
            |entry| json!({"file_name": entry.file_name, "path": entry.path, "bytes": entry.bytes}),
        )
        .collect()
}

/// `media_balance`: what is left to spend and on which rail. Read only; the
/// switch the operator suggests when a rail runs dry is left out on purpose.
async fn balance() -> Result<Value, AppError> {
    let credits = crate::carpe_diem::settings::carpe_diem_get_credits().await?;
    let fallback = match crate::carpe_diem::settings::carpe_diem_get_billing().await {
        Ok(billing) => json!(billing.rail_fallback),
        Err(_) => Value::Null,
    };
    Ok(json!({
        "available_credits": credits.available_credits,
        "available_usd": (credits.available_credits / 100.0 * 100.0).round() / 100.0,
        "rail": credits.rail,
        "falls_back_to_other_rail": fallback,
        "note": BALANCE_NOTE,
    }))
}

/// A gallery file name: what the gallery wrote, nothing that walks out of it
/// (no separator, no drive, no parent).
pub fn safe_gallery_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 160
        && !name.contains(['/', '\\', ':'])
        && !name.contains("..")
        && !name.starts_with('.')
}

/// The bytes of a gallery picture or sound, read by name and confined to
/// the gallery, refused before reading when larger than `max_bytes`.
pub async fn read_gallery(
    app: &AppHandle,
    name: &str,
    max_bytes: u64,
) -> Result<(Vec<u8>, String), AppError> {
    let missing = || {
        AppError::new(
            "chat_media_invalid",
            "That file is not in the gallery. Use a file name the gallery lists.",
        )
    };
    if !safe_gallery_name(name) {
        return Err(missing());
    }
    let dir = media::artifacts_dir(app)?;
    let path = dir.join(name);
    if !media::is_within_gallery(&dir, &path) || !path.is_file() {
        return Err(missing());
    }
    let size = tokio::fs::metadata(&path)
        .await
        .map_err(|_| missing())?
        .len();
    if size > max_bytes {
        return Err(AppError::new(
            "chat_media_invalid",
            "That gallery file is too large to use here.",
        ));
    }
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_lowercase();
    let bytes = tokio::fs::read(&path).await.map_err(|_| missing())?;
    Ok((bytes, extension))
}

/// A source picture the operator will take: small enough to send, large
/// enough to edit. Read from its header, before anything is spent.
pub fn check_source_image(bytes: &[u8]) -> Result<(), AppError> {
    if bytes.len() as u64 > MAX_SOURCE_IMAGE_BYTES {
        return Err(AppError::new(
            "chat_media_invalid",
            "That picture is larger than 5 MB. Choose a smaller one.",
        ));
    }
    let size = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()
        .and_then(|reader| reader.into_dimensions().ok());
    match size {
        Some((width, height)) if width.min(height) >= MIN_SOURCE_SIDE => Ok(()),
        Some(_) => Err(AppError::new(
            "chat_media_invalid",
            "That picture is smaller than 256 px on one side. Choose a larger one.",
        )),
        None => Err(AppError::new(
            "chat_media_invalid",
            "That picture could not be read as PNG, JPEG or WebP.",
        )),
    }
}

async fn gallery_image(app: &AppHandle, args: &Value) -> Result<Value, AppError> {
    let name = args["file_name"].as_str().unwrap_or_default();
    let cap = args["max_bytes"]
        .as_u64()
        .unwrap_or(MAX_SOURCE_IMAGE_BYTES)
        .min(MAX_GALLERY_READ_BYTES);
    let (bytes, extension) = read_gallery(app, name, cap).await?;
    Ok(json!({
        "base64": base64::engine::general_purpose::STANDARD.encode(&bytes),
        "extension": extension,
        "bytes": bytes.len(),
    }))
}

/// What a paid submission of the desktop tools is: the kind it is priced as,
/// read from the operator path it goes to. Anything else is not a paid
/// route of this set, and is refused.
fn paid_kind(path: &str) -> Option<&'static str> {
    match path {
        "/image/edit" | "/image/edit/queue" | "/image/multi-edit" | "/image/multi-edit/queue" => {
            Some("edit")
        }
        "/image/upscale" => Some("upscale"),
        // A voice of the music queue reads its prompt aloud (ADR-0076).
        "/audio/music/queue" | "/audio/queue" => Some("speech"),
        _ => None,
    }
}

/// A retouch, a composition, an enlargement or a queued voice, sent only
/// when `max_credits` covers the app's own price for it. Answers the media
/// proxy's response as is, or `needs_agreement` with the price.
async fn paid(args: &Value) -> Result<Value, AppError> {
    let path = args["path"].as_str().unwrap_or_default();
    let kind =
        paid_kind(path).ok_or_else(|| invalid("That is not a paid media route of this set."))?;
    let body = &args["body"];
    if !body.is_object() {
        return Err(invalid("The request has no body."));
    }
    let catalog = media::recent_media_catalog(CATALOG_MAX_AGE).await?;
    let named = body["model"].as_str().unwrap_or_default();
    let model = if named.is_empty() {
        quote::default_model(&catalog, kind, "")
    } else {
        catalog
            .models
            .iter()
            .find(|m| m.id == named && quote::does(m, kind))
    }
    .ok_or_else(|| invalid("That model is not available for this kind of work."))?;
    let images = body["images"].as_array().map_or(1, Vec::len);
    if kind == "edit" {
        let most = model
            .constraints
            .as_ref()
            .and_then(|c| c["maxInputImages"].as_u64())
            .unwrap_or(3)
            .min(3) as usize;
        if images == 0 || images > most {
            return Err(invalid(&format!(
                "{} takes at most {most} source image(s). Choose another model or fewer sources.",
                model.id
            )));
        }
    }
    let input = quote::QuoteInput {
        characters: (kind == "speech")
            .then(|| body["prompt"].as_str().map(|p| p.chars().count()))
            .flatten(),
        scale: body["scale"].as_u64(),
        images: Some(images),
        ..quote::QuoteInput::default()
    };
    let priced = quote::price(model, kind, catalog.price_multiplier.unwrap_or(1.0), &input).credits;
    if !agreed(args, priced) {
        return Ok(json!({
            "status": "needs_agreement",
            "model": model.id,
            "credits": priced,
            "spent": 0,
            "note": "Nothing was spent. Tell the user this price, and call again with max_credits once they agree.",
        }));
    }
    let response = media::send("POST", path, Some(body)).await?;
    let mut answer = serde_json::to_value(&response).unwrap_or_else(|_| json!({}));
    answer["credits"] = json!(priced);
    Ok(answer)
}

/// The person's own voices, made with their consent (ADR-0077), by the
/// reference a speech request takes.
async fn voices(app: &AppHandle) -> Result<Value, AppError> {
    let voices = crate::carpe_diem::voices::cloned_voice_list(app.clone()).await?;
    Ok(json!({
        "voices": voices
            .into_iter()
            .filter(|v| !v.consented_at.is_empty())
            .map(|v| json!({
                "voice": format!("{}{}", crate::carpe_diem::voices::CLONED_PREFIX, v.id),
                "name": v.name,
                "model": v.model,
            }))
            .collect::<Vec<_>>(),
    }))
}

/// `/audio/speech`, with the person's own voice resolved here: the handle
/// never leaves the app, and an expired one is reminted once (ADR-0077).
/// Answers the audio as base64; the caller files it in the gallery.
async fn speech(app: &AppHandle, args: &Value) -> Result<Value, AppError> {
    let model = args["model"].as_str().unwrap_or_default();
    let input = args["input"].as_str().unwrap_or_default();
    if model.is_empty() || input.trim().is_empty() {
        return Err(invalid("model and input are required."));
    }
    let catalog = media::recent_media_catalog(CATALOG_MAX_AGE).await?;
    let entry = catalog
        .models
        .iter()
        .find(|m| m.id == model && m.media_type == "tts")
        .ok_or_else(|| invalid("That model does not read text aloud. Call quote_media with kind speech to list the voices."))?;
    let priced = quote::price(
        entry,
        "speech",
        catalog.price_multiplier.unwrap_or(1.0),
        &quote::QuoteInput {
            characters: Some(input.chars().count()),
            ..quote::QuoteInput::default()
        },
    )
    .credits;
    if !agreed(args, priced) {
        return Ok(json!({
            "status": "needs_agreement",
            "model": model,
            "credits": priced,
            "spent": 0,
            "note": "Nothing was spent. Tell the user this price, and call again with max_credits once they agree.",
        }));
    }
    let format = match args["response_format"].as_str().unwrap_or("mp3") {
        f @ ("mp3" | "wav" | "flac" | "aac" | "opus") => f,
        _ => "mp3",
    };
    let mut body = json!({"model": model, "input": input, "response_format": format});
    if let Some(speed) = args["speed"].as_f64().filter(|s| (0.25..=4.0).contains(s)) {
        body["speed"] = json!(speed);
    }
    let voice = args["voice"].as_str().unwrap_or_default().trim();
    let cloned = voice.strip_prefix(crate::carpe_diem::voices::CLONED_PREFIX);
    if let Some(id) = cloned {
        crate::carpe_diem::voices::require_consented(app, id, model).await?;
        body["voice"] = json!(
            crate::carpe_diem::voices::cloned_voice_handle(app.clone(), id.to_string(), None)
                .await?
        );
    } else if !voice.is_empty() {
        body["voice"] = json!(voice);
    }
    let mut response = media::send("POST", "/audio/speech", Some(&body)).await?;
    if let Some(id) = cloned.filter(|_| voice_expired(&response)) {
        body["voice"] = json!(
            crate::carpe_diem::voices::cloned_voice_handle(app.clone(), id.to_string(), Some(true))
                .await?
        );
        response = media::send("POST", "/audio/speech", Some(&body)).await?;
    }
    let Some(audio) = response.body_base64.filter(|_| response.ok) else {
        return Err(AppError::new(
            "chat_media_upstream",
            format!(
                "The voice was refused (HTTP {}). Nothing was retried; tell the user what failed.",
                response.status
            ),
        ));
    };
    Ok(json!({"status": "completed", "base64": audio, "extension": format, "credits": priced}))
}

fn voice_expired(response: &media::MediaResponseDto) -> bool {
    response.status == 404
        && response
            .json
            .as_ref()
            .is_some_and(|j| j.to_string().contains("VOICE_EXPIRED"))
}

/// A short clip of the person's into text, through the app's own
/// transcription model and priced by its length. Containers are decoded in
/// process (ADR-0026). Spends only when `max_credits` covers the price.
async fn transcribe(args: &Value) -> Result<Value, AppError> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(args["base64"].as_str().unwrap_or_default().as_bytes())
        .map_err(|_| invalid("The audio could not be read."))?;
    if bytes.is_empty() {
        return Err(invalid("The audio file is empty."));
    }
    let extension = args["extension"]
        .as_str()
        .unwrap_or("wav")
        .trim_start_matches('.')
        .to_lowercase();
    if extension.is_empty()
        || extension.len() > 5
        || !extension.chars().all(|c| c.is_ascii_alphanumeric())
    {
        return Err(invalid("The audio file has no usable extension."));
    }
    let dir = ScratchDir::new()?;
    let source = dir.0.join(format!("clip.{extension}"));
    let wav = dir.0.join("clip-16k.wav");
    tokio::fs::write(&source, &bytes)
        .await
        .map_err(|e| AppError::new("chat_media_storage", e.to_string()))?;
    let decoded = {
        let (source, wav) = (source.clone(), wav.clone());
        tokio::task::spawn_blocking(move || crate::audio::decode::decode_to_transcription_wav(&source, &wav))
            .await
            .map_err(|e| AppError::new("chat_media_storage", e.to_string()))?
    }
    .map_err(|error| {
        if error.code == "media_decode_unsupported" {
            invalid("This audio format cannot be read here (Opus and HE-AAC are not supported). Ask the user for an MP3, M4A, WAV or FLAC file.")
        } else {
            invalid("The audio could not be decoded.")
        }
    })?;
    let seconds = (decoded.duration_ms as f64 / 1000.0).max(1.0);
    if seconds > MAX_TRANSCRIPTION_SECONDS {
        return Err(invalid("This recording is longer than ten minutes. Suggest importing it as a note instead: an import transcribes long files in parts and can summarise them."));
    }
    let catalog = media::recent_media_catalog(CATALOG_MAX_AGE).await?;
    let transcription_model = crate::providers::transcription_model();
    let input = quote::QuoteInput {
        duration_seconds: Some(seconds),
        ..quote::QuoteInput::default()
    };
    let priced = quote::default_model(&catalog, "transcription", &transcription_model)
        .filter(|m| m.id == transcription_model)
        .map(|m| {
            quote::price(
                m,
                "transcription",
                catalog.price_multiplier.unwrap_or(1.0),
                &input,
            )
        })
        .and_then(|p| p.credits);
    let estimate = json!({
        "model": transcription_model,
        "seconds": seconds.round(),
        "credits": priced,
        "spent": 0,
    });
    if args["estimate_only"] == true {
        return Ok(estimate);
    }
    if !agreed(args, priced) {
        let mut refused = estimate;
        refused["status"] = json!("needs_agreement");
        refused["note"] = json!("Nothing was spent. Tell the user this price, and call again with max_credits once they agree.");
        return Ok(refused);
    }
    let result = crate::june_api::transcribe_saved_audio(crate::june_api::TranscriptionRequest {
        provider: crate::providers::configured_transcription_provider(),
        audio_path: wav,
        title: "Chat transcription".to_string(),
        context: None,
        language: args["language"]
            .as_str()
            .filter(|l| !l.trim().is_empty())
            .map(str::to_string),
        operation_id: Some(format!("chat-transcription-{}", uuid::Uuid::new_v4())),
        preview: false,
    })
    .await
    .map_err(|error| {
        AppError::new(
            "chat_media_upstream",
            format!(
                "The transcription failed: {} Nothing was retried.",
                error.message
            ),
        )
    })?;
    Ok(json!({
        "status": "completed",
        "text": result.text.trim(),
        "language": result.language,
        "model": transcription_model,
        "seconds": seconds.round(),
        "credits": priced,
    }))
}

/// A folder of its own for one transcription, gone when the request is.
struct ScratchDir(std::path::PathBuf);

impl ScratchDir {
    fn new() -> Result<Self, AppError> {
        let dir = std::env::temp_dir().join(format!("subrosa-chat-clip-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir)
            .map_err(|e| AppError::new("chat_media_storage", e.to_string()))?;
        Ok(Self(dir))
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Whether the caller named a ceiling that covers `price`. An unpublished
/// price needs a ceiling all the same: the person agreed to spend something.
pub fn agreed(args: &Value, price: Option<f64>) -> bool {
    let Some(ceiling) = args["max_credits"]
        .as_f64()
        .filter(|c| c.is_finite() && *c > 0.0)
    else {
        return false;
    };
    price.map_or(true, |price| price <= ceiling + 1e-9)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spending_needs_a_ceiling_that_covers_the_price() {
        assert!(!agreed(&json!({}), Some(0.5)));
        assert!(!agreed(&json!({"max_credits": 0}), Some(0.5)));
        assert!(!agreed(&json!({"max_credits": 0.4}), Some(0.5)));
        assert!(agreed(&json!({"max_credits": 0.5}), Some(0.5)));
        assert!(agreed(&json!({"max_credits": 2}), None));
        assert!(!agreed(&json!({"max_credits": "2"}), Some(0.5)));
    }

    #[test]
    fn a_gallery_name_cannot_walk_out_of_the_gallery() {
        assert!(safe_gallery_name("8f2c.png"));
        for bad in [
            "",
            "../june.db",
            "a/b.png",
            "a\\b.png",
            ".hidden",
            "x..png",
            "C:x.png",
        ] {
            assert!(!safe_gallery_name(bad), "{bad}");
        }
    }

    #[test]
    fn a_video_quote_reads_the_operators_own_price_once() {
        // Since operator #481 `cost_usdc` is already multiplied.
        assert_eq!(
            video_quote_credits(
                &json!({"cost_usdc": 0.4125, "quote": 0.4125, "venice_quote_usd": 0.75}),
                0.55
            ),
            Some(41.25)
        );
        assert_eq!(
            video_quote_credits(&json!({"quote": 0.75, "venice_quote_usd": 0.75}), 0.55),
            Some(75.0)
        );
        assert_eq!(
            video_quote_credits(&json!({"quote": 0.75}), 0.55),
            Some(41.25)
        );
        assert_eq!(video_quote_credits(&json!({}), 0.55), None);
    }

    /// The desktop half of ADR-0173 is a Python script: its suite runs here,
    /// through a real Python, so `cargo test` and CI hold it.
    #[test]
    fn the_media_mcp_suite_passes() {
        if !crate::test_python::python3_available("the june_media MCP suite") {
            return;
        }
        let suite = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/hermes/june_media_mcp_test.py"
        );
        let output = std::process::Command::new("python3")
            .arg("-I")
            .arg(suite)
            .output()
            .expect("python3 runs");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn only_this_sets_paid_routes_are_admitted() {
        assert_eq!(paid_kind("/image/multi-edit/queue"), Some("edit"));
        assert_eq!(paid_kind("/image/upscale"), Some("upscale"));
        assert_eq!(paid_kind("/audio/music/queue"), Some("speech"));
        for other in [
            "/video/queue",
            "/image/generate",
            "/chat/completions",
            "/audio/speech",
        ] {
            assert_eq!(paid_kind(other), None, "{other}");
        }
    }

    #[test]
    fn a_source_picture_is_checked_before_anything_is_spent() {
        let encode = |width: u32, height: u32| {
            let mut bytes = Vec::new();
            image::DynamicImage::new_rgb8(width, height)
                .write_to(
                    &mut std::io::Cursor::new(&mut bytes),
                    image::ImageFormat::Png,
                )
                .unwrap();
            bytes
        };
        assert!(check_source_image(&encode(300, 256)).is_ok());
        assert!(check_source_image(&encode(300, 100)).is_err());
        assert!(check_source_image(b"not a picture").is_err());
    }

    #[test]
    fn the_balance_note_never_offers_to_move_money() {
        assert!(BALANCE_NOTE.contains("Never suggest switching the payment rail"));
    }
}
