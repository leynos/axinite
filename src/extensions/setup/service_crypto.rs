//! Sealing port for confidential endpoint bindings.
//!
//! The binding service owns associated data and record semantics; this port
//! only seals and authenticates bytes, so the domain does not depend on the
//! secrets implementation.

use std::fmt;

use crate::secrets::SecretsCrypto;

/// Sealing operations the binding service needs from its key holder.
///
/// The service owns the associated data and record semantics; this port only
/// seals and authenticates bytes, so the domain does not depend on the secrets
/// implementation.
pub trait BindingCrypto: Send + Sync {
    /// Seal `plaintext`, returning ciphertext and its per-record salt.
    fn seal(
        &self,
        plaintext: &[u8],
        associated_data: &[u8],
    ) -> Result<(Vec<u8>, Vec<u8>), BindingCryptoError>;

    /// Authenticate a stored value and discard its plaintext.
    fn open(
        &self,
        ciphertext: &[u8],
        salt: &[u8],
        associated_data: &[u8],
    ) -> Result<(), BindingCryptoError>;
}

/// A binding seal or open operation failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BindingCryptoError;

impl fmt::Display for BindingCryptoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("endpoint binding crypto operation failed")
    }
}

impl std::error::Error for BindingCryptoError {}

impl BindingCrypto for SecretsCrypto {
    fn seal(
        &self,
        plaintext: &[u8],
        associated_data: &[u8],
    ) -> Result<(Vec<u8>, Vec<u8>), BindingCryptoError> {
        self.encrypt_endpoint_binding(plaintext, associated_data)
            .map_err(|_| BindingCryptoError)
    }

    fn open(
        &self,
        ciphertext: &[u8],
        salt: &[u8],
        associated_data: &[u8],
    ) -> Result<(), BindingCryptoError> {
        self.decrypt_endpoint_binding(ciphertext, salt, associated_data)
            .map(|_| ())
            .map_err(|_| BindingCryptoError)
    }
}
