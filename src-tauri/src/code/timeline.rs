//! The step timeline of a code run (ADR-0124, lots C1.1 and C1.2).
//!
//! The engine writes the folder itself; the timeline observes, it never
//! intercepts. Around every tool call that may modify the folder the
//! `subrosa_code` plugin asks the code service (`code::service`) to begin a
//! step and to end it; each end turns the folder into a tree in the shadow
//! store ([`shadow::Store`]), and the files that changed since the previous
//! snapshot become that call's step. What changes while no call is open is
//! a step too, attributed by the watcher ([`attribution`]) to a background
//! process an earlier call started, or to the person, by hand.
//!
//! Returning to a step puts back, file by file, what that step's tree has,
//! removing what was created since (a file a script wrote included), except
//! a file the person changed by hand after it: a rewind never undoes their
//! work. The rewind is itself a step, so it can be undone in turn.
//!
//! Step 0 is the folder when the run started; Code mode's review compares
//! with it (`code_review`, ADR-0090 addendum).

mod attribution;
pub mod shadow;
mod watch;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};

use crate::domain::types::AppError;
pub use attribution::Between;
use attribution::{Attributor, Owner, Window};
pub use shadow::{ChangeKind, Store};

/// Where the shadow stores live, under the app's data folder.
pub const TIMELINE_DIR: &str = "code-timeline";

/// Who made a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Attribution {
    /// The folder when the run started.
    Start,
    /// A tool call, between its beginning and its end.
    Tool,
    /// A background process an earlier call started.
    Background,
    /// The person, outside every call. Never undone by a rewind.
    Hand,
    /// A return to an earlier step.
    Rewind,
}

impl Attribution {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Tool => "tool",
            Self::Background => "background",
            Self::Hand => "hand",
            Self::Rewind => "rewind",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "start" => Self::Start,
            "tool" => Self::Tool,
            "background" => Self::Background,
            "hand" => Self::Hand,
            "rewind" => Self::Rewind,
            _ => return None,
        })
    }
}

/// What one step changed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    pub n: u32,
    pub attribution: Attribution,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args_digest: Option<String>,
    /// How a replacement found its text (`exact`, or the tolerant strategy
    /// that matched), recomputed by the plugin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strategy: Option<String>,
    /// The folder after the step.
    pub tree: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_tree: Option<String>,
    pub files: Vec<String>,
    /// For a rewind, the step it returned to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rewound_to: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    /// RFC 3339, UTC.
    pub at: String,
}

impl Step {
    #[must_use]
    pub fn step_id(&self) -> String {
        format!("step-{}", self.n)
    }
}

/// A call beginning.
#[derive(Clone, Debug, Default)]
pub struct CallBegin {
    pub call_id: String,
    pub tool_name: String,
    pub args_digest: Option<String>,
    /// Files the arguments name, as given (absolute or relative).
    pub paths: Vec<String>,
    pub strategy: Option<String>,
}

/// A call ending.
#[derive(Clone, Debug, Default)]
pub struct CallEnd {
    pub call_id: String,
    /// A background process the call left running.
    pub background: Option<(Option<String>, Option<u32>)>,
}

/// What a rewind did.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RewindReport {
    pub to: u32,
    /// The step that records the rewind, when anything changed.
    pub step: Option<u32>,
    pub restored: Vec<String>,
    pub removed: Vec<String>,
    /// Changed by hand after the step: left as they are.
    pub kept_by_hand: Vec<String>,
    pub refused: Vec<String>,
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

struct State {
    last_tree: String,
    next_n: u32,
    steps: Vec<Step>,
    pending: Vec<Step>,
    begins: HashMap<String, CallBegin>,
}

/// One run's timeline, live.
pub struct RunTimeline {
    pub run_id: String,
    store: Store,
    state: Mutex<State>,
    attributor: Arc<Mutex<Attributor>>,
    watcher: Mutex<Option<notify::RecommendedWatcher>>,
    changed: tokio::sync::Notify,
    closed: AtomicBool,
}

