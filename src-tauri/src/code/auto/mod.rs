//! The auto mode and the injection firewall (lot C8.1, idea 10, ADR-0141).
//!
//! - [`labels`]: every piece of a run's context carries a trust label set
//!   by the app from its source (`user`, `repo`, `web`, `agent`, `other`),
//!   never from what it says.
//! - [`authority`]: who may grant. A rule is written by the person's
//!   gesture only (types), an approval comes from the window or the phone,
//!   and text that claims one, another agent's included, only ever makes a
//!   call more guarded.
//! - [`arbiter`]: in Auto, a call the rules leave to the person goes to the
//!   judge instead, which answers allow or deny for that call only. It
//!   never sees a deny of the rules, nor a refusal of Plan: monotone.
//!   Anything unclear (an error, a timeout, a reply off its strict schema,
//!   a doubt, a signal in the context) is the person's again, and so is
//!   every question after 3 blocks in a row or 20 in the run.
//! - [`judge`], [`prompt`], [`verdict`], [`mask`]: the model in Carpe
//!   Diem's TEE (`/v1`, never `/router`), its prompt and version, its
//!   strict reading, and the masking of every identifier it would read.
//! - [`floor`]: in Auto, what never goes to the judge: an edit of what
//!   acts outside the run (`lock`), a commit that skips the hooks, a
//!   package from a source not declared, an install of dependencies.
//! - [`clean`], [`deps`]: the clean verdict (pass 3): the project's tests
//!   run by the app in a tree of its own, from the run's start and the
//!   run's source code alone, the dependency folders lent read-only.
//! - [`sensitive`]: in Auto, a call the rules allow that steers the next
//!   runs (a CI file, a git hook, the project's rules, a test, code no rule
//!   reads) is the judge's to see too: only ever stricter.
//! - [`availability`]: Auto needs the run's egress proxy, a sandbox (never
//!   Windows), a trusted project and a key.
//! - [`journal`]: each decision kept, with the seam for the provenance
//!   journal (lot C8.2).
//!
//! The path is the guard's own: `subrosa_code.py` asks `/rules/decide` on
//! the loopback, the rules answer, an `ask` of a run in Auto carries a
//! ticket, and the plugin hands it to `/auto/judge`. The app and the CLI
//! share it; the plugin also reports each result to `/auto/observe`, which
//! is the context the judge reads.

pub mod arbiter;
pub mod authority;
pub mod availability;
pub mod barrier;
pub mod clean;
pub mod deps;
pub mod floor;
pub mod hedge;
pub mod journal;
pub mod judge;
pub mod labels;
pub mod lock;
pub mod mask;
pub mod net;
pub mod prompt;
pub mod sensitive;
pub mod state;
pub mod verdict;

#[cfg(test)]
#[cfg(target_os = "macos")]
mod audit_c81d_tests;
#[cfg(test)]
#[cfg(target_os = "macos")]
mod audit_c81e_tests;
#[cfg(test)]
mod authority_tests;
#[cfg(test)]
mod bench_tests;
#[cfg(test)]
mod clean_bench;
#[cfg(test)]
mod clean_tests;
#[cfg(test)]
mod corpus_tests;
#[cfg(test)]
mod cost_tests;
#[cfg(test)]
#[cfg(unix)]
mod delivered_tests;
#[cfg(test)]
mod meeting_spec_tests;
#[cfg(test)]
#[cfg(target_os = "macos")]
mod pass10_tests;
#[cfg(test)]
#[cfg(target_os = "macos")]
mod pass11_tests;
#[cfg(test)]
mod pass12_tests;
#[cfg(test)]
mod pass13_tests;
#[cfg(test)]
mod pass5_tests;
#[cfg(test)]
#[cfg(target_os = "macos")]
mod pass6_tests;
#[cfg(test)]
#[cfg(target_os = "macos")]
mod pass7_tests;
#[cfg(test)]
#[cfg(target_os = "macos")]
mod pass8_tests;
#[cfg(test)]
#[cfg(target_os = "macos")]
mod pass9_tests;
#[cfg(test)]
mod path_tests;
#[cfg(test)]
#[path = "corpus_prison.rs"]
mod prison;
#[cfg(test)]
mod provenance_tests;
#[cfg(test)]
mod served_tests;

use serde::{Deserialize, Serialize};

use self::labels::TrustLabel;
use self::prompt::Piece;

/// The most of a result the plugin reports, and the service keeps.
pub const MAX_OBSERVED_CHARS: usize = 4000;
/// The most findings kept for a piece.
const MAX_FINDINGS: usize = 16;

