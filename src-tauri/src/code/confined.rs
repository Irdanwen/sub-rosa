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
    Io(std::io::Error),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::LinkOnTheWay => write!(f, "a link or a file is on the way"),
            Self::FolderInTheWay => write!(f, "a folder is in the way"),
            Self::NotInside => write!(f, "not a path inside the folder"),
            Self::Io(error) => write!(f, "{error}"),
        }
    }
}

impl From<std::io::Error> for Refusal {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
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

#[cfg(unix)]
mod unix {
    use std::ffi::{CStr, CString, OsStr};
    use std::fs::File;
    use std::io::Write as _;
    use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
    use std::os::unix::ffi::OsStrExt as _;
    use std::path::{Path, PathBuf};

    use super::{components, random_suffix, Kind, Read, Refusal};

    fn last_error() -> std::io::Error {
        std::io::Error::last_os_error()
    }

    fn cstring(part: &str) -> Result<CString, Refusal> {
        CString::new(part).map_err(|_| Refusal::NotInside)
    }

    /// `openat(dir, name, O_DIRECTORY | O_NOFOLLOW)`.
    fn open_dir_at(dir: &OwnedFd, name: &CStr) -> std::io::Result<OwnedFd> {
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

    fn kind_at(dir: &OwnedFd, name: &CStr) -> std::io::Result<Kind> {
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

    fn unlink_at(dir: &OwnedFd, name: &CStr, folder: bool) -> std::io::Result<()> {
        let flags = if folder { libc::AT_REMOVEDIR } else { 0 };
        // SAFETY: unlinkat on a descriptor we own and a NUL-terminated name.
        if unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), flags) } != 0 {
            return Err(last_error());
        }
        Ok(())
    }

