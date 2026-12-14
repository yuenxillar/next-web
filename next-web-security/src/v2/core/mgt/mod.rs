//! Shiro's `mgt` package: the manager a subject talks to, and the chain it is
//! built from.
//!
//! Apache Shiro nests one manager per concern, and the port keeps the nesting:
//! [`DefaultSecurityManager`] over [`SessionsSecurityManager`] over
//! [`AuthorizingSecurityManager`] over `AuthenticatingSecurityManager` over
//! [`RealmSecurityManager`]. Each layer adds one answer — create a subject, open
//! a session, decide a permission, verify credentials, hold a realm — and
//! forwards the rest outwards.
//!
//! [`DefaultSecurityManager`]: default_security_manager::DefaultSecurityManager
//! [`SessionsSecurityManager`]: sessions_security_manager::SessionsSecurityManager
//! [`AuthorizingSecurityManager`]: authorizing_security_manager::AuthorizingSecurityManager
//! [`RealmSecurityManager`]: realm_security_manager::RealmSecurityManager

/// The manager that authenticates by delegating to an authenticator.
pub mod authenticating_security_manager;
/// The manager that adds the authorization questions above the authenticating
/// manager.
pub mod authorizing_security_manager;
/// The base manager that holds the cache manager and the event bus.
pub mod caching_security_manager;
/// Shiro's `DefaultRememberMeManager`: encrypts a remembered identity with AES.
pub mod default_remember_me_manager;
/// Shiro's `DefaultSecurityManager`: the manager an application builds a subject
/// from.
pub mod default_security_manager;
/// The evaluator that decides whether the state of a subject is written to its
/// session, for an application without the web integration.
pub mod default_session_storage_evaluator;
/// Shiro's `DefaultSubjectDAO`: writes the state of a subject into its session.
pub mod default_subject_dao;
/// The factory that builds the subject of an application without the web
/// integration.
pub mod default_subject_factory;
/// The manager that holds the realms of the application.
pub mod realm_security_manager;
/// The trait of the manager that remembers the identity of a subject between
/// calls.
pub mod remember_me_manager;
/// Shiro's `SecurityManager`: login, logout and the creation of a subject.
pub mod security_manager;
/// The trait that decides whether the state of a subject is stored in a session.
pub mod session_storage_evaluator;
/// The manager that opens the session of a subject, above the authorizing
/// manager.
pub mod sessions_security_manager;
/// The trait that stores the state of a subject where it outlives the call.
pub mod subject_dao;
/// The trait that builds a subject from the context of a call.
pub mod subject_factory;
