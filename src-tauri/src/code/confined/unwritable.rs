//! Why a name cannot be written (lot C8.9): the answer of `Root::unwritable`,
//! asked before anything is paid for the name.

/// Why a name cannot be written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unwritable {
    /// The folder that holds it (or the first one that exists on its way)
    /// refuses the app's writes: permissions, or a read-only volume.
    ReadOnly,
    /// The file, or the folder that holds it, carries an immutable or
    /// append-only flag (read on Unix only).
    #[cfg_attr(not(unix), allow(dead_code))]
    Locked,
}

/// Without descriptors the only cause read is a read-only file: a rename over
/// it is refused there.
#[cfg(not(unix))]
impl super::Root {
    pub fn unwritable(&self, name: &str) -> Option<Unwritable> {
        let path = self.place(name, false).ok()??;
        let readonly = std::fs::symlink_metadata(&path)
            .is_ok_and(|meta| meta.is_file() && meta.permissions().readonly());
        readonly.then_some(Unwritable::ReadOnly)
    }
}
