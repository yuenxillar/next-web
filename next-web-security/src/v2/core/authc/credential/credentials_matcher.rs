//! The contract of a component that decides whether a token's credentials are
//! the ones an account stored.

use crate::core::authc::{
    authentication_info::AuthenticationInfo, authentication_token::AuthenticationToken,
};

/// Decides whether the credentials a token carries are the ones an account
/// stored.
///
/// A realm looks the account up and hands both sides here, so a matcher never
/// touches a store. The comparison happens after the realm found the account,
/// which is why a matcher cannot tell a caller whether an account exists.
pub trait CredentialsMatcher: Send + Sync {
    /// Returns whether the credentials of the token are the stored ones.
    ///
    /// # Arguments
    ///
    /// * `token` - The token of the login, whose credentials were submitted.
    /// * `info` - The authentication info of the account, whose credentials were
    ///   stored.
    fn do_credentials_match(
        &self,
        token: &dyn AuthenticationToken,
        info: &dyn AuthenticationInfo,
    ) -> bool;
}
