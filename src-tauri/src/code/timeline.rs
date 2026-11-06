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
//! removing what was created since (a file a script wrote included). Only
//! what a tool call certainly changed is undone: a file the person changed
//! by hand after the step keeps their last version, and so, unless the
//! rewind is asked to include them, does a file whose change is uncertain
//! (a background process's, or one a call may not have made). The rewind is
//! itself a step, so it can be undone in turn.
//!
//! A call that never ends (its runtime was killed mid-call, its end was
//! lost) is closed when its runtime is gone, when its session's turn ends,
//! or after [`WINDOW_TTL`]: a rewind is never refused for long.
//!
//! Step 0 is the folder when the run started; Code mode's review compares
//! with it (`code_review`, ADR-0090 addendum).

mod attribution;
mod git_index;
mod journal;
mod kept;
pub mod lock;
pub mod maintain;
mod origins;
mod report;
mod rewind;
pub mod shadow;
mod watch;

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::domain::types::AppError;
pub use attribution::Between;
use attribution::{Attributor, Owner, Window};
use kept::{hidden_folders, large_states, EmptyRecord};
pub use lock::FolderLock;
pub use maintain::{maintain, size as store_size, StoreSize};
pub use origins::{discard_git, git_is_foreign};
pub use report::RewindReport;
pub use shadow::nested::Discarded;
pub use shadow::{ChangeKind, LeftOut, LeftOutWhy, Store};
pub(crate) use watch::pid_alive;

/// A call open longer than this is closed as if it had ended.
pub const WINDOW_TTL: Duration = Duration::from_secs(60 * 60);
/// The calls a run follows at once; past it a beginning is not tracked
/// (and its call runs untracked), so no flood of beginnings can hold the
/// timeline.
pub const MAX_OPEN_WINDOWS: usize = 64;
/// The call ids remembered as ended, so a beginning that arrives after its
/// own end opens nothing.
const MAX_ENDED: usize = 512;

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
    /// A background process an earlier call started. Uncertain: kept by a
    /// rewind unless it is asked to include it.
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
    /// Of `files`, those the call may not have made (see `attribution`):
    /// kept by a rewind unless it is asked to include them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uncertain: Vec<String>,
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
    /// The session the call runs in (a delegated child's own).
    pub session_id: String,
    /// The runtime process that reports it.
    pub runtime_pid: Option<u32>,
    pub args_digest: Option<String>,
    /// Files the arguments name, as given (absolute or relative).
    pub paths: Vec<String>,
    pub strategy: Option<String>,
}

/// A call ending.
#[derive(Clone, Debug, Default)]
pub struct CallEnd {
    pub call_id: String,
    /// The tool, when the runtime says (it matters when the beginning never
    /// arrived).
    pub tool_name: Option<String>,
    /// A background process the call left running.
    pub background: Option<(Option<String>, Option<u32>)>,
}

/// Why a rewind keeps a file instead of undoing it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Keep {
    Hand,
    Uncertain,
}

