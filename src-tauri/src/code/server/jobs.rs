//! The service's queue (lot C6.4): a run asked on the machine
//! (`subrosa-code submit`) is a file first, owner only, and the service
//! starts it (ADR-0018: the row before the work). A file, not a table: the
//! CLI keeps its runs' state in files of its folder already
//! (`cli::state`), and a queue read by one process needs no migration.
//!
//! What a restart finds: a job `queued` starts; a job that was `running`
//! when the service stopped is closed `interrupted` and never run again on
//! its own (a turn already spent money and may have run commands; running
//! it again is the person's decision: `submit --resume <run_id>`).

use std::fs;
use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The service's folder under the CLI's (`<data>/code-cli/serve`).
pub fn serve_dir(data_dir: &Path) -> PathBuf {
    data_dir
        .join(crate::hermes_bridge::headless::CODE_CLI_DIR)
        .join("serve")
}

fn jobs_dir(data_dir: &Path) -> PathBuf {
    serve_dir(data_dir).join("jobs")
}

/// Where the event lines of `job` go.
pub fn log_path(data_dir: &Path, job: &str) -> PathBuf {
    serve_dir(data_dir)
        .join("logs")
        .join(format!("{job}.jsonl"))
}

/// Makes `dir` and its parents, the last ones owner only.
pub fn owner_dir(dir: &Path) -> std::io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true).mode(0o700);
    builder.create(dir)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Queued,
    Running,
    Finished,
    /// It was running when the service stopped.
    Interrupted,
    /// The service would not start it (the reason says why).
    Refused,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub created_at: String,
    pub status: JobStatus,
    /// The arguments of `subrosa-code run`, without the prompt.
    pub args: Vec<String>,
    /// What to do, read when it was submitted.
    pub prompt: String,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub ended_at: Option<String>,
    #[serde(default)]
    pub exit: Option<i32>,
    #[serde(default)]
    pub reason: Option<String>,
}

/// A job id: `job_` and a UUIDv7's 32 hex digits (sorted by creation).
#[must_use]
pub fn new_id() -> String {
    format!("job_{}", uuid::Uuid::now_v7().simple())
}

/// Only ids of that exact shape name a file.
#[must_use]
pub fn valid_id(id: &str) -> bool {
    id.len() == 36
        && id.starts_with("job_")
        && id[4..]
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Writes `job` beside its place, owner only, then renames it there.
pub fn save(data_dir: &Path, job: &Job) -> Result<(), String> {
    if !valid_id(&job.id) {
        return Err("a job id is malformed".into());
    }
    let dir = jobs_dir(data_dir);
    owner_dir(&dir).map_err(|error| format!("the queue cannot be written: {error}"))?;
    let bytes = serde_json::to_vec_pretty(job).map_err(|error| error.to_string())?;
    let path = dir.join(format!("{}.json", job.id));
    let temp = dir.join(format!(".{}.{}.tmp", job.id, rand::random::<u32>()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&temp)
        .map_err(|error| format!("the queue cannot be written: {error}"))?;
    let written = file
        .write_all(&bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::rename(&temp, &path));
    if let Err(error) = written {
        let _ = fs::remove_file(&temp);
        return Err(format!("the queue cannot be written: {error}"));
    }
    Ok(())
}

/// Every job of the queue that reads, oldest first. A file that does not
/// read as a job is left where it is and named on stderr, never run.
pub fn list(data_dir: &Path) -> Vec<Job> {
    let Ok(entries) = fs::read_dir(jobs_dir(data_dir)) else {
        return Vec::new();
    };
    let mut jobs: Vec<Job> = entries
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .and_then(|name| name.strip_suffix(".json"))
                .is_some_and(valid_id)
        })
        .filter_map(|entry| {
            let read = fs::read(entry.path())
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Job>(&bytes).ok())
                .filter(|job| valid_id(&job.id));
            if read.is_none() {
                eprintln!(
                    "A queue file does not read as a job and is left as it is: {}",
                    entry.path().display()
                );
            }
            read
        })
        .collect();
    jobs.sort_by(|a, b| a.id.cmp(&b.id));
    jobs
}

