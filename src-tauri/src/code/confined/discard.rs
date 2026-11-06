//! Emptying and removing a folder held open (ADR-0124, addendum "a removal
//! by descriptor, and a report that tells the truth"): `discard-git`'s way.
//!
//! The folder is opened once, checked to BE the one meant (its device and
//! inode), and everything in it is reached from that descriptor, never by
//! a path from the root again: a rename of the folder meanwhile changes
//! nothing of what is removed. Each file is opened and held, read, judged
//! (`may_go`, which compares it with what was archived), checked to still
//! be the entry at its name, and unlinked; it is removed only when the held
//! inode has no link left (`st_nlink == 0`). A file the name no longer
//! leads to, or one still linked elsewhere, is "gone elsewhere": named,
//! never counted as removed. The folder itself goes last, by its parent,
//! only while its name still leads to it; nothing above it is ever touched.

/// What emptying a folder did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Emptied {
    /// How many files and links are no longer anywhere.
    pub removed: usize,
    /// Kept: what `may_go` refused (changed since it was archived), or what
    /// cannot be read whole. By path inside the folder.
    pub kept: Vec<String>,
    /// Gone elsewhere: no longer at its name when removed, or still linked
    /// under another name. By path inside the folder (`""`, the folder
    /// itself, renamed meanwhile).
    pub elsewhere: Vec<String>,
    /// The folder itself is removed.
    pub gone: bool,
}

impl Emptied {
    /// Nothing of it stands anywhere.
    #[must_use]
    pub fn whole(&self) -> bool {
        self.gone && self.kept.is_empty() && self.elsewhere.is_empty()
    }
}

#[cfg(all(test, unix))]
pub(crate) use unix_discard::DURING_EMPTY;

