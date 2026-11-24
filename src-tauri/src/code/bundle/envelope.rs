//! The bundle file: one header line, then the contents sealed in chunks
//! with the account's own envelope (AES-256-GCM, `account::crypto`), under a
//! random 256-bit key handed out of band (ADR-0143, after ADR-0050).
//!
//! ```text
//! subrosa-bundle/1\n
//! {"bundle":"<32 hex>","check":"<b64url>","chunks":N,"v":1}\n
//! N times: [length, u32 big endian][binary envelope of the chunk]
//! ```
//!
//! Each chunk is sealed with the additional data
//! `subrosa:code-bundle:v1:<bundle>:<index>:<count>:<check>`: a chunk moved,
//! repeated, dropped or taken from another bundle does not open, and a
//! file cut short misses its last chunks. `check` tells a wrong key from
//! altered ciphertext without opening anything
//! (`account::crypto::purpose_check`).

use zeroize::Zeroizing;

use super::Refusal;
use crate::account::crypto;

/// The first line of a bundle file.
pub const MAGIC: &str = "subrosa-bundle/1";
/// The clear bytes of one chunk (under the account envelope's 8 MiB).
pub const CHUNK: usize = 4 * 1024 * 1024;
/// The most clear bytes a bundle holds.
pub const MAX_CLEAR: usize = 256 * 1024 * 1024;
/// The longest header line read.
const MAX_HEADER: usize = 512;
/// The most chunks a bundle has: every chunk but the last is full.
pub const MAX_CHUNKS: u32 = (MAX_CLEAR / CHUNK) as u32 + 1;
/// What a sealed chunk adds to its clear bytes (the envelope's byte, the
/// nonce, the tag) and its length prefix.
const CHUNK_OVERHEAD: usize = 1 + 12 + 16 + 4;
/// The largest bundle file read at all (checked before it is read).
pub const MAX_FILE: u64 =
    (MAX_CLEAR + MAX_CHUNKS as usize * CHUNK_OVERHEAD + MAX_HEADER + 64) as u64;

/// A bundle's key: 32 random bytes, written as 43 base64url characters.
pub struct BundleKey(Zeroizing<[u8; 32]>);

impl BundleKey {
    /// A new key.
    #[must_use]
    pub fn generate() -> Self {
        Self(crypto::random_key())
    }

    /// The key a person typed or a file held.
    pub fn parse(text: &str) -> Result<Self, Refusal> {
        crypto::decode_key(text.trim()).map(Self).map_err(|_| {
            Refusal::new(
                "key_malformed",
                "This is not a bundle key: a bundle key is 43 letters, digits, `-` and `_`.",
            )
        })
    }

    /// The key as text, to hand to the recipient.
    #[must_use]
    pub fn text(&self) -> Zeroizing<String> {
        Zeroizing::new(crypto::encode(self.0.as_slice()))
    }

    fn check(&self, bundle: &str) -> String {
        crypto::purpose_check(&self.0, &format!("subrosa:code-bundle:check:v1:{bundle}"))
    }
}

/// The header line, as written.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    bundle: String,
    check: String,
    chunks: u32,
    v: u32,
}

fn aad(bundle: &str, index: u32, count: u32, check: &str) -> String {
    format!("subrosa:code-bundle:v1:{bundle}:{index}:{count}:{check}")
}

