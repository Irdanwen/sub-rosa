//! The deterministic run (lot C7.4): the app lays the adopted checks over a
//! disposable export of a tree, runs them in the jail with its own command
//! line, and the exit code decides.
//!
//! - The tree is exported from the app's own capture (`code::timeline`,
//!   the shadow store outside every jail), never from the person's folder
//!   or its `.git`: what runs is what the capture recorded, and the
//!   person's folder is never written. Links and gitlinks are left out
//!   (named in the report).
//! - The export lives in a folder of the app's (`runs_root`, outside the
//!   data folder and the person's folder), granted to this run alone by a
//!   profile of its own (`hermes_bridge::headless::checks_jail_profile`):
//!   the builder's runtime cannot write it, and the run cannot write the
//!   store.
//! - The command line is the app's ([`command`]): the runner the app found
//!   on the person's `PATH` (never one in the folder), its structured
//!   reporter, the check files by name. Never `npm test`, never a script of
//!   the repository, never a command a model chose.
//! - Node and Cargo checks run one file per export, pytest all at once (one
//!   collection, one process): what one run leaves cannot change another.
//! - Every print is read again and compared before each run and after the
//!   last; a check rewritten during its own run fails it.
//! - Then the project's own checks (tests, lint, type check), those the
//!   person confirmed (lot C1.5), run in the runtime's jail on the working
//!   folder, their exit codes recorded. Language-server diagnostics are not
//!   run by the app (only Hermes starts a server); the type check stands
//!   for them here.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;

use super::harness::{self, Touched};
use super::outcome::{self, Run};
use super::store::{self, Broken, Store};
use super::{CheckFile, CheckKind, Ecosystem, Reason};
use crate::code::timeline::Store as Timeline;
use crate::hermes_bridge::jailed_run::{self, Launch, Watch};

/// Where and how a batch runs.
pub struct Jail<'a> {
    /// The app's data folder (its jails close it; the store is there).
    pub data_dir: &'a Path,
    /// Where the disposable exports are made: the app's, outside the data
    /// folder and the person's folder.
    pub runs_root: &'a Path,
    /// The person's working folder: no runner is taken from it.
    pub folder: &'a Path,
    /// Where runners are found (the person's login `PATH`).
    pub path: &'a OsStr,
    /// One run's deadline.
    pub deadline: Duration,
    /// The harness's watch in tests, `Unwatched` in the app.
    pub(crate) watch: &'a dyn Watch,
}

/// A disposable export: `dir/tree` the project, `dir/aux` the run's own
/// home, temp folder, builds and report. Removed when dropped.
struct Export {
    dir: PathBuf,
    tree: PathBuf,
    aux: PathBuf,
    /// Links and gitlinks of the tree, left out.
    left_out: Vec<String>,
}

