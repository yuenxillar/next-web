//! The contract of the component that resolves a token against the realms.

use std::sync::Arc;

use next_web_core::async_trait;

use super::{
    AuthenticationError, authentication_info::AuthenticationInfo,
    authentication_token::AuthenticationToken,
};

/// The part of a security manager that turns a token into an authentication.
///
/// A token carries what the user presented — a user name and a password, a
/// bearer token, a host name — and the authenticator resolves it against the
/// realms of the application. The realm's lookup is asynchronous because a realm
/// may talk to a directory, so the authenticator is asynchronous as well.
#[async_trait]
pub trait Authenticator
where
    Self: Send + Sync,
{
    /// Returns the authentication of the given token.
    ///
    /// # Arguments
    ///
    /// * `authentication_token` - What the user presented.
    ///
    /// # Errors
    ///
    /// Returns the [`AuthenticationError`] of the first realm that refused the
    /// token, or the error of a configuration without a matching realm.
    async fn authenticate(
        &self,
        authentication_token: &dyn AuthenticationToken,
    ) -> Result<Box<dyn AuthenticationInfo>, AuthenticationError>;
}

/// An authenticator shared through an [`Arc`].
///
/// The manager of this port is generic over its authenticator, so a configuration
/// that registers an `Arc<dyn Authenticator>` can use it as the concrete type of
/// the manager: the implementation forwards the one call of the trait to the
/// shared object.
#[async_trait]
impl<T> Authenticator for Arc<T>
where
    T: Authenticator + ?Sized,
{
    async fn authenticate(
        &self,
        authentication_token: &dyn AuthenticationToken,
    ) -> Result<Box<dyn AuthenticationInfo>, AuthenticationError> {
        self.as_ref().authenticate(authentication_token).await
    }
}
