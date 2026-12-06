//! Forgetting a wiki (lot C8.3, ADR-0144, ninth pass): by descriptor and not
//! by a path built again, so no link in the store's folder takes the removal
//! to a folder that is not the wiki's.

use std::ffi::OsStr;
use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;

use serde::Serialize;

use super::{failed, folder_id, is_key_dir, manifest_at, part_name_is_ours, AppError, DIR_NAME};

/// What forgetting the wiki of a folder in one key's folder came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Forgetting {
    /// A wiki was kept there and is gone.
    Forgot,
    /// None was kept (a forgetting an earlier run did not finish, if there
    /// was one, is finished by a status).
    Nothing,
    /// None was kept, but what a forgetting cut short had left (its mark,
    /// its state, its parts) was cleared now, when the person asked to
    /// forget (C8.3 fin, B41).
    Finished,
    /// Another process holds the wiki's lock: left as it is.
    Busy,
    /// The key's folder is a link (or was made one while looking): never
    /// followed, left as it is (ninth pass, B36).
    Linked,
    /// The key's folder went, or was swapped for another, while looking.
    Gone,
}

/// What forgetting the other keys' wikis of a folder did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Others {
    /// Wikis removed, one for each other key's folder that kept one, and
    /// the remains of a forgetting cut short that were cleared (B41).
    pub forgotten: usize,
    /// Wikis left because another process was writing them at that moment.
    pub busy: usize,
    /// Key folders left because they are links: never followed (ninth
    /// pass, B36).
    pub linked: usize,
    /// Key folders where the forgetting failed: the others were still done
    /// (ninth pass, B39).
    pub failed: usize,
}

/// What the other keys' folders keep of a folder's wiki, as the person is
/// told it before they ask to forget it (ninth pass, B40).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// Wikis kept under other keys, and the remains of a forgetting cut
    /// short under other keys (C8.3 fin, B41): the person is told of both,
    /// and the same confirmed gesture clears both.
    pub count: usize,
    /// What they take on disk.
    pub bytes: u64,
    /// Folders named like a key's that are links, never followed.
    pub linked: usize,
}

/// The file an interrupted forgetting leaves (ninth pass, B39): the
/// manifest, renamed in its own folder. A wiki with no manifest is none, so
/// the rename is the whole of the forgetting; what follows only clears the
/// state and the parts, and a later forgetting or status finishes it.
fn forgetting_name(id: &str) -> String {
    format!(".forgetting-{id}")
}

/// The steps a forgetting goes through, for a test to cut or disturb.
#[cfg(test)]
type StepHook = Box<dyn FnMut(&str, &OsStr) -> Result<(), String> + Send>;

#[cfg(test)]
static STEP_HOOKS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<PathBuf, StepHook>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// Sets the hook of the forgettings of `folder` (a test's own folder): it is
/// told each step and the key folder it is for (`listed`, `opened`, `locked`, `renamed`, `state`) and an
/// `Err` cuts the forgetting there, as a crash would.
#[cfg(test)]
pub fn on_forget_step(folder: &Path, hook: Option<StepHook>) {
    let mut hooks = STEP_HOOKS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match hook {
        Some(hook) => {
            hooks.insert(folder.to_path_buf(), hook);
        }
        None => {
            hooks.remove(folder);
        }
    }
}

#[cfg(test)]
fn step(folder: &Path, label: &str, key: &OsStr) -> Result<(), AppError> {
    let mut hooks = STEP_HOOKS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match hooks.get_mut(folder) {
        Some(hook) => hook(label, key).map_err(|cause| failed(format!("cut at {label}: {cause}"))),
        None => Ok(()),
    }
}

#[cfg(not(test))]
#[allow(clippy::unnecessary_wraps)]
fn step(_folder: &Path, _label: &str, _key: &OsStr) -> Result<(), AppError> {
    Ok(())
}