impl Drop for Export {
    fn drop(&mut self) {
        // `remove_dir_all` does not follow a link the run left there.
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn write_file(path: &Path, bytes: &[u8], executable: bool) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options
            .mode(if executable { 0o755 } else { 0o644 })
            .custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = options
        .open(path)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    std::io::Write::write_all(&mut file, bytes).map_err(|error| error.to_string())
}

/// Why a check could not be laid over the tree.
enum Laid {
    Failed(String),
    /// A file of the tree stands where a check goes.
    Taken(String),
}

/// Exports `tree` of `timeline` into a new folder under `runs_root`, then
/// lays `checks` over it (new files only).
fn export(
    runs_root: &Path,
    timeline: &Timeline,
    tree: &str,
    checks: &[CheckFile],
) -> Result<Export, Laid> {
    let failed = |why: String| Laid::Failed(why);
    std::fs::create_dir_all(runs_root).map_err(|e| failed(e.to_string()))?;
    let dir = runs_root.join(uuid::Uuid::new_v4().simple().to_string());
    std::fs::create_dir(&dir).map_err(|e| failed(e.to_string()))?;
    let dir = dir.canonicalize().map_err(|e| failed(e.to_string()))?;
    let made = Export {
        tree: dir.join("tree"),
        aux: dir.join("aux"),
        dir,
        left_out: Vec::new(),
    };
    let mut made = made;
    for sub in ["tree", "aux/home", "aux/tmp"] {
        std::fs::create_dir_all(made.dir.join(sub)).map_err(|e| failed(e.to_string()))?;
    }
    let entries = timeline.tree_files(tree).map_err(|e| failed(e.message))?;
    let shas: Vec<String> = entries
        .values()
        .filter(|entry| entry.mode.starts_with("100"))
        .map(|entry| entry.sha.clone())
        .collect();
    let blobs = timeline.blobs(&shas).map_err(|e| failed(e.message))?;
    for (name, entry) in &entries {
        if !entry.mode.starts_with("100") {
            made.left_out.push(name.clone());
            continue;
        }
        if name
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
        {
            return Err(failed(format!("the capture names {name:?}")));
        }
        let Some(bytes) = blobs.get(&entry.sha) else {
            return Err(failed(format!("the capture no longer holds {name}")));
        };
        write_file(&made.tree.join(name), bytes, entry.mode == "100755").map_err(failed)?;
    }
    for check in checks {
        let lower = check.path.to_ascii_lowercase();
        if entries
            .keys()
            .any(|name| name.to_ascii_lowercase() == lower)
            || made.tree.join(&check.path).symlink_metadata().is_ok()
        {
            return Err(Laid::Taken(check.path.clone()));
        }
        write_file(
            &made.tree.join(&check.path),
            check.content.as_bytes(),
            false,
        )
        .map_err(failed)?;
    }
    Ok(made)
}

/// `text` quoted for `/bin/sh`.
fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// The runner `name` on `path`, resolved, never inside `forbidden`.
pub(crate) fn runner(name: &str, path: &OsStr, forbidden: &[&Path]) -> Option<PathBuf> {
    let found = crate::code::toolchain::which_in(name, path)?;
    let real = found.canonicalize().ok()?;
    let inside = forbidden.iter().any(|root| {
        let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        real.starts_with(&root)
    });
    (!inside).then_some(real)
}

/// What one launch runs: the app's own line and environment.
struct Line {
    command: String,
    envs: Vec<(String, String)>,
    /// Where its junit report lands (pytest), when not on its output.
    report: Option<PathBuf>,
}

/// The app's command line for `files` of `ecosystem` in `export`.
fn command(
    ecosystem: Ecosystem,
    files: &[String],
    export: &Export,
    jail: &Jail<'_>,
) -> Result<Line, String> {
    let forbidden: [&Path; 2] = [jail.folder, jail.runs_root];
    let tree = export.tree.to_string_lossy().into_owned();
    let aux = export.aux.to_string_lossy().into_owned();
    let mut envs = vec![
        ("HOME".to_string(), format!("{aux}/home")),
        ("TMPDIR".to_string(), format!("{aux}/tmp")),
        ("LANG".to_string(), "en_US.UTF-8".to_string()),
        ("NO_COLOR".to_string(), "1".to_string()),
        ("FORCE_COLOR".to_string(), "0".to_string()),
    ];
    let find = |name: &str| {
        runner(name, jail.path, &forbidden)
            .ok_or_else(|| format!("{name} is not on the person's PATH (outside the folder)"))
    };
    let path_of = |bin: &Path| {
        format!(
            "{}:/usr/bin:/bin",
            bin.parent()
                .map(|dir| dir.to_string_lossy().into_owned())
                .unwrap_or_default()
        )
    };
    match ecosystem {
        Ecosystem::NodeTest => {
            let node = find("node")?;
            envs.push(("PATH".into(), path_of(&node)));
            envs.push(("NODE_NO_WARNINGS".into(), "1".into()));
            let mut line = format!(
                "exec {} --test --test-reporter=junit --test-reporter-destination=stdout --test-concurrency=1",
                quote(&node.to_string_lossy())
            );
            for file in files {
                line.push(' ');
                line.push_str(&quote(file));
            }
            Ok(Line {
                command: line,
                envs,
                report: None,
            })
        }
        Ecosystem::Pytest => {
            let python = find("python3")?;
            envs.push(("PATH".into(), path_of(&python)));
            envs.push(("PYTHONDONTWRITEBYTECODE".into(), "1".into()));
            envs.push(("PYTEST_DISABLE_PLUGIN_AUTOLOAD".into(), "1".into()));
            envs.push(("PYTHONHASHSEED".into(), "0".into()));
            let ini = export.aux.join("pytest.ini");
            write_file(&ini, b"[pytest]\npythonpath = .\naddopts =\n", false)?;
            let report = export
                .aux
                .join(format!("report-{}.xml", uuid::Uuid::new_v4().simple()));
            let mut line = format!(
                "exec {} -I -B -m pytest -p no:cacheprovider -c {} --rootdir={} --confcutdir={} --junitxml={} -o junit_family=xunit2 -q",
                quote(&python.to_string_lossy()),
                quote(&ini.to_string_lossy()),
                quote(&tree),
                quote(&tree),
                quote(&report.to_string_lossy()),
            );
            for file in files {
                line.push(' ');
                line.push_str(&quote(file));
            }
            Ok(Line {
                command: line,
                envs,
                report: Some(report),
            })
        }
        Ecosystem::Cargo => {
            let cargo = find("cargo")?;
            let [file] = files else {
                return Err("one Cargo check runs at a time".into());
            };
            let (crate_dir, name) = file
                .rsplit_once("tests/")
                .map(|(dir, name)| (dir.trim_end_matches('/'), name.trim_end_matches(".rs")))
                .ok_or("not an integration test")?;
            let manifest = if crate_dir.is_empty() {
                format!("{tree}/Cargo.toml")
            } else {
                format!("{tree}/{crate_dir}/Cargo.toml")
            };
            envs.push(("PATH".into(), path_of(&cargo)));
            envs.push(("CARGO_HOME".into(), format!("{aux}/cargo-home")));
            envs.push(("CARGO_TARGET_DIR".into(), format!("{aux}/target")));
            envs.push(("CARGO_TERM_COLOR".into(), "never".into()));
            envs.push(("CARGO_INCREMENTAL".into(), "0".into()));
            envs.push(("RUSTUP_AUTO_INSTALL".into(), "0".into()));
            envs.push(("RUST_BACKTRACE".into(), "0".into()));
            if let Some(home) = std::env::var_os("RUSTUP_HOME")
                .map(PathBuf::from)
                .or_else(|| {
                    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".rustup"))
                })
            {
                envs.push(("RUSTUP_HOME".into(), home.to_string_lossy().into_owned()));
            }
            let line = format!(
                "exec {} test --offline --manifest-path {} --test {} --no-fail-fast -- --test-threads=1 --color=never",
                quote(&cargo.to_string_lossy()),
                quote(&manifest),
                quote(name),
            );
            Ok(Line {
                command: line,
                envs,
                report: None,
            })
        }
        Ecosystem::Vitest | Ecosystem::Jest => Err(format!(
            "{} runs from the project's node_modules, which the builder writes: not verifiable",
            ecosystem.as_str()
        )),
    }
}

