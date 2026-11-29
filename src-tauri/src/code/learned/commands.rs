//! The learned rules' one Tauri command (lot C8.5, ADR-0145), which the
//! window alone invokes: the person's review gestures in, the proposals
//! out, and the person's answer to each.
//!
//! The chat's Code mode record names the project and the run
//! (`code_review::record_in`): no folder or run comes from the window.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::{distill, Answer, AnswerError, Noted, Proposal};
use crate::domain::types::AppError;

/// What the window asks.
#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Request {
    /// The person's comments, sent with "Ask for a fix" (or a revert the
    /// window saw): recorded, then distilled.
    Note {
        #[serde(rename = "sessionId")]
        session_id: String,
        noted: Vec<Noted>,
    },
    /// Distill what was recorded and not yet read.
    Propose {
        #[serde(rename = "sessionId")]
        session_id: String,
    },
    /// The pending and accepted rules of the chat's project.
    List {
        #[serde(rename = "sessionId")]
        session_id: String,
    },
    /// The person's answer to one proposal.
    Answer {
        #[serde(rename = "sessionId")]
        session_id: String,
        id: String,
        #[serde(flatten)]
        answer: Answer,
    },
}

/// What the person reads when their answer was not kept.
fn refused(refusal: super::Refusal) -> AppError {
    use super::Refusal;
    match refusal {
        Refusal::LineBreak => AppError::new(
            "code_learned_line_break",
            "A rule is one sentence on one line. Remove the line break, then accept again.",
        ),
        Refusal::KindRefused => AppError::new(
            "code_learned_write_it",
            "Write the rule in your own words first, then accept it.",
        ),
        Refusal::HoldsSecret => AppError::new(
            "code_learned_secret",
            "This rule holds what looks like a secret, so Sub Rosa does not keep it.",
        ),
        Refusal::Widens => AppError::new(
            "code_learned_widens",
            "A rule Sub Rosa learns only restricts what the agent does. Write it so it avoids or asks, never so it allows.",
        ),
        _ => AppError::new(
            "code_learned_not_a_rule",
            "Write the rule as one sentence that says what to do, not a question, without a code block or a comment.",
        ),
    }
}

fn failed(error: impl std::fmt::Display) -> AppError {
    tracing::warn!(%error, "learned rules");
    AppError::new(
        "code_learned_failed",
        "Sub Rosa could not read or write the rules it learns from your reviews.",
    )
}

/// The runtime that will load the project's context file: the one the
/// app launches, found by the same resolution and asked as it is laid out
/// (fifth pass, E1), or exactly why there is none, and then nothing is
/// written.
fn runtime(
    app: &tauri::AppHandle,
) -> Result<super::runtime_judge::Runtime, super::runtime_judge::Unjudged> {
    super::runtime_judge::runtime_for(
        crate::hermes_bridge::headless::installed_hermes_runtime(app).as_ref(),
    )
}

type Found = Result<super::runtime_judge::Runtime, super::runtime_judge::Unjudged>;

/// [`super::listed`] off the async threads: it asks the runtime.
async fn listed(store: &Path, root: &Path, runtime: Found) -> Result<Vec<Proposal>, AppError> {
    let (store, root) = (store.to_path_buf(), root.to_path_buf());
    tokio::task::spawn_blocking(move || super::listed(&store, &root, runtime.as_ref()))
        .await
        .map_err(failed)?
        .map_err(failed)
}

