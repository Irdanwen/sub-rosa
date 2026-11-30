//! What a bundle holds once opened (ADR-0143): the manifest signed by the
//! sender's provenance key, the journal as its note, the base as a git
//! bundle, the expected diff, and the completions.
//!
//! The manifest names every other part by its SHA-256, the journal by its
//! last line's hash, the base and the expected commits by their git names,
//! the environment's print in full; it is canonical JSON (ADR-0131's
//! encoding), signed with Ed25519 over `subrosa-bundle/1 manifest\n`
//! followed by its bytes. The signing key is the device's provenance key
//! (C8.2): the one that signs the journal's checkpoint.

use ed25519_dalek::Signature;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::environment::Environment;
use super::Refusal;
use crate::code::provenance::{canonical, format, key::DeviceKey};

/// What the manifest's signature is made over, before its bytes.
pub const SIGNED_PREFIX: &[u8] = b"subrosa-bundle/1 manifest\n";

/// The manifest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub v: u32,
    pub bundle: String,
    pub run: String,
    pub created_at: String,
    pub engine: String,
    pub mode: String,
    pub model: String,
    pub context_length: Option<i64>,
    /// The hash of the journal's last line (the checkpoint that closes it
    /// on the expected commit), its number of lines, and the SHA-256 of the
    /// note.
    pub journal_head: String,
    pub journal_lines: u64,
    pub journal_sha256: String,
    /// The base (the run's step 0) and the expected commit (its last step),
    /// as git names them.
    pub base: String,
    pub expected: String,
    pub git_bundle_sha256: String,
    pub patch_sha256: String,
    /// Each completion's SHA-256, in order.
    pub completions: Vec<String>,
    pub turns: u32,
    pub env: Environment,
    /// The secret files the folder held, left out of the base.
    pub withheld: Vec<String>,
    /// The folder's files that are not text (binary, compressed, an image,
    /// UTF-16), held back since the person did not name them (third pass,
    /// M2), by their scrubbed names.
    /// Left out of the canonical bytes when empty: a manifest signed
    /// before the field existed reads, and verifies, the same.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_text: Vec<String>,
    /// The base's files whose text was scrubbed (a token, a path).
    pub scrubbed: Vec<String>,
    /// The signer's Ed25519 public key, standard base64.
    pub signer: String,
}

impl Manifest {
    /// Its canonical bytes.
    pub fn canonical(&self) -> Result<String, Refusal> {
        let value = serde_json::to_value(self)
            .map_err(|_| Refusal::new("malformed", "The bundle's manifest cannot be written."))?;
        canonical::to_string(&value).map_err(|e| {
            Refusal::new(
                "malformed",
                format!("The bundle's manifest is not canonical: {}.", e.0),
            )
        })
    }

    /// Its signature by `key`.
    pub fn sign(&self, key: &dyn DeviceKey) -> Result<String, Refusal> {
        let mut message = SIGNED_PREFIX.to_vec();
        message.extend_from_slice(self.canonical()?.as_bytes());
        key.sign(&message)
            .map(|signature| format::b64(&signature))
            .map_err(|e| Refusal::new("key_unavailable", e.message))
    }

    /// The signer's 32 bytes, when the manifest's signature by them holds.
    pub fn verify(&self, signature: &str) -> Result<[u8; 32], Refusal> {
        let public = crate::code::provenance::key::decode_public(&self.signer)
            .ok_or_else(|| Refusal::new("signature", "The bundle's signer is not a public key."))?;
        let key = crate::code::provenance::verify::canonical_point(&public)
            .ok_or_else(|| Refusal::new("signature", "The bundle's signer is not a public key."))?;
        let signature = format::unb64(signature)
            .and_then(|bytes| <[u8; 64]>::try_from(bytes.as_slice()).ok())
            .ok_or_else(|| Refusal::new("signature", "The bundle's signature is not one."))?;
        let mut message = SIGNED_PREFIX.to_vec();
        message.extend_from_slice(self.canonical()?.as_bytes());
        key.verify_strict(&message, &Signature::from_bytes(&signature))
            .map_err(|_| {
                Refusal::new(
                    "signature",
                    "The bundle's manifest does not match its signature: something it names (the environment, a part's print) was changed after it was signed.",
                )
            })?;
        Ok(public)
    }
}

