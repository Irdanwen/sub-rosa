//! A tree read whole, and the names that differ between two (lot C7.4): what
//! a team's checks export and what its harness guard compares.

use std::collections::BTreeMap;

use super::{failed, Store, TreeEntry};
use crate::domain::types::AppError;

/// [`split_nul`], refusing a name that is not UTF-8 rather than dropping
/// it.
fn split_nul_strict(bytes: &[u8]) -> Result<Vec<&str>, AppError> {
    bytes
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .map(|part| {
            std::str::from_utf8(part).map_err(|_| failed("git named a path that is not UTF-8"))
        })
        .collect()
}

impl Store {
    /// Every entry of `tree`, recursively (files, links, gitlinks), by
    /// name: what a team's checks export into a disposable folder (lot
    /// C7.4). An error when the tree cannot be read.
    pub(crate) fn tree_files(&self, tree: &str) -> Result<BTreeMap<String, TreeEntry>, AppError> {
        let out = self.git(&["ls-tree", "-r", "-z", "--full-tree", tree])?;
        let mut found = BTreeMap::new();
        for line in split_nul_strict(&out)? {
            let Some((meta, name)) = line.split_once('\t') else {
                return Err(failed("git listed an entry it did not name"));
            };
            let mut meta = meta.split(' ');
            let (Some(mode), Some(_kind), Some(sha)) = (meta.next(), meta.next(), meta.next())
            else {
                return Err(failed("git listed an entry it did not describe"));
            };
            found.insert(
                name.to_string(),
                TreeEntry {
                    mode: mode.to_string(),
                    sha: sha.to_string(),
                },
            );
        }
        Ok(found)
    }

    /// Every name that differs between two trees, none filtered out (a
    /// team's harness guard, lot C7.4, reads them all: a name it would
    /// drop is a change it would not judge).
    pub(crate) fn changed_names(&self, from: &str, to: &str) -> Result<Vec<String>, AppError> {
        if from == to {
            return Ok(Vec::new());
        }
        let out = self.git(&[
            "diff-tree",
            "-r",
            "-z",
            "--no-renames",
            "--name-only",
            from,
            to,
        ])?;
        Ok(split_nul_strict(&out)?
            .into_iter()
            .map(str::to_string)
            .collect())
    }
}