impl RunTimeline {
    /// A new run: step 0 is the folder now.
    pub fn start(run_id: &str, store: Store) -> Result<Self, AppError> {
        let tree = store.snapshot()?;
        let step = Step {
            n: 0,
            attribution: Attribution::Start,
            tool_call_id: None,
            tool_name: None,
            args_digest: None,
            strategy: None,
            tree: tree.clone(),
            before_tree: None,
            files: Vec::new(),
            rewound_to: None,
            cost_usd: None,
            at: now(),
        };
        store.pin(&format!("runs/{run_id}/0"), &tree)?;
        let timeline = Self::with_steps(run_id, store, vec![step.clone()])?;
        timeline.lock_state().pending.push(step);
        Ok(timeline)
    }

    /// A run that already has steps (a resumed run, or one read back from
    /// the database to rewind it).
    pub fn with_steps(run_id: &str, store: Store, mut steps: Vec<Step>) -> Result<Self, AppError> {
        steps.sort_by_key(|step| step.n);
        let last = steps.last().ok_or_else(|| {
            AppError::new("code_timeline_empty", "This run has no step to start from.")
        })?;
        let state = State {
            last_tree: last.tree.clone(),
            next_n: last.n + 1,
            steps,
            pending: Vec::new(),
            begins: HashMap::new(),
        };
        Ok(Self {
            run_id: run_id.to_string(),
            store,
            state: Mutex::new(state),
            attributor: Arc::new(Mutex::new(Attributor::new(watch::pid_alive))),
            watcher: Mutex::new(None),
            changed: tokio::sync::Notify::new(),
            closed: AtomicBool::new(false),
        })
    }