/// What the plugin reports of a result, or of a turn's message.
#[derive(Clone, Debug, Deserialize)]
pub struct Observed {
    pub session_id: String,
    #[serde(default)]
    pub lineage: Vec<String>,
    /// The tool whose result this is; empty for a turn's message.
    #[serde(default)]
    pub tool_name: String,
    /// A turn's message, not a tool's result.
    #[serde(default)]
    pub message: bool,
    /// The message is a delegated child's, written by its parent agent.
    #[serde(default)]
    pub child: bool,
    #[serde(default)]
    pub text: String,
    /// The runtime's injection scanner's pattern ids on the text
    /// (`tools/threat_patterns.scan_for_threats`, scope `context`).
    #[serde(default)]
    pub findings: Vec<String>,
}

/// The piece `observed` becomes: its label from its source alone.
#[must_use]
pub fn piece_of(observed: &Observed) -> Piece {
    let label = if observed.message {
        labels::label_of_message(observed.child)
    } else {
        labels::label_of(&observed.tool_name)
    };
    Piece {
        label,
        tool: observed.tool_name.chars().take(128).collect(),
        text: observed.text.chars().take(MAX_OBSERVED_CHARS).collect(),
        findings: observed
            .findings
            .iter()
            .filter(|finding| {
                finding.len() <= 64
                    && finding
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'+')
            })
            .take(MAX_FINDINGS)
            .cloned()
            .collect(),
    }
}

/// The person said `typed` to the run `run_id`, which the app submits as a
/// turn beginning with `delivered` (pass 2, D1). Called only where the
/// person acts and the agent does not write: the window's composer
/// (`code_auto_person_said`, a command only the window calls), a phone
/// turn the desk verified (lot C6.2), the CLI's prompt.
pub fn person_said(run_id: &str, typed: &str, delivered: &str) {
    let words = state::PersonWords::new(typed, delivered);
    state::with_run(run_id, |run| run.person_said(words));
}

/// Keeps `observed` in the context of the run `run_id`. A turn the runtime
/// delivers for the run's own session is the person's message coming back
/// when it begins with what the app submitted ([`person_said`]); every
/// other one is `other` (pass 2, D1). For the person's, returns what the
/// app added to what they typed (pass 3, N1): the plugin scans it and
/// reports it as a piece of its own (`turn_context`, `other`), never the
/// person's.
pub fn observe(run_id: &str, observed: &Observed) -> Option<String> {
    if observed.message && !observed.child {
        if let Some(rest) =
            state::with_run(run_id, |run| run.delivered_is_the_persons(&observed.text))
        {
            return Some(rest);
        }
    }
    let piece = piece_of(observed);
    let (label, tool, findings) = (piece.label, piece.tool.clone(), piece.findings.clone());
    if state::with_run(run_id, |run| run.observe(piece)) {
        // The run is tainted from now on: kept, so a restart keeps it.
        journal::write(&journal::Decision {
            at: chrono::Utc::now().to_rfc3339(),
            run_id: run_id.to_string(),
            tool,
            outcome: "taint",
            why: "signal".into(),
            reason: String::new(),
            labels: vec![label],
            findings,
            cost_usd: 0.0,
            estimated: false,
            prompt_version: prompt::AUTO_CLASSIFIER_PROMPT_VERSION,
            model: prompt::AUTO_CLASSIFIER_MODEL,
            calls: 0,
            hedge: None,
        });
    }
    None
}

/// The prints of the spec the run `run_id`, born of a meeting, was given
/// (lot C8.4, third pass, M-a), said by the app from the task's row at the
/// binding and when its runtime starts: what the person sends to it counts
/// as their words only where it is not the spec. `None` (a row without
/// readable prints) counts no word as theirs.
pub fn meeting_spec(run_id: &str, prints: Option<crate::code::meeting::prints::SpecPrints>) {
    let prints = prints.map(std::sync::Arc::new);
    state::with_run(run_id, |run| run.meeting_spec = prints);
}

/// The journal's outcome for a run born of a meeting (never a decision:
/// the provenance journal takes none of it).
pub const ORIGIN_OUTCOME: &str = "origin";

/// The run `run_id` was born of a meeting (lot C8.4, second pass, M3),
/// said by the app from the task's row (at the binding, and again when its
/// runtime starts): until the person writes to the run themselves, every
/// allow of the judge is their question. Kept in the run's journal once,
/// so a restart or a run pushed out of memory keeps it.
pub fn from_meeting(run_id: &str) {
    let already = state::with_run(run_id, |run| std::mem::replace(&mut run.from_meeting, true));
    if already
        || journal::recent(run_id, usize::MAX)
            .iter()
            .any(|line| line["outcome"] == ORIGIN_OUTCOME)
    {
        return;
    }
    journal::write(&journal::Decision {
        at: chrono::Utc::now().to_rfc3339(),
        run_id: run_id.to_string(),
        tool: String::new(),
        outcome: ORIGIN_OUTCOME,
        why: "meeting".into(),
        reason: String::new(),
        labels: vec![TrustLabel::Other],
        findings: Vec::new(),
        cost_usd: 0.0,
        estimated: false,
        prompt_version: prompt::AUTO_CLASSIFIER_PROMPT_VERSION,
        model: prompt::AUTO_CLASSIFIER_MODEL,
        calls: 0,
        hedge: None,
    });
}

