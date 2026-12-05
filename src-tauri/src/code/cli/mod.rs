//! `subrosa-code`: a code run without a window (ADR-0123, docs/code-cli.md).
//!
//! The binary (`src/bin/subrosa-code.rs`) only calls [`main`]; everything is
//! here so it is compiled, linted and tested with the app. It starts what the
//! app starts (the `june` backend, the provider proxy, Hermes under its
//! Seatbelt profile), drives one turn through the gateway, and writes every
//! code event as one JSON line on stdout. Diagnostics go to stderr.

mod acp_engine;
pub mod args;
pub mod budget;
mod engine_run;
pub(crate) use engine_run::{INSTRUCTION_FILES, MAX_INSTRUCTIONS};
pub mod gateway;
pub mod gesture;
mod provenance;
mod run;
pub mod sink;
pub mod state;
mod timeline;

use std::io::Write as _;

use crate::redacted::Redacted;

pub use run::default_data_dir;
pub(crate) use run::{
    run_in_app, AppHost, TeamSeat, EXIT_COMPLETED, EXIT_FAILED, EXIT_USAGE, PLAN_PREFIX,
};

/// Runs the command line `args` (without the program name) and returns the
/// process exit code: 0 completed, 1 failed, 2 usage, 3 budget reached,
/// 130 interrupted.
pub fn main_with_args(args: Vec<String>) -> i32 {
    // Every process of this binary knows only its own runs: its jail's
    // sweeps take their own run's orphans alone, never an editor
    // session's or another run's (lot C8.7, third pass, H1).
    crate::hermes_bridge::headless::take_only_own_runs();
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
        // The service resolves its own folder (never the app's) and opens
        // its own secret store there before anything else (lot C6.4).
        #[cfg(unix)]
        Ok(args::Invocation::Server(command)) => crate::code::server::main(command),
        #[cfg(unix)]
        Ok(args::Invocation::ServerHelp) => {
            let _ = std::io::stdout()
                .lock()
                .write_all(crate::code::server::USAGE.as_bytes());
            run::EXIT_COMPLETED
        }
        Ok(args::Invocation::Provenance(provenance_args)) => provenance::main(&provenance_args),
        Ok(args::Invocation::Bundle(bundle_args)) => crate::code::bundle::cli::main(bundle_args),
        // Before the async runtime starts any thread (see `take_env_key`).
        Ok(args::Invocation::Wiki(wiki_args)) => {
            crate::code::wiki::cli::main(wiki_args, run::take_env_key())
        }
        Ok(args::Invocation::Acp(acp_args)) => acp_engine::serve_main(&acp_args),
        Ok(args::Invocation::AcpSession(session_args)) => acp_engine::session_main(session_args),
        Ok(args::Invocation::Trust(trust_args)) => acp_engine::trust_main(&trust_args),
        Ok(args::Invocation::Help) => {
            let _ = std::io::stdout().lock().write_all(args::USAGE.as_bytes());
            let _ = writeln!(std::io::stdout().lock(), "\n{}", args::auto_limits());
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
            let code = runtime.block_on(run::run(run_args, env_key));
            shut(runtime);
            code
        }
    }
}

/// How long the CLI waits, once its work is done, for the blocking tasks
/// still running (a keychain prompt no one answers among them) before the
/// process ends anyway (lot C8.2, second pass, B1).
pub(crate) const SHUTDOWN_PATIENCE: std::time::Duration = std::time::Duration::from_secs(2);

/// Ends `runtime` without waiting past [`SHUTDOWN_PATIENCE`] for its
/// blocking tasks: dropping a runtime waits for them all, so a task stuck
/// on the keychain would hold the CLI's exit forever.
pub(crate) fn shut(runtime: tokio::runtime::Runtime) {
    runtime.shutdown_timeout(SHUTDOWN_PATIENCE);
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
    let done = runtime.block_on(work(args, &data_dir));
    shut(runtime);
    match done {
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

/// The key from the environment, taken out of it (`run`'s own reading),
/// for a bundle's resumption (lot C8.8).
pub(crate) fn take_env_key() -> Option<Redacted<String>> {
    run::take_env_key()
}

/// The run's key and base: the environment's key, else the app's.
pub(crate) fn resolve_key(env_key: Option<Redacted<String>>) -> Option<(String, Redacted<String>)> {
    run::resolve_key(env_key)
}

/// Reads the person's settings in `config_dir` as a run reads them (their
/// base URL, the protected-mode switches).
pub(crate) fn load_settings(config_dir: &std::path::Path) {
    run::load_settings(config_dir);
}

/// The folder of the app's settings, as a run finds it.
pub(crate) fn config_dir_of(data_dir: &std::path::Path) -> std::path::PathBuf {
    run::config_dir_of(data_dir)
}

/// What to do, read as `run` reads it (a file, stdin or the text).
pub(crate) fn read_prompt_of(source: &args::PromptSource) -> Result<String, String> {
    run::read_prompt(source)
}

/// Where Tauri keeps app data on this platform (`data_dir()`).
pub(crate) fn data_base() -> Option<std::path::PathBuf> {
    run::platform_data_base_of()
}

/// Makes `dir` the configuration folder of this process's runs (a service:
/// its own folder, never the app's, lot C6.4).
pub(crate) fn use_config_dir(dir: &std::path::Path) {
    run::use_config_dir(dir);
}

/// Ctrl-C, SIGTERM and SIGHUP, counted (`run`'s own listener).
pub(crate) fn stop_signals() -> tokio::sync::watch::Receiver<u32> {
    run::listen_for_stops()
}

/// Opens the owner-only secret store of `data_dir` (a run on Linux; a
/// service opens its own in `server::main`). Left closed (every secret
/// refused) when it cannot open.
#[cfg(target_os = "linux")]
fn open_secret_store(data_dir: Option<&std::path::Path>) {
    let Some(data_dir) = data_dir else { return };
    if let Err(message) = std::fs::create_dir_all(data_dir)
        .map_err(|error| error.to_string())
        .and_then(|()| crate::code::server::secret_file::install(data_dir))
    {
        eprintln!("No secret can be read or kept here: {message}.");
    }
}

/// The process entry point.
pub fn main() -> i32 {
    main_with_args(std::env::args().skip(1).collect())
}
