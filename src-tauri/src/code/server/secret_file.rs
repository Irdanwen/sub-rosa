//! The secrets of a server without a keychain (lot C6.4, ADR-0130 addendum,
//! docs/runbooks/code-server.md).
//!
//! On Linux the code CLI has no keychain it can count on: a headless NUC or
//! VPS has no Secret Service session, and the kernel keyring forgets at
//! reboot. So `keyring` runs there with no backend of its own and the CLI
//! installs this one, the way `android.rs` installs the Keystore: every
//! secret the library keeps through `keyring::Entry` (the account's session
//! and device secret, the vault root, the Carpe Diem key) is one file of a
//! folder only this user may open.
//!
//! What it holds against, and what it does not:
//!
//! - **Owner only, checked at every read and write.** The folder is created
//!   `0700`, each file `0600`, written beside it then renamed, never through
//!   a link (`O_NOFOLLOW`, `O_EXCL`). A folder or a file another user owns,
//!   or one that group or others may read, is refused (`PlatformFailure`):
//!   the secret is not read, nothing is written, and the caller fails closed.
//! - **Names say nothing.** A file is named by the SHA-256 of the entry's
//!   target, service and user, so the folder lists no account, no server.
//! - **Not against this user.** Any process of the service's user reads
//!   these files, as it would read its keychain. On a machine without a
//!   sandbox the agent of a run is such a process: `serve` refuses to run
//!   one there unless the person accepted that (`--unsandboxed-runs`).
//! - **Not against root, a stolen disk or a backup.** The files are not
//!   encrypted: the key that would encrypt them would have to sit beside
//!   them. A disk encrypted at rest is the answer, and the runbook says so.
//!
//! Before [`install`] runs, [`refuse_all`] is the builder: a library that
//! reaches for a secret before the CLI knows its folder gets an error, never
//! `keyring`'s in-memory mock that would forget it in silence.

use std::any::Any;
use std::fs;
use std::io::{Read as _, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

use keyring::credential::{Credential, CredentialApi, CredentialBuilderApi};
use sha2::{Digest as _, Sha256};
use zeroize::Zeroizing;

/// The folder's name under the CLI's data folder.
pub const DIR_NAME: &str = "server-secrets";
/// The most a secret may be: a session bundle is a few KiB.
const MAX_SECRET_BYTES: u64 = 64 * 1024;

fn failure(message: &str) -> keyring::Error {
    keyring::Error::PlatformFailure(Box::new(std::io::Error::other(message.to_string())))
}

/// This process's effective user.
fn euid() -> u32 {
    // SAFETY: geteuid(2) reads a process attribute and touches no memory.
    #[allow(unsafe_code)]
    unsafe {
        libc::geteuid()
    }
}

/// Why `meta` (a folder or a file of the store) may not hold a secret, if
/// it may not: another owner, or any bit for group or others.
pub fn refusal(meta: &fs::Metadata, owner: u32) -> Option<&'static str> {
    if meta.uid() != owner {
        return Some("owned by another user");
    }
    if meta.mode() & 0o077 != 0 {
        return Some("readable or writable by others");
    }
    None
}

/// The store: one folder, owner only.
#[derive(Debug)]
pub struct FileStore {
    dir: PathBuf,
}

