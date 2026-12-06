//! The code CLI as a service on a machine of the person's (lot C6.4,
//! ADR-0130 addendum of 2026-11-18, docs/runbooks/code-server.md).
//!
//! `subrosa-code serve` runs on the person's Mac, NUC or VPS without a
//! window and **without any inbound connection**: it listens on nothing
//! (a run's own servers, as under `subrosa-code run`, are on the loopback
//! only), and it speaks to two services, each named before it starts: the
//! account service the library is bound to (outbound HTTPS, the sealed
//! journal of ADR-0049) and Carpe Diem (through the run's own backend).
//! The phone follows a run by its mirror (C6.1) and answers its approvals
//! (C6.2) through the same sealed rows; nothing reaches this machine but
//! what its own driver fetched.
//!
//! One process holds the three parts that must share memory, as the app
//! does: the account's driver (`account::headless`), the approvals desk
//! (`code::approvals::desk`, installed here: the plugin's wait is woken by
//! the very pass that judged the decision) and the runs, one at a time,
//! from the queue (`jobs`). A run is `subrosa-code run` in this process,
//! its event lines in the job's own file.
//!
//! Why `serve` and not a daemon flag of `run`: the work is not one run
//! but a machine that takes runs (a queue, a driver, a desk) for as long as
//! the person keeps it; `serve` names what an operator's unit file
//! starts, and `submit`, what a person types on that machine.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::redacted::Redacted;

mod accept;
pub mod jobs;
#[cfg(unix)]
pub mod secret_file;

/// The credential a systemd unit hands the service (`LoadCredential=` or
/// `LoadCredentialEncrypted=carpe-diem-key:…`): read from
/// `$CREDENTIALS_DIRECTORY`, never from an argument or the environment.
pub const KEY_CREDENTIAL: &str = "carpe-diem-key";
/// How often the queue is looked at when nothing woke the service (a local
/// folder read, never a request).
const QUEUE_TICK: Duration = Duration::from_secs(2);

