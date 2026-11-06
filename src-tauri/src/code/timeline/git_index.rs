//! What a nested repository's index says of its files (ADR-0124, addendum
//! "the rewind never takes a `.git` away", U3): read as bytes, never with
//! git (a repository of the person's may hold a filter, a hook, an
//! `fsmonitor`: none of it ever runs). Only what a rewind needs to say "this
//! repository now differs from its commit": each path at stage 0 and its
//! blob id. Versions 2, 3 and 4, SHA-1 only; anything else is `None` (the
//! rewind then says nothing rather than something false).
//!
//! The store reads its own index the same way, for the stat each file was
//! recorded with: a file whose `lstat` is still that one, and was not
//! written in the same moment as the index, is not given to git again.

use std::collections::BTreeMap;

/// The most of an index read (an index past it is not read).
pub const INDEX_BYTES: u64 = 64 * 1024 * 1024;
/// The longest name one entry may decode to.
const NAME_BYTES: usize = 4096;
/// The most bytes of names one index may decode to, whatever its size: a
/// version 4 index can make each name its previous one plus a byte, which
/// would otherwise grow with the square of its entries.
const NAMES_BYTES: usize = 16 * 1024 * 1024;
/// The fewest bytes one entry takes (its stat, id and flags, a name byte).
const ENTRY_BYTES: usize = 63;

/// Each path at stage 0 of `bytes` (a git index), with its blob id in hex.
#[must_use]
pub fn blobs(bytes: &[u8]) -> Option<BTreeMap<String, String>> {
    entries(bytes).map(|entries| {
        entries
            .into_iter()
            .map(|(name, entry)| (name, entry.sha))
            .collect()
    })
}

/// What an index entry says of its file when it was recorded: what git's
/// own stat cache compares (`ie_match_stat`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub sha: String,
    /// `ctime` and `mtime`, seconds and nanoseconds.
    pub ctime: (u32, u32),
    pub mtime: (u32, u32),
    /// The inode and the size, as git keeps them (their low 32 bits).
    pub ino: u32,
    pub size: u32,
}

/// Each path at stage 0 of `bytes` (a git index), with what it records.
#[must_use]
pub fn entries(bytes: &[u8]) -> Option<BTreeMap<String, Entry>> {
    if bytes.len() < 12 || &bytes[..4] != b"DIRC" {
        return None;
    }
    let version = u32::from_be_bytes(bytes[4..8].try_into().ok()?);
    if !(2..=4).contains(&version) {
        return None;
    }
    let count = u32::from_be_bytes(bytes[8..12].try_into().ok()?) as usize;
    // Bounds, each read as "not read" when passed: as many entries as the
    // file can hold, names of at most `NAME_BYTES`, and all names together
    // within `NAMES_BYTES` and eight times the file.
    if count > bytes.len() / ENTRY_BYTES {
        return None;
    }
    let names_budget = NAMES_BYTES.min(bytes.len().saturating_mul(8));
    let mut names_spent = 0usize;
    let mut at = 12usize;
    let mut out = BTreeMap::new();
    let mut previous: Vec<u8> = Vec::new();
    for _ in 0..count {
        let start = at;
        // ctime, mtime (8 each), dev, ino, mode, uid, gid, size (4 each).
        let word = |offset: usize| -> Option<u32> {
            Some(u32::from_be_bytes(
                bytes
                    .get(start + offset..start + offset + 4)?
                    .try_into()
                    .ok()?,
            ))
        };
        let stat = (
            (word(0)?, word(4)?),
            (word(8)?, word(12)?),
            word(20)?,
            word(36)?,
        );
        at = at.checked_add(40)?;
        let sha = bytes.get(at..at + 20)?;
        at += 20;
        let flags = u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?);
        at += 2;
        if version >= 3 && flags & 0x4000 != 0 {
            at = at.checked_add(2)?;
        }
        let stage = (flags >> 12) & 0x3;
        let name: Vec<u8> = if version == 4 {
            let (strip, used) = varint(bytes.get(at..)?)?;
            at += used;
            let end = at + bytes.get(at..)?.iter().position(|byte| *byte == 0)?;
            let keep = previous.len().checked_sub(strip)?;
            if keep + (end - at) > NAME_BYTES {
                return None;
            }
            let mut name = previous[..keep].to_vec();
            name.extend_from_slice(&bytes[at..end]);
            at = end + 1;
            name
        } else {
            let length = usize::from(flags & 0x0fff);
            let end = if length < 0x0fff {
                at.checked_add(length)?
            } else {
                at + bytes.get(at..)?.iter().position(|byte| *byte == 0)?
            };
            if end - at > NAME_BYTES {
                return None;
            }
            let name = bytes.get(at..end)?.to_vec();
            // NUL padding: the entry is a multiple of 8 bytes, 1 to 8 NULs.
            let entry = end - start;
            at = start + (entry + 8) / 8 * 8;
            name
        };
        names_spent = names_spent.saturating_add(name.len());
        if names_spent > names_budget {
            return None;
        }
        if stage == 0 {
            let hex: String = sha.iter().map(|byte| format!("{byte:02x}")).collect();
            out.insert(
                String::from_utf8(name.clone()).ok()?,
                Entry {
                    sha: hex,
                    ctime: stat.0,
                    mtime: stat.1,
                    ino: stat.2,
                    size: stat.3,
                },
            );
        }
        previous = name;
    }
    Some(out)
}

