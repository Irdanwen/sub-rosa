//! The net under the lock (lot C8.1, ADR-0141, addendum "the floor is the
//! jail"): the timeline attributes every write of the run (C1.1, C1.2),
//! steps of a call, of a background process or by hand. In Auto, a step
//! that changed what the jail locks (what acts outside the run, `super::
//! lock`: a write that went around the profile) pauses the run: every call is refused
//! until the person looks at the step's diff in the timeline and switches
//! Auto on again (or leaves Auto).

use std::collections::HashMap;
use std::path::Path;
use std::sync::{LazyLock, Mutex};

use serde_json::{json, Value};

use crate::code::surface::modes::{self, Mode};
use crate::code::timeline::{Attribution, Step};

/// The runs paused by the net: the step and the checks it changed.
/// Run to (the step, the checks it changed).
type Paused = HashMap<String, (u32, Vec<String>)>;
static PAUSED: LazyLock<Mutex<Paused>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn paused() -> std::sync::MutexGuard<'static, HashMap<String, (u32, Vec<String>)>> {
    PAUSED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Whether a path of the step (relative to the project) is a check.
fn is_check(relative: &str) -> bool {
    super::lock::is_locked_path(&Path::new("/p").join(relative), Path::new("/p"))
}

/// The checks the app wrote for the person (an approved edit,
/// `super::lock::serve_write`): the net's one exemption, a closed list of
/// exact (run, file) pairs, each used once by the step that shows it.
static SERVED: LazyLock<Mutex<Vec<(String, String)>>> = LazyLock::new(|| Mutex::new(Vec::new()));

/// The app is about to write `relative` for the person, in this run.
pub fn served(run_id: &str, relative: &str) {
    let mut served = SERVED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if served.len() > 256 {
        served.remove(0);
    }
    served.push((run_id.to_string(), relative.to_string()));
}

fn take_served(run_id: &str, relative: &str) -> bool {
    let mut served = SERVED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let found = served
        .iter()
        .position(|(run, file)| run == run_id && file == relative);
    found.map(|at| served.remove(at)).is_some()
}

/// Every step the timeline records, of the run `run_id`: any but the
/// run's start and a rewind (the person's own hand included, so a write
/// the watcher could not attribute never goes by).
pub fn observe(run_id: &str, step: &Step) {
    if modes::mode_of(run_id) != Mode::Auto
        || matches!(step.attribution, Attribution::Start | Attribution::Rewind)
    {
        return;
    }
    let checks: Vec<String> = step
        .files
        .iter()
        .filter(|file| is_check(file) && !take_served(run_id, file))
        .cloned()
        .collect();
    if checks.is_empty() {
        return;
    }
    tracing::warn!(
        run = run_id,
        step = step.n,
        "auto mode: a check changed, the run is paused"
    );
    paused()
        .entry(run_id.to_string())
        .or_insert((step.n, checks));
}

/// The run's pause, if any: (the step, the checks it changed).
#[must_use]
pub fn pause_of(run_id: &str) -> Option<(u32, Vec<String>)> {
    paused().get(run_id).cloned()
}

/// The answer for every call of a paused run.
#[must_use]
pub fn held_answer(run_id: &str) -> Option<Value> {
    let (step, files) = pause_of(run_id)?;
    Some(json!({
        "tracked": true,
        "action": "deny",
        "rule_key": "auto_paused",
        "message": format!(
            "Sub Rosa paused this run: step {step} changed what acts outside the run ({}). Stop and tell the person; they review the change and resume.",
            files.iter().take(3).cloned().collect::<Vec<_>>().join(", ")
        ),
    }))
}

/// The person resumed (switched Auto on again, or left Auto).
pub fn resume(run_id: &str) {
    paused().remove(run_id);
}

