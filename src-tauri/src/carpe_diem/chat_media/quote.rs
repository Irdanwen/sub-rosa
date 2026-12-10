//! What a chat's media request will cost, before anything is spent
//! (ADR-0173). The desktop's `june_media` tools and the phone's proposals
//! read the same figure from here, so both shells announce one price.
//!
//! Prices come from the catalog the Studio already reads: the operator's flat
//! per-generation credits where it publishes one, else Venice's own rate
//! scaled by today's multiplier, the same rules as `estimateCostCredits` in
//! `src/lib/studio/catalog.ts`. A video asks the operator's free
//! `/video/quote`. A figure is rounded up to the next hundredth of a credit,
//! so the price announced is never below the price billed by rounding.

use crate::carpe_diem::media::{MediaCatalogDto, MediaModelDto};
use serde_json::{json, Value};

/// The kinds of work a chat can price.
pub const KINDS: [&str; 7] = [
    "image",
    "edit",
    "upscale",
    "video",
    "music",
    "speech",
    "transcription",
];

/// Read aloud, a sentence runs at about fifteen characters a second
/// (`estimatedSpeechSeconds` in `src/lib/studio/speech.ts`).
pub fn speech_seconds(characters: usize) -> f64 {
    (characters as f64 / 15.0).ceil().max(1.0)
}

/// What the person asked for, as far as its price depends on it.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct QuoteInput {
    pub characters: Option<usize>,
    pub duration_seconds: Option<f64>,
    pub scale: Option<u64>,
    pub images: Option<usize>,
}

impl QuoteInput {
    pub fn from_args(args: &Value) -> Self {
        let characters = args["text"]
            .as_str()
            .map(|text| text.chars().count())
            .or_else(|| args["characters"].as_u64().map(|n| n as usize));
        let images = args["images"]
            .as_array()
            .map(Vec::len)
            .or_else(|| args["images"].as_u64().map(|n| n as usize))
            .or_else(|| args["gallery_files"].as_array().map(Vec::len));
        Self {
            characters,
            duration_seconds: args["duration_seconds"]
                .as_f64()
                .filter(|s| s.is_finite() && *s > 0.0),
            scale: args["scale"].as_u64(),
            images,
        }
    }
}

/// Whether `model` does `kind` of work. Audio goes by role, never by catalog
/// type alone (ADR-0076): a speaking model of the music queue is a voice.
pub fn does(model: &MediaModelDto, kind: &str) -> bool {
    if model.offline {
        return false;
    }
    let role = crate::assistants::media_settings::audio_role;
    match kind {
        "image" => model.media_type == "image",
        "edit" => model.media_type == "imageEdit",
        "upscale" => model.media_type == "upscale",
        "video" => matches!(
            model.media_type.as_str(),
            "video" | "imageToVideo" | "referenceToVideo"
        ),
        "music" => matches!(role(model), Some("music" | "effects")),
        "speech" => role(model) == Some("speech"),
        "transcription" => model.media_type == "asr",
        _ => false,
    }
}

fn usd(block: &Value) -> Option<f64> {
    block["usd"].as_f64().filter(|v| v.is_finite() && *v >= 0.0)
}

fn up(credits: f64) -> f64 {
    (credits * 100.0 - 1e-9).ceil() / 100.0
}

/// A price and what it was computed from. `credits` is absent when the
/// catalog states no price for this model: it still costs credits.
#[derive(Debug, Clone, PartialEq)]
pub struct Price {
    pub credits: Option<f64>,
    pub basis: &'static str,
}