/// Whether `id` is a bundle id: 32 lowercase hex digits.
#[must_use]
pub fn is_bundle_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Seals `clear` as bundle `bundle` under `key`.
pub fn seal(key: &BundleKey, bundle: &str, clear: &[u8]) -> Result<Vec<u8>, Refusal> {
    if !is_bundle_id(bundle) || clear.len() > MAX_CLEAR {
        return Err(Refusal::new(
            "too_large",
            "The bundle would be larger than 256 MiB, so it was not written.",
        ));
    }
    let count = u32::try_from(clear.len().div_ceil(CHUNK).max(1))
        .map_err(|_| Refusal::new("too_large", "The bundle is too large."))?;
    let check = key.check(bundle);
    let header = Header {
        bundle: bundle.to_string(),
        check: check.clone(),
        chunks: count,
        v: 1,
    };
    let mut out = Vec::with_capacity(clear.len() + 256);
    out.extend_from_slice(MAGIC.as_bytes());
    out.push(b'\n');
    out.extend_from_slice(
        serde_json::to_string(&header)
            .map_err(|_| Refusal::new("io", "The bundle header could not be written."))?
            .as_bytes(),
    );
    out.push(b'\n');
    let pieces: Vec<&[u8]> = if clear.is_empty() {
        vec![&[][..]]
    } else {
        clear.chunks(CHUNK).collect()
    };
    for (index, piece) in (0u32..).zip(pieces) {
        let sealed = crypto::seal_binary(&key.0, &aad(bundle, index, count, &check), piece)
            .map_err(|_| Refusal::new("io", "A chunk of the bundle could not be sealed."))?;
        let length = u32::try_from(sealed.len())
            .map_err(|_| Refusal::new("too_large", "A chunk is too large."))?;
        out.extend_from_slice(&length.to_be_bytes());
        out.extend_from_slice(&sealed);
    }
    Ok(out)
}

/// The bundle id a file names, read before any key is asked for.
pub fn bundle_id(file: &[u8]) -> Result<String, Refusal> {
    header(file).map(|(header, _)| header.bundle)
}

fn header(file: &[u8]) -> Result<(Header, usize), Refusal> {
    let not = || Refusal::new("not_a_bundle", "This file is not a Sub Rosa bundle.");
    let rest = file
        .strip_prefix(MAGIC.as_bytes())
        .and_then(|r| r.strip_prefix(b"\n"))
        .ok_or_else(not)?;
    let end = rest
        .iter()
        .take(MAX_HEADER)
        .position(|b| *b == b'\n')
        .ok_or_else(not)?;
    let header: Header = serde_json::from_slice(&rest[..end]).map_err(|_| not())?;
    if header.v != 1 || !is_bundle_id(&header.bundle) || header.chunks == 0 {
        return Err(not());
    }
    if header.chunks > MAX_CHUNKS {
        return Err(Refusal::new(
            "too_large",
            "The bundle says it has more chunks than a bundle may: it is not read.",
        ));
    }
    Ok((header, MAGIC.len() + 1 + end + 1))
}

/// Opens a bundle file with `key`: its id and its clear contents, or why
/// not (a wrong key, a chunk altered, repeated, missing or added).
pub fn open(key: &BundleKey, file: &[u8]) -> Result<(String, Zeroizing<Vec<u8>>), Refusal> {
    let (header, mut at) = header(file)?;
    if !constant_eq(
        key.check(&header.bundle).as_bytes(),
        header.check.as_bytes(),
    ) {
        return Err(Refusal::new(
            "wrong_key",
            "This key does not open this bundle: ask its sender for the key they gave with it.",
        ));
    }
    let altered = |what: &str| {
        Refusal::new(
            "altered",
            format!(
                "The bundle was altered after it was sealed ({what}), so nothing in it is read."
            ),
        )
    };
    if file.len() as u64 > MAX_FILE {
        return Err(Refusal::new(
            "too_large",
            "The bundle is larger than a bundle may be.",
        ));
    }
    let mut clear = Zeroizing::new(Vec::new());
    let mut seen: std::collections::HashSet<[u8; 32]> = std::collections::HashSet::new();
    for index in 0..header.chunks {
        let Some(length) = file.get(at..at + 4) else {
            return Err(Refusal::new(
                "truncated",
                format!(
                    "The bundle is cut short: chunk {} of {} is missing.",
                    index + 1,
                    header.chunks
                ),
            ));
        };
        let length = u32::from_be_bytes([length[0], length[1], length[2], length[3]]) as usize;
        at += 4;
        let Some(sealed) = file.get(at..at + length) else {
            return Err(Refusal::new(
                "truncated",
                format!(
                    "The bundle is cut short in chunk {} of {}.",
                    index + 1,
                    header.chunks
                ),
            ));
        };
        at += length;
        // Nonces are random: the same sealed bytes twice are a chunk
        // replayed, whatever its place.
        let print: [u8; 32] = {
            use sha2::Digest as _;
            sha2::Sha256::digest(sealed).into()
        };
        if !seen.insert(print) {
            return Err(Refusal::new(
                "replayed_chunk",
                format!(
                    "Chunk {} of the bundle repeats an earlier one: it was replayed.",
                    index + 1
                ),
            ));
        }
        let piece = crypto::open_chunk(
            &key.0,
            &aad(&header.bundle, index, header.chunks, &header.check),
            sealed,
        )
        .map_err(|_| altered(&format!("chunk {}", index + 1)))?;
        if clear.len() + piece.len() > MAX_CLEAR {
            return Err(altered("too large"));
        }
        // Every chunk but the last is full, the last is not empty (but in a
        // bundle of one): no run of empty chunks to wade through.
        let last = index + 1 == header.chunks;
        if (!last && piece.len() != CHUNK) || (last && piece.is_empty() && header.chunks > 1) {
            return Err(altered(&format!(
                "chunk {} is not of a chunk's size",
                index + 1
            )));
        }
        clear.extend_from_slice(&piece);
    }
    if at != file.len() {
        return Err(altered("bytes after its last chunk"));
    }
    Ok((header.bundle, clear))
}

fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const ID: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn a_bundle_opens_with_its_key_and_says_why_otherwise() {
        let key = BundleKey::generate();
        let clear = vec![7u8; CHUNK * 2 + 5];
        let file = seal(&key, ID, &clear).unwrap();
        let (id, opened) = open(&key, &file).unwrap();
        assert_eq!(id, ID);
        assert_eq!(opened.as_slice(), clear.as_slice());
        // The key, as text and back.
        let again = BundleKey::parse(&key.text()).unwrap();
        assert!(open(&again, &file).is_ok());
        // Another key.
        assert_eq!(
            open(&BundleKey::generate(), &file).unwrap_err().code,
            "wrong_key"
        );
        // Cut short, and one byte more.
        assert_eq!(
            open(&key, &file[..file.len() - 10]).unwrap_err().code,
            "truncated"
        );
        let mut longer = file.clone();
        longer.push(0);
        assert_eq!(open(&key, &longer).unwrap_err().code, "altered");
        // A byte flipped in a chunk.
        let mut flipped = file.clone();
        let last = flipped.len() - 3;
        flipped[last] ^= 1;
        assert_eq!(open(&key, &flipped).unwrap_err().code, "altered");
        // Not a bundle.
        assert_eq!(open(&key, b"hello").unwrap_err().code, "not_a_bundle");
        assert!(BundleKey::parse("not a key").is_err());
    }

    #[test]
    fn a_chunk_replayed_or_moved_does_not_open() {
        let key = BundleKey::generate();
        let file = seal(&key, ID, &vec![1u8; CHUNK * 2 + 1]).unwrap();
        let (_, start) = header(&file).unwrap();
        let mut chunks = Vec::new();
        let mut at = start;
        while at < file.len() {
            let n = u32::from_be_bytes(file[at..at + 4].try_into().unwrap()) as usize;
            chunks.push(file[at..at + 4 + n].to_vec());
            at += 4 + n;
        }
        assert_eq!(chunks.len(), 3);
        // Chunk 1 in place of chunk 2: replayed.
        let mut replayed = file[..start].to_vec();
        for chunk in [&chunks[0], &chunks[0], &chunks[2]] {
            replayed.extend_from_slice(chunk);
        }
        assert_eq!(open(&key, &replayed).unwrap_err().code, "replayed_chunk");
        // Two chunks swapped.
        let mut swapped = file[..start].to_vec();
        for chunk in [&chunks[1], &chunks[0], &chunks[2]] {
            swapped.extend_from_slice(chunk);
        }
        assert_eq!(open(&key, &swapped).unwrap_err().code, "altered");
    }
}
