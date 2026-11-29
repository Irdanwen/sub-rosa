//! A short-lived CLI's bounded wait (`hermes mcp login`, `hermes skills`, a
//! settings change): moved out of `hermes_bridge.rs` as is (lot X1, third
//! pass), with the stop of a held child's whole run at its deadline (B-H).

use std::process::Child;
use std::time::{Duration, Instant};

use crate::domain::types::AppError;

/// The captured outcome of a bounded CLI wait.
pub(super) struct BoundedOutput {
    pub(super) stdout: String,
    pub(super) stderr: String,
    pub(super) exit_success: bool,
    pub(super) timed_out: bool,
}

/// Waits up to `timeout` for a child with piped stdout/stderr, then captures
/// whatever it produced. On timeout the child is killed and `timed_out` is set;
/// the partial output (which usually already contains the authorization URL the
/// CLI prints first) is still returned so June can open the browser. A `held`
/// child (`process_kill::spawn_held`) has its whole run stopped first (B-H).
pub(super) fn wait_with_timeout(
    mut child: Child,
    timeout: Duration,
    held: bool,
) -> Result<BoundedOutput, AppError> {
    let deadline = Instant::now() + timeout;
    let mut timed_out = false;
    let exit_success;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                exit_success = status.success();
                break;
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    if held {
                        super::kill_process_group(child.id());
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                    timed_out = true;
                    exit_success = false;
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(error) => {
                return Err(AppError::new(
                    "hermes_mcp_oauth_login_failed",
                    format!("Could not wait for the sign-in. {error}"),
                ));
            }
        }
    }
    let mut stdout = String::new();
    let mut stderr = String::new();
    use std::io::Read as _;
    if let Some(mut out) = child.stdout.take() {
        let _ = out.read_to_string(&mut stdout);
    }
    if let Some(mut err) = child.stderr.take() {
        let _ = err.read_to_string(&mut stderr);
    }
    Ok(BoundedOutput {
        stdout,
        stderr,
        exit_success,
        timed_out,
    })
}
