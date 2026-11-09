//! Shiro's `NativeSessionManager`: the session operations that need no request.
//!
//! Apache Shiro splits the manager interface in two: `SessionManager` starts a
//! session for a request and hands the web layer what it needs to answer with a
//! cookie, and `NativeSessionManager` reads and changes a session by identifier
//! alone. This module also holds the hook trait a manager implements when a
//! session starts, stops, changes, or expires.

use std::{collections::HashSet, sync::Arc};

use next_web_core::{
    any::AnyValue,
    async_trait,
    http::{HttpRequest, HttpResponse},
};

use crate::core::session::{
    Session, SessionError, SessionId,
    mgt::{session_context::SessionContext, session_manager::SessionManager},
};

/// The session operations that take only an identifier.
///
/// A subject that holds a session identifier — it came in a cookie, a token, or a
/// call of its own — works through this trait, which never needs an
/// [`HttpRequest`] or an [`HttpResponse`]. The methods are synchronous: the
/// manager is expected to hold its sessions in memory, and an implementation that
/// has to go to a shared store for every read implements
/// [`SessionManager`] instead.
pub trait NativeSessionManager
where
    Self: Send + Sync,
    Self: SessionManager,
{
    /// Returns when the session was created, in milliseconds since the Unix
    /// epoch, or `0` when the manager holds no such session.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session.
    fn start_time_stamp(&self, session_id: &SessionId) -> i64;

    /// Returns when the session was last accessed, in milliseconds since the Unix
    /// epoch, or `0` when the manager holds no such session or recorded no access.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session.
    fn last_access_time(&self, session_id: &SessionId) -> i64;

    /// Returns whether the manager holds a session that can still be used.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session.
    fn is_valid(&self, session_id: &SessionId) -> bool;

    /// Returns `Ok(())` when the manager holds a session that can still be used.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session.
    ///
    /// # Errors
    ///
    /// Returns the error of the validation when the session stopped or expired.
    fn check_valid(&self, session_id: &SessionId) -> Result<(), SessionError>;

    /// Returns the idle timeout of the session in milliseconds. A negative value
    /// means the session never expires.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session.
    ///
    /// # Errors
    ///
    /// Returns the error of a session that can no longer be read.
    fn timeout(&self, session_id: &SessionId) -> Result<i64, SessionError>;

    /// Sets the idle timeout of the session. A negative value means the session
    /// never expires.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session.
    /// * `max_idle_time_in_millis` - The idle timeout in milliseconds.
    ///
    /// # Errors
    ///
    /// Returns the error of a session that can no longer be read or written.
    fn set_timeout(
        &mut self,
        session_id: &SessionId,
        max_idle_time_in_millis: i64,
    ) -> Result<(), SessionError>;

    /// Records the current time as the last access of the session.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session.
    ///
    /// # Errors
    ///
    /// Returns the error of a session that can no longer be read or written.
    fn touch(&self, session_id: &SessionId) -> Result<(), SessionError>;

    /// Returns the host the session was created for, when the manager recorded
    /// one.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session.
    fn host(&self, session_id: &SessionId) -> Option<&str>;

    /// Stops the session and removes it from the manager.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session.
    ///
    /// # Errors
    ///
    /// Returns the error of a session that cannot be stopped or removed.
    fn stop(&self, session_id: &SessionId) -> Result<(), SessionError>;

    /// Returns the names of the attributes of the session.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session.
    ///
    /// # Errors
    ///
    /// Returns the error of a session that can no longer be read.
    fn attribute_keys(&self, session_id: &SessionId) -> Result<HashSet<String>, SessionError>;

    /// Returns the attribute stored under the key.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session.
    /// * `key` - The name of the attribute.
    ///
    /// # Errors
    ///
    /// Returns the error of a session that can no longer be read, or that holds
    /// no such attribute.
    fn attribute(&self, session_id: &SessionId, key: &str) -> Result<AnyValue, SessionError>;

    /// Stores the attribute under the key.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session.
    /// * `key` - The name of the attribute.
    /// * `value` - The value to store.
    ///
    /// # Errors
    ///
    /// Returns the error of a session that can no longer be written.
    fn set_attribute(
        &self,
        session_id: &SessionId,
        key: &str,
        value: AnyValue,
    ) -> Result<(), SessionError>;

    /// Removes the attribute and returns the value it held.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session.
    /// * `key` - The name of the attribute.
    ///
    /// # Errors
    ///
    /// Returns the error of a session that can no longer be read or written, or
    /// that holds no such attribute.
    fn remove_attribute(&self, session_id: &SessionId, key: &str)
    -> Result<AnyValue, SessionError>;
}

/// The hooks a session manager runs around the changes it makes to a session.
///
/// Apache Shiro's `SessionManager` calls these from its own methods, so an
/// implementation can persist the change, notify a listener, or write to the
/// response without overriding the method that made the change. Every hook has a
/// default that does nothing, so an implementation overrides only the ones it
/// needs.
#[async_trait]
pub trait NativeSessionManagerExt
where
    Self: Send + Sync,
{
    /// Called after a session was created and stored.
    ///
    /// The default does nothing, which suits a manager whose session type needs no
    /// extra work at creation.
    ///
    /// # Arguments
    ///
    /// * `session` - The session that was created.
    /// * `ctx` - What the session was created with.
    /// * `req` - The request that asked for the session.
    /// * `resp` - The response of that request.
    #[allow(unused_variables)]
    async fn on_start(
        &self,
        session: &Arc<dyn Session>,
        ctx: &dyn SessionContext,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) {
    }

    /// Called before a session is removed from the store.
    ///
    /// This is the last chance to change the session or to answer the request
    /// with it, for example to record the stop time.
    ///
    /// # Arguments
    ///
    /// * `session` - The session that is being stopped.
    /// * `req` - The request that stopped the session.
    /// * `resp` - The response of that request.
    ///
    /// # Errors
    ///
    /// Returns the error of a step that fails; the caller then abandons the stop
    /// it was performing and leaves the session in the store.
    async fn on_stop(
        &self,
        session: &Arc<dyn Session>,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Result<(), SessionError>;

    /// Called after a session was stopped and removed.
    ///
    /// The default does nothing. It is the place to release what a subclass kept
    /// on the side, because the store no longer holds the session.
    ///
    /// # Arguments
    ///
    /// * `session` - The session that was stopped.
    ///
    /// # Errors
    ///
    /// Returns the error of a step that fails after the session is already gone.
    async fn after_stopped(&self, _session: &dyn Session) -> Result<(), SessionError> {
        Ok(())
    }

    /// Called after a session changed, to persist the change.
    ///
    /// The default does nothing, which suits a manager that shares the session
    /// value with its store instead of copying it.
    ///
    /// # Arguments
    ///
    /// * `session` - The session with the new state.
    ///
    /// # Errors
    ///
    /// Returns the error of a store that cannot write the change.
    async fn on_change(&self, _session: &Arc<dyn Session>) -> Result<(), SessionError> {
        Ok(())
    }
}
