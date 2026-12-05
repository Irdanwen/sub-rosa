//! The person's pins: one model per seat of a team composition (lot C7.1),
//! on the model of `council::seat_models`.
//!
//! A pin is optional and per seat: an unpinned seat keeps the shipped
//! model. Unlike a council pin, a pin that breaks a family constraint is
//! refused when it is saved, never dropped later: the verdict and the check
//! author never run on the builder's family, and a pin that would put them
//! there is a pin the person did not get. The file is the app's
//! (`code-team.json` in its configuration folder), out of every jail.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::roles::{check_model, Catalog, Roles, Roster};
use crate::domain::types::AppError;

pub const SETTINGS_FILE: &str = "code-team.json";

/// Composition id to (seat to model).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Pins {
    pub pins: BTreeMap<String, BTreeMap<String, String>>,
}

impl Pins {
    #[must_use]
    pub fn of(&self, composition: &str) -> BTreeMap<String, String> {
        self.pins.get(composition).cloned().unwrap_or_default()
    }
}

fn failed(error: impl std::fmt::Display) -> AppError {
    AppError::new("code_team_settings_failed", error.to_string())
}

/// The pins on disk; none when there is no file. A file that cannot be read
/// is refused: a team does not start on pins it could not read.
pub fn load(path: &Path) -> Result<Pins, AppError> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).map_err(failed),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Pins::default()),
        Err(error) => Err(failed(error)),
    }
}

/// Pins `slot` of `composition` to `model`, or clears it when `model` is
/// empty, after checking the roster it makes; written atomically. Returns
/// that roster.
pub fn set(
    roles: &Roles,
    path: &Path,
    composition: &str,
    slot: &str,
    model: &str,
    catalog: &Catalog,
) -> Result<(Pins, Roster), AppError> {
    let model = model.trim();
    // A pin is checked against what the operator serves: never saved on a
    // catalog that could not be read.
    if catalog.is_empty() {
        return Err(AppError::new(
            "code_team_catalog_unavailable",
            "The model catalog cannot be read right now, so this pin is not saved.",
        ));
    }
    let mut next = load(path)?;
    let mut mine = next.of(composition);
    if model.is_empty() {
        mine.remove(slot);
    } else {
        check_model(model)?;
        mine.insert(slot.to_string(), model.to_string());
    }
    // The roster these pins make, every constraint checked: refused whole.
    let roster = roles.roster(composition, &mine, catalog)?;
    if mine.is_empty() {
        next.pins.remove(composition);
    } else {
        next.pins.insert(composition.to_string(), mine);
    }
    write(path, &next)?;
    Ok((next, roster))
}

fn write(path: &Path, pins: &Pins) -> Result<(), AppError> {
    let parent = path
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    std::fs::create_dir_all(&parent).map_err(failed)?;
    let body = serde_json::to_string_pretty(pins).map_err(failed)?;
    let temp = parent.join(format!(
        ".{SETTINGS_FILE}.{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::write(&temp, body).map_err(failed)?;
    std::fs::rename(&temp, path).map_err(|error| {
        let _ = std::fs::remove_file(&temp);
        failed(error)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roles() -> Roles {
        Roles::shipped().unwrap()
    }

    /// The frozen catalog's ids, the closest list of what is served.
    fn catalog() -> Catalog {
        let snapshot: serde_json::Value =
            serde_json::from_str(include_str!("../../../../website/src/models/snapshot.json"))
                .unwrap();
        let mut ids: Vec<String> = snapshot["models"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|model| model["id"].as_str().map(str::to_string))
            .collect();
        // The frozen snapshot predates the shipped defaults of 2026-12-03.
        ids.extend(["kimi-k3-1-pro".to_string(), "qwen-4-max".to_string()]);
        // Every model declared private: what this file tests is the pins.
        Catalog::new(ids.into_iter().map(|id| (id, Some("private".to_string()))))
    }

    #[test]
    fn a_pin_is_saved_and_shapes_the_roster() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SETTINGS_FILE);
        let (pins, roster) = set(
            &roles(),
            &path,
            "confidential",
            "lead",
            "e2ee-glm-5-2-p",
            &catalog(),
        )
        .unwrap();
        assert_eq!(pins.of("confidential")["lead"], "e2ee-glm-5-2-p");
        assert_eq!(roster.model_of("lead"), Some("e2ee-glm-5-2-p"));
        assert_eq!(load(&path).unwrap(), pins);
        // Cleared by an empty model.
        let (pins, roster) = set(&roles(), &path, "confidential", "lead", " ", &catalog()).unwrap();
        assert!(pins.pins.is_empty());
        assert_eq!(roster.model_of("lead"), Some("zai-org-glm-5-2"));
    }

    #[test]
    fn a_pin_on_a_forbidden_family_is_refused_and_not_saved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SETTINGS_FILE);
        // A verdict seat on the builder's family (kimi).
        let error = set(
            &roles(),
            &path,
            "power",
            "verdict_2",
            "kimi-k2-6",
            &catalog(),
        )
        .unwrap_err();
        assert_eq!(error.code, "code_team_family_forbidden");
        assert!(!path.exists(), "a refused pin writes nothing");
        // The check author on it.
        let error = set(
            &roles(),
            &path,
            "confidential",
            "check_author",
            "kimi-k2-7-code",
            &catalog(),
        )
        .unwrap_err();
        assert_eq!(error.code, "code_team_family_forbidden");
        // The builder moved onto the check author's family.
        let error = set(
            &roles(),
            &path,
            "confidential",
            "builder",
            "grok-build-0-1",
            &catalog(),
        )
        .unwrap_err();
        assert_eq!(error.code, "code_team_family_forbidden");
        // A seat that does not exist, a model that is not an id.
        assert!(set(
            &roles(),
            &path,
            "power",
            "verdict_4",
            "deepseek-v4-pro",
            &catalog()
        )
        .is_err());
        assert!(set(&roles(), &path, "power", "lead", "a model; rm", &catalog()).is_err());
        assert!(set(
            &roles(),
            &path,
            "nobody",
            "lead",
            "deepseek-v4-pro",
            &catalog()
        )
        .is_err());
        // A model no family places (the audit's B3).
        assert_eq!(
            set(
                &roles(),
                &path,
                "power",
                "verdict_1",
                "nouveau-modele-xyz",
                &catalog()
            )
            .unwrap_err()
            .code,
            "code_team_model_unknown"
        );
        assert!(!path.exists());
    }

    #[test]
    fn a_pin_needs_the_catalog_and_a_model_it_serves() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SETTINGS_FILE);
        assert_eq!(
            set(
                &roles(),
                &path,
                "power",
                "lead",
                "claude-opus-5",
                &Catalog::default()
            )
            .unwrap_err()
            .code,
            "code_team_catalog_unavailable"
        );
        let served = Catalog::new([("claude-opus-5-5".to_string(), None)]);
        assert_eq!(
            set(&roles(), &path, "power", "lead", "claude-opus-5", &served)
                .unwrap_err()
                .code,
            "code_team_model_unavailable"
        );
        assert!(!path.exists());
    }

    #[test]
    fn an_unreadable_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SETTINGS_FILE);
        std::fs::write(&path, "{not json").unwrap();
        assert!(load(&path).is_err());
        assert!(set(
            &roles(),
            &path,
            "power",
            "lead",
            "claude-opus-5-5",
            &catalog()
        )
        .is_err());
    }
}
