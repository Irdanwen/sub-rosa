//! Writing inside a folder the agent can also write, without ever being
//! carried out of it (ADR-0124 addendum, third pass).
//!
//! The working folder, and the runtime's home, are writable by the agent and
//! by any process it left running: between the moment the app checks a path
//! and the moment it writes, a folder on the way can become a link to
//! anywhere. Checking paths cannot close that race. So on unix every write
//! the app makes there goes through descriptors: the root folder is opened
//! once, each folder on the way is opened from the one before with
//! `O_DIRECTORY | O_NOFOLLOW` (a link there is refused, never followed),
//! missing folders are made with `mkdirat`, a file is written to a
//! temporary of a random name created with `O_CREAT | O_EXCL | O_NOFOLLOW`
//! and moved into place with `renameat`, and a removal is an `unlinkat`; all
//! relative to the descriptor of the folder that holds the entry. The entry
//! itself is acted on: a link there is replaced or removed, never followed.
//! The rewind (`timeline::shadow`), the change review's revert (both its
//! versions) and the code service's coordinates folder use it. Elsewhere
//! (Windows, where the runtime runs without a write jail) the same API checks
//! the path and then writes, as before.

use std::path::{Path, PathBuf};

/// Why a confined write did not happen.
#[derive(Debug)]
pub enum Refusal {
    /// A folder on the way is a link, or not a folder: never followed.
    LinkOnTheWay,
    /// A folder is where the file should go.
    FolderInTheWay,
    /// The name is not a plain relative path inside the root.
    NotInside,
    /// The person's own git folder (known by its device and inode, wherever
    /// it stands now) is on the way, or is the entry itself: never written
    /// into, never replaced, never removed ([`Root::fenced`]).
    RepositoryGit,
    Io(std::io::Error),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::LinkOnTheWay => write!(f, "a link or a file is on the way"),
            Self::FolderInTheWay => write!(f, "a folder is in the way"),
            Self::NotInside => write!(f, "not a path inside the folder"),
            Self::RepositoryGit => write!(f, "the repository's git folder is on the way"),
            Self::Io(error) => write!(f, "{error}"),
        }
    }
}

impl From<std::io::Error> for Refusal {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

/// The mode a written file takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Whatever the file in place has, exactly (a `.env` at 0600 stays so);
    /// a new file is 0666 less the umask.
    Keep,
    /// The file in place's mode with its execute bits set (where it can be
    /// read) or cleared; a new file is 0777, or 0666, less the umask. Only
    /// the execute bit comes from a tree, as git records nothing else.
    Executable(bool),
}

impl Mode {
    /// The mode for a file whose current mode is `current` (`None`: new).
    #[must_use]
    pub fn resolve(self, current: Option<u32>) -> Option<u32> {
        // Permission bits only: setuid, setgid and sticky are never carried
        // over to a file the app writes.
        let current = current? & 0o777;
        Some(match self {
            Self::Keep => current,
            Self::Executable(true) if current & 0o111 == 0 => current | ((current & 0o444) >> 2),
            Self::Executable(true) => current,
            Self::Executable(false) => current & !0o111,
        })
    }

    /// The mode a new file is created with, before the umask.
    #[must_use]
    pub fn create(self) -> u32 {
        match self {
            Self::Executable(true) => 0o777,
            _ => 0o666,
        }
    }
}

/// A temporary name beside `last`, at most 255 bytes: the original name is
/// cut (on a character boundary) to make room for the random part.
fn temporary_name(last: &str) -> String {
    const MAX: usize = 255;
    let suffix = format!(".subrosa-{}", random_suffix());
    let room = MAX - 1 - suffix.len();
    let mut cut = last.len().min(room);
    while !last.is_char_boundary(cut) {
        cut -= 1;
    }
    format!(".{}{suffix}", &last[..cut])
}

/// What a name inside the root is, without following it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Missing,
    File,
    Link,
    Folder,
    Other,
}

/// A file read through descriptors (`Root::read_file`).
#[derive(Debug, PartialEq, Eq)]
pub enum Read {
    Missing,
    /// Larger than the bound asked for.
    TooLarge,
    /// A folder, a fifo, a device: not read.
    NotAFile,
    Bytes(Vec<u8>),
}

/// One entry a confined walk ([`Root::visit`]) met: its name relative to the
/// root (`/`-separated), what it is (never followed) and when it changed.
#[derive(Clone, Debug)]
pub struct Found {
    pub name: String,
    pub kind: Kind,
    pub modified: Option<std::time::SystemTime>,
    /// Its size in bytes and its inode (0 where the platform has none).
    pub size: u64,
    pub inode: u64,
    /// When its inode last changed (`ctime`): set by the kernel on every
    /// write, rename or mode change, never by the agent (unlike `mtime`).
    pub status_changed: Option<std::time::SystemTime>,
}

impl Found {
    /// The entry's own name, its last component.
    #[must_use]
    pub fn leaf(&self) -> &str {
        self.name.rsplit('/').next().unwrap_or(&self.name)
    }
}

/// A name as git names it on this platform: in NFC on macOS, where git
/// precomposes what it reads from the disk (`core.precomposeunicode`) and a
/// walk returns the bytes a file was made with (NFD, often); as is
/// elsewhere. A name compared with git's (a tree, an index, a frozen list)
/// goes through it; opening by it finds the same file (the macOS file
/// systems match names whatever their normalization).
#[must_use]
pub fn nfc(name: &str) -> String {
    #[cfg(target_os = "macos")]
    {
        use unicode_normalization::UnicodeNormalization as _;
        name.nfc().collect()
    }
    #[cfg(not(target_os = "macos"))]
    {
        name.to_string()
    }
}

/// What one walk of a folder found that the timeline cannot record
/// ([`Root::survey`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Survey {
    /// Folders that cannot be opened, listed or gone through.
    pub unopenable: Vec<String>,
    /// Entries named `.git` in any case (never gone into, never read).
    pub git_entries: Vec<String>,
    /// A name that is not UTF-8 was met (it cannot be named exactly).
    pub not_utf8: bool,
    /// The walk stopped at its cap or its deadline.
    pub cut: bool,
    /// Every file and link met (git records nothing else), as the disk
    /// names them.
    pub files: Vec<String>,
    /// Folders `skip` named: never gone into.
    pub skipped: Vec<String>,
    /// Temporaries a stopped rewind set aside, as its journal records them
    /// (`aside`): never taken for a file of the folder, named.
    pub aside: Vec<String>,
    /// Files and folders past what git can record ([`MAX_PATH`]), or past
    /// [`MAX_DEPTH`]: never given to git, never gone into, named.
    pub too_long: Vec<String>,
    /// Where the walk met a git folder it knows (the person's, a nested
    /// repository's, or a `gitdir:` file), by its device and inode (`own`),
    /// whatever its name, with that identity: never gone into, never taken
    /// for a file.
    pub own_git: Vec<(String, (u64, u64))>,
    /// Every folder whose entries the walk read in full (`""`, the root).
    pub listed: Vec<String>,
    /// What `lstat` said of each file and link met, by its name in `files`
    /// (unix): what the store compares with its index's stat cache, so an
    /// unchanged file is not given to git again.
    pub stats: std::collections::HashMap<String, FileStat>,
}

/// What `lstat` says of a file the walk met.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStat {
    pub size: u64,
    pub inode: u64,
    pub modified: Option<std::time::SystemTime>,
    pub changed: Option<std::time::SystemTime>,
}

#[cfg(test)]
thread_local! {
    /// How many folders the walk opened on this thread (tests only).
    pub(crate) static TEST_DIR_OPENS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How deep the walk goes at most: a safety bound against a chain of
/// folders deep enough to use up the descriptors it keeps. [`MAX_PATH`]
/// stops it long before, for anything git could record.
pub const MAX_DEPTH: usize = 4096;

/// The longest path, relative to the folder, git records: it runs in the
/// folder and `lstat`s that path, which the system refuses past `PATH_MAX`
/// (measured on macOS: 1,023 bytes accepted, 1,025 refused, and git then
/// fails the whole add). Past it, the walk names the path and never gives
/// it to git.
#[cfg(unix)]
pub const MAX_PATH: usize = libc::PATH_MAX as usize - 1;
#[cfg(not(unix))]
pub const MAX_PATH: usize = 4095;

/// Whether `leaf` is a temporary name of the app (`.<name>.subrosa-<32
/// hex>`, `temporary_name`).
#[must_use]
pub fn is_temporary(leaf: &str) -> bool {
    leaf.starts_with('.')
        && leaf.len() > 42
        && leaf.is_char_boundary(leaf.len() - 41)
        && leaf[leaf.len() - 41..].starts_with(".subrosa-")
        && leaf[leaf.len() - 32..]
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
}

/// A temporary name beside `leaf` (what a rewind journals before using it).
#[must_use]
pub fn temporary_for(leaf: &str) -> String {
    temporary_name(leaf)
}

/// What a walk does after an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visit {
    /// Goes on (into the entry, when it is a folder).
    Descend,
    /// Goes on, but not into this folder.
    Skip,
    /// Stops the whole walk.
    Stop,
}