/// A command of the service, parsed (`cli::args` hands these here).
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Serve {
        data_dir: Option<PathBuf>,
        /// The person accepted runs without an OS sandbox on this machine.
        unsandboxed_runs: bool,
    },
    Submit {
        data_dir: Option<PathBuf>,
        /// The arguments of `run`, as typed (validated before queuing).
        run_args: Vec<String>,
    },
    Jobs {
        data_dir: Option<PathBuf>,
    },
    Account {
        data_dir: Option<PathBuf>,
        action: AccountAction,
    },
    Approvals {
        data_dir: Option<PathBuf>,
        action: ApprovalsAction,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum AccountAction {
    Status,
    Configure(String),
    Login(String),
    Pair,
    Enable,
    RestoreKey,
    Logout,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ApprovalsAction {
    Keys,
    Accept(String),
}

pub const USAGE: &str = "\
Usage: subrosa-code serve [--data-dir <folder>] [--unsandboxed-runs]
       subrosa-code submit <the options of run> [--data-dir <folder>]
       subrosa-code jobs [--data-dir <folder>]
       subrosa-code account status|pair|enable|restore-key|logout
                            [--data-dir <folder>]
       subrosa-code account configure <https://server> [--data-dir <folder>]
       subrosa-code account login [--name <device name>] [--data-dir <folder>]
       subrosa-code approvals keys [--data-dir <folder>]
       subrosa-code approvals accept <key id> [--data-dir <folder>]

serve runs this machine as a server of Sub Rosa's code runs
(docs/runbooks/code-server.md): it listens on nothing, speaks only to your
account service and to Carpe Diem, runs what submit queued one run at a
time, and lets your phone follow each run and answer its approvals. On a
machine without an OS sandbox (Linux, Windows) it runs nothing unless
started with --unsandboxed-runs: the agent then has this user's rights,
the account's secrets on this machine included.
";

/// Parses the words after `serve`, `submit`, `jobs`, `account` or
/// `approvals` (`command`).
pub fn parse<I: Iterator<Item = String>>(command: &str, args: I) -> Result<Command, String> {
    let mut data_dir = None;
    let mut unsandboxed_runs = false;
    let mut name = None;
    let mut words = Vec::new();
    let mut args = args.peekable();
    if command == "submit" {
        // Everything but --data-dir is run's; run's own parser checks it.
        let mut run_args = Vec::new();
        while let Some(arg) = args.next() {
            if arg == "--data-dir" {
                let folder = args.next().ok_or("`--data-dir` takes a folder.")?;
                run_args.push(arg);
                run_args.push(folder.clone());
                data_dir = Some(PathBuf::from(folder));
            } else {
                run_args.push(arg);
            }
        }
        return Ok(Command::Submit { data_dir, run_args });
    }
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--data-dir" if data_dir.is_none() => {
                data_dir = Some(PathBuf::from(
                    args.next().ok_or("`--data-dir` takes a folder.")?,
                ));
            }
            "--unsandboxed-runs" if command == "serve" => unsandboxed_runs = true,
            "--name" if command == "account" && name.is_none() => {
                name = Some(args.next().ok_or("`--name` takes a device name.")?);
            }
            other if !other.starts_with("--") => words.push(arg),
            other => {
                return Err(format!(
                    "Unknown option `{other}`. Try `subrosa-code serve --help`."
                ))
            }
        }
    }
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    match (command, words.as_slice()) {
        ("serve", []) => Ok(Command::Serve {
            data_dir,
            unsandboxed_runs,
        }),
        ("jobs", []) => Ok(Command::Jobs { data_dir }),
        ("account", action) => {
            let action = match action {
                ["status"] => AccountAction::Status,
                ["configure", server] => AccountAction::Configure((*server).to_string()),
                ["login"] => AccountAction::Login(name.clone().unwrap_or_else(default_name)),
                ["pair"] => AccountAction::Pair,
                ["enable"] => AccountAction::Enable,
                ["restore-key"] => AccountAction::RestoreKey,
                ["logout"] => AccountAction::Logout,
                _ => return Err("`account` takes status, configure <server>, login, pair, enable, restore-key or logout.".into()),
            };
            if name.is_some() && !matches!(action, AccountAction::Login(_)) {
                return Err("`--name` goes with `account login` only.".into());
            }
            Ok(Command::Account { data_dir, action })
        }
        ("approvals", ["keys"]) => Ok(Command::Approvals {
            data_dir,
            action: ApprovalsAction::Keys,
        }),
        ("approvals", ["accept", key]) => Ok(Command::Approvals {
            data_dir,
            action: ApprovalsAction::Accept((*key).to_string()),
        }),
        ("approvals", _) => Err("`approvals` takes keys, or accept <key id>.".into()),
        _ => Err(format!(
            "`{command}` takes no such words. Try `subrosa-code serve --help`."
        )),
    }
}

/// One line on stdout (what a script reads: JSON lines, the pairing code).
fn out(line: &str) {
    use std::io::Write as _;
    let _ = writeln!(std::io::stdout().lock(), "{line}");
}

fn default_name() -> String {
    let host = std::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty() && h.len() <= 60)
        .unwrap_or_else(|| "server".to_string());
    format!("Code server ({host})")
}

/// The process entry of a service command.
pub fn main(command: Command) -> i32 {
    // Everything a service command makes (the library, the queue, the
    // logs) is its user's alone, whatever umask the shell or the unit gave.
    // SAFETY: umask(2) sets a process attribute and touches no memory.
    #[allow(unsafe_code)]
    unsafe {
        libc::umask(0o077);
    }
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("The async runtime could not start: {error}");
            return 1;
        }
    };
    runtime.block_on(dispatch(command))
}

/// The names of the service's own folder (release and development
/// builds): a closed list. Any other folder named after the app
/// (`xyz.carpediem.subrosa…`) is the app's and refused (lot C6.4, E2 of its
/// audit).
pub const SERVICE_DIR_NAMES: &[&str] = &[
    "xyz.carpediem.subrosa.code-server",
    "xyz.carpediem.subrosa-dev.code-server",
];
/// The prefix every folder of the app's carries.
const APP_PREFIX: &str = "xyz.carpediem.subrosa";
/// The file that makes a folder the service's: written by the service when
/// it takes an empty folder, never by the app.
pub const MARK: &str = "subrosa-code-service";

