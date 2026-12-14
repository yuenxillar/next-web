//! The contract of a component that turns a permission string into a permission.

use crate::core::authz::permission::Permission;

/// Turns the permission string an application stores into a [`Permission`].
///
/// A realm keeps its grants as the strings an administrator wrote down, and the
/// resolver parses them when a check needs them, so the grammar of a realm is a
/// property of its resolver rather than of its store.
pub trait PermissionResolver: Send + Sync {
    /// Returns the permission of the given string.
    ///
    /// # Arguments
    ///
    /// * `permission` - The wildcard string, for example `printer:print`.
    ///
    /// # Panics
    ///
    /// The wildcard resolver of the port panics on a string that is empty or has
    /// a part with no value; another implementation may refuse other strings.
    fn resolve_permission(&self, permission: &str) -> Box<dyn Permission>;
}
