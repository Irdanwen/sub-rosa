//! Where the loop meets the trees (lot C7.7): what the parallel plan reads,
//! the folder of a card, the marks taken before a builder's turn and read
//! after it, and the merge step. Everything here is a no-op on a loop that
//! is not parallel ([`super::ledger::LoopRow::parallel`] is 0): the loop of
//! lot C7.5 is unchanged.

use std::collections::HashMap;
use std::path::PathBuf;

use serde_json::{json, Value};
use sqlx_sqlite::SqlitePool;

use super::drive::{live, Effects, Flow};
use super::ledger::{self, Line, Snapshot};
use super::plan_set::Ctx;
use crate::code::team::cards::{self, Author, LogKind};
use crate::code::team::parallel::watch::{self, Escape, Marks, Watched};
use crate::code::team::parallel::{clean, merge, rows, trees, Phase as TreePhase};
use crate::domain::types::AppError;

/// What the parallel plan reads, owned.
pub struct Owned {
    limit: usize,
    scopes: HashMap<String, Vec<String>>,
    serial: HashMap<String, String>,
    trees: HashMap<String, TreePhase>,
}

impl Owned {
    #[must_use]
    pub fn ctx(&self) -> Ctx<'_> {
        Ctx {
            limit: self.limit,
            scopes: &self.scopes,
            serial: &self.serial,
            trees: &self.trees,
        }
    }
}

/// The parallel plan's inputs, or `None` for a loop of one tree.
pub async fn context(pool: &SqlitePool, snapshot: &Snapshot) -> Result<Option<Owned>, AppError> {
    let limit = snapshot.row.parallel;
    if limit <= 0 {
        return Ok(None);
    }
    let mandate = snapshot.row.mandate_id.as_str();
    let scopes = cards::list(pool, mandate)
        .await?
        .into_iter()
        .map(|card| (card.id, card.scope))
        .collect();
    let serial = rows::serials(pool, mandate).await?.into_iter().collect();
    let trees = rows::of_mandate(pool, mandate)
        .await?
        .into_iter()
        .map(|row| (row.task_id, row.phase))
        .collect();
    Ok(Some(Owned {
        limit: usize::try_from(limit).unwrap_or(1),
        scopes,
        serial,
        trees,
    }))
}

fn on_error(error: &AppError) -> Flow {
    if ledger::transient(error) {
        Flow::Later(format!("{}: {}", error.code, error.message))
    } else {
        Flow::Stop(format!("{}: {}", error.code, error.message))
    }
}

/// Pauses a card for the pilot, and says why in its log.
pub async fn pause(pool: &SqlitePool, card: &str, why: &str) -> Result<(), AppError> {
    ledger::set_card_status(pool, card, "paused").await?;
    let text: String = why.chars().take(1_500).collect();
    cards::append(pool, card, LogKind::Question, Author::App, &text, None).await?;
    if let Some(tree) = rows::of_task(pool, card).await? {
        let _ = rows::advance(pool, &tree.id, tree.phase, TreePhase::Paused, &text).await;
    }
    Ok(())
}

/// The folder a card works in: its own tree in a parallel loop (made, or
/// adopted when it is there), the loop's folder otherwise. A tree that
/// cannot be had pauses the card and says why; it never falls back to the
/// person's folder.
pub(super) async fn card_tree<E: Effects>(
    pool: &SqlitePool,
    fx: &E,
    snapshot: &Snapshot,
    card: &str,
) -> Result<String, Flow> {
    if snapshot.row.parallel == 0 {
        return Ok(snapshot.row.tree.clone());
    }
    let Some(data) = fx.team_data_dir() else {
        return Err(Flow::Stop(
            "A loop in parallel needs the app's data folder.".into(),
        ));
    };
    match trees::ensure(pool, &data, &snapshot.row.mandate_id, card).await {
        Ok(row) if row.phase == TreePhase::Ready => Ok(row.path().to_string_lossy().into_owned()),
        Ok(row) => Err(Flow::Stop(format!(
            "The tree of a card is {}, not ready for a turn.",
            row.phase.as_str()
        ))),
        Err(error) if ledger::transient(&error) => Err(on_error(&error)),
        Err(error) => match pause(pool, card, &error.message).await {
            Ok(()) => Err(Flow::Continue),
            Err(again) => Err(on_error(&again)),
        },
    }
}