#[cfg(unix)]
mod unix_discard {
    use std::ffi::{CStr, CString};
    use std::io::Read as _;
    use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};

    use super::super::unix::{
        entries_of, identity_at, kind_at, last_error, open_dir_at, unlink_at, Root, Walked,
    };
    use super::super::{Kind, Old, Refusal};
    use super::Emptied;

    /// The most of one file read to judge it.
    const MAX_READ: u64 = 256 * 1024 * 1024;
    /// How deep the folder is gone into at most.
    const MAX_DEPTH: usize = 256;

    fn join(prefix: &str, leaf: &str) -> String {
        if prefix.is_empty() {
            leaf.to_string()
        } else {
            format!("{prefix}/{leaf}")
        }
    }

    /// The device, inode and link count of a descriptor.
    fn fstat(fd: &OwnedFd) -> Option<((u64, u64), u64)> {
        // SAFETY: fstat into a zeroed buffer we own, on a descriptor we own.
        let mut stat: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: as above.
        if unsafe { libc::fstat(fd.as_raw_fd(), &mut stat) } != 0 {
            return None;
        }
        #[allow(clippy::unnecessary_cast, clippy::cast_sign_loss)]
        Some((
            (stat.st_dev as u64, stat.st_ino as u64),
            stat.st_nlink as u64,
        ))
    }

    /// Opens the file `name` in `dir` and holds it (never through a link,
    /// never waiting on a fifo).
    fn hold(dir: &OwnedFd, name: &CStr) -> Option<OwnedFd> {
        // SAFETY: openat for reading on a descriptor we own.
        let fd = unsafe {
            libc::openat(
                dir.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
            )
        };
        // SAFETY: a fresh descriptor nobody else owns.
        (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) })
    }

    fn read_link(dir: &OwnedFd, name: &CStr) -> Option<Vec<u8>> {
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
        let read = usize::try_from(read).ok()?;
        buffer.truncate(read);
        Some(buffer)
    }

    /// How a folder inside the one emptied is opened: from its parent's
    /// descriptor (`open_dir_at`), by its name in it and its path inside.
    type OpenChild<'a> = dyn FnMut(&OwnedFd, &CStr, &str) -> std::io::Result<OwnedFd> + 'a;

    #[cfg(test)]
    thread_local! {
        /// Runs once, after the first entry of the folder emptied (tests
        /// only: the folder renamed while it is emptied).
        pub(crate) static DURING_EMPTY: std::cell::RefCell<Option<Box<dyn Fn()>>> =
            const { std::cell::RefCell::new(None) };
    }

    /// Empties `dir` (held), reached only from it.
    fn empty(
        dir: &OwnedFd,
        prefix: &str,
        depth: usize,
        open_child: &mut OpenChild<'_>,
        may_go: &mut dyn FnMut(&str, &Old) -> bool,
        out: &mut Emptied,
    ) -> std::io::Result<()> {
        if depth > MAX_DEPTH {
            out.kept.push(prefix.to_string());
            return Ok(());
        }
        for (index, (raw, _, _)) in entries_of(dir)?.into_iter().enumerate() {
            #[cfg(test)]
            if depth == 0 && index == 1 {
                DURING_EMPTY.with(|hook| {
                    if let Some(hook) = hook.borrow_mut().take() {
                        hook();
                    }
                });
            }
            let _ = index;
            let Ok(name) = CString::new(raw.clone()) else {
                continue;
            };
            let rel = join(prefix, &String::from_utf8_lossy(&raw));
            match kind_at(dir, &name) {
                Ok(Kind::Missing) => out.elsewhere.push(rel),
                Ok(Kind::Folder) => {
                    let Ok(child) = open_child(dir, &name, &rel) else {
                        out.elsewhere.push(rel);
                        continue;
                    };
                    let Some((identity, _)) = fstat(&child) else {
                        out.kept.push(rel);
                        continue;
                    };
                    empty(&child, &rel, depth + 1, open_child, may_go, out)?;
                    // By its parent, while the name still leads to it.
                    if identity_at(dir, &name) != Some(identity) {
                        out.elsewhere.push(rel);
                    } else if unlink_at(dir, &name, true).is_err() {
                        // Not empty: what stays in it is named already.
                    }
                }
                Ok(Kind::File) => {
                    let Some(held) = hold(dir, &name) else {
                        out.elsewhere.push(rel);
                        continue;
                    };
                    let Some((identity, _)) = fstat(&held) else {
                        out.kept.push(rel);
                        continue;
                    };
                    let mut bytes = Vec::new();
                    let read = std::fs::File::from(held.try_clone()?)
                        .take(MAX_READ.saturating_add(1))
                        .read_to_end(&mut bytes);
                    if read.is_err() || bytes.len() as u64 > MAX_READ {
                        out.kept.push(rel);
                        continue;
                    }
                    if !may_go(&rel, &Old::File(bytes)) {
                        out.kept.push(rel);
                        continue;
                    }
                    if identity_at(dir, &name) != Some(identity) {
                        out.elsewhere.push(rel);
                        continue;
                    }
                    if unlink_at(dir, &name, false).is_err() {
                        out.elsewhere.push(rel);
                        continue;
                    }
                    // Removed only when no link to it is left anywhere.
                    match fstat(&held) {
                        Some((_, 0)) => out.removed += 1,
                        _ => out.elsewhere.push(rel),
                    }
                }
                Ok(Kind::Link) => {
                    let Some(identity) = identity_at(dir, &name) else {
                        out.elsewhere.push(rel);
                        continue;
                    };
                    let Some(target) = read_link(dir, &name) else {
                        out.kept.push(rel);
                        continue;
                    };
                    if !may_go(&rel, &Old::Link(target)) {
                        out.kept.push(rel);
                        continue;
                    }
                    if identity_at(dir, &name) != Some(identity)
                        || unlink_at(dir, &name, false).is_err()
                    {
                        out.elsewhere.push(rel);
                        continue;
                    }
                    out.removed += 1;
                }
                Ok(Kind::Other) | Err(_) => out.kept.push(rel),
            }
        }
        Ok(())
    }

    impl Root {
        /// Empties the folder `name` and removes it, only when it IS
        /// `identity`, everything reached from one descriptor held on it
        /// (see the module). `may_go` judges each file and link by its path
        /// inside the folder and what it holds now.
        pub fn empty_held(
            &self,
            name: &str,
            identity: (u64, u64),
            may_go: &mut dyn FnMut(&str, &Old) -> bool,
        ) -> Result<Emptied, Refusal> {
            let Some(Walked { parent, last, .. }) = self.walk_unfenced(name, false)? else {
                return Err(Refusal::NotInside);
            };
            let dir = open_dir_at(&parent, &last).map_err(|_| Refusal::NotInside)?;
            if fstat(&dir).map(|(found, _)| found) != Some(identity) {
                return Err(Refusal::NotInside);
            }
            let mut out = Emptied::default();
            let mut open_child = |dir: &OwnedFd, child: &CStr, _rel: &str| open_dir_at(dir, child);
            empty(&dir, "", 0, &mut open_child, may_go, &mut out).map_err(Refusal::Io)?;
            // The folder itself, last, by its parent, only while its name
            // still leads to it; nothing above it is touched.
            if identity_at(&parent, &last) != Some(identity) {
                out.elsewhere.push(String::new());
            } else {
                out.gone = unlink_at(&parent, &last, true).is_ok();
            }
            Ok(out)
        }

        /// Empties the folder `held` holds open (checked to BE `identity`),
        /// through that descriptor only, whatever its name is meanwhile;
        /// then removes it by its parent under `name`, only while `name`
        /// still leads to it (else it is named elsewhere).
        pub fn empty_through(
            &self,
            held: &super::super::ReadRoot,
            name: &str,
            identity: (u64, u64),
            may_go: &mut dyn FnMut(&str, &Old) -> bool,
        ) -> Result<Emptied, Refusal> {
            let dir = &held.root().fd;
            if fstat(dir).map(|(found, _)| found) != Some(identity) {
                return Err(Refusal::NotInside);
            }
            let mut out = Emptied::default();
            let mut open_child = |dir: &OwnedFd, child: &CStr, _rel: &str| open_dir_at(dir, child);
            empty(dir, "", 0, &mut open_child, may_go, &mut out).map_err(Refusal::Io)?;
            match self.walk_unfenced(name, false)? {
                Some(Walked { parent, last, .. })
                    if identity_at(&parent, &last) == Some(identity) =>
                {
                    out.gone = unlink_at(&parent, &last, true).is_ok();
                }
                _ => out.elsewhere.push(String::new()),
            }
            Ok(out)
        }

        /// The file `name`, read through a descriptor held on it, only when
        /// it IS `identity`; `None` past `max` or when it cannot be read.
        pub fn read_held(&self, name: &str, identity: (u64, u64), max: u64) -> Option<Vec<u8>> {
            let Walked { parent, last, .. } = self.walk_unfenced(name, false).ok()??;
            let held = hold(&parent, &last)?;
            if fstat(&held).map(|(found, _)| found) != Some(identity) {
                return None;
            }
            let mut bytes = Vec::new();
            std::fs::File::from(held)
                .take(max.saturating_add(1))
                .read_to_end(&mut bytes)
                .ok()?;
            (bytes.len() as u64 <= max).then_some(bytes)
        }

        /// Removes the file `name` only when it IS `identity` and `may_go`
        /// says so: held, read, unlinked, removed when no link is left.
        pub fn remove_held_file(
            &self,
            name: &str,
            identity: (u64, u64),
            may_go: &mut dyn FnMut(&Old) -> bool,
        ) -> Result<Emptied, Refusal> {
            let Some(Walked { parent, last, .. }) = self.walk_unfenced(name, false)? else {
                return Err(Refusal::NotInside);
            };
            let mut out = Emptied::default();
            let Some(held) = hold(&parent, &last) else {
                out.elsewhere.push(String::new());
                return Ok(out);
            };
            if fstat(&held).map(|(found, _)| found) != Some(identity) {
                return Err(Refusal::NotInside);
            }
            let mut bytes = Vec::new();
            std::fs::File::from(held.try_clone().map_err(Refusal::Io)?)
                .take(MAX_READ)
                .read_to_end(&mut bytes)
                .map_err(Refusal::Io)?;
            if !may_go(&Old::File(bytes)) {
                out.kept.push(String::new());
                return Ok(out);
            }
            if identity_at(&parent, &last) != Some(identity) {
                out.elsewhere.push(String::new());
                return Ok(out);
            }
            unlink_at(&parent, &last, false).map_err(|_| Refusal::Io(last_error()))?;
            match fstat(&held) {
                Some((_, 0)) => {
                    out.removed = 1;
                    out.gone = true;
                }
                _ => out.elsewhere.push(String::new()),
            }
            Ok(out)
        }
    }
}

#[cfg(not(unix))]
mod portable_discard {
    use super::super::portable::Root;
    use super::super::{Old, Refusal};
    use super::Emptied;

    impl Root {
        /// Not offered without descriptors: the person removes it.
        pub fn empty_held(
            &self,
            _name: &str,
            _identity: (u64, u64),
            _may_go: &mut dyn FnMut(&str, &Old) -> bool,
        ) -> Result<Emptied, Refusal> {
            Err(Refusal::NotInside)
        }

        pub fn remove_held_file(
            &self,
            _name: &str,
            _identity: (u64, u64),
            _may_go: &mut dyn FnMut(&Old) -> bool,
        ) -> Result<Emptied, Refusal> {
            Err(Refusal::NotInside)
        }

        pub fn read_held(&self, _name: &str, _identity: (u64, u64), _max: u64) -> Option<Vec<u8>> {
            None
        }

        pub fn empty_through(
            &self,
            _held: &super::super::ReadRoot,
            _name: &str,
            _identity: (u64, u64),
            _may_go: &mut dyn FnMut(&str, &Old) -> bool,
        ) -> Result<Emptied, Refusal> {
            Err(Refusal::NotInside)
        }
    }
}