/// The service's folder when none is named: its own, beside the app's.
pub fn default_service_dir() -> Option<PathBuf> {
    let name = if cfg!(debug_assertions) {
        SERVICE_DIR_NAMES[1]
    } else {
        SERVICE_DIR_NAMES[0]
    };
    crate::code::cli::data_base().map(|base| base.join(name))
}

/// Whether `dir` names the app's folder: a component named after the app
/// that is not one of the service's own names, as given or as its links
/// resolve.
fn names_the_apps(dir: &Path) -> bool {
    let named = |path: &Path| {
        path.components().any(|component| {
            let name = component.as_os_str().to_string_lossy();
            name.starts_with(APP_PREFIX) && !SERVICE_DIR_NAMES.contains(&name.as_ref())
        })
    };
    named(dir) || std::fs::canonicalize(dir).is_ok_and(|real| named(&real))
}

/// The folder a service command works on: `given`, or the service's own.
/// Never the app's: a folder named after it is refused, and so is any
/// folder that already holds something without the service's mark (a
/// library of the app's under another name). An empty or new folder is
/// made the service's (`0700`, the mark written); a marked one is taken.
pub fn service_dir(given: Option<&Path>) -> Result<PathBuf, String> {
    let dir = match given {
        Some(dir) => dir.to_path_buf(),
        None => default_service_dir()
            .ok_or("The service's data folder cannot be found here; pass --data-dir.")?,
    };
    if names_the_apps(&dir) {
        return Err(format!(
            "{} is the app's data folder: the service never uses it. Give it a folder of its own (by default {}).",
            dir.display(),
            SERVICE_DIR_NAMES[0]
        ));
    }
    let mark = dir.join(MARK);
    match std::fs::symlink_metadata(&mark) {
        Ok(meta) if meta.file_type().is_file() => return Ok(dir),
        Ok(_) => {
            return Err(
                "The service's mark is not a plain file here; the folder is refused.".into(),
            )
        }
        Err(_) => {}
    }
    let empty = match std::fs::read_dir(&dir) {
        Ok(mut entries) => entries.next().is_none(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
        Err(error) => return Err(format!("{} cannot be read: {error}", dir.display())),
    };
    if !empty {
        return Err(format!(
            "{} already holds files that are not the service's (an app's library?): the service never uses it. Give it an empty folder of its own.",
            dir.display()
        ));
    }
    jobs::owner_dir(&dir).map_err(|error| format!("{} cannot be made: {error}", dir.display()))?;
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&mark)
        .map_err(|error| format!("The service's mark cannot be written: {error}"))?;
    let _ = file
        .write_all(b"This folder belongs to subrosa-code serve (docs/runbooks/code-server.md).\n");
    Ok(dir)
}

impl Command {
    /// The folder the command names, if it names one.
    fn data_dir(&self) -> Option<&Path> {
        match self {
            Command::Serve { data_dir, .. }
            | Command::Submit { data_dir, .. }
            | Command::Jobs { data_dir }
            | Command::Account { data_dir, .. }
            | Command::Approvals { data_dir, .. } => data_dir.as_deref(),
        }
    }
}

