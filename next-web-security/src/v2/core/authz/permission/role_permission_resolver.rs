//! The contract of a component that expands a role into the permissions it
//! grants.

use crate::core::authz::permission::Permission;

/// Turns the name of a role into the permissions the role grants.
///
/// Shiro keeps it for a store that grants permissions to roles rather than to
/// accounts: a realm resolves the roles of a principal, and this resolver
/// expands each of them into the rights a check compares against.
pub trait RolePermissionResolver: Send + Sync {
    /// Returns the permissions the role grants.
    ///
    /// # Arguments
    ///
    /// * `role_string` - The name of the role.
    fn resolve_permissions_in_role(&self, role_string: &str) -> Vec<Box<dyn Permission>>;
}