/// Clears what a forgotten wiki left: its state and its parts, then the
/// file that says it was being forgotten. When a wiki was kept again at the
/// same place since (its manifest is there), only the file goes: the parts
/// beside it are that wiki's.
fn finish_forgetting(dir: &at::Dir, folder: &Path, key: &OsStr) -> Result<(), AppError> {
    let id = folder_id(folder);
    let marker = forgetting_name(&id);
    if dir.stat(OsStr::new(&marker)).is_err() {
        return Ok(());
    }
    let kept_again = dir
        .stat(OsStr::new(&format!("{id}.wiki")))
        .is_ok_and(|stat| stat.kind == at::Kind::File);
    if !kept_again {
        remove_quietly(dir, OsStr::new(&format!("{id}.state")))?;
        step(folder, "state", key)?;
        for name in dir.names().map_err(failed)? {
            if name
                .to_str()
                .is_some_and(|name| part_name_is_ours(name, &id))
            {
                remove_quietly(dir, &name)?;
            }
        }
    }
    remove_quietly(dir, OsStr::new(&marker))
}

/// Removes `name` from `dir` (the link itself if it is one, never its
/// target); one that is not there is as good as removed.
fn remove_quietly(dir: &at::Dir, name: &OsStr) -> Result<(), AppError> {
    match dir.unlink(name) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(failed(error)),
    }
}

/// Whether to forget what is kept, or only to finish a forgetting that was
/// interrupted.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Forget,
    Finish,
}

/// Forgets the wiki of `folder` kept in the key's folder `name` of `root`
/// (the store's folder), working by descriptor and never by a path built
/// again (ninth pass, B36, B39):
///
/// - the key's folder is looked at without following a link (a link is
///   left, [`Forgetting::Linked`]), opened without following one, and its
///   identity is checked again under the wiki's lock: what is removed is in
///   the folder that was listed, whatever is swapped for it meanwhile;
/// - the lock is taken in the folder opened, so it never makes a key's
///   folder that is gone;
/// - the manifest is renamed first, which makes the wiki none at once and
///   whole: a forgetting cut short leaves none, and what remains is cleared
///   by the next forgetting or status.
fn forget_named(
    root: &at::Dir,
    name: &OsStr,
    folder: &Path,
    mode: Mode,
) -> Result<Forgetting, AppError> {
    let id = folder_id(folder);
    let listed = match root.stat(name) {
        Ok(stat) => stat,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Forgetting::Gone),
        Err(error) => return Err(failed(error)),
    };
    match listed.kind {
        at::Kind::Link => return Ok(Forgetting::Linked),
        at::Kind::Dir => {}
        _ => return Ok(Forgetting::Gone),
    }
    step(folder, "listed", name)?;
    let dir = match root.open_dir(name) {
        Ok(dir) => dir,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Forgetting::Gone),
        Err(error) if at::is_link_refusal(&error) => return Ok(Forgetting::Linked),
        Err(error) => return Err(failed(error)),
    };
    let opened = dir.fstat().map_err(failed)?;
    if !opened.same(&listed) {
        return Ok(Forgetting::Gone);
    }
    step(folder, "opened", name)?;
    let manifest = std::ffi::OsString::from(format!("{id}.wiki"));
    let marker = forgetting_name(&id);
    let kept = dir
        .stat(&manifest)
        .is_ok_and(|stat| stat.kind == at::Kind::File);
    let half = dir.stat(OsStr::new(&marker)).is_ok();
    // Nothing kept and nothing half forgotten: no lock is taken, no file
    // is made.
    if !kept && !half {
        return Ok(Forgetting::Nothing);
    }
    // Only the remains of a forgetting, no wiki: clearing them is what the
    // person asked for, and it is told apart from "nothing was kept".
    let remains_only = !kept && half;
    let lock = std::ffi::OsString::from(format!("{id}.lock"));
    // A lock another holder has is Busy, at once: no wait here, so a
    // status (which finishes a cut forgetting) never pays for a wiki
    // another process is writing. A lock this process let go is free at
    // once: every holder gives it back by an unlock (`file_lock::Locked`),
    // which a process spawned at that moment does not keep held.
    let Some(_held) = dir.lock(&lock).map_err(failed)? else {
        return Ok(Forgetting::Busy);
    };
    step(folder, "locked", name)?;
    // Under the lock, the name still is the folder that was opened.
    match root.stat(name) {
        Ok(now) if now.same(&opened) => {}
        _ => return Ok(Forgetting::Gone),
    }
    finish_forgetting(&dir, folder, name)?;
    if mode == Mode::Finish
        || !dir
            .stat(&manifest)
            .is_ok_and(|stat| stat.kind == at::Kind::File)
    {
        return Ok(if remains_only && mode == Mode::Forget {
            Forgetting::Finished
        } else {
            Forgetting::Nothing
        });
    }
    dir.rename(&manifest, OsStr::new(&marker)).map_err(failed)?;
    step(folder, "renamed", name)?;
    finish_forgetting(&dir, folder, name)?;
    Ok(Forgetting::Forgot)
}