async fn dispatch(command: Command) -> i32 {
    let dir = match service_dir(command.data_dir()) {
        Ok(dir) => dir,
        Err(message) => {
            eprintln!("{message}");
            return 2;
        }
    };
    // The service's own secret store, in its own folder (never the
    // keychain the app uses): nothing is read or kept when it cannot open.
    if let Err(message) = secret_file::install(&dir) {
        secret_file::refuse_all();
        eprintln!("No secret can be read or kept here: {message}.");
        return 1;
    }
    let outcome = match command {
        Command::Serve {
            unsandboxed_runs, ..
        } => serve(&dir, unsandboxed_runs).await,
        Command::Submit { run_args, .. } => submit(&dir, &run_args),
        Command::Jobs { .. } => {
            for job in jobs::list(&dir) {
                let line = serde_json::json!({
                    "id": job.id, "status": job.status, "created_at": job.created_at,
                    "started_at": job.started_at, "ended_at": job.ended_at,
                    "exit": job.exit, "reason": job.reason,
                    "log": jobs::log_path(&dir, &job.id),
                });
                out(&line.to_string());
            }
            Ok(())
        }
        Command::Account { action, .. } => account(&dir, action).await,
        Command::Approvals { action, .. } => match crate::code::runs::open_pool(&dir).await {
            Ok(pool) => match action {
                ApprovalsAction::Keys => accept::keys(&pool).await,
                ApprovalsAction::Accept(key) => accept::accept(&pool, &key).await,
            },
            Err(error) => Err(error.message),
        },
    };
    match outcome {
        Ok(()) => 0,
        Err(message) => {
            eprintln!("{message}");
            1
        }
    }
}

/// `submit`: checks the run's arguments as `run` would, reads the prompt
/// now, and queues the job for the service.
fn submit(data_dir: &Path, run_args: &[String]) -> Result<(), String> {
    let mut words = vec!["run".to_string()];
    words.extend(run_args.iter().cloned());
    let parsed = match crate::code::cli::args::parse(words)? {
        crate::code::cli::args::Invocation::Run(parsed) => parsed,
        _ => return Err("`submit` takes the options of `run`.".into()),
    };
    let prompt = crate::code::cli::read_prompt_of(&parsed.prompt)?;
    let job = jobs::Job {
        id: jobs::new_id(),
        created_at: chrono::Utc::now().to_rfc3339(),
        status: jobs::JobStatus::Queued,
        args: jobs::without_prompt(run_args),
        prompt,
        started_at: None,
        ended_at: None,
        exit: None,
        reason: None,
    };
    jobs::save(data_dir, &job)?;
    out(&serde_json::json!({"job": job.id, "log": jobs::log_path(data_dir, &job.id)}).to_string());
    Ok(())
}

async fn account(data_dir: &Path, action: AccountAction) -> Result<(), String> {
    use crate::account::headless;
    let pool = crate::code::runs::open_pool(data_dir)
        .await
        .map_err(|error| error.message)?;
    let message =
        |error: crate::domain::types::AppError| format!("{} ({})", error.message, error.code);
    match action {
        AccountAction::Status => {
            let status = headless::status(&pool).await.map_err(message)?;
            out(&serde_json::to_string(&status).unwrap_or_default());
        }
        AccountAction::Configure(server) => {
            let base = headless::configure(&pool, &server).await.map_err(message)?;
            eprintln!("This library now belongs to the account service at {base}.");
        }
        AccountAction::Login(name) => {
            let login = headless::login_start(&pool, &name).await.map_err(message)?;
            eprintln!(
                "Open {} on a device where you are signed in, and enter the code {}.",
                login.shown.verification_uri, login.shown.user_code
            );
            let every = Duration::from_secs(login.shown.interval_seconds.clamp(2, 30));
            let deadline = std::time::Instant::now() + Duration::from_secs(900);
            loop {
                tokio::time::sleep(every).await;
                match headless::login_exchange(&pool, &login).await {
                    Ok(()) => break,
                    Err(error) if error.code == "authorization_pending" => {}
                    Err(error) => return Err(message(error)),
                }
                if std::time::Instant::now() > deadline {
                    return Err("The sign-in was not approved in time. Start again.".into());
                }
            }
            eprintln!("Signed in. Next: `subrosa-code account pair` to open the vault here.");
        }
        AccountAction::Pair => {
            let request = headless::pairing_start(&pool).await.map_err(message)?;
            eprintln!("On a device where your vault is open, choose Add a device and enter this code (it works for five minutes):");
            // The code is the pairing's one-use secret: printed for the
            // person at this terminal only, never logged.
            out(&request.transfer_code);
            let deadline = std::time::Instant::now() + Duration::from_secs(300);
            loop {
                tokio::time::sleep(Duration::from_secs(3)).await;
                match headless::pairing_exchange(&pool, &request.request_id).await {
                    Ok(()) => break,
                    Err(error) if error.code == "pairing_pending" => {}
                    Err(error) => return Err(message(error)),
                }
                if std::time::Instant::now() > deadline {
                    return Err("The pairing expired. Start again.".into());
                }
            }
            eprintln!("The vault is open on this machine. Next: `subrosa-code account enable`.");
        }
        AccountAction::Enable => {
            headless::enable(&pool).await.map_err(message)?;
            eprintln!("Synchronisation is on for this machine's runs.");
        }
        AccountAction::RestoreKey => {
            headless::restore_key(&pool).await.map_err(message)?;
            eprintln!("Your Carpe Diem key is stored on this machine, owner only.");
        }
        AccountAction::Logout => {
            headless::logout(&pool).await.map_err(message)?;
            eprintln!("Signed out: this machine's account secrets and its key are removed.");
        }
    }
    Ok(())
}

