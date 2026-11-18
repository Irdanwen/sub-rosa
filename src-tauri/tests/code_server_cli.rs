//! `subrosa-code approvals accept` reads its answer from a terminal only
//! (lot C6.4, M2 of its audit): the real binary, with a real key in its
//! service's library, its stdout and stderr on a terminal and its stdin a
//! pipe that holds a well-formed answer. It must refuse for the stdin it
//! reads, never accept, and say why: a check moved to another descriptor
//! would read the pipe and fail for another reason, or accept.
#![cfg(all(feature = "code-cli", unix))]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Read as _;
use std::os::fd::{FromRawFd as _, OwnedFd};
use std::process::{Command, Stdio};

fn openpty() -> (OwnedFd, OwnedFd) {
    let (mut master, mut slave) = (0, 0);
    // SAFETY: openpty(3) writes two descriptors into the two integers it is
    // given and nothing else (null name, termios and winsize).
    #[allow(unsafe_code)]
    let done = unsafe {
        libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    assert_eq!(done, 0, "a pseudo-terminal");
    // SAFETY: both descriptors were just opened and are owned here alone.
    #[allow(unsafe_code)]
    unsafe {
        (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave))
    }
}

#[test]
fn a_key_is_never_accepted_from_a_pipe_even_beside_a_terminal() {
    let base = tempfile::tempdir().unwrap();
    let data = base.path().join("xyz.carpediem.subrosa-dev.code-server");
    let bin = env!("CARGO_BIN_EXE_subrosa-code");
    // The service's library, made by the service itself.
    let made = Command::new(bin)
        .args(["approvals", "keys", "--data-dir"])
        .arg(&data)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    // A phone's key, as a sealed row would have brought it.
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let pool = sqlx_sqlite::SqlitePool::connect(&format!(
            "sqlite://{}",
            data.join("notes.sqlite3").display()
        ))
        .await
        .unwrap();
        sqlx::query::query(
            "INSERT INTO code_approval_keys(id,device_id,device_name,public_key,algorithm,protection,created_at,revoked_at)
             VALUES('key-1','phone','Phone','BHtsm2DHYQ7bVIzYPVsyJHyZ7O8VdHOR5MS0vU9YfSgS0K7l6c4tKZpbYnAd8yEcUP40l0tK6JbmzyNSnI0Kzss=','p256-ecdsa-sha256','secure_enclave_biometry','2026-11-18T10:00:00Z',NULL)",
        )
        .execute(&pool)
        .await
        .unwrap();
        pool.close().await;
    });
    // stdout and stderr on a terminal, stdin a pipe holding four groups.
    let (master, slave) = openpty();
    // What it says, read from the terminal while it runs (a terminal whose
    // last writer closed may drop what it held).
    let mut master = std::fs::File::from(master);
    let reader = std::thread::spawn(move || {
        let mut said = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            match master.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(read) => said.extend_from_slice(&chunk[..read]),
            }
        }
        String::from_utf8_lossy(&said).into_owned()
    });
    let mut command = Command::new(bin);
    command
        .args(["approvals", "accept", "key-1", "--data-dir"])
        .arg(&data)
        .stdin(Stdio::piped())
        .stdout(Stdio::from(slave.try_clone().unwrap()))
        .stderr(Stdio::from(slave));
    let mut child = command.spawn().unwrap();
    // The parent's copies of the terminal's side go with the command.
    drop(command);
    {
        use std::io::Write as _;
        let mut stdin = child.stdin.take().unwrap();
        let _ = stdin.write_all(b"0000 0000 0000 0000\n");
    }
    let status = child.wait().unwrap();
    let said = reader.join().unwrap();
    assert!(!status.success(), "refused: {said}");
    assert!(
        said.contains("terminal"),
        "refused for the stdin it reads: {said}"
    );
    assert!(
        !said.contains("Fingerprint here"),
        "nothing shown, nothing read: {said}"
    );
    // Nothing accepted.
    let accepted = Command::new(bin)
        .args(["approvals", "keys", "--data-dir"])
        .arg(&data)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let listed = String::from_utf8_lossy(&accepted.stdout);
    assert!(listed.contains("\"accepted_here\":false"), "{listed}");
}
