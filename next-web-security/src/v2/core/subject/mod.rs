/// The principals of a subject, grouped by the realm that read them.
pub mod principal_collection;
/// The principals of a subject in memory.
pub mod simple_principal_collection;
/// What a subject is built from: its identity, its session and its manager.
pub mod subject_context;
/// The subject bound to the current task.
pub mod subject_context_holder;
/// The subject every application of the port talks to, and the state of it.
pub mod support;

use std::{any::Any, sync::Arc};

#[cfg(feature = "web")]
use next_web_core::http::{HttpRequest, HttpResponse};
use next_web_core::{
    DynClone,
    any::AnyValue,
    async_trait,
    error::{BoxError, IllegalStateError},
};
use principal_collection::PrincipalCollection;

use super::{
    authc::{AuthenticationError, authentication_token::AuthenticationToken},
    authz::authorization_error::AuthorizationError,
    session::Session,
};

/// The identity of the caller, and what it may do.
///
/// A `Subject` is the only part of the security layer an application talks to.
/// It answers three questions — who is this, what may it do, and what is the
/// state of the call — and it holds the session of the identity. Everything
/// else (the manager, the realms, the caches) is behind it.
///
/// Shiro's `Subject` is a synchronous interface; this one is `async` because the
/// store behind a realm is usually a database or a network service, and blocking
/// a runtime thread on it is not something a framework should decide for its
/// application.
///
/// # Life cycle
///
/// A subject starts anonymous: it has no principal, it is neither authenticated
/// nor remembered, and it may hold no session. [`Subject::login`] authenticates
/// a token and hands the identity to the manager, which opens the session and
/// writes the state into it. [`Subject::logout`] reverses that. A subject of a
/// later call is built by the manager from the session the caller presented, so
/// the identity survives across requests without the application holding it.
///
/// # The three states of an identity
///
/// * *anonymous* — no principal at all;
/// * *remembered* — a principal from a remember-me cookie, which is enough to
///   fill in a name but not to act as the user;
/// * *authenticated* — a principal whose credentials were checked in this
///   session, which is what an application requires before it changes anything.
///
/// [`Subject::check_authenticated`], [`Subject::check_user`] and
/// [`Subject::check_guest`] are the three checks Shiro's `@RequiresAuthentication`,
/// `@RequiresUser` and `@RequiresGuest` attributes perform.
#[async_trait]
pub trait Subject: Send + Sync
where
    Self: DynClone,
    Self: Any,
{
    /// Returns the primary principal of the identity, when it has one.
    async fn get_principal(&self) -> Option<&AnyValue>;

    /// Returns the principals of the identity, grouped by the realm that read
    /// them.
    async fn get_principals(&self) -> Option<&Arc<dyn PrincipalCollection>>;

    /// Returns whether the credentials of the identity were checked in this
    /// session.
    ///
    /// A remembered identity is not authenticated: its cookie proves that a
    /// login happened once, not that the person at the keyboard is the one who
    /// logged in.
    async fn is_authenticated(&self) -> bool;

    /// Returns whether the identity comes from a remember-me cookie.
    async fn is_remembered(&self) -> bool;

    /// Returns whether the identity is neither authenticated nor remembered:
    /// nobody has presented anything.
    async fn is_guest(&self) -> bool {
        self.get_principal().await.is_none()
    }

    /// Refuses unless the credentials of the identity were checked in this
    /// session.
    ///
    /// # Errors
    ///
    /// Returns [`AuthorizationError::Unauthorized`] when the identity is not
    /// authenticated.
    async fn check_authenticated(&self) -> Result<(), AuthorizationError> {
        if self.is_authenticated().await {
            Ok(())
        } else {
            Err(AuthorizationError::Unauthorized(
                "The subject is not authenticated.".to_string(),
            ))
        }
    }

    /// Refuses unless the call has an identity, authenticated or remembered.
    ///
    /// # Errors
    ///
    /// Returns [`AuthorizationError::Unauthorized`] when the call is anonymous.
    async fn check_user(&self) -> Result<(), AuthorizationError> {
        if self.is_authenticated().await || self.is_remembered().await {
            Ok(())
        } else {
            Err(AuthorizationError::Unauthorized(
                "The subject is not a known user.".to_string(),
            ))
        }
    }

    /// Refuses unless the call is anonymous.
    ///
    /// It is the check of a login page: a call that already has an identity is
    /// sent on rather than asked to log in again.
    ///
    /// # Errors
    ///
    /// Returns [`AuthorizationError::Unauthorized`] when the call has an
    /// identity.
    async fn check_guest(&self) -> Result<(), AuthorizationError> {
        if self.is_guest().await {
            Ok(())
        } else {
            Err(AuthorizationError::Unauthorized(
                "The subject is already known.".to_string(),
            ))
        }
    }

    /// Returns whether the identity holds the permission.
    ///
    /// # Arguments
    ///
    /// * `permission` - The wildcard string of the permission, for example
    ///   `printer:print`.
    async fn is_permitted(&self, permission: &str) -> bool;

    /// Returns whether the identity holds every listed permission.
    ///
    /// # Arguments
    ///
    /// * `permissions` - The wildcard strings of the permissions.
    async fn is_permitted_all(&self, permissions: &[&str]) -> bool;

    /// Returns whether the identity holds at least one of the listed
    /// permissions.
    ///
    /// It is the `logical = "or"` form of [`Subject::is_permitted_all`]: the
    /// permissions are checked in the order they are given, and the first one
    /// that is held ends the walk.
    ///
    /// # Arguments
    ///
    /// * `permissions` - The wildcard strings of the permissions; an empty list
    ///   holds none of them.
    async fn is_permitted_any(&self, permissions: &[&str]) -> bool {
        for permission in permissions {
            if self.is_permitted(permission).await {
                return true;
            }
        }

        false
    }

    /// Refuses unless the identity holds the permission.
    ///
    /// # Arguments
    ///
    /// * `permission` - The wildcard string of the permission.
    ///
    /// # Errors
    ///
    /// Returns [`AuthorizationError`] when the identity does not hold it.
    async fn check_permission(&self, permission: &str) -> Result<(), AuthorizationError>;

    /// Refuses unless the identity holds every listed permission.
    ///
    /// # Arguments
    ///
    /// * `permissions` - The wildcard strings of the permissions.
    ///
    /// # Errors
    ///
    /// Returns [`AuthorizationError`] when one of them is missing.
    async fn check_permissions(&self, permissions: &[&str]) -> Result<(), AuthorizationError>;

    /// Refuses unless the identity holds at least one of the listed
    /// permissions.
    ///
    /// It is the check of Shiro's `@RequiresPermissions(logical = OR)`
    /// attribute. An empty list is refused: it names nothing the identity could
    /// hold, so accepting it would turn a mistake of the caller into a check
    /// that never fails.
    ///
    /// # Arguments
    ///
    /// * `permissions` - The wildcard strings of the permissions.
    ///
    /// # Errors
    ///
    /// Returns [`AuthorizationError::Forbidden`] naming every permission that
    /// was asked for when the identity holds none of them, and
    /// [`AuthorizationError::Unauthorized`] when the call has no identity at
    /// all.
    async fn check_any_permissions(&self, permissions: &[&str]) -> Result<(), AuthorizationError> {
        if permissions.is_empty() {
            return Err(AuthorizationError::forbidden(
                "at least one permission is required, and none was given",
            ));
        }

        if self.is_permitted_any(permissions).await {
            Ok(())
        } else {
            Err(AuthorizationError::forbidden(format!(
                "none of the permissions {} is granted",
                permissions.join(", ")
            )))
        }
    }

    /// Returns whether the identity holds the role.
    ///
    /// # Arguments
    ///
    /// * `role` - The name of the role.
    async fn has_role(&self, role: &str) -> bool;

    /// Returns whether the identity holds every listed role.
    ///
    /// # Arguments
    ///
    /// * `roles` - The names of the roles.
    async fn has_all_roles(&self, roles: &[&str]) -> bool;

    /// Returns whether the identity holds at least one of the listed roles.
    ///
    /// It is the `logical = "or"` form of [`Subject::has_all_roles`]: the roles
    /// are checked in the order they are given, and the first one that is held
    /// ends the walk.
    ///
    /// # Arguments
    ///
    /// * `roles` - The names of the roles; an empty list holds none of them.
    async fn has_any_roles(&self, roles: &[&str]) -> bool {
        for role in roles {
            if self.has_role(role).await {
                return true;
            }
        }

        false
    }

    /// Refuses unless the identity holds the role.
    ///
    /// # Arguments
    ///
    /// * `role` - The name of the role.
    ///
    /// # Errors
    ///
    /// Returns [`AuthorizationError`] when the identity does not hold it.
    async fn check_role(&self, role: &str) -> Result<(), AuthorizationError>;

    /// Refuses unless the identity holds every listed role.
    ///
    /// # Arguments
    ///
    /// * `roles` - The names of the roles.
    ///
    /// # Errors
    ///
    /// Returns [`AuthorizationError`] when one of them is missing.
    async fn check_roles(&self, roles: &[&str]) -> Result<(), AuthorizationError>;

    /// Refuses unless the identity holds at least one of the listed roles.
    ///
    /// It is the check of Shiro's `@RequiresRoles(logical = OR)` attribute. An
    /// empty list is refused, so a mistake of the caller cannot turn the check
    /// into one that never fails.
    ///
    /// # Arguments
    ///
    /// * `roles` - The names of the roles.
    ///
    /// # Errors
    ///
    /// Returns [`AuthorizationError::Forbidden`] naming every role that was
    /// asked for when the identity holds none of them, and
    /// [`AuthorizationError::Unauthorized`] when the call has no identity at
    /// all.
    async fn check_any_roles(&self, roles: &[&str]) -> Result<(), AuthorizationError> {
        if roles.is_empty() {
            return Err(AuthorizationError::forbidden(
                "at least one role is required, and none was given",
            ));
        }

        if self.has_any_roles(roles).await {
            Ok(())
        } else {
            Err(AuthorizationError::forbidden(format!(
                "none of the roles {} is granted",
                roles.join(", ")
            )))
        }
    }

    /// Returns the session of the identity, without opening one.
    fn get_session(&self) -> Option<&Arc<dyn Session>>;

    /// Returns the session of the identity, opening one when asked to.
    ///
    /// # Arguments
    ///
    /// * `create` - Whether a session may be opened when the identity has none.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when the store cannot read or write the session.
    async fn get_session_or_create(
        &mut self,
        create: bool,
    ) -> Result<Option<Arc<dyn Session>>, super::session::SessionError>;

    /// Authenticates the token and takes the identity it names.
    ///
    /// # Arguments
    ///
    /// * `token` - What the user presented.
    /// * `req` - The request of the call, when the build has a web layer.
    /// * `resp` - The response of the call, when the build has a web layer.
    ///
    /// # Errors
    ///
    /// Returns [`AuthenticationError`] when the token is refused.
    async fn login(
        &mut self,
        token: &dyn AuthenticationToken,
        #[cfg(feature = "web")] req: &mut dyn HttpRequest,
        #[cfg(feature = "web")] resp: &mut dyn HttpResponse,
    ) -> Result<(), AuthenticationError>;

    /// Drops the identity, its session and its remember-me cookie.
    ///
    /// # Arguments
    ///
    /// * `req` - The request of the call, when the build has a web layer.
    /// * `resp` - The response of the call, when the build has a web layer.
    ///
    /// # Errors
    ///
    /// Returns the error of the logout when the session store or the event bus
    /// fails.
    async fn logout(
        &mut self,
        #[cfg(feature = "web")] req: &mut dyn HttpRequest,
        #[cfg(feature = "web")] resp: &mut dyn HttpResponse,
    ) -> Result<(), BoxError>;

    /// Continues the call as another identity, keeping the original one.
    ///
    /// # Arguments
    ///
    /// * `principals` - The identity to act as.
    ///
    /// # Errors
    ///
    /// Returns [`IllegalStateError`] when the subject is already running as
    /// another identity, or when it holds no identity of its own to return to.
    async fn run_as(
        &mut self,
        principals: &Arc<dyn PrincipalCollection>,
    ) -> Result<(), IllegalStateError>;

    /// Returns whether the subject acts as another identity than its own.
    async fn is_run_as(&self) -> bool;

    /// Returns the identity the subject acts as, when it is running as another
    /// one.
    async fn get_previous_principals(&self) -> Option<Arc<dyn PrincipalCollection>>;

    /// Stops acting as another identity and returns to the original one.
    async fn release_run_as(&mut self) -> Option<&dyn PrincipalCollection>;
}

next_web_core::clone_trait_object!(Subject);
