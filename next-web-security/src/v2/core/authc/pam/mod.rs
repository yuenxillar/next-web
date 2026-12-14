//! Shiro's pluggable authenticator: the authenticator that asks several realms,
//! and the strategies that decide what their answers have to add up to.

/// The strategies a multi-realm configuration applies to the realms it asks.
pub mod authentication_strategy;
/// The authenticator that resolves a token against several realms.
pub mod modular_realm_authenticator;
