//! `subrosa-code`: a code run without a window (ADR-0123, docs/code-cli.md).
//!
//! The binary (`src/bin/subrosa-code.rs`) only calls [`main`]; everything is
//! here so it is compiled, linted and tested with the app. It starts what the
//! app starts (the `june` backend, the provider proxy, Hermes under its
//! Seatbelt profile), drives one turn through the gateway, and writes every
//! code event as one JSON line on stdout. Diagnostics go to stderr.

pub mod args;
pub mod budget;
mod engine_run;
pub mod gateway;
mod run;
pub mod sink;
pub mod state;
mod timeline;

use std::io::Write as _;

use crate::redacted::Redacted;

pub use run::default_data_dir;

/// Runs the command line `args` (without the program name) and returns the
/// process exit code: 0 completed, 1 failed, 2 usage, 3 budget reached,
/// 130 interrupted.
pub fn main_with_args(args: Vec<String>) -> i32 {
    // The engine run's watch (lot C4.3): not a command a person types.
    if args.first().map(String::as_str) == Some(engine_run::WATCH_COMMAND) {
        return engine_run::watch_main(&args[1..]);
    }
    crate::code::confined::raise_open_file_limit();
    // Linux has no keychain the CLI can count on (lot C6.4): every secret is
    // refused until the store of the data folder opens, never kept in
    // `keyring`'s forgetful mock.
    #[cfg(target_os = "linux")]
    crate::code::server::secret_file::refuse_all();
    match args::parse(args) {
        Ok(args::Invocation::Engines(data_dir)) => {
            // One JSON line per engine (lot C4.5): what is installed, Hermes
            // the default; the choice is `run --engine`, per run.
            let data_dir = data_dir.or_else(default_data_dir);
            let mut out = std::io::stdout().lock();
            for found in crate::code::acp::engines::detect(
                |name| std::env::var_os(name),
                data_dir.as_deref(),
            ) {
                if let Ok(line) = serde_json::to_string(&found) {
                    let _ = writeln!(out, "{line}");
                }
            }
            run::EXIT_COMPLETED
        }
        Ok(args::Invocation::Server(command)) => {
            // A service keeps its own secrets in its own folder on every
            // Unix (lot C6.4): on a Mac where the app runs too, the
            // keychain slots of one account would be shared, and a server's
            // session or key written over the app's.
            #[cfg(unix)]
            open_secret_store(server_data_dir(&command).as_deref());
            crate::code::server::main(command)
        }
        Ok(args::Invocation::ServerHelp) => {
            let _ = std::io::stdout()
                .lock()
                .write_all(crate::code::server::USAGE.as_bytes());
            run::EXIT_COMPLETED
        }
        Ok(args::Invocation::Help) => {
            let _ = std::io::stdout().lock().write_all(args::USAGE.as_bytes());
            run::EXIT_COMPLETED
        }
        Ok(args::Invocation::Version) => {
            let _ = writeln!(
                std::io::stdout().lock(),
                "subrosa-code {} (event schema {})",
                env!("CARGO_PKG_VERSION"),
                crate::code::event::CODE_EVENT_SCHEMA_VERSION
            );
            run::EXIT_COMPLETED
        }
        Err(message) => {
            eprintln!("{message}");
            run::EXIT_USAGE
        }
        Ok(args::Invocation::Steps(timeline_args)) => run_timeline(&timeline_args, |args, dir| {
            Box::pin(timeline::list(args, dir))
        }),
        Ok(args::Invocation::Rewind(timeline_args)) => run_timeline(&timeline_args, |args, dir| {
            Box::pin(timeline::rewind(args, dir))
        }),
        Ok(args::Invocation::Kept(timeline_args)) => run_timeline(&timeline_args, |args, dir| {
            Box::pin(timeline::kept(args, dir))
        }),
        Ok(args::Invocation::RestoreKept(timeline_args)) => {
            run_timeline(&timeline_args, |args, dir| {
                Box::pin(timeline::restore_kept(args, dir))
            })
        }
        Ok(args::Invocation::ConfirmGit(timeline_args)) => {
            run_timeline(&timeline_args, |args, dir| {
                Box::pin(timeline::confirm_git(args, dir))
            })
        }
        Ok(args::Invocation::DiscardGit(timeline_args)) => {
            run_timeline(&timeline_args, |args, dir| {
                Box::pin(timeline::discard_git(args, dir))
            })
        }
        Ok(args::Invocation::SetAsideDiscard(timeline_args)) => {
            run_timeline(&timeline_args, |args, dir| {
                Box::pin(timeline::set_aside_discard(args, dir))
            })
        }
        Ok(args::Invocation::SetAsideJournal(timeline_args)) => {
            run_timeline(&timeline_args, |args, dir| {
                Box::pin(timeline::set_aside_journal(args, dir))
            })
        }
        Ok(args::Invocation::Run(run_args)) => {
            // Before the async runtime starts any thread (see `take_env_key`).
            let env_key = run::take_env_key();
            #[cfg(target_os = "linux")]
            open_secret_store(
                run_args
                    .data_dir
                    .clone()
                    .or_else(default_data_dir)
                    .as_deref(),
            );
            let runtime = match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    eprintln!("The async runtime could not start: {error}");
                    return run::EXIT_FAILED;
                }
            };
            runtime.block_on(run::run(run_args, env_key))
        }
    }
}