/// The plain components of a relative name (no `.`, `..`, root or empty
/// part), or `None`.
fn components(name: &str) -> Option<Vec<&str>> {
    let parts: Vec<&str> = name.split('/').collect();
    if parts.is_empty()
        || parts
            .iter()
            .any(|part| part.is_empty() || *part == "." || *part == ".." || part.contains('\0'))
    {
        return None;
    }
    Some(parts)
}

fn random_suffix() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

#[cfg(unix)]
pub use unix::{Root, Staged, Stager};

#[path = "confined/discard.rs"]
mod discard;
#[path = "confined/read.rs"]
mod read;
#[path = "confined/replace.rs"]
mod replace;
pub use discard::Emptied;
#[cfg(all(test, unix))]
pub(crate) use discard::DURING_EMPTY;
pub use read::ReadRoot;
pub use replace::{Aside, Detached, New, Old, Replaced, Settle, Verdict};
#[cfg(all(test, unix))]
pub(crate) use replace::{DURING_PRINT, TEST_NO_EXCHANGE, TEST_NO_RENAME_NEW};

#[cfg(all(test, unix))]
#[path = "confined/fake.rs"]
mod fake;
#[cfg(all(test, unix))]
pub(crate) use fake::{fake_not_utf8, FAKE_NOT_UTF8};

#[cfg(unix)]
mod unix {
    use std::ffi::{CStr, CString, OsStr};
    use std::fs::File;
    use std::io::Write as _;
    use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
    use std::os::unix::ffi::OsStrExt as _;
    use std::path::{Path, PathBuf};

    use super::{
        components, random_suffix, temporary_name, FileStat, Found, Kind, Mode, Read, Refusal,
        Survey, Visit,
    };

    pub(super) fn last_error() -> std::io::Error {
        std::io::Error::last_os_error()
    }

    pub(super) fn cstring(part: &str) -> Result<CString, Refusal> {
        CString::new(part).map_err(|_| Refusal::NotInside)
    }

