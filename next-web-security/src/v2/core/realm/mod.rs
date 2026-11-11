//! Shiro's `realm` package: the things that hold the accounts of an application
//! and answer what they know about them.
//!
//! [`Realm`] is the join between the security manager and the store — an
//! in-memory map, an ini document, a table. The realms here differ in where their
//! accounts come from, not in how a login is verified: the verification of a
//! credential is the same in all of them.

/// The realm that holds its accounts in memory, with the roles and the
/// permissions of each of them.
pub mod simple_account_realm;
use std::sync::Arc;

use next_web_core::async_trait;

use crate::core::{
    authc::{
        AuthenticationError, authentication_info::AuthenticationInfo,
        authentication_token::AuthenticationToken,
    },
    authz::{
        authorizer::Authorizer,
        permission::{
            permission_resolver::PermissionResolver,
            role_permission_resolver::RolePermissionResolver,
        },
    },
    subject::principal_collection::PrincipalCollection,
};

/// The realm of read-only accounts that is built from code.
pub mod authenticating_realm;
/// The realm that answers both the authentication and the authorization
/// questions.
pub mod authorizing_realm;
/// The realm that caches the account it read.
pub mod caching_realm;
/// The realm that reads its accounts from a Shiro ini document.
pub mod ini_realm;

/// The thing that holds the accounts of an application, and answers what it
/// knows about them.
///
/// A realm is the join between the security manager and the store the accounts
/// live in: an in-memory map, a table, a directory, a remote service. Shiro
/// splits the two questions it answers into `AuthenticatingRealm` and
/// `AuthorizingRealm`; the port keeps both on this trait, because a store that
/// knows an account usually knows its roles as well.
///
/// # Implementing it
///
/// * [`Realm::supports`] decides whether the realm is asked about a token. A
///   realm that answers `false` is skipped, so a configuration of several realms
///   only asks the ones that read the token's type.
/// * [`Realm::authenticate`] answers with the authentication of the account, or
///   with the reason it was refused. Overriding it rather than
///   [`Realm::authentication_info`] is what lets a login tell a wrong password
///   from a locked account; the default implementation answers with
///   `UnknownAccount` for an account that is not there, so a realm that only
///   reads accounts keeps working.
/// * [`Realm::as_authorizer`] returns the realm as an authorizer when it also
///   knows the roles and the permissions of an account.
#[async_trait]
pub trait Realm
where
    Self: Send + Sync,
{
    /// Returns the name of the realm, which is the name its principals are
    /// grouped under and the name a login names when it reports a refusal.
    fn name(&self) -> &str;

    /// Returns whether this realm reads the given token.
    ///
    /// # Arguments
    ///
    /// * `authentication_token` - What the user presented.
    fn supports(&self, authentication_token: &dyn AuthenticationToken) -> bool;

    /// Returns this realm as an authorizer, when it authorizes as well as it
    /// authenticates.
    fn as_authorizer(&self) -> Option<Arc<dyn Authorizer>> {
        None
    }

    /// Applies the permission resolver of the authorizer to this realm.
    ///
    /// A realm that parses permission strings keeps the resolver and answers the
    /// checks with it; the default does nothing, because a realm that keeps no
    /// resolver has nothing to apply.
    ///
    /// # Arguments
    ///
    /// * `resolver` - The resolver of permission strings.
    fn set_permission_resolver(&self, resolver: Arc<dyn PermissionResolver>) {
        let _ = resolver;
    }

    /// Applies the role permission resolver of the authorizer to this realm.
    ///
    /// A realm that expands the permissions of a role keeps the resolver; the
    /// default does nothing.
    ///
    /// # Arguments
    ///
    /// * `resolver` - The resolver of the permissions of a role.
    fn set_role_permission_resolver(&self, resolver: Arc<dyn RolePermissionResolver>) {
        let _ = resolver;
    }

    /// Returns the authentication of the account the token names, or `None` when
    /// the realm knows no such account and when the credentials do not match.
    ///
    /// The two cases are not told apart here, because a realm that can tell them
    /// apart overrides [`Realm::authenticate`] instead. A realm that returns an
    /// info without checking the credentials leaves the check to the
    /// authenticating realm above it, which is what Shiro does as well.
    ///
    /// # Arguments
    ///
    /// * `token` - What the user presented.
    async fn authentication_info(
        &self,
        token: &dyn AuthenticationToken,
    ) -> Option<Box<dyn AuthenticationInfo>>;

    /// Returns the authentication of the account the token names, or the reason
    /// the login was refused.
    ///
    /// The default implementation reports an account the realm does not hold as
    /// [`AuthenticationError::UnknownAccount`], which is the one case every
    /// realm can tell apart. A realm that knows why an account cannot log in —
    /// it is disabled, locked, its credentials expired — overrides this method
    /// and answers with the matching case.
    ///
    /// # Arguments
    ///
    /// * `token` - What the user presented.
    ///
    /// # Errors
    ///
    /// Returns the reason the login was refused.
    async fn authenticate(
        &self,
        token: &dyn AuthenticationToken,
    ) -> Result<Box<dyn AuthenticationInfo>, AuthenticationError> {
        self.authentication_info(token)
            .await
            .ok_or(AuthenticationError::UnknownAccount)
    }

    /// Returns whether the principals still name an account that may be used.
    ///
    /// The default answers `true`, so a custom realm keeps the behavior it had
    /// before this method existed. A realm that can tell a deleted, disabled or
    /// locked account from a live one overrides it; the security manager asks it
    /// again before it accepts a remembered identity.
    ///
    /// # Arguments
    ///
    /// * `principals` - The identity a remembered cookie carries.
    async fn is_principal_active(&self, principals: &dyn PrincipalCollection) -> bool {
        let _ = principals;
        true
    }
}

#[async_trait]
impl Realm for Arc<dyn Realm> {
    fn name(&self) -> &str {
        self.as_ref().name()
    }

    fn supports(&self, authentication_token: &dyn AuthenticationToken) -> bool {
        self.as_ref().supports(authentication_token)
    }

    fn as_authorizer(&self) -> Option<Arc<dyn Authorizer>> {
        self.as_ref().as_authorizer()
    }

    fn set_permission_resolver(&self, resolver: Arc<dyn PermissionResolver>) {
        self.as_ref().set_permission_resolver(resolver);
    }

    fn set_role_permission_resolver(&self, resolver: Arc<dyn RolePermissionResolver>) {
        self.as_ref().set_role_permission_resolver(resolver);
    }

    async fn authentication_info(
        &self,
        token: &dyn AuthenticationToken,
    ) -> Option<Box<dyn AuthenticationInfo>> {
        self.as_ref().authentication_info(token).await
    }

    async fn authenticate(
        &self,
        token: &dyn AuthenticationToken,
    ) -> Result<Box<dyn AuthenticationInfo>, AuthenticationError> {
        self.as_ref().authenticate(token).await
    }

    async fn is_principal_active(&self, principals: &dyn PrincipalCollection) -> bool {
        self.as_ref().is_principal_active(principals).await
    }
}
