//! Shiro's `WebSessionContext`: the marker of a session context a web session
//! manager accepts.

use crate::core::session::mgt::session_context::SessionContext;

/// The context of a session of a web call.
///
/// The trait adds nothing to [`SessionContext`]: it marks the contexts a web
/// session manager may be given, so a manager can name the type it works with
/// instead of accepting any context. [`DefaultWebSessionContext`] is the
/// implementation of the port.
///
/// [`DefaultWebSessionContext`]: super::default_web_session_context::DefaultWebSessionContext
pub trait WebSessionContext
where
    Self: Send + Sync,
    Self: SessionContext,
{
}
