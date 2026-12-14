//! Shiro's `SimpleSessionFactory`: the factory that mints [`SimpleSession`]
//! values.
//!
//! It is the factory a `DefaultSessionManager` starts with, and it is all a
//! single-node application needs: the session type it mints is the one the crate
//! ships.

use std::sync::Arc;

use crate::core::session::mgt::simple_session::SimpleSession;
use crate::core::session::{
    Session,
    mgt::{session_context::SessionContext, session_factory::SessionFactory},
};

/// A factory that mints an in-memory [`SimpleSession`].
///
/// The host of the context becomes the host of the session. A context with no host
/// still yields a session: the factory falls back to the default of
/// [`SimpleSession`], which records no host at all.
#[derive(Clone)]
pub struct SimpleSessionFactory;

impl SessionFactory for SimpleSessionFactory {
    fn create_session(&self, ctx: &dyn SessionContext) -> Arc<dyn Session> {
        Arc::new(
            ctx.get_host()
                .map(|host| SimpleSession::new(host))
                .unwrap_or_default(),
        )
    }
}

impl Default for SimpleSessionFactory {
    fn default() -> Self {
        Self {}
    }
}
