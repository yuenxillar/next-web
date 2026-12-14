//! The reasons a login can be refused, and what each of them tells a handler.

use std::{error::Error, fmt::Display};

/// Why a login did not happen.
///
/// Apache Shiro models these as a hierarchy of exceptions (`AuthenticationException`,
/// `IncorrectCredentialsException`, `LockedAccountException`,
/// `DisabledAccountException`, `ExpiredCredentialsException`,
/// `UnknownAccountException`, …); the port keeps the cases a handler needs to
/// tell apart in one enum, so a login can answer with the right message and the
/// right status without matching on a string.
///
/// A handler that only has to decide whether the login succeeded matches on
/// `Ok`; a handler that also has to answer the user differently — "your account
/// is locked, call support" rather than "wrong password" — matches on the
/// variant. The message of every variant is written for a log, not for a user:
/// an application phrases its own answer, and it should not tell a caller
/// whether an account exists unless its own policy allows that.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthenticationError {
    /// The submitted credentials are not the stored ones.
    InvalidCredentials,
    /// The credentials of the account are still right, but they have expired and
    /// the user has to choose new ones.
    ExpiredCredentials,
    /// The account is locked and cannot log in until an administrator unlocks it.
    AccountLocked,
    /// The account exists but is disabled.
    DisabledAccount,
    /// The account is locked because too many attempts failed.
    ExcessiveAttempts,
    /// Too many logins are in flight for the account, so this one was refused.
    ConcurrentAccess,
    /// A realm supports the token but holds no account for it.
    UnknownAccount,
    /// No realm supports the token at all: it is of a type none of them reads.
    Unknown,
    /// A part of the port that had to answer is not implemented.
    NotImplemented(String),
    /// A refusal with the reason the caller should see.
    Custom(String),
    /// The session store failed while completing a login.
    Session(String),
}

impl AuthenticationError {
    /// Creates a refusal with the given reason.
    ///
    /// # Arguments
    ///
    /// * `message` - The reason the login was refused.
    pub fn custom(message: impl ToString) -> Self {
        Self::Custom(message.to_string())
    }

    /// Returns whether the refusal is about the state of the account rather than
    /// about the credentials the caller submitted.
    ///
    /// A login form uses it to tell "the password is wrong" from "the account
    /// cannot log in at all", which a support desk needs and a password reset
    /// does not fix.
    pub fn is_account_state(&self) -> bool {
        matches!(
            self,
            Self::ExpiredCredentials
                | Self::AccountLocked
                | Self::DisabledAccount
                | Self::ExcessiveAttempts
                | Self::ConcurrentAccess
        )
    }

    /// Returns the reason of the refusal.
    pub fn message(&self) -> String {
        match self {
            Self::InvalidCredentials => {
                "The submitted credentials did not match the stored ones.".to_string()
            }
            Self::ExpiredCredentials => "The credentials of the account have expired.".to_string(),
            Self::AccountLocked => "The account is locked.".to_string(),
            Self::DisabledAccount => "The account is disabled.".to_string(),
            Self::ExcessiveAttempts => {
                "The account is locked after too many failed attempts.".to_string()
            }
            Self::ConcurrentAccess => "The account is used by too many logins at once.".to_string(),
            Self::UnknownAccount => "No account of any realm matches the token.".to_string(),
            Self::Unknown => "No realm knows the token that was submitted.".to_string(),
            Self::NotImplemented(message) | Self::Custom(message) | Self::Session(message) => {
                message.clone()
            }
        }
    }
}

impl Error for AuthenticationError {}

impl Display for AuthenticationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidCredentials => {
                write!(
                    f,
                    "The submitted credentials did not match the stored ones."
                )
            }
            Self::ExpiredCredentials => write!(f, "The credentials of the account have expired."),
            Self::AccountLocked => write!(f, "The account is locked."),
            Self::DisabledAccount => write!(f, "The account is disabled."),
            Self::ExcessiveAttempts => {
                write!(f, "The account is locked after too many failed attempts.")
            }
            Self::ConcurrentAccess => {
                write!(f, "The account is used by too many logins at once.")
            }
            Self::UnknownAccount => write!(f, "No account of any realm matches the token."),
            Self::Unknown => write!(f, "No realm knows the token that was submitted."),
            Self::NotImplemented(message) => write!(f, "Not implemented: {message}"),
            Self::Custom(message) => write!(f, "{message}"),
            Self::Session(message) => write!(f, "Session operation failed: {message}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::AuthenticationError;

    #[test]
    fn every_case_says_what_went_wrong() {
        assert_eq!(
            AuthenticationError::InvalidCredentials.to_string(),
            "The submitted credentials did not match the stored ones."
        );
        assert_eq!(
            AuthenticationError::AccountLocked.to_string(),
            "The account is locked."
        );
        assert_eq!(
            AuthenticationError::DisabledAccount.to_string(),
            "The account is disabled."
        );
        assert!(
            AuthenticationError::Unknown
                .to_string()
                .contains("No realm")
        );
        assert_eq!(
            AuthenticationError::NotImplemented("pam".to_string()).to_string(),
            "Not implemented: pam"
        );
        assert_eq!(AuthenticationError::custom("nope").to_string(), "nope");
        assert_eq!(AuthenticationError::custom("nope").message(), "nope");
    }

    #[test]
    fn the_refusals_of_an_account_are_told_from_a_wrong_password() {
        assert!(!AuthenticationError::InvalidCredentials.is_account_state());
        assert!(!AuthenticationError::UnknownAccount.is_account_state());
        assert!(AuthenticationError::AccountLocked.is_account_state());
        assert!(AuthenticationError::DisabledAccount.is_account_state());
        assert!(AuthenticationError::ExpiredCredentials.is_account_state());
        assert!(AuthenticationError::ExcessiveAttempts.is_account_state());
    }

    #[test]
    fn the_two_unknown_cases_are_different() {
        // `Unknown` is a token no realm reads; `UnknownAccount` is a token a
        // realm read and knows no account for.
        assert_ne!(
            AuthenticationError::Unknown,
            AuthenticationError::UnknownAccount
        );
        assert!(
            !AuthenticationError::Unknown
                .message()
                .contains("account of any realm")
        );
        assert!(
            AuthenticationError::UnknownAccount
                .message()
                .contains("account")
        );
    }
}

impl From<crate::core::session::SessionError> for AuthenticationError {
    fn from(error: crate::core::session::SessionError) -> Self {
        Self::Session(error.to_string())
    }
}
