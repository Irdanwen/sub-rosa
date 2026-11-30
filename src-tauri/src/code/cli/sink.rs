//! Where a run's event lines go: stdout for `subrosa-code run`, the job's
//! own owner-only file for a run of `subrosa-code serve` (lot C6.4), which
//! has no terminal to write to.

use std::io::Write;
use std::sync::Mutex;

static SINK: Mutex<Option<std::fs::File>> = Mutex::new(None);

fn lock() -> std::sync::MutexGuard<'static, Option<std::fs::File>> {
    SINK.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Sends the event lines of this process to `file` until [`reset`].
pub fn redirect(file: std::fs::File) {
    *lock() = Some(file);
}

/// Back to stdout.
pub fn reset() {
    *lock() = None;
}

/// The writer the emitters hold: each write goes where the sink says now.
#[derive(Clone, Copy, Debug, Default)]
pub struct Out;

impl Write for Out {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        match lock().as_mut() {
            Some(file) => file.write(bytes),
            None => std::io::stdout().lock().write(bytes),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match lock().as_mut() {
            Some(file) => file.flush(),
            None => std::io::stdout().lock().flush(),
        }
    }
}
