//! The key the wiki is sealed with on disk (lot C8.3, ADR-0144).
//!
//! A random 256-bit key made on this device, kept in the OS keychain and
//! nowhere else, the way the provenance key is (ADR-0131): the app and the
//! code CLI keep one each (`app`, `cli`), because a keychain item is read
//! without a prompt only by the program that made it, and a prompt would
//! hang a run no one watches. It never travels: the wiki is never
//! synchronised, so the vault's key (ADR-0049), which every device of the
//! account holds, is not the right one.
//!
//! An ephemeral key ([`Held::random`]) serves a process that must leave
//! nothing it could read again: a test, the bench's runs (`subrosa-code`
//! with `SUBROSA_CODE_WIKI_EPHEMERAL=1`). Its wiki dies with the process:
//! the file it sealed stays unreadable.

use std::sync::Mutex;

use zeroize::Zeroizing;

use crate::domain::types::AppError;

/// The keychain service of the wiki's keys.
pub const KEYCHAIN_SERVICE: &str = "xyz.carpediem.subrosa.code-wiki";

fn unavailable(detail: &str) -> AppError {
    AppError::new(
        "code_wiki_key_unavailable",
        format!("The key that seals the code wiki on this device cannot be read: {detail}."),
    )
}

/// Something that hands the wiki's key.
pub trait WikiKey: Send + Sync {
    /// The key, from wherever it is kept (a keychain is asked).
    fn key(&self) -> Result<Zeroizing<[u8; 32]>, AppError>;
    /// The key when this process already holds it, asking nothing: what
    /// `status` may use (it never reads or writes a keychain).
    fn held(&self) -> Option<Zeroizing<[u8; 32]>> {
        None
    }
    /// The program whose keychain keeps the key (`app`, `cli`), when one
    /// does: `status` finds that program's wikis by it without asking the
    /// keychain (seventh pass, M11). A key held in memory has none.
    fn account(&self) -> Option<&'static str> {
        None
    }
}

/// A key held in memory: a test's, or an ephemeral one.
pub struct Held(Zeroizing<[u8; 32]>);

impl Held {
    #[must_use]
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(Zeroizing::new(bytes))
    }

    /// A key no other process will ever hold.
    #[must_use]
    pub fn random() -> Self {
        Self(Zeroizing::new(rand::random()))
    }
}

impl WikiKey for Held {
    fn key(&self) -> Result<Zeroizing<[u8; 32]>, AppError> {
        Ok(Zeroizing::new(*self.0))
    }
    fn held(&self) -> Option<Zeroizing<[u8; 32]>> {
        Some(Zeroizing::new(*self.0))
    }
}

/// The keychain key `account` (`app` or `cli`), made on first use, read
/// once per process and then held.
pub struct Keychain {
    account: &'static str,
    held: Mutex<Option<Zeroizing<[u8; 32]>>>,
    /// How often this key asked the keychain (tests).
    #[cfg(test)]
    pub asks: std::sync::atomic::AtomicUsize,
}

/// The app's key.
pub static APP: Keychain = Keychain::new("app");
/// The code CLI's key.
pub static CLI: Keychain = Keychain::new("cli");

impl Keychain {
    pub(crate) const fn new(account: &'static str) -> Self {
        Self {
            account,
            held: Mutex::new(None),
            #[cfg(test)]
            asks: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, Option<Zeroizing<[u8; 32]>>> {
        self.held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl WikiKey for Keychain {
    fn key(&self) -> Result<Zeroizing<[u8; 32]>, AppError> {
        let mut held = self.slot();
        if held.is_none() {
            #[cfg(test)]
            self.asks.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            *held = Some(read_or_make(self.account)?);
        }
        held.as_ref()
            .map(|key| Zeroizing::new(**key))
            .ok_or_else(|| unavailable("no key"))
    }

    fn held(&self) -> Option<Zeroizing<[u8; 32]>> {
        self.slot().as_ref().map(|key| Zeroizing::new(**key))
    }

    fn account(&self) -> Option<&'static str> {
        Some(self.account)
    }
}

/// A test never reaches the person's keychain (no test touches their
/// desktop): the lib's tests use a key of their own.
#[cfg(test)]
fn read_or_make(_account: &str) -> Result<Zeroizing<[u8; 32]>, AppError> {
    Err(unavailable("tests use a key of their own"))
}

#[cfg(not(test))]
fn read_or_make(account: &str) -> Result<Zeroizing<[u8; 32]>, AppError> {
    use base64::Engine as _;
    let engine = base64::engine::general_purpose::STANDARD;
    let entry = keyring::Entry::new(KEYCHAIN_SERVICE, account)
        .map_err(|_| unavailable("the keychain cannot be opened"))?;
    match entry.get_password() {
        Ok(text) => {
            let text = Zeroizing::new(text);
            let bytes = Zeroizing::new(
                engine
                    .decode(text.trim())
                    .map_err(|_| unavailable("the stored key is not one"))?,
            );
            let key: [u8; 32] = bytes
                .as_slice()
                .try_into()
                .map_err(|_| unavailable("the stored key is not one"))?;
            Ok(Zeroizing::new(key))
        }
        Err(keyring::Error::NoEntry) => {
            let key = Zeroizing::new(rand::random::<[u8; 32]>());
            let text = Zeroizing::new(engine.encode(key.as_slice()));
            entry
                .set_password(&text)
                .map_err(|_| unavailable("the keychain refused the new key"))?;
            Ok(key)
        }
        Err(_) => Err(unavailable("the keychain cannot be read")),
    }
}
