//! Whether a name can be written, asked before anything is paid for it (lot
//! C8.9, finishing): a folder the app cannot write into, a volume mounted
//! read-only, an immutable flag (`uchg` on macOS, `chattr +i` on Linux). All
//! of it is read through descriptors, nothing followed, nothing made.

#[cfg(target_os = "linux")]
use std::os::fd::FromRawFd as _;
use std::os::fd::{AsRawFd as _, OwnedFd};

use super::unix::{cstring, kind_at, open_dir_at, Root};
use super::Kind;

/// Why a name cannot be written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unwritable {
    /// The folder that holds it (or the first one that exists on its way)
    /// refuses the app's writes: permissions, or a read-only volume.
    ReadOnly,
    /// The file, or the folder that holds it, carries an immutable or
    /// append-only flag.
    Locked,
}

/// Whether the entry `name` of the folder `dir` (`.` for the folder itself)
/// carries an immutable or append-only flag.
#[cfg(target_os = "macos")]
fn locked_at(dir: &OwnedFd, name: &std::ffi::CStr) -> bool {
    // UF_IMMUTABLE, UF_APPEND, SF_IMMUTABLE, SF_APPEND.
    const FLAGS: u32 = 0x2 | 0x4 | 0x2_0000 | 0x4_0000;
    // SAFETY: fstatat into a zeroed stat buffer we own, not following a link.
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: as above, on a descriptor we own and a NUL-terminated name.
    let read = unsafe {
        libc::fstatat(
            dir.as_raw_fd(),
            name.as_ptr(),
            &mut stat,
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    read == 0 && stat.st_flags & FLAGS != 0
}

#[cfg(target_os = "linux")]
fn locked_at(dir: &OwnedFd, name: &std::ffi::CStr) -> bool {
    // FS_IMMUTABLE_FL and FS_APPEND_FL.
    const FLAGS: libc::c_long = 0x10 | 0x20;
    // SAFETY: openat of a name under a descriptor we own, never through a
    // link, never blocking on a pipe.
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return false;
    }
    // SAFETY: fd is a fresh descriptor nobody else owns.
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let mut flags: libc::c_long = 0;
    // SAFETY: FS_IOC_GETFLAGS writes the flags into a long we own; a file
    // system without them answers an error, read as "not locked".
    let read = unsafe { libc::ioctl(fd.as_raw_fd(), libc::FS_IOC_GETFLAGS, &mut flags) };
    read == 0 && flags & FLAGS != 0
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn locked_at(_dir: &OwnedFd, _name: &std::ffi::CStr) -> bool {
    false
}

/// Whether the folder `dir` refuses the app's writes, or is locked.
fn folder_unwritable(dir: &OwnedFd) -> Option<Unwritable> {
    // The flag first: the system refuses a locked folder's writes too, and
    // the person is told the cause, not just that it is refused.
    if locked_at(dir, c".") {
        return Some(Unwritable::Locked);
    }
    // SAFETY: faccessat of the folder itself, on a descriptor we own.
    let access =
        unsafe { libc::faccessat(dir.as_raw_fd(), c".".as_ptr(), libc::W_OK | libc::X_OK, 0) };
    (access != 0).then_some(Unwritable::ReadOnly)
}

impl Root {
    /// Why a write at `name` would be refused by the system, when it would:
    /// the folder that holds it (or, when the way is not made yet, the
    /// first folder of the way that exists) cannot be written, or it, or
    /// the file in place, is locked. A file that is read-only but sits in a
    /// folder that can be written is not refused: it is replaced by a
    /// rename. `None` when nothing says it cannot be written (a link or a
    /// file on the way is [`Root::kind`]'s to say).
    pub fn unwritable(&self, name: &str) -> Option<Unwritable> {
        let parts = super::components(name)?;
        let (last, folders) = parts.split_last()?;
        let mut current = self.fd.try_clone().ok()?;
        for part in folders {
            let part = cstring(part).ok()?;
            match open_dir_at(&current, &part) {
                Ok(next) => current = next,
                Err(error) if error.raw_os_error() == Some(libc::ENOENT) => {
                    return folder_unwritable(&current);
                }
                Err(_) => return None,
            }
        }
        if let Some(why) = folder_unwritable(&current) {
            return Some(why);
        }
        let last = cstring(last).ok()?;
        (matches!(kind_at(&current, &last), Ok(Kind::File)) && locked_at(&current, &last))
            .then_some(Unwritable::Locked)
    }
}
