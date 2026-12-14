//! The token of a bearer request: an opaque string that names and proves the
//! caller at once.

use next_web_core::any::AnyValue;

use crate::core::authc::{
    authentication_token::AuthenticationToken, host_authentication_token::HostAuthenticationToken,
};

/// A token that carries an opaque string instead of a user name and a password.
///
/// The string is both the principal and the credential, because a bearer token
/// is minted by a party that has already checked the caller: the realm only
/// looks it up. The `Display` output masks the middle of the string, so a token
/// that reaches a log does not expose a credential that stays valid until it
/// expires.
#[derive(Clone)]
pub struct BearerToken {
    token: String,
    host: Option<String>,
}

impl BearerToken {
    /// Creates a token from the string a request carried.
    ///
    /// # Arguments
    ///
    /// * `token` - The opaque string of the request.
    /// * `host` - The host the request came from, when the caller knows it.
    pub fn new(token: String, host: Option<String>) -> Self {
        Self { token, host }
    }

    /// Returns the opaque string of the token.
    pub fn get_token(&self) -> &str {
        &self.token
    }
}

impl AuthenticationToken for BearerToken {
    fn get_principal(&self) -> AnyValue {
        AnyValue::String(self.token.clone())
    }

    fn get_credentials(&self) -> Option<AnyValue> {
        Some(AnyValue::String(self.token.clone()))
    }
}

impl HostAuthenticationToken for BearerToken {
    fn get_host(&self) -> Option<&str> {
        self.host.as_deref()
    }
}

impl std::fmt::Display for BearerToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let visible_prefix = self.token.chars().take(4).collect::<String>();
        let visible_suffix = self
            .token
            .chars()
            .rev()
            .take(4)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<String>();
        let masked = if self.token.chars().count() <= 8 {
            "***".to_string()
        } else {
            format!("{visible_prefix}***{visible_suffix}")
        };
        write!(
            f,
            "BearerToken [token: {}, host: {}]",
            masked,
            self.host.as_deref().unwrap_or("")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::BearerToken;
    use crate::core::authc::{
        authentication_token::AuthenticationToken,
        host_authentication_token::HostAuthenticationToken,
    };

    #[test]
    fn the_token_is_both_the_principal_and_the_credential() {
        let token = BearerToken::new("a-bearer-token".to_string(), None);

        assert_eq!(token.get_token(), "a-bearer-token");
        assert_eq!(token.get_principal().to_string(), "a-bearer-token");
        assert_eq!(
            token
                .get_credentials()
                .map(|credentials| credentials.to_string()),
            Some("a-bearer-token".to_string())
        );
        assert_eq!(token.get_host(), None);
    }

    #[test]
    fn the_host_of_the_token_is_readable() {
        let token = BearerToken::new(
            "a-bearer-token".to_string(),
            Some("example.org".to_string()),
        );

        assert_eq!(token.get_host(), Some("example.org"));
    }
}
