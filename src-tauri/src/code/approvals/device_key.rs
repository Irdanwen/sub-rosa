//! A phone's approval key (lot C6.2, ADR-0130 addendum).
//!
//! On an iPhone the key is a P-256 key made in the Secure Enclave, its use
//! guarded by the biometry enrolled when it was made
//! (`kSecAccessControlBiometryCurrentSet`, the access control `LAPolicy`
//! evaluates): every signature asks for Face ID, the private key never leaves
//! the enclave, and a new face or finger enrolled on the phone voids it. A
//! simulator has no enclave: there the key lives in the keychain under the
//! same biometry, and is enrolled as such (`keychain_biometry`), never as an
//! enclave key. Anywhere else (a Mac, Android for now) there is no approval
//! key: signing fails closed with `code_approval_key_unavailable`.
//!
//! The account's passkeys were the other road. The app reaches them
//! (`apple_passkey`), but an assertion verifies only against the public key
//! the account service holds, the one party this design keeps out of the
//! decision; a key enrolled through the vault does not ask it.

use crate::domain::types::AppError;

/// Signs a message with the approval key `key_id`: ECDSA P-256 over
/// SHA-256 of the message, DER.
pub trait Signer: Send + Sync {
    fn sign(&self, key_id: &str, message: &[u8]) -> Result<Vec<u8>, AppError>;
}

/// A key just made: its public half, SEC1 uncompressed, and how it is kept.
pub struct Made {
    pub public_sec1: Vec<u8>,
    pub protection: &'static str,
}

/// Makes the approval key `key_id`.
pub trait KeyMaker: Send + Sync {
    fn make(&self, key_id: &str) -> Result<Made, AppError>;
}

/// The platform's key store.
#[derive(Clone, Copy, Debug)]
pub struct Platform;

fn unavailable() -> AppError {
    AppError::new(
        "code_approval_key_unavailable",
        "This device cannot sign an approval.",
    )
}

impl Signer for Platform {
    fn sign(&self, key_id: &str, message: &[u8]) -> Result<Vec<u8>, AppError> {
        #[cfg(target_os = "ios")]
        {
            ios::sign(key_id, message)
        }
        #[cfg(not(target_os = "ios"))]
        {
            let _ = (key_id, message);
            Err(unavailable())
        }
    }
}

impl KeyMaker for Platform {
    fn make(&self, key_id: &str) -> Result<Made, AppError> {
        #[cfg(target_os = "ios")]
        {
            ios::make(key_id)
        }
        #[cfg(not(target_os = "ios"))]
        {
            let _ = key_id;
            Err(unavailable())
        }
    }
}

/// The keychain tag of the approval key `key_id`.
#[must_use]
pub fn tag(key_id: &str) -> String {
    format!("xyz.carpediem.subrosa.code-approval.{key_id}")
}

#[cfg(target_os = "ios")]
mod ios {
    use core_foundation::base::{CFType, TCFType};
    use core_foundation::boolean::CFBoolean;
    use core_foundation::data::CFData;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::number::CFNumber;
    use core_foundation::string::{CFString, CFStringRef};
    use security_framework::access_control::{ProtectionMode, SecAccessControl};
    use security_framework::key::{Algorithm, SecKey};
    use security_framework_sys::access_control::{
        kSecAccessControlBiometryCurrentSet, kSecAccessControlPrivateKeyUsage,
    };
    use security_framework_sys::base::{errSecSuccess, SecKeyRef};
    use security_framework_sys::item::{
        kSecAttrAccessControl, kSecAttrIsPermanent, kSecAttrKeyClass, kSecAttrKeyClassPrivate,
        kSecAttrKeySizeInBits, kSecAttrKeyType, kSecAttrKeyTypeECSECPrimeRandom, kSecAttrTokenID,
        kSecAttrTokenIDSecureEnclave, kSecClass, kSecClassKey, kSecPrivateKeyAttrs, kSecReturnRef,
    };
    use security_framework_sys::keychain_item::SecItemCopyMatching;

    use super::{tag, unavailable, Made};
    use crate::domain::types::AppError;

    unsafe extern "C" {
        static kSecAttrApplicationTag: CFStringRef;
    }

    fn key(name: CFStringRef) -> CFString {
        unsafe { CFString::wrap_under_get_rule(name) }
    }

    fn denied() -> AppError {
        AppError::new(
            "code_approval_not_signed",
            "The approval was not signed. Try again with Face ID.",
        )
    }

    /// The simulator has no Secure Enclave: its key is a keychain key under
    /// the same biometry, and says so.
    #[cfg(target_abi = "sim")]
    const ENCLAVE: bool = false;
    #[cfg(not(target_abi = "sim"))]
    const ENCLAVE: bool = true;

