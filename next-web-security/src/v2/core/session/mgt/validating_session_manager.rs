//! Shiro's validating session managers: the sweep, and the hooks a manager
//! implements so that a sweep can remove a session from its store.
//!
//! [`ValidatingSessionManager`] is the sweep itself, which a scheduler calls on an
//! interval. `ValidatingSessionManagerExt` is the other half: the store-specific
//! work the sweep needs — which sessions it may list, and what it does when one
//! expires or becomes invalid.

use std::sync::Arc;

use next_web_core::{
    async_trait,
    http::{HttpRequest, HttpResponse},
};

use crate::core::session::{Session, SessionError};

/// A session manager that can sweep its store for expired sessions.
///
/// Apache Shiro's `AbstractValidatingSessionManager` keeps a scheduler that calls
/// the sweep on an interval; the sweep itself is what a deployment runs when it
/// does not want to wait for a request to notice that a session expired.
#[async_trait]
pub trait ValidatingSessionManager
where
    Self: Send + Sync,
{
    /// Drops every session of the store that is no longer valid.
    async fn validate_sessions(&self) -> Result<(), SessionError>;
}

/// The store-specific hooks a sweep runs on the sessions it examines.
///
/// A scheduler only knows [`ValidatingSessionManager`], which can sweep but not
/// remove: the manager that owns the store implements this trait to say which
/// sessions exist and what to do with an expired or invalid one.
#[async_trait]
pub trait ValidatingSessionManagerExt
where
    Self: Send + Sync,
{
    // async fn do_create_session(
    //     &self,
    //     ctx: &dyn SessionContext,
    // ) -> Result<Arc<dyn Session>, AuthorizationError>;

    // async fn after_expired(&self, session: &dyn Session);

    /// Called when the sweep finds a session that expired.
    ///
    /// The manager records the expiry in its store, and a manager that has
    /// listeners tells them, so a deployment learns about a timeout even when the
    /// client never comes back.
    ///
    /// # Arguments
    ///
    /// * `session` - The session that expired.
    /// * `error` - The validation error, which says how the expiry was noticed.
    /// * `req` - The request the sweep runs in; the sweep is usually not part of
    ///   one, so an implementation must not require a session cookie from it.
    /// * `resp` - The response the sweep runs with.
    ///
    /// # Errors
    ///
    /// Returns the error of a store that cannot record or remove the session.
    async fn on_expiration(
        &self,
        session: &Arc<dyn Session>,
        error: SessionError,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Result<(), SessionError>;

    /// Called when the sweep finds a session that is invalid but has not expired.
    ///
    /// The default does nothing. It is the place to run a logout-like clean-up for
    /// a session that was stopped in another process, which this process never saw
    /// stop.
    ///
    /// # Arguments
    ///
    /// * `_session` - The session that is invalid.
    /// * `_ise` - The validation error, which says why the session is unusable.
    /// * `_req` - The request the sweep runs in.
    /// * `_resp` - The response the sweep runs with.
    ///
    /// # Errors
    ///
    /// Returns the error of a clean-up that fails.
    async fn on_invalidation(
        &self,
        _session: &dyn Session,
        _ise: SessionError,
        _req: &mut dyn HttpRequest,
        _resp: &mut dyn HttpResponse,
    ) -> Result<(), SessionError> {
        Ok(())
    }

    /// Returns every session the store currently holds.
    ///
    /// The sweep validates each one and drops the ones that are no longer usable.
    /// A store that keeps stopped sessions for auditing returns them too; the
    /// validation is what decides their fate.
    ///
    /// # Errors
    ///
    /// Returns the error of a store that cannot list its sessions.
    async fn get_active_sessions(&self) -> Result<Vec<Arc<dyn Session>>, SessionError>;
}
