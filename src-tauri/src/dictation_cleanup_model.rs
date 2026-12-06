//! Which model cleans a dictation up. The app picks it alone (the person has
//! no setting for it), so a model the operator retires must not break
//! dictation: the choice is an ordered list read against the catalog the
//! sidecar serves, never a single id written once.
//!
//! The first entry replaced `nvidia-nemotron-3-nano-30b-a3b` on 2026-12-03,
//! when the operator stopped serving it. Every entry is private (a dictation
//! is the person's own voice), small, and cheap: a candidate that is served
//! with a lesser privacy is passed over, never used.

use crate::june_api::ModelDto;
use std::{sync::Mutex, time::Instant};

/// Preferred first. All `private`, all `standard` tier, all text.
pub(crate) const DICTATION_CLEANUP_MODELS: &[&str] = &[
    "nvidia-nemotron-3-5-lightning-30b-a3b",
    "google-gemma-4-26b-a4b-it",
    "qwen3-5-35b-a3b",
];

/// How long a resolved choice is kept: a dictation must not wait for the
/// catalog every time it ends.
const KEEP_FOR_SECS: u64 = 600;

static RESOLVED: Mutex<Option<(Instant, String)>> = Mutex::new(None);

/// The first preferred model the catalog serves as a private text model.
/// `None` when the catalog serves none of them.
pub(crate) fn pick_served(served: &[ModelDto]) -> Option<&'static str> {
    DICTATION_CLEANUP_MODELS.iter().copied().find(|wanted| {
        served.iter().any(|model| {
            model.id == *wanted
                && model.model_type == "text"
                && model.privacy.as_deref() == Some("private")
        })
    })
}

/// The model for this dictation. Falls back to the first preference when the
/// catalog cannot be read (the request then says clearly what it could not
/// get), and to the same when it serves none of them: the operator's refusal
/// then names the model, which is a clear error rather than a silent swap.
pub(crate) async fn resolve() -> String {
    if let Some((at, model)) = RESOLVED.lock().ok().and_then(|slot| slot.clone()) {
        if at.elapsed().as_secs() < KEEP_FOR_SECS {
            return model;
        }
    }
    let first = DICTATION_CLEANUP_MODELS[0];
    let model = match crate::june_api::list_models("text").await {
        Ok(served) => match pick_served(&served) {
            Some(model) => model,
            None => {
                tracing::warn!("no dictation cleanup model is served; trying {first}");
                first
            }
        },
        Err(error) => {
            tracing::warn!("catalog unreadable for dictation cleanup: {error:?}");
            return first.to_string();
        }
    };
    if let Ok(mut slot) = RESOLVED.lock() {
        *slot = Some((Instant::now(), model.to_string()));
    }
    model.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dto(id: &str, kind: &str, privacy: Option<&str>) -> ModelDto {
        serde_json::from_value(serde_json::json!({
            "provider": "venice",
            "id": id,
            "name": id,
            "modelType": kind,
            "privacy": privacy,
            "traits": [],
            "capabilities": [],
            "priceUnit": "tokens",
            "priceDescription": "",
        }))
        .expect("a model row")
    }

    #[test]
    fn the_first_served_private_model_wins() {
        let served = vec![
            dto("qwen3-5-35b-a3b", "text", Some("private")),
            dto("google-gemma-4-26b-a4b-it", "text", Some("private")),
        ];
        assert_eq!(pick_served(&served), Some("google-gemma-4-26b-a4b-it"));
    }

    #[test]
    fn the_retired_nemotron_nano_is_no_longer_a_choice() {
        let served = vec![dto(
            "nvidia-nemotron-3-nano-30b-a3b",
            "text",
            Some("private"),
        )];
        assert_eq!(pick_served(&served), None);
        assert!(!DICTATION_CLEANUP_MODELS.contains(&"nvidia-nemotron-3-nano-30b-a3b"));
    }

    #[test]
    fn a_less_private_copy_is_never_used() {
        let served = vec![
            dto(
                "nvidia-nemotron-3-5-lightning-30b-a3b",
                "text",
                Some("anonymized"),
            ),
            dto("nvidia-nemotron-3-5-lightning-30b-a3b", "text", None),
        ];
        assert_eq!(pick_served(&served), None);
    }

    #[test]
    fn a_model_of_another_kind_is_not_a_cleanup_model() {
        let served = vec![dto("google-gemma-4-26b-a4b-it", "image", Some("private"))];
        assert_eq!(pick_served(&served), None);
    }

    /// 1.97.3's pin (`june_api.rs` there, moved here at the merge so
    /// `june_api.rs` stays under the size ceiling), over this ordered list:
    /// its first preference, and every one of them, routes to the Venice
    /// upstream (Carpe Diem).
    #[test]
    fn dictation_cleanup_uses_the_served_nemotron_lightning_model() {
        assert_eq!(
            DICTATION_CLEANUP_MODELS[0],
            "nvidia-nemotron-3-5-lightning-30b-a3b"
        );
        assert!(
            !DICTATION_CLEANUP_MODELS.contains(&"nvidia-nemotron-3-nano-30b-a3b"),
            "the operator no longer serves nemotron nano: cleanup would fail and paste raw text"
        );
        for model in DICTATION_CLEANUP_MODELS {
            assert!(
                crate::june_api::model_accepts_venice_api_key(model),
                "{model}: a cleanup model must route to the Venice upstream (Carpe Diem)"
            );
        }
    }

    #[test]
    fn every_preference_is_private_by_construction_of_the_list() {
        // The list is written by hand: three entries, none of the `e2ee`-less
        // public families. A longer list needs its privacy checked here.
        assert_eq!(DICTATION_CLEANUP_MODELS.len(), 3);
    }
}