/// Every other tree of the loop that can be looked at, with what the watch
/// needs of it: its scope, whether a turn of its card is open now, and what
/// its own last turn left.
pub(crate) async fn watched(
    pool: &SqlitePool,
    snapshot: &Snapshot,
    own: &str,
) -> Result<Vec<Watched>, AppError> {
    let busy: Vec<&str> = snapshot
        .lines
        .iter()
        .filter(|line| line.state.is_open() && live(&line.id))
        .map(|line| line.task_id.as_str())
        .collect();
    let scopes: std::collections::HashMap<String, Vec<String>> =
        cards::list(pool, &snapshot.row.mandate_id)
            .await?
            .into_iter()
            .map(|card| (card.id, card.scope))
            .collect();
    Ok(rows::of_mandate(pool, &snapshot.row.mandate_id)
        .await?
        .into_iter()
        .filter(|row| {
            row.task_id != own && matches!(row.phase, TreePhase::Ready | TreePhase::Paused)
        })
        .map(|row| Watched {
            live: busy.contains(&row.task_id.as_str()),
            last_end: merge::last_end(snapshot, &row.task_id),
            scope: scopes.get(&row.task_id).cloned().unwrap_or_default(),
            folder: row.path(),
            task: row.task_id,
        })
        .collect())
}

/// The marks of a turn that runs in `tree`, taken before its line is
/// written, for ANY role: a turn is watched because it has a folder in a
/// tree of the loop, not because of what its role may do. A tree that
/// changed since its own last turn left it, with no turn of its own open, is
/// the card's pause before anything is asked of it.
pub(super) async fn marks_for<E: Effects>(
    pool: &SqlitePool,
    fx: &E,
    snapshot: &Snapshot,
    card: &str,
    tree: &str,
) -> Result<Value, Flow> {
    if snapshot.row.parallel == 0 {
        return Ok(Value::Null);
    }
    let Some(data) = fx.team_data_dir() else {
        return Err(Flow::Stop(
            "A loop in parallel needs the app's data folder.".into(),
        ));
    };
    let others = watched(pool, snapshot, card)
        .await
        .map_err(|e| on_error(&e))?;
    let settings = rows::settings(pool, &snapshot.row.mandate_id)
        .await
        .map_err(|e| on_error(&e))?;
    let main_ref = settings.map(|s| s.main_ref).unwrap_or_default();
    let (root, own) = (PathBuf::from(&snapshot.row.tree), PathBuf::from(tree));
    let marks =
        tokio::task::spawn_blocking(move || watch::take(&data, &root, &own, &others, &main_ref))
            .await
            .map_err(|error| Flow::Stop(error.to_string()))?;
    // A tree that cannot be checked whole is the card's pause with the
    // reason said, never a turn run on a partial look.
    let marks = match marks {
        Ok(marks) => marks,
        Err(error) if error.code == "code_team_watch_limit" => {
            return match pause(pool, card, &error.message).await {
                Ok(()) => Err(Flow::Continue),
                Err(again) => Err(on_error(&again)),
            };
        }
        Err(error) => return Err(on_error(&error)),
    };
    if let Some(last) = merge::last_end(snapshot, card) {
        if last != marks.own {
            let data = fx.team_data_dir().unwrap_or_default();
            let folder = PathBuf::from(tree);
            let gap = tokio::task::spawn_blocking(move || watch::chain_gap(&data, &folder, &last))
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or_default();
            let why = Escape {
                place: "chain".into(),
                names: gap,
            }
            .sentence();
            return match pause(pool, card, &why).await {
                Ok(()) => Err(Flow::Continue),
                Err(error) => Err(on_error(&error)),
            };
        }
    }
    serde_json::to_value(marks).map_err(|error| Flow::Stop(error.to_string()))
}

