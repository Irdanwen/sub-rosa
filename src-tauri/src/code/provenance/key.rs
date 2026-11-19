//! The device's provenance key (ADR-0131, "The key").
//!
//! An Ed25519 key made on this device, its 32-byte seed kept in the OS
//! keychain (the code service's owner-only store on Linux) and nowhere
//! else: never in the database, a note, a log or the account. The app and
//! the code CLI keep one each (`app`, `cli`): a keychain item is readable
//! without a prompt only by the program that made it, and a prompt would
//! hang a run no one watches. Their public halves are listed in
//! `<data>/code-provenance/keys.json`, outside the jail, which is where a
//! verifier on this device reads the keys it trusts; anyone else is handed
//! the public key and compares its fingerprint.
//!
//! Neither key already in the app fits. The phone's approval key (C6.2,
//! ADR-0130) lives only in an iPhone's Secure Enclave and asks for Face ID
//! at every signature: a Mac has none, and a run no one watches could not
//! answer it. The account's identity key (ADR-0098, under ADR-0049) is the
//! account's, not a device's: its seed is sealed to the vault and copied to
//! every device of the account, so it leaves the keychain, and it does not
//! exist without an account.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use ed25519_dalek::{Signer as _, SigningKey};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::format::{b64, fingerprint, unb64};
use crate::domain::types::AppError;

/// The keychain service of the provenance keys.
pub const KEYCHAIN_SERVICE: &str = "xyz.carpediem.subrosa.code-provenance";
/// Where a data folder lists its device's public keys.
pub const KEYS_FILE: &str = "code-provenance/keys.json";

fn unavailable(detail: &str) -> AppError {
    AppError::new(
        "code_provenance_key_unavailable",
        format!("This device's provenance key cannot sign: {detail}."),
    )
}

/// Something that signs a checkpoint with a device key.
pub trait DeviceKey: Send + Sync {
    /// The key's public half.
    fn public(&self) -> Result<[u8; 32], AppError>;
    /// Ed25519 (RFC 8032) over `message`.
    fn sign(&self, message: &[u8]) -> Result<[u8; 64], AppError>;
}

/// A key held in memory: the keychain's once read, or a test's.
pub struct Held(SigningKey);

impl Held {
    #[must_use]
    pub fn from_seed(seed: [u8; 32]) -> Self {
        Self(SigningKey::from_bytes(&seed))
    }
}

impl DeviceKey for Held {
    fn public(&self) -> Result<[u8; 32], AppError> {
        Ok(self.0.verifying_key().to_bytes())
    }
    fn sign(&self, message: &[u8]) -> Result<[u8; 64], AppError> {
        Ok(self.0.sign(message).to_bytes())
    }
}

/// The keychain key `account` (`app` or `cli`), made on first use, read
/// once per process and then held.
pub struct Keychain {
    account: &'static str,
    held: Mutex<Option<Held>>,
}

/// The app's key.
pub static APP: Keychain = Keychain::new("app");
/// The code CLI's key.
pub static CLI: Keychain = Keychain::new("cli");

impl Keychain {
    const fn new(account: &'static str) -> Self {
        Self {
            account,
            held: Mutex::new(None),
        }
    }

    /// The account the key is kept under.
    #[must_use]
    pub fn account(&self) -> &'static str {
        self.account
    }

    fn with<T>(&self, work: impl FnOnce(&Held) -> T) -> Result<T, AppError> {
        let mut held = self
            .held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if held.is_none() {
            *held = Some(Held::from_seed(*read_or_make(self.account)?));
        }
        held.as_ref().map(work).ok_or_else(|| unavailable("no key"))
    }
}

impl DeviceKey for Keychain {
    fn public(&self) -> Result<[u8; 32], AppError> {
        self.with(|held| held.0.verifying_key().to_bytes())
    }
    fn sign(&self, message: &[u8]) -> Result<[u8; 64], AppError> {
        self.with(|held| held.0.sign(message).to_bytes())
    }
}

/// A test never reaches the person's keychain: the lib's tests run the
/// CLI's and the app's paths in this process, and a keychain item made or
/// read there would be the person's (no test touches their desktop).
#[cfg(test)]
fn read_or_make(_account: &str) -> Result<Zeroizing<[u8; 32]>, AppError> {
    Err(unavailable("tests use a key of their own"))
}

