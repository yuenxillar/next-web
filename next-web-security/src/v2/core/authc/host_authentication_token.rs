//! The contract of a token that names the host it was submitted from.

use crate::core::authc::authentication_token::AuthenticationToken;

/// A token that names the host the login came from.
///
/// A realm uses it for a policy that depends on where a request originated. The
/// host is optional because a token built inside the process — by a test or a
/// scheduled job — has none.
pub trait HostAuthenticationToken
where
    Self: Send + Sync,
    Self: AuthenticationToken,
{
    /// Returns the host the token was submitted from, when the caller knows it.
    fn get_host(&self) -> Option<&str>;
}