/// What the person reads when the runtime could not be asked: the exact
/// reason, nothing promised (fifth pass).
pub(super) fn unjudged(why: &super::runtime_judge::Unjudged) -> AppError {
    use super::runtime_judge::Unjudged;
    match why {
        Unjudged::NotInstalled => AppError::new(
            "code_learned_no_runtime",
            "No agent runtime is installed: none ships with this build, and none is in Sub Rosa's data folder at the version it pins. Nothing was written.",
        ),
        Unjudged::UnknownCommand { .. } => AppError::new(
            "code_learned_runtime_unknown",
            "JUNE_HERMES_COMMAND names a command Sub Rosa cannot ask: it is neither a bundled launcher nor a virtual environment's hermes. Nothing was written.",
        ),
        Unjudged::NoInterpreter { .. } => AppError::new(
            "code_learned_runtime_no_python",
            "The agent's runtime has no interpreter where its layout puts it. Nothing was written.",
        ),
        Unjudged::NoSource { .. } => AppError::new(
            "code_learned_runtime_no_source",
            "The agent's runtime has no source where its layout puts it. Nothing was written.",
        ),
        Unjudged::TimedOut => AppError::new(
            "code_learned_runtime_slow",
            "The agent's runtime did not answer within 20 seconds. Nothing was written.",
        ),
        Unjudged::Failed { .. } => AppError::new(
            "code_learned_runtime_failed",
            "The agent's runtime failed when Sub Rosa asked it. Nothing was written.",
        ),
    }
}

/// What the person reads when Sub Rosa does not write the file (fifth
/// pass, B2, B5, B6): the card names the file.
pub(super) fn unwritable(why: &super::agents_md::Unwritable) -> AppError {
    use super::agents_md::Unwritable;
    match why {
        Unwritable::NotAFile { .. } => AppError::new(
            "code_learned_not_a_file",
            "A context file of this folder is not a regular file, so the agent's runtime would wait on it. Sub Rosa wrote nothing.",
        ),
        Unwritable::TooLarge { .. } => AppError::new(
            "code_learned_too_large",
            "A context file of this folder is larger than 96 KB, so Sub Rosa does not ask the runtime about it nor rewrite it. Nothing was written.",
        ),
        Unwritable::ReadOnly { .. } => AppError::new(
            "code_learned_read_only",
            "The context file is read-only, so Sub Rosa does not write it.",
        ),
        Unwritable::FolderReadOnly => AppError::new(
            "code_learned_folder_read_only",
            "This folder is read-only, so Sub Rosa writes no rule in it.",
        ),
        Unwritable::Link { .. } => AppError::new(
            "code_learned_link",
            "The context file is a link Sub Rosa does not write through: only an AGENTS.md that links to the CLAUDE.md beside it is. Nothing was written.",
        ),
        Unwritable::Masks { .. } => AppError::new(
            "code_learned_masked",
            "A file the agent loads first is a link out of this folder and hides the rule: the agent would not read it. Nothing was written.",
        ),
    }
}

fn data_dir(app: &tauri::AppHandle) -> Result<PathBuf, AppError> {
    crate::app_paths::app_data_dir(app).map_err(failed)
}

/// The chat's project and run.
fn chat_run(dir: &Path, session_id: &str) -> Result<(PathBuf, String), AppError> {
    match crate::code_review::record_in(dir, session_id) {
        crate::code_review::CodeRecord::Timeline { run_id, folder } => Ok((folder, run_id)),
        _ => Err(AppError::new(
            "code_learned_no_run",
            "Turn Code mode on in this chat to learn from your review.",
        )),
    }
}

/// Records one revert of a part of a change (from `code_review_hunk`):
/// best effort, a failure is logged.
pub fn note_revert(app: &tauri::AppHandle, root: &Path, run_id: &str, path: &str, part: &str) {
    let Ok(dir) = data_dir(app) else {
        return;
    };
    let noted = Noted {
        gesture: super::Gesture::Revert,
        path: path.to_string(),
        words: None,
        part: Some(part.to_string()),
    };
    if let Err(error) = super::note(&dir.join(super::STORE), root, run_id, &noted) {
        tracing::warn!(%error, "a reverted part was not recorded for the learned rules");
    }
}