/// The key a systemd unit handed the service, if it did: the file
/// `$CREDENTIALS_DIRECTORY/carpe-diem-key`, which only this unit sees.
fn unit_credential() -> Result<Option<Redacted<String>>, String> {
    unit_credential_from(|name| std::env::var_os(name))
}

/// [`unit_credential`] over a way to read the environment (the tests hand
/// it one, rather than write a credential into this process's own).
fn unit_credential_from(
    env: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Result<Option<Redacted<String>>, String> {
    let Some(dir) = env("CREDENTIALS_DIRECTORY") else {
        return Ok(None);
    };
    let path = Path::new(&dir).join(KEY_CREDENTIAL);
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            let key = text.trim().to_string();
            if key.is_empty() {
                return Err("The unit's carpe-diem-key credential is empty.".into());
            }
            Ok(Some(Redacted::new(key)))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!(
            "The unit's carpe-diem-key credential cannot be read: {error}"
        )),
    }
}

/// The hosts the service speaks to, named before it starts: the account
/// service the library is bound to, and Carpe Diem. Each must be an
/// `https` origin (a loopback `http` one only in a debug build, as the
/// app); anything else and the service does not start.
pub fn declared_egress(
    account_server: Option<&str>,
    carpe_diem: &str,
) -> Result<Vec<String>, String> {
    let mut hosts = Vec::new();
    for (what, url) in [
        ("account service", account_server),
        ("Carpe Diem", Some(carpe_diem)),
    ] {
        let Some(url) = url else { continue };
        let parsed = reqwest::Url::parse(url).map_err(|_| {
            format!("The {what} address is not a URL, so the service does not start.")
        })?;
        let loopback = matches!(
            parsed.host_str(),
            Some("localhost" | "127.0.0.1" | "[::1]" | "::1")
        );
        let allowed = parsed.scheme() == "https"
            || (cfg!(debug_assertions) && loopback && parsed.scheme() == "http");
        if !allowed
            || parsed.host_str().is_none()
            || !parsed.username().is_empty()
            || parsed.password().is_some()
        {
            return Err(format!(
                "The {what} address is not an https origin, so the service does not start."
            ));
        }
        let host = format!(
            "{}:{}",
            parsed.host_str().unwrap_or_default(),
            parsed.port_or_known_default().unwrap_or(443)
        );
        if !hosts.contains(&host) {
            hosts.push(host);
        }
    }
    Ok(hosts)
}

/// Why a job may not start on this machine, if it may not.
pub fn refusal(sandboxed: bool, unsandboxed_runs: bool) -> Option<&'static str> {
    (!sandboxed && !unsandboxed_runs).then_some(
        "This machine has no OS sandbox for the agent, and the service was not started with --unsandboxed-runs: the run did not start.",
    )
}

/// Holds the service's own lock: one service per data folder. Given back
/// by an unlock before its file closes (`file_lock::Locked`).
struct ServeLock {
    _file: crate::file_lock::Locked,
}