/// Forgets the wiki of `folder` in the key's folder `dir`: its manifest,
/// its state, its parts, a manifest that does not open included (the
/// person asked). Another key's folder, and the older place, are never
/// touched (seventh pass, M11); a key's folder that is a link is left
/// (ninth pass, B36).
pub fn forget(dir: &Path, folder: &Path) -> Result<Forgetting, AppError> {
    named_in(dir, folder, Mode::Forget)
}

/// Finishes a forgetting of `folder` that was cut short in the key's
/// folder `dir`, if one was.
pub fn finish_interrupted(dir: &Path, folder: &Path) -> Result<Forgetting, AppError> {
    named_in(dir, folder, Mode::Finish)
}

fn named_in(dir: &Path, folder: &Path, mode: Mode) -> Result<Forgetting, AppError> {
    let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) else {
        return Ok(Forgetting::Nothing);
    };
    let root = match at::Dir::open_path(parent) {
        Ok(root) => root,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Forgetting::Nothing)
        }
        Err(error) => return Err(failed(error)),
    };
    forget_named(&root, name, folder, mode)
}

/// What the other keys' folders keep of the wiki of `folder`, `own`'s folder
/// excepted: counted, never opened, never followed through a link.
#[must_use]
pub fn others_found(data_dir: &Path, folder: &Path, own: Option<&Path>) -> Found {
    let mut found = Found::default();
    let store = data_dir.join(DIR_NAME);
    let Ok(listing) = std::fs::read_dir(&store) else {
        return found;
    };
    let id = folder_id(folder);
    for entry in listing.flatten() {
        let name = entry.file_name();
        if !name.to_str().is_some_and(is_key_dir) || own.and_then(Path::file_name) == Some(&name) {
            continue;
        }
        let dir = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&dir) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            found.linked += 1;
            continue;
        }
        let kept = std::fs::symlink_metadata(manifest_at(&dir, folder))
            .is_ok_and(|meta| meta.file_type().is_file());
        // What a forgetting cut short left (its mark, whatever it is, as
        // the forgetting itself takes it): counted as one more thing to
        // clear, never as a wiki another program could read (B41).
        let half = std::fs::symlink_metadata(dir.join(forgetting_name(&id))).is_ok();
        if !meta.is_dir() || !(kept || half) {
            continue;
        }
        found.count += 1;
        let Ok(files) = std::fs::read_dir(&dir) else {
            continue;
        };
        for file in files.flatten() {
            let file_name = file.file_name().to_string_lossy().into_owned();
            let ours = file_name == format!("{id}.wiki")
                || file_name == format!("{id}.state")
                || file_name == forgetting_name(&id)
                || part_name_is_ours(&file_name, &id);
            if let (true, Ok(meta)) = (ours, file.metadata()) {
                if meta.file_type().is_file() {
                    found.bytes += meta.len();
                }
            }
        }
    }
    found
}

