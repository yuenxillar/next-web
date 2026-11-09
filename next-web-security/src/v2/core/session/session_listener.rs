//! The callbacks a session manager invokes when the life cycle of a session
//! changes.
//!
//! Apache Shiro's `SessionListener`: a listener is told that a session started,
//! stopped, or expired, so an application can keep a register of live sessions
//! without polling the store.

use crate::core::session::Session;

/// A receiver of the life cycle events of sessions.
///
/// A manager notifies its listeners after the event has happened, so a listener
/// may read the session but must not assume that the store still holds it: a
/// stopped or expired session is typically removed right after the notification.
pub trait SessionListener
where
    Self: Send + Sync,
{
    /// Called after a session was created and stored.
    ///
    /// # Arguments
    ///
    /// * `session` - The session that started.
    fn on_start(&self, session: &dyn Session);

    /// Called after a session was stopped.
    ///
    /// The session is wrapped so that a listener cannot change it, and the store
    /// may have dropped it already.
    ///
    /// # Arguments
    ///
    /// * `session` - The session that stopped.
    fn on_stop(&self, session: &dyn Session);

    /// Called after a session was found to be expired.
    ///
    /// The session is wrapped so that a listener cannot change it, and the store
    /// may have dropped it already.
    ///
    /// # Arguments
    ///
    /// * `session` - The session that expired.
    fn on_expiration(&self, session: &dyn Session);
}
