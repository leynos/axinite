//! Composition binding between the secrets implementation and the setup port.
//!
//! The domain declares [`BindingCrypto`]; this module supplies the concrete
//! implementation, keeping the dependency direction out of the setup tree.

use crate::extensions::setup::{BindingCrypto, BindingCryptoError};

use super::SecretsCrypto;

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