impl ServeLock {
    fn acquire(data_dir: &Path) -> Result<Self, String> {
        use std::os::unix::io::AsRawFd as _;
        let dir = jobs::serve_dir(data_dir);
        jobs::owner_dir(&dir)
            .map_err(|error| format!("The service's folder cannot be made: {error}"))?;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("serve.lock"))
            .map_err(|error| error.to_string())?;
        // SAFETY: flock(2) on a descriptor this function owns.
        #[allow(unsafe_code)]
        let locked = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0;
        if !locked {
            return Err("Another `subrosa-code serve` runs on this data folder.".into());
        }
        Ok(Self {
            _file: crate::file_lock::Locked::new(file),
        })
    }
}

/// What the service tells its journal (stderr, which a unit sends to the
/// system journal): one line each, never a secret, a prompt or a path of
/// the person's folders.
fn journal(line: &str) {
    eprintln!("subrosa-code serve: {line}");
}

async fn serve(data_dir: &Path, unsandboxed_runs: bool) -> Result<(), String> {
    let data_dir = crate::hermes_bridge::headless::checked_data_dir(data_dir, None)?;
    let _lock = ServeLock::acquire(&data_dir)?;
    let pool = crate::code::runs::open_pool(&data_dir)
        .await
        .map_err(|error| error.message)?;
    // Its runs read their configuration from the service's own folder,
    // never the app's (E2 of the lot's audit).
    crate::code::cli::use_config_dir(&data_dir);
    crate::carpe_diem::settings::load_from_config_dir(&data_dir);
    let unit_key = unit_credential()?;
    let carpe_diem = match &unit_key {
        Some(_) => crate::carpe_diem::settings::file_base_url(),
        None => crate::carpe_diem::settings::credentials()
            .map(|(base, _)| base)
            .unwrap_or_else(crate::carpe_diem::settings::file_base_url),
    };
    let server = crate::account::headless::status(&pool)
        .await
        .map_err(|error| error.message)?
        .server;
    let egress = declared_egress(server.as_deref(), &carpe_diem)?;
    journal(&format!(
        "egress declared: {} (nothing else; no port listens beyond the loopback)",
        egress.join(", ")
    ));
    let sandboxed = crate::hermes_bridge::headless::sandbox_available();
    if !sandboxed {
        journal(if unsandboxed_runs {
            "this machine has no OS sandbox: runs start WITHOUT one (--unsandboxed-runs), their rules ask, and the phone shows it"
        } else {
            "this machine has no OS sandbox: no run will start (start with --unsandboxed-runs to accept that)"
        });
    }

    // What an earlier service left: jobs and runs that were running.
    let now = chrono::Utc::now().to_rfc3339();
    for job in jobs::close_interrupted(&data_dir, &now) {
        journal(&format!(
            "{} was running when the service stopped: closed, not run again",
            job.id
        ));
    }
    close_stale_runs(&pool, &data_dir).await;
    // This process answers approvals of its runs from the phone: a record
    // an earlier process left open is closed first (C6.2's desk).
    crate::code::approvals::desk::install(pool.clone()).await;
    let (stop_sender, stop) = tokio::sync::watch::channel(false);
    let driver = tokio::spawn(crate::account::headless::drive(pool.clone(), stop.clone()));
    crate::account::poke();
    journal("ready");

    let mut stops = crate::code::cli::stop_signals();
    loop {
        if *stops.borrow() > 0 {
            break;
        }
        if let Some(job) = jobs::next_queued(&data_dir) {
            run_job(
                &data_dir,
                job,
                sandboxed,
                unsandboxed_runs,
                unit_key.clone(),
            )
            .await;
            continue;
        }
        tokio::select! {
            _ = tokio::time::sleep(QUEUE_TICK) => {}
            _ = stops.changed() => {}
        }
    }
    journal("stopping");
    let _ = stop_sender.send(true);
    let _ = tokio::time::timeout(Duration::from_secs(10), driver).await;
    Ok(())
}