/// What a distillation of the project's unread signals proposed. Best
/// effort for the person: a distiller that does not answer proposes
/// nothing, and the signals stay unread for the next one.
pub async fn propose_with(
    store: &Path,
    root: &Path,
    distiller: &dyn distill::Distiller,
) -> Result<super::Admitted, String> {
    let key = super::project_key(root)?;
    let unread: Vec<super::Signal> = super::load(store)?
        .projects
        .get(&key)
        .map(|project| {
            project
                .signals
                .iter()
                .filter(|signal| !signal.distilled)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if unread.is_empty() {
        return Ok(super::Admitted::default());
    }
    let home = std::env::var_os("HOME").map(|home| home.to_string_lossy().into_owned());
    let prompt = distill::render(&unread, home.as_deref());
    let reply = distiller
        .distill(&prompt)
        .await
        .map_err(|failure| format!("the distiller did not answer: {failure:?}"))?;
    // A reply off the schema proposes nothing; the signals it read are
    // read all the same (asking again would cost again for the same text).
    let candidates = distill::parse(&reply.content, &prompt).unwrap_or_default();
    let handed: Vec<String> = prompt.ids.iter().map(|(_, id)| id.clone()).collect();
    super::change(store, |whole| {
        let project = whole.projects.entry(key).or_default();
        Ok(super::admit(
            project,
            &candidates,
            &handed,
            &reply.model,
            distill::LEARNED_RULES_PROMPT_VERSION,
        ))
    })
}

#[tauri::command]
pub async fn code_learned_rules(
    app: tauri::AppHandle,
    request: Request,
) -> Result<Vec<Proposal>, AppError> {
    let dir = data_dir(&app)?;
    let store = dir.join(super::STORE);
    let runtime = runtime(&app);
    match request {
        Request::Note { session_id, noted } => {
            let (root, run_id) = chat_run(&dir, &session_id)?;
            for one in noted.iter().take(32) {
                super::note(&store, &root, &run_id, one).map_err(failed)?;
            }
            propose(&store, &root).await;
            listed(&store, &root, runtime).await
        }
        Request::Propose { session_id } => {
            let (root, _) = chat_run(&dir, &session_id)?;
            propose(&store, &root).await;
            listed(&store, &root, runtime).await
        }
        Request::List { session_id } => {
            let (root, _) = chat_run(&dir, &session_id)?;
            listed(&store, &root, runtime).await
        }
        Request::Answer {
            session_id,
            id,
            answer,
        } => {
            let (root, _) = chat_run(&dir, &session_id)?;
            // The person's gesture on the desk: what accepting, editing,
            // refusing or withdrawing a learned rule requires (ADR-0141's
            // closed list of makers, ADR-0145).
            let gesture = crate::code::auto::authority::PersonGesture::desk_card();
            let answered = tokio::task::spawn_blocking({
                let store = store.clone();
                let root = root.clone();
                let runtime = runtime.clone();
                move || super::answer(&store, &root, &id, &answer, &gesture, runtime.as_ref())
            })
            .await
            .map_err(failed)?;
            match answered {
                Ok(_) => listed(&store, &root, runtime).await,
                Err(AnswerError::Refused(refusal)) => Err(refused(refusal)),
                Err(AnswerError::WouldSilence { findings, already }) => {
                    tracing::warn!(?findings, already, "a learned rule would silence the context file");
                    Err(if already {
                        AppError::new(
                            "code_learned_already_silenced",
                            "The agent already ignores this project's context file: its scanner reads part of it as an injection. Sub Rosa does not write in it until that part is changed.",
                        )
                    } else {
                        AppError::new(
                            "code_learned_would_silence",
                            "With this rule, the agent would ignore all of the project's context file, so Sub Rosa did not write it. Reword it with Edit.",
                        )
                    })
                }
                Err(AnswerError::Elsewhere { file }) => {
                    tracing::warn!(%file, "the runtime loads a context file Sub Rosa does not write");
                    Err(AppError::new(
                        "code_learned_elsewhere",
                        "The agent reads a context file Sub Rosa does not write here, so the rule was not written. Add it to that file yourself.",
                    ))
                }
                Err(AnswerError::Resembles { file, existing }) => {
                    tracing::info!(%file, %existing, "a learned rule looks like a line already there");
                    Err(AppError::new(
                        "code_learned_resembles",
                        "The file already has a line that looks like this one. Compare them, then write yours only if it is another rule.",
                    ))
                }
                Err(AnswerError::Unjudged(why)) => {
                    tracing::warn!(?why, "the runtime could not judge the context file");
                    Err(unjudged(&why))
                }
                Err(AnswerError::Unwritable(why)) => {
                    tracing::warn!(?why, "a context file Sub Rosa does not write");
                    Err(unwritable(&why))
                }
                Err(AnswerError::Changed { file }) => {
                    tracing::warn!(%file, "the context file changed while it was judged");
                    Err(AppError::new(
                        "code_learned_changed",
                        "The context file changed while Sub Rosa checked the rule, so nothing was written over it.",
                    ))
                }
                Err(AnswerError::Held(held)) => {
                    tracing::info!(?held, "a paragraph shown, not copied");
                    Err(AppError::new(
                        "code_learned_write_it_yourself",
                        "Sub Rosa does not copy this paragraph as it is. Write the rule in your own words with Edit, then accept it.",
                    ))
                }
                Err(AnswerError::Unclosed) => Err(AppError::new(
                    "code_learned_unclosed",
                    "The project's context file ends inside a code block or a comment, so Sub Rosa does not write it. Close the block, then accept again.",
                )),
                Err(AnswerError::SharedName) => Err(AppError::new(
                    "code_learned_shared_name",
                    "The project's context file has another name on this disk (a hard link), so Sub Rosa does not write it. The rule was not kept.",
                )),
                Err(AnswerError::NotWritten(message)) => {
                    tracing::warn!(%message, "a learned rule was not written");
                    Err(AppError::new(
                        "code_learned_not_written",
                        "The project's context file could not be written, so the rule was not kept.",
                    ))
                }
                Err(AnswerError::Unknown | AnswerError::NotPending) => Err(AppError::new(
                    "code_learned_answered",
                    "This rule was already answered. Refresh the list.",
                )),
                Err(AnswerError::Store(message)) => Err(failed(message)),
            }
        }
    }
}

/// Marks the proposals that come from a run of the chat `session_id` as
/// coming from a deleted chat (lot C8.5, second pass, B7): the runs are
/// the database's, the marks the store's. The rules stay in force.
pub async fn chat_runs_gone(
    store: &Path,
    pool: &sqlx_sqlite::SqlitePool,
    session_id: &str,
) -> Result<usize, String> {
    let runs = crate::code::runs::ids_for_session(pool, session_id)
        .await
        .map_err(|error| error.message)?;
    let store = store.to_path_buf();
    tokio::task::spawn_blocking(move || super::mark_runs_gone(&store, &runs))
        .await
        .map_err(|error| error.to_string())?
}

/// After a desktop chat was deleted: best effort, a failure is logged.
pub async fn chat_deleted(app: &tauri::AppHandle, session_id: &str) {
    let Ok(dir) = data_dir(app) else {
        return;
    };
    let result = match crate::commands::repositories(app).await {
        Ok(repos) => chat_runs_gone(&dir.join(super::STORE), &repos.pool, session_id).await,
        Err(error) => Err(error.message),
    };
    if let Err(error) = result {
        tracing::warn!(%error, "the learned rules could not note a deleted chat");
    }
}

/// Distills with the person's key, best effort.
async fn propose(store: &Path, root: &Path) {
    let distiller = distill::CarpeDistiller::app();
    if let Err(error) = propose_with(store, root, distiller.as_ref()).await {
        tracing::warn!(%error, "no rule was learned from this review");
    }
}