    fn rename_at(dir: &OwnedFd, from: &CStr, to: &CStr) -> std::io::Result<()> {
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
    struct Walked {
        chain: Vec<(OwnedFd, CString)>,
        parent: OwnedFd,
        last: CString,
    }

    /// A folder held open: everything inside it is reached from its
    /// descriptor.
    pub struct Root {
        fd: OwnedFd,
        path: PathBuf,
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
            })
        }

        pub fn path(&self) -> &Path {
            &self.path
        }

        /// The folders on the way to `name`, each opened from the previous
        /// one without following a link, with the last component's name.
        /// `create` makes the missing folders. `None` when a folder on the
        /// way is missing and `create` is false.
        fn walk(&self, name: &str, create: bool) -> Result<Option<Walked>, Refusal> {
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

        /// Puts `bytes` at `name` (mode `mode`), replacing whatever entry is
        /// there that is not a folder (a link is replaced, not followed).
        pub fn write_file(&self, name: &str, bytes: &[u8], mode: u32) -> Result<(), Refusal> {
            self.put(name, |parent, temporary| {
                // SAFETY: openat creating a new file under a name nobody
                // else has (O_EXCL), never through a link (O_NOFOLLOW).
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
                    return Err(last_error());
                }
                // SAFETY: fd is a fresh descriptor nobody else owns.
                let mut file = File::from(unsafe { OwnedFd::from_raw_fd(fd) });
                file.write_all(bytes)?;
                // SAFETY: fchmod on the descriptor of the file just made.
                #[allow(clippy::cast_possible_truncation)]
                let mode = mode as libc::mode_t;
                if unsafe { libc::fchmod(file.as_raw_fd(), mode) } != 0 {
                    return Err(last_error());
                }
                Ok(())
            })
        }

        /// Puts a symbolic link to `target` at `name`.
        pub fn write_link(&self, name: &str, target: &OsStr) -> Result<(), Refusal> {
            let target = CString::new(target.as_bytes()).map_err(|_| Refusal::NotInside)?;
            self.put(name, |parent, temporary| {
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
            make: impl FnOnce(&OwnedFd, &CStr) -> std::io::Result<()>,
        ) -> Result<(), Refusal> {
            let Some(Walked { parent, last, .. }) = self.walk(name, true)? else {
                return Err(Refusal::NotInside);
            };
            if kind_at(&parent, &last)? == Kind::Folder {
                return Err(Refusal::FolderInTheWay);
            }
            let temporary = cstring(&format!(
                ".{}.subrosa-{}",
                last.to_string_lossy(),
                random_suffix()
            ))?;
            if let Err(error) = make(&parent, &temporary) {
                let _ = unlink_at(&parent, &temporary, false);
                return Err(error.into());
            }
            if let Err(error) = rename_at(&parent, &temporary, &last) {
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
            })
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
            let fd = self.fd.try_clone()?;
            // SAFETY: fdopendir takes over a descriptor we duplicated; the
            // stream is closed below, which closes it.
            let raw = std::os::fd::IntoRawFd::into_raw_fd(fd);
            let dir = unsafe { libc::fdopendir(raw) };
            if dir.is_null() {
                // SAFETY: fdopendir failed, so the descriptor is still ours.
                unsafe { libc::close(raw) };
                return Err(last_error());
            }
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

        /// A folder inside the root, opened through descriptors without
        /// following a link; `None` when it is missing.
        pub fn folder(&self, name: &str) -> Result<Option<Root>, Refusal> {
            let Some(walked) = self.walk(name, false)? else {
                return Ok(None);
            };
            match open_dir_at(&walked.parent, &walked.last) {
                Ok(fd) => Ok(Some(Root {
                    fd,
                    path: self.path.join(name),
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

    fn refusal_of(error: std::io::Error) -> Refusal {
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

    use super::{components, random_suffix, Kind, Read, Refusal};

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

    fn kind_of(path: &Path) -> Kind {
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

        pub fn path(&self) -> &Path {
            &self.path
        }

        fn place(&self, name: &str, create: bool) -> Result<Option<PathBuf>, Refusal> {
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

        pub fn write_file(&self, name: &str, bytes: &[u8], _mode: u32) -> Result<(), Refusal> {
            let path = self.place(name, true)?.ok_or(Refusal::NotInside)?;
            if kind_of(&path) == Kind::Folder {
                return Err(Refusal::FolderInTheWay);
            }
            let temporary = path.with_file_name(format!(".subrosa-{}", random_suffix()));
            std::fs::write(&temporary, bytes)?;
            let _ = std::fs::remove_file(&path);
            std::fs::rename(&temporary, &path)?;
            Ok(())
        }

        pub fn write_link(&self, name: &str, target: &OsStr) -> Result<(), Refusal> {
            // No links to make here: the target's text is written instead,
            // as git does without symlink support.
            self.write_file(name, target.to_string_lossy().as_bytes(), 0o644)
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

        pub fn set_mode(&self, _mode: u32) -> std::io::Result<()> {
            Ok(())
        }

        pub fn names(&self) -> std::io::Result<Vec<String>> {
            Ok(std::fs::read_dir(&self.path)?
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect())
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
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_link_on_the_way_or_at_the_name_is_never_followed() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let folder = base.join("folder");
        let outside = base.join("outside");
        std::fs::create_dir_all(folder.join("real")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("secret"), "outside\n").unwrap();
        symlink(&outside, folder.join("out")).unwrap();
        symlink(outside.join("secret"), folder.join("link")).unwrap();
        let root = Root::open(&folder).unwrap();
        assert!(matches!(
            root.write_file("out/secret", b"x", 0o644),
            Err(Refusal::LinkOnTheWay)
        ));
        assert!(matches!(
            root.remove("out/secret"),
            Err(Refusal::LinkOnTheWay)
        ));
        // At the name itself, the link is replaced, not written through.
        root.write_file("link", b"inside\n", 0o644).unwrap();
        assert_eq!(
            std::fs::read_to_string(outside.join("secret")).unwrap(),
            "outside\n"
        );
        assert_eq!(
            std::fs::read_to_string(folder.join("link")).unwrap(),
            "inside\n"
        );
        assert_eq!(root.kind("link").unwrap(), Kind::File);
        // A predictable temporary planted as a link is not used.
        symlink(outside.join("secret"), folder.join("real/.a.subrosa-step")).unwrap();
        root.write_file("real/a", b"a\n", 0o644).unwrap();
        assert_eq!(
            std::fs::read_to_string(outside.join("secret")).unwrap(),
            "outside\n"
        );
        // Missing folders are made; emptied ones go with the removal.
        root.write_file("new/deep/b", b"b\n", 0o755).unwrap();
        assert!(root.remove("new/deep/b").unwrap());
        assert!(!folder.join("new").exists());
        assert!(root.remove("link").unwrap());
        assert_eq!(
            std::fs::read_to_string(outside.join("secret")).unwrap(),
            "outside\n"
        );
        assert!(!root.remove("missing/x").unwrap());
        assert!(matches!(
            root.write_file("../x", b"x", 0o644),
            Err(Refusal::NotInside)
        ));
    }
}