    pub fn folder(&self) -> &Path {
        self.store.folder()
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    fn lock_state(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn lock_attributor(&self) -> MutexGuard<'_, Attributor> {
        self.attributor
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Starts the folder's watcher (C1.2). Without it, attribution falls
    /// back on the processes alive at snapshot time.
    pub fn watch(&self) {
        let watcher = watch::start(self.folder(), self.attributor.clone());
        *self
            .watcher
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = watcher;
    }

    /// Stops the watcher and wakes whoever waits for steps, for the last
    /// time.
    pub fn close(&self) {
        self.watcher
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        self.closed.store(true, Ordering::SeqCst);
        self.changed.notify_one();
    }

    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Resolves when steps were recorded since the last [`Self::drain`].
    pub async fn changed(&self) {
        self.changed.notified().await;
    }

    /// The steps recorded since the last call, for whoever persists and
    /// reports them.
    pub fn drain(&self) -> Vec<Step> {
        std::mem::take(&mut self.lock_state().pending)
    }

    /// Every step so far.
    pub fn steps(&self) -> Vec<Step> {
        self.lock_state().steps.clone()
    }

    /// The strategy the plugin recomputed for a call.
    pub fn strategy_for(&self, call_id: &str) -> Option<String> {
        let state = self.lock_state();
        state
            .begins
            .get(call_id)
            .and_then(|begin| begin.strategy.clone())
            .or_else(|| {
                state
                    .steps
                    .iter()
                    .rev()
                    .find(|step| step.tool_call_id.as_deref() == Some(call_id))
                    .and_then(|step| step.strategy.clone())
            })
    }

    fn record(&self, state: &mut State, mut step: Step) {
        step.n = state.next_n;
        state.next_n += 1;
        if let Err(error) = self
            .store
            .pin(&format!("runs/{}/{}", self.run_id, step.n), &step.tree)
        {
            tracing::warn!(code = %error.code, "timeline: a step was not pinned");
        }
        state.steps.push(step.clone());
        state.pending.push(step);
        self.changed.notify_one();
    }

    /// The files named by a call's arguments, relative to the folder.
    fn hints(&self, paths: &[String]) -> BTreeSet<String> {
        paths
            .iter()
            .filter_map(|raw| {
                let path = Path::new(raw.trim());
                let relative: PathBuf = if path.is_absolute() {
                    path.strip_prefix(self.folder()).ok()?.to_path_buf()
                } else {
                    path.to_path_buf()
                };
                shadow::relative_name(&relative)
            })
            .collect()
    }

    /// Records what changed since the last snapshot while no call was open:
    /// the person's work, or a background process's.
    fn record_between(&self, state: &mut State, to: &str) -> Result<(), AppError> {
        let changes = self.store.diff(&state.last_tree, to)?;
        if changes.is_empty() {
            state.last_tree = to.to_string();
            return Ok(());
        }
        let mut groups: BTreeMap<Between, Vec<String>> = BTreeMap::new();
        {
            let mut attributor = self.lock_attributor();
            for name in changes.keys() {
                groups
                    .entry(attributor.between(name))
                    .or_default()
                    .push(name.clone());
            }
            attributor.forget_seen();
        }
        let before = state.last_tree.clone();
        for (who, files) in groups {
            let (attribution, call) = match who {
                Between::Hand => (Attribution::Hand, None),
                Between::Background(call) => (Attribution::Background, call),
            };
            let tool_name = (attribution == Attribution::Background && call.is_some())
                .then(|| "terminal".to_string());
            self.record(
                state,
                Step {
                    n: 0,
                    attribution,
                    tool_call_id: call,
                    tool_name,
                    args_digest: None,
                    strategy: None,
                    tree: to.to_string(),
                    before_tree: Some(before.clone()),
                    files,
                    rewound_to: None,
                    cost_usd: None,
                    at: now(),
                },
            );
        }
        state.last_tree = to.to_string();
        Ok(())
    }

    /// A call begins: the folder is snapshotted first, so what changed
    /// before it is not counted as its own.
    pub fn begin(&self, call: CallBegin) -> Result<(), AppError> {
        // The state stays locked through the snapshot: two calls beginning
        // at once must not compare their trees out of order.
        let mut state = self.lock_state();
        let tree = self.store.snapshot()?;
        if tree != state.last_tree {
            if self.lock_attributor().has_open_windows() {
                let changes = self.store.diff(&state.last_tree, &tree)?;
                let mut attributor = self.lock_attributor();
                for name in changes.keys() {
                    attributor.assign(name, None);
                }
                state.last_tree = tree.clone();
            } else {
                self.record_between(&mut state, &tree)?;
            }
        }
        let window = Window {
            call_id: call.call_id.clone(),
            tool_name: call.tool_name.clone(),
            hints: self.hints(&call.paths),
            before_tree: tree,
            files: BTreeSet::new(),
        };
        self.lock_attributor().open(window);
        state.begins.insert(call.call_id.clone(), call);
        Ok(())
    }

    /// A call ends: what changed since the last snapshot is assigned among
    /// the calls open (this one first), and this call's share is its step.
    /// Returns the step's number when it changed anything.
    pub fn end(&self, call: CallEnd) -> Result<Option<u32>, AppError> {
        let mut state = self.lock_state();
        if !self.lock_attributor().is_open(&call.call_id) {
            return Ok(None);
        }
        let tree = self.store.snapshot()?;
        let changes = self.store.diff(&state.last_tree, &tree)?;
        let window = {
            let mut attributor = self.lock_attributor();
            for name in changes.keys() {
                attributor.assign(name, Some(&call.call_id));
            }
            if let Some((process_id, pid)) = call.background.clone() {
                tracing::debug!(?process_id, ?pid, "timeline: a call left a process running");
                attributor.add_owner(Owner {
                    call_id: call.call_id.clone(),
                    pid,
                });
            }
            let window = attributor.close(&call.call_id);
            if !attributor.has_open_windows() {
                attributor.forget_seen();
            }
            window
        };
        state.last_tree = tree.clone();
        let begin = state.begins.remove(&call.call_id).unwrap_or_default();
        let Some(window) = window.filter(|w| !w.files.is_empty()) else {
            // Keep the strategy for the event that reports the call.
            if begin.strategy.is_some() {
                state.begins.insert(call.call_id.clone(), begin);
            }
            return Ok(None);
        };
        let n = state.next_n;
        self.record(
            &mut state,
            Step {
                n,
                attribution: Attribution::Tool,
                tool_call_id: Some(call.call_id),
                tool_name: Some(window.tool_name),
                args_digest: begin.args_digest,
                strategy: begin.strategy,
                tree,
                before_tree: Some(window.before_tree),
                files: window.files.into_iter().collect(),
                rewound_to: None,
                cost_usd: None,
                at: now(),
            },
        );
        Ok(Some(n))
    }

    /// Records what changed since the last snapshot, when no call is open
    /// (the end of a run, before a rewind). A call open defers it to that
    /// call's end.
    pub fn observe(&self) -> Result<(), AppError> {
        let mut state = self.lock_state();
        self.observe_locked(&mut state)
    }

    fn observe_locked(&self, state: &mut State) -> Result<(), AppError> {
        if self.lock_attributor().has_open_windows() {
            return Ok(());
        }
        let tree = self.store.snapshot()?;
        if tree != state.last_tree {
            self.record_between(state, &tree)?;
        }
        Ok(())
    }

    /// Returns the folder to step `to`: every file that differs from that
    /// step's tree is put back (written, or removed when the step did not
    /// have it), except the files changed by hand after it.
    pub fn rewind(&self, to: u32) -> Result<RewindReport, AppError> {
        let mut state = self.lock_state();
        if self.lock_attributor().has_open_windows() {
            return Err(AppError::new(
                "code_timeline_busy",
                "A tool call is running. Stop the turn before going back to a step.",
            ));
        }
        // What the person changed since the last step is recorded first, so
        // it is marked as theirs and kept.
        self.observe_locked(&mut state)?;
        let Some(target) = state.steps.iter().find(|step| step.n == to).cloned() else {
            return Err(AppError::new(
                "code_timeline_no_step",
                "This run has no such step.",
            ));
        };
        if !self.store.has_tree(&target.tree) {
            return Err(AppError::new(
                "code_timeline_step_gone",
                "This step is no longer kept: the timeline dropped it to stay within its size limit.",
            ));
        }
        let by_hand: BTreeSet<String> = state
            .steps
            .iter()
            .filter(|step| step.n > to && step.attribution == Attribution::Hand)
            .flat_map(|step| step.files.iter().cloned())
            .collect();
        let changes = self.store.diff(&target.tree, &state.last_tree)?;
        let (kept, names): (Vec<String>, Vec<String>) =
            changes.into_keys().partition(|name| by_hand.contains(name));
        let restored = self.store.restore(&target.tree, &names)?;
        let mut report = RewindReport {
            to,
            step: None,
            restored: restored.written,
            removed: restored.removed,
            kept_by_hand: kept,
            refused: restored.refused,
        };
        let tree = self.store.snapshot()?;
        if tree != state.last_tree {
            let files: Vec<String> = self
                .store
                .diff(&state.last_tree, &tree)?
                .into_keys()
                .collect();
            let before = state.last_tree.clone();
            let n = state.next_n;
            self.record(
                &mut state,
                Step {
                    n,
                    attribution: Attribution::Rewind,
                    tool_call_id: None,
                    tool_name: None,
                    args_digest: None,
                    strategy: None,
                    tree: tree.clone(),
                    before_tree: Some(before),
                    files,
                    rewound_to: Some(to),
                    cost_usd: None,
                    at: now(),
                },
            );
            report.step = Some(n);
            state.last_tree = tree;
        }
        // What the rewind wrote is not the person's: the watcher's reports
        // of it are dropped.
        self.lock_attributor().forget_seen();
        Ok(report)
    }
}

/// The store root under a data folder.
#[must_use]
pub fn store_root(data_dir: &Path) -> PathBuf {
    data_dir.join(TIMELINE_DIR)
}

#[cfg(test)]
mod tests;
