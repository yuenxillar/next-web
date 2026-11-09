//! The components of Shiro that do not depend on a container: the security
//! manager, the realms it reads identities from, and the services it delegates
//! to.

/// Authentication: the tokens, the authenticator, and the credential matchers.
pub mod authc;
/// Authorization: the authorizer, the permissions, and the wildcard grammar.
pub mod authz;
/// The caches of the security components.
pub mod cache;
/// The configuration hooks of the web security stack.
pub mod configure;
/// Encryption, decryption, and the hashes of Shiro.
pub mod crypto;
/// The publish/subscribe bus of the framework.
pub mod event;
/// The security managers and the components they coordinate.
pub mod mgt;
/// The realms an identity and its grants are read from.
pub mod realm;
/// The sessions of an application.
pub mod session;
/// The subject a call is served as.
pub mod subject;
/// The utilities the rest of the tree is built on.
pub mod util;