/// Forgets the wikis of `folder` the other keys' folders keep (another
/// program's, or a key made again), `own` excepted: the manifest, the
/// state and the parts of each, as [`forget`] removes one. `own` is the
/// folder of the key this program uses, and it is needed: a program that
/// does not know which wiki is its own forgets none (ninth pass, B37). It
/// is the person's to ask, once they confirmed, and nothing calls it on its
/// own (eighth pass, B32; ninth pass, B40). A wiki another process holds
/// the lock of is left, and counted; a key's folder that is a link is left
/// and counted; one that fails does not stop the others (ninth pass, B36,
/// B39). The older place and the other folders of the same key are never
/// touched.
pub fn forget_others(data_dir: &Path, folder: &Path, own: &Path) -> Result<Others, AppError> {
    let mut done = Others::default();
    let root = match at::Dir::open_path(&data_dir.join(DIR_NAME)) {
        Ok(root) => root,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(done),
        Err(error) => return Err(failed(error)),
    };
    let mut names: Vec<std::ffi::OsString> = root
        .names()
        .map_err(failed)?
        .into_iter()
        .filter(|name| name.to_str().is_some_and(is_key_dir))
        .filter(|name| own.file_name() != Some(name.as_os_str()))
        .collect();
    names.sort();
    for name in names {
        match forget_named(&root, &name, folder, Mode::Forget) {
            Ok(Forgetting::Forgot | Forgetting::Finished) => done.forgotten += 1,
            Ok(Forgetting::Busy) => done.busy += 1,
            Ok(Forgetting::Linked) => done.linked += 1,
            Ok(Forgetting::Nothing | Forgetting::Gone) => {}
            Err(_) => done.failed += 1,
        }
    }
    Ok(done)
}

/// What a folder's descriptor can do here, by name and without following a
/// link: `openat`, `fstatat`, `unlinkat` and `renameat` on Unix.
#[cfg(unix)]
mod at {
    use std::ffi::{CString, OsStr, OsString};
    use std::io;
    use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
    use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
    use std::path::Path;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Kind {
        Dir,
        File,
        Link,
        Other,
    }

    #[derive(Clone, Copy, Debug)]
    pub struct Stat {
        dev: u64,
        ino: u64,
        pub kind: Kind,
    }

    impl Stat {
        /// Whether both are the same folder (same device, same inode).
        pub fn same(&self, other: &Stat) -> bool {
            self.dev == other.dev && self.ino == other.ino
        }
    }