    /// `openat(dir, name, O_DIRECTORY | O_NOFOLLOW)`.
    pub(super) fn open_dir_at(dir: &OwnedFd, name: &CStr) -> std::io::Result<OwnedFd> {
        // SAFETY: openat on a descriptor we own and a NUL-terminated name;
        // the returned descriptor, when valid, is owned by the OwnedFd.
        let fd = unsafe {
            libc::openat(
                dir.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(last_error());
        }
        // SAFETY: fd is a fresh descriptor nobody else owns.
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }

    /// The device and inode of the entry `name` in `dir` (not followed;
    /// `.` for the folder itself), if it can be looked up.
    pub(super) fn identity_at(dir: &OwnedFd, name: &CStr) -> Option<(u64, u64)> {
        // SAFETY: fstatat relative to a descriptor we own, into a zeroed
        // buffer we own, never following a link.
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
        (result == 0).then_some((stat.st_dev as u64, stat.st_ino as u64))
    }

    /// Whether the folder `dir` can be gone through (a name in it can be
    /// looked up: its search permission), with its device and inode.
    fn searchable(dir: &OwnedFd) -> Option<(u64, u64)> {
        identity_at(dir, c".")
    }

    /// The permission bits of a regular file at `name` (not followed), if
    /// that is what is there.
    pub(super) fn file_mode_at(dir: &OwnedFd, name: &CStr) -> Option<u32> {
        // SAFETY: fstatat into a zeroed stat buffer we own, not following
        // a link.
        let mut stat: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: as above.
        let result = unsafe {
            libc::fstatat(
                dir.as_raw_fd(),
                name.as_ptr(),
                &mut stat,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        (result == 0 && stat.st_mode & libc::S_IFMT == libc::S_IFREG)
            .then(|| u32::from(stat.st_mode) & 0o7777)
    }

    pub(super) fn kind_at(dir: &OwnedFd, name: &CStr) -> std::io::Result<Kind> {
        // SAFETY: fstatat into a zeroed stat buffer we own, not following
        // a link.
        let mut stat: libc::stat = unsafe { std::mem::zeroed() };
        let result = unsafe {
            libc::fstatat(
                dir.as_raw_fd(),
                name.as_ptr(),
                &mut stat,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if result != 0 {
            let error = last_error();
            if error.raw_os_error() == Some(libc::ENOENT) {
                return Ok(Kind::Missing);
            }
            return Err(error);
        }
        Ok(match stat.st_mode & libc::S_IFMT {
            libc::S_IFREG => Kind::File,
            libc::S_IFLNK => Kind::Link,
            libc::S_IFDIR => Kind::Folder,
            _ => Kind::Other,
        })
    }

    pub(super) fn unlink_at(dir: &OwnedFd, name: &CStr, folder: bool) -> std::io::Result<()> {
        let flags = if folder { libc::AT_REMOVEDIR } else { 0 };
        // SAFETY: unlinkat on a descriptor we own and a NUL-terminated name.
        if unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), flags) } != 0 {
            return Err(last_error());
        }
        Ok(())
    }

    pub(super) fn rename_at(dir: &OwnedFd, from: &CStr, to: &CStr) -> std::io::Result<()> {
        // SAFETY: renameat within one directory descriptor we own.
        if unsafe { libc::renameat(dir.as_raw_fd(), from.as_ptr(), dir.as_raw_fd(), to.as_ptr()) }
            != 0
        {
            return Err(last_error());
        }
        Ok(())
    }

    /// The way to a name: the folders opened on it (each with the name of
    /// the next), the folder that holds the name, and the name.
    pub(super) struct Walked {
        pub(super) chain: Vec<(OwnedFd, CString)>,
        pub(super) parent: OwnedFd,
        pub(super) last: CString,
    }

    /// A folder held open: everything inside it is reached from its
    /// descriptor.
    pub struct Root {
        pub(super) fd: OwnedFd,
        path: PathBuf,
        /// The person's git folder (and its `gitdir:` file), by device and
        /// inode: never on the way to a write, never the entry written.
        fence: Vec<(u64, u64)>,
    }

    impl Root {
        /// Opens `folder` itself (it must be a folder, not a link to one).
        pub fn open(folder: &Path) -> std::io::Result<Self> {
            let path = CString::new(folder.as_os_str().as_bytes())
                .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
            // SAFETY: open on a NUL-terminated path; the descriptor is owned
            // below.
            let fd = unsafe {
                libc::open(
                    path.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                )
            };
            if fd < 0 {
                return Err(last_error());
            }
            Ok(Self {
                // SAFETY: fd is a fresh descriptor nobody else owns.
                fd: unsafe { OwnedFd::from_raw_fd(fd) },
                path: folder.to_path_buf(),
                fence: Vec::new(),
            })
        }

        /// The same root, refusing every write whose way goes through, or
        /// whose entry is, one of `fence` (a device and an inode): the
        /// person's git folder wherever it was moved, checked on the
        /// descriptor opened, so a move between a check and a write is
        /// refused too ([`Refusal::RepositoryGit`]).
        #[must_use]
        pub fn fenced(mut self, fence: &[(u64, u64)]) -> Self {
            self.fence = fence.to_vec();
            self
        }

        /// The device and inode of `name` (not followed), reached through
        /// descriptors.
        pub fn identity(&self, name: &str) -> Option<(u64, u64)> {
            let walked = self.walk_unfenced(name, false).ok()??;
            identity_at(&walked.parent, &walked.last)
        }

        /// The device and inode of the folder this root holds open.
        pub fn own_identity(&self) -> Option<(u64, u64)> {
            identity_at(&self.fd, c".")
        }

        /// Whether `identity` is one the fence holds.
        pub(super) fn fenced_by(&self, identity: (u64, u64)) -> bool {
            self.fence.contains(&identity)
        }

        pub fn path(&self) -> &Path {
            &self.path
        }

        /// [`Root::walk_unfenced`], refused when the way to `name` goes
        /// through the fence, or `name` is it ([`Root::fenced`]).
        pub(super) fn walk(&self, name: &str, create: bool) -> Result<Option<Walked>, Refusal> {
            let walked = self.walk_unfenced(name, create)?;
            if self.fence.is_empty() {
                return Ok(walked);
            }
            if let Some(walked) = &walked {
                let on_the_way = walked
                    .chain
                    .iter()
                    .skip(1)
                    .map(|(dir, _)| identity_at(dir, c"."))
                    .chain([identity_at(&walked.parent, c".")]);
                let entry = identity_at(&walked.parent, &walked.last);
                if on_the_way
                    .chain([entry])
                    .flatten()
                    .any(|identity| self.fence.contains(&identity))
                {
                    return Err(Refusal::RepositoryGit);
                }
            }
            Ok(walked)
        }

        /// The folders on the way to `name`, each opened from the previous
        /// one without following a link, with the last component's name.
        /// `create` makes the missing folders. `None` when a folder on the
        /// way is missing and `create` is false.
        pub(super) fn walk_unfenced(
            &self,
            name: &str,
            create: bool,
        ) -> Result<Option<Walked>, Refusal> {
            let parts = components(name).ok_or(Refusal::NotInside)?;
            let (last, folders) = parts.split_last().ok_or(Refusal::NotInside)?;
            // The chain of (parent, child name) opened, for removing the
            // folders a removal empties.
            let mut chain: Vec<(OwnedFd, CString)> = Vec::new();
            let mut current = self.fd.try_clone()?;
            for part in folders {
                let part = cstring(part)?;
                let next = match open_dir_at(&current, &part) {
                    Ok(next) => next,
                    Err(error) if error.raw_os_error() == Some(libc::ENOENT) => {
                        if !create {
                            return Ok(None);
                        }
                        // SAFETY: mkdirat on a descriptor we own.
                        let made =
                            unsafe { libc::mkdirat(current.as_raw_fd(), part.as_ptr(), 0o755) };
                        if made != 0 {
                            let error = last_error();
                            if error.raw_os_error() != Some(libc::EEXIST) {
                                return Err(error.into());
                            }
                        }
                        open_dir_at(&current, &part).map_err(refusal_of)?
                    }
                    Err(error) => return Err(refusal_of(error)),
                };
                chain.push((current, part));
                current = next;
            }
            Ok(Some(Walked {
                chain,
                parent: current,
                last: cstring(last)?,
            }))
        }

        /// What `name` is, without following anything on the way or at it.
        pub fn kind(&self, name: &str) -> Result<Kind, Refusal> {
            match self.walk(name, false)? {
                None => Ok(Kind::Missing),
                Some(walked) => Ok(kind_at(&walked.parent, &walked.last)?),
            }
        }

        /// What `lstat` says of `name` (not followed), reached through
        /// descriptors; `None` when it is not there.
        pub fn stat(&self, name: &str) -> Option<Found> {
            let walked = self.walk_unfenced(name, false).ok()??;
            let (kind, modified, size, inode, status_changed) =
                stat_at(&walked.parent, &walked.last);
            (kind != Kind::Missing).then(|| Found {
                name: name.to_string(),
                kind,
                modified,
                size,
                inode,
                status_changed,
            })
        }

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
            (result == 0).then_some(u64::from(stat.st_nlink))
        }

        fn write_with(
            &self,
            name: &str,
            bytes: &[u8],
            mode: Mode,
            exclusive: bool,
        ) -> Result<(), Refusal> {
            self.put_with(name, exclusive, |parent, last, temporary| {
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

        /// The bytes of the regular file at `name` (at most `max`), read
        /// without following a link on the way or at it, and without
        /// waiting on a FIFO: `None` for anything else.
        pub fn read(&self, name: &str, max: u64) -> Option<Vec<u8>> {
            use std::io::Read as _;
            let file = self.file(name)?;
            let mut bytes = Vec::new();
            file.take(max).read_to_end(&mut bytes).ok()?;
            Some(bytes)
        }

        /// The regular file at `name`, opened for reading as [`Root::read`]
        /// opens it (no link anywhere, no FIFO waited on), to read in a
        /// stream.
        pub fn file(&self, name: &str) -> Option<File> {
            let walked = self.walk(name, false).ok()??;
            // SAFETY: openat on a descriptor we own, never through a link,
            // never blocking on a FIFO.
            let fd = unsafe {
                libc::openat(
                    walked.parent.as_raw_fd(),
                    walked.last.as_ptr(),
                    libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
                )
            };
            if fd < 0 {
                return None;
            }
            // SAFETY: fd is a fresh descriptor nobody else owns.
            let file = File::from(unsafe { OwnedFd::from_raw_fd(fd) });
            if !file.metadata().ok()?.is_file() {
                return None;
            }
            Some(file)
        }

        /// Puts a symbolic link to `target` at `name`.
        pub fn write_link(&self, name: &str, target: &OsStr) -> Result<(), Refusal> {
            let target = CString::new(target.as_bytes()).map_err(|_| Refusal::NotInside)?;
            self.put(name, |parent, _, temporary| {
                // SAFETY: symlinkat into a descriptor we own.
                if unsafe {
                    libc::symlinkat(target.as_ptr(), parent.as_raw_fd(), temporary.as_ptr())
                } != 0
                {
                    return Err(last_error());
                }
                Ok(())
            })
        }

        fn put(
            &self,
            name: &str,
            make: impl FnOnce(&OwnedFd, &CStr, &CStr) -> std::io::Result<()>,
        ) -> Result<(), Refusal> {
            self.put_with(name, false, make)
        }

        /// [`Root::put`], moved into place without replacing what stands
        /// there when `exclusive`.
        fn put_with(
            &self,
            name: &str,
            exclusive: bool,
            make: impl FnOnce(&OwnedFd, &CStr, &CStr) -> std::io::Result<()>,
        ) -> Result<(), Refusal> {
            let Some(Walked { parent, last, .. }) = self.walk(name, true)? else {
                return Err(Refusal::NotInside);
            };
            if kind_at(&parent, &last)? == Kind::Folder {
                return Err(Refusal::FolderInTheWay);
            }
            let temporary = cstring(&temporary_name(&last.to_string_lossy()))?;
            if let Err(error) = make(&parent, &last, &temporary) {
                let _ = unlink_at(&parent, &temporary, false);
                return Err(error.into());
            }
            let moved = if exclusive {
                super::replace::put_back(&parent, &temporary, &last)
            } else {
                rename_at(&parent, &temporary, &last)
            };
            if let Err(error) = moved {
                let _ = unlink_at(&parent, &temporary, false);
                return Err(error.into());
            }
            Ok(())
        }

        /// Removes the entry at `name` (a file or a link, never what a link
        /// points to), then the folders that removal left empty. `false`
        /// when there was nothing there.
        pub fn remove(&self, name: &str) -> Result<bool, Refusal> {
            let Some(Walked {
                chain,
                parent,
                last,
            }) = self.walk(name, false)?
            else {
                return Ok(false);
            };
            match kind_at(&parent, &last)? {
                Kind::Missing => return Ok(false),
                Kind::Folder => return Err(Refusal::FolderInTheWay),
                _ => unlink_at(&parent, &last, false)?,
            }
            drop(parent);
            for (holder, child) in chain.iter().rev() {
                if unlink_at(holder, child, true).is_err() {
                    break;
                }
            }
            Ok(true)
        }

        /// Removes the folder `name` only when it is empty (`rmdir`), through
        /// the fence like every write.
        pub fn remove_empty_folder(&self, name: &str) -> Result<bool, Refusal> {
            let Some(Walked { parent, last, .. }) = self.walk(name, false)? else {
                return Ok(false);
            };
            Ok(unlink_at(&parent, &last, true).is_ok())
        }

        /// A folder directly inside the root, opened without following a
        /// link; a link or a file there is replaced by a real folder.
        pub fn own_folder(&self, name: &str) -> Result<Root, Refusal> {
            let part = cstring(name)?;
            match kind_at(&self.fd, &part)? {
                Kind::Folder => {}
                Kind::Missing => {}
                _ => unlink_at(&self.fd, &part, false)?,
            }
            // SAFETY: mkdirat on a descriptor we own.
            if unsafe { libc::mkdirat(self.fd.as_raw_fd(), part.as_ptr(), 0o700) } != 0 {
                let error = last_error();
                if error.raw_os_error() != Some(libc::EEXIST) {
                    return Err(error.into());
                }
            }
            let fd = open_dir_at(&self.fd, &part).map_err(refusal_of)?;
            Ok(Root {
                fd,
                path: self.path.join(name),
                fence: self.fence.clone(),
            })
        }

        /// Hard-links every regular file directly inside the root whose
        /// name `wanted` accepts into the folder `into` (made by the
        /// caller), under the same name, without following a link: an
        /// entry that is a link (or anything but a regular file) is never
        /// linked, and a file swapped for a link between the check and the
        /// link (`linkat` without `AT_SYMLINK_FOLLOW` links the entry
        /// itself) is found afterwards and refused. Returns how many files
        /// were linked; `EXDEV` (another volume) comes back as the error.
        pub fn link_files_into(
            &self,
            wanted: impl Fn(&str) -> bool,
            into: &Path,
        ) -> std::io::Result<usize> {
            let target = Root::open(into)?;
            let mut linked = 0;
            for leaf in names_of(&self.fd)? {
                if !wanted(&leaf) {
                    continue;
                }
                let Ok(part) = CString::new(leaf.as_bytes()) else {
                    continue;
                };
                // Gone since the listing (an automatic `gc` of the
                // repository): skipped, like any entry that is no file.
                if kind_at(&self.fd, &part)? != Kind::File {
                    continue;
                }
                // SAFETY: linkat between two descriptors we own, with
                // NUL-terminated names; flag 0 never follows a link.
                let done = unsafe {
                    libc::linkat(
                        self.fd.as_raw_fd(),
                        part.as_ptr(),
                        target.fd.as_raw_fd(),
                        part.as_ptr(),
                        0,
                    )
                };
                if done != 0 {
                    let error = last_error();
                    // Already there, or gone between the check and the
                    // link (a `gc` repacking loose objects): skipped.
                    if matches!(error.raw_os_error(), Some(libc::EEXIST | libc::ENOENT)) {
                        continue;
                    }
                    return Err(error);
                }
                if kind_at(&target.fd, &part)? != Kind::File {
                    let _ = unlink_at(&target.fd, &part, false);
                    return Err(std::io::Error::other(
                        "a file became a link while it was linked",
                    ));
                }
                linked += 1;
            }
            Ok(linked)
        }

        /// `fchmod` on the root's own descriptor.
        pub fn set_mode(&self, mode: u32) -> std::io::Result<()> {
            #[allow(clippy::cast_possible_truncation)]
            let mode = mode as libc::mode_t;
            // SAFETY: fchmod on a descriptor we own.
            if unsafe { libc::fchmod(self.fd.as_raw_fd(), mode) } != 0 {
                return Err(last_error());
            }
            Ok(())
        }

        /// The names directly inside the root.
        pub fn names(&self) -> std::io::Result<Vec<String>> {
            names_of(&self.fd)
        }
    }

    /// What `name` is in `dir` (not followed) and when it changed.
    #[allow(clippy::type_complexity)]
    fn stat_at(
        dir: &OwnedFd,
        name: &CStr,
    ) -> (
        Kind,
        Option<std::time::SystemTime>,
        u64,
        u64,
        Option<std::time::SystemTime>,
    ) {
        // SAFETY: fstatat into a zeroed stat buffer we own, not following
        // a link.
        let mut stat: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: as above.
        let result = unsafe {
            libc::fstatat(
                dir.as_raw_fd(),
                name.as_ptr(),
                &mut stat,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if result != 0 {
            return (Kind::Missing, None, 0, 0, None);
        }
        let kind = match stat.st_mode & libc::S_IFMT {
            libc::S_IFREG => Kind::File,
            libc::S_IFLNK => Kind::Link,
            libc::S_IFDIR => Kind::Folder,
            _ => Kind::Other,
        };
        let modified = u64::try_from(stat.st_mtime).ok().map(|seconds| {
            std::time::UNIX_EPOCH
                + std::time::Duration::new(
                    seconds,
                    u32::try_from(stat.st_mtime_nsec)
                        .unwrap_or(0)
                        .min(999_999_999),
                )
        });
        let status_changed = u64::try_from(stat.st_ctime).ok().map(|seconds| {
            std::time::UNIX_EPOCH
                + std::time::Duration::new(
                    seconds,
                    u32::try_from(stat.st_ctime_nsec)
                        .unwrap_or(0)
                        .min(999_999_999),
                )
        });
        #[allow(clippy::useless_conversion)]
        let inode = u64::from(stat.st_ino);
        (
            kind,
            modified,
            u64::try_from(stat.st_size).unwrap_or(0),
            inode,
            status_changed,
        )
    }

    /// The names directly inside the folder `dir` holds open, as bytes,
    /// with the kind `readdir` gives (`DT_*`; `DT_UNKNOWN` when the file
    /// system does not say), so a walk need not stat each one.
    pub(super) fn entries_of(dir: &OwnedFd) -> std::io::Result<Vec<(Vec<u8>, u8, u64)>> {
        let fd = dir.try_clone()?;
        let raw = std::os::fd::IntoRawFd::into_raw_fd(fd);
        // SAFETY: fdopendir takes over a descriptor we duplicated; the
        // stream is closed below, which closes it.
        let stream = unsafe { libc::fdopendir(raw) };
        if stream.is_null() {
            // SAFETY: fdopendir failed, so the descriptor is still ours.
            unsafe { libc::close(raw) };
            return Err(last_error());
        }
        // SAFETY: rewinddir on the stream just opened.
        unsafe { libc::rewinddir(stream) };
        let mut entries = Vec::new();
        loop {
            // SAFETY: readdir on an open stream; the entry is read before
            // the next call.
            let entry = unsafe { libc::readdir(stream) };
            if entry.is_null() {
                break;
            }
            // SAFETY: d_name is NUL-terminated within the entry.
            let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes();
            if name == b"." || name == b".." {
                continue;
            }
            // SAFETY: the entry is valid until the next readdir.
            let (kind, inode) = unsafe { ((*entry).d_type, (*entry).d_ino) };
            #[allow(clippy::unnecessary_cast)]
            entries.push((name.to_vec(), kind, inode as u64));
        }
        // SAFETY: closes the stream fdopendir opened.
        unsafe { libc::closedir(stream) };
        Ok(entries)
    }

    /// The names directly inside the folder `dir` holds open.
    fn names_of(dir: &OwnedFd) -> std::io::Result<Vec<String>> {
        let fd = dir.try_clone()?;
        // SAFETY: fdopendir takes over a descriptor we duplicated; the
        // stream is closed below, which closes it.
        let raw = std::os::fd::IntoRawFd::into_raw_fd(fd);
        let dir = unsafe { libc::fdopendir(raw) };
        if dir.is_null() {
            // SAFETY: fdopendir failed, so the descriptor is still ours.
            unsafe { libc::close(raw) };
            return Err(last_error());
        }
        // The duplicate shares the offset of the descriptor it copies,
        // which an earlier listing left at the end.
        // SAFETY: rewinddir on the stream just opened.
        unsafe { libc::rewinddir(dir) };
        let mut names = Vec::new();
        loop {
            // SAFETY: readdir on an open stream; the entry is read
            // before the next call.
            let entry = unsafe { libc::readdir(dir) };
            if entry.is_null() {
                break;
            }
            // SAFETY: d_name is NUL-terminated within the entry.
            let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
            let name = name.to_string_lossy().into_owned();
            if name != "." && name != ".." {
                names.push(name);
            }
        }
        // SAFETY: closes the stream fdopendir opened.
        unsafe { libc::closedir(dir) };
        Ok(names)
    }

    impl Root {
        /// One walk from descriptors, without following a link and without
        /// a stat per entry when `readdir` gives the kind: the files and
        /// links met, the folders that cannot be opened, listed or gone
        /// through, the entries git takes for `.git` (never gone into), the
        /// temporaries a rewind left (never taken for a file), and the
        /// folders past [`MAX_DEPTH`] (left out, named). A folder `skip`
        /// names is not gone into. Past `cap` entries or `deadline`, the
        /// walk stops and says it was cut.
        ///
        /// Depth first, with the descriptor of each folder on the way kept
        /// (one `openat` per folder, from its parent): its descriptors are
        /// as many as the folders are deep, at most [`MAX_DEPTH`]. Any error
        /// it does not expect (no descriptor left, an input error) cuts it:
        /// it is said, never a subtree dropped in silence. A name listed as
        /// a folder that is gone, something else or a link when it is
        /// opened cuts the walk too: something moved under it.
        pub fn survey(
            &self,
            skip: impl Fn(&str) -> bool,
            cap: usize,
            deadline: std::time::Instant,
        ) -> Survey {
            self.survey_with(skip, |_, _| false, &[], cap, deadline)
        }

        /// [`Root::survey`], leaving out (and naming) the entries `aside`
        /// takes for a stopped rewind's temporaries (by its path, in NFC, and
        /// its last part), and the entries that ARE one of `own` (a device
        /// and an inode: the person's git folder, wherever it was moved,
        /// under any name), never by the shape of a name ([`Survey::own_git`]).
        pub fn survey_with(
            &self,
            skip: impl Fn(&str) -> bool,
            aside: impl Fn(&str, &str) -> bool,
            own: &[(u64, u64)],
            cap: usize,
            deadline: std::time::Instant,
        ) -> Survey {
            struct Frame {
                dir: OwnedFd,
                prefix: String,
                entries: std::vec::IntoIter<(Vec<u8>, u8, u64)>,
                depth: usize,
            }
            // What an error opening or listing a folder means.
            enum Failure {
                Unreadable,
                Gone,
                Cut,
            }
            let failure = |error: &std::io::Error| match error.raw_os_error() {
                Some(libc::EACCES | libc::EPERM) => Failure::Unreadable,
                Some(libc::ENOENT | libc::ENOTDIR | libc::ELOOP) => Failure::Gone,
                _ => Failure::Cut,
            };
            let mut survey = Survey::default();
            let cut = |mut survey: Survey| {
                survey.cut = true;
                survey
            };
            let Ok(top) = self.fd.try_clone() else {
                return cut(survey);
            };
            let entries = match entries_of(&top) {
                Ok(entries) => entries,
                Err(_) => return cut(survey),
            };
            survey.listed.push(String::new());
            let mut stack = vec![Frame {
                dir: top,
                prefix: String::new(),
                entries: entries.into_iter(),
                depth: 0,
            }];
            let mut seen = 0usize;
            while let Some(frame) = stack.last_mut() {
                let Some((raw, kind, inode)) = frame.entries.next() else {
                    stack.pop();
                    continue;
                };
                let depth = frame.depth;
                seen += 1;
                if seen > cap || std::time::Instant::now() >= deadline {
                    return cut(survey);
                }
                // A fake name that is not UTF-8, tests only (`fake.rs`).
                #[cfg(all(test, unix))]
                let raw = crate::code::confined::fake_not_utf8(raw);
                let Ok(leaf) = String::from_utf8(raw.clone()) else {
                    survey.not_utf8 = true;
                    continue;
                };
                let name = if frame.prefix.is_empty() {
                    leaf.clone()
                } else {
                    format!("{}/{leaf}", frame.prefix)
                };
                // The person's git folder (or its `gitdir:` file), under
                // whatever name: known by what it IS. An entry git takes for
                // `.git` is always looked up; any other only when `readdir`
                // gives one of its inodes (a folder is checked again on its
                // descriptor once opened, below).
                let dotgit = crate::code::git_names::is_dotgit(&leaf);
                if !own.is_empty() && (dotgit || own.iter().any(|(_, ino)| *ino == inode)) {
                    let found = CString::new(raw.clone())
                        .ok()
                        .and_then(|part| identity_at(&frame.dir, &part));
                    if let Some(found) = found.filter(|found| own.contains(found)) {
                        survey.own_git.push((name, found));
                        continue;
                    }
                }
                // What git refuses as a component (`.git` in any form a
                // file system may take for it): never gone into, named.
                if dotgit {
                    survey.git_entries.push(name);
                    continue;
                }
                if aside(&super::nfc(&name), &leaf) {
                    survey.aside.push(name);
                    continue;
                }
                // Past what git can record: named, never given to it.
                if name.len() > super::MAX_PATH {
                    survey.too_long.push(name);
                    continue;
                }
                let Ok(part) = CString::new(raw) else {
                    continue;
                };
                let kind = match kind {
                    libc::DT_DIR => Kind::Folder,
                    libc::DT_REG => Kind::File,
                    libc::DT_LNK => Kind::Link,
                    libc::DT_UNKNOWN => stat_at(&frame.dir, &part).0,
                    _ => Kind::Other,
                };
                if matches!(kind, Kind::File | Kind::Link) {
                    let (_, modified, size, inode, changed) = stat_at(&frame.dir, &part);
                    survey.stats.insert(
                        name.clone(),
                        FileStat {
                            size,
                            inode,
                            modified,
                            changed,
                        },
                    );
                    survey.files.push(name);
                    continue;
                }
                if kind != Kind::Folder {
                    continue;
                }
                if skip(&name) {
                    survey.skipped.push(name);
                    continue;
                }
                // A folder no file of which git could record (its name and
                // a separator and one more byte are past `MAX_PATH`), or past
                // the safety bound: named, never gone into.
                if name.len() + 2 > super::MAX_PATH || depth + 1 > super::MAX_DEPTH {
                    survey.too_long.push(name);
                    continue;
                }
                // Listed as a folder, then gone or a link when opened: what
                // it held is unknown, so the walk is cut, said.
                #[cfg(test)]
                super::TEST_DIR_OPENS.with(|opens| opens.set(opens.get() + 1));
                let child = match open_dir_at(&frame.dir, &part) {
                    Ok(child) => match searchable(&child) {
                        None => {
                            survey.unopenable.push(name);
                            continue;
                        }
                        // The person's git folder, met through a name whose
                        // inode `readdir` did not give as its own.
                        Some(identity) if own.contains(&identity) => {
                            survey.own_git.push((name, identity));
                            continue;
                        }
                        Some(_) => child,
                    },
                    Err(error) => match failure(&error) {
                        Failure::Unreadable => {
                            survey.unopenable.push(name);
                            continue;
                        }
                        Failure::Gone | Failure::Cut => return cut(survey),
                    },
                };
                match entries_of(&child) {
                    Ok(entries) => stack.push(Frame {
                        dir: child,
                        prefix: {
                            survey.listed.push(name.clone());
                            name
                        },
                        entries: entries.into_iter(),
                        depth: depth + 1,
                    }),
                    Err(error) => match failure(&error) {
                        Failure::Unreadable => survey.unopenable.push(name),
                        Failure::Gone | Failure::Cut => return cut(survey),
                    },
                }
            }
            survey
        }

        /// Every entry under the root, each folder listed from a descriptor
        /// opened from its parent without following a link: a folder the
        /// agent swaps for a link between the listing and the descent is not
        /// entered, so nothing reported is ever outside the root. `each`
        /// says whether to go into a folder, skip it, or stop.
        pub fn visit(&self, mut each: impl FnMut(&Found) -> Visit) -> std::io::Result<()> {
            let mut pending: Vec<(OwnedFd, String)> = vec![(self.fd.try_clone()?, String::new())];
            while let Some((dir, prefix)) = pending.pop() {
                for leaf in names_of(&dir)? {
                    let Ok(part) = CString::new(leaf.as_bytes()) else {
                        continue;
                    };
                    let (kind, modified, size, inode, status_changed) = stat_at(&dir, &part);
                    let found = Found {
                        name: if prefix.is_empty() {
                            leaf.clone()
                        } else {
                            format!("{prefix}/{leaf}")
                        },
                        kind,
                        modified,
                        size,
                        inode,
                        status_changed,
                    };
                    match each(&found) {
                        Visit::Stop => return Ok(()),
                        Visit::Skip => {}
                        Visit::Descend if kind == Kind::Folder => {
                            if let Ok(child) = open_dir_at(&dir, &part) {
                                pending.push((child, found.name));
                            }
                        }
                        Visit::Descend => {}
                    }
                }
            }
            Ok(())
        }

        /// Creates a new file directly inside the root (owner only), under a
        /// name nothing has, without following a link.
        pub fn create_new(&self, name: &str) -> Result<File, Refusal> {
            let part = cstring(name)?;
            // SAFETY: openat creating a new file, never through a link.
            let fd = unsafe {
                libc::openat(
                    self.fd.as_raw_fd(),
                    part.as_ptr(),
                    libc::O_WRONLY
                        | libc::O_CREAT
                        | libc::O_EXCL
                        | libc::O_NOFOLLOW
                        | libc::O_CLOEXEC,
                    libc::c_uint::from(0o600u16),
                )
            };
            if fd < 0 {
                return Err(last_error().into());
            }
            // SAFETY: fd is a fresh descriptor nobody else owns.
            Ok(File::from(unsafe { OwnedFd::from_raw_fd(fd) }))
        }

        /// Removes a file directly inside the root.
        pub fn remove_here(&self, name: &str) -> Result<(), Refusal> {
            let part = cstring(name)?;
            Ok(unlink_at(&self.fd, &part, false)?)
        }

        /// Whether a name directly inside the root exists (not followed).
        pub fn has(&self, name: &str) -> bool {
            cstring(name)
                .ok()
                .and_then(|part| kind_at(&self.fd, &part).ok())
                .is_some_and(|kind| kind != Kind::Missing)
        }
    }

    /// A replacement written beside its target and not yet moved into
    /// place (`Root::stage`): `commit` renames it over the target, `discard`
    /// removes it. Dropped uncommitted, it is removed.
    pub struct Staged {
        /// Shared by every replacement staged in the same folder
        /// ([`Stager`]): one descriptor per folder, not per file.
        parent: std::sync::Arc<OwnedFd>,
        temporary: CString,
        last: CString,
        done: bool,
    }

    impl Staged {
        /// `renameat` over the target, relative to the descriptor of the
        /// folder that holds it.
        pub fn commit(mut self) -> std::io::Result<()> {
            rename_at(&self.parent, &self.temporary, &self.last)?;
            self.done = true;
            Ok(())
        }

        pub fn discard(self) {}
    }

    impl Drop for Staged {
        fn drop(&mut self) {
            if !self.done {
                let _ = unlink_at(&self.parent, &self.temporary, false);
            }
        }
    }

    impl Root {
        /// Reads the file at `name` through descriptors (a link on the way
        /// or at the name is refused, never followed), at most `max` bytes.
        /// The target a link at `name` holds, read from its parent's
        /// descriptor (no link followed on the way); `None` when nothing is
        /// there, a refusal when it is no link.
        pub fn read_link(&self, name: &str) -> Result<Option<Vec<u8>>, Refusal> {
            let Some(walked) = self.walk(name, false)? else {
                return Ok(None);
            };
            let mut buffer = vec![0u8; 4096];
            // SAFETY: readlinkat into a buffer we own, of the length given.
            let read = unsafe {
                libc::readlinkat(
                    walked.parent.as_raw_fd(),
                    walked.last.as_ptr(),
                    buffer.as_mut_ptr().cast(),
                    buffer.len(),
                )
            };
            if read < 0 {
                let error = last_error();
                return match error.raw_os_error() {
                    Some(libc::ENOENT) => Ok(None),
                    _ => Err(refusal_of(error)),
                };
            }
            buffer.truncate(usize::try_from(read).unwrap_or(0));
            Ok(Some(buffer))
        }

        pub fn read_file(&self, name: &str, max: u64) -> Result<Read, Refusal> {
            use std::io::Read as _;
            let Some(walked) = self.walk(name, false)? else {
                return Ok(Read::Missing);
            };
            // SAFETY: openat for reading on a descriptor we own, never
            // through a link (O_NOFOLLOW), never blocking on a fifo.
            let fd = unsafe {
                libc::openat(
                    walked.parent.as_raw_fd(),
                    walked.last.as_ptr(),
                    libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
                )
            };
            if fd < 0 {
                let error = last_error();
                return match error.raw_os_error() {
                    Some(libc::ENOENT) => Ok(Read::Missing),
                    _ => Err(refusal_of(error)),
                };
            }
            // SAFETY: fd is a fresh descriptor nobody else owns.
            let file = File::from(unsafe { OwnedFd::from_raw_fd(fd) });
            let meta = file.metadata()?;
            if !meta.is_file() {
                return Ok(Read::NotAFile);
            }
            if meta.len() > max {
                return Ok(Read::TooLarge);
            }
            let mut bytes = Vec::new();
            file.take(max.saturating_add(1)).read_to_end(&mut bytes)?;
            if bytes.len() as u64 > max {
                return Ok(Read::TooLarge);
            }
            Ok(Read::Bytes(bytes))
        }

        /// The permission bits of the file at `name`, not following it.
        pub fn mode(&self, name: &str) -> Result<Option<u32>, Refusal> {
            let Some(walked) = self.walk(name, false)? else {
                return Ok(None);
            };
            // SAFETY: fstatat into a zeroed buffer we own, not following.
            let mut stat: libc::stat = unsafe { std::mem::zeroed() };
            let result = unsafe {
                libc::fstatat(
                    walked.parent.as_raw_fd(),
                    walked.last.as_ptr(),
                    &mut stat,
                    libc::AT_SYMLINK_NOFOLLOW,
                )
            };
            if result != 0 {
                return Ok(None);
            }
            Ok(Some(u32::from(stat.st_mode) & 0o7777))
        }

        /// The existing folder at `name` (a relative path), each folder on
        /// the way and the last one opened without following a link.
        /// `None` only when something on the way is missing; a link or
        /// anything but a folder is a refusal, never folded into `None`.
        pub fn folder(&self, name: &str) -> Result<Option<Root>, Refusal> {
            let Some(walked) = self.walk(name, false)? else {
                return Ok(None);
            };
            match open_dir_at(&walked.parent, &walked.last) {
                Ok(fd) => Ok(Some(Root {
                    fd,
                    path: self.path.join(name),
                    fence: self.fence.clone(),
                })),
                Err(error) if error.raw_os_error() == Some(libc::ENOENT) => Ok(None),
                Err(error) => Err(refusal_of(error)),
            }
        }

        /// The entries directly inside the root, with what each is (not
        /// followed).
        pub fn entries(&self) -> std::io::Result<Vec<(String, Kind)>> {
            let mut out = Vec::new();
            for name in self.names()? {
                let Ok(part) = CString::new(name.as_bytes()) else {
                    continue;
                };
                out.push((name, kind_at(&self.fd, &part)?));
            }
            Ok(out)
        }

        /// Writes `bytes` (mode `mode`) beside the existing file `name`,
        /// under a new random name made with `O_CREAT | O_EXCL | O_NOFOLLOW`
        /// in the folder that holds it, without moving it into place yet.
        /// [`Stager::stage`] for one file.
        pub fn stage(&self, name: &str, bytes: &[u8], mode: u32) -> Result<Staged, Refusal> {
            self.stager().stage(name, bytes, mode)
        }

        /// Stages several replacements, holding one descriptor per folder
        /// they go to rather than one per file.
        pub fn stager(&self) -> Stager<'_> {
            Stager {
                root: self,
                parents: std::collections::HashMap::new(),
            }
        }
    }

    /// Replacements staged under one root ([`Root::stager`]).
    pub struct Stager<'r> {
        root: &'r Root,
        parents: std::collections::HashMap<String, std::sync::Arc<OwnedFd>>,
    }

    impl Stager<'_> {
        /// Writes `bytes` (mode `mode`) beside the existing file `name`,
        /// under a new random name made with `O_CREAT | O_EXCL | O_NOFOLLOW`
        /// in the folder that holds it, without moving it into place yet.
        pub fn stage(&mut self, name: &str, bytes: &[u8], mode: u32) -> Result<Staged, Refusal> {
            let parts = components(name).ok_or(Refusal::NotInside)?;
            let (last, folders) = parts.split_last().ok_or(Refusal::NotInside)?;
            let folder_name = folders.join("/");
            let parent = match self.parents.get(&folder_name) {
                Some(parent) => parent.clone(),
                None => {
                    let Some(Walked { parent, .. }) = self.root.walk(name, false)? else {
                        return Err(Refusal::NotInside);
                    };
                    let parent = std::sync::Arc::new(parent);
                    self.parents.insert(folder_name, parent.clone());
                    parent
                }
            };
            let last = cstring(last)?;
            if kind_at(&parent, &last)? != Kind::File {
                return Err(Refusal::LinkOnTheWay);
            }
            let temporary = cstring(&format!(
                ".{}.subrosa-{}",
                last.to_string_lossy(),
                random_suffix()
            ))?;
            // SAFETY: openat creating a new file under a name nobody else
            // has (O_EXCL), never through a link (O_NOFOLLOW).
            let fd = unsafe {
                libc::openat(
                    parent.as_raw_fd(),
                    temporary.as_ptr(),
                    libc::O_WRONLY
                        | libc::O_CREAT
                        | libc::O_EXCL
                        | libc::O_NOFOLLOW
                        | libc::O_CLOEXEC,
                    libc::c_uint::from(0o600u16),
                )
            };
            if fd < 0 {
                return Err(last_error().into());
            }
            let staged = Staged {
                parent,
                temporary,
                last,
                done: false,
            };
            // SAFETY: fd is a fresh descriptor nobody else owns; it is
            // closed when `file` goes, before the next file is staged.
            let mut file = File::from(unsafe { OwnedFd::from_raw_fd(fd) });
            file.write_all(bytes)?;
            file.sync_all()?;
            #[allow(clippy::cast_possible_truncation)]
            let mode = mode as libc::mode_t;
            // SAFETY: fchmod on the descriptor of the file just made.
            if unsafe { libc::fchmod(file.as_raw_fd(), mode) } != 0 {
                return Err(last_error().into());
            }
            Ok(staged)
        }
    }

    pub(super) fn refusal_of(error: std::io::Error) -> Refusal {
        match error.raw_os_error() {
            Some(code) if code == libc::ELOOP || code == libc::ENOTDIR => Refusal::LinkOnTheWay,
            _ => Refusal::Io(error),
        }
    }
}

#[cfg(not(unix))]
pub use portable::{Root, Staged, Stager};

/// Without descriptors: the path is checked, then written (the runtime has
/// no write jail there, so this is no weaker than what it can do itself).
#[cfg(not(unix))]
mod portable {
    use std::ffi::OsStr;
    use std::fs::File;
    use std::path::{Path, PathBuf};

    use super::{
        components, random_suffix, temporary_name, Found, Kind, Mode, Read, Refusal, Survey, Visit,
    };

    pub struct Staged {
        temporary: PathBuf,
        target: PathBuf,
        done: bool,
    }

    impl Staged {
        pub fn commit(mut self) -> std::io::Result<()> {
            let _ = std::fs::remove_file(&self.target);
            std::fs::rename(&self.temporary, &self.target)?;
            self.done = true;
            Ok(())
        }

        pub fn discard(self) {}
    }

    impl Drop for Staged {
        fn drop(&mut self) {
            if !self.done {
                let _ = std::fs::remove_file(&self.temporary);
            }
        }
    }

    pub struct Root {
        path: PathBuf,
    }

    pub struct Stager<'r> {
        root: &'r Root,
    }

    impl Stager<'_> {
        pub fn stage(&mut self, name: &str, bytes: &[u8], mode: u32) -> Result<Staged, Refusal> {
            self.root.stage(name, bytes, mode)
        }
    }

    pub(super) fn kind_of(path: &Path) -> Kind {
        match std::fs::symlink_metadata(path) {
            Err(_) => Kind::Missing,
            Ok(meta) if meta.file_type().is_symlink() => Kind::Link,
            Ok(meta) if meta.is_dir() => Kind::Folder,
            Ok(meta) if meta.is_file() => Kind::File,
            Ok(_) => Kind::Other,
        }
    }

    impl Root {
        pub fn open(folder: &Path) -> std::io::Result<Self> {
            if kind_of(folder) != Kind::Folder {
                return Err(std::io::Error::from(std::io::ErrorKind::NotFound));
            }
            Ok(Self {
                path: folder.to_path_buf(),
            })
        }

        /// Without descriptors there is no identity to fence by.
        #[must_use]
        pub fn fenced(self, _fence: &[(u64, u64)]) -> Self {
            self
        }

        pub fn identity(&self, _name: &str) -> Option<(u64, u64)> {
            None
        }

        pub fn own_identity(&self) -> Option<(u64, u64)> {
            None
        }

        pub fn path(&self) -> &Path {
            &self.path
        }

        pub(super) fn place(&self, name: &str, create: bool) -> Result<Option<PathBuf>, Refusal> {
            let parts = components(name).ok_or(Refusal::NotInside)?;
            let (last, folders) = parts.split_last().ok_or(Refusal::NotInside)?;
            let mut path = self.path.clone();
            for part in folders {
                path.push(part);
                match kind_of(&path) {
                    Kind::Folder => {}
                    Kind::Missing if create => std::fs::create_dir(&path)?,
                    Kind::Missing => return Ok(None),
                    _ => return Err(Refusal::LinkOnTheWay),
                }
            }
            path.push(last);
            Ok(Some(path))
        }

        pub fn kind(&self, name: &str) -> Result<Kind, Refusal> {
            Ok(self
                .place(name, false)?
                .map_or(Kind::Missing, |path| kind_of(&path)))
        }

        pub fn stat(&self, _name: &str) -> Option<Found> {
            None
        }

        pub fn write_file(&self, name: &str, bytes: &[u8], _mode: Mode) -> Result<(), Refusal> {
            let path = self.place(name, true)?.ok_or(Refusal::NotInside)?;
            if kind_of(&path) == Kind::Folder {
                return Err(Refusal::FolderInTheWay);
            }
            let last = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let temporary = path.with_file_name(temporary_name(&last));
            std::fs::write(&temporary, bytes)?;
            let _ = std::fs::remove_file(&path);
            std::fs::rename(&temporary, &path)?;
            Ok(())
        }

        /// Puts `bytes` at `name` only where nothing is (a hard link never
        /// replaces, then the temporary name goes): an entry there comes
        /// back as an [`Refusal::Io`] of kind `AlreadyExists`.
        pub fn write_new_file(&self, name: &str, bytes: &[u8], _mode: Mode) -> Result<(), Refusal> {
            let path = self.place(name, true)?.ok_or(Refusal::NotInside)?;
            if kind_of(&path) == Kind::Folder {
                return Err(Refusal::FolderInTheWay);
            }
            let last = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let temporary = path.with_file_name(temporary_name(&last));
            std::fs::write(&temporary, bytes)?;
            let linked = std::fs::hard_link(&temporary, &path);
            let _ = std::fs::remove_file(&temporary);
            linked?;
            Ok(())
        }

        /// Hard links are not counted here: a file is one name.
        pub fn link_count(&self, name: &str) -> Option<u64> {
            let path = self.place(name, false).ok()??;
            (kind_of(&path) != Kind::Missing).then_some(1)
        }

        pub fn read(&self, name: &str, max: u64) -> Option<Vec<u8>> {
            use std::io::Read as _;
            let mut bytes = Vec::new();
            self.file(name)?.take(max).read_to_end(&mut bytes).ok()?;
            Some(bytes)
        }

        pub fn file(&self, name: &str) -> Option<File> {
            let path = self.place(name, false).ok()??;
            if kind_of(&path) != Kind::File {
                return None;
            }
            File::open(path).ok()
        }

        pub fn write_link(&self, name: &str, target: &OsStr) -> Result<(), Refusal> {
            // No links to make here: the target's text is written instead,
            // as git does without symlink support.
            self.write_file(name, target.to_string_lossy().as_bytes(), Mode::Keep)
        }

        pub fn remove_empty_folder(&self, name: &str) -> Result<bool, Refusal> {
            let Some(path) = self.place(name, false)? else {
                return Ok(false);
            };
            Ok(std::fs::remove_dir(path).is_ok())
        }

        pub fn remove(&self, name: &str) -> Result<bool, Refusal> {
            let Some(path) = self.place(name, false)? else {
                return Ok(false);
            };
            match kind_of(&path) {
                Kind::Missing => return Ok(false),
                Kind::Folder => return Err(Refusal::FolderInTheWay),
                _ => std::fs::remove_file(&path)?,
            }
            let mut parent = path.parent();
            while let Some(dir) = parent {
                if dir == self.path
                    || !dir.starts_with(&self.path)
                    || std::fs::remove_dir(dir).is_err()
                {
                    break;
                }
                parent = dir.parent();
            }
            Ok(true)
        }

        pub fn own_folder(&self, name: &str) -> Result<Root, Refusal> {
            let path = self.path.join(name);
            if !matches!(kind_of(&path), Kind::Folder | Kind::Missing) {
                std::fs::remove_file(&path)?;
            }
            std::fs::create_dir_all(&path)?;
            Ok(Root { path })
        }

        pub fn link_files_into(
            &self,
            wanted: impl Fn(&str) -> bool,
            into: &Path,
        ) -> std::io::Result<usize> {
            let mut linked = 0;
            for entry in std::fs::read_dir(&self.path)?.flatten() {
                let leaf = entry.file_name().to_string_lossy().into_owned();
                if !wanted(&leaf) || kind_of(&entry.path()) != Kind::File {
                    continue;
                }
                match std::fs::hard_link(entry.path(), into.join(&leaf)) {
                    Ok(()) => linked += 1,
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::AlreadyExists | std::io::ErrorKind::NotFound
                        ) => {}
                    Err(error) => return Err(error),
                }
            }
            Ok(linked)
        }

        pub fn set_mode(&self, _mode: u32) -> std::io::Result<()> {
            Ok(())
        }

        pub fn names(&self) -> std::io::Result<Vec<String>> {
            Ok(std::fs::read_dir(&self.path)?
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect())
        }

        pub fn survey(
            &self,
            skip: impl Fn(&str) -> bool,
            cap: usize,
            deadline: std::time::Instant,
        ) -> Survey {
            self.survey_with(skip, |_, _| false, &[], cap, deadline)
        }

        /// [`Root::survey`], leaving out (and naming) the entries `aside`
        /// takes for a stopped rewind's temporaries (by its path, in NFC, and
        /// its last part). Without descriptors, no identity is read (`_own`).
        pub fn survey_with(
            &self,
            skip: impl Fn(&str) -> bool,
            aside: impl Fn(&str, &str) -> bool,
            _own: &[(u64, u64)],
            cap: usize,
            deadline: std::time::Instant,
        ) -> Survey {
            let mut survey = Survey::default();
            let mut pending = vec![(self.path.clone(), String::new())];
            let mut seen = 0usize;
            while let Some((dir, prefix)) = pending.pop() {
                let Ok(entries) = std::fs::read_dir(&dir) else {
                    if !prefix.is_empty() {
                        survey.unopenable.push(prefix);
                    }
                    continue;
                };
                for entry in entries.flatten() {
                    seen += 1;
                    if seen > cap || std::time::Instant::now() >= deadline {
                        survey.cut = true;
                        return survey;
                    }
                    let Ok(leaf) = entry.file_name().into_string() else {
                        survey.not_utf8 = true;
                        continue;
                    };
                    let name = if prefix.is_empty() {
                        leaf.clone()
                    } else {
                        format!("{prefix}/{leaf}")
                    };
                    if crate::code::git_names::is_dotgit(&leaf) {
                        survey.git_entries.push(name);
                        continue;
                    }
                    if aside(&super::nfc(&name), &leaf) {
                        survey.aside.push(name);
                        continue;
                    }
                    if name.len() > super::MAX_PATH {
                        survey.too_long.push(name);
                        continue;
                    }
                    let Ok(kind) = entry.file_type() else {
                        continue;
                    };
                    if kind.is_file() || kind.is_symlink() {
                        survey.files.push(name);
                    } else if kind.is_dir() && skip(&name) {
                        survey.skipped.push(name);
                    } else if kind.is_dir()
                        && (name.len() + 2 > super::MAX_PATH
                            || name.split('/').count() > super::MAX_DEPTH)
                    {
                        survey.too_long.push(name);
                    } else if kind.is_dir() {
                        pending.push((entry.path(), name));
                    }
                }
            }
            survey
        }

        pub fn visit(&self, mut each: impl FnMut(&Found) -> Visit) -> std::io::Result<()> {
            let mut pending = vec![(self.path.clone(), String::new())];
            while let Some((dir, prefix)) = pending.pop() {
                for entry in std::fs::read_dir(&dir)?.flatten() {
                    let leaf = entry.file_name().to_string_lossy().into_owned();
                    let path = entry.path();
                    let kind = kind_of(&path);
                    let meta = std::fs::symlink_metadata(&path).ok();
                    let modified = meta.as_ref().and_then(|meta| meta.modified().ok());
                    let found = Found {
                        name: if prefix.is_empty() {
                            leaf.clone()
                        } else {
                            format!("{prefix}/{leaf}")
                        },
                        kind,
                        modified,
                        size: meta.as_ref().map_or(0, std::fs::Metadata::len),
                        inode: 0,
                        status_changed: None,
                    };
                    match each(&found) {
                        Visit::Stop => return Ok(()),
                        Visit::Descend if kind == Kind::Folder => pending.push((path, found.name)),
                        _ => {}
                    }
                }
            }
            Ok(())
        }

        pub fn create_new(&self, name: &str) -> Result<File, Refusal> {
            Ok(std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(self.path.join(name))?)
        }

        pub fn remove_here(&self, name: &str) -> Result<(), Refusal> {
            Ok(std::fs::remove_file(self.path.join(name))?)
        }

        pub fn has(&self, name: &str) -> bool {
            kind_of(&self.path.join(name)) != Kind::Missing
        }

        pub fn read_link(&self, name: &str) -> Result<Option<Vec<u8>>, Refusal> {
            let Some(path) = self.place(name, false)? else {
                return Ok(None);
            };
            match std::fs::read_link(&path) {
                Ok(target) => Ok(Some(target.to_string_lossy().into_owned().into_bytes())),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(_) => Err(Refusal::LinkOnTheWay),
            }
        }

        pub fn read_file(&self, name: &str, max: u64) -> Result<Read, Refusal> {
            let Some(path) = self.place(name, false)? else {
                return Ok(Read::Missing);
            };
            match kind_of(&path) {
                Kind::Missing => return Ok(Read::Missing),
                Kind::File => {}
                Kind::Link => return Err(Refusal::LinkOnTheWay),
                _ => return Ok(Read::NotAFile),
            }
            if std::fs::metadata(&path)?.len() > max {
                return Ok(Read::TooLarge);
            }
            Ok(Read::Bytes(std::fs::read(&path)?))
        }

        pub fn mode(&self, _name: &str) -> Result<Option<u32>, Refusal> {
            Ok(Some(0o644))
        }

        pub fn folder(&self, name: &str) -> Result<Option<Root>, Refusal> {
            let Some(path) = self.place(name, false)? else {
                return Ok(None);
            };
            match kind_of(&path) {
                Kind::Folder => Ok(Some(Root { path })),
                Kind::Missing => Ok(None),
                _ => Err(Refusal::LinkOnTheWay),
            }
        }

        pub fn entries(&self) -> std::io::Result<Vec<(String, Kind)>> {
            Ok(std::fs::read_dir(&self.path)?
                .flatten()
                .map(|entry| {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    let kind = kind_of(&entry.path());
                    (name, kind)
                })
                .collect())
        }

        pub fn stager(&self) -> Stager<'_> {
            Stager { root: self }
        }