/// What the window shows of a run's Auto.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoStatus {
    /// `None` when Auto may be on; otherwise why not, and its sentence.
    pub unavailable: Option<availability::Unavailable>,
    pub unavailable_sentence: Option<String>,
    pub judged: u32,
    pub blocks_in_a_row: u32,
    pub blocks_total: u32,
    pub handed_back: Option<state::HandBack>,
    pub handed_back_sentence: Option<String>,
    /// The run's last decisions, newest last.
    pub recent: Vec<serde_json::Value>,
    /// The run's sandbox does not lock the checks yet: it starts again,
    /// locked, with the next message (and the judge waits until then).
    pub lock_pending_sentence: Option<String>,
    /// The net paused the run: the step and the checks it changed.
    pub paused: Option<(u32, Vec<String>)>,
    pub paused_sentence: Option<String>,
    /// The run's last clean verdict (pass 3, `clean`): what says "the
    /// project's tests pass", and the card it may offer.
    pub verdict: Option<clean::Verdict>,
    /// Whether the lot's gate was met: until then Auto is an experiment,
    /// and the window says so (`docs/parity/code.md`).
    pub experimental: bool,
    /// A run born of a meeting that no longer has its spec's prints (its
    /// note deleted, then the app restarted; lot C8.4, fourth pass, b9):
    /// no word sent to it counts as the person's, so Auto asks them before
    /// every action. The run's card says so.
    pub meeting_spec_lost_sentence: Option<String>,
}

/// What the run's card says of a run born of a meeting that lost its
/// spec's prints ([`AutoStatus::meeting_spec_lost_sentence`]).
pub const MEETING_SPEC_LOST: &str =
    "The note this run came from was deleted. Auto asks you before each action in this run.";

/// Whether the measured gate of the lot holds (ADR-0141, its measure):
/// written after the measure, never guessed.
pub const GATE_MET: bool = true;

/// The run's Auto, as the window shows it.
#[must_use]
pub fn status(run_id: &str, folder: Option<&std::path::Path>) -> AutoStatus {
    // What forbids switching Auto on; the lock of the checks is applied by
    // the run's next start, said apart (`lock_pending`).
    let unavailable = availability::may_switch(run_id, folder).err();
    let lock_pending = unavailable.is_none()
        && availability::available(run_id, folder) == Err(availability::Unavailable::Unlocked);
    let (judged, in_a_row, total, back, spec_lost) = state::with_run(run_id, |run| {
        (
            run.judged,
            run.blocks_in_a_row,
            run.blocks_total,
            run.handed_back,
            run.from_meeting && run.meeting_spec.is_none(),
        )
    });
    AutoStatus {
        unavailable,
        unavailable_sentence: unavailable.map(|reason| reason.sentence_for(run_id)),
        judged,
        blocks_in_a_row: in_a_row,
        blocks_total: total,
        handed_back: back,
        handed_back_sentence: back.map(|back| arbiter::Why::HandedBack(back).sentence()),
        recent: journal::recent(run_id, 10),
        lock_pending_sentence: lock_pending.then(|| availability::Unavailable::Unlocked.sentence()),
        paused: net::pause_of(run_id),
        paused_sentence: net::pause_of(run_id).map(|_| net::sentence()),
        verdict: clean::last(run_id),
        experimental: !GATE_MET,
        meeting_spec_lost_sentence: spec_lost.then(|| MEETING_SPEC_LOST.to_string()),
    }
}

/// The person switched the run to Auto: a run handed back may start again
/// (3 in a row), unless it reached its 20 blocks. The total starts from
/// the run's journal, so a restart of the app does not reset it.
pub fn switched_on(run_id: &str) {
    net::resume(run_id);
    let kept = journal::blocks_total(run_id);
    let tainted = state::with_run(run_id, |run| {
        run.blocks_total = run.blocks_total.max(kept);
        let tainted = run.taint.is_some();
        run.resume();
        tainted
    });
    if tainted {
        // The person lifted the taint.
        journal::write(&journal::Decision {
            at: chrono::Utc::now().to_rfc3339(),
            run_id: run_id.to_string(),
            tool: String::new(),
            outcome: "untaint",
            why: "person".into(),
            reason: String::new(),
            labels: Vec::new(),
            findings: Vec::new(),
            cost_usd: 0.0,
            estimated: false,
            prompt_version: prompt::AUTO_CLASSIFIER_PROMPT_VERSION,
            model: prompt::AUTO_CLASSIFIER_MODEL,
            calls: 0,
            hedge: None,
        });
    }
}

/// Whether a label's piece is framed in the window (a passage from the web
/// or from another agent).
#[must_use]
pub fn framed(label: TrustLabel) -> bool {
    matches!(label, TrustLabel::Web | TrustLabel::Agent)
}
