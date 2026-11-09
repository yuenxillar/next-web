//! The web session manager and the context a web session is started from.

/// Shiro's `DefaultWebSessionContext`: the context of a session of a web call.
pub mod default_web_session_context;
/// Shiro's `DefaultWebSessionManager`: names a session with a cookie.
pub mod default_web_session_manager;
/// Shiro's `WebSessionContext`: the context a web session manager accepts.
pub mod web_session_context;
