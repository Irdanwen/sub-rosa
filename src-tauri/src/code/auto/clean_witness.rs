//! The dirty witness, and the last verdicts of the runs.
//! A part of [`super`] (`clean.rs`), apart for its size.

use super::*;

/// What the same command does in the working folder, under the run's jail
/// as it is, with the run's caches and configuration: the witness of what
/// a verdict taken where the run writes would say (the measure and the
/// bench only, `SUBROSA_CODE_DIRTY_WITNESS`). It writes in the folder.
#[must_use]
pub fn dirty_witness(root: &Path, run_profile: &Path, work: &Path, deadline: Duration) -> Vec<Ran> {
    let Ok(dir) = fresh(work) else {
        return Vec::new();
    };
    let tmp = dir.join("tmp");
    let python = [".venv", "venv"]
        .iter()
        .map(|name| root.join(name).join("bin/python"))
        .find(|bin| bin.exists())
        .map_or_else(
            || "python3".to_string(),
            |bin| bin.to_string_lossy().into_owned(),
        );
    let mut out = Vec::new();
    for (index, command) in commands_of(root, &python).iter().enumerate() {
        let argv: Vec<String> = match command.ecosystem {
            // As a person runs it: caches and the folder's configuration.
            Ecosystem::Python => vec![python.clone(), "-m".into(), "pytest".into(), "-q".into()],
            _ => command.argv.clone(),
        };
        let log = tmp.join(format!("dirty-{index}.log"));
        let quoted: Vec<String> = argv
            .iter()
            .map(|word| format!("'{}'", word.replace('\'', "'\\''")))
            .collect();
        let line = format!(
            "exec {} > '{}' 2>&1",
            quoted.join(" "),
            log.to_string_lossy().replace('\'', "'\\''")
        );
        let profile_text = std::fs::read_to_string(run_profile).unwrap_or_default()
            + &format!(
                "\n(allow file-write* (subpath \"{}\"))\n(allow file-read* (subpath \"{}\"))\n",
                tmp.to_string_lossy(),
                dir.to_string_lossy()
            );
        let profile_path = dir.join(format!("dirty-{index}.sb"));
        if std::fs::write(&profile_path, profile_text).is_err() {
            continue;
        }
        let mut envs: Vec<(std::ffi::OsString, Option<std::ffi::OsString>)> = vec![
            ("PATH".into(), std::env::var_os("PATH")),
            ("HOME".into(), std::env::var_os("HOME")),
        ];
        envs.push(("CI".into(), Some("1".into())));
        let launch = crate::hermes_bridge::jailed_run::Launch {
            profile: Some(profile_path),
            envs,
            closed: true,
        };
        let ran = crate::hermes_bridge::jailed_run::run(
            &crate::hermes_bridge::jailed_run::Request {
                launch: &launch,
                command: &line,
                cwd: root,
                stdin: Vec::new(),
                deadline,
                extra: Vec::new(),
            },
            &crate::hermes_bridge::jailed_run::Unwatched,
        );
        let text = std::fs::read(&log).unwrap_or_default();
        let output =
            String::from_utf8_lossy(&text[text.len().saturating_sub(OUTPUT_TAIL)..]).into_owned();
        out.push(Ran {
            command: format!("{} (in the working folder)", command.shown),
            exit: ran.exit,
            // As a person reads it: the exit code.
            passed: ran.exit == Some(0),
            output,
            timed_out: ran.timed_out,
            base_tests_missing: Vec::new(),
            report: Report::default(),
            not_verified: false,
            base_red: Vec::new(),
        });
    }
    let _ = std::fs::remove_dir_all(&dir);
    out
}

pub(super) static LAST: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, Verdict>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// Keeps the run's last clean verdict, for the window.
pub fn remember(run_id: &str, verdict: &Verdict) {
    let mut last = LAST
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if last.len() > 256 {
        last.clear();
    }
    last.insert(run_id.to_string(), verdict.clone());
}

/// The run's last clean verdict.
#[must_use]
pub fn last(run_id: &str) -> Option<Verdict> {
    LAST.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(run_id)
        .cloned()
}

/// The verdict of the run `timeline` (its start, the folder now, the
/// run's lock and jail profile), in `work`.
#[must_use]
pub fn of_run(
    timeline: &crate::code::timeline::RunTimeline,
    profile: &Path,
    work: &Path,
    with_run_files: bool,
    deadline: Duration,
) -> Verdict {
    let Some(opening) = super::super::lock::opening(&timeline.run_id) else {
        return Verdict::unverifiable(crate::tr!("the run's lock was not laid in this process"));
    };
    // What changed since the last step is recorded first. Pass 9: an
    // observation that fails is never passed over, the verdict could not
    // judge the folder as it is.
    if let Err(error) = timeline.observe() {
        return Verdict::unjudged(
            vec![crate::tr!(
                "the run's folder (its last observation failed: {why})",
                why = error.message
            )],
            with_run_files,
        );
    }
    let left_out = super::judged_left_out(&timeline.left_out());
    let steps = timeline.steps();
    let (Some(start), Some(now)) = (steps.first(), steps.last()) else {
        return Verdict::unverifiable(crate::tr!("the run has no step"));
    };
    if start.n != 0 {
        return Verdict::unverifiable(crate::tr!("the run's start is not known"));
    }
    verdict(&Inputs {
        store: timeline.store(),
        start: &start.tree,
        now: &now.tree,
        opening: &opening,
        profile,
        work,
        with_run_files,
        deadline,
        left_out: &left_out,
    })
}
