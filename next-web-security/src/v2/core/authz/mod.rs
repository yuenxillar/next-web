//! Shiro's authorization API: what a realm grants to a principal, the checks a
//! subject asks for, and the authorizer that puts the realms together.

/// The reasons a subject was not allowed to do what it asked for.
pub mod authorization_error;
/// The roles and the permissions a realm grants to a principal.
pub mod authorization_info;
/// The contract of the checks an authorizing realm answers.
pub mod authorizer;
/// The authorizer that asks every authorizing realm of the application.
pub mod modular_realm_authorizer;
/// The permissions themselves, the resolvers of a permission string, and the
/// wildcard grammar.
pub mod permission;
/// Shiro's in-memory authorization info.
pub mod simple_authorization_info;

pub use authorization_error::AuthorizationError;
pub use authorization_info::AuthorizationInfo;
pub use authorizer::Authorizer;
pub use modular_realm_authorizer::ModularRealmAuthorizer;
pub use simple_authorization_info::SimpleAuthorizationInfo;