    fn c_name(name: &OsStr) -> io::Result<CString> {
        CString::new(name.as_bytes()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))
    }

    // The widths of `st_dev`, `st_ino` and `st_mode` differ by system (a
    // cast or a `u32::from` that is an identity on one is a widening on the
    // other: `st_mode` is a `u16` on macOS and a `u32` on Linux).
    #[allow(clippy::unnecessary_cast, clippy::useless_conversion)]
    fn stat_of(raw: &libc::stat) -> Stat {
        let mode = u32::from(raw.st_mode) & u32::from(libc::S_IFMT);
        let kind = if mode == u32::from(libc::S_IFDIR) {
            Kind::Dir
        } else if mode == u32::from(libc::S_IFREG) {
            Kind::File
        } else if mode == u32::from(libc::S_IFLNK) {
            Kind::Link
        } else {
            Kind::Other
        };
        Stat {
            dev: raw.st_dev as u64,
            ino: raw.st_ino as u64,
            kind,
        }
    }

    /// Whether opening a folder that was a folder a moment ago failed
    /// because a link took its place.
    pub fn is_link_refusal(error: &io::Error) -> bool {
        matches!(
            error.raw_os_error(),
            Some(code) if code == libc::ELOOP || code == libc::ENOTDIR
        )
    }

    /// An open folder.
    pub struct Dir(OwnedFd);

    impl Dir {
        /// The folder at `path`, a link in `path` itself followed (the data
        /// folder is the person's to place); everything below it is not.
        pub fn open_path(path: &Path) -> io::Result<Dir> {
            let name = c_name(path.as_os_str())?;
            // SAFETY: `name` is a NUL-terminated path that outlives the call.
            let fd = unsafe {
                libc::open(
                    name.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
                )
            };
            Self::owned(fd)
        }

        fn owned(fd: libc::c_int) -> io::Result<Dir> {
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: `fd` is a new descriptor nothing else owns.
            Ok(Dir(unsafe { OwnedFd::from_raw_fd(fd) }))
        }

        /// The folder `name` below this one, never through a link.
        pub fn open_dir(&self, name: &OsStr) -> io::Result<Dir> {
            let name = c_name(name)?;
            // SAFETY: `name` is NUL-terminated and outlives the call.
            let fd = unsafe {
                libc::openat(
                    self.0.as_raw_fd(),
                    name.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                )
            };
            Self::owned(fd)
        }

        /// What `name` below this folder is, a link not followed.
        pub fn stat(&self, name: &OsStr) -> io::Result<Stat> {
            let name = c_name(name)?;
            // SAFETY: `raw` is plain data the call fills, `name` is NUL-terminated.
            let mut raw: libc::stat = unsafe { std::mem::zeroed() };
            let done = unsafe {
                libc::fstatat(
                    self.0.as_raw_fd(),
                    name.as_ptr(),
                    &mut raw,
                    libc::AT_SYMLINK_NOFOLLOW,
                )
            };
            if done < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(stat_of(&raw))
        }

        /// What this folder itself is.
        pub fn fstat(&self) -> io::Result<Stat> {
            // SAFETY: `raw` is plain data the call fills.
            let mut raw: libc::stat = unsafe { std::mem::zeroed() };
            let done = unsafe { libc::fstat(self.0.as_raw_fd(), &mut raw) };
            if done < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(stat_of(&raw))
        }

        /// The names in this folder.
        pub fn names(&self) -> io::Result<Vec<OsString>> {
            // SAFETY: the duplicate is a new descriptor `fdopendir` takes
            // over; `closedir` closes it. `readdir`'s entry is read before
            // the next call.
            unsafe {
                let copy = libc::dup(self.0.as_raw_fd());
                if copy < 0 {
                    return Err(io::Error::last_os_error());
                }
                let stream = libc::fdopendir(copy);
                if stream.is_null() {
                    let error = io::Error::last_os_error();
                    libc::close(copy);
                    return Err(error);
                }
                libc::rewinddir(stream);
                let mut names = Vec::new();
                loop {
                    let entry = libc::readdir(stream);
                    if entry.is_null() {
                        break;
                    }
                    let name = std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()).to_bytes();
                    if name != b"." && name != b".." {
                        names.push(OsString::from_vec(name.to_vec()));
                    }
                }
                libc::closedir(stream);
                Ok(names)
            }
        }

        /// Takes the exclusive lock in the file `name` of this folder (made
        /// if it is not there, a link never followed), `None` when another
        /// holder has it. Given back by an unlock when the value returned is
        /// dropped.
        pub fn lock(&self, name: &OsStr) -> io::Result<Option<crate::file_lock::Locked>> {
            let name = c_name(name)?;
            // SAFETY: `name` is NUL-terminated and outlives the call.
            let fd = unsafe {
                libc::openat(
                    self.0.as_raw_fd(),
                    name.as_ptr(),
                    libc::O_RDWR | libc::O_CREAT | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                    0o600 as libc::c_uint,
                )
            };
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: `fd` is a new descriptor nothing else owns.
            let file = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(fd) });
            crate::file_lock::Locked::try_take(file)
        }

        /// Removes the file `name` of this folder (a link itself, never
        /// its target).
        pub fn unlink(&self, name: &OsStr) -> io::Result<()> {
            let name = c_name(name)?;
            // SAFETY: `name` is NUL-terminated and outlives the call.
            let done = unsafe { libc::unlinkat(self.0.as_raw_fd(), name.as_ptr(), 0) };
            if done < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }

        /// Renames `from` to `to`, both in this folder.
        pub fn rename(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
            let (from, to) = (c_name(from)?, c_name(to)?);
            let fd = self.0.as_raw_fd();
            // SAFETY: both names are NUL-terminated and outlive the call.
            let done = unsafe { libc::renameat(fd, from.as_ptr(), fd, to.as_ptr()) };
            if done < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }
    }
}

