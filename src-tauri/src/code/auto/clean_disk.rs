//! The verdict judges what is on the disk, or it is no green (lot C8.1,
//! pass 9, the pilot's decision 1). A part of [`super`] (`clean.rs`),
//! apart for its size.
//!
//! The clean tree is built from the store's copy of the run's folder (its
//! last tree), never from the folder. A copy that missed a file (git that
//! could not add it, an observation that failed) would be judged in place
//! of what the run left. So the app reads back, itself, out of the run's
//! reach, every file of the run's folder the base tracks or the run
//! changed, and compares it with the copy: a file unreadable, of another
//! kind, absent where the copy has it, present where it has none, or of
//! another content, is a red named; and so is every file the store says
//! it left out of a snapshot (not added, inside a foreign `.git`, a skip
//! git could not place). A green holds only with every file read back and
//! equal: a property, tested over generated trees.

use super::*;
use crate::code::timeline::shadow::TreeEntry;
use crate::code::timeline::{LeftOut, LeftOutWhy};

/// The paths of the store's `left_out` the verdict may never pass over
/// (pass 9): what git could not add, what lies inside a foreign `.git`, a
/// skip git could not place. Folders and files ignored since the start
/// (`Whole`, `OverCap`, `Large`) are no file of the clean tree, and nor is
/// the person's own git folder (`GitMoved`, which the bench's fresh `.git`
/// of each task is: a first real use found every verdict red on it).
#[must_use]
pub fn judged_left_out(list: &[LeftOut]) -> Vec<String> {
    list.iter()
        .filter(|one| {
            matches!(
                one.why,
                LeftOutWhy::NotAdded | LeftOutWhy::Complained | LeftOutWhy::InsideGit
            ) && one.path != ".git"
                && !one.path.starts_with(".git/")
        })
        .map(|one| {
            if one.path.is_empty() {
                crate::tr!("a file the store could not name")
            } else {
                one.path.clone()
            }
        })
        .collect()
}

/// The git object id of a blob of `bytes` (SHA-1, as the store's).
fn blob_id(bytes: &[u8]) -> String {
    let mut hasher = sha1_smol::Sha1::new();
    hasher.update(format!("blob {}\0", bytes.len()).as_bytes());
    hasher.update(bytes);
    hasher.digest().to_string()
}

/// Whether what `name` is on the disk is the copy's `entry`.
fn same_as_the_copy(
    store: &Store,
    root: &Path,
    name: &str,
    entry: Option<&TreeEntry>,
    base: &str,
) -> bool {
    let path = root.join(name);
    let meta = std::fs::symlink_metadata(&path);
    let Some(entry) = entry else {
        // No file in the copy: none on the disk either. A folder is no file
        // (the copy records none): what lies in it is read for itself.
        return match &meta {
            Err(error) => error.kind() == std::io::ErrorKind::NotFound,
            Ok(meta) => meta.is_dir(),
        };
    };
    let Ok(meta) = meta else {
        return false;
    };
    if entry.mode == "120000" {
        return meta.file_type().is_symlink()
            && std::fs::read_link(&path).is_ok_and(|target| {
                let target = target.as_os_str().as_encoded_bytes().to_vec();
                blob_id(&target) == entry.sha
            });
    }
    if !entry.mode.starts_with("100") {
        // A folder or a submodule in the copy: a folder on the disk.
        return meta.is_dir();
    }
    if !meta.file_type().is_file() {
        // A folder, a link, a FIFO, a device where the copy has a file.
        return false;
    }
    let Ok(bytes) = std::fs::read(&path) else {
        // Unreadable (its permissions taken away, a lock): not judged.
        return false;
    };
    if blob_id(&bytes) == entry.sha {
        return true;
    }
    // Pass 10 (the pilot's decision 2): no tolerance of ours, a byte that
    // differs is another content, line ends included. Only the form git
    // itself gives the file, the base's attributes applied (`text`, `eol`),
    // stands for it: asked of git, its attributes read from the base's
    // tree (`GIT_ATTR_SOURCE`), never from the folder the run wrote.
    store
        .blob_id_as_git_adds(name, &bytes, base)
        .is_ok_and(|id| id == entry.sha)
}

/// The files of the run's folder the verdict could not judge as they are
/// on the disk (pass 9): `Err` when the store itself could not be read,
/// which is no green either.
pub(super) fn not_as_on_the_disk(inputs: &Inputs<'_>) -> Result<Vec<String>, String> {
    let mut names = base_files(inputs.store, inputs.start, inputs.opening.tracked.as_ref());
    let changes = inputs
        .store
        .diff(inputs.start, inputs.now)
        .map_err(|error| error.message.clone())?;
    names.extend(
        changes
            .keys()
            .filter(|name| !name.split('/').any(is_cache))
            .cloned(),
    );
    let list: Vec<String> = names.into_iter().collect();
    let entries = inputs
        .store
        .entries(inputs.now, &list)
        .map_err(|error| error.message.clone())?;
    let mut out: BTreeSet<String> = inputs.left_out.iter().cloned().collect();
    for name in &list {
        if !same_as_the_copy(
            inputs.store,
            &inputs.opening.root,
            name,
            entries.get(name),
            inputs.start,
        ) {
            out.insert(name.clone());
        }
    }
    Ok(out.into_iter().collect())
}
