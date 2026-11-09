//! The contract of the value a realm returns for an authenticated token.
//!
//! Shiro's `AuthenticationInfo`: the principals of the subject, the credentials
//! the token is compared against, and the salt they were hashed with.

use std::{any::Any, fmt::Display, sync::Arc};

use next_web_core::{DynClone, any::AnyValue};

use crate::core::subject::principal_collection::PrincipalCollection;

/// The identity a realm resolved for a token, with what the token is matched
/// against.
///
/// A realm returns it from its authentication, and a credentials matcher reads
/// it to compare the token with the stored credential. It is a trait object
/// because a realm answers with its own type, and it is cloneable so a caller can
/// keep a copy after the login returned.
pub trait AuthenticationInfo
where
    Self: Send + Sync,
    Self: Display + Any,
    Self: DynClone,
{
    /// Returns the principals of the subject, or `None` for an identity the
    /// realm cannot name.
    fn get_principals(&self) -> Option<&Arc<dyn PrincipalCollection>>;

    /// Returns the stored credentials the token is matched against, or `None`
    /// for an account that holds none.
    fn get_credentials(&self) -> Option<&AnyValue>;

    /// Returns the salt the stored credentials were hashed with, when they were.
    ///
    /// Apache Shiro models this as the `SaltedAuthenticationInfo` sub-interface;
    /// the port keeps it on the trait so a matcher can ask any info for its salt
    /// without knowing which realm produced it.
    fn get_credentials_salt(&self) -> Option<&[u8]> {
        None
    }
}

next_web_core::clone_trait_object!(AuthenticationInfo);