/// The clear contents of a bundle.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contents {
    pub v: u32,
    /// The manifest as its canonical text, as it was signed.
    pub manifest: String,
    pub signature: String,
    /// The provenance note, from seq 1 to the checkpoint.
    pub journal: String,
    /// The git bundle of the base, standard base64.
    pub git_bundle: String,
    /// The expected diff (`git diff-tree -p --binary --full-index`),
    /// standard base64.
    pub patch: String,
    /// Each completion's JSON text, in order.
    pub completions: Vec<String>,
}

impl Contents {
    /// Its bytes.
    pub fn to_bytes(&self) -> Result<Vec<u8>, Refusal> {
        serde_json::to_vec(self)
            .map_err(|_| Refusal::new("malformed", "The bundle cannot be written."))
    }

    /// Read back from its bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Refusal> {
        let contents: Self = serde_json::from_slice(bytes)
            .map_err(|_| Refusal::new("malformed", "The bundle's contents cannot be read."))?;
        if contents.v != 1 {
            return Err(Refusal::new(
                "malformed",
                "This bundle was written by another version.",
            ));
        }
        Ok(contents)
    }

    /// The manifest, read only when its text is canonical.
    pub fn manifest(&self) -> Result<Manifest, Refusal> {
        let value: Value = canonical::parse(&self.manifest)
            .map_err(|_| Refusal::new("malformed", "The bundle's manifest is not canonical."))?;
        let manifest: Manifest = serde_json::from_value(value)
            .map_err(|_| Refusal::new("malformed", "The bundle's manifest cannot be read."))?;
        if manifest.v != 1 || manifest.canonical()? != self.manifest {
            return Err(Refusal::new(
                "malformed",
                "The bundle's manifest is not one this version reads.",
            ));
        }
        Ok(manifest)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::code::provenance::key::Held;

    fn manifest(signer: &Held) -> Manifest {
        Manifest {
            v: 1,
            bundle: "0123456789abcdef0123456789abcdef".into(),
            run: "run_x".into(),
            created_at: "2026-11-23T00:00:00Z".into(),
            engine: "hermes".into(),
            mode: "build".into(),
            model: "m".into(),
            context_length: Some(131_072),
            journal_head: "a".repeat(64),
            journal_lines: 3,
            journal_sha256: "b".repeat(64),
            base: "c".repeat(40),
            expected: "d".repeat(40),
            git_bundle_sha256: "e".repeat(64),
            patch_sha256: "f".repeat(64),
            completions: vec!["0".repeat(64)],
            turns: 1,
            env: Environment {
                os: "macos 26.1 aarch64".into(),
                tools: vec![("python3".into(), "Python 3.12.3".into())],
                ..Environment::default()
            },
            withheld: vec![".env".into()],
            not_text: Vec::new(),
            scrubbed: Vec::new(),
            signer: format::b64(&signer.public().unwrap()),
        }
    }

    #[test]
    fn a_manifest_holds_its_signature_and_nothing_changed_after_it() {
        let signer = Held::from_seed([7; 32]);
        let manifest = manifest(&signer);
        let signature = manifest.sign(&signer).unwrap();
        assert_eq!(
            manifest.verify(&signature).unwrap(),
            signer.public().unwrap()
        );
        let contents = Contents {
            v: 1,
            manifest: manifest.canonical().unwrap(),
            signature: signature.clone(),
            journal: String::new(),
            git_bundle: String::new(),
            patch: String::new(),
            completions: Vec::new(),
        };
        let back = Contents::from_bytes(&contents.to_bytes().unwrap()).unwrap();
        assert_eq!(back.manifest().unwrap(), manifest);
        // The environment lied about after the signature.
        let mut lied = manifest.clone();
        lied.env.tools[0].1 = "Python 3.13.0".into();
        assert_eq!(lied.verify(&signature).unwrap_err().code, "signature");
        // Signed by another key, named as the signer.
        let other = Held::from_seed([8; 32]);
        let mut forged = manifest.clone();
        forged.signer = format::b64(&other.public().unwrap());
        assert_eq!(forged.verify(&signature).unwrap_err().code, "signature");
        // A manifest whose text is not canonical is not read.
        let mut spaced = back.clone();
        spaced.manifest = spaced.manifest.replacen(':', ": ", 1);
        assert_eq!(spaced.manifest().unwrap_err().code, "malformed");
    }
}