/// Runs of the CLI the database says are running, while no run holds the
/// run lock: their process is gone. Closed `interrupted`, their mirror
/// with them, so the phone does not show them running forever.
async fn close_stale_runs(pool: &sqlx_sqlite::SqlitePool, data_dir: &Path) {
    let Ok(_free) = crate::code::cli::state::RunLock::acquire(data_dir) else {
        return;
    };
    use sqlx::row::Row as _;
    let stale: Vec<String> =
        sqlx::query::query("SELECT id FROM code_runs WHERE source='cli' AND status='running'")
            .fetch_all(pool)
            .await
            .unwrap_or_default()
            .iter()
            .map(|row| row.get::<String, _>("id"))
            .collect();
    for run in stale {
        if crate::code::runs::set_status(pool, &run, "interrupted", None)
            .await
            .is_ok()
        {
            let _ = crate::code::mirror::flush(pool, &run).await;
            journal(&format!(
                "{run} was left running by a process that is gone: closed interrupted"
            ));
        }
    }
}

async fn run_job(
    data_dir: &Path,
    mut job: jobs::Job,
    sandboxed: bool,
    unsandboxed_runs: bool,
    unit_key: Option<Redacted<String>>,
) {
    job.status = jobs::JobStatus::Running;
    job.started_at = Some(chrono::Utc::now().to_rfc3339());
    if let Err(message) = jobs::save(data_dir, &job) {
        journal(&format!("{}: {message}", job.id));
        return;
    }
    let finish = |job: &mut jobs::Job, status, exit: Option<i32>, reason: Option<String>| {
        job.status = status;
        job.exit = exit;
        job.reason = reason;
        job.ended_at = Some(chrono::Utc::now().to_rfc3339());
        if let Err(message) = jobs::save(data_dir, job) {
            journal(&format!("{}: {message}", job.id));
        }
    };
    if let Some(reason) = refusal(sandboxed, unsandboxed_runs) {
        journal(&format!("{} refused: no sandbox", job.id));
        finish(
            &mut job,
            jobs::JobStatus::Refused,
            None,
            Some(reason.to_string()),
        );
        return;
    }
    // The job runs on this service's folder, whatever it named.
    let mut words = vec!["run".to_string()];
    words.extend(jobs::without_prompt(&job.args));
    let mut words = strip_data_dir(words);
    words.push("--data-dir".into());
    words.push(data_dir.to_string_lossy().into_owned());
    words.push("--prompt".into());
    words.push(job.prompt.clone());
    let args = match crate::code::cli::args::parse(words) {
        Ok(crate::code::cli::args::Invocation::Run(args)) => args,
        Ok(_) | Err(_) => {
            finish(
                &mut job,
                jobs::JobStatus::Refused,
                None,
                Some("The job's arguments are not a run's.".into()),
            );
            return;
        }
    };
    let log = jobs::log_path(data_dir, &job.id);
    let file = log.parent().map(jobs::owner_dir).transpose().and_then(|_| {
        use std::os::unix::fs::OpenOptionsExt as _;
        std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&log)
    });
    let file = match file {
        Ok(file) => file,
        Err(error) => {
            finish(
                &mut job,
                jobs::JobStatus::Refused,
                None,
                Some(format!("The job's log cannot be written: {error}")),
            );
            return;
        }
    };
    journal(&format!("{} starts", job.id));
    crate::code::cli::sink::redirect(file);
    let exit = crate::code::cli::run_job(args, unit_key).await;
    crate::code::cli::sink::reset();
    journal(&format!("{} ended with {exit}", job.id));
    finish(&mut job, jobs::JobStatus::Finished, Some(exit), None);
}

/// The words of a run without any `--data-dir` (the service names its own).
fn strip_data_dir(words: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    let mut skip = false;
    for word in words {
        if skip {
            skip = false;
            continue;
        }
        if word == "--data-dir" {
            skip = true;
            continue;
        }
        if word.starts_with("--data-dir=") {
            continue;
        }
        out.push(word);
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
