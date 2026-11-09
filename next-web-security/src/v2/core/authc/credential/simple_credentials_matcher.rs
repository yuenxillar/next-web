//! The matcher that compares the two credentials as the text they render as,
//! which is what a store of plaintext passwords needs.

use crate::core::authc::{
    authentication_info::AuthenticationInfo, authentication_token::AuthenticationToken,
    credential::credentials_matcher::CredentialsMatcher,
};

/// A matcher that compares the submitted credential with the stored one as
/// rendered text.
///
/// A stored hash never matches, because its text is not what the user typed; use
/// [`HashedCredentialsMatcher`] or [`PasswordMatcher`] for a store of hashes.
///
/// A token that carries no credential, and an account that stores none, do not
/// match: an account without a password is not an account that anyone may log
/// in to with an empty one. Shiro refuses that pair the same way, and it matters
/// because this matcher is the default of [`SimpleAccountRealm`].
///
/// The comparison reads every byte of both values rather than stopping at the
/// first difference, so the time it takes does not tell a caller how much of a
/// guess was right. The length of the stored value still shows in the time, which
/// a deployment that cares about can remove by hashing both sides first.
///
/// [`HashedCredentialsMatcher`]: super::hashed_credentials_matcher::HashedCredentialsMatcher
/// [`PasswordMatcher`]: super::password_matcher::PasswordMatcher
/// [`SimpleAccountRealm`]: crate::core::realm::simple_account_realm::SimpleAccountRealm
pub struct SimpleCredentialsMatcher {}

impl CredentialsMatcher for SimpleCredentialsMatcher {
    fn do_credentials_match(
        &self,
        token: &dyn AuthenticationToken,
        info: &dyn AuthenticationInfo,
    ) -> bool {
        let (Some(submitted), Some(stored)) = (token.get_credentials(), info.get_credentials())
        else {
            return false;
        };

        constant_time_eq(
            submitted.to_string().as_bytes(),
            stored.to_string().as_bytes(),
        )
    }
}

impl Default for SimpleCredentialsMatcher {
    fn default() -> Self {
        Self {}
    }
}

/// Returns whether the two byte strings are equal, reading all of both.
///
/// The comparison of two values of different length cannot be constant time,
/// because the length is not a secret; the bytes of two values of the same
/// length are compared without an early exit.
fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }

    let difference = left
        .iter()
        .zip(right)
        .fold(0u8, |carry, (left, right)| carry | (left ^ right));

    difference == 0
}

#[cfg(test)]
mod tests {
    use super::SimpleCredentialsMatcher;
    use crate::core::authc::{
        credential::credentials_matcher::CredentialsMatcher,
        simple_authentication_info::SimpleAuthenticationInfo,
        username_password_token::UsernamePasswordToken,
    };

    fn info(password: Option<&str>) -> SimpleAuthenticationInfo {
        SimpleAuthenticationInfo::new(
            std::sync::Arc::new(
                crate::core::subject::simple_principal_collection::SimplePrincipalCollection::new(
                    [next_web_core::any::AnyValue::String("root".to_string())],
                    "realm",
                ),
            ),
            password.map(|password| next_web_core::any::AnyValue::String(password.to_string())),
        )
    }

    fn token(password: &str) -> UsernamePasswordToken {
        UsernamePasswordToken::new("root".to_string(), password.to_string(), false, None)
    }

    #[test]
    fn the_stored_credential_is_the_one_that_matches() {
        let matcher = SimpleCredentialsMatcher::default();

        assert!(matcher.do_credentials_match(&token("secret"), &info(Some("secret"))));
        assert!(!matcher.do_credentials_match(&token("wrong"), &info(Some("secret"))));
    }

    #[test]
    fn a_missing_credential_on_either_side_never_matches() {
        let matcher = SimpleCredentialsMatcher::default();
        let no_credential = info(None);

        // An account that stores no password is not an account anyone may log
        // in to with an empty one.
        assert!(!matcher.do_credentials_match(&token(""), &no_credential));
        assert!(!matcher.do_credentials_match(&token("anything"), &no_credential));
    }
}
