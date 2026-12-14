//! The matcher that verifies a password against a BCrypt hash.

use crate::core::authc::{
    authentication_info::AuthenticationInfo, authentication_token::AuthenticationToken,
    credential::credentials_matcher::CredentialsMatcher,
};

/// Verifies passwords stored as adaptive BCrypt hashes.
///
/// Hash a password when creating or changing an account with
/// `bcrypt::hash(password, cost)` and store the encoded result. This matcher
/// only verifies hashes; it never accepts a plaintext stored credential.
#[derive(Clone, Copy, Debug, Default)]
pub struct BcryptCredentialsMatcher;

impl CredentialsMatcher for BcryptCredentialsMatcher {
    fn do_credentials_match(
        &self,
        token: &dyn AuthenticationToken,
        info: &dyn AuthenticationInfo,
    ) -> bool {
        let Some(submitted) = token
            .get_credentials()
            .and_then(|value| value.as_str().map(str::to_owned))
        else {
            return false;
        };
        let Some(stored_hash) = info.get_credentials().and_then(|value| value.as_str()) else {
            return false;
        };

        bcrypt::verify(submitted, stored_hash).unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use next_web_core::any::AnyValue;

    use super::BcryptCredentialsMatcher;
    use crate::core::{
        authc::{
            credential::credentials_matcher::CredentialsMatcher,
            simple_authentication_info::SimpleAuthenticationInfo,
            username_password_token::UsernamePasswordToken,
        },
        subject::simple_principal_collection::SimplePrincipalCollection,
    };

    #[test]
    fn bcrypt_hashes_match_and_plaintext_or_malformed_hashes_do_not() {
        // Cost four is BCrypt's test-only floor. Deployments should choose a
        // cost appropriate for their latency and hardware budget.
        let hash = bcrypt::hash("correct horse", 4).expect("hash is generated");
        let info = SimpleAuthenticationInfo::new(
            Arc::new(SimplePrincipalCollection::from_primary(
                AnyValue::String("alice".to_string()),
                "accountStore",
            )),
            Some(AnyValue::String(hash)),
        );
        let matcher = BcryptCredentialsMatcher;

        let token = |password: &str| {
            UsernamePasswordToken::new("alice".to_string(), password.to_string(), false, None)
        };

        assert!(matcher.do_credentials_match(&token("correct horse"), &info));
        assert!(!matcher.do_credentials_match(&token("wrong"), &info));

        let plaintext_info = SimpleAuthenticationInfo::new(
            Arc::new(SimplePrincipalCollection::from_primary(
                AnyValue::String("alice".to_string()),
                "accountStore",
            )),
            Some(AnyValue::String("correct horse".to_string())),
        );
        assert!(!matcher.do_credentials_match(&token("correct horse"), &plaintext_info));
    }
}
