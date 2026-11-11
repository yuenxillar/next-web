//! The error a refused check returns, and the two cases an application answers
//! differently.

use std::{error::Error, fmt::Display};

use crate::core::session::SessionError;

/// The reason a subject was not allowed to do what it asked for.
///
/// Shiro separates the two cases an application answers differently: the subject
/// is not authenticated at all, or it is authenticated but not allowed.
#[derive(Debug, PartialEq, Eq)]
pub enum AuthorizationError {
    /// The subject is not authenticated, so it cannot be authorized.
    Unauthorized(String),
    /// The subject is authenticated but does not hold the right it asked for.
    Forbidden(String),
    /// The authorization component is not configured to answer at all.
    Configuration(String),
    /// A session store or session lifecycle operation failed.
    Session(SessionError),
}

impl AuthorizationError {
    /// Creates the error of a subject that is not authenticated.
    ///
    /// # Arguments
    ///
    /// * `message` - What the subject was not allowed to do.
    pub fn unauthorized(message: impl ToString) -> Self {
        Self::Unauthorized(message.to_string())
    }

    /// Creates the error of a subject that lacks the right it asked for.
    ///
    /// # Arguments
    ///
    /// * `message` - What the subject was not allowed to do.
    pub fn forbidden(message: impl ToString) -> Self {
        Self::Forbidden(message.to_string())
    }

    /// Creates the error of an authorization component that has no realms.
    ///
    /// # Arguments
    ///
    /// * `message` - What is missing from the configuration.
    pub fn configuration(message: impl ToString) -> Self {
        Self::Configuration(message.to_string())
    }

    /// Returns the message of the error.
    pub fn message(&self) -> &str {
        match self {
            Self::Unauthorized(message)
            | Self::Forbidden(message)
            | Self::Configuration(message) => message,
            Self::Session(error) => error.message(),
        }
    }
}

impl Error for AuthorizationError {}

impl Display for AuthorizationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AuthorizationError::Unauthorized(message) => {
                write!(f, "The subject is not authenticated: {message}")
            }
            AuthorizationError::Forbidden(message) => {
                write!(f, "The subject is not permitted: {message}")
            }
            AuthorizationError::Configuration(message) => {
                write!(f, "The authorization configuration is invalid: {message}")
            }
            AuthorizationError::Session(error) => write!(f, "Session operation failed: {error}"),
        }
    }
}

impl From<SessionError> for AuthorizationError {
    fn from(error: SessionError) -> Self {
        Self::Session(error)
    }
}

#[cfg(test)]
mod tests {
    use super::AuthorizationError;

    #[test]
    fn the_two_cases_display_differently() {
        let unauthorized = AuthorizationError::unauthorized("the session expired");
        let forbidden = AuthorizationError::forbidden("printer:print");

        assert_eq!(
            unauthorized.to_string(),
            "The subject is not authenticated: the session expired"
        );
        assert_eq!(
            forbidden.to_string(),
            "The subject is not permitted: printer:print"
        );
        assert_eq!(forbidden.message(), "printer:print");
        assert_ne!(unauthorized, forbidden);

        let configuration = AuthorizationError::configuration("no realms");
        assert_eq!(configuration.message(), "no realms");
        assert_eq!(
            configuration.to_string(),
            "The authorization configuration is invalid: no realms"
        );
    }
}
