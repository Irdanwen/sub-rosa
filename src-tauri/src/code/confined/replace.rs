//! Replacing an entry so that what stood there is never lost (ADR-0124,
//! the rewind's third invariant).
//!
//! What the app puts at a name is written beside it first, then exchanged
//! with the entry in place in one step (`renameatx_np(RENAME_SWAP)` on
//! macOS and iOS, `renameat2(RENAME_EXCHANGE)` on Linux): the entry that
//! stood there is then under the temporary name, whole, whatever wrote it
//! and whenever. It is read there, through the folder's descriptor, and
//! handed to the caller's `judge` (which keeps a copy of it in the store
//! when it is not already there), and only then removed, or exchanged back
//! when the judge says so. A removal moves the entry aside the same way.
//! Nothing at the name is ever overwritten in place, and nothing set aside
//! is removed before the judge has seen it.
//!
//! The limit: a process that holds the old file open and writes into it
//! after it was read here writes into an inode that is no longer at the
//! name. What it held when it was set aside is kept; what it writes later
//! is out of reach.

use super::Mode;

/// What the app puts at a name.
#[derive(Clone, Copy, Debug)]
pub enum New<'a> {
    File { bytes: &'a [u8], mode: Mode },
    Link(&'a [u8]),
    Missing,
}

/// What stood at a name, read where it was set aside.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Old {
    Missing,
    File(Vec<u8>),
    /// A file with an execute bit set: kept as git keeps it (`100755`).
    Executable(Vec<u8>),
    Link(Vec<u8>),
    Folder,
    /// A fifo, a device, a socket: never read, never removed.
    Other,
    /// Larger than what is read: never removed.
    TooLarge,
}

impl Old {
    /// Whether it may be removed once judged (its content was read whole).
    #[must_use]
    pub fn can_go(&self) -> bool {
        matches!(
            self,
            Self::Missing | Self::File(_) | Self::Executable(_) | Self::Link(_)
        )
    }

    /// The bytes of a file, whatever its mode.
    #[must_use]
    pub fn file_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::File(bytes) | Self::Executable(bytes) => Some(bytes),
            _ => None,
        }
    }
}

/// What an entry set aside held, by its print, never its bytes (M): what
/// a settle compares the entry with, read again in a stream. Its bytes are
/// in the store already (the rewind's fresh snapshot, or its judge).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Print {
    /// A file or a link: its blob id (as git names it) and its kind.
    Blob {
        sha: String,
        executable: bool,
        link: bool,
    },
    /// Anything with no bytes to print (nothing, a folder, a fifo, past
    /// what is read): itself.
    Whole(Old),
}

impl Print {
    #[must_use]
    pub fn of(old: &Old) -> Self {
        let blob = |bytes: &[u8]| {
            let mut hasher = sha1_smol::Sha1::new();
            hasher.update(format!("blob {}\0", bytes.len()).as_bytes());
            hasher.update(bytes);
            hasher.digest().to_string()
        };
        match old {
            Old::File(bytes) => Self::Blob {
                sha: blob(bytes),
                executable: false,
                link: false,
            },
            Old::Executable(bytes) => Self::Blob {
                sha: blob(bytes),
                executable: true,
                link: false,
            },
            Old::Link(target) => Self::Blob {
                sha: blob(target),
                executable: false,
                link: true,
            },
            other => Self::Whole(other.clone()),
        }
    }

    /// Whether what it prints may be removed once judged.
    #[must_use]
    pub fn can_go(&self) -> bool {
        match self {
            Self::Blob { .. } => true,
            Self::Whole(old) => old.can_go(),
        }
    }

    fn is_missing(&self) -> bool {
        matches!(self, Self::Whole(Old::Missing))
    }
}

/// What the caller decides about what stood at a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The new entry stays; what stood there may go.
    Keep,
    /// What stood there goes back in place.
    Undo,
}

