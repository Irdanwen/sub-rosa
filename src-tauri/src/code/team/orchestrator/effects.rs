//! What the app does for the loop ([`super::drive::Effects`]): the window
//! is asked for the turns of the models, and the app itself adopts, runs
//! and counts, in its own jail, with its own command lines.
//!
//! Limits, said: the project's own confirmed checks (lint, type check) are
//! not run here yet (`Control::project` is `None`; the jail launch they need
//! belongs to the runtime the window holds), and the objection seat is not
//! asked at the control (pass 5 of C7.3 made a contestation a proof run, not
//! a call). The seats of the verdict are asked here, one call each, on the
//! evidence of the card.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::json;
use tauri::{AppHandle, Manager};

use super::budget::Price;
use super::drive::{Adopted, Controlled, Effects, Work};
use super::turns::TurnRequest;
use super::verdict::{Case, Judged, SeatJudgement};
use super::wire::TauriWire;
use super::Outcome;
use crate::council::checks::{self, exec, store::Store, Adoption, CheckKind};
use crate::hermes_bridge::jailed_run;

/// The event the window hears turns on.
pub const TEAM_EVENT: &str = "june://code-team";

/// The deadline of one run of the checks.
const RUN_DEADLINE: Duration = Duration::from_secs(10 * 60);

/// The app's effects.
pub struct AppEffects {
    /// The app. Only a test of what the effects say without the app (the
    /// places, the surface) holds none: every use that needs the app says
    /// so instead of guessing.
    app: Option<AppHandle>,
    prices: Arc<HashMap<String, Price>>,
    /// What the operator declares of each text model's privacy, read when
    /// the effects were made. Empty when it could not be read: nothing is
    /// then private, and a confidential team asks no seat.
    privacy: Arc<HashMap<String, Option<String>>>,
}

impl AppEffects {
    /// Effects with no price: nothing can be reserved until [`Self::priced`].
    #[must_use]
    pub fn new(app: AppHandle) -> Self {
        Self {
            app: Some(app),
            prices: Arc::new(HashMap::new()),
            privacy: Arc::new(HashMap::new()),
        }
    }

    /// Effects with no app, for the tests of what they answer by themselves.
    #[cfg(test)]
    #[must_use]
    pub(super) fn without_app() -> Self {
        Self {
            app: None,
            prices: Arc::new(HashMap::new()),
            privacy: Arc::new(HashMap::new()),
        }
    }

    fn app(&self) -> Result<&AppHandle, String> {
        self.app
            .as_ref()
            .ok_or_else(|| "The app is not there.".to_string())
    }

    /// The operator's table read now. A table that cannot be read leaves the
    /// effects unpriced, and a loop that cannot price a seat does not call.
    pub async fn priced(app: AppHandle) -> Self {
        let rows = crate::carpe_diem::media::carpe_diem_text_pricing()
            .await
            .unwrap_or_default();
        let prices = rows
            .into_iter()
            .map(|row| (row.model, (row.input_usd_per_mtok, row.output_usd_per_mtok)))
            .collect();
        let privacy = crate::june_api::list_models("text")
            .await
            .map(|models| models.into_iter().map(|m| (m.id, m.privacy)).collect())
            .unwrap_or_default();
        Self {
            app: Some(app),
            prices: Arc::new(prices),
            privacy: Arc::new(privacy),
        }
    }

    fn data_dir(&self) -> Result<PathBuf, String> {
        crate::app_paths::app_data_dir(self.app()?).map_err(|error| error.to_string())
    }

    fn runs_root(&self) -> Result<PathBuf, String> {
        self.app()?
            .path()
            .app_cache_dir()
            .map(|dir| dir.join("code-team-runs"))
            .map_err(|error| error.to_string())
    }
}

fn path_of() -> OsString {
    crate::code::toolchain::login_path()
        .map(OsString::from)
        .or_else(|| std::env::var_os("PATH"))
        .unwrap_or_default()
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    tauri::async_runtime::spawn_blocking(work).await.ok()
}

fn kind_of(word: &str) -> CheckKind {
    match word {
        "red_green" => CheckKind::RedGreen,
        "green_green" => CheckKind::GreenGreen,
        "proof" => CheckKind::Proof,
        _ => CheckKind::None,
    }
}

impl Effects for AppEffects {
    fn price(&self, model: &str) -> Option<Price> {
        self.prices
            .get(crate::code::guard::priced_model(model))
            .copied()
    }

    fn privacy(&self, model: &str) -> Option<String> {
        self.privacy
            .get(crate::code::guard::priced_model(model))
            .cloned()
            .flatten()
    }

