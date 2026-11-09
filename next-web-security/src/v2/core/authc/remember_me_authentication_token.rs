//! The contract of a token that asks the subject to be remembered.

use crate::core::authc::authentication_token::AuthenticationToken;

/// A token that carries the wish of the subject to be remembered.
///
/// The flag is read by the remember-me manager after the login succeeded, when
/// it decides whether to issue a remember-me identity that outlives the session.
/// It never affects whether the login itself succeeds.
pub trait RememberMeAuthenticationToken
where
    Self: AuthenticationToken,
{
    /// Returns whether the subject asked to be remembered.
    fn is_remember_me(&self) -> bool;
}