/// The sentence the window shows for a paused run.
#[must_use]
pub fn sentence() -> String {
    crate::tr!("Auto paused this run: a step changed what acts outside it (git hooks, the CI, the app's rules for this project). Review it in the timeline, then switch Auto on again.")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(run: &str, n: u32, files: &[&str]) -> Step {
        let _ = run;
        Step {
            n,
            attribution: Attribution::Tool,
            tool_call_id: None,
            tool_name: None,
            args_digest: None,
            strategy: None,
            tree: String::new(),
            before_tree: None,
            files: files.iter().map(|file| (*file).to_string()).collect(),
            uncertain: Vec::new(),
            rewound_to: None,
            cost_usd: None,
            at: String::new(),
        }
    }

    #[test]
    fn a_check_changed_in_auto_pauses_the_run_until_the_person_resumes() {
        let run = "run_net_pause";
        modes::remember(run, Mode::Auto);
        observe(run, &step(run, 1, &["src/lib.rs", "README.md"]));
        assert!(held_answer(run).is_none());
        observe(
            run,
            &step(run, 2, &["src/lib.rs", ".github/workflows/ci.yml"]),
        );
        let held = held_answer(run).unwrap();
        assert_eq!(held["action"], "deny");
        assert!(held["message"]
            .as_str()
            .unwrap()
            .contains(".github/workflows/ci.yml"));
        assert_eq!(
            pause_of(run),
            Some((2, vec![".github/workflows/ci.yml".to_string()]))
        );
        resume(run);
        assert!(held_answer(run).is_none());
    }

    #[test]
    fn only_the_file_the_app_wrote_for_the_person_goes_by_once() {
        let run = "run_net_served";
        modes::remember(run, Mode::Auto);
        served(run, ".github/workflows/ci.yml");
        observe(run, &step(run, 1, &[".github/workflows/ci.yml"]));
        assert!(held_answer(run).is_none());
        observe(run, &step(run, 2, &[".github/workflows/ci.yml"]));
        assert!(held_answer(run).is_some(), "the exemption is used once");
        resume(run);
        served(run, ".git/hooks/pre-commit");
        observe(run, &step(run, 3, &[".git/hooks/pre-push"]));
        assert!(
            held_answer(run).is_some(),
            "the exemption is that file only"
        );
        resume(run);
    }

    /// Pass 2, D4 (M5, the audit's essai): a step of a background process
    /// or of the person's hand (what a process started before Auto, or a
    /// write through a hard link, shows as) pauses the run too.
    #[test]
    fn a_background_or_hand_step_on_a_check_pauses_the_run() {
        for (n, attribution) in [Attribution::Background, Attribution::Hand]
            .into_iter()
            .enumerate()
        {
            let run = format!("run_net_attr_{n}");
            modes::remember(&run, Mode::Auto);
            let mut made = step(&run, 1, &[".github/workflows/ci.yml"]);
            made.attribution = attribution;
            observe(&run, &made);
            assert_eq!(
                pause_of(&run),
                Some((1, vec![".github/workflows/ci.yml".to_string()])),
                "{attribution:?}"
            );
            resume(&run);
            // The app's rules for the project too; a test is the run's own
            // (pass 3: the clean verdict takes none from the run).
            let mut made = step(&run, 2, &[".subrosa/rules.json", "tests/test_total.py"]);
            made.attribution = attribution;
            observe(&run, &made);
            assert_eq!(
                pause_of(&run),
                Some((2, vec![".subrosa/rules.json".to_string()]))
            );
            resume(&run);
            for attribution in [Attribution::Start, Attribution::Rewind] {
                let mut made = step(&run, 3, &[".github/workflows/ci.yml"]);
                made.attribution = attribution;
                observe(&run, &made);
                assert!(pause_of(&run).is_none(), "{attribution:?}");
            }
        }
    }

    #[test]
    fn outside_auto_the_net_holds_nothing() {
        let run = "run_net_build";
        modes::remember(run, Mode::Build);
        observe(run, &step(run, 1, &[".github/workflows/ci.yml"]));
        assert!(held_answer(run).is_none());
    }
}
