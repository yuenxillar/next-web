use aes_gcm::{
    Aes256Gcm, Nonce,
    aead::generic_array::typenum::U12,
    aead::{rand_core::RngCore, Aead,  KeyInit, OsRng},
};

use crate::core::crypto::{cipher::cipher_service::CipherService, crypto_error::CryptoError};

/// AES-256-GCM encryption for values stored in client cookies.
#[derive(Clone, Default)]
pub struct AesCipherService;

impl CipherService for AesCipherService {
    fn encrypt(&self, data: &[u8], key: &[u8]) -> Result<Vec<u8>, CryptoError> {
        let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| CryptoError::InvalidKey)?;
        let mut nonce_bytes = [0_u8; 12];
        OsRng.try_fill_bytes(&mut nonce_bytes)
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
    pub fn generate_new_key(&self) -> Result<Vec<u8>, CryptoError> {
        let mut key = vec![0_u8; 32];
        OsRng.try_fill_bytes(&mut key)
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