/// The price of one request, from the catalog alone. A video's quote is
/// refined by the operator's `/video/quote` in [`super::quote_video`].
pub fn price(model: &MediaModelDto, kind: &str, multiplier: f64, input: &QuoteInput) -> Price {
    let pricing = model.pricing.clone().unwrap_or(Value::Null);
    let scaled = |dollars: f64| Some(up(dollars * 100.0 * multiplier));
    match kind {
        "upscale" => {
            // Venice prices an enlargement by its factor; 3x has no row, so
            // it is quoted at the 4x price, an upper bound.
            let factor = match input.scale.unwrap_or(2) {
                0..=2 => "2x",
                _ => "4x",
            };
            if let Some(dollars) = usd(&pricing["upscale"][factor]) {
                return Price {
                    credits: scaled(dollars),
                    basis: "per enlargement",
                };
            }
        }
        "speech" => {
            let characters = input.characters.unwrap_or(0);
            if characters > 0 {
                if let Some(dollars) = usd(&pricing["per_thousand_characters"]) {
                    return Price {
                        credits: scaled(dollars * characters as f64 / 1000.0),
                        basis: "per 1,000 characters",
                    };
                }
                if let Some(dollars) = usd(&pricing["per_second"]) {
                    return Price {
                        credits: scaled(dollars * speech_seconds(characters)),
                        basis: "per second of speech",
                    };
                }
                // `/audio/speech` models publish an `input` rate per million characters.
                if model.media_type == "tts" {
                    if let Some(dollars) = usd(&pricing["input"]) {
                        return Price {
                            credits: scaled(dollars * characters as f64 / 1_000_000.0),
                            basis: "per million characters",
                        };
                    }
                }
            }
        }
        "transcription" => {
            if let (Some(dollars), Some(seconds)) =
                (usd(&pricing["per_audio_second"]), input.duration_seconds)
            {
                return Price {
                    credits: scaled(dollars * seconds),
                    basis: "per second of audio",
                };
            }
        }
        "music" => {
            if let (Some(brackets), Some(seconds)) =
                (pricing["durations"].as_object(), input.duration_seconds)
            {
                let found = brackets.values().find(|b| {
                    b["min_seconds"].as_f64().is_some_and(|min| seconds >= min)
                        && b["max_seconds"].as_f64().is_some_and(|max| seconds <= max)
                });
                if let Some(dollars) = found.and_then(usd) {
                    return Price {
                        credits: scaled(dollars),
                        basis: "per track of this length",
                    };
                }
            }
            if let (Some(dollars), Some(seconds)) =
                (usd(&pricing["per_second"]), input.duration_seconds)
            {
                return Price {
                    credits: scaled(dollars * seconds),
                    basis: "per second",
                };
            }
        }
        _ => {}
    }
    // The operator's flat price is already multiplied.
    if let Some(credits) = model.cost_credits.filter(|c| c.is_finite() && *c >= 0.0) {
        return Price {
            credits: Some(up(credits)),
            basis: match kind {
                "edit" => "per edit, whatever the number of source images",
                "video" => "from, for the shortest clip",
                _ => "per generation",
            },
        };
    }
    if let Some(dollars) = usd(&pricing["generation"]) {
        return Price {
            credits: scaled(dollars),
            basis: "per generation",
        };
    }
    Price {
        credits: None,
        basis: "unpublished",
    }
}

/// The model a request runs on when none is named: the one the catalog marks
/// `default`, else the cheapest priced, else the first. Transcription uses
/// the app's own transcription model, which is what will actually run.
pub fn default_model<'a>(
    catalog: &'a MediaCatalogDto,
    kind: &str,
    transcription_model: &str,
) -> Option<&'a MediaModelDto> {
    let mut candidates: Vec<&MediaModelDto> =
        catalog.models.iter().filter(|m| does(m, kind)).collect();
    if kind == "transcription" {
        return candidates
            .iter()
            .find(|m| m.id == transcription_model)
            .copied()
            .or_else(|| candidates.first().copied());
    }
    if let Some(marked) = candidates
        .iter()
        .find(|m| m.traits.iter().any(|t| t == "default"))
    {
        return Some(marked);
    }
    let multiplier = catalog.price_multiplier.unwrap_or(1.0);
    let reference = reference_input(kind);
    candidates.sort_by(|a, b| {
        let price = |m: &MediaModelDto| {
            price(m, kind, multiplier, &reference)
                .credits
                .unwrap_or(f64::INFINITY)
        };
        price(a).total_cmp(&price(b))
    });
    candidates.first().copied()
}

