//! The contract of a cipher.

use crate::core::crypto::crypto_error::CryptoError;

/// Encrypts a value under a key, and decrypts it back with the same key.
///
/// Apache Shiro's `CipherService`, reduced to the byte-slice operations this
/// port uses. The implementations here hold no state between calls, so one
/// service serves every caller of the process and every call carries its own
/// key.
///
/// # The ciphertext
///
/// The output is in the format the implementation chooses, and only that
/// implementation reads it back: it may carry a nonce, a tag, or a version
/// header in front of the encrypted bytes. A caller stores the whole value and
/// never slices it.
///
/// # Choosing an implementation
///
/// Prefer a cipher that authenticates its ciphertext, such as
/// [`AesCipherService`](crate::core::crypto::cipher::aes_cipher_service::AesCipherService).
/// A cipher without authentication decrypts a value that was altered on the
/// way, and hands the caller a corrupted plaintext that looks genuine, which
/// for a cookie means a forged identity that looks authentic.
pub trait CipherService {
    /// Encrypts the data under the key.
    ///
    /// # Arguments
    ///
    /// * `data` - The plaintext.
    /// * `key` - The key. Its required length is the choice of the
    ///   implementation, and a key of the wrong length is refused rather than
    ///   stretched.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::InvalidKey`] when the key is not the length the
    /// cipher requires, and [`CryptoError::EncryptionError`] when the plaintext
    /// cannot be encrypted.
    fn encrypt(&self, data: &[u8], key: &[u8]) -> Result<Vec<u8>, CryptoError>;

    /// Decrypts a value that [`CipherService::encrypt`] produced.
    ///
    /// # Arguments
    ///
    /// * `encrypted` - The whole ciphertext, including the header the
    ///   implementation wrote.
    /// * `key` - The key it was encrypted with.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::InvalidKey`] when the key is not the length the
    /// cipher requires, and [`CryptoError::DecryptionError`] when the value is
    /// too short to hold its header, the key is the wrong one, or an
    /// authenticated cipher rejects the value as altered.
    ///
    /// An error means the plaintext must not be used. With an authenticated
    /// cipher it is also safe to treat the ciphertext as forged.
    fn decrypt(&self, encrypted: &[u8], key: &[u8]) -> Result<Vec<u8>, CryptoError>;
}