fn keep_reason(step: &Step, name: &str, include_uncertain: bool) -> Option<Keep> {
    match step.attribution {
        Attribution::Hand => Some(Keep::Hand),
        Attribution::Background if !include_uncertain => Some(Keep::Uncertain),
        Attribution::Tool if !include_uncertain && step.uncertain.iter().any(|f| f == name) => {
            Some(Keep::Uncertain)
        }
        _ => None,
    }
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// What readers see of the run (`steps`, `reasons`, `left_out`,
/// `repeats`, `drain`): published by the writers under its own lock, held
/// only to copy, never while git runs. A reader never waits for a snapshot.
#[derive(Default)]
struct View {
    steps: Vec<Step>,
    pending: Vec<Step>,
    /// Why each step of this session is uncertain, by step number (kept in
    /// memory only: the rows hold which files are uncertain, not why).
    reasons: BTreeMap<u32, Vec<Uncertainty>>,
    /// What the last snapshot could not record.
    left_out: Arc<Vec<LeftOut>>,
    /// What the snapshot behind each step of this session could not
    /// record (the same list shared while it does not change).
    step_left_out: BTreeMap<u32, Arc<Vec<LeftOut>>>,
    /// How many calls each empty, partial step stands for, beyond the one
    /// that made it (kept in the store with what the snapshots missed).
    repeats: BTreeMap<u32, u32>,
    /// The steps whose count grew since the last [`RunTimeline::take_repeated`].
    repeated: BTreeSet<u32>,
    /// The strategy of each call begun and not yet reported.
    strategies: HashMap<String, String>,
}

struct State {
    last_tree: String,
    next_n: u32,
    /// A rewind that stopped (an error, or the process killed and its
    /// journal replayed at this opening): the next changes are its writes,
    /// recorded as a `Rewind` step, never as the person's.
    rewind_pending: Option<journal::Pending>,
    begins: HashMap<String, CallBegin>,
    ended: VecDeque<String>,
    /// When the last snapshot of the folder started, so beginnings that
    /// waited for it share it rather than take their own.
    snapshot_at: Option<Instant>,
    /// What the last snapshot could not record (`Store::snapshot_frozen`),
    /// shared with the steps it stands behind (`step_left_out`).
    left_out: Arc<Vec<LeftOut>>,
    /// The last step recorded when it was an empty, partial step of a call
    /// (nothing visible changed, something stayed hidden), with the hidden
    /// set it named: a next one just like it is counted on it, not
    /// recorded again (`repeats`).
    last_empty: Option<(u32, Vec<String>)>,
    /// Of it, what a later snapshot may record (a folder past the cap, a
    /// file git could not read), by path.
    missed: BTreeMap<String, LeftOutWhy>,
    /// Of `missed`, what is new since the snapshot before (not missed
    /// then): it makes the steps open at that moment uncertain. A miss that
    /// persists makes every step PARTIAL instead (`Uncertainty::partial`):
    /// no step is "sure" while something stays hidden, but the files a step
    /// shows were seen, and stay restorable.
    fresh: BTreeSet<String>,
    /// Fresh misses no step between calls has carried yet: the next one is
    /// uncertain and says why.
    fresh_pending: BTreeMap<String, LeftOutWhy>,
    /// For each call whose window was open at a snapshot that found a fresh
    /// miss, those misses: its step is uncertain and says why, whatever
    /// another window's step already said.
    fresh_windows: BTreeMap<String, Vec<Uncertainty>>,
    /// What an earlier snapshot missed and a later one recorded, until a
    /// step names it: that step is uncertain for those files (they were
    /// written before it, by whoever). With how many snapshots ago it was
    /// caught up: one no step named within two snapshots changed nothing
    /// visible, and goes.
    caught_up: BTreeMap<String, (LeftOutWhy, u8)>,
    /// What git runs or reads as rules, as the last snapshot printed it: a
    /// change at the next one makes the steps open then uncertain
    /// (`LeftOutWhy::GitChanged`).
    git_print: Option<shadow::print::GitPrint>,
    /// The person's nested repositories renamed whole, at the last snapshot.
    renamed: Vec<shadow::git::Renamed>,
    /// The files first seen under a folder an earlier snapshot of the run
    /// could not read or skipped (recorded late): a rewind never removes
    /// one, it may have been there at the step it goes back to.
    /// Each with the folder the snapshot could not read or left out.
    late: BTreeMap<String, String>,
    /// Where each foreign `.git` comes from, by its identity (`dev:ino`):
    /// `foreign` when it appeared during the run where the walk sees
    /// everything, `unknown` when it may have been there before (met at the
    /// start, or under a folder a snapshot could not read). `discard-git`
    /// asks for one more confirmation for the second (D2).
    git_origins: BTreeMap<String, String>,
    /// For each call's step, the nested repositories of the person's whose
    /// `HEAD`, index or refs moved while it was open (R1).
    repo_moved: BTreeMap<u32, Vec<String>>,
    /// For each step, the folders its snapshot could not read or left out
    /// (K1b): kept with the run, so a rewind taken up again still knows
    /// whether a folder stood at the step. An empty list is not kept.
    step_hidden: BTreeMap<u32, Vec<String>>,
    /// The first step `step_hidden` is kept for (a run an earlier version
    /// began has none before it): before it, nothing is known.
    hidden_from: Option<u32>,
    /// The quarantines of `discard-git` the last snapshot gave back to the
    /// walk (and the `.git` paths it named): what stays of them is the
    /// agent's, recorded as a background's change, never by hand (Q1c).
    from_quarantine: BTreeSet<String>,
    /// The empty folders the last snapshot met (`Taken::empty_folders`).
    empty_now: Vec<String>,
    /// The empty folders behind each step, by differences, bounded, from
    /// `hidden_from` (Q2, E).
    empty: EmptyRecord,
    /// The state of each nested repository of the person's (`HEAD`, index,
    /// refs) at the last snapshot (`Store::repo_states`).
    repo_states: BTreeMap<String, String>,
    /// For each open call, the nested repositories of the person's whose
    /// state moved while it was open: what its step shows of their files
    /// is uncertain (the person may have checked out, committed, reset).
    repo_windows: BTreeMap<String, BTreeSet<String>>,
    /// Each file over the size threshold the snapshots name (`Large`, never
    /// recorded), by what `lstat` says of it: one that goes or changes is
    /// named by the next step, never in silence.
    large: BTreeMap<String, String>,
}

/// Why a step is uncertain: a path its snapshot could not record, or one an
/// earlier snapshot missed and this step recorded late.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Uncertainty {
    pub path: String,
    pub why: LeftOutWhy,
    /// Recorded late by this step (an earlier one missed it), rather than
    /// missed by this step.
    pub caught_up: bool,
    /// The step is partial, not uncertain: this path stayed hidden through
    /// it (a folder that cannot be read, a `.git` entry, a complaint), so
    /// what it shows is not everything; the files it shows were seen and
    /// a rewind restores them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub partial: bool,
    /// The step names at most [`REASONS_CAP`] hidden paths: this entry, the
    /// last, says how many more there are (`path` is then `.`).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub more: u32,
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_zero(value: &u32) -> bool {
    *value == 0
}

/// How many hidden paths a step names; past it, one entry says how many
/// more (the full list is the snapshot's `left_out`).
pub const REASONS_CAP: usize = 50;

/// What a run's snapshots missed and caught up, kept in its store
/// (`Store::keep_missed`).
#[derive(Default, Serialize, Deserialize)]
struct KeptMissed {
    missed: BTreeMap<String, LeftOutWhy>,
    caught_up: BTreeMap<String, (LeftOutWhy, u8)>,
    /// Fresh misses no step carried yet: after a restart, the next step
    /// still carries them (uncertain), never only partial.
    #[serde(default)]
    fresh_pending: BTreeMap<String, LeftOutWhy>,
    /// How many calls each empty, partial step stands for (`View::repeats`).
    #[serde(default)]
    repeats: BTreeMap<u32, u32>,
    /// The last print of what git runs (`State::git_print`): a run taken up
    /// again still sees a change made while it was away.
    #[serde(default)]
    git_print: Option<shadow::print::GitPrint>,
    /// The files recorded late, each with its hidden folder (`State::late`),
    /// kept across a restart.
    #[serde(default)]
    late_under: BTreeMap<String, String>,
    /// The files over the size threshold, as last seen (`State::large`).
    #[serde(default)]
    large: BTreeMap<String, String>,
    /// Where each foreign `.git` comes from (`State::git_origins`).
    #[serde(default)]
    git_origins: BTreeMap<String, String>,
    /// The repositories that moved during each step (`State::repo_moved`).
    #[serde(default)]
    repo_moved: BTreeMap<u32, Vec<String>>,
    /// The folders each step's snapshot hid (`State::step_hidden`).
    #[serde(default)]
    step_hidden: BTreeMap<u32, Vec<String>>,
    #[serde(default)]
    hidden_from: Option<u32>,
    /// The empty folders behind each step (`State::empty`).
    #[serde(default)]
    empty_record: EmptyRecord,
}

/// Whether `file` is `prefix` or under it.
fn is_under(file: &str, prefix: &str) -> bool {
    prefix == "." || file == prefix || file.starts_with(&format!("{prefix}/"))
}

/// One run's timeline, live.
pub struct RunTimeline {
    pub run_id: String,
    store: Store,
    state: Mutex<State>,
    view: Mutex<View>,
    attributor: Arc<Mutex<Attributor>>,
    watcher: Mutex<Option<notify::RecommendedWatcher>>,
    changed: tokio::sync::Notify,
    closed: AtomicBool,
    /// The folder's lock, while this run is followed live.
    held: Mutex<Option<FolderLock>>,
    window_ttl: Duration,
    /// The last time the runtime said anything about this run (a call
    /// beginning or ending, a turn ending), and whether a turn ended since
    /// the last call began.
    activity: Mutex<(Instant, bool)>,
    /// How many snapshots beginnings took (the others shared one).
    begin_snapshots: std::sync::atomic::AtomicUsize,
    /// Whether this process held the folder's lock when step 0 was taken.
    started_held: AtomicBool,
}

/// What a run says when the rules of what it leaves out are not frozen.
#[must_use]
pub fn unfrozen() -> AppError {
    AppError::new(
        "code_timeline_unfrozen",
        "What this run leaves out of its steps could not be kept, so no step is recorded. Start a new run.",
    )
}

/// The key a run's frozen exclusions are kept under in its store.
#[must_use]
pub fn frozen_key(run_id: &str) -> String {
    format!("run-{run_id}")
}

/// A call that lasts longer than this may overlap the person's own edits:
/// what it changed without naming it is uncertain.
pub const LONG_CALL: Duration = Duration::from_secs(30);

impl RunTimeline {
    /// A new run: step 0 is the folder now.
    pub fn start(run_id: &str, store: Store) -> Result<Self, AppError> {
        // The store follows the run from step 0: what step 0 reads in full
        // is the proof a later `.git` is the run's; the person's nested
        // repositories are recorded apart from it.
        let store = store.for_run(run_id);
        let held = lock::held_here(store.dir());
        let taken = store.snapshot_taken()?;
        let renamed = taken.renamed.clone();
        let tree = taken.tree.clone();
        // What the steps leave out is decided now, once: a rule the agent
        // writes later (a `.gitignore`) never hides a change from a step
        // (`Store::snapshot_frozen`).
        // Failing closed: a run whose rules could not be frozen does not
        // start (its steps would otherwise read the agent's rules again).
        store.freeze(&frozen_key(run_id)).map_err(|error| {
            tracing::warn!(code = %error.code, "timeline: what is left out could not be frozen");
            unfrozen()
        })?;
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
            uncertain: Vec::new(),
            rewound_to: None,
            cost_usd: None,
            at: now(),
        };
        store.pin(&format!("runs/{run_id}/0"), &tree)?;
        // What the start holds only through the person's repository (staged
        // work) is copied in, so their `gc` cannot take step 0 away.
        match store
            .borrowed_names(&tree)
            .and_then(|names| store.secure(&tree, &names))
        {
            Ok(gone) if !gone.is_empty() => {
                tracing::warn!(
                    files = gone.len(),
                    "timeline: the start names content no store has"
                );
            }
            Ok(_) => {}
            Err(error) => {
                tracing::debug!(code = %error.code, "timeline: the start was not secured")
            }
        }
        let timeline = Self::with_steps(run_id, store, vec![step.clone()])?;
        timeline.started_held.store(held, Ordering::SeqCst);
        // What step 0 could not record is published with it.
        {
            let left_out = Arc::new(taken.left_out);
            let mut state = timeline.lock_state();
            // The print every later step is compared with.
            state.git_print = taken.git_print;
            state.repo_states = timeline.store.repo_states();
            timeline.classify_gits(&mut state, &left_out, true);
            state.large = large_states(
                timeline.store.folder(),
                left_out
                    .iter()
                    .filter(|left| left.why == LeftOutWhy::Large)
                    .map(|left| left.path.clone()),
            );
            state.left_out = Arc::clone(&left_out);
            let mut view = timeline.lock_view();
            view.left_out = Arc::clone(&left_out);
            view.step_left_out.insert(0, Arc::clone(&left_out));
            drop(view);
            state.hidden_from = Some(0);
            let hidden = hidden_folders(&left_out);
            if !hidden.is_empty() {
                state.step_hidden.insert(0, hidden);
            }
            state.empty_now = taken.empty_folders;
            let empty = state.empty_now.clone();
            state.empty.note(0, &empty);
        }
        timeline.lock_view().pending.push(step);
        {
            let mut state = timeline.lock_state();
            state.renamed = renamed;
        }
        Ok(timeline)
    }

    /// A run that already has steps (a resumed run, or one read back from
    /// the database to rewind it).
    pub fn with_steps(run_id: &str, store: Store, mut steps: Vec<Step>) -> Result<Self, AppError> {
        // The person's git folder is the one this run found when it opened,
        // never the one `.git` names now.
        let store = store.for_run(run_id);
        steps.sort_by_key(|step| step.n);
        let last = steps.last().ok_or_else(|| {
            AppError::new("code_timeline_empty", "This run has no step to start from.")
        })?;
        let state = State {
            last_tree: last.tree.clone(),
            next_n: last.n + 1,
            rewind_pending: None,
            begins: HashMap::new(),
            ended: VecDeque::new(),
            snapshot_at: None,
            left_out: Arc::new(Vec::new()),
            last_empty: None,
            missed: BTreeMap::new(),
            fresh: BTreeSet::new(),
            fresh_pending: BTreeMap::new(),
            fresh_windows: BTreeMap::new(),
            caught_up: BTreeMap::new(),
            git_print: None,
            renamed: Vec::new(),
            late: BTreeMap::new(),
            git_origins: BTreeMap::new(),
            repo_moved: BTreeMap::new(),
            step_hidden: BTreeMap::new(),
            empty_now: Vec::new(),
            from_quarantine: BTreeSet::new(),
            empty: EmptyRecord::default(),
            // A run read back with no record of its own: kept from its next
            // step (a record found below says otherwise).
            hidden_from: Some(last.n + 1),
            repo_states: BTreeMap::new(),
            repo_windows: BTreeMap::new(),
            large: BTreeMap::new(),
        };
        let mut view = View {
            steps,
            ..View::default()
        };
        let mut state = state;
        // What the run's snapshots missed survives the session: a run taken
        // up again, or rewound after it ended, still knows a late change.
        if let Some(kept) = store
            .missed(&frozen_key(run_id))
            .and_then(|bytes| serde_json::from_slice::<KeptMissed>(&bytes).ok())
        {
            state.missed = kept.missed;
            state.fresh_pending = kept.fresh_pending;
            state.caught_up = kept.caught_up;
            state.git_print = kept.git_print;
            state.late = kept.late_under;
            state.git_origins = kept.git_origins;
            state.repo_moved = kept.repo_moved;
            state.step_hidden = kept.step_hidden;
            state.empty = kept.empty_record.rebuilt();
            state.hidden_from = kept.hidden_from.or(state.hidden_from);
            state.large = kept.large;
            view.repeats = kept.repeats;
        }
        // A rewind of this run that stopped is settled now, before any
        // snapshot: its temporaries never become the person's files.
        let kept_aside = journal::settle(&store);
        state.rewind_pending = journal::pending_for(&store, run_id);
        for name in kept_aside {
            state.fresh_pending.insert(name, LeftOutWhy::SetAside);
        }
        Ok(Self {
            run_id: run_id.to_string(),
            store,
            state: Mutex::new(state),
            view: Mutex::new(view),
            attributor: Arc::new(Mutex::new(Attributor::new(watch::pid_alive))),
            watcher: Mutex::new(None),
            changed: tokio::sync::Notify::new(),
            closed: AtomicBool::new(false),
            held: Mutex::new(None),
            window_ttl: WINDOW_TTL,
            activity: Mutex::new((Instant::now(), true)),
            begin_snapshots: std::sync::atomic::AtomicUsize::new(0),
            started_held: AtomicBool::new(false),
        })
    }

    /// The same run with another limit on how long a call stays open (and
    /// on how long a process without a pid is taken as alive).
    #[must_use]
    pub fn with_window_ttl(mut self, ttl: Duration) -> Self {
        self.window_ttl = ttl;
        self.lock_attributor().set_owner_ttl(ttl);
        self
    }

    /// Takes the folder's lock for as long as this run is followed (see
    /// [`lock`]); refused while another process follows the folder.
    pub fn hold(&self, patience: Duration) -> Result<(), AppError> {
        if self
            .held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some()
        {
            return Ok(());
        }
        let held = lock::acquire_waiting(self.store.dir(), patience)?;
        self.adopt(held);
        Ok(())
    }

    /// Whether the folder's lock was this process's when step 0 was taken
    /// (the start of a followed run must be: no other process recorded the
    /// folder between the two).
    #[must_use]
    pub fn started_under_lock(&self) -> bool {
        self.started_held.load(Ordering::SeqCst)
    }

    /// Whether this process follows the run live (it holds the folder's
    /// lock for it): only then are its background processes known.
    #[must_use]
    pub fn is_followed(&self) -> bool {
        self.held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some()
    }

    /// Keeps `held` (the folder's lock, taken before the run's start was
    /// snapshotted) for as long as this run is followed.
    pub fn adopt(&self, held: FolderLock) {
        *self
            .held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(held);
    }

    fn lock_activity(&self) -> MutexGuard<'_, (Instant, bool)> {
        self.activity
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The runtime said something about this run (any request of the
    /// plugin that reached it).
    pub fn touch(&self) {
        self.lock_activity().0 = Instant::now();
    }

    /// Nothing is happening: the last turn has ended, no call is open (a
    /// stale one is ended first), no background process is alive, and the
    /// runtime has said nothing for `quiet`.
    pub fn is_idle(&self, quiet: Duration) -> bool {
        {
            let mut state = self.lock_state();
            if self.expire_locked(&mut state).is_err() {
                return false;
            }
        }
        self.publish_open();
        let (last, turn_ended) = *self.lock_activity();
        if !turn_ended || last.elapsed() < quiet {
            return false;
        }
        let mut attributor = self.lock_attributor();
        !attributor.has_open_windows() && !attributor.has_live_owners()
    }

    /// Whether a background process an earlier call left is still alive
    /// (or may be).
    pub fn background_alive(&self) -> bool {
        self.lock_attributor().has_live_owners()
    }

    /// Tells the other runs of this process how many calls this one has
    /// open (`lock::other_run_open`).
    fn publish_open(&self) {
        let open = if self.is_closed() {
            0
        } else {
            self.lock_attributor().open_count()
        };
        lock::set_open(self.store.dir(), &self.run_id, open);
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

    /// The readers' side (`View`): taken after the state, never before it,
    /// and never held while git runs.
    fn lock_view(&self) -> MutexGuard<'_, View> {
        self.view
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

    /// Stops the watcher, lets go of the folder's lock and wakes whoever
    /// waits for steps, for the last time.
    pub fn close(&self) {
        self.watcher
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        self.held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        self.closed.store(true, Ordering::SeqCst);
        lock::set_open(self.store.dir(), &self.run_id, 0);
        self.changed.notify_one();
    }

    /// Keeps what this run's snapshots missed in its store (best effort:
    /// a failure is logged, and only the session keeps it).
    fn keep_missed(&self, state: &State) {
        let repeats = self.lock_view().repeats.clone();
        let bytes = if state.missed.is_empty()
            && state.caught_up.is_empty()
            && state.fresh_pending.is_empty()
            && repeats.is_empty()
            && state.git_print.is_none()
            && state.late.is_empty()
            && state.git_origins.is_empty()
            && state.repo_moved.is_empty()
            && state.step_hidden.is_empty()
            && state.empty.is_empty()
            && state.large.is_empty()
        {
            Vec::new()
        } else {
            serde_json::to_vec(&KeptMissed {
                missed: state.missed.clone(),
                fresh_pending: state.fresh_pending.clone(),
                caught_up: state.caught_up.clone(),
                repeats,
                git_print: state.git_print.clone(),
                late_under: state.late.clone(),
                git_origins: state.git_origins.clone(),
                repo_moved: state.repo_moved.clone(),
                step_hidden: state.step_hidden.clone(),
                empty_record: state.empty.clone(),
                hidden_from: state.hidden_from,
                large: state.large.clone(),
            })
            .unwrap_or_default()
        };
        if let Err(error) = self.store.keep_missed(&frozen_key(&self.run_id), &bytes) {
            tracing::warn!(code = %error.code, "timeline: what a snapshot missed was not kept");
        }
    }

    /// The calls whose window keeps fresh reasons (tests only).
    #[cfg(test)]
    pub(crate) fn fresh_windows_for_test(&self) -> Vec<String> {
        self.lock_state().fresh_windows.keys().cloned().collect()
    }

    /// Plants fresh reasons for a call that is not open (tests only).
    #[cfg(test)]
    pub(crate) fn plant_fresh_window_for_test(&self, call: &str) {
        self.lock_state()
            .fresh_windows
            .insert(call.to_string(), Vec::new());
    }

    /// What the last snapshot of this run could not record.
    #[must_use]
    pub fn left_out(&self) -> Vec<LeftOut> {
        self.lock_view().left_out.as_ref().clone()
    }

    /// What the snapshot behind step `n` could not record (shared, while
    /// it did not change, with the steps before).
    #[must_use]
    pub fn left_out_of(&self, n: u32) -> Option<Arc<Vec<LeftOut>>> {
        self.lock_view().step_left_out.get(&n).cloned()
    }

    /// How many more calls each empty, partial step stands for (calls that
    /// changed nothing visible while the same paths stayed hidden).
    #[must_use]
    pub fn repeats(&self) -> BTreeMap<u32, u32> {
        self.lock_view().repeats.clone()
    }

    /// The steps whose count of repeats grew since the last call, with the
    /// count: their event is sent again, with it.
    pub fn take_repeated(&self) -> Vec<(Step, u32)> {
        let mut view = self.lock_view();
        let grown = std::mem::take(&mut view.repeated);
        grown
            .into_iter()
            .filter_map(|n| {
                let count = *view.repeats.get(&n)?;
                let step = view.steps.iter().find(|step| step.n == n)?.clone();
                Some((step, count))
            })
            .collect()
    }

    /// Why the steps of this session are uncertain, by step number.
    #[must_use]
    pub fn reasons(&self) -> BTreeMap<u32, Vec<Uncertainty>> {
        self.lock_view().reasons.clone()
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
        std::mem::take(&mut self.lock_view().pending)
    }

    /// Every step so far.
    pub fn steps(&self) -> Vec<Step> {
        self.lock_view().steps.clone()
    }

    /// The strategy the plugin recomputed for a call.
    pub fn strategy_for(&self, call_id: &str) -> Option<String> {
        let view = self.lock_view();
        view.strategies.get(call_id).cloned().or_else(|| {
            view.steps
                .iter()
                .rev()
                .find(|step| step.tool_call_id.as_deref() == Some(call_id))
                .and_then(|step| step.strategy.clone())
        })
    }

    /// Records `step`. `carried`: the fresh misses a call's window saw
    /// (`Some`, its own, whatever another window carried), or `None` for a
    /// step outside a window, which carries the pending ones.
    fn record(&self, state: &mut State, mut step: Step, carried: Option<Vec<Uncertainty>>) {
        step.n = state.next_n;
        state.next_n += 1;
        let mut reasons: Vec<Uncertainty> = Vec::new();
        if matches!(
            step.attribution,
            Attribution::Tool | Attribution::Background | Attribution::Hand
        ) {
            let fresh: Vec<Uncertainty> = match carried {
                Some(mut carried) => {
                    for reason in &carried {
                        state.fresh_pending.remove(&reason.path);
                    }
                    // What no step carried yet goes with this one too (a
                    // miss found between calls, or before a restart).
                    for (path, why) in std::mem::take(&mut state.fresh_pending) {
                        carried.push(Uncertainty {
                            path,
                            why,
                            caught_up: false,
                            partial: false,
                            more: 0,
                        });
                    }
                    carried
                }
                None => std::mem::take(&mut state.fresh_pending)
                    .into_iter()
                    .map(|(path, why)| Uncertainty {
                        path,
                        why,
                        caught_up: false,
                        partial: false,
                        more: 0,
                    })
                    .collect(),
            };
            // Partial is not uncertain. A fresh miss (a folder that cannot
            // be read, a file git refused) is content the step did not see:
            // the step is partial, and says what. What it saw is still the
            // call's, and a rewind puts it back. Only a doubt about WHO
            // wrote what was seen makes it uncertain: git saying something
            // nothing named explains (`Complained`). A change to what git
            // runs (`GitChanged`) is uncertain too, for itself: the person
            // must look at it before their next `git`.
            let doubted = fresh
                .iter()
                .any(|reason| reason.why == LeftOutWhy::Complained);
            if doubted {
                step.uncertain = step.files.clone();
            }
            let fresh: Vec<Uncertainty> = fresh
                .into_iter()
                .map(|mut reason| {
                    reason.partial = !matches!(
                        reason.why,
                        LeftOutWhy::Complained
                            | LeftOutWhy::GitChanged
                            | LeftOutWhy::GitPrintCut
                            | LeftOutWhy::GitGone
                    );
                    reason
                })
                .collect();
            let named: std::collections::HashSet<String> =
                fresh.iter().map(|reason| reason.path.clone()).collect();
            reasons.extend(fresh);
            // What stays hidden through the step: it is partial, never sure.
            for (path, why) in &state.missed {
                if !named.contains(path) {
                    reasons.push(Uncertainty {
                        path: path.clone(),
                        why: *why,
                        caught_up: false,
                        partial: true,
                        more: 0,
                    });
                }
            }
            // At most `REASONS_CAP` paths named, then how many more (the full
            // list is the snapshot's `left_out`).
            if reasons.len() > REASONS_CAP {
                let more = reasons.len() - REASONS_CAP;
                let partial = reasons[REASONS_CAP..].iter().all(|reason| reason.partial);
                reasons.truncate(REASONS_CAP);
                reasons.push(Uncertainty {
                    path: ".".to_string(),
                    why: LeftOutWhy::More,
                    caught_up: false,
                    partial,
                    more: u32::try_from(more).unwrap_or(u32::MAX),
                });
            }
        }
        let caught: Vec<(String, LeftOutWhy)> = state
            .caught_up
            .iter()
            .filter(|(prefix, _)| step.files.iter().any(|file| is_under(file, prefix)))
            .map(|(prefix, (why, _))| (prefix.clone(), *why))
            .collect();
        let mut uncertain: BTreeSet<String> = step.uncertain.iter().cloned().collect();
        let mut late_grew = false;
        for (prefix, why) in caught {
            state.caught_up.remove(&prefix);
            // Under a folder a snapshot could not read or left out: first
            // seen now, perhaps there long before. A rewind never removes it.
            let hidden = matches!(
                why,
                LeftOutWhy::NotAdded | LeftOutWhy::OverCap | LeftOutWhy::Whole | LeftOutWhy::Nested
            );
            for file in &step.files {
                if is_under(file, &prefix) {
                    if hidden {
                        late_grew |= state.late.insert(file.clone(), prefix.clone()).is_none();
                    }
                    if uncertain.insert(file.clone()) {
                        step.uncertain.push(file.clone());
                    }
                }
            }
            reasons.push(Uncertainty {
                path: prefix,
                why,
                caught_up: true,
                partial: false,
                more: 0,
            });
        }
        if late_grew {
            self.keep_missed(state);
        }
        let had_reasons = !reasons.is_empty();
        {
            let mut view = self.lock_view();
            if had_reasons {
                view.reasons.insert(step.n, reasons);
            }
            view.step_left_out
                .insert(step.n, Arc::clone(&state.left_out));
        }
        let hidden = hidden_folders(&state.left_out);
        let mut hid = !hidden.is_empty();
        if hid {
            state.step_hidden.insert(step.n, hidden);
        }
        // The empty folders behind it, by their differences (Q2, E).
        let empty = state.empty_now.clone();
        hid |= state.empty.note(step.n, &empty);
        if had_reasons || hid {
            self.keep_missed(state);
        }
        state.last_empty = None;
        if let Err(error) = self
            .store
            .pin(&format!("runs/{}/{}", self.run_id, step.n), &step.tree)
        {
            tracing::warn!(code = %error.code, "timeline: a step was not pinned");
        }
        // What the step changed is kept by the store itself, whatever the
        // person's repository does with what it lent.
        match self.store.secure(&step.tree, &step.files) {
            Ok(gone) if !gone.is_empty() => {
                tracing::warn!(
                    files = gone.len(),
                    "timeline: a step names content no store has"
                );
            }
            Ok(_) => {}
            Err(error) => tracing::debug!(code = %error.code, "timeline: a step was not secured"),
        }
        {
            let mut view = self.lock_view();
            view.steps.push(step.clone());
            view.pending.push(step);
        }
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
        // What a stopped rewind wrote is its own step: only the names its
        // journal lists whose content now IS what the rewind put there
        // (its `after`, or nothing for a removal). Anything else changed
        // since (the person's edit while the app was closed) is attributed
        // as usual, never to the rewind.
        let mut changes = changes;
        if let Some(pending) = state.rewind_pending.take() {
            // Each proven name with its entry in `to` (`None`: removed).
            let proven: BTreeMap<String, Option<shadow::TreeEntry>> =
                match journal::load(&pending.path) {
                    Some(written) => {
                        let names: Vec<String> = written
                            .entries
                            .iter()
                            .map(|entry| entry.name.clone())
                            .filter(|name| changes.contains_key(name))
                            .collect();
                        let now = self.store.entries(to, &names)?;
                        written
                            .entries
                            .iter()
                            .filter(|entry| changes.contains_key(&entry.name))
                            .filter(|entry| {
                                now.get(&entry.name).map(|now| now.sha.clone()) == entry.after
                            })
                            .map(|entry| (entry.name.clone(), now.get(&entry.name).cloned()))
                            .collect()
                    }
                    None => BTreeMap::new(),
                };
            if !proven.is_empty() {
                for name in proven.keys() {
                    changes.remove(name);
                }
                // The rewind's step holds the tree before it and ONLY what
                // its journal proves: its diff never shows the person's
                // edit, and a rewind to it never puts that edit back. The
                // steps after it start from this tree.
                let rewound = self.store.tree_with_many(&state.last_tree, &proven)?;
                self.record(
                    state,
                    Step {
                        n: 0,
                        attribution: Attribution::Rewind,
                        tool_call_id: None,
                        tool_name: None,
                        args_digest: None,
                        strategy: None,
                        tree: rewound.clone(),
                        before_tree: Some(state.last_tree.clone()),
                        files: proven.into_keys().collect(),
                        uncertain: Vec::new(),
                        rewound_to: Some(pending.to),
                        cost_usd: None,
                        at: now(),
                    },
                    None,
                );
                state.last_tree = rewound;
            }
            journal::finish(&self.store, &pending.path, &pending.id);
            if changes.is_empty() {
                self.lock_attributor().forget_seen();
                state.last_tree = to.to_string();
                return Ok(());
            }
        }
        let mut groups: BTreeMap<Between, Vec<String>> = BTreeMap::new();
        // When each changed file last changed, by its ctime (set by the
        // kernel, never by the agent, unlike its mtime): a process of the
        // run seen dead before that did not change it.
        let reader = crate::code::confined::ReadRoot::open(self.store.folder()).ok();
        {
            let mut attributor = self.lock_attributor();
            for name in changes.keys() {
                // Recorded late (an earlier snapshot missed it): whoever
                // wrote it, it is not known to be the person.
                let who = if state
                    .fresh_pending
                    .values()
                    .any(|why| *why == LeftOutWhy::Complained)
                    || state.caught_up.keys().any(|prefix| is_under(name, prefix))
                    // What stays of a quarantine (Q1c): the agent's `.git`,
                    // never the person's hand.
                    || state.from_quarantine.iter().any(|prefix| is_under(name, prefix))
                {
                    Between::Background(None)
                } else {
                    let written = reader
                        .as_ref()
                        .and_then(|reader| reader.stat(name))
                        .and_then(|found| found.status_changed);
                    attributor.between_at(name, written)
                };
                groups.entry(who).or_default().push(name.clone());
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
                    uncertain: Vec::new(),
                    rewound_to: None,
                    cost_usd: None,
                    at: now(),
                },
                None,
            );
        }
        state.last_tree = to.to_string();
        Ok(())
    }

    /// How many calls are open (at most [`MAX_OPEN_WINDOWS`]).
    pub fn open_calls(&self) -> usize {
        self.lock_attributor().open_count()
    }

    /// Runs `work` while the call `call_id` is open in this run, holding the
    /// run's state: a rewind, a beginning or an end waits for it, and what
    /// it writes falls in that call's step. `None`, and `work` not run,
    /// when that call is not open (the code service's structural rewrite is
    /// applied only this way, inside the step of the call that asked for
    /// it, ADR-0125 addendum).
    pub fn while_call_open<T>(&self, call_id: &str, work: impl FnOnce() -> T) -> Option<T> {
        let _state = self.lock_state();
        if self.is_closed() || !self.lock_attributor().is_open(call_id) {
            return None;
        }
        Some(work())
    }

    /// A call begins: the folder is snapshotted first, so what changed
    /// before it is not counted as its own. Returns whether the call is
    /// followed (not when it already ended, or when too many are open).
    pub fn begin(&self, call: CallBegin) -> Result<bool, AppError> {
        self.begin_asked_at(call, Instant::now())
    }

    /// The folder now, its snapshot's start recorded only once it has
    /// succeeded: a beginning shares only a snapshot that exists.
    fn snapshot(&self, state: &mut State) -> Result<String, AppError> {
        self.snapshot_as(state, false)
    }

    /// [`Self::snapshot`]; `strict`: a snapshot that fails is an error,
    /// returned as it is and leaving the state untouched, never a step that
    /// says so (a rewind reads it so: its first invariant).
    fn snapshot_as(&self, state: &mut State, strict: bool) -> Result<String, AppError> {
        let started = Instant::now();
        // Never back to the rules of the moment: without its frozen list a
        // step is not taken (the call's changes are then uncertain).
        let frozen = self
            .store
            .frozen(&frozen_key(&self.run_id))
            .ok_or_else(unfrozen)?;
        // A snapshot git could not take never stops the recording: it is a
        // step that says so (`Complained` on the folder), the tree left as
        // it was, uncertain like any fresh miss.
        let (mut taken, shared) = match self.store.snapshot_frozen(&frozen) {
            Ok(taken) => (taken, true),
            Err(error) if strict => return Err(error),
            Err(error) => {
                tracing::warn!(code = %error.code, "timeline: a snapshot could not be taken");
                (
                    shadow::Taken {
                        tree: state.last_tree.clone(),
                        left_out: vec![LeftOut {
                            path: ".".to_string(),
                            why: LeftOutWhy::Failed,
                        }],
                        unnested: Vec::new(),
                        git_print: None,
                        renamed: Vec::new(),
                        empty_folders: Vec::new(),
                    },
                    false,
                )
            }
        };
        // A failed snapshot is never shared with a later beginning.
        if shared {
            state.snapshot_at = Some(started);
            state.renamed = std::mem::take(&mut taken.renamed);
            state.empty_now = std::mem::take(&mut taken.empty_folders);
            state.from_quarantine = taken
                .left_out
                .iter()
                .filter(|left| left.why == LeftOutWhy::DiscardStopped && left.path != ".")
                .map(|left| left.path.clone())
                .collect();
            // A nested repository of the person's whose `HEAD`, index or
            // refs moved since the last snapshot: each call open now may
            // have run beside the person's checkout or commit.
            let states = self.store.repo_states();
            let moved: BTreeSet<String> = states
                .iter()
                .filter(|(folder, now)| {
                    state
                        .repo_states
                        .get(*folder)
                        .is_some_and(|before| before != *now)
                })
                .map(|(folder, _)| folder.clone())
                .collect();
            state.repo_states = states;
            if !moved.is_empty() {
                for call in self.lock_attributor().open_calls() {
                    state
                        .repo_windows
                        .entry(call)
                        .or_default()
                        .extend(moved.iter().cloned());
                }
            }
        }
        if !taken.left_out.is_empty() {
            tracing::warn!(
                count = taken.left_out.len(),
                "timeline: a snapshot did not record everything"
            );
        }
        // What the last snapshot missed and this one no longer misses was
        // recorded late: the step that names it is uncertain.
        // A `.git` entry git never records, and a nested repository, hide
        // what is in them as long as they stand: misses that persist (the
        // steps are partial), fresh when they appear, never caught up when
        // they go (what was in them was never the timeline's).
        let missed: BTreeMap<String, LeftOutWhy> = taken
            .left_out
            .iter()
            .filter(|left| {
                left.why.unrecorded()
                    || matches!(
                        left.why,
                        LeftOutWhy::InsideGit
                            | LeftOutWhy::GitMoved
                            | LeftOutWhy::GitMovedNew
                            | LeftOutWhy::GitUnverified
                            | LeftOutWhy::GitGone
                    )
            })
            .map(|left| (left.path.clone(), left.why))
            .collect();
        // A nested repository hides nothing any more (32nd pass): its files
        // are recorded like the rest.
        state.caught_up.retain(|_, (_, age)| {
            *age += 1;
            *age < 2
        });
        // New since the snapshot before: the steps open now are uncertain.
        // One that persists makes every step partial (`record`).
        // A path whose reason changed is new too (a nested repository gone
        // was named `Nested` before).
        state.fresh = missed
            .iter()
            .filter(|(path, why)| state.missed.get(*path) != Some(*why))
            .map(|(path, _)| path.clone())
            .collect();
        // What git runs or reads as rules, changed since the last print: a
        // fact of this moment, never one that persists (the next print is
        // compared with this one). One reason per git folder changed; the
        // changed paths, at most fifty of each, in the step's left-out list.
        // A print cut short (its budget, or the snapshot's time) is one
        // reason, uncertain, and nothing else.
        let compared = match (&state.git_print, &taken.git_print) {
            (Some(before), Some(now)) => shadow::print::grouped(before, now),
            _ => shadow::print::Grouped::default(),
        };
        if let Some(print) = taken.git_print.take() {
            state.git_print = Some(print);
        }
        let mut git_changed: Vec<(String, LeftOutWhy)> = Vec::new();
        if let Some(folder) = compared.cut {
            git_changed.push((folder, LeftOutWhy::GitPrintCut));
        }
        // A `discard-git` a stop interrupted, settled now: named (Q1).
        for left in &taken.left_out {
            if left.why == LeftOutWhy::DiscardStopped {
                git_changed.push((left.path.clone(), LeftOutWhy::DiscardStopped));
            }
        }
        // A file over the size threshold (never recorded) that went or
        // changed since the last snapshot: named, the step uncertain.
        if shared {
            let mut paths: BTreeSet<String> = taken
                .left_out
                .iter()
                .filter(|left| left.why == LeftOutWhy::Large)
                .map(|left| left.path.clone())
                .collect();
            paths.extend(state.large.keys().cloned());
            let now = large_states(self.store.folder(), paths);
            for (path, before) in &state.large {
                match now.get(path) {
                    Some(seen) if seen == before => {}
                    Some(_) => git_changed.push((path.clone(), LeftOutWhy::Large)),
                    None => {
                        taken.left_out.push(LeftOut {
                            path: path.clone(),
                            why: LeftOutWhy::Large,
                        });
                        git_changed.push((path.clone(), LeftOutWhy::Large));
                    }
                }
            }
            state.large = now;
        }
        for (folder, (detail, _count)) in compared.groups {
            taken
                .left_out
                .extend(detail.into_iter().map(|path| LeftOut {
                    path,
                    why: LeftOutWhy::GitChanged,
                }));
            git_changed.push((folder, LeftOutWhy::GitChanged));
        }
        if !state.fresh.is_empty() || !git_changed.is_empty() {
            let mut reasons: Vec<Uncertainty> = taken
                .left_out
                .iter()
                .filter(|left| state.fresh.contains(&left.path))
                .map(|left| Uncertainty {
                    path: left.path.clone(),
                    why: left.why,
                    caught_up: false,
                    partial: false,
                    more: 0,
                })
                .collect();
            reasons.extend(git_changed.into_iter().map(|(path, why)| Uncertainty {
                path,
                why,
                caught_up: false,
                partial: false,
                more: 0,
            }));
            for reason in &reasons {
                state.fresh_pending.insert(reason.path.clone(), reason.why);
            }
            // Every call open now may have made it: each one's step is
            // uncertain and says why, not only the one this snapshot ends.
            // Only open calls keep an entry (at most the open windows).
            let open: BTreeSet<String> = self.lock_attributor().open_calls().into_iter().collect();
            state.fresh_windows.retain(|call, _| open.contains(call));
            for call in open {
                let carried = state.fresh_windows.entry(call).or_default();
                let known: std::collections::HashSet<String> =
                    carried.iter().map(|reason| reason.path.clone()).collect();
                for reason in &reasons {
                    if !known.contains(&reason.path) {
                        carried.push(reason.clone());
                    }
                }
            }
        }
        for (path, why) in std::mem::replace(&mut state.missed, missed) {
            if !state.missed.contains_key(&path)
                && !matches!(
                    why,
                    LeftOutWhy::InsideGit
                        | LeftOutWhy::Nested
                        | LeftOutWhy::GitMoved
                        | LeftOutWhy::GitMovedNew
                        | LeftOutWhy::GitUnverified
                        | LeftOutWhy::GitGone
                )
            {
                state.caught_up.insert(path, (why, 0));
            }
        }
        // A folder no longer a nested repository: what it holds was never
        // recorded, so whoever wrote it, it is recorded late.
        for folder in &taken.unnested {
            state
                .caught_up
                .insert(folder.clone(), (LeftOutWhy::Nested, 0));
        }
        if shared {
            self.classify_gits(state, &taken.left_out, false);
        }
        if *state.left_out != taken.left_out {
            state.left_out = Arc::new(taken.left_out);
            self.lock_view().left_out = Arc::clone(&state.left_out);
        }
        self.keep_missed(state);
        // A stopped rewind whose writes are all in the steps already (it
        // stopped after recording its step): nothing is left to attribute.
        if taken.tree == state.last_tree {
            if let Some(pending) = state.rewind_pending.take() {
                journal::finish(&self.store, &pending.path, &pending.id);
            }
        }
        Ok(taken.tree)
    }

    /// [`Self::begin`] for a beginning asked for at `requested`.
    pub(crate) fn begin_asked_at(
        &self,
        call: CallBegin,
        requested: Instant,
    ) -> Result<bool, AppError> {
        *self.lock_activity() = (requested, false);
        // The state stays locked through the snapshot: two calls beginning
        // at once must not compare their trees out of order.
        let mut state = self.lock_state();
        self.expire_locked(&mut state)?;
        if state.ended.contains(&call.call_id) {
            return Ok(false);
        }
        {
            let attributor = self.lock_attributor();
            if attributor.is_open(&call.call_id) {
                return Ok(true);
            }
            if attributor.open_count() >= MAX_OPEN_WINDOWS {
                tracing::warn!("timeline: too many calls open, one runs untracked");
                return Ok(false);
            }
        }
        // A snapshot that started after this beginning was asked for (the
        // one a concurrent beginning just took) already shows the folder
        // before this call: it is shared rather than taken again.
        let shared = state.snapshot_at.is_some_and(|at| at >= requested);
        let tree = if shared {
            state.last_tree.clone()
        } else {
            self.begin_snapshots.fetch_add(1, Ordering::SeqCst);
            self.snapshot(&mut state)?
        };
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
        let mut window = Window::new(&call.call_id, &call.tool_name, &tree);
        window.session_id.clone_from(&call.session_id);
        window.runtime_pid = call.runtime_pid;
        window.opened = Instant::now();
        window.hints = self.hints(&call.paths);
        self.lock_attributor().open(window);
        if let Some(strategy) = &call.strategy {
            self.lock_view()
                .strategies
                .insert(call.call_id.clone(), strategy.clone());
        }
        state.begins.insert(call.call_id.clone(), call);
        drop(state);
        self.publish_open();
        Ok(true)
    }

    /// A call ends: what changed since the last snapshot is assigned among
    /// the calls open (this one first), and this call's share is its step.
    /// Returns the step's number when it changed anything.
    pub fn end(&self, call: CallEnd) -> Result<Option<u32>, AppError> {
        self.touch();
        let mut state = self.lock_state();
        let step = if self.lock_attributor().is_open(&call.call_id)
            || state.ended.contains(&call.call_id)
        {
            self.end_locked(&mut state, &call, true)?
        } else {
            self.end_unfollowed(&mut state, &call)?
        };
        self.expire_locked(&mut state)?;
        drop(state);
        self.publish_open();
        Ok(step)
    }

    /// The end of a call whose beginning never reached the timeline (the
    /// beginning timed out, or failed). What changed since the last
    /// snapshot may be that call's doing, and it may not: with no call
    /// open, it becomes a step of that call where every file is uncertain,
    /// never a change by hand.
    fn end_unfollowed(&self, state: &mut State, call: &CallEnd) -> Result<Option<u32>, AppError> {
        state.ended.push_back(call.call_id.clone());
        if state.ended.len() > MAX_ENDED {
            state.ended.pop_front();
        }
        if self.lock_attributor().has_open_windows() {
            return Ok(None);
        }
        let tree = self.snapshot(state)?;
        let files: Vec<String> = self
            .store
            .diff(&state.last_tree, &tree)?
            .into_keys()
            .collect();
        if files.is_empty() {
            return Ok(None);
        }
        self.lock_attributor().forget_seen();
        let before = std::mem::replace(&mut state.last_tree, tree.clone());
        let n = state.next_n;
        self.record(
            state,
            Step {
                n,
                attribution: Attribution::Tool,
                tool_call_id: Some(call.call_id.clone()),
                tool_name: call.tool_name.clone(),
                args_digest: None,
                strategy: None,
                tree,
                before_tree: Some(before),
                uncertain: files.clone(),
                files,
                rewound_to: None,
                cost_usd: None,
                at: now(),
            },
            None,
        );
        Ok(Some(n))
    }

    /// A session's turn ended: none of its calls still runs, so a call of it
    /// still open lost its end (a beginning that timed out, a runtime that
    /// crashed between the two); it ends now. Only the run's own session
    /// (`own`) ends the run's turn: a delegated child finishing its own turn
    /// says nothing about the parent's, which may still be running.
    pub fn end_turn(&self, session_id: &str, own: bool) -> Result<(), AppError> {
        if own {
            *self.lock_activity() = (Instant::now(), true);
        } else {
            self.touch();
        }
        let mut state = self.lock_state();
        let calls = self.lock_attributor().open_in(session_id);
        for call_id in calls {
            tracing::info!("timeline: a call outlived its turn, it ends now");
            self.end_locked(
                &mut state,
                &CallEnd {
                    call_id,
                    ..CallEnd::default()
                },
                false,
            )?;
        }
        drop(state);
        self.publish_open();
        Ok(())
    }

    /// Ends every call still open: the runtime that ran them is gone (the
    /// end of a CLI invocation, a runtime restarted).
    pub fn close_orphans(&self) -> Result<(), AppError> {
        let mut state = self.lock_state();
        let calls = self.lock_attributor().open_calls();
        for call_id in calls {
            self.end_locked(
                &mut state,
                &CallEnd {
                    call_id,
                    ..CallEnd::default()
                },
                false,
            )?;
        }
        drop(state);
        self.publish_open();
        Ok(())
    }

    /// Ends the calls that should have ended: open past [`WINDOW_TTL`], or
    /// reported by a runtime process that no longer runs.
    fn expire_locked(&self, state: &mut State) -> Result<(), AppError> {
        let stale = self.lock_attributor().stale(self.window_ttl);
        for call_id in stale {
            tracing::info!("timeline: a call never ended, it ends now");
            self.end_locked(
                state,
                &CallEnd {
                    call_id,
                    ..CallEnd::default()
                },
                false,
            )?;
        }
        Ok(())
    }

    /// Ends `call`'s window. `received`: its end came from the runtime.
    /// A window closed any other way (its turn ended, its runtime went, it
    /// lived past [`WINDOW_TTL`]) may hold what the person wrote while the
    /// end was lost, on the very files the call names: every file of it is
    /// then uncertain, kept by a rewind unless asked (ADR-0125 addendum).
    fn end_locked(
        &self,
        state: &mut State,
        call: &CallEnd,
        received: bool,
    ) -> Result<Option<u32>, AppError> {
        if !state.ended.contains(&call.call_id) {
            state.ended.push_back(call.call_id.clone());
            if state.ended.len() > MAX_ENDED {
                state.ended.pop_front();
            }
        }
        if !self.lock_attributor().is_open(&call.call_id) {
            state.fresh_windows.remove(&call.call_id);
            state.repo_windows.remove(&call.call_id);
            return Ok(None);
        }
        let tree = self.snapshot(state)?;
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
                    since: Instant::now(),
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
        // Reported by the step, or kept below for the event of the call.
        self.lock_view().strategies.remove(&call.call_id);
        // A fresh miss seen while this call was open (at its end or at any
        // snapshot in between): the call may have made it.
        let mut carried = state
            .fresh_windows
            .remove(&call.call_id)
            .unwrap_or_default();
        for path in &state.fresh {
            if !carried.iter().any(|reason| reason.path == *path) {
                if let Some(why) = state.missed.get(path) {
                    carried.push(Uncertainty {
                        path: path.clone(),
                        why: *why,
                        caught_up: false,
                        partial: false,
                        more: 0,
                    });
                }
            }
        }
        let saw_fresh = !carried.is_empty();
        // Nothing visible changed and nothing is fresh, the same paths still
        // hidden as at the last such step: this call is counted on it
        // rather than recorded again (the noise an agent could make).
        let hidden: Vec<String> = state.missed.keys().cloned().collect();
        if window
            .as_ref()
            .is_some_and(|window| window.files.is_empty())
            && !saw_fresh
            && state.fresh_pending.is_empty()
            && !hidden.is_empty()
        {
            if let Some((n, last_hidden)) = &state.last_empty {
                if *last_hidden == hidden {
                    let n = *n;
                    {
                        let mut view = self.lock_view();
                        *view.repeats.entry(n).or_insert(0) += 1;
                        view.repeated.insert(n);
                    }
                    self.keep_missed(state);
                    self.changed.notify_one();
                    return Ok(Some(n));
                }
            }
        }
        // A step that carries a fresh miss (its own or one pending) is
        // uncertain for it: never one a later call is counted on.
        let empty_partial = window
            .as_ref()
            .is_some_and(|window| window.files.is_empty())
            && !saw_fresh
            && state.fresh_pending.is_empty()
            && !hidden.is_empty();
        let window = match window {
            Some(window) if !window.files.is_empty() => window,
            // Nothing visible changed, but something hidden may have: a
            // step with no file, uncertain or partial, that says why.
            Some(window) if saw_fresh || !state.missed.is_empty() => window,
            _ => {
                // Keep the strategy for the event that reports the call.
                if let Some(strategy) = &begin.strategy {
                    self.lock_view()
                        .strategies
                        .insert(call.call_id.clone(), strategy.clone());
                    state.begins.insert(call.call_id.clone(), begin);
                }
                return Ok(None);
            }
        };
        // A nested repository of the person's whose `HEAD`, index or refs
        // moved while this call was open: the person may have checked out,
        // committed or reset there. What the step shows of its files is
        // uncertain (kept by a rewind unless asked), and says why.
        let repos_moved = state.repo_windows.remove(&call.call_id).unwrap_or_default();
        let n = state.next_n;
        // Uncertain is a doubt about who wrote what was seen: a window
        // closed without its end, or git saying something nothing named
        // explains. A fresh miss alone makes the step partial (`record`).
        let doubted = carried
            .iter()
            .any(|reason| reason.why == LeftOutWhy::Complained)
            || state
                .fresh_pending
                .values()
                .any(|why| *why == LeftOutWhy::Complained);
        let uncertain: Vec<String> = if doubted || !received {
            window.files.iter().cloned().collect()
        } else {
            window
                .uncertain
                .iter()
                .filter(|name| window.files.contains(*name))
                .cloned()
                .collect()
        };
        // R1 (the pilot's decision): nothing tells a `git checkout` of the
        // person from a `git commit` of the agent during a call. The call's
        // changes there stay its own (a rewind puts them back, and names
        // the repository); the step remembers which repositories moved, so
        // a rewind asked to keep them (`keep_moved_repos`) can.
        let mut moved_here: Vec<String> = Vec::new();
        for folder in &repos_moved {
            if window.files.iter().any(|file| is_under(file, folder)) {
                moved_here.push(folder.clone());
                carried.push(Uncertainty {
                    path: folder.clone(),
                    why: LeftOutWhy::RepoMoved,
                    caught_up: false,
                    partial: false,
                    more: 0,
                });
            }
        }
        if !moved_here.is_empty() {
            state.repo_moved.insert(n, moved_here);
        }
        self.record(
            state,
            Step {
                n,
                attribution: Attribution::Tool,
                tool_call_id: Some(call.call_id.clone()),
                tool_name: Some(window.tool_name),
                args_digest: begin.args_digest,
                strategy: begin.strategy,
                tree,
                before_tree: Some(window.before_tree),
                files: window.files.into_iter().collect(),
                uncertain,
                rewound_to: None,
                cost_usd: None,
                at: now(),
            },
            Some(carried),
        );
        if empty_partial {
            state.last_empty = Some((n, hidden));
        }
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
        self.expire_locked(state)?;
        if self.lock_attributor().has_open_windows() {
            return Ok(());
        }
        let tree = self.snapshot(state)?;
        if tree != state.last_tree {
            self.record_between(state, &tree)?;
        }
        Ok(())
    }

    /// Why this run may not be rewound right now, if anything forbids it:
    /// a call of its own open, or a call of another run of this process
    /// open on the same folder. A background process does not forbid it:
    /// the writes are confined by descriptors (`code::confined`), so it
    /// cannot carry them out of the folder, and what it wrote is uncertain.
    fn rewind_refusal(&self) -> Option<AppError> {
        if self.lock_attributor().has_open_windows()
            || lock::other_run_open(self.store.dir(), &self.run_id)
        {
            return Some(AppError::new(
                "code_timeline_busy",
                "A tool call is running. Stop the turn, or wait for the call to end, before going back to a step.",
            ));
        }
        None
    }
}

/// Sets aside the journals of `store`'s folder that cannot be read, for a
/// run not followed by this process (the caller holds the folder's lock).
pub fn set_aside_journals(store: &Store) -> Result<Vec<PathBuf>, AppError> {
    journal::set_aside_unreadable(store)
}

/// The store root under a data folder.
#[must_use]
pub fn store_root(data_dir: &Path) -> PathBuf {
    data_dir.join(TIMELINE_DIR)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod frozen_tests;

#[cfg(test)]
mod complaint_tests;

#[cfg(test)]
mod view_tests;

#[cfg(test)]
mod rewind_tests;

#[cfg(test)]
mod resume_tests;

#[cfg(test)]
mod identity_tests;

#[cfg(test)]
mod git_identity_tests;

#[cfg(test)]
mod folder_identity_tests;

#[cfg(test)]
mod proof_tests;

#[cfg(test)]
mod run_repo_tests;

#[cfg(test)]
mod nested_record_tests;

#[cfg(test)]
mod unified_nested_tests;

#[cfg(test)]
mod boundary_tests;

#[cfg(test)]
mod gesture_tests;

#[cfg(test)]
mod descriptor_tests;

#[cfg(test)]
mod settle_tests;
