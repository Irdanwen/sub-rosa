//! The app's store of adopted checks (lot C7.3): outside every root the
//! jail may write, under the app's data folder, which every jail profile
//! closes to reads and writes alike (lot C4.1b).
//!
//! ```text
//! <data>/code-team-checks/tasks/<task>/
//!     staging/<id>/            what the check author proposed (a record)
//!     adopted/<batch>/files/   the adopted checks, as they ran at step 0
//!     adopted/<batch>/manifest.json
//!     reports/<n>.json         every control's report
//! ```
//!
//! A batch is named by its print: the sha256 of its ecosystem, its kind,
//! every file's path and sha256, and the tests step 0 found. [`Store::load`]
//! re-reads every file and recomputes every print before each run: a file
//! changed, added or removed, a manifest edited, a print that is not the one
//! the caller holds, and the run fails. Never "read again and carry on".

use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::Digest as _;

use super::outcome::Expected;
use super::{CheckFile, CheckKind, Ecosystem};

/// Under the app's data folder.
pub const STORE_DIR: &str = "code-team-checks";
const MANIFEST: &str = "manifest.json";
/// v2: the dependency folders lent at step 0 are part of the print (pass 2).
const PRINT_VERSION: &str = "subrosa-checks-v2";
/// The name of the last batch adopted for a task.
const LATEST: &str = "latest";
/// The card's one round with the check author (pass 9): opened, settled,
/// and each round it did not get.
const ROUND: &str = "round";
const ROUND_SETTLED: &str = "round-settled";
const ROUND_ANSWERED: &str = "round-answered";
const ROUND_SILENT: &str = "round-silent";
const ROUND_RETRY: &str = "round-retry";
const ROUND_AGAIN: &str = "round-again";

/// Why the store refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Broken {
    /// The store would sit where a jail writes.
    InTheJail(String),
    /// A file, the manifest or the print is not what was adopted.
    PrintChanged(String),
    Io(String),
}

impl Broken {
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::InTheJail(why) => {
                format!("The checks' store would sit where the jail writes: {why}.")
            }
            Self::PrintChanged(why) => {
                format!("The adopted checks are not what was adopted: {why}.")
            }
            Self::Io(why) => format!("The checks' store could not be read or written: {why}."),
        }
    }
}

fn io(error: impl std::fmt::Display) -> Broken {
    Broken::Io(error.to_string())
}

/// One adopted batch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    pub version: String,
    pub task: String,
    pub ecosystem: Ecosystem,
    pub kind: CheckKind,
    /// (path, sha256), sorted by path.
    pub files: Vec<(String, String)>,
    /// The tests step 0 found, per file.
    pub tests: Expected,
    pub author_model: String,
    /// The person's dependency folders lent at step 0, each with its print
    /// (`deps::print`): the control fails when one differs.
    #[serde(default)]
    pub deps: Vec<(String, String)>,
    /// The card's interface (pass 3): the closed list of names the
    /// separation's proxies pass, part of the print when there is one.
    #[serde(default)]
    pub interface: String,
    /// The seed the probe drew its stubs with at adoption: written so a
    /// probe can be read again.
    #[serde(default)]
    pub probe_seed: Option<u64>,
    pub batch: String,
    /// What was measured of how much the checks hold, and the objection
    /// seat's word (pass 4): information for the review, never part of the
    /// print, never a decision.
    #[serde(default)]
    pub sufficiency: super::Sufficiency,
}

/// An adopted batch, verified: its manifest and the bytes of its files.
#[derive(Clone, Debug)]
pub struct Loaded {
    pub manifest: Manifest,
    pub files: Vec<CheckFile>,
}

