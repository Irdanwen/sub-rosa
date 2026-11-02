//! Reading a file of a commit when a decision depends on it (ADR-0124,
//! addendum "the base is the app's capture", 2026-11-01): git does not check an object against its name
//! when it reads one, and the person's object store is the agent's to write
//! (a loose object rewritten in place reads as the original). So every
//! object on the way, the commit, each tree down to the file, and the blob,
//! is hashed again here and compared with its name before anything of it is
//! used. What the file's attributes say is decided the same way: from the
//! `.gitattributes` blobs found, checked, on the way to it, put in a scratch
//! folder of the view's and read by git there (`check-attr`, which runs
//! nothing), with the person's global attributes file.

use super::{
    bare_in, global_attributes, output_within, Jail, View, DEFAULT_OUTPUT_BYTES, GIT_LIMIT,
};

/// What a commit holds at a name, every object on the way checked.
#[derive(Debug, PartialEq, Eq)]
pub enum VerifiedEntry {
    /// No file there (nothing, a folder or a submodule).
    Absent,
    /// The blob's bytes, as the commit stores them, and whether its
    /// attributes route it to a filter (Git LFS, for one).
    File { bytes: Vec<u8>, filtered: bool },
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Whether `raw` is the object `oid` of type `kind`: git's own name for it,
/// SHA-1 or SHA-256 by the name's length.
fn named(kind: &str, raw: &[u8], oid: &str) -> bool {
    let mut object = format!("{kind} {}\0", raw.len()).into_bytes();
    object.extend_from_slice(raw);
    let computed = if oid.len() == 64 {
        use sha2::Digest as _;
        hex(&sha2::Sha256::digest(&object))
    } else {
        let mut hasher = sha1_smol::Sha1::new();
        hasher.update(&object);
        hex(&hasher.digest().bytes())
    };
    computed.eq_ignore_ascii_case(oid)
}

/// The entries of a raw tree: (mode, name, id).
fn entries(raw: &[u8], id_len: usize) -> Option<Vec<(String, String, String)>> {
    let mut out = Vec::new();
    let mut rest = raw;
    while !rest.is_empty() {
        let space = rest.iter().position(|byte| *byte == b' ')?;
        let mode = String::from_utf8(rest[..space].to_vec()).ok()?;
        rest = &rest[space + 1..];
        let nul = rest.iter().position(|byte| *byte == 0)?;
        let name = String::from_utf8(rest[..nul].to_vec()).ok()?;
        rest = &rest[nul + 1..];
        if rest.len() < id_len {
            return None;
        }
        out.push((mode, name, hex(&rest[..id_len])));
        rest = &rest[id_len..];
    }
    Some(out)
}

impl View {
    /// An object of the repository, read raw and checked against its name.
    fn checked(&self, kind: &str, oid: &str) -> std::io::Result<Vec<u8>> {
        let output = output_within(
            self.command().args(["cat-file", kind, oid]),
            None,
            GIT_LIMIT,
            DEFAULT_OUTPUT_BYTES,
        )?;
        if output.status.success() && named(kind, &output.stdout, oid) {
            Ok(output.stdout)
        } else {
            Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "an object of the repository does not match its name",
            ))
        }
    }

    /// What the commit `head` holds at `name` (relative to the folder),
    /// every object on the way checked against its name; an error of kind
    /// `InvalidData` when one does not match (rewritten in place).
    pub fn verified_entry(&self, head: &str, name: &str) -> std::io::Result<VerifiedEntry> {
        let id_len = head.len() / 2;
        let commit = self.checked("commit", head)?;
        let mut tree = String::from_utf8_lossy(&commit)
            .lines()
            .next()
            .and_then(|line| line.strip_prefix("tree "))
            .map(str::to_string)
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "no tree"))?;
        let prefix = self
            .folder
            .strip_prefix(&self.toplevel)
            .ok()
            .map(|inside| inside.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        let full = if prefix.is_empty() {
            name.to_string()
        } else {
            format!("{prefix}/{name}")
        };
        let parts: Vec<&str> = full.split('/').collect();
        let mut attributes: Vec<(String, Vec<u8>)> = Vec::new();
        let mut folder = String::new();
        for (depth, part) in parts.iter().enumerate() {
            let raw = self.checked("tree", &tree)?;
            let listed = entries(&raw, id_len).ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::InvalidData, "a tree cannot be read")
            })?;
            if let Some((_, _, oid)) = listed
                .iter()
                .find(|(mode, name, _)| name == ".gitattributes" && mode.starts_with("100"))
            {
                attributes.push((folder.clone(), self.checked("blob", oid)?));
            }
            let Some((mode, _, oid)) = listed.iter().find(|(_, entry, _)| entry == part) else {
                return Ok(VerifiedEntry::Absent);
            };
            let last = depth + 1 == parts.len();
            if last {
                if !mode.starts_with("100") {
                    return Ok(VerifiedEntry::Absent);
                }
                let bytes = self.checked("blob", oid)?;
                let filtered = self.filtered_by(&attributes, &full)?;
                return Ok(VerifiedEntry::File { bytes, filtered });
            }
            if mode != "40000" {
                return Ok(VerifiedEntry::Absent);
            }
            tree.clone_from(oid);
            if !folder.is_empty() {
                folder.push('/');
            }
            folder.push_str(part);
        }
        Ok(VerifiedEntry::Absent)
    }

    /// Whether the checked `.gitattributes` (by folder, from the top) and
    /// the person's global attributes route `path` to a filter: git reads
    /// them from a scratch folder of the view's (`check-attr`, which runs
    /// nothing; a byte-order mark is skipped there as in any working tree).
    fn filtered_by(&self, attributes: &[(String, Vec<u8>)], path: &str) -> std::io::Result<bool> {
        let scratch = self
            .dir
            .join(format!("checked-{}", uuid::Uuid::new_v4().simple()));
        let tree = scratch.join("tree");
        let git = scratch.join("git");
        std::fs::create_dir_all(&tree)?;
        let result = (|| {
            for (folder, bytes) in attributes {
                let at = if folder.is_empty() {
                    tree.clone()
                } else {
                    tree.join(folder)
                };
                std::fs::create_dir_all(&at)?;
                std::fs::write(at.join(".gitattributes"), bytes)?;
            }
            let init = output_within(
                bare_in(&git, &[], Jail::none().writing(&scratch)).args(["init", "-q", "--bare"]),
                None,
                GIT_LIMIT,
                DEFAULT_OUTPUT_BYTES,
            )?;
            if !init.status.success() {
                return Err(std::io::Error::other(
                    "a scratch repository could not be made",
                ));
            }
            let ignorecase = if cfg!(any(target_os = "macos", windows)) {
                "true"
            } else {
                "false"
            };
            let global = scratch.join("global-attributes");
            std::fs::write(&global, global_attributes().unwrap_or_default())?;
            let global = global.to_string_lossy().into_owned();
            let mut command = bare_in(
                &git,
                &[
                    ("core.ignorecase", ignorecase),
                    ("core.attributesFile", &global),
                ],
                Jail::none().writing(&scratch),
            );
            command
                .env_remove("GIT_ATTR_SOURCE")
                .env("GIT_WORK_TREE", &tree)
                .current_dir(&tree)
                .args(["check-attr", "-z", "--stdin", "filter"]);
            let mut input = path.as_bytes().to_vec();
            input.push(0);
            let output =
                output_within(&mut command, Some(&input), GIT_LIMIT, DEFAULT_OUTPUT_BYTES)?;
            if !output.status.success() {
                return Err(std::io::Error::other(
                    String::from_utf8_lossy(&output.stderr).trim().to_string(),
                ));
            }
            let value = output
                .stdout
                .split(|byte| *byte == 0)
                .nth(2)
                .unwrap_or_default();
            Ok(!matches!(value, b"" | b"unspecified" | b"unset"))
        })();
        let _ = std::fs::remove_dir_all(&scratch);
        result
    }
}
