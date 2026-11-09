//! The error the cryptographic services fail with.

use std::error::Error;
use std::fmt::{self, Display, Formatter};

/// Why an encryption, a decryption, or a hash failed.
///
/// Apache Shiro's `CryptoException`, split into the cases a caller can act on,
/// plus [`CryptoError::UnknownAlgorithm`] for a hash name the port does not
/// compute.
#[derive(Debug, Clone)]
pub enum CryptoError {
    /// The plaintext was not encrypted.
    ///
    /// The carrier names the cause: usually the random source of the operating
    /// system refused to produce the nonce, which leaves no safe way to reuse
    /// one, so the call is abandoned rather than retried with a weak nonce.
    EncryptionError(String),
    /// The ciphertext was not decrypted.
    ///
    /// The value is not the format the cipher writes, the key is the wrong one,
    /// or an authenticated cipher rejected the value because it was altered.
    /// The three cannot be told apart, deliberately: a caller learns that the
    /// value is unusable, not why, so a forged value is not distinguishable
    /// from a corrupt one.
    DecryptionError(String),
    /// The key is not the length or the format the cipher requires.
    ///
    /// A caller must treat this as a configuration error: the cipher refuses
    /// the key instead of padding it, because a padded key is a weaker key than
    /// the one the caller believes it configured.
    InvalidKey,
    /// The name of a hash algorithm the port does not compute.
    ///
    /// Carries the name as it was spelled by the caller.
    UnknownAlgorithm(String),
}

impl Error for CryptoError {}

impl Display for CryptoError {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        match self {
            CryptoError::EncryptionError(msg) => write!(f, "Encryption error: {}", msg),
            CryptoError::DecryptionError(msg) => write!(f, "Decryption error: {}", msg),
            CryptoError::InvalidKey => write!(f, "Invalid key"),
            CryptoError::UnknownAlgorithm(name) => {
                write!(f, "Unknown hash algorithm: {name}")
            }
        }
    }
}
