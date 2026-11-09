//! The cryptographic primitives of Shiro: the ciphers that encrypt a value
//! under a key, the hashes that store a password, and the error they share.

/// The symmetric ciphers.
pub mod cipher;
/// The error of an encryption, a decryption, or an unknown hash algorithm.
pub mod crypto_error;
/// The salted, iterated hashes, and the stored password built on one.
pub mod hash;
