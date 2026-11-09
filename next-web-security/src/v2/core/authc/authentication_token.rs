//! The contract of what a subject presents when it logs in.
//!
//! Shiro's `AuthenticationToken`: a principal that names the subject and the
//! credentials that prove it, handed to every realm that supports it.

use std::{any::Any, fmt::Display};

use next_web_core::{DynClone, any::AnyValue};

/// What a subject presents to a realm when it logs in.
///
/// A realm reads the principal to find the account and the credentials to prove
/// it. The token is asked whether a realm supports it before it is handed over,
/// so a configuration of several realms only consults the ones that read its
/// kind.
pub trait AuthenticationToken
where
    Self: Send + Sync,
    Self: Any + Display + DynClone,
{
    /// Returns the value the subject is known by, such as a user name.
    fn get_principal(&self) -> AnyValue;

    /// Returns what proves the principal, such as a password or a bearer token,
    /// or `None` for a token that carries no credential.
    fn get_credentials(&self) -> Option<AnyValue>;
}

next_web_core::clone_trait_object!(AuthenticationToken);
