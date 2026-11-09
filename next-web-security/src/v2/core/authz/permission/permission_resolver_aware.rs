//! The contract of a component that is told the permission resolver of its realm.

use crate::core::authz::permission::permission_resolver::PermissionResolver;

/// A component that parses the permission strings of its realm.
///
/// The realm sets the resolver before it returns the component, so the component
/// uses the grammar the realm was configured with rather than a default of its
/// own.
pub trait PermissionResolverAware {
    /// Sets the resolver the component parses permission strings with.
    ///
    /// # Arguments
    ///
    /// * `resolver` - The resolver of the realm.
    fn set_permission_resolver(&mut self, resolver: impl PermissionResolver + 'static);
}
