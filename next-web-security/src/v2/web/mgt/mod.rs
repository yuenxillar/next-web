//! The managers of the web layer: the security manager a web application
//! builds subjects through, the remember-me manager that keeps an identity in a
//! cookie, the factory that builds a web subject, and the evaluator that
//! decides whether a subject gets a session.

/// Shiro's `CookieRememberMeManager`: keeps a remembered identity in a cookie.
pub mod cookie_remember_me_manager;
/// Shiro's `DefaultWebSecurityManager`: the security manager of a web
/// application.
pub mod default_web_security_manager;
/// Shiro's `DefaultWebSessionStorageEvaluator`: decides whether the state of a
/// subject is saved into a session.
pub mod default_web_session_storage_evaluator;
/// Shiro's `DefaultWebSubjectFactory`: builds the subject of a web call.
pub mod default_web_subject_factory;
/// Shiro's `WebSecurityManager`: the security manager an HTTP application uses.
pub mod web_security_manager;