/// The request a listing prices each model against, so models billed by the
/// character or the second compare on the same footing.
pub fn reference_input(kind: &str) -> QuoteInput {
    match kind {
        "speech" => QuoteInput {
            characters: Some(1000),
            ..QuoteInput::default()
        },
        "transcription" => QuoteInput {
            duration_seconds: Some(60.0),
            ..QuoteInput::default()
        },
        "music" => QuoteInput {
            duration_seconds: Some(30.0),
            ..QuoteInput::default()
        },
        "upscale" => QuoteInput {
            scale: Some(2),
            ..QuoteInput::default()
        },
        _ => QuoteInput::default(),
    }
}

/// What a reference request means, said to the agent beside a listing.
fn reference_label(kind: &str) -> &'static str {
    match kind {
        "speech" => "credits for 1,000 characters read aloud",
        "transcription" => "credits for one minute of audio",
        "music" => "credits for a 30-second track",
        "upscale" => "credits for a 2x enlargement",
        "edit" => "credits per edit",
        "video" => "credits from, for the shortest clip; quote the exact settings first",
        _ => "credits per image",
    }
}

/// Every model of `kind`, cheapest first, each priced against the same
/// reference request. At most `limit` rows: a listing is read by a model.
pub fn listing(catalog: &MediaCatalogDto, kind: &str, limit: usize) -> Value {
    let multiplier = catalog.price_multiplier.unwrap_or(1.0);
    let reference = reference_input(kind);
    let mut rows: Vec<(f64, Value)> = catalog
        .models
        .iter()
        .filter(|m| does(m, kind))
        .map(|m| {
            let quoted = price(m, kind, multiplier, &reference);
            let mut row = json!({"id": m.id, "name": m.name});
            if let Some(tier) = &m.tier {
                row["tier"] = json!(tier);
            }
            if let Some(privacy) = &m.privacy {
                row["privacy"] = json!(privacy);
            }
            if !m.traits.is_empty() {
                row["traits"] = json!(m.traits);
            }
            if !m.voices.is_empty() {
                row["voices"] = json!(m.voices.iter().take(12).collect::<Vec<_>>());
            }
            if kind == "edit" {
                if let Some(max) = m
                    .constraints
                    .as_ref()
                    .and_then(|c| c["maxInputImages"].as_u64())
                {
                    row["max_source_images"] = json!(max.min(3));
                }
            }
            row["credits"] = quoted.credits.map_or(Value::Null, |c| json!(c));
            (quoted.credits.unwrap_or(f64::INFINITY), row)
        })
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    json!({
        "kind": kind,
        "price_is": reference_label(kind),
        "models": rows.into_iter().take(limit).map(|(_, row)| row).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str, media_type: &str, pricing: Value, cost: Option<f64>) -> MediaModelDto {
        MediaModelDto {
            id: id.into(),
            media_type: media_type.into(),
            name: id.into(),
            tier: None,
            privacy: None,
            offline: false,
            voices: Vec::new(),
            constraints: None,
            model_sets: Vec::new(),
            traits: Vec::new(),
            supports_vision: false,
            supports_reasoning_effort: false,
            context_tokens: None,
            pricing: (!pricing.is_null()).then_some(pricing),
            cost_credits: cost,
        }
    }

    // The figures below are the operator's and Venice's as read on
    // 2026-12-10 (`/pricing`, `/models?type=all`), multiplier 0.55.
    #[test]
    fn each_kind_is_priced_from_what_its_catalog_row_publishes() {
        let input = |args: Value| QuoteInput::from_args(&args);
        let kokoro = model("tts-kokoro", "tts", json!({"input": {"usd": 3.5}}), None);
        // 3.5 $ per million characters x 0.55: 2,000 characters = 0.39 credit.
        let p = price(&kokoro, "speech", 0.55, &input(json!({"characters": 2000})));
        assert_eq!(p.credits, Some(0.39));

        let upscaler = model(
            "upscaler",
            "upscale",
            json!({"generation": {"usd": 0.01}, "upscale": {"2x": {"usd": 0.02}, "4x": {"usd": 0.08}}}),
            None,
        );
        assert_eq!(
            price(&upscaler, "upscale", 0.55, &input(json!({"scale": 2}))).credits,
            Some(1.1)
        );
        assert_eq!(
            price(&upscaler, "upscale", 0.55, &input(json!({"scale": 4}))).credits,
            Some(4.4)
        );
        // 3x has no row of its own: its upper bound is the 4x price.
        assert_eq!(
            price(&upscaler, "upscale", 0.55, &input(json!({"scale": 3}))).credits,
            Some(4.4)
        );

        let parakeet = model(
            "nvidia/parakeet-tdt-0.6b-v3",
            "asr",
            json!({"per_audio_second": {"usd": 0.0001}}),
            None,
        );
        // One minute: 0.0001 x 60 x 100 x 0.55 = 0.33 credit.
        let p = price(
            &parakeet,
            "transcription",
            0.55,
            &input(json!({"duration_seconds": 60})),
        );
        assert_eq!(p.credits, Some(0.33));

        // An edit's flat operator price is already multiplied, and does not
        // grow with the number of sources.
        let edit = model(
            "qwen-image-2-1-turbo-edit",
            "imageEdit",
            Value::Null,
            Some(1.1),
        );
        let p = price(&edit, "edit", 0.55, &input(json!({"images": 3})));
        assert_eq!(p.credits, Some(1.1));
        assert!(p.basis.contains("whatever the number"));

        let silent = model("mystery", "tts", Value::Null, None);
        assert_eq!(
            price(&silent, "speech", 0.55, &input(json!({"text": "Bonjour"}))).credits,
            None
        );
    }

    #[test]
    fn a_price_is_rounded_up_never_down() {
        assert_eq!(up(0.331), 0.34);
        assert_eq!(up(0.33), 0.33);
        assert_eq!(up(1.0), 1.0);
    }

    #[test]
    fn a_speaking_queue_model_is_a_voice_and_music_is_not() {
        let mut speaker = model("elevenlabs-tts-v4", "music", Value::Null, None);
        speaker.voices = vec!["Rachel".into()];
        let song = model("minimax-music-v26", "music", Value::Null, None);
        assert!(does(&speaker, "speech") && !does(&speaker, "music"));
        assert!(does(&song, "music") && !does(&song, "speech"));
    }

    #[test]
    fn the_default_is_the_marked_one_then_the_cheapest_and_transcription_the_apps_own() {
        let mut marked = model("b", "imageEdit", Value::Null, Some(5.0));
        marked.traits = vec!["default".into()];
        let catalog = MediaCatalogDto {
            backend: "carpe-diem".into(),
            price_multiplier: Some(0.55),
            protected_mode: false,
            models: vec![
                model("a", "imageEdit", Value::Null, Some(1.1)),
                marked,
                model("c", "tts", json!({"input": {"usd": 50}}), None),
                model("d", "tts", json!({"input": {"usd": 3.5}}), None),
                model("whisper", "asr", Value::Null, None),
                model("parakeet", "asr", Value::Null, None),
            ],
        };
        assert_eq!(default_model(&catalog, "edit", "").unwrap().id, "b");
        assert_eq!(default_model(&catalog, "speech", "").unwrap().id, "d");
        assert_eq!(
            default_model(&catalog, "transcription", "parakeet")
                .unwrap()
                .id,
            "parakeet"
        );
        let listed = listing(&catalog, "speech", 10);
        assert_eq!(listed["models"][0]["id"], "d");
        assert_eq!(listed["models"][1]["id"], "c");
    }
}