type TimelineFuture<'a> =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + 'a>>;

/// Runs `steps` or `rewind` on a small runtime of its own.
fn run_timeline(
    args: &args::TimelineArgs,
    work: for<'a> fn(&'a args::TimelineArgs, &'a std::path::Path) -> TimelineFuture<'a>,
) -> i32 {
    let Some(data_dir) = args.data_dir.clone().or_else(default_data_dir) else {
        eprintln!("The app's data folder cannot be found here; pass --data-dir.");
        return run::EXIT_USAGE;
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("The async runtime could not start: {error}");
            return run::EXIT_FAILED;
        }
    };
    match runtime.block_on(work(args, &data_dir)) {
        Ok(()) => run::EXIT_COMPLETED,
        Err(message) => {
            eprintln!("{message}");
            run::EXIT_FAILED
        }
    }
}

/// A run of the service (lot C6.4): `run`, in this process, its event
/// lines wherever [`sink`] sends them.
pub(crate) async fn run_job(args: args::RunArgs, key: Option<Redacted<String>>) -> i32 {
    run::run(args, key).await
}

/// What to do, read as `run` reads it (a file, stdin or the text).
pub(crate) fn read_prompt_of(source: &args::PromptSource) -> Result<String, String> {
    run::read_prompt(source)
}

/// The app's configuration folder, as `run` finds it.
pub(crate) fn default_config_dir_of() -> Option<std::path::PathBuf> {
    run::default_config_dir()
}

/// Ctrl-C, SIGTERM and SIGHUP, counted (`run`'s own listener).
pub(crate) fn stop_signals() -> tokio::sync::watch::Receiver<u32> {
    run::listen_for_stops()
}

/// The data folder a service command works on.
#[cfg(unix)]
fn server_data_dir(command: &crate::code::server::Command) -> Option<std::path::PathBuf> {
    use crate::code::server::Command;
    match command {
        Command::Serve { data_dir, .. }
        | Command::Submit { data_dir, .. }
        | Command::Jobs { data_dir }
        | Command::Account { data_dir, .. }
        | Command::Approvals { data_dir, .. } => data_dir.clone().or_else(default_data_dir),
    }
}

/// Opens the owner-only secret store of `data_dir` (a service on any Unix,
/// a run on Linux). On Linux it is left closed (every secret refused) when
/// it cannot open; on a Mac a service then refuses to start, rather than
/// fall back to the keychain the app shares.
#[cfg(unix)]
fn open_secret_store(data_dir: Option<&std::path::Path>) {
    let Some(data_dir) = data_dir else { return };
    if let Err(message) = std::fs::create_dir_all(data_dir)
        .map_err(|error| error.to_string())
        .and_then(|()| crate::code::server::secret_file::install(data_dir))
    {
        eprintln!("No secret can be read or kept here: {message}.");
        #[cfg(not(target_os = "linux"))]
        crate::code::server::secret_file::refuse_all();
    }
}

/// The process entry point.
pub fn main() -> i32 {
    main_with_args(std::env::args().skip(1).collect())
}
