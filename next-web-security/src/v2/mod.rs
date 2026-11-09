//! The Apache Shiro port of this crate: the security framework Shiro calls its
//! core, and the integration that adapts it to an HTTP request.
//!
//! The tree mirrors the package layout of Shiro 3.0.1, so a class of the Java
//! source has a module of the same name here.

/// The container-independent components of Shiro: authentication,
/// authorization, caching, cryptography, events, realms, sessions, subjects,
/// and the utilities they share.
pub mod core;
#[cfg(feature = "web")]
/// The components that read an HTTP request: the filters of a chain, the
/// cookies, and the subject a call is served as.
pub mod web;

/// Shiro-style v2 authorization attributes. These macros are enabled only by
/// the `v2` feature and remain separate from the Spring-style v1 macros.
pub use next_web_macros::{
    requires_authentication, requires_guest, requires_permissions, requires_roles, requires_user,
};