/// The same by path where there is no descriptor to work by (Windows): a
/// link or a reparse point is looked at and refused, never followed.
#[cfg(not(unix))]
mod at {
    use std::ffi::{OsStr, OsString};
    use std::io;
    use std::path::{Path, PathBuf};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Kind {
        Dir,
        File,
        Link,
        Other,
    }

    #[derive(Clone, Copy, Debug)]
    pub struct Stat {
        pub kind: Kind,
    }

    impl Stat {
        /// There is no identity to compare here: the kind decides.
        pub fn same(&self, other: &Stat) -> bool {
            self.kind == other.kind
        }
    }

    fn kind_of(meta: &std::fs::Metadata) -> Kind {
        #[cfg(windows)]
        let reparse = {
            use std::os::windows::fs::MetadataExt as _;
            meta.file_attributes() & 0x400 != 0
        };
        #[cfg(not(windows))]
        let reparse = false;
        if meta.file_type().is_symlink() || reparse {
            Kind::Link
        } else if meta.is_dir() {
            Kind::Dir
        } else if meta.is_file() {
            Kind::File
        } else {
            Kind::Other
        }
    }

    pub fn is_link_refusal(error: &io::Error) -> bool {
        error.kind() == io::ErrorKind::InvalidInput
    }

    pub struct Dir(PathBuf);

    impl Dir {
        pub fn open_path(path: &Path) -> io::Result<Dir> {
            if std::fs::metadata(path)?.is_dir() {
                Ok(Dir(path.to_path_buf()))
            } else {
                Err(io::Error::from(io::ErrorKind::InvalidInput))
            }
        }

        pub fn open_dir(&self, name: &OsStr) -> io::Result<Dir> {
            let path = self.0.join(name);
            match kind_of(&std::fs::symlink_metadata(&path)?) {
                Kind::Dir => Ok(Dir(path)),
                _ => Err(io::Error::from(io::ErrorKind::InvalidInput)),
            }
        }

        pub fn stat(&self, name: &OsStr) -> io::Result<Stat> {
            let meta = std::fs::symlink_metadata(self.0.join(name))?;
            Ok(Stat {
                kind: kind_of(&meta),
            })
        }

        pub fn fstat(&self) -> io::Result<Stat> {
            let meta = std::fs::symlink_metadata(&self.0)?;
            Ok(Stat {
                kind: kind_of(&meta),
            })
        }

        pub fn names(&self) -> io::Result<Vec<OsString>> {
            std::fs::read_dir(&self.0)?
                .map(|entry| entry.map(|entry| entry.file_name()))
                .collect()
        }

        pub fn lock(&self, name: &OsStr) -> io::Result<Option<crate::file_lock::Locked>> {
            let file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(self.0.join(name))?;
            crate::file_lock::Locked::try_take(file)
        }

        pub fn unlink(&self, name: &OsStr) -> io::Result<()> {
            std::fs::remove_file(self.0.join(name))
        }

        pub fn rename(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
            std::fs::rename(self.0.join(from), self.0.join(to))
        }
    }
}

/// The two layers that keep a removal from following a link (ninth pass,
/// B36), each shown alone: the listing sees a link as a link, and the open
/// refuses one. Each is also covered by the other (a link listed as a
/// folder is refused by the open, a link that the listing missed fails the
/// identity check), so no test of the whole forgetting can tell one layer
/// from the other: these two can.
// Two attributes, not `all(test, unix)`: clippy's allowance of `unwrap` in
// tests knows a plain `cfg(test)` only.
#[cfg(test)]
#[cfg(unix)]
mod layer_tests {
    use super::at;
    use std::ffi::OsStr;