#[cfg(unix)]
mod unix_replace {
    use std::ffi::CStr;
    use std::io::Read as _;
    use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};

    use super::super::unix::{
        cstring, file_mode_at, kind_at, last_error, rename_at, unlink_at, Root, Walked,
    };
    use super::super::Mode;
    use super::super::{temporary_name, Kind, Refusal};
    use super::{New, Old, Print, Replaced, Verdict};

    /// Exchanges two names of one folder in one step.
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    fn exchange(dir: &OwnedFd, a: &CStr, b: &CStr) -> std::io::Result<()> {
        // SAFETY: renameatx_np within one directory descriptor we own, on
        // NUL-terminated names.
        let done = unsafe {
            libc::renameatx_np(
                dir.as_raw_fd(),
                a.as_ptr(),
                dir.as_raw_fd(),
                b.as_ptr(),
                libc::RENAME_SWAP,
            )
        };
        if done != 0 {
            return Err(last_error());
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    fn exchange(dir: &OwnedFd, a: &CStr, b: &CStr) -> std::io::Result<()> {
        // SAFETY: renameat2 within one directory descriptor we own.
        let done = unsafe {
            libc::renameat2(
                dir.as_raw_fd(),
                a.as_ptr(),
                dir.as_raw_fd(),
                b.as_ptr(),
                libc::RENAME_EXCHANGE,
            )
        };
        if done != 0 {
            return Err(last_error());
        }
        Ok(())
    }

    /// Without an exchange in the kernel: the entry in place is moved
    /// aside first (one rename, nothing of it lost), then the new one is
    /// moved in. An entry made at the name between the two renames would
    /// be replaced: the honest limit of this fallback.
    #[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "linux")))]
    fn exchange(dir: &OwnedFd, a: &CStr, b: &CStr) -> std::io::Result<()> {
        let aside = std::ffi::CString::new(format!("{}.x", b.to_string_lossy()))
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
        rename_at(dir, b, &aside)?;
        if let Err(error) = rename_at(dir, a, b) {
            let _ = rename_at(dir, &aside, b);
            return Err(error);
        }
        rename_at(dir, &aside, a)
    }

    /// Moves `a` to `b` only when nothing is at `b`.
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    fn rename_new(dir: &OwnedFd, a: &CStr, b: &CStr) -> std::io::Result<()> {
        // SAFETY: as in `exchange`.
        let done = unsafe {
            libc::renameatx_np(
                dir.as_raw_fd(),
                a.as_ptr(),
                dir.as_raw_fd(),
                b.as_ptr(),
                libc::RENAME_EXCL,
            )
        };
        if done != 0 {
            return Err(last_error());
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    fn rename_new(dir: &OwnedFd, a: &CStr, b: &CStr) -> std::io::Result<()> {
        // SAFETY: as in `exchange`.
        let done = unsafe {
            libc::renameat2(
                dir.as_raw_fd(),
                a.as_ptr(),
                dir.as_raw_fd(),
                b.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        if done != 0 {
            return Err(last_error());
        }
        Ok(())
    }

    /// Moves `a` (in `from`) to `b` (in `to`) only when nothing is at `b`.
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    fn rename_new_between(from: &OwnedFd, a: &CStr, to: &OwnedFd, b: &CStr) -> std::io::Result<()> {
        // SAFETY: renameatx_np between two descriptors we own, with
        // NUL-terminated names; RENAME_EXCL never replaces.
        let done = unsafe {
            libc::renameatx_np(
                from.as_raw_fd(),
                a.as_ptr(),
                to.as_raw_fd(),
                b.as_ptr(),
                libc::RENAME_EXCL,
            )
        };
        if done != 0 {
            return Err(last_error());
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    fn rename_new_between(from: &OwnedFd, a: &CStr, to: &OwnedFd, b: &CStr) -> std::io::Result<()> {
        // SAFETY: renameat2 between two descriptors we own; NOREPLACE.
        let done = unsafe {
            libc::renameat2(
                from.as_raw_fd(),
                a.as_ptr(),
                to.as_raw_fd(),
                b.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        if done != 0 {
            return Err(last_error());
        }
        Ok(())
    }

    #[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "linux")))]
    fn rename_new_between(
        _from: &OwnedFd,
        _a: &CStr,
        _to: &OwnedFd,
        _b: &CStr,
    ) -> std::io::Result<()> {
        Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
    }

    /// A hard link, which never replaces, then the old name removed.
    #[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "linux")))]
    fn rename_new(dir: &OwnedFd, a: &CStr, b: &CStr) -> std::io::Result<()> {
        // SAFETY: linkat within one directory descriptor we own, the entry
        // itself linked (no follow).
        if unsafe { libc::linkat(dir.as_raw_fd(), a.as_ptr(), dir.as_raw_fd(), b.as_ptr(), 0) } != 0
        {
            return Err(last_error());
        }
        unlink_at(dir, a, false)
    }

    /// The print of what is at `name` in `dir`: a file read in a stream,
    /// never held whole (M); never followed, never waited on.
    /// What `lstat` says of `name` in `dir` that a write always changes:
    /// its device, inode, size and the time its inode changed (P1).
    fn stamp_at(dir: &OwnedFd, name: &CStr) -> Option<(u64, u64, u64, i64, i64)> {
        // SAFETY: fstatat into a zeroed buffer we own, never following.
        let mut stat: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: as above; the name is NUL-terminated.
        let result = unsafe {
            libc::fstatat(
                dir.as_raw_fd(),
                name.as_ptr(),
                &mut stat,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        #[allow(clippy::unnecessary_cast, clippy::cast_sign_loss)]
        (result == 0).then_some((
            stat.st_dev as u64,
            stat.st_ino as u64,
            stat.st_size as u64,
            stat.st_ctime as i64,
            stat.st_ctime_nsec as i64,
        ))
    }

    #[cfg(test)]
    thread_local! {
        /// Runs once, after the first block a settle's print reads (tests
        /// only: a write landing during the print).
        pub(crate) static DURING_PRINT: std::cell::RefCell<Option<Box<dyn Fn()>>> =
            const { std::cell::RefCell::new(None) };
    }

    fn print_entry(dir: &OwnedFd, name: &CStr, max: u64) -> Print {
        match kind_at(dir, name) {
            Ok(Kind::File) => {}
            _ => return Print::of(&read_entry(dir, name, max)),
        }
        // SAFETY: openat for reading on a descriptor we own, never through
        // a link, never blocking on a fifo.
        let fd = unsafe {
            libc::openat(
                dir.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
            )
        };
        if fd < 0 {
            return Print::Whole(Old::Other);
        }
        // SAFETY: fd is a fresh descriptor nobody else owns.
        let mut file = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(fd) });
        let Ok(meta) = file.metadata() else {
            return Print::Whole(Old::Other);
        };
        if meta.len() > max {
            return Print::Whole(Old::TooLarge);
        }
        let executable = {
            use std::os::unix::fs::PermissionsExt as _;
            meta.permissions().mode() & 0o111 != 0
        };
        // The bytes read, in a stream, under the length `lstat` gave: a
        // file that changed length meanwhile prints differently, and is
        // read whole then (it differs).
        let mut hasher = sha1_smol::Sha1::new();
        hasher.update(format!("blob {}\0", meta.len()).as_bytes());
        let mut buffer = vec![0u8; 64 * 1024];
        let mut read_total = 0u64;
        loop {
            match file.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => {
                    read_total += read as u64;
                    if read_total > max {
                        return Print::Whole(Old::TooLarge);
                    }
                    hasher.update(&buffer[..read]);
                    #[cfg(test)]
                    DURING_PRINT.with(|hook| {
                        if let Some(hook) = hook.borrow_mut().take() {
                            hook();
                        }
                    });
                }
                Err(_) => return Print::Whole(Old::Other),
            }
        }
        if read_total != meta.len() {
            return Print::Whole(Old::Other);
        }
        Print::Blob {
            sha: hasher.digest().to_string(),
            executable,
            link: false,
        }
    }

    /// What is at `name` in `dir`, read whole (up to `max` bytes), never
    /// followed, never waited on.
    fn read_entry(dir: &OwnedFd, name: &CStr, max: u64) -> Old {
        match kind_at(dir, name) {
            Ok(Kind::Missing) => Old::Missing,
            Ok(Kind::Folder) => Old::Folder,
            Ok(Kind::Link) => {
                let mut buffer = vec![0u8; 4096];
                // SAFETY: readlinkat into a buffer we own, of its length.
                let read = unsafe {
                    libc::readlinkat(
                        dir.as_raw_fd(),
                        name.as_ptr(),
                        buffer.as_mut_ptr().cast(),
                        buffer.len(),
                    )
                };
                match usize::try_from(read) {
                    Ok(read) => {
                        buffer.truncate(read);
                        Old::Link(buffer)
                    }
                    Err(_) => Old::Other,
                }
            }
            Ok(Kind::File) => {
                // SAFETY: openat for reading on a descriptor we own, never
                // through a link, never blocking on a fifo.
                let fd = unsafe {
                    libc::openat(
                        dir.as_raw_fd(),
                        name.as_ptr(),
                        libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
                    )
                };
                if fd < 0 {
                    return Old::Other;
                }
                // SAFETY: fd is a fresh descriptor nobody else owns.
                let file = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(fd) });
                let executable = {
                    use std::os::unix::fs::PermissionsExt as _;
                    file.metadata()
                        .is_ok_and(|meta| meta.permissions().mode() & 0o111 != 0)
                };
                let mut bytes = Vec::new();
                if file
                    .take(max.saturating_add(1))
                    .read_to_end(&mut bytes)
                    .is_err()
                {
                    return Old::Other;
                }
                if bytes.len() as u64 > max {
                    return Old::TooLarge;
                }
                if executable {
                    Old::Executable(bytes)
                } else {
                    Old::File(bytes)
                }
            }
            _ => Old::Other,
        }
    }

    /// Writes `new` (not `Missing`) at the free name `side` of `dir`.
    fn make(dir: &OwnedFd, last: &CStr, side: &CStr, new: &New<'_>) -> std::io::Result<()> {
        use std::io::Write as _;
        match new {
            New::Link(target) => {
                let target = std::ffi::CString::new(target.to_vec())
                    .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
                // SAFETY: symlinkat into a descriptor we own.
                if unsafe { libc::symlinkat(target.as_ptr(), dir.as_raw_fd(), side.as_ptr()) } != 0
                {
                    return Err(last_error());
                }
                Ok(())
            }
            New::File { bytes, mode } => {
                let target = mode.resolve(file_mode_at(dir, last));
                let create = target.unwrap_or_else(|| mode.create());
                // SAFETY: openat creating a new file (O_EXCL), never through
                // a link; the kernel applies the umask.
                let fd = unsafe {
                    libc::openat(
                        dir.as_raw_fd(),
                        side.as_ptr(),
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
                let mut file = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(fd) });
                if let Some(exact) = target {
                    let exact = libc::mode_t::try_from(exact).unwrap_or(0o644);
                    // SAFETY: fchmod on the descriptor of the file just made.
                    if unsafe { libc::fchmod(file.as_raw_fd(), exact) } != 0 {
                        return Err(last_error());
                    }
                }
                file.write_all(bytes)
            }
            New::Missing => Ok(()),
        }
    }

    fn is_errno(error: &std::io::Error, code: i32) -> bool {
        error.raw_os_error() == Some(code)
    }

    #[cfg(test)]
    thread_local! {
        /// The volume says it cannot exchange (tests only).
        pub(crate) static TEST_NO_EXCHANGE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        /// `rename_new` fails as on a volume without it (tests only).
        pub(crate) static TEST_NO_RENAME_NEW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// Puts what was set aside back at its name, only where nothing stands:
    /// `rename_new`, or, where the volume has no such rename, a plain rename
    /// once the name is seen free. An entry at the name is never replaced.
    pub(in crate::code::confined) fn put_back(
        dir: &OwnedFd,
        side: &CStr,
        last: &CStr,
    ) -> std::io::Result<()> {
        #[cfg(test)]
        let refused = TEST_NO_RENAME_NEW.with(std::cell::Cell::get);
        #[cfg(not(test))]
        let refused = false;
        let tried = if refused {
            Err(std::io::Error::from_raw_os_error(libc::ENOTSUP))
        } else {
            rename_new(dir, side, last)
        };
        match tried {
            Ok(()) => Ok(()),
            Err(error) if is_errno(&error, libc::EEXIST) => Err(error),
            Err(_) if kind_at(dir, last)? == Kind::Missing => rename_at(dir, side, last),
            Err(error) => Err(error),
        }
    }

    impl Root {
        /// Whether the folder's volume exchanges two names in one step (the
        /// rewind's second rule needs it): tried once on two temporaries.
        /// exFAT, FAT, SMB and some NFS mounts cannot.
        pub fn can_exchange(&self) -> bool {
            #[cfg(test)]
            if TEST_NO_EXCHANGE.with(std::cell::Cell::get) {
                return false;
            }
            let (Ok(a), Ok(b)) = (
                cstring(&temporary_name("probe")),
                cstring(&temporary_name("probe")),
            ) else {
                return false;
            };
            let dir = &self.fd;
            let made = |name: &CStr| {
                // SAFETY: openat creating a new empty file under a fresh name,
                // on a descriptor we own.
                let fd = unsafe {
                    libc::openat(
                        dir.as_raw_fd(),
                        name.as_ptr(),
                        libc::O_WRONLY
                            | libc::O_CREAT
                            | libc::O_EXCL
                            | libc::O_NOFOLLOW
                            | libc::O_CLOEXEC,
                        0o600 as libc::c_uint,
                    )
                };
                if fd >= 0 {
                    // SAFETY: closing the descriptor just made.
                    unsafe { libc::close(fd) };
                }
                fd >= 0
            };
            let ready = made(&a) && made(&b);
            let swapped = ready && exchange(dir, &a, &b).is_ok();
            let _ = unlink_at(dir, &a, false);
            let _ = unlink_at(dir, &b, false);
            swapped
        }

        /// Moves the entry `from` to `to`, only when `from` IS `identity`
        /// (its device and inode) and nothing stands at `to`: a folder the
        /// fence holds (a repository of the person's, renamed) put back at
        /// its name, whole, never gone into. The ways to both are checked
        /// against the fence; the entry itself is the one exception.
        pub fn move_entry(
            &self,
            from: &str,
            to: &str,
            identity: (u64, u64),
        ) -> Result<(), Refusal> {
            let Some(Walked {
                parent: from_parent,
                last: from_last,
                chain,
            }) = self.walk_unfenced(from, false)?
            else {
                return Err(Refusal::NotInside);
            };
            let on_the_way = chain
                .iter()
                .skip(1)
                .map(|(dir, _)| super::super::unix::identity_at(dir, c"."))
                .chain([super::super::unix::identity_at(&from_parent, c".")]);
            if on_the_way.flatten().any(|found| self.fenced_by(found)) {
                return Err(Refusal::RepositoryGit);
            }
            if super::super::unix::identity_at(&from_parent, &from_last) != Some(identity) {
                return Err(Refusal::NotInside);
            }
            // The way to `to` goes through no fenced folder; `to` is free.
            let Some(Walked {
                parent: to_parent,
                last: to_last,
                ..
            }) = self.walk(to, true)?
            else {
                return Err(Refusal::NotInside);
            };
            rename_new_between(&from_parent, &from_last, &to_parent, &to_last)?;
            Ok(())
        }

        /// Renames `from` to `to` within one folder (a change of case, a
        /// temporary put back at its name): the entry itself, never
        /// followed, and only where nothing stands at `to` unless the case
        /// alone differs.
        pub fn rename_within(&self, from: &str, to: &str) -> Result<(), Refusal> {
            self.rename_case(from, to)
        }

        /// Renames `from` to `to`, two spellings of one name in one folder
        /// (a change of case on a file system that ignores case): the entry
        /// itself, never followed.
        pub fn rename_case(&self, from: &str, to: &str) -> Result<(), Refusal> {
            if from.rsplit_once('/').map(|(folder, _)| folder)
                != to.rsplit_once('/').map(|(folder, _)| folder)
            {
                return Err(Refusal::NotInside);
            }
            let Some(Walked { parent, last, .. }) = self.walk(from, false)? else {
                return Err(Refusal::NotInside);
            };
            let leaf = cstring(to.rsplit('/').next().unwrap_or(to))?;
            rename_at(&parent, &last, &leaf)?;
            Ok(())
        }

        /// Puts `new` at `name` without ever losing what stood there: see
        /// the module. `judge` sees every entry this sets aside (the first
        /// time, what stood at the name); an entry it cannot read whole (a
        /// folder, a fifo, past `max`) always goes back. Nothing set aside is
        /// removed here: it is returned ([`Aside`]), to be read again and
        /// removed only by [`Aside::settle`], so a write that reached it
        /// late (a process that opened it just before the exchange) is seen
        /// too.
        pub fn replace(
            &self,
            name: &str,
            side: &str,
            new: &New<'_>,
            max: u64,
            mut judge: impl FnMut(&Old) -> Verdict,
        ) -> Result<Replaced, Refusal> {
            let removing = matches!(new, New::Missing);
            let ours = match new {
                New::File {
                    bytes,
                    mode: Mode::Executable(true),
                } => Old::Executable(bytes.to_vec()),
                New::File { bytes, .. } => Old::File(bytes.to_vec()),
                New::Link(target) => Old::Link(target.to_vec()),
                New::Missing => Old::Missing,
            };
            let Some(Walked {
                chain,
                parent,
                last,
            }) = self.walk(name, !removing)?
            else {
                return Ok(Replaced::bare(judge(&Old::Missing) == Verdict::Keep));
            };
            if kind_at(&parent, &last)? == Kind::Folder {
                return Err(Refusal::FolderInTheWay);
            }
            // The temporary name the caller chose (a rewind journals it
            // before the first exchange, so a stop midway is found again).
            if !super::super::is_temporary(side) {
                return Err(Refusal::NotInside);
            }
            let side = cstring(side)?;
            // An entry that cannot be read whole only ever goes back.
            let decide = |old: &Old, judge: &mut dyn FnMut(&Old) -> Verdict| {
                let verdict = judge(old);
                if old.can_go() {
                    verdict
                } else {
                    Verdict::Undo
                }
            };
            let aside = |parent: OwnedFd, held: Old, chain| Aside {
                identity: super::super::unix::identity_at(&parent, &side),
                name: name.to_string(),
                parent,
                side: side.clone(),
                last: last.clone(),
                held: Print::of(&held),
                ours: Print::of(&ours),
                removal: removing,
                chain,
                climb: usize::MAX,
            };
            if removing {
                match rename_at(&parent, &last, &side) {
                    Err(error) if is_errno(&error, libc::ENOENT) => {
                        return Ok(Replaced::bare(judge(&Old::Missing) == Verdict::Keep));
                    }
                    Err(error) => return Err(error.into()),
                    Ok(()) => {}
                }
                let old = read_entry(&parent, &side, max);
                if decide(&old, &mut judge) == Verdict::Keep {
                    return Ok(Replaced {
                        stands: true,
                        aside: Some(aside(parent, old, chain)),
                    });
                }
                return match put_back(&parent, &side, &last) {
                    Ok(()) => Ok(Replaced::bare(false)),
                    // Made again meanwhile (or no way back): that one
                    // stands; what was set aside was judged (and kept), and
                    // is settled later.
                    Err(_) => Ok(Replaced {
                        stands: false,
                        aside: Some(aside(parent, old, Vec::new())),
                    }),
                };
            }
            if let Err(error) = make(&parent, &last, &side, new) {
                let _ = unlink_at(&parent, &side, false);
                return Err(error.into());
            }
            // In place: exchanged with what stands there, or moved where
            // nothing stands. A name made or removed meanwhile is tried
            // again.
            let mut old = None;
            for _ in 0..4 {
                match exchange(&parent, &side, &last) {
                    Ok(()) => {
                        old = Some(read_entry(&parent, &side, max));
                        break;
                    }
                    Err(error) if is_errno(&error, libc::ENOENT) => {
                        match rename_new(&parent, &side, &last) {
                            Ok(()) => {
                                old = Some(Old::Missing);
                                break;
                            }
                            Err(error) if is_errno(&error, libc::EEXIST) => {}
                            Err(error) => {
                                let _ = unlink_at(&parent, &side, false);
                                return Err(error.into());
                            }
                        }
                    }
                    Err(error) => {
                        let _ = unlink_at(&parent, &side, false);
                        return Err(error.into());
                    }
                }
            }
            let Some(old) = old else {
                let _ = unlink_at(&parent, &side, false);
                return Err(Refusal::Io(std::io::Error::from(
                    std::io::ErrorKind::WouldBlock,
                )));
            };
            if decide(&old, &mut judge) == Verdict::Keep {
                if old == Old::Missing {
                    return Ok(Replaced::bare(true));
                }
                return Ok(Replaced {
                    stands: true,
                    aside: Some(aside(parent, old, Vec::new())),
                });
            }
            // What stood there goes back. What is then set aside is ours,
            // or a write that landed on ours meanwhile: that write is the
            // newest, so it is judged (kept) and put back in place, and
            // what was put back a moment ago is set aside again.
            if old == Old::Missing {
                match rename_at(&parent, &last, &side) {
                    Err(error) if is_errno(&error, libc::ENOENT) => {
                        return Ok(Replaced::bare(false))
                    }
                    Err(error) => return Err(error.into()),
                    Ok(()) => {}
                }
                let now = read_entry(&parent, &side, max);
                if now == ours {
                    return Ok(Replaced {
                        stands: false,
                        aside: Some(aside(parent, now, Vec::new())),
                    });
                }
                let _ = judge(&now);
                return match put_back(&parent, &side, &last) {
                    Ok(()) => Ok(Replaced::bare(false)),
                    Err(_) => Ok(Replaced {
                        stands: false,
                        aside: Some(aside(parent, now, Vec::new())),
                    }),
                };
            }
            exchange(&parent, &side, &last)?;
            let now = read_entry(&parent, &side, max);
            if now == ours {
                return Ok(Replaced {
                    stands: false,
                    aside: Some(aside(parent, now, Vec::new())),
                });
            }
            let _ = judge(&now);
            exchange(&parent, &side, &last)?;
            let again = read_entry(&parent, &side, max);
            if again != old {
                let _ = judge(&again);
            }
            Ok(Replaced {
                stands: false,
                aside: Some(aside(parent, again, Vec::new())),
            })
        }
    }

    /// An entry a replace set aside, still under its temporary name: what
    /// it held when last read. It is removed only by [`Aside::settle`].
    /// Dropped unsettled, it stays where it is (a stray file, never a loss).
    pub struct Aside {
        /// The name it was set aside from (relative to the root).
        name: String,
        /// What it IS (device and inode), as set aside.
        identity: Option<(u64, u64)>,
        parent: OwnedFd,
        side: std::ffi::CString,
        last: std::ffi::CString,
        held: Print,
        ours: Print,
        removal: bool,
        /// The folders on the way (a removal empties them).
        chain: Vec<(OwnedFd, std::ffi::CString)>,
        /// How many of them, from the deepest, a removal may take away
        /// once they are empty (`climb_at_most`).
        climb: usize,
    }

    /// An [`Aside`] without its descriptors (L): what it held, its names
    /// and identity. Settled by [`Root::settle_detached`], which opens it
    /// again by its name and settles it only while it IS the one set aside.
    pub struct Detached {
        name: String,
        identity: Option<(u64, u64)>,
        side: std::ffi::CString,
        held: Print,
        ours: Print,
        removal: bool,
        climbs: bool,
        climb: usize,
    }

    /// What settling a detached entry did.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Settle {
        /// Settled: whether a late write was put back.
        Done(bool),
        /// No longer the one set aside (its identity changed, or it went):
        /// kept where it is, never removed.
        Changed,
    }

    impl Root {
        /// Settles a detached entry: the way to it opened again, and only
        /// while the entry under its temporary name IS the one set aside
        /// (else it is kept, `Settle::Changed`).
        pub fn settle_detached(
            &self,
            detached: Detached,
            max: u64,
            judge: impl FnMut(&Old) -> Verdict,
        ) -> Result<Settle, Refusal> {
            let Some(Walked {
                chain,
                parent,
                last,
            }) = self.walk(&detached.name, false)?
            else {
                return Ok(Settle::Changed);
            };
            if super::super::unix::identity_at(&parent, &detached.side) != detached.identity {
                return Ok(Settle::Changed);
            }
            let aside = Aside {
                name: detached.name,
                identity: detached.identity,
                parent,
                side: detached.side,
                last,
                held: detached.held,
                ours: detached.ours,
                removal: detached.removal,
                chain: if detached.climbs { chain } else { Vec::new() },
                climb: detached.climb,
            };
            aside.settle(max, judge).map(Settle::Done)
        }
    }

    impl Aside {
        /// Lets go of its descriptors, keeping what it IS (L).
        #[must_use]
        pub fn detach(self) -> Detached {
            Detached {
                climbs: !self.chain.is_empty(),
                name: self.name,
                identity: self.identity,
                side: self.side,
                held: self.held,
                ours: self.ours,
                removal: self.removal,
                climb: self.climb,
            }
        }

        /// How many descriptors it holds.
        #[must_use]
        pub fn descriptors(&self) -> usize {
            1 + self.chain.len()
        }

        /// Takes away at most `levels` of the folders a removal empties,
        /// from the deepest: never one the caller says must stand (a folder
        /// the step a rewind goes back to has).
        #[must_use]
        pub fn climb_at_most(mut self, levels: usize) -> Self {
            self.climb = self.climb.min(levels);
            self
        }
        /// Reads the entry again: unchanged, it goes (and the folders a
        /// removal emptied). Changed since it was set aside, a write reached
        /// it late: `judge` sees it (and keeps it), and it is put back in
        /// place as the newest, what stood there set aside in turn and
        /// settled the same way. Returns whether a late write was put back
        /// (what the replace put at the name no longer stands).
        pub fn settle(
            mut self,
            max: u64,
            mut judge: impl FnMut(&Old) -> Verdict,
        ) -> Result<bool, Refusal> {
            let mut put_back = false;
            for _ in 0..4 {
                // The entry's stamp before it is printed: removed only while
                // it is still exactly that one, its inode and the time it
                // last changed the same just before the removal (P1). A
                // write during the print, or after it, makes it changed.
                let stamp = stamp_at(&self.parent, &self.side);
                let now = print_entry(&self.parent, &self.side, max);
                let unchanged = now.is_missing() || stamp_at(&self.parent, &self.side) == stamp;
                if now == self.held && unchanged {
                    if now.can_go() && !now.is_missing() {
                        unlink_at(&self.parent, &self.side, false)?;
                    }
                    if self.removal && !put_back {
                        let parent = self.parent;
                        drop(parent);
                        for (holder, child) in self.chain.iter().rev().take(self.climb) {
                            if unlink_at(holder, child, true).is_err() {
                                break;
                            }
                        }
                    }
                    return Ok(put_back);
                }
                // Changed since it was set aside: read whole now, once, so the
                // judge keeps it.
                let whole = read_entry(&self.parent, &self.side, max);
                let _ = judge(&whole);
                if !whole.can_go() {
                    return Ok(put_back);
                }
                put_back = true;
                match exchange(&self.parent, &self.side, &self.last) {
                    Ok(()) => {}
                    Err(error) if is_errno(&error, libc::ENOENT) => {
                        rename_new(&self.parent, &self.side, &self.last)?;
                        return Ok(true);
                    }
                    Err(error) => return Err(error.into()),
                }
                let displaced = print_entry(&self.parent, &self.side, max);
                if displaced != self.ours && displaced != self.held {
                    let _ = judge(&read_entry(&self.parent, &self.side, max));
                }
                self.held = displaced;
            }
            // Still changing: left where it is, nothing lost.
            Ok(put_back)
        }
    }
}

/// What a replace did: whether the new entry stands, and what it set aside
/// (to settle).
pub struct Replaced {
    pub stands: bool,
    pub aside: Option<Aside>,
}

impl Replaced {
    fn bare(stands: bool) -> Self {
        Self {
            stands,
            aside: None,
        }
    }
}

#[cfg(unix)]
pub(super) use unix_replace::put_back;
#[cfg(unix)]
pub use unix_replace::{Aside, Detached, Settle};
#[cfg(all(test, unix))]
pub(crate) use unix_replace::{DURING_PRINT, TEST_NO_EXCHANGE, TEST_NO_RENAME_NEW};

#[cfg(not(unix))]
pub use portable_replace::{Aside, Detached, Settle};

#[cfg(not(unix))]
mod portable_replace {
    use std::path::{Path, PathBuf};

    use super::super::portable::{kind_of, Root};
    use super::super::{Kind, Refusal};
    use super::{New, Old, Print, Replaced, Verdict};

    /// `MoveFileExW` without `MOVEFILE_REPLACE_EXISTING`: a move that never
    /// replaces what stands at `to` (Windows; elsewhere a plain rename after
    /// a check, where no such call exists).
    #[cfg(windows)]
    fn move_new(from: &Path, to: &Path) -> std::io::Result<()> {
        use std::os::windows::ffi::OsStrExt as _;
        #[link(name = "kernel32")]
        extern "system" {
            fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
        }
        let wide = |path: &Path| -> Vec<u16> {
            path.as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect()
        };
        let (from, to) = (wide(from), wide(to));
        // SAFETY: two NUL-terminated wide strings we own; flags 0: never
        // replace, never copy across volumes.
        if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    #[cfg(not(windows))]
    fn move_new(from: &Path, to: &Path) -> std::io::Result<()> {
        if std::fs::symlink_metadata(to).is_ok() {
            return Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists));
        }
        std::fs::rename(from, to)
    }

    /// What stands at `path`, read whole (up to `max` bytes), not followed.
    fn read_entry(path: &Path, max: u64) -> Old {
        use std::io::Read as _;
        match kind_of(path) {
            Kind::Missing => Old::Missing,
            Kind::Folder => Old::Folder,
            Kind::Link => std::fs::read_link(path).map_or(Old::Other, |target| {
                Old::Link(target.to_string_lossy().into_owned().into_bytes())
            }),
            Kind::File => {
                let Ok(file) = std::fs::File::open(path) else {
                    return Old::Other;
                };
                let mut bytes = Vec::new();
                if file
                    .take(max.saturating_add(1))
                    .read_to_end(&mut bytes)
                    .is_err()
                {
                    return Old::Other;
                }
                if bytes.len() as u64 > max {
                    return Old::TooLarge;
                }
                Old::File(bytes)
            }
            Kind::Other => Old::Other,
        }
    }

    /// An entry a replace moved to its quarantine name; removed only by
    /// [`Aside::settle`].
    pub struct Aside {
        quarantine: PathBuf,
        name: PathBuf,
        held: Print,
    }

    /// Without descriptors, an aside holds none: detached as it is.
    pub struct Detached(Aside);

    /// What settling a detached entry did.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Settle {
        Done(bool),
        Changed,
    }

    impl Root {
        pub fn settle_detached(
            &self,
            detached: Detached,
            max: u64,
            judge: impl FnMut(&Old) -> Verdict,
        ) -> Result<Settle, Refusal> {
            detached.0.settle(max, judge).map(Settle::Done)
        }
    }

    impl Aside {
        #[must_use]
        pub fn detach(self) -> Detached {
            Detached(self)
        }

        #[must_use]
        pub fn descriptors(&self) -> usize {
            0
        }

        /// No folder is taken away here: nothing to bound.
        #[must_use]
        pub fn climb_at_most(self, _levels: usize) -> Self {
            self
        }
        /// Reads the quarantined entry again: unchanged, it goes; changed, a
        /// write reached it late: `judge` sees it, and it goes back to its
        /// name if the name is free (else it stays under its temporary
        /// name, which the walk names). Returns whether it went back.
        pub fn settle(
            self,
            max: u64,
            mut judge: impl FnMut(&Old) -> Verdict,
        ) -> Result<bool, Refusal> {
            let now = read_entry(&self.quarantine, max);
            if Print::of(&now) == self.held {
                if now.can_go() && now != Old::Missing {
                    std::fs::remove_file(&self.quarantine)?;
                }
                return Ok(false);
            }
            let _ = judge(&now);
            Ok(move_new(&self.quarantine, &self.name).is_ok())
        }
    }

    impl Root {
        /// Without an exchange in the system: never one.
        #[must_use]
        pub fn can_exchange(&self) -> bool {
            false
        }

        /// Renames `from` to `to` (a change of case).
        pub fn rename_case(&self, from: &str, to: &str) -> Result<(), Refusal> {
            let from = self.place(from, false)?.ok_or(Refusal::NotInside)?;
            let to = self.place(to, false)?.ok_or(Refusal::NotInside)?;
            std::fs::rename(from, to)?;
            Ok(())
        }

        /// Renames `from` to `to` within one folder, never over an entry.
        /// Without descriptors, a fenced folder is never moved.
        pub fn move_entry(
            &self,
            _from: &str,
            _to: &str,
            _identity: (u64, u64),
        ) -> Result<(), Refusal> {
            Err(Refusal::RepositoryGit)
        }

        pub fn rename_within(&self, from: &str, to: &str) -> Result<(), Refusal> {
            let from = self.place(from, false)?.ok_or(Refusal::NotInside)?;
            let to = self.place(to, false)?.ok_or(Refusal::NotInside)?;
            move_new(&from, &to)?;
            Ok(())
        }

        /// Without descriptors or an exchange (Windows): the entry at `name`
        /// is first moved to its quarantine name `side` by a move that never
        /// replaces (`MoveFileExW` without `MOVEFILE_REPLACE_EXISTING`),
        /// whole, whatever writes it; read and judged there; then the new
        /// entry is moved in the same way. A write that lands at the name in
        /// between keeps its place (the move in fails, nothing is replaced),
        /// and what was quarantined goes back, or stays to be settled. The
        /// rewind's report says it ran without an exchange.
        pub fn replace(
            &self,
            name: &str,
            side: &str,
            new: &New<'_>,
            max: u64,
            mut judge: impl FnMut(&Old) -> Verdict,
        ) -> Result<Replaced, Refusal> {
            if !super::super::is_temporary(side) {
                return Err(Refusal::NotInside);
            }
            let removing = matches!(new, New::Missing);
            let Some(path) = self.place(name, !removing)? else {
                return Ok(Replaced::bare(judge(&Old::Missing) == Verdict::Keep));
            };
            if kind_of(&path) == Kind::Folder {
                return Err(Refusal::FolderInTheWay);
            }
            let quarantine = path.with_file_name(side);
            let aside = |held: Old| Aside {
                quarantine: quarantine.clone(),
                name: path.clone(),
                held: Print::of(&held),
            };
            // What stands there, moved aside whole first.
            let old = match move_new(&path, &quarantine) {
                Ok(()) => read_entry(&quarantine, max),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Old::Missing,
                Err(error) => return Err(error.into()),
            };
            let verdict = if old.can_go() {
                judge(&old)
            } else {
                let _ = judge(&old);
                Verdict::Undo
            };
            let back = |held: Old| -> Replaced {
                if held == Old::Missing {
                    return Replaced::bare(false);
                }
                match move_new(&quarantine, &path) {
                    Ok(()) => Replaced::bare(false),
                    Err(_) => Replaced {
                        stands: false,
                        aside: Some(aside(held)),
                    },
                }
            };
            if verdict == Verdict::Undo {
                return Ok(back(old));
            }
            if !removing {
                let staged = path.with_file_name(format!("{side}.new"));
                let written = match new {
                    New::File { bytes, .. } => std::fs::write(&staged, bytes),
                    New::Link(target) => std::fs::write(&staged, target),
                    New::Missing => Ok(()),
                };
                if let Err(error) = written {
                    let _ = std::fs::remove_file(&staged);
                    let _ = back(old);
                    return Err(error.into());
                }
                if move_new(&staged, &path).is_err() {
                    // Something was made at the name meanwhile: it stands.
                    let _ = std::fs::remove_file(&staged);
                    return Ok(Replaced {
                        stands: false,
                        aside: (old != Old::Missing).then(|| aside(old)),
                    });
                }
            }
            Ok(Replaced {
                stands: true,
                aside: (old != Old::Missing).then(|| aside(old)),
            })
        }
    }
}