#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The batch's print.
#[must_use]
pub fn batch_print(
    ecosystem: Ecosystem,
    kind: CheckKind,
    files: &[(String, String)],
    tests: &Expected,
    deps: &[(String, String)],
    interface: &str,
) -> String {
    let quote = |text: &str| serde_json::to_string(text).unwrap_or_default();
    let mut text = format!(
        "{PRINT_VERSION}\n{}\n{}\n",
        ecosystem.as_str(),
        kind.as_str()
    );
    let mut sorted: Vec<&(String, String)> = files.iter().collect();
    sorted.sort();
    for (path, sha) in sorted {
        text.push_str(&format!("file {} {sha}\n", quote(path)));
    }
    for (file, names) in tests {
        let mut names: Vec<&String> = names.iter().collect();
        names.sort();
        for name in names {
            text.push_str(&format!("test {} {}\n", quote(file), quote(name)));
        }
    }
    let mut deps: Vec<&(String, String)> = deps.iter().collect();
    deps.sort();
    for (dir, print) in deps {
        text.push_str(&format!("deps {} {}\n", quote(dir), quote(print)));
    }
    if !interface.is_empty() {
        text.push_str(&format!("interface {}\n", quote(interface)));
    }
    sha256_hex(text.as_bytes())
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn resolved(path: &Path) -> PathBuf {
    // As far as it exists, then the rest added back.
    let mut existing = path.to_path_buf();
    let mut rest = Vec::new();
    while !existing.exists() {
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                existing = parent.to_path_buf();
            }
            _ => break,
        }
    }
    let mut out = existing.canonicalize().unwrap_or(existing);
    for name in rest.into_iter().rev() {
        out.push(name);
    }
    out
}

/// The roots every jail of the app may write, beside a runtime's working
/// folder: the shared jail temp folders.
fn jail_roots() -> Vec<PathBuf> {
    let temp = std::env::temp_dir();
    let temp = temp.canonicalize().unwrap_or(temp);
    vec![temp.join("sr-jail"), temp.join("sr-jcli")]
}

/// Writes a file owner-only, never through a link.
fn write_owned(path: &Path, bytes: &[u8]) -> Result<(), Broken> {
    if let Some(parent) = path.parent() {
        create_owned_dir(parent)?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = options.open(path).map_err(io)?;
    file.write_all(bytes).map_err(io)?;
    file.sync_all().map_err(io)
}

fn create_owned_dir(path: &Path) -> Result<(), Broken> {
    std::fs::create_dir_all(path).map_err(io)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

/// Reads a file of the store, never through a link, bounded.
fn read_owned(path: &Path, limit: u64) -> Result<Vec<u8>, Broken> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(|error| {
        Broken::PrintChanged(format!("{} cannot be opened: {error}", path.display()))
    })?;
    let meta = file.metadata().map_err(io)?;
    if !meta.is_file() || meta.len() > limit {
        return Err(Broken::PrintChanged(format!(
            "{} is no file of the store",
            path.display()
        )));
    }
    let mut bytes = Vec::new();
    file.take(limit).read_to_end(&mut bytes).map_err(io)?;
    Ok(bytes)
}

/// Every file under `dir`, relative and `/`-separated; a link, or anything
/// that is neither a file nor a folder, is refused.
fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>) -> Result<(), Broken> {
    for entry in std::fs::read_dir(dir).map_err(io)? {
        let entry = entry.map_err(io)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let kind = entry.file_type().map_err(io)?;
        let relative = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        if kind.is_symlink() {
            return Err(Broken::PrintChanged(format!("{relative} is a link")));
        } else if kind.is_dir() {
            walk(&entry.path(), &relative, out)?;
        } else if kind.is_file() {
            out.push(relative);
        } else {
            return Err(Broken::PrintChanged(format!("{relative} is no file")));
        }
    }
    Ok(())
}