    fn emit(&self, turn: &TurnRequest) -> Result<(), String> {
        // To the window that holds the lease, alone: a paid turn made by two
        // windows would be one reservation and two calls.
        super::wire::send_turn(
            &TauriWire(self.app()?.clone()),
            &super::surface::SURFACE,
            Instant::now(),
            turn,
        )
    }

    async fn base_tree(&self, work: &Work<'_>) -> Result<String, String> {
        let data = self.data_dir()?;
        let folder = PathBuf::from(work.tree);
        let key = format!("{}-{}", work.mandate_id, work.card.id);
        blocking(move || {
            crate::council::capture::bind(&folder, &data, &key).map_err(|failure| failure.reason())
        })
        .await
        .unwrap_or_else(|| Err("The capture did not finish.".into()))
    }

    async fn adopt(&self, work: &Work<'_>, reply: &str) -> Adopted {
        let (Ok(data), Ok(runs)) = (self.data_dir(), self.runs_root()) else {
            return refused("The app's folders cannot be found.");
        };
        let Some(base) = work.base_tree.map(str::to_string) else {
            return refused("No capture was taken before the checks.");
        };
        let folder = PathBuf::from(work.tree);
        let (task, interface) = (work.card.id.clone(), work.card.interface.clone());
        let kind = kind_of(&work.card.check_kind);
        let (author, builder) = (
            work.author_model.to_string(),
            work.builder_model.to_string(),
        );
        let reply = reply.to_string();
        let found = blocking(move || {
            let store = Store::open(&data, &folder).map_err(|bad| bad.message())?;
            let timeline = crate::code::timeline::Store::open(
                &data.join(crate::code::timeline::TIMELINE_DIR),
                &folder,
            )
            .map_err(|error| error.message)?;
            std::fs::create_dir_all(&runs).map_err(|error| error.to_string())?;
            let path = path_of();
            let jail = exec::Jail {
                data_dir: &data,
                runs_root: &runs,
                folder: &folder,
                path: &path,
                deadline: RUN_DEADLINE,
                watch: &jailed_run::Unwatched,
            };
            let step_zero = checks::JailStepZero {
                jail: &jail,
                timeline: &timeline,
                base_tree: &base,
                interface: &interface,
            };
            Ok::<_, String>(checks::adopt(
                &store,
                &checks::Card {
                    task_id: &task,
                    kind,
                    interface: &interface,
                    author_model: &author,
                    builder_model: &builder,
                    returned: false,
                },
                &reply,
                &step_zero,
            ))
        })
        .await;
        match found {
            Some(Ok(Adoption::Adopted(manifest))) => Adopted {
                outcome: Outcome::Adopted,
                batch: manifest.batch,
                reasons: String::new(),
            },
            Some(Ok(Adoption::Nothing)) => Adopted {
                outcome: Outcome::Silent,
                batch: String::new(),
                reasons: "The reply holds no checks.".into(),
            },
            Some(Ok(Adoption::Refused(reasons))) => Adopted {
                outcome: Outcome::Refused,
                batch: String::new(),
                reasons: reasons
                    .iter()
                    .map(checks::Reason::sentence)
                    .collect::<Vec<_>>()
                    .join("\n"),
            },
            Some(Err(why)) => refused(&why),
            None => refused("The adoption did not finish."),
        }
    }

    async fn visible_checks(&self, work: &Work<'_>) -> Vec<(String, String)> {
        let (Ok(data), Some(batch)) = (self.data_dir(), work.batch.map(str::to_string)) else {
            return Vec::new();
        };
        let folder = PathBuf::from(work.tree);
        let task = work.card.id.clone();
        blocking(move || {
            let store = Store::open(&data, &folder).ok()?;
            let loaded = store.load(&task, &batch).ok()?;
            Some(
                loaded
                    .files
                    .into_iter()
                    .map(|file| (file.path, file.content))
                    .collect(),
            )
        })
        .await
        .flatten()
        .unwrap_or_default()
    }

