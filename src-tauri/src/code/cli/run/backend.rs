//! The backend a run starts for itself.

use super::*;

/// Starts this build's `june` backend on a free port, hands it its secrets on
/// stdin, waits for `/livez`, and points this process's client at it.
pub(in crate::code::cli) async fn start_backend(
    data_dir: &Path,
    base_url: &str,
    key: &str,
) -> Result<Child, String> {
    start_backend_for(data_dir, base_url, key, true)
        .await
        .map(|(child, _)| child)
}

/// [`start_backend`], published as the process's backend (`publish`, the
/// command line's) or kept for the run's own proxy (a team's turn in the
/// app, lot C7.6 pass 2), which is then returned.
pub(in crate::code::cli) async fn start_backend_for(
    data_dir: &Path,
    base_url: &str,
    key: &str,
    publish: bool,
) -> Result<(Child, Option<local_session::LocalSession>), String> {
    let port = sidecar::free_port().map_err(|error| format!("No free local port: {error}"))?;
    let token = local_session::new_bearer_token();
    let mut command = sidecar::backend_program(resource_dir());
    if let Some(bin) = std::env::var_os(BACKEND_BIN_ENV).filter(|bin| !bin.is_empty()) {
        let cwd = command.get_current_dir().map(Path::to_path_buf);
        command = Command::new(bin);
        command.arg("serve");
        // Only a folder that is there: a debug build's names the source
        // tree it was built from, which another machine does not have
        // (the run then failed with ENOENT, lot C6.4's machine trial).
        if let Some(cwd) = cwd.filter(|cwd| cwd.is_dir()) {
            command.current_dir(cwd);
        }
    }
    // Nothing credential-shaped from this process's environment: the key
    // travels on the backend's stdin only, as the app's sidecar does.
    crate::child_env::scrub(&mut command);
    // The code rules are told which endpoint the process's backend is on
    // only when this one is the process's (the command line's): a backend
    // started for one turn in the app is not, and the app's own is left as it
    // is.
    if publish {
        sidecar::configure_backend(&mut command, port, base_url);
    } else {
        sidecar::configure_backend_env(&mut command, port, base_url);
    }
    // Its own process group: a Ctrl-C in the terminal reaches this process,
    // which stops the turn and then the backend, instead of killing the
    // backend under a turn that is still closing.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0);
    }
    let log_path = data_dir.join(headless::CODE_CLI_DIR).join("june-api.log");
    let _ = std::fs::create_dir_all(data_dir.join(headless::CODE_CLI_DIR));
    // Never stdout: it carries the run's events.
    match crate::app_paths::open_capped_log(&log_path, 4 * 1024 * 1024)
        .and_then(|out| out.try_clone().map(|err| (out, err)))
    {
        Ok((out, err)) => {
            command.stdout(Stdio::from(out)).stderr(Stdio::from(err));
        }
        Err(_) => {
            command.stdout(Stdio::null()).stderr(Stdio::null());
        }
    }
    let mut child = sidecar::spawn_with_secrets(command, &token, key)
        .map_err(|error| format!("The local backend could not start: {error}"))?;
    let started = Instant::now();
    loop {
        if sidecar::probe(port).await {
            break;
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!(
                "The local backend stopped ({status}); see {}.",
                log_path.display()
            ));
        }
        if started.elapsed() > sidecar::HEALTH_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "The local backend did not answer in time; see {}.",
                log_path.display()
            ));
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let session = local_session::LocalSession {
        api_url: format!("http://127.0.0.1:{port}"),
        bearer_token: crate::redacted::Redacted::new(token),
        user_id: sidecar::LOCAL_USER_ID.to_string(),
    };
    if publish {
        local_session::publish(session);
        Ok((child, None))
    } else {
        // Never published: only the run's own proxy sends to it.
        Ok((child, Some(session)))
    }
}

/// Where a release build's `config.toml` sits next to the executable.
fn resource_dir() -> Option<PathBuf> {
    if cfg!(debug_assertions) {
        return None;
    }
    let exe_dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let bundle_resources = exe_dir.parent().map(|contents| contents.join("Resources"));
    match bundle_resources {
        Some(resources) if resources.join("config.toml").exists() => Some(resources),
        _ => Some(exe_dir),
    }
}
