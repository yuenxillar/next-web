//! The roles and the permissions a realm grants to a principal.

use next_web_core::DynClone;

use crate::core::authz::permission::Permission;

/// What a realm grants to one principal: its roles, and its permissions.
///
/// The permissions are held in the two forms Shiro distinguishes. A *string*
/// permission is the wildcard text an application writes down — `printer:print`
/// — and it is resolved by the permission resolver of the realm. An *object*
/// permission is a value that already implements [`Permission`], which an
/// application uses when its rights do not fit the wildcard grammar. A realm
/// that returns the same rights in both forms makes every check resolve them
/// twice, so an implementation returns each permission in one form only.
pub trait AuthorizationInfo
where
    Self: Send + Sync,
    Self: DynClone,
{
    /// Returns the names of the roles of the principal.
    fn get_roles(&self) -> Vec<String>;

    /// Returns the wildcard strings of the permissions of the principal.
    fn get_permissions(&self) -> Vec<String>;

    /// Returns the permissions of the principal that are already
    /// [`Permission`] values, rather than strings the realm still has to
    /// resolve.
    ///
    /// The default implementation holds no such permission, which is what a
    /// realm that keeps its grants as strings needs.
    fn get_dyn_permissions(&self) -> Vec<Box<dyn Permission>> {
        Vec::new()
    }
}

next_web_core::clone_trait_object!(AuthorizationInfo);