    async fn control(&self, work: &Work<'_>) -> Controlled {
        let unreadable = |why: &str| Controlled {
            outcome: Outcome::NotVerifiable,
            failing: why.to_string(),
            report: json!({}),
        };
        let (Ok(data), Ok(runs)) = (self.data_dir(), self.runs_root()) else {
            return unreadable("The app's folders cannot be found.");
        };
        let (Some(base), Some(batch)) = (
            work.base_tree.map(str::to_string),
            work.batch.map(str::to_string),
        ) else {
            return unreadable("No capture or no adopted batch is held for this card.");
        };
        let folder = PathBuf::from(work.tree);
        let task = work.card.id.clone();
        let found = blocking(move || {
            let store = Store::open(&data, &folder).map_err(|bad| bad.message())?;
            let timeline = crate::code::timeline::Store::open(
                &data.join(crate::code::timeline::TIMELINE_DIR),
                &folder,
            )
            .map_err(|error| error.message)?;
            let tree = timeline.snapshot().map_err(|error| error.message)?;
            std::fs::create_dir_all(&runs).map_err(|error| error.to_string())?;
            let path = path_of();
            let jail = exec::Jail {
                data_dir: &data,
                runs_root: &runs,
                folder: &folder,
                path: &path,
                deadline: RUN_DEADLINE,
                watch: &jailed_run::Unwatched,
            };
            Ok::<_, String>(exec::control(&exec::Control {
                store: &store,
                task: &task,
                batch: &batch,
                timeline: &timeline,
                base_tree: &base,
                tree: &tree,
                jail: &jail,
                project: None,
                seat: None,
            }))
        })
        .await;
        let Some(Ok(report)) = found else {
            return unreadable("The control did not finish.");
        };
        let outcome = match report.status {
            exec::Status::Green => Outcome::Green,
            exec::Status::Red => Outcome::Red,
            exec::Status::Tampered => Outcome::Tampered,
            exec::Status::PrintChanged => Outcome::PrintChanged,
            exec::Status::NotVerifiable => Outcome::NotVerifiable,
            exec::Status::GreenUnverifiable => Outcome::GreenUnverified,
        };
        let failing = report
            .reasons
            .iter()
            .map(checks::Reason::sentence)
            .collect::<Vec<_>>()
            .join("\n");
        Controlled {
            outcome,
            failing,
            report: serde_json::to_value(&report).unwrap_or_default(),
        }
    }

    fn surface_listening(&self) -> bool {
        super::surface::listening()
    }

    fn runtime_place(&self) -> bool {
        crate::hermes_bridge::code_runtime::team_has_place()
    }

    async fn case(&self, work: &Work<'_>, control: &Controlled) -> Result<Case, String> {
        let data = self.data_dir()?;
        let evidence =
            crate::council::evidence::gather(work.tree, work.base_tree, work.mandate_id, &data)
                .await;
        Ok(Case::new(
            "You judge one task of a team against its objective, on the evidence given and nothing else. A criterion with no evidence is not held.",
            format!(
                "Task: {}\nObjective: {}\nInterface: {}\nControl: {} {}\n\nEvidence ({}):\n{}\n\nAnswer with one JSON object {{\"held\": true or false, \"why\": \"one sentence\"}}.",
                work.card.title,
                work.card.objective,
                work.card.interface,
                control.outcome.as_str(),
                control.failing,
                evidence.kind,
                evidence.text
            ),
            work.private_only,
        ))
    }

    async fn judge(&self, models: &[String], case: &Case) -> Judged {
        let mut seats = vec![
            SeatJudgement {
                held: None,
                calls: 0
            };
            models.len()
        ];
        let mut why = String::new();
        for (seat, model) in seats.iter_mut().zip(models) {
            // Before every call: a confidential team never sends a seat's
            // question to a model the operator does not declare private,
            // whatever the roster said (audit of 2026-12-04, M1).
            let cleared = match super::verdict::held_private(case, model, &|m| self.privacy(m)) {
                Ok(cleared) => cleared,
                Err(sentence) => {
                    if why.is_empty() {
                        why = sentence;
                    }
                    break;
                }
            };
            let (said, calls) = crate::council::deliberate::completion_counted(
                &cleared,
                &case.system,
                &case.user,
                "code_team_verdict_failed",
            )
            .await;
            seat.calls = calls;
            let Ok(text) = said else {
                // The call went out and did not come back: it counts.
                break;
            };
            let answer = crate::council::parse::extract_json_object(&text);
            seat.held = answer.as_ref().and_then(|value| value["held"].as_bool());
            if seat.held.is_none() {
                break;
            }
            if seat.held == Some(false) && why.is_empty() {
                why = answer
                    .and_then(|value| value["why"].as_str().map(str::to_string))
                    .unwrap_or_default();
            }
        }
        Judged { why, seats }
    }

    fn team_data_dir(&self) -> Option<PathBuf> {
        self.data_dir().ok()
    }

    async fn finish(&self, mandate_id: &str) -> Result<(), String> {
        super::wire::send_finish(
            &TauriWire(self.app()?.clone()),
            &super::surface::SURFACE,
            Instant::now(),
            mandate_id,
        )
    }
}

fn refused(why: &str) -> Adopted {
    Adopted {
        outcome: Outcome::Refused,
        batch: String::new(),
        reasons: why.to_string(),
    }
}
