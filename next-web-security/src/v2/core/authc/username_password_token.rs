//! The token of the everyday login form: a user name and a password.

use std::fmt::{Debug, Display};

use next_web_core::any::AnyValue;

use crate::core::authc::{
    authentication_token::AuthenticationToken,
    remember_me_authentication_token::RememberMeAuthenticationToken,
};

/// The token a login form submits: a user name, a password, and the wish to be
/// remembered.
///
/// Neither the [`Debug`] nor the [`Display`] output prints the password, so a
/// token that reaches a log does not leak a credential; the password stays
/// readable through [`AuthenticationToken::get_credentials`] for the matcher of
/// the realm.
#[derive(Clone)]
pub struct UsernamePasswordToken {
    username: String,
    password: String,
    remember_me: bool,
    host: Option<String>,
}

impl Debug for UsernamePasswordToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UsernamePasswordToken")
            .field("username", &self.username)
            .field("password", &"[REDACTED]")
            .field("remember_me", &self.remember_me)
            .field("host", &self.host)
            .finish()
    }
}

impl UsernamePasswordToken {
    /// Creates a token.
    ///
    /// # Arguments
    ///
    /// * `username` - The name the account is looked up by.
    /// * `password` - The credential the login is matched against.
    /// * `remember_me` - Whether the subject asked to be remembered.
    /// * `host` - The host the login came from, when the caller knows it.
    pub fn new(
        username: String,
        password: String,
        remember_me: bool,
        host: Option<String>,
    ) -> Self {
        Self {
            username,
            password,
            remember_me,
            host,
        }
    }
}

impl AuthenticationToken for UsernamePasswordToken {
    fn get_principal(&self) -> AnyValue {
        AnyValue::String(self.username.clone())
    }

    fn get_credentials(&self) -> Option<AnyValue> {
        Some(AnyValue::String(self.password.clone()))
    }
}

impl RememberMeAuthenticationToken for UsernamePasswordToken {
    fn is_remember_me(&self) -> bool {
        self.remember_me
    }
}

impl Display for UsernamePasswordToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "UsernamePasswordToken [username: {}, remember_me: {}, host: {}]",
            self.username,
            self.remember_me,
            self.host.as_deref().unwrap_or("")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::UsernamePasswordToken;
    use crate::core::authc::{
        authentication_token::AuthenticationToken,
        remember_me_authentication_token::RememberMeAuthenticationToken,
    };

    #[test]
    fn the_principal_is_the_user_name_and_the_credentials_the_password() {
        let token =
            UsernamePasswordToken::new("root".to_string(), "secret".to_string(), false, None);

        assert_eq!(token.get_principal().to_string(), "root");
        assert_eq!(
            token
                .get_credentials()
                .map(|credentials| credentials.to_string()),
            Some("secret".to_string())
        );
        assert!(!token.is_remember_me());
    }

    #[test]
    fn a_token_can_ask_to_be_remembered() {
        let token = UsernamePasswordToken::new(
            "root".to_string(),
            "secret".to_string(),
            true,
            Some("example.org".to_string()),
        );

        assert!(token.is_remember_me());
        assert_eq!(
            token.to_string(),
            "UsernamePasswordToken [username: root, remember_me: true, host: example.org]"
        );
        assert_eq!(token.get_principal().to_string(), "root");
    }

    #[test]
    fn debug_output_does_not_disclose_the_password() {
        let token = UsernamePasswordToken::new(
            "root".to_string(),
            "never-log-this-password".to_string(),
            false,
            None,
        );

        let debug = format!("{token:?}");

        assert!(debug.contains("root"));
        assert!(debug.contains("[REDACTED]"));
        assert!(!debug.contains("never-log-this-password"));
    }
}
