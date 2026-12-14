//! The matchers that decide whether the credentials a token carries are the ones
//! a realm stored, plus the comparison helpers they share.

/// A matcher that accepts every credential, for a token verified elsewhere.
pub mod allow_all_credentials_matcher;
/// A matcher that verifies passwords stored as adaptive BCrypt hashes.
pub mod bcrypt_credentials_matcher;
/// The contract of a component that compares a token with stored credentials.
pub mod credentials_matcher;
/// A matcher that hashes the submitted credentials and compares the hash.
pub mod hashed_credentials_matcher;
/// A matcher that verifies a password in the modular crypt format of Shiro.
pub mod password_matcher;
/// The matchers whose stored hashes are fixed to SHA-256, SHA-384 or SHA-512.
pub mod sha_credentials_matchers;
/// A matcher that compares the credentials as the text they render as.
pub mod simple_credentials_matcher;

pub use allow_all_credentials_matcher::AllowAllCredentialsMatcher;
pub use bcrypt_credentials_matcher::BcryptCredentialsMatcher;
pub use credentials_matcher::CredentialsMatcher;
pub use hashed_credentials_matcher::HashedCredentialsMatcher;
use next_web_core::any::AnyValue;
pub use password_matcher::PasswordMatcher;
pub use sha_credentials_matchers::{
    Sha256CredentialsMatcher, Sha384CredentialsMatcher, Sha512CredentialsMatcher,
};
pub use simple_credentials_matcher::SimpleCredentialsMatcher;

/// Compares a submitted credential with a stored one without leaking where they
/// differ.
///
/// # Arguments
///
/// * `submitted` - The credential the user submitted, rendered as text.
/// * `stored` - The credential the store holds, rendered as text.
pub fn credentials_equal(submitted: &str, stored: &str) -> bool {
    let submitted = submitted.as_bytes();
    let stored = stored.as_bytes();

    if submitted.len() != stored.len() {
        return false;
    }

    let mut difference = 0u8;
    for (left, right) in submitted.iter().zip(stored.iter()) {
        difference |= left ^ right;
    }

    difference == 0
}

/// Returns the text of a credential.
///
/// # Arguments
///
/// * `credentials` - The credential as the AnyValue a token or an account holds.
pub fn credentials_text(credentials: &AnyValue) -> String {
    credentials.to_string()
}

#[cfg(test)]
mod tests {
    use next_web_core::any::AnyValue;

    use super::{credentials_equal, credentials_text};

    #[test]
    fn the_same_text_matches_and_a_different_one_does_not() {
        assert!(credentials_equal("secret", "secret"));
        assert!(!credentials_equal("secret", "Secret"));
        assert!(!credentials_equal("secret", "secret "));
        assert!(!credentials_equal("", "x"));
        assert!(credentials_equal("", ""));
    }

    #[test]
    fn a_credential_is_compared_as_the_text_it_renders_as() {
        assert_eq!(
            credentials_text(&AnyValue::String("secret".to_string())),
            "secret"
        );
        assert_eq!(
            credentials_text(&AnyValue::Number(next_web_core::any::Number::UInt(42))),
            "42"
        );
    }
}