impl FileStore {
    /// Opens the folder `dir`, creating it `0700` when it is missing. A
    /// folder that is a link, not a folder, or that another user could open
    /// is refused.
    pub fn open(dir: &Path) -> Result<Self, String> {
        match fs::symlink_metadata(dir) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let mut builder = fs::DirBuilder::new();
                builder.mode(0o700);
                builder
                    .create(dir)
                    .map_err(|error| format!("the secrets folder could not be made: {error}"))?;
            }
            Err(error) => return Err(format!("the secrets folder cannot be read: {error}")),
        }
        let meta = fs::symlink_metadata(dir)
            .map_err(|error| format!("the secrets folder cannot be read: {error}"))?;
        if !meta.file_type().is_dir() {
            return Err("the secrets folder is not a folder (a link is refused)".into());
        }
        if let Some(why) = refusal(&meta, euid()) {
            return Err(format!(
                "the secrets folder is {why}; chmod 700 it, as its owner"
            ));
        }
        Ok(Self {
            dir: dir.to_path_buf(),
        })
    }

    fn path_of(&self, target: Option<&str>, service: &str, user: &str) -> PathBuf {
        // A tuple keeps the boundaries (an absent target is not an empty
        // one), as android.rs does.
        let id = serde_json::to_string(&(target, service, user)).unwrap_or_default();
        self.dir.join(
            Sha256::digest(id.as_bytes())
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>(),
        )
    }

    /// The folder is still the one opened, still owner only.
    fn check_dir(&self) -> keyring::Result<()> {
        let meta = fs::symlink_metadata(&self.dir).map_err(|_| failure("secrets folder gone"))?;
        if !meta.file_type().is_dir() || refusal(&meta, euid()).is_some() {
            return Err(failure("the secrets folder is no longer owner only"));
        }
        Ok(())
    }

    fn write(&self, path: &Path, secret: &[u8]) -> keyring::Result<()> {
        self.check_dir()?;
        let temp = path.with_extension(format!("tmp{}", rand::random::<u32>()));
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&temp)
            .map_err(|_| failure("a secret could not be written"))?;
        let written = file
            .write_all(secret)
            .and_then(|()| file.sync_all())
            .and_then(|()| fs::rename(&temp, path));
        if written.is_err() {
            let _ = fs::remove_file(&temp);
            return Err(failure("a secret could not be written"));
        }
        Ok(())
    }

    fn read(&self, path: &Path) -> keyring::Result<Vec<u8>> {
        self.check_dir()?;
        let mut file = match fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)
        {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(keyring::Error::NoEntry)
            }
            Err(_) => return Err(failure("a secret could not be read")),
        };
        let meta = file
            .metadata()
            .map_err(|_| failure("a secret could not be read"))?;
        if !meta.file_type().is_file() || meta.len() > MAX_SECRET_BYTES {
            return Err(failure("a secret is not a plain file"));
        }
        if refusal(&meta, euid()).is_some() {
            return Err(failure("a secret file is not owner only"));
        }
        let mut bytes = Zeroizing::new(Vec::new());
        file.read_to_end(&mut bytes)
            .map_err(|_| failure("a secret could not be read"))?;
        Ok(bytes.to_vec())
    }

    fn delete(&self, path: &Path) -> keyring::Result<()> {
        self.check_dir()?;
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Err(keyring::Error::NoEntry)
            }
            Err(_) => Err(failure("a secret could not be removed")),
        }
    }

    /// How many secrets the folder holds (for `serve`'s status line and the
    /// runbook's "what stays on the disk").
    #[must_use]
    pub fn count(&self) -> usize {
        fs::read_dir(&self.dir).map_or(0, |entries| {
            entries
                .filter_map(Result::ok)
                .filter(|entry| entry.path().extension().is_none())
                .count()
        })
    }
}

struct Builder(std::sync::Arc<FileStore>);

struct FileCredential {
    store: std::sync::Arc<FileStore>,
    path: PathBuf,
}