/// The oldest job waiting to start.
pub fn next_queued(data_dir: &Path) -> Option<Job> {
    list(data_dir)
        .into_iter()
        .find(|job| job.status == JobStatus::Queued)
}

/// At the service's start: what was running belonged to a service that is
/// gone, and is closed `interrupted`. Returns the jobs it closed.
pub fn close_interrupted(data_dir: &Path, now: &str) -> Vec<Job> {
    let mut closed = Vec::new();
    for mut job in list(data_dir) {
        if job.status == JobStatus::Running {
            job.status = JobStatus::Interrupted;
            job.ended_at = Some(now.to_string());
            job.reason = Some(
                "The service stopped while this run ran; it is not run again on its own."
                    .to_string(),
            );
            if save(data_dir, &job).is_ok() {
                closed.push(job);
            }
        }
    }
    closed
}

/// The arguments of `run` without the prompt (`--prompt`, `--prompt-file`,
/// as two words or with `=`), which a job keeps apart, already read.
#[must_use]
pub fn without_prompt(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut skip = false;
    for arg in args {
        if skip {
            skip = false;
            continue;
        }
        match arg.as_str() {
            "--prompt" | "--prompt-file" => skip = true,
            other if other.starts_with("--prompt=") || other.starts_with("--prompt-file=") => {}
            _ => out.push(arg.clone()),
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    fn job(id: &str, status: JobStatus) -> Job {
        Job {
            id: id.to_string(),
            created_at: "2026-11-18T00:00:00Z".into(),
            status,
            args: vec!["--dir".into(), "/w".into()],
            prompt: "do it".into(),
            started_at: None,
            ended_at: None,
            exit: None,
            reason: None,
        }
    }

    #[test]
    fn a_job_is_a_file_only_its_owner_reads_and_a_restart_never_runs_it_twice() {
        let data = tempfile::tempdir().unwrap();
        let first = new_id();
        let second = new_id();
        assert!(valid_id(&first) && first < second);
        save(data.path(), &job(&first, JobStatus::Running)).unwrap();
        save(data.path(), &job(&second, JobStatus::Queued)).unwrap();
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&jobs_dir(data.path())), 0o700);
        assert_eq!(
            mode(&jobs_dir(data.path()).join(format!("{first}.json"))),
            0o600
        );
        // The running one was the gone service's: closed, not queued again.
        let closed = close_interrupted(data.path(), "2026-11-18T01:00:00Z");
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].id, first);
        assert_eq!(next_queued(data.path()).unwrap().id, second);
        let all = list(data.path());
        assert_eq!(all[0].status, JobStatus::Interrupted);
        assert!(close_interrupted(data.path(), "x").is_empty());
    }

    #[test]
    fn a_file_that_is_not_a_job_is_never_run() {
        let data = tempfile::tempdir().unwrap();
        owner_dir(&jobs_dir(data.path())).unwrap();
        let id = new_id();
        fs::write(
            jobs_dir(data.path()).join(format!("{id}.json")),
            b"{not json",
        )
        .unwrap();
        // A job whose name and id disagree is not this file's job either.
        let other = new_id();
        let mut planted = job(&other, JobStatus::Queued);
        planted.id = "job_../../escape".into();
        fs::write(
            jobs_dir(data.path()).join(format!("{other}.json")),
            serde_json::to_vec(&planted).unwrap(),
        )
        .unwrap();
        assert!(next_queued(data.path()).is_none());
        assert!(save(data.path(), &planted).is_err());
    }

    #[test]
    fn the_prompt_is_kept_apart_from_the_arguments() {
        let args: Vec<String> = [
            "--dir",
            "/w",
            "--prompt",
            "secret plan",
            "--model",
            "m",
            "--prompt=x",
            "--prompt-file",
            "/p",
            "--budget",
            "1",
        ]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
        assert_eq!(
            without_prompt(&args),
            ["--dir", "/w", "--model", "m", "--budget", "1"]
        );
    }
}