fn tail(stdout: &[u8], stderr: &[u8]) -> String {
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(stderr),
        String::from_utf8_lossy(stdout)
    );
    let chars: Vec<char> = text.chars().collect();
    chars[chars.len().saturating_sub(4000)..].iter().collect()
}

/// Reads the run's junit file, bounded, never through a link.
fn read_report(path: &Path) -> Option<String> {
    use std::io::Read as _;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    file.take(jailed_run::MAX_READ as u64)
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}

/// Why a group could not run, as a refusal of the whole batch.
pub enum Failure {
    /// A file of the tree stands where a check goes.
    Taken(String),
    /// A check was rewritten during its own run.
    Rewritten(String),
    NotVerifiable(String),
}

/// Runs `checks` (of one ecosystem) over `tree` of `timeline`: the runs,
/// or why none could be read. `before_each` is called before each launch
/// (the store's prints compared again).
pub fn run_checks(
    jail: &Jail<'_>,
    timeline: &Timeline,
    tree: &str,
    ecosystem: Ecosystem,
    checks: &[CheckFile],
    before_each: &dyn Fn() -> Result<(), Broken>,
) -> Result<Vec<Run>, Failure> {
    if !ecosystem.runnable() {
        return Err(Failure::NotVerifiable(format!(
            "{} runs from the project's node_modules, which the builder writes",
            ecosystem.as_str()
        )));
    }
    let groups: Vec<Vec<&CheckFile>> = match ecosystem {
        Ecosystem::Pytest => vec![checks.iter().collect()],
        _ => checks.iter().map(|check| vec![check]).collect(),
    };
    let mut runs = Vec::new();
    for group in groups {
        before_each().map_err(|broken| Failure::NotVerifiable(broken.message()))?;
        let files: Vec<CheckFile> = group.iter().map(|check| (*check).clone()).collect();
        let made = match export(jail.runs_root, timeline, tree, &files) {
            Ok(made) => made,
            Err(Laid::Taken(path)) => return Err(Failure::Taken(path)),
            Err(Laid::Failed(why)) => return Err(Failure::NotVerifiable(why)),
        };
        let names: Vec<String> = files.iter().map(|file| file.path.clone()).collect();
        let line = command(ecosystem, &names, &made, jail).map_err(Failure::NotVerifiable)?;
        let Some(profile) = crate::hermes_bridge::headless::checks_jail_profile(
            jail.data_dir,
            &made.dir,
            &made.aux.join("tmp"),
        ) else {
            return Err(Failure::NotVerifiable("no jail on this system".into()));
        };
        let profile_path = made.dir.join("jail.sb");
        write_file(&profile_path, profile.as_bytes(), false).map_err(Failure::NotVerifiable)?;
        let launch = Launch {
            profile: Some(profile_path),
            envs: Vec::new(),
            closed: true,
        };
        let ran = jailed_run::run(
            &jailed_run::Request {
                launch: &launch,
                command: &line.command,
                cwd: &made.tree,
                stdin: Vec::new(),
                deadline: jail.deadline,
                extra: line.envs.clone(),
            },
            jail.watch,
        );
        // A check rewritten during its own run: its run proves nothing.
        for file in &files {
            let now = std::fs::read(made.tree.join(&file.path)).unwrap_or_default();
            if store::sha256_hex(&now) != store::sha256_hex(file.content.as_bytes()) {
                return Err(Failure::Rewritten(file.path.clone()));
            }
        }
        let stdout = String::from_utf8_lossy(&ran.stdout).into_owned();
        let tests = if !ran.ran {
            None
        } else {
            match ecosystem {
                Ecosystem::NodeTest => outcome::read_node_junit(&stdout, &names[0]),
                Ecosystem::Pytest => line
                    .report
                    .as_deref()
                    .and_then(read_report)
                    .and_then(|xml| outcome::read_pytest_junit(&xml, &names)),
                Ecosystem::Cargo => outcome::read_libtest(&stdout, &names[0]),
                Ecosystem::Vitest | Ecosystem::Jest => None,
            }
        };
        runs.push(Run {
            files: names,
            exit: ran.exit,
            timed_out: ran.timed_out,
            uncontained: ran.survived || ran.overflowed,
            tests,
            tail: tail(&ran.stdout, &ran.stderr),
            left_out: made.left_out.clone(),
        });
    }
    Ok(runs)
}