/// What a turn that ran in `line.tree` wrote outside it since its marks, and
/// the tree as it stands (the chain's next link). A parallel turn's line with
/// no marks counts as an escape: the check fails closed.
pub async fn escaped<E: Effects>(
    pool: &SqlitePool,
    fx: &E,
    snapshot: &Snapshot,
    line: &Line,
    scope: &[String],
) -> Result<watch::Seen, AppError> {
    let Some(data) = fx.team_data_dir() else {
        // Nothing to check with is no leave to skip the check.
        return Err(AppError::new(
            "code_team_watch_failed",
            "A loop in parallel needs the app's data folder.",
        ));
    };
    let Some(marks) = serde_json::from_value::<Marks>(line.detail["marks"].clone()).ok() else {
        return Ok(watch::Seen {
            escapes: vec![Escape {
                place: "marks".into(),
                names: vec!["the turn's marks are missing".into()],
            }],
            own_end: String::new(),
        });
    };
    let others: Vec<Watched> = watched(pool, snapshot, &line.task_id)
        .await?
        .into_iter()
        .filter(|other| marks.others.contains_key(&other.task))
        .collect();
    let (root, own) = (PathBuf::from(&snapshot.row.tree), PathBuf::from(&line.tree));
    let scope = scope.to_vec();
    tokio::task::spawn_blocking(move || watch::escapes(&data, &root, &own, &scope, &others, &marks))
        .await
        .map_err(|error| AppError::new("code_team_watch_failed", error.to_string()))?
}

/// The card is done and controlled: its tree is merged, or sent back.
pub(super) async fn merge_step<E: Effects>(
    pool: &SqlitePool,
    fx: &E,
    snapshot: &Snapshot,
    task: &str,
) -> Flow {
    let Some(data) = fx.team_data_dir() else {
        return Flow::Stop("A loop in parallel needs the app's data folder.".into());
    };
    let mandate = snapshot.row.mandate_id.as_str();
    match merge::merge(pool, &data, mandate, task).await {
        Ok(Ok(merged)) => {
            let names = match merged {
                merge::Merged::Commit { names, .. } => names,
                merge::Merged::Nothing => std::collections::BTreeSet::new(),
            };
            watch::note_merge(std::path::Path::new(&snapshot.row.tree), names);
            if let Ok(Some(row)) = rows::of_task(pool, task).await {
                let _ = clean::clear(pool, &data, &row).await;
            }
            Flow::Continue
        }
        Ok(Err(merge::Sent::Busy)) => Flow::Later("A merge is under way in this folder.".into()),
        Ok(Err(sent)) => match pause(pool, task, &sent.sentence()).await {
            Ok(()) => Flow::Continue,
            Err(error) => on_error(&error),
        },
        Err(error) if ledger::transient(&error) => on_error(&error),
        Err(error) => match pause(pool, task, &error.message).await {
            Ok(()) => Flow::Continue,
            Err(again) => on_error(&again),
        },
    }
}

/// What a restart finishes before it drives a parallel loop: the merges that
/// were under way, and the trees that were due for clearing.
pub async fn recover<E: Effects>(pool: &SqlitePool, fx: &E, mandate: &str) -> Result<(), AppError> {
    let Some(data) = fx.team_data_dir() else {
        return Ok(());
    };
    merge::recover(pool, &data, mandate).await?;
    clean::sweep(pool, &data, mandate).await?;
    Ok(())
}

/// The escapes as the card's log and the line's detail say them.
#[must_use]
pub fn said(escapes: &[Escape]) -> (String, Value) {
    let text = escapes
        .iter()
        .map(Escape::sentence)
        .collect::<Vec<_>>()
        .join("\n");
    (text, json!(escapes))
}