/// Git's offset varint (`decode_varint`): the value and the bytes used.
fn varint(bytes: &[u8]) -> Option<(usize, usize)> {
    let mut used = 0usize;
    let mut byte = *bytes.get(used)?;
    used += 1;
    let mut value = usize::from(byte & 0x7f);
    while byte & 0x80 != 0 {
        value = value.checked_add(1)?;
        byte = *bytes.get(used)?;
        used += 1;
        value = value.checked_shl(7)? | usize::from(byte & 0x7f);
    }
    Some((value, used))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &std::path::Path, args: &[&str]) -> bool {
        std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.email=t@example.org", "-c", "user.name=T"])
            .args(args)
            .output()
            .is_ok_and(|out| out.status.success())
    }

    fn ls_files(dir: &std::path::Path) -> BTreeMap<String, String> {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["ls-files", "-s", "-z"])
            .output()
            .unwrap();
        out.stdout
            .split(|byte| *byte == 0)
            .filter(|line| !line.is_empty())
            .map(|line| {
                let line = String::from_utf8_lossy(line);
                let (meta, name) = line.split_once('\t').unwrap();
                let sha = meta.split(' ').nth(1).unwrap().to_string();
                (name.to_string(), sha)
            })
            .collect()
    }

    /// The index git writes, in every version this reads, gives the blob
    /// ids `git ls-files` gives (long names, nested folders, shared
    /// prefixes for version 4's compression).
    #[test]
    fn every_version_reads_as_git_reads_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        if !git(root, &["init", "-q"]) {
            return;
        }
        let long = "l".repeat(250);
        for name in [
            "a.rs",
            "src/lib.rs",
            "src/lib2.rs",
            "src/deep/inner/mod.rs",
            long.as_str(),
        ] {
            let path = root.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, format!("{name}\n")).unwrap();
        }
        assert!(git(root, &["add", "."]));
        for version in ["2", "3", "4"] {
            assert!(git(root, &["update-index", "--index-version", version]));
            let bytes = std::fs::read(root.join(".git/index")).unwrap();
            assert_eq!(
                blobs(&bytes),
                Some(ls_files(root)),
                "index version {version}"
            );
        }
    }

    /// Git's offset varint, written (the inverse of `varint`).
    fn put_varint(mut value: usize, out: &mut Vec<u8>) {
        let mut bytes = vec![(value & 0x7f) as u8];
        while value >> 7 != 0 {
            value = (value >> 7) - 1;
            bytes.push(0x80 | (value & 0x7f) as u8);
        }
        bytes.reverse();
        out.extend_from_slice(&bytes);
    }

    /// A version 4 index of `count` entries, each name the previous one
    /// plus a byte, back to one byte every `cycle` entries.
    fn forged(count: usize, cycle: usize) -> Vec<u8> {
        let mut bytes = b"DIRC".to_vec();
        bytes.extend_from_slice(&4u32.to_be_bytes());
        bytes.extend_from_slice(&u32::try_from(count).unwrap().to_be_bytes());
        let mut previous = 0usize;
        for index in 0..count {
            bytes.extend_from_slice(&[0u8; 40]);
            bytes.extend_from_slice(&[0xab; 20]);
            bytes.extend_from_slice(&0u16.to_be_bytes());
            let strip = if index % cycle == 0 { previous } else { 0 };
            put_varint(strip, &mut bytes);
            bytes.extend_from_slice(b"a\0");
            previous = previous - strip + 1;
        }
        bytes
    }

    #[test]
    fn the_varint_round_trips() {
        for value in [0usize, 1, 127, 128, 255, 4000, 16_511, 1 << 20] {
            let mut out = Vec::new();
            put_varint(value, &mut out);
            assert_eq!(varint(&out), Some((value, out.len())), "{value}");
        }
    }

    /// IDX: a forged version 4 index whose every name is the previous one
    /// plus a byte would decode to names growing with the square of its
    /// entries. Names kept under `NAME_BYTES` each, their sum passes the
    /// budget: not read, quickly. And one name past `NAME_BYTES` alone is
    /// not read either.
    #[test]
    fn a_forged_index_is_not_read() {
        let bytes = forged(20_000, 4_000);
        let started = std::time::Instant::now();
        assert_eq!(entries(&bytes), None);
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        // One name past `NAME_BYTES`, alone in a version 2 index.
        let mut long = b"DIRC".to_vec();
        long.extend_from_slice(&2u32.to_be_bytes());
        long.extend_from_slice(&1u32.to_be_bytes());
        long.extend_from_slice(&[0u8; 40]);
        long.extend_from_slice(&[0xab; 20]);
        long.extend_from_slice(&0x0fffu16.to_be_bytes());
        long.extend(std::iter::repeat_n(b'a', NAME_BYTES + 1));
        long.extend_from_slice(&[0u8; 8]);
        assert_eq!(entries(&long), None);
        // A small one of the same shape reads.
        assert!(entries(&forged(50, 10)).is_some());
    }

    #[test]
    fn anything_else_is_not_read() {
        assert_eq!(blobs(b""), None);
        assert_eq!(blobs(b"DIRC\0\0\0\x05\0\0\0\0"), None);
        assert_eq!(blobs(b"DIRC\0\0\0\x02\0\0\0\x01"), None);
    }
}