    fn root_with_a_link() -> (tempfile::TempDir, at::Dir) {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("real")).unwrap();
        std::os::unix::fs::symlink(tmp.path().join("real"), tmp.path().join("link")).unwrap();
        let root = at::Dir::open_path(tmp.path()).unwrap();
        (tmp, root)
    }

    #[test]
    fn the_listing_sees_a_link_as_a_link_and_a_folder_as_a_folder() {
        let (_tmp, root) = root_with_a_link();
        assert_eq!(root.stat(OsStr::new("link")).unwrap().kind, at::Kind::Link);
        assert_eq!(root.stat(OsStr::new("real")).unwrap().kind, at::Kind::Dir);
    }

    #[test]
    fn the_open_refuses_a_link_and_opens_a_folder() {
        let (_tmp, root) = root_with_a_link();
        let refused = root
            .open_dir(OsStr::new("link"))
            .err()
            .expect("a link is opened");
        assert!(at::is_link_refusal(&refused), "{refused:?}");
        assert!(root.open_dir(OsStr::new("real")).is_ok());
    }
}

/// A status finishes a cut forgetting under the wiki's lock (ninth pass,
/// B39); it never waits for that lock (test hygiene, second pass).
#[cfg(test)]
mod lock_tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    /// A kept wiki of a folder, in a key's folder of its own.
    fn kept() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let folder = tmp.path().join("proj");
        std::fs::create_dir_all(&folder).unwrap();
        let dir = tmp.path().join("store").join("k1");
        std::fs::create_dir_all(&dir).unwrap();
        let id = super::folder_id(&folder);
        std::fs::write(dir.join(format!("{id}.wiki")), b"x").unwrap();
        (tmp, folder, dir)
    }

    /// (audit of the first pass, M1) A status of a wiki another holder is
    /// writing answers at once: the forgetting it finishes is Busy without
    /// a wait (it waited 2 s, asleep on a thread of the runtime).
    #[test]
    fn a_status_never_waits_for_a_wiki_another_holder_writes() {
        let (_tmp, folder, dir) = kept();
        let held = super::super::try_lock(&dir, &folder)
            .unwrap()
            .expect("control: the lock is taken");
        let started = std::time::Instant::now();
        let got = super::finish_interrupted(&dir, &folder).unwrap();
        let waited = started.elapsed();
        drop(held);
        assert_eq!(got, super::Forgetting::Busy, "control: the lock was held");
        assert!(
            waited < std::time::Duration::from_millis(500),
            "a status's finish waited {waited:?} on a lock another holder keeps"
        );
    }

    /// The cause of b39's mark left behind and of b32's wiki counted as
    /// another process's: a lock this process let go, read as held while a
    /// child spawned at that moment carried a copy of its descriptor. Given
    /// back by an unlock, it is free at once, every time, while four threads
    /// spawn processes (no wait, no second try).
    #[test]
    fn a_wiki_lock_let_go_while_processes_spawn_is_never_another_holders() {
        let (_tmp, folder, dir) = kept();
        let stop = Arc::new(AtomicBool::new(false));
        let spawners: Vec<_> = (0..4)
            .map(|_| {
                let stop = stop.clone();
                std::thread::spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        let mut command = if cfg!(windows) {
                            let mut command = std::process::Command::new("cmd");
                            command.args(["/C", "exit"]);
                            command
                        } else {
                            std::process::Command::new("true")
                        };
                        let _ = command.output();
                    }
                })
            })
            .collect();
        let mut busy = 0;
        for _ in 0..500 {
            let held = super::super::try_lock(&dir, &folder)
                .unwrap()
                .expect("free");
            drop(held);
            if super::finish_interrupted(&dir, &folder).unwrap() == super::Forgetting::Busy {
                busy += 1;
            }
        }
        stop.store(true, Ordering::Relaxed);
        for spawner in spawners {
            spawner.join().unwrap();
        }
        assert_eq!(busy, 0, "a lock let go read as another holder's");
    }
}