        pub fn stage(&self, name: &str, bytes: &[u8], _mode: u32) -> Result<Staged, Refusal> {
            let target = self.place(name, false)?.ok_or(Refusal::NotInside)?;
            if kind_of(&target) != Kind::File {
                return Err(Refusal::LinkOnTheWay);
            }
            let temporary = target.with_file_name(format!(".subrosa-{}", random_suffix()));
            std::fs::write(&temporary, bytes)?;
            Ok(Staged {
                temporary,
                target,
                done: false,
            })
        }
    }
}

/// Raises this process's soft limit on open files to its hard limit, at
/// most 10,240 (macOS's `OPEN_MAX`): the code service walks folders and
/// stages rewrites through descriptors, and the default soft limit of a
/// process started from the Dock (256) is a few folders deep. Called once
/// at start by the desktop app and the code CLI; nothing on a phone.
pub fn raise_open_file_limit() {
    #[cfg(unix)]
    {
        // SAFETY: getrlimit and setrlimit on a buffer we own.
        let mut limit: libc::rlimit = unsafe { std::mem::zeroed() };
        if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } != 0 {
            return;
        }
        let wanted = limit.rlim_max.min(10_240);
        if limit.rlim_cur < wanted {
            limit.rlim_cur = wanted;
            // SAFETY: as above; a refusal leaves the limit as it was.
            let _ = unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) };
        }
    }
}

/// The path a name inside `root` stands for (for messages and readers).
#[must_use]
pub fn path_of(root: &Path, name: &str) -> PathBuf {
    root.join(name)
}

#[cfg(test)]
#[path = "confined/tests.rs"]
mod tests;