#[cfg(not(test))]
fn read_or_make(account: &str) -> Result<Zeroizing<[u8; 32]>, AppError> {
    let entry = keyring::Entry::new(KEYCHAIN_SERVICE, account)
        .map_err(|_| unavailable("the keychain cannot be opened"))?;
    match entry.get_password() {
        Ok(text) => {
            let text = Zeroizing::new(text);
            let bytes = Zeroizing::new(
                unb64(text.trim()).ok_or_else(|| unavailable("the stored key is not one"))?,
            );
            let seed: [u8; 32] = bytes
                .as_slice()
                .try_into()
                .map_err(|_| unavailable("the stored key is not one"))?;
            Ok(Zeroizing::new(seed))
        }
        Err(keyring::Error::NoEntry) => {
            let seed = Zeroizing::new(rand::random::<[u8; 32]>());
            let text = Zeroizing::new(b64(seed.as_slice()));
            entry
                .set_password(&text)
                .map_err(|_| unavailable("the keychain refused the new key"))?;
            Ok(seed)
        }
        Err(_) => Err(unavailable("the keychain cannot be read")),
    }
}

/// A public key a verifier trusts, as `keys.json` lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trusted {
    /// The 32 bytes, standard base64.
    pub public: String,
    /// SHA-256 of the 32 bytes, hex.
    pub fingerprint: String,
    /// `app` or `cli`.
    pub label: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct KeysFile {
    keys: Vec<Trusted>,
}

/// The public keys `data_dir` lists. An unreadable file lists none.
#[must_use]
pub fn trusted_in(data_dir: &Path) -> Vec<Trusted> {
    std::fs::read(data_dir.join(KEYS_FILE))
        .map(|bytes| trusted_from(&bytes))
        .unwrap_or_default()
}

/// The keys a `keys.json` text lists, each kept only when its fingerprint
/// is its key's.
#[must_use]
pub fn trusted_from(bytes: &[u8]) -> Vec<Trusted> {
    serde_json::from_slice::<KeysFile>(bytes)
        .map(|file| {
            file.keys
                .into_iter()
                .filter(|key| {
                    decode_public(&key.public).is_some_and(|p| fingerprint(&p) == key.fingerprint)
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The 32 bytes of a public key written in base64.
#[must_use]
pub fn decode_public(text: &str) -> Option<[u8; 32]> {
    unb64(text)?.as_slice().try_into().ok()
}

fn keys_path(data_dir: &Path) -> PathBuf {
    data_dir.join(KEYS_FILE)
}

/// Lists `key`'s public half in `data_dir`'s `keys.json` (owner only), once.
pub fn list_in(data_dir: &Path, label: &str, key: &dyn DeviceKey) -> Result<Trusted, AppError> {
    let public = key.public()?;
    let entry = Trusted {
        public: b64(&public),
        fingerprint: fingerprint(&public),
        label: label.to_string(),
    };
    let mut file = std::fs::read(keys_path(data_dir))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<KeysFile>(&bytes).ok())
        .unwrap_or_default();
    // An entry that is not its own key's is dropped when the list is
    // written again.
    file.keys
        .retain(|k| decode_public(&k.public).is_some_and(|p| fingerprint(&p) == k.fingerprint));
    if file.keys.contains(&entry) {
        return Ok(entry);
    }
    file.keys.push(entry.clone());
    let path = keys_path(data_dir);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|_| unavailable("its folder cannot be made"))?;
    }
    let text = serde_json::to_vec_pretty(&file).map_err(|_| unavailable("its list"))?;
    let partial = path.with_extension("json.partial");
    write_owner_only(&partial, &text).map_err(|_| unavailable("its list cannot be written"))?;
    std::fs::rename(&partial, &path).map_err(|_| unavailable("its list cannot be written"))?;
    Ok(entry)
}

fn write_owner_only(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn a_test_never_reaches_the_keychain() {
        assert!(APP.public().is_err());
        assert!(CLI.sign(b"x").is_err());
    }

    #[test]
    fn a_listed_key_is_trusted_and_a_doctored_entry_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let key = Held::from_seed([7; 32]);
        let listed = list_in(dir.path(), "cli", &key).unwrap();
        list_in(dir.path(), "cli", &key).unwrap();
        assert_eq!(trusted_in(dir.path()), vec![listed.clone()]);
        // An entry whose fingerprint is not its key's is dropped.
        let other = Held::from_seed([9; 32]);
        let doctored = KeysFile {
            keys: vec![Trusted {
                public: b64(&other.public().unwrap()),
                fingerprint: listed.fingerprint.clone(),
                label: "cli".into(),
            }],
        };
        std::fs::write(
            dir.path().join(KEYS_FILE),
            serde_json::to_vec(&doctored).unwrap(),
        )
        .unwrap();
        assert!(trusted_in(dir.path()).is_empty());
        // Listed again, the doctored entry goes and the file is owner only.
        assert_eq!(list_in(dir.path(), "cli", &key).unwrap(), listed);
        assert_eq!(trusted_in(dir.path()), vec![listed.clone()]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(dir.path().join(KEYS_FILE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }
}