/// The store, under one data folder.
#[derive(Clone, Debug)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    /// The store under `data_dir` for a team working in `folder`. Refused
    /// when it would sit inside the folder or a jail's temp folder, or
    /// either inside it: there a jail could write it.
    pub fn open(data_dir: &Path, folder: &Path) -> Result<Self, Broken> {
        let root = resolved(&data_dir.join(STORE_DIR));
        let folder = resolved(folder);
        let mut writable = jail_roots();
        writable.push(folder);
        for jail in &writable {
            if root.starts_with(jail) || jail.starts_with(&root) {
                return Err(Broken::InTheJail(format!(
                    "{} and {}",
                    root.display(),
                    jail.display()
                )));
            }
        }
        create_owned_dir(&root)?;
        Ok(Self { root })
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn task_dir(&self, task: &str) -> Result<PathBuf, Broken> {
        if !valid_id(task) {
            return Err(Broken::Io(format!("{task:?} names no task")));
        }
        Ok(self.root.join("tasks").join(task))
    }

    /// Records what the check author proposed, in the staging zone.
    /// Returns its id.
    pub fn stage(
        &self,
        task: &str,
        ecosystem: Ecosystem,
        files: &[CheckFile],
    ) -> Result<String, Broken> {
        let id = uuid::Uuid::new_v4().simple().to_string();
        let dir = self.task_dir(task)?.join("staging").join(&id);
        let record = serde_json::json!({ "ecosystem": ecosystem, "files": files });
        write_owned(
            &dir.join("proposal.json"),
            &serde_json::to_vec(&record).map_err(io)?,
        )?;
        Ok(id)
    }

    /// Adopts `files` as they ran at step 0 (the bytes in memory, never
    /// read back from the staging zone).
    pub fn adopt(
        &self,
        task: &str,
        ecosystem: Ecosystem,
        kind: CheckKind,
        files: &[CheckFile],
        tests: &Expected,
        author_model: &str,
    ) -> Result<Manifest, Broken> {
        self.adopt_with(task, ecosystem, kind, files, tests, author_model, &[])
    }

    /// [`Store::adopt`] with the dependency folders lent at step 0. The
    /// batch becomes the task's latest ([`Store::latest`]).
    #[allow(clippy::too_many_arguments)]
    pub fn adopt_with(
        &self,
        task: &str,
        ecosystem: Ecosystem,
        kind: CheckKind,
        files: &[CheckFile],
        tests: &Expected,
        author_model: &str,
        deps: &[(String, String)],
    ) -> Result<Manifest, Broken> {
        self.adopt_card(
            task,
            ecosystem,
            kind,
            files,
            tests,
            author_model,
            deps,
            ("", None),
            &super::Sufficiency::default(),
        )
    }

    /// [`Store::adopt_with`] for a card: its interface (printed) and the
    /// probe's seed (recorded).
    #[allow(clippy::too_many_arguments)]
    pub fn adopt_card(
        &self,
        task: &str,
        ecosystem: Ecosystem,
        kind: CheckKind,
        files: &[CheckFile],
        tests: &Expected,
        author_model: &str,
        deps: &[(String, String)],
        card: (&str, Option<u64>),
        sufficiency: &super::Sufficiency,
    ) -> Result<Manifest, Broken> {
        let manifest = self.write_batch(
            task,
            ecosystem,
            kind,
            files,
            tests,
            author_model,
            deps,
            card,
            sufficiency,
        )?;
        self.set_latest(task, &manifest.batch)?;
        Ok(manifest)
    }

    #[allow(clippy::too_many_arguments)]
    fn write_batch(
        &self,
        task: &str,
        ecosystem: Ecosystem,
        kind: CheckKind,
        files: &[CheckFile],
        tests: &Expected,
        author_model: &str,
        deps: &[(String, String)],
        card: (&str, Option<u64>),
        sufficiency: &super::Sufficiency,
    ) -> Result<Manifest, Broken> {
        let (interface, probe_seed) = card;
        let mut prints: Vec<(String, String)> = files
            .iter()
            .map(|file| (file.path.clone(), sha256_hex(file.content.as_bytes())))
            .collect();
        prints.sort();
        let mut deps = deps.to_vec();
        deps.sort();
        let batch = batch_print(ecosystem, kind, &prints, tests, &deps, interface);
        let dir = self.task_dir(task)?.join("adopted").join(&batch);
        if dir.exists() {
            // The same batch adopted again: what is there must be it.
            return self.load(task, &batch).map(|loaded| loaded.manifest);
        }
        for file in files {
            write_owned(&dir.join("files").join(&file.path), file.content.as_bytes())?;
        }
        let manifest = Manifest {
            version: PRINT_VERSION.to_string(),
            task: task.to_string(),
            ecosystem,
            kind,
            files: prints,
            tests: tests.clone(),
            author_model: author_model.to_string(),
            deps,
            interface: interface.to_string(),
            probe_seed,
            batch,
            sufficiency: sufficiency.clone(),
        };
        write_owned(
            &dir.join(MANIFEST),
            &serde_json::to_vec_pretty(&manifest).map_err(io)?,
        )?;
        Ok(manifest)
    }

    /// The adopted batch `batch` of `task`, every print recomputed from
    /// what is on the disk now.
    pub fn load(&self, task: &str, batch: &str) -> Result<Loaded, Broken> {
        if batch.len() != 64 || !batch.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(Broken::PrintChanged("the print held is no print".into()));
        }
        let dir = self.task_dir(task)?.join("adopted").join(batch);
        let bytes = read_owned(&dir.join(MANIFEST), 4 * 1024 * 1024)?;
        let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|error| {
            Broken::PrintChanged(format!("the manifest cannot be read: {error}"))
        })?;
        if manifest.version != PRINT_VERSION || manifest.task != task || manifest.batch != batch {
            return Err(Broken::PrintChanged(
                "the manifest is another batch's".into(),
            ));
        }
        let recomputed = batch_print(
            manifest.ecosystem,
            manifest.kind,
            &manifest.files,
            &manifest.tests,
            &manifest.deps,
            &manifest.interface,
        );
        if recomputed != batch {
            return Err(Broken::PrintChanged(
                "the manifest no longer gives the batch's print".into(),
            ));
        }
        let mut on_disk = Vec::new();
        walk(&dir.join("files"), "", &mut on_disk)?;
        on_disk.sort();
        let named: Vec<String> = manifest
            .files
            .iter()
            .map(|(path, _)| path.clone())
            .collect();
        let mut sorted_named = named.clone();
        sorted_named.sort();
        if on_disk != sorted_named {
            return Err(Broken::PrintChanged("a check was added or removed".into()));
        }
        let mut files = Vec::new();
        for (path, sha) in &manifest.files {
            let bytes = read_owned(
                &dir.join("files").join(path),
                super::MAX_FILE_BYTES as u64 + 1,
            )?;
            if &sha256_hex(&bytes) != sha {
                return Err(Broken::PrintChanged(format!("{path} changed")));
            }
            let content = String::from_utf8(bytes)
                .map_err(|_| Broken::PrintChanged(format!("{path} is no text")))?;
            files.push(CheckFile {
                path: path.clone(),
                content,
            });
        }
        Ok(Loaded { manifest, files })
    }

    /// Names `batch` the last one adopted for `task`: replaced whole (a new
    /// file renamed over the old one), never written in place.
    fn set_latest(&self, task: &str, batch: &str) -> Result<(), Broken> {
        let dir = self.task_dir(task)?;
        let fresh = dir.join(format!("{LATEST}.{}", uuid::Uuid::new_v4().simple()));
        write_owned(&fresh, batch.as_bytes())?;
        std::fs::rename(&fresh, dir.join(LATEST)).map_err(io)
    }

    /// The last batch adopted for `task`, when one was (verified: its
    /// manifest loads).
    pub fn latest(&self, task: &str) -> Result<Option<String>, Broken> {
        let path = self.task_dir(task)?.join(LATEST);
        if std::fs::symlink_metadata(&path).is_err() {
            return Ok(None);
        }
        let bytes = read_owned(&path, 128)?;
        let batch = String::from_utf8(bytes)
            .map_err(|_| Broken::PrintChanged("the latest batch is no print".into()))?;
        self.load(task, &batch)?;
        Ok(Some(batch))
    }

    /// Opens the card's one round with the check author (pass 9, E3): a
    /// file of its own, created only if none stands there (`create_new`,
    /// the uniqueness of the card's id), written BEFORE the author is
    /// asked. A second opening (a second control, a restart, a report
    /// settled twice) creates nothing: it is counted
    /// ([`Store::rounds_refused`]) and said by `Err`.
    ///
    /// # Errors
    ///
    /// The round was already opened, or the store cannot be written.
    pub fn open_round(&self, task: &str, input: &str) -> Result<(), Broken> {
        let dir = self.task_dir(task)?;
        let body = serde_json::json!({"input": input, "at": chrono::Utc::now().to_rfc3339()});
        match write_owned(&dir.join(ROUND), body.to_string().as_bytes()) {
            Ok(()) => Ok(()),
            Err(_) if std::fs::symlink_metadata(dir.join(ROUND)).is_ok() => {
                self.count_round_again(task, "opened")?;
                Err(Broken::Io("the card's round was already opened".into()))
            }
            Err(broken) => Err(broken),
        }
    }

    /// Whether the card's round was opened (on disk: it holds across a
    /// restart).
    #[must_use]
    pub fn round_opened(&self, task: &str) -> bool {
        self.task_dir(task)
            .is_ok_and(|dir| std::fs::symlink_metadata(dir.join(ROUND)).is_ok())
    }

    /// Settles the card's round, once: the answer runs only on a round
    /// opened before the author was asked, and never twice.
    ///
    /// # Errors
    ///
    /// The round was never opened, or was already settled.
    pub fn settle_round(&self, task: &str) -> Result<(), Broken> {
        if !self.round_opened(task) {
            self.count_round_again(task, "never opened")?;
            return Err(Broken::Io("the card's round was never opened".into()));
        }
        let dir = self.task_dir(task)?;
        // Pass 10 (F4): a round whose author gave no answer settles only
        // once an answer came (a retry's).
        if self.round_silent(task) && !Self::exists(&dir.join(ROUND_ANSWERED)) {
            self.count_round_again(task, "unanswered")?;
            return Err(Broken::Io("the card's round has no answer yet".into()));
        }
        match write_owned(&dir.join(ROUND_SETTLED), b"settled") {
            Ok(()) => Ok(()),
            Err(_) if std::fs::symlink_metadata(dir.join(ROUND_SETTLED)).is_ok() => {
                self.count_round_again(task, "settled")?;
                Err(Broken::Io("the card's round was already settled".into()))
            }
            Err(broken) => Err(broken),
        }
    }

    fn exists(path: &std::path::Path) -> bool {
        std::fs::symlink_metadata(path).is_ok()
    }

    /// Keeps that the author answered the card's round (pass 10, F4): the
    /// round is consumed.
    ///
    /// # Errors
    ///
    /// The store cannot be written.
    pub fn mark_answered(&self, task: &str) -> Result<(), Broken> {
        let dir = self.task_dir(task)?;
        match write_owned(&dir.join(ROUND_ANSWERED), b"answered") {
            Err(_) if Self::exists(&dir.join(ROUND_ANSWERED)) => Ok(()),
            other => other,
        }
    }

    /// Keeps that the author gave no answer (pass 10, F4): the round is
    /// tried, without an answer, and counted ("no answer").
    ///
    /// # Errors
    ///
    /// The store cannot be written.
    pub fn mark_silent(&self, task: &str) -> Result<(), Broken> {
        let dir = self.task_dir(task)?;
        let again = Self::exists(&dir.join(ROUND_RETRY));
        self.count_round_again(
            task,
            if again {
                "no answer again"
            } else {
                "no answer"
            },
        )?;
        match write_owned(&dir.join(ROUND_SILENT), b"silent") {
            Err(_) if Self::exists(&dir.join(ROUND_SILENT)) => Ok(()),
            other => other,
        }
    }

    /// Whether the card's round was tried and the author gave no answer
    /// (never answered since).
    #[must_use]
    pub fn round_silent(&self, task: &str) -> bool {
        self.task_dir(task).is_ok_and(|dir| {
            Self::exists(&dir.join(ROUND_SILENT)) && !Self::exists(&dir.join(ROUND_ANSWERED))
        })
    }

    /// Opens the ONE retry of a round the author did not answer (pass 10,
    /// F4): a file only one call can create, so no second retry, ever.
    ///
    /// # Errors
    ///
    /// The round was not tried without an answer, was settled, or was
    /// already retried; each is counted.
    pub fn retry_round(&self, task: &str) -> Result<(), Broken> {
        let dir = self.task_dir(task)?;
        if !self.round_silent(task) || Self::exists(&dir.join(ROUND_SETTLED)) {
            self.count_round_again(task, "retry refused")?;
            return Err(Broken::Io("the card's round has nothing to retry".into()));
        }
        match write_owned(&dir.join(ROUND_RETRY), b"retried") {
            Ok(()) => Ok(()),
            Err(_) if Self::exists(&dir.join(ROUND_RETRY)) => {
                self.count_round_again(task, "retry refused")?;
                Err(Broken::Io(
                    "the card's round was already retried once".into(),
                ))
            }
            Err(broken) => Err(broken),
        }
    }

    /// Counts one round the card did not get: a reopening, a second
    /// settling, a contestation after the round (`exec::control`).
    pub(crate) fn count_round_again(&self, task: &str, what: &str) -> Result<(), Broken> {
        let dir = self.task_dir(task)?.join(ROUND_AGAIN);
        let name = format!("{}-{what}", uuid::Uuid::new_v4().simple())
            .replace(|c: char| !c.is_ascii_alphanumeric() && c != '-', "-");
        write_owned(&dir.join(name), what.as_bytes())
    }

    /// How many rounds the card did not get, by what was refused.
    #[must_use]
    pub fn rounds_refused(&self, task: &str) -> BTreeMap<String, usize> {
        let mut out = BTreeMap::new();
        let Ok(dir) = self.task_dir(task) else {
            return out;
        };
        for entry in std::fs::read_dir(dir.join(ROUND_AGAIN))
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
        {
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some((_, what)) = name.split_once('-') {
                *out.entry(what.replace('-', " ")).or_default() += 1;
            }
        }
        out
    }

    /// Keeps a control's report.
    pub fn keep_report(&self, task: &str, report: &serde_json::Value) -> Result<PathBuf, Broken> {
        let dir = self.task_dir(task)?.join("reports");
        // In the order kept: the time, then this process's count.
        static KEPT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let name = format!(
            "{:020}-{:010}-{}.json",
            chrono::Utc::now().timestamp_micros(),
            KEPT.fetch_add(1, std::sync::atomic::Ordering::SeqCst),
            uuid::Uuid::new_v4().simple()
        );
        let path = dir.join(name);
        write_owned(&path, &serde_json::to_vec_pretty(report).map_err(io)?)?;
        Ok(path)
    }

    /// The last report kept for `task`, when there is one.
    pub fn last_report(&self, task: &str) -> Result<Option<serde_json::Value>, Broken> {
        let dir = self.task_dir(task)?.join("reports");
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return Ok(None);
        };
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".json"))
            .collect();
        names.sort();
        let Some(last) = names.last() else {
            return Ok(None);
        };
        let bytes = read_owned(&dir.join(last), 16 * 1024 * 1024)?;
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|error| Broken::Io(error.to_string()))
    }

    /// The tests of every batch of a task, by batch (for the interface).
    #[must_use]
    pub fn batches(&self, task: &str) -> BTreeMap<String, Manifest> {
        let mut out = BTreeMap::new();
        let Ok(dir) = self.task_dir(task) else {
            return out;
        };
        let Ok(entries) = std::fs::read_dir(dir.join("adopted")) else {
            return out;
        };
        for entry in entries.filter_map(Result::ok) {
            let batch = entry.file_name().to_string_lossy().into_owned();
            if let Ok(loaded) = self.load(task, &batch) {
                out.insert(batch, loaded.manifest);
            }
        }
        out
    }
}
