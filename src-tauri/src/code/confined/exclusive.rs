//! Writing a file by descriptors (lot C8.9, third pass): the writer that
//! replaces, the writer that never replaces, and the count of a file's names.

use std::fs::File;
use std::io::Write as _;
use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};

use super::unix::{file_mode_at, last_error, Root};
use super::{Mode, Refusal};

impl Root {
    /// Puts `bytes` at `name`, replacing whatever entry is there that is
    /// not a folder (a link is replaced, not followed), with the mode
    /// `mode` resolves from the file in place.
    pub fn write_file(&self, name: &str, bytes: &[u8], mode: Mode) -> Result<(), Refusal> {
        self.write_with(name, bytes, mode, false)
    }

    /// Puts `bytes` at `name` only where nothing is: the file is made
    /// beside its name and moved there with a rename that never
    /// replaces (`RENAME_EXCL` on macOS and iOS, `RENAME_NOREPLACE` on
    /// Linux), so an entry that appears between the caller's last look
    /// and the move is never written over. It comes back as an
    /// [`Refusal::Io`] of kind `AlreadyExists`. Where the volume has no
    /// such rename, the name is seen free and a plain rename follows
    /// (a window of microseconds, as before).
    pub fn write_new_file(&self, name: &str, bytes: &[u8], mode: Mode) -> Result<(), Refusal> {
        self.write_with(name, bytes, mode, true)
    }

    /// How many names the entry at `name` has on disk (hard links
    /// included), not followed: `Some(1)` for a file of its own,
    /// `None` when nothing is there.
    pub fn link_count(&self, name: &str) -> Option<u64> {
        let walked = self.walk_unfenced(name, false).ok()??;
        // SAFETY: fstatat into a zeroed stat buffer we own, not
        // following a link.
        let mut stat: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: as above.
        let result = unsafe {
            libc::fstatat(
                walked.parent.as_raw_fd(),
                walked.last.as_ptr(),
                &mut stat,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        // `st_nlink` is a `u16` on macOS and a `u64` on Linux: the
        // conversion widens on one and is an identity on the other.
        #[allow(clippy::useless_conversion)]
        let links = u64::from(stat.st_nlink);
        (result == 0).then_some(links)
    }

    fn write_with(
        &self,
        name: &str,
        bytes: &[u8],
        mode: Mode,
        exclusive: bool,
    ) -> Result<(), Refusal> {
        self.put(name, exclusive, |parent, last, temporary| {
            let current = file_mode_at(parent, last);
            let target = mode.resolve(current);
            // Created at its final mode before a byte is written (a
            // `.env` at 0600 is never readable by others, even for an
            // instant); a new file's mode is left to the umask.
            let create = target.unwrap_or_else(|| mode.create());
            // SAFETY: openat creating a new file under a name nobody
            // else has (O_EXCL), never through a link (O_NOFOLLOW); the
            // kernel applies the umask to the mode.
            let fd = unsafe {
                libc::openat(
                    parent.as_raw_fd(),
                    temporary.as_ptr(),
                    libc::O_WRONLY
                        | libc::O_CREAT
                        | libc::O_EXCL
                        | libc::O_NOFOLLOW
                        | libc::O_CLOEXEC,
                    libc::c_uint::from(u16::try_from(create).unwrap_or(0o600)),
                )
            };
            if fd < 0 {
                return Err(last_error());
            }
            // SAFETY: fd is a fresh descriptor nobody else owns.
            let mut file = File::from(unsafe { OwnedFd::from_raw_fd(fd) });
            // The umask may have taken bits the file had: put them back
            // before writing.
            if let Some(exact) = target {
                let exact = libc::mode_t::try_from(exact).unwrap_or(0o644);
                // SAFETY: fchmod on the descriptor of the file just made.
                if unsafe { libc::fchmod(file.as_raw_fd(), exact) } != 0 {
                    return Err(last_error());
                }
            }
            file.write_all(bytes)?;
            Ok(())
        })
    }
}