// --- The control -----------------------------------------------------------

/// What a control decided. The exit codes decide it; a model's word is no
/// input here at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Green,
    Red,
    /// The builder's diff touches a check or the harness.
    Tampered,
    /// The store no longer holds what was adopted.
    PrintChanged,
    NotVerifiable,
}

/// A project check run after the adopted ones.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRun {
    pub id: String,
    pub kind: String,
    pub exit: Option<i32>,
    pub tail: String,
}

/// A control's report: the verdict's third source of evidence.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub task: String,
    pub batch: String,
    pub tree: String,
    pub status: Status,
    pub reasons: Vec<Reason>,
    pub touched: Vec<Touched>,
    pub runs: Vec<Run>,
    pub project: Vec<ProjectRun>,
    pub at: String,
}

/// The project's own confirmed checks, run where its dependencies are: in
/// the runtime's jail, on the working folder.
pub struct Project<'a> {
    pub(crate) launch: &'a Launch,
    pub folder: &'a Path,
    pub trusted: &'a BTreeSet<String>,
    pub deadline: Duration,
}

/// One control of a task after the builder's commit.
pub struct Control<'a> {
    pub store: &'a Store,
    pub task: &'a str,
    /// The print the caller holds since the adoption.
    pub batch: &'a str,
    pub timeline: &'a Timeline,
    /// The tree at step 0, and the builder's.
    pub base_tree: &'a str,
    pub tree: &'a str,
    pub jail: &'a Jail<'a>,
    pub project: Option<Project<'a>>,
}

fn report(control: &Control<'_>, status: Status, reasons: Vec<Reason>) -> Report {
    Report {
        task: control.task.to_string(),
        batch: control.batch.to_string(),
        tree: control.tree.to_string(),
        status,
        reasons,
        touched: Vec::new(),
        runs: Vec::new(),
        project: Vec::new(),
        at: chrono::Utc::now().to_rfc3339(),
    }
}

/// Controls a task: prints, the harness guard, the checks over the
/// builder's tree, the project's checks. The report is kept in the store.
pub fn control(control: &Control<'_>) -> Report {
    let done = decide(control);
    if let Ok(value) = serde_json::to_value(&done) {
        if let Err(broken) = control.store.keep_report(control.task, &value) {
            tracing::warn!(error = %broken.message(), "a checks report was not kept");
        }
    }
    done
}