    pub(super) fn make(key_id: &str) -> Result<Made, AppError> {
        let flags = if ENCLAVE {
            kSecAccessControlBiometryCurrentSet | kSecAccessControlPrivateKeyUsage
        } else {
            kSecAccessControlBiometryCurrentSet
        };
        let access = SecAccessControl::create_with_protection(
            Some(ProtectionMode::AccessibleWhenPasscodeSetThisDeviceOnly),
            flags,
        )
        .map_err(|_| unavailable())?;
        let private: CFDictionary<CFType, CFType> = CFDictionary::from_CFType_pairs(&[
            (
                key(unsafe { kSecAttrIsPermanent }).as_CFType(),
                CFBoolean::true_value().as_CFType(),
            ),
            (
                key(unsafe { kSecAttrApplicationTag }).as_CFType(),
                CFData::from_buffer(tag(key_id).as_bytes()).as_CFType(),
            ),
            (
                key(unsafe { kSecAttrAccessControl }).as_CFType(),
                access.as_CFType(),
            ),
        ]);
        let mut pairs = vec![
            (
                key(unsafe { kSecAttrKeyType }).as_CFType(),
                key(unsafe { kSecAttrKeyTypeECSECPrimeRandom }).as_CFType(),
            ),
            (
                key(unsafe { kSecAttrKeySizeInBits }).as_CFType(),
                CFNumber::from(256_i32).as_CFType(),
            ),
            (
                key(unsafe { kSecPrivateKeyAttrs }).as_CFType(),
                private.as_CFType(),
            ),
        ];
        if ENCLAVE {
            pairs.push((
                key(unsafe { kSecAttrTokenID }).as_CFType(),
                key(unsafe { kSecAttrTokenIDSecureEnclave }).as_CFType(),
            ));
        }
        let attributes: CFDictionary<CFType, CFType> = CFDictionary::from_CFType_pairs(&pairs);
        #[allow(deprecated)]
        let made = SecKey::generate(attributes.into_untyped()).map_err(|_| unavailable())?;
        let public = made
            .public_key()
            .and_then(|public| public.external_representation())
            .ok_or_else(unavailable)?;
        Ok(Made {
            public_sec1: public.to_vec(),
            protection: if ENCLAVE {
                "secure_enclave_biometry"
            } else {
                "keychain_biometry"
            },
        })
    }

    fn find(key_id: &str) -> Result<SecKey, AppError> {
        let query: CFDictionary<CFType, CFType> = CFDictionary::from_CFType_pairs(&[
            (
                key(unsafe { kSecClass }).as_CFType(),
                key(unsafe { kSecClassKey }).as_CFType(),
            ),
            (
                key(unsafe { kSecAttrKeyClass }).as_CFType(),
                key(unsafe { kSecAttrKeyClassPrivate }).as_CFType(),
            ),
            (
                key(unsafe { kSecAttrApplicationTag }).as_CFType(),
                CFData::from_buffer(tag(key_id).as_bytes()).as_CFType(),
            ),
            (
                key(unsafe { kSecReturnRef }).as_CFType(),
                CFBoolean::true_value().as_CFType(),
            ),
        ]);
        let mut found: core_foundation::base::CFTypeRef = std::ptr::null();
        let status = unsafe { SecItemCopyMatching(query.as_concrete_TypeRef(), &mut found) };
        if status != errSecSuccess || found.is_null() {
            return Err(AppError::new(
                "code_approval_key_missing",
                "Set up approvals on this device first.",
            ));
        }
        Ok(unsafe { SecKey::wrap_under_create_rule(found as SecKeyRef) })
    }

    /// Signs: the system asks for Face ID before the enclave signs.
    pub(super) fn sign(key_id: &str, message: &[u8]) -> Result<Vec<u8>, AppError> {
        find(key_id)?
            .create_signature(Algorithm::ECDSASignatureMessageX962SHA256, message)
            .map_err(|_| denied())
    }
}

/// The same signature a SecKey gives, made by a software key: the desktop's
/// verification is checked against both.
#[cfg(test)]
pub(crate) mod software {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use p256::ecdsa::{signature::Signer as _, Signature, SigningKey};

    use super::{KeyMaker, Made, Signer};
    use crate::domain::types::AppError;

    /// Keys made in memory, by id.
    #[derive(Default)]
    pub(crate) struct Keys {
        pub(crate) made: Mutex<HashMap<String, SigningKey>>,
    }

    pub(crate) fn fresh() -> SigningKey {
        loop {
            let bytes = p256::FieldBytes::from(rand::random::<[u8; 32]>());
            if let Ok(key) = SigningKey::from_bytes(&bytes) {
                return key;
            }
        }
    }

    pub(crate) fn public_sec1(key: &SigningKey) -> Vec<u8> {
        key.verifying_key().to_sec1_point(false).as_bytes().to_vec()
    }

    impl KeyMaker for Keys {
        fn make(&self, key_id: &str) -> Result<Made, AppError> {
            let key = fresh();
            let public_sec1 = public_sec1(&key);
            self.made
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(key_id.to_string(), key);
            Ok(Made {
                public_sec1,
                protection: "secure_enclave_biometry",
            })
        }
    }

    impl Signer for Keys {
        fn sign(&self, key_id: &str, message: &[u8]) -> Result<Vec<u8>, AppError> {
            let keys = self
                .made
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let key = keys.get(key_id).ok_or_else(|| {
                AppError::new(
                    "code_approval_key_missing",
                    "Set up approvals on this device first.",
                )
            })?;
            let signature: Signature = key.sign(message);
            Ok(signature.to_der().as_bytes().to_vec())
        }
    }
}
