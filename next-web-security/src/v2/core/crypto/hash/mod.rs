//! The hashes of Shiro.
//!
//! A hash of a password is reproducible only with the same algorithm, the same
//! salt, and the same iteration count, so the stored form carries its own
//! parameters: see [`DefaultPasswordService`](password_service::DefaultPasswordService).

/// The hashing of a password for storage, and the verification of one.
pub mod password_service;
/// The salted, iterated digest of a value.
pub mod simple_hash;

pub use password_service::DefaultPasswordService;
pub use simple_hash::{HashAlgorithm, SimpleHash};
