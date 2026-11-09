//! Shiro's `SessionManager`: the interface an application starts and finds
//! sessions with.
//!
//! It is the smallest of the manager traits — start a session for a subject, or
//! look one up by identifier — and every other manager trait in this module adds
//! to it. A deployment swaps the implementation, not the interface, so the code
//! of an application is written against this trait.

use std::sync::Arc;

use next_web_core::{
    async_trait,
    http::{HttpRequest, HttpResponse},
};

use crate::core::{
    authz::authorization_error::AuthorizationError,
    session::{Session, SessionError, SessionId},
};

use super::session_context::SessionContext;

/// The interface that starts sessions and finds them again.
#[async_trait]
pub trait SessionManager
where
    Self: Send + Sync,
{
    /// Creates a session for the context, stores it, and returns a handle to it.
    ///
    /// The manager notifies its listeners and lets the request answer with the new
    /// identifier — a cookie, typically — so the client can present it on the next
    /// request. The handle reads the stored session on every call, which is what
    /// lets the same handle see a later change.
    ///
    /// # Arguments
    ///
    /// * `context` - What the session is created with: the host, and the values of
    ///   the request.
    /// * `req` - The request that asked for the session.
    /// * `resp` - The response that may carry the identifier to the client.
    ///
    /// # Errors
    ///
    /// Returns [`AuthorizationError::Session`] when the store cannot create the
    /// session; the web layer reports a failed start through that channel.
    async fn start(
        &self,
        context: &dyn SessionContext,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Result<Box<dyn Session>, AuthorizationError>;

    /// Returns the stored session with the given identifier.
    ///
    /// # Arguments
    ///
    /// * `id` - The identifier of the session.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NotFound`] when the store holds no such session,
    /// and the error of a session that stopped or expired.
    async fn get_session(&self, id: &SessionId) -> Result<Arc<dyn Session>, SessionError>;

    /// Creates a session for the given context.
    ///
    /// A subject that needs a session has no request at hand — it is the
    /// application that asks — so the manager creates the session from the
    /// context alone. A web manager that has to answer the request with a cookie
    /// reads the request in [`SessionManager::start`] instead.
    ///
    /// # Arguments
    ///
    /// * `context` - What the session is created with.
    ///
    /// # Errors
    ///
    /// Returns the error of a store that cannot create the session.
    async fn start_session(
        &self,
        context: &dyn SessionContext,
    ) -> Result<Arc<dyn Session>, SessionError>;
}