impl CredentialBuilderApi for Builder {
    fn build(
        &self,
        target: Option<&str>,
        service: &str,
        user: &str,
    ) -> keyring::Result<Box<Credential>> {
        if service.is_empty() {
            return Err(keyring::Error::Invalid(
                "service".into(),
                "must not be empty".into(),
            ));
        }
        Ok(Box::new(FileCredential {
            path: self.0.path_of(target, service, user),
            store: self.0.clone(),
        }))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl CredentialApi for FileCredential {
    fn set_secret(&self, secret: &[u8]) -> keyring::Result<()> {
        self.store.write(&self.path, secret)
    }

    fn get_secret(&self) -> keyring::Result<Vec<u8>> {
        self.store.read(&self.path)
    }

    fn delete_credential(&self) -> keyring::Result<()> {
        self.store.delete(&self.path)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// The builder before the CLI knows its folder: every secret refused.
struct Refuse;

struct Refused;

impl CredentialBuilderApi for Refuse {
    fn build(&self, _: Option<&str>, _: &str, _: &str) -> keyring::Result<Box<Credential>> {
        Ok(Box::new(Refused))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl CredentialApi for Refused {
    fn set_secret(&self, _: &[u8]) -> keyring::Result<()> {
        Err(failure("no secret store is open"))
    }

    fn get_secret(&self) -> keyring::Result<Vec<u8>> {
        Err(failure("no secret store is open"))
    }

    fn delete_credential(&self) -> keyring::Result<()> {
        Err(failure("no secret store is open"))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Makes every secret an error until [`install`] opens the store.
pub fn refuse_all() {
    keyring::set_default_credential_builder(Box::new(Refuse));
}

/// Makes `<data_dir>/server-secrets` the store of every `keyring::Entry`
/// of this process.
pub fn install(data_dir: &Path) -> Result<(), String> {
    let store = FileStore::open(&data_dir.join(DIR_NAME))?;
    keyring::set_default_credential_builder(Box::new(Builder(std::sync::Arc::new(store))));
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    fn store() -> (tempfile::TempDir, std::sync::Arc<FileStore>) {
        let base = tempfile::tempdir().unwrap();
        let store = FileStore::open(&base.path().join(DIR_NAME)).unwrap();
        (base, std::sync::Arc::new(store))
    }

    fn entry(store: &std::sync::Arc<FileStore>, user: &str) -> Box<Credential> {
        Builder(store.clone())
            .build(None, "xyz.carpediem.subrosa.accounts", user)
            .unwrap()
    }

    #[test]
    fn a_secret_round_trips_owner_only_and_its_name_says_nothing() {
        let (_base, store) = store();
        let credential = entry(&store, "https://accounts.example:account-1:vault");
        assert!(matches!(
            credential.get_secret(),
            Err(keyring::Error::NoEntry)
        ));
        credential.set_secret(b"cdm_secret_value").unwrap();
        assert_eq!(credential.get_secret().unwrap(), b"cdm_secret_value");
        let dir_mode = fs::metadata(&store.dir).unwrap().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);
        let names: Vec<String> = fs::read_dir(&store.dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names.len(), 1);
        assert!(!names[0].contains("account") && !names[0].contains("example"));
        assert_eq!(names[0].len(), 64);
        let file_mode = fs::metadata(store.dir.join(&names[0])).unwrap().mode() & 0o777;
        assert_eq!(file_mode, 0o600);
        credential.delete_credential().unwrap();
        assert!(matches!(
            credential.delete_credential(),
            Err(keyring::Error::NoEntry)
        ));
        assert_eq!(store.count(), 0);
    }

    #[test]
    fn a_folder_or_file_others_can_read_is_refused() {
        let (_base, store) = store();
        let credential = entry(&store, "slot");
        credential.set_secret(b"value").unwrap();
        // A file opened to the group: not read.
        let file = fs::read_dir(&store.dir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
        assert!(matches!(
            credential.get_secret(),
            Err(keyring::Error::PlatformFailure(_))
        ));
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(credential.get_secret().unwrap(), b"value");
        // The folder opened to others: nothing read, nothing written.
        fs::set_permissions(&store.dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(
            credential.get_secret(),
            Err(keyring::Error::PlatformFailure(_))
        ));
        assert!(matches!(
            credential.set_secret(b"other"),
            Err(keyring::Error::PlatformFailure(_))
        ));
        // And it is not opened again either.
        assert!(FileStore::open(&store.dir).is_err());
        fs::set_permissions(&store.dir, fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[test]
    fn a_link_in_the_way_is_never_followed() {
        let base = tempfile::tempdir().unwrap();
        let real = base.path().join("elsewhere");
        fs::create_dir(&real).unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o700)).unwrap();
        let link = base.path().join(DIR_NAME);
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(
            FileStore::open(&link).is_err(),
            "a linked folder is refused"
        );

        let (_base, store) = store();
        let credential = entry(&store, "slot");
        let decoy = base.path().join("decoy");
        fs::write(&decoy, b"planted").unwrap();
        fs::set_permissions(&decoy, fs::Permissions::from_mode(0o600)).unwrap();
        let path = store.path_of(None, "xyz.carpediem.subrosa.accounts", "slot");
        std::os::unix::fs::symlink(&decoy, &path).unwrap();
        assert!(matches!(
            credential.get_secret(),
            Err(keyring::Error::PlatformFailure(_))
        ));
        // A write replaces the link by a file of its own, never writes
        // through it.
        credential.set_secret(b"mine").unwrap();
        assert_eq!(fs::read(&decoy).unwrap(), b"planted");
        assert_eq!(credential.get_secret().unwrap(), b"mine");
    }

    #[test]
    fn before_the_store_opens_every_secret_is_refused() {
        let credential = Refuse.build(None, "s", "u").unwrap();
        assert!(matches!(
            credential.get_secret(),
            Err(keyring::Error::PlatformFailure(_))
        ));
        assert!(credential.set_secret(b"x").is_err());
        assert!(credential.delete_credential().is_err());
    }
}
