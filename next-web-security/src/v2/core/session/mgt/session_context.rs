//! Shiro's `SessionContext`: what a session is created from.
//!
//! A session factory is given a context rather than a request, so the same code
//! mints a session for a web request, for a message consumer, or for a test. The
//! context carries the client host, the identifier a manager may have minted, and
//! whatever values the caller wants the new session to start from.

use next_web_core::any::AnyValue;

use crate::core::session::SessionId;

/// The inputs a session is created from.
///
/// It is a write-side object: a manager fills it in and hands it to a factory,
/// which reads the host and the identifier back. The values it carries are
/// application data — the request that started the session — not session
/// attributes.
pub trait SessionContext
where
    Self: Send + Sync,
{
    /// Records the client host the session is created for.
    ///
    /// # Arguments
    ///
    /// * `host` - The client host, as an address or a name.
    fn set_host(&mut self, host: &str);

    /// Returns the client host, when one was recorded.
    fn get_host(&self) -> Option<&str>;

    /// Records the identifier of the session.
    ///
    /// A manager that mints the identifier itself sets it here before the session
    /// is created, so the factory and the manager agree on it.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session.
    fn set_session_id(&mut self, session_id: SessionId);

    /// Returns the identifier of the session, when one was recorded.
    fn get_session_id(&self) -> Option<&SessionId>;

    /// Merges the values into the context, replacing a value that has the same
    /// key.
    ///
    /// # Arguments
    ///
    /// * `values` - The key and value pairs to merge.
    fn put_all(&mut self, values: Vec<(String, AnyValue)>);
}
