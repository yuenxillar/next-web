//! The contract of a component that is told the role permission resolver of its
//! realm.

use crate::core::authz::permission::role_permission_resolver::RolePermissionResolver;

/// A component that expands roles with the resolver of its realm.
///
/// The realm sets the resolver before it returns the component, so an
/// implementation looks roles up the way the realm was configured to.
pub trait RolePermissionResolverAware {
    /// Sets the resolver the component expands a role with.
    ///
    /// # Arguments
    ///
    /// * `rpr` - The resolver of the realm.
    fn set_role_permission_resolver(&mut self, rpr: impl RolePermissionResolver + 'static);
}