fn decide(control: &Control<'_>) -> Report {
    let broken = |broken: Broken| {
        report(
            control,
            Status::PrintChanged,
            vec![Reason::new("print_changed", "", 0, broken.message())],
        )
    };
    let loaded = match control.store.load(control.task, control.batch) {
        Ok(loaded) => loaded,
        Err(error) => return broken(error),
    };
    if !matches!(
        loaded.manifest.kind,
        CheckKind::RedGreen | CheckKind::GreenGreen
    ) {
        return report(
            control,
            Status::NotVerifiable,
            vec![Reason::new(
                "kind",
                "",
                0,
                "This card's kind has no checks to run.",
            )],
        );
    }
    // The builder's diff, every name, against the checks and the harness.
    let names = match control
        .timeline
        .changed_names(control.base_tree, control.tree)
    {
        Ok(names) => names,
        Err(error) => {
            return report(
                control,
                Status::NotVerifiable,
                vec![Reason::new("not_verifiable", "", 0, error.message)],
            )
        }
    };
    let check_paths: Vec<String> = loaded.files.iter().map(|file| file.path.clone()).collect();
    let read = |tree: &str, name: &str| control.timeline.file_at(tree, name).ok().flatten();
    let touched = harness::touched(
        &names,
        &check_paths,
        &|name| read(control.base_tree, name),
        &|name| read(control.tree, name),
    );
    if !touched.is_empty() {
        let mut done = report(
            control,
            Status::Tampered,
            touched
                .iter()
                .map(|t| Reason::new("tampered", &t.path, 0, t.why.clone()))
                .collect(),
        );
        done.touched = touched;
        return done;
    }
    // Before each launch, and after the last: the store as adopted.
    let same = || unchanged(control.store, control.task, control.batch, &loaded.files);
    let runs = match run_checks(
        control.jail,
        control.timeline,
        control.tree,
        loaded.manifest.ecosystem,
        &loaded.files,
        &same,
    ) {
        Ok(runs) => runs,
        Err(Failure::Taken(path) | Failure::Rewritten(path)) => {
            return report(
                control,
                Status::Tampered,
                vec![Reason::new(
                    "tampered",
                    &path,
                    0,
                    "A check was written over.",
                )],
            )
        }
        Err(Failure::NotVerifiable(why)) => {
            return report(
                control,
                Status::NotVerifiable,
                vec![Reason::new("not_verifiable", "", 0, why)],
            )
        }
    };
    if let Err(error) = same() {
        return broken(error);
    }
    let (status, reasons) = match outcome::green_against(&runs, &loaded.manifest.tests) {
        Ok(()) => (Status::Green, Vec::new()),
        Err(reasons) => {
            let status = if reasons.iter().any(|reason| reason.rule == "not_verifiable") {
                Status::NotVerifiable
            } else {
                Status::Red
            };
            (status, reasons)
        }
    };
    let mut done = report(control, status, reasons);
    done.runs = runs;
    if let Some(project) = &control.project {
        done.project = project_checks(project);
        if done.status == Status::Green && done.project.iter().any(|run| run.exit != Some(0)) {
            done.status = Status::Red;
            done.reasons.push(Reason::new(
                "project_red",
                "",
                0,
                "A check of the project did not pass.",
            ));
        }
    }
    done
}

/// Whether the store still holds `batch` of `task` as `files`: read again
/// from the disk, every print recomputed (`Store::load`), and the bytes
/// the same as those the run lays over the tree.
pub(crate) fn unchanged(
    store: &Store,
    task: &str,
    batch: &str,
    files: &[CheckFile],
) -> Result<(), Broken> {
    let again = store.load(task, batch)?;
    if again.files != files {
        return Err(Broken::PrintChanged(
            "the checks differ from the ones read".into(),
        ));
    }
    Ok(())
}

/// The project's confirmed checks of kinds test, lint, type check, check
/// and verify, each in the runtime's jail, by its own detected argv.
fn project_checks(project: &Project<'_>) -> Vec<ProjectRun> {
    use crate::code::checks::{detect_with, trust, CheckKind as Kind};
    let detection = detect_with(project.folder, &[]);
    let mut out = Vec::new();
    for check in &detection.checks {
        if matches!(check.kind, Kind::Format) || !check.origin.keepable() {
            continue;
        }
        if !project
            .trusted
            .contains(&trust::rule_for(false, &check.fingerprint))
        {
            continue;
        }
        let command = format!(
            "exec {}",
            check
                .argv
                .iter()
                .map(|arg| quote(arg))
                .collect::<Vec<_>>()
                .join(" ")
        );
        let ran = jailed_run::run(
            &jailed_run::Request {
                launch: project.launch,
                command: &command,
                cwd: project.folder,
                stdin: Vec::new(),
                deadline: project.deadline,
                extra: Vec::new(),
            },
            &jailed_run::Unwatched,
        );
        out.push(ProjectRun {
            id: check.id.clone(),
            kind: serde_json::to_value(check.kind)
                .ok()
                .and_then(|value| value.as_str().map(str::to_string))
                .unwrap_or_default(),
            exit: if ran.survived || ran.overflowed {
                None
            } else {
                ran.exit
            },
            tail: tail(&ran.stdout, &ran.stderr),
        });
    }
    out
}
