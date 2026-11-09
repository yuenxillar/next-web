//! Shiro's `SessionFactory`: the interface that mints a session from a context.
//!
//! A manager asks a factory for a new session and then stores what it gets, so a
//! deployment that needs its own session type — one backed by a database row, or
//! one that carries extra fields — swaps the factory rather than the manager.

use std::sync::Arc;

use crate::core::session::{Session, mgt::session_context::SessionContext};

/// The interface that mints a session from a session context.
///
/// The factory only mints the value: it does not store it, validate it, or notify
/// a listener. Those are the manager's steps, and they run after the factory
/// returns.
pub trait SessionFactory
where
    Self: Send + Sync,
{
    /// Returns a new session for the given context.
    ///
    /// The session is not stored and not started: the manager that asked for it
    /// gives it an identifier and writes it to the store.
    ///
    /// # Arguments
    ///
    /// * `ctx` - What the session is created with: the host, and the values of
    ///   the request.
    fn create_session(&self, ctx: &dyn SessionContext) -> Arc<dyn Session>;
}
