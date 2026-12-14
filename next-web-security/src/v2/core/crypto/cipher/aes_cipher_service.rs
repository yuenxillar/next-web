//! AES-256-GCM, the cipher that protects the cookies of this port.

use aes_gcm::{
    Aes256Gcm, Nonce,
    aead::generic_array::typenum::U12,
    aead::{Aead, KeyInit, OsRng, rand_core::RngCore},
};

use crate::core::crypto::{cipher::cipher_service::CipherService, crypto_error::CryptoError};

/// Encrypts a value under a 256-bit key with AES-256-GCM.
///
/// Apache Shiro's `AesCipherService` of 3.0.1, whose default mode is GCM, so
/// every ciphertext is authenticated. The port fixes the key size at 256 bits;
/// the Java default is 128.
///
/// # What the caller must do
///
/// The key must be exactly 32 bytes, must come from a random source — take it
/// from [`AesCipherService::generate_new_key`] — and must be kept outside the
/// data it protects. A key derived from a password, a key shorter than 32
/// bytes, or a key compiled into the binary is not a secret: whoever reads the
/// binary or guesses the password decrypts every value the cipher has written.
/// A key that all deployments share turns a forged cookie on one installation
/// into a forged cookie on all of them. Losing the key invalidates every value
/// encrypted under it, so it is stored and backed up the way a signing key is.
///
/// # The ciphertext
///
/// The 12-byte nonce comes first, then the encrypted bytes with their 16-byte
/// authentication tag. The nonce is drawn from the operating system's random
/// source on every call, so encrypting the same plaintext twice gives two
/// different ciphertexts, and a nonce is never reused under one key — the reuse
/// that would break GCM. Nothing is bound as associated data, so a ciphertext
/// proves that the value was written under the key, not which cookie or which
/// user it was written for; a caller that needs that binding must record it
/// beside the ciphertext.
///
/// A value that was truncated or altered is refused by
/// [`CipherService::decrypt`] instead of being decrypted into garbage.
#[derive(Clone, Default)]
pub struct AesCipherService;

impl CipherService for AesCipherService {
    fn encrypt(&self, data: &[u8], key: &[u8]) -> Result<Vec<u8>, CryptoError> {
        let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| CryptoError::InvalidKey)?;
        let mut nonce_bytes = [0_u8; 12];
        OsRng
            .try_fill_bytes(&mut nonce_bytes)
            .map_err(|error| CryptoError::EncryptionError(error.to_string()))?;
        let nonce = Nonce::<U12>::from_slice(&nonce_bytes);
        let ciphertext = cipher
            .encrypt(nonce, data)
            .map_err(|_| CryptoError::EncryptionError("AES-GCM encryption failed".into()))?;

        let mut output = Vec::with_capacity(nonce.len() + ciphertext.len());
        output.extend_from_slice(nonce);
        output.extend_from_slice(&ciphertext);
        Ok(output)
    }

    fn decrypt(&self, encrypted: &[u8], key: &[u8]) -> Result<Vec<u8>, CryptoError> {
        let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| CryptoError::InvalidKey)?;
        let (nonce, ciphertext) =
            encrypted
                .get(..12)
                .zip(encrypted.get(12..))
                .ok_or_else(|| {
                    CryptoError::DecryptionError("ciphertext is shorter than its nonce".into())
                })?;
        let nonce = Nonce::<U12>::from_slice(nonce);

        cipher
            .decrypt(nonce, ciphertext)
            .map_err(|_| CryptoError::DecryptionError("AES-GCM authentication failed".into()))
    }
}

impl AesCipherService {
    /// Generates a random 256-bit key from the operating system's random source.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::EncryptionError`] when the random source is
    /// unavailable. Do not fall back to a weaker source: a predictable key
    /// makes every value the cipher wrote readable, and nothing in the
    /// ciphertext shows that it happened.
    ///
    /// The key is not stored. The caller persists it outside the data it
    /// protects, and reuses it for every value that must still be readable
    /// after a restart.
    pub fn generate_new_key(&self) -> Result<Vec<u8>, CryptoError> {
        let mut key = vec![0_u8; 32];
        OsRng
            .try_fill_bytes(&mut key)
            .map_err(|error| CryptoError::EncryptionError(error.to_string()))?;
        Ok(key)
    }
}

#[cfg(test)]
mod tests {
    use super::AesCipherService;
    use crate::core::crypto::cipher::cipher_service::CipherService;

    #[test]
    fn ciphertext_round_trips_and_uses_a_fresh_nonce() {
        let service = AesCipherService;
        let key = service
            .generate_new_key()
            .expect("the system random source is available");
        let first = service
            .encrypt(b"remembered identity", &key)
            .expect("encryption succeeds");
        let second = service
            .encrypt(b"remembered identity", &key)
            .expect("encryption succeeds");

        assert_ne!(first, second);
        assert_ne!(&first[12..], b"remembered identity");
        assert_eq!(
            service
                .decrypt(&first, &key)
                .expect("the ciphertext authenticates"),
            b"remembered identity"
        );
    }

    #[test]
    fn a_tampered_ciphertext_is_rejected() {
        let service = AesCipherService;
        let key = service
            .generate_new_key()
            .expect("the system random source is available");
        let mut ciphertext = service
            .encrypt(b"identity", &key)
            .expect("encryption succeeds");
        let last = ciphertext.len() - 1;
        ciphertext[last] ^= 1;

        assert!(service.decrypt(&ciphertext, &key).is_err());
    }

    #[test]
    fn an_invalid_key_is_rejected() {
        assert!(AesCipherService.encrypt(b"identity", b"short").is_err());
    }
}
