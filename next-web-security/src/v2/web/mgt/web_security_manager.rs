//! Shiro's `WebSecurityManager`: the security manager an HTTP application uses.

use crate::core::mgt::security_manager::SecurityManager;

/// The security manager of a web application.
///
/// The trait adds the questions only an HTTP application can answer to the core
/// [`SecurityManager`], which keeps every operation — login, logout, subject
/// creation, authorization and sessions — and takes the request and the response
/// of the call as arguments.
pub trait WebSecurityManager
where
    Self: SecurityManager,
{
    /// Returns whether sessions live in the HTTP session of the application.
    ///
    /// The web manager of the port, `DefaultWebSecurityManager`, answers `true`.
    /// Sessions are kept behind its session manager and its cookie in either
    /// case, so the answer records the mode rather than changing what the
    /// manager does.
    fn is_http_session_mode(&self) -> bool;
}
