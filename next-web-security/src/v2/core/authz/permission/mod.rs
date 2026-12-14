//! The permissions of the realm, the resolvers of a permission string and the
//! grammar a permission implies another one with.

use std::{any::Any, fmt::Display, hash::Hash, hash::Hasher};

use next_web_core::DynClone;

/// Shiro's `AllPermission`, the right to do everything.
pub mod all_permission;
/// Turns a permission string into a permission.
pub mod permission_resolver;
/// The contract of a value that is told the resolver of its realm.
pub mod permission_resolver_aware;
/// Resolves the permissions an application grants to a role.
pub mod role_permission_resolver;
/// The contract of a value that is told the resolver of its role.
pub mod role_permission_resolver_aware;
/// The wildcard grammar of Shiro permissions and its implication rules.
pub mod wildcard_permission;
/// The resolver that reads the wildcard grammar.
pub mod wildcard_permission_resolver;

pub use all_permission::AllPermission;
pub use wildcard_permission::WildcardPermission;
pub use wildcard_permission_resolver::WildcardPermissionResolver;

/// A right an application protects, and what it implies.
///
/// Shiro expresses a permission as a wildcard string and lets a permission
/// imply another one: `printer:*` implies `printer:print`, and `printer` implies
/// every permission of the printer domain.
///
/// # Implementing it
///
/// [`Permission::as_any`] lets an implementation of [`Permission::implies`]
/// read the parsed form of the other side instead of parsing its identifier
/// again. A permission that does not override it is compared through
/// [`Permission::identifier`], which stays correct but allocates.
pub trait Permission
where
    Self: Send + Sync,
    Self: Display,
    Self: DynClone,
{
    /// Returns whether this permission implies the given one.
    ///
    /// # Arguments
    ///
    /// * `p` - The permission a caller asks for.
    fn implies(&self, p: &dyn Permission) -> bool;

    /// Returns the string this permission was built from.
    fn identifier(&self) -> &str;

    /// Returns this permission as a value that can be asked for its concrete
    /// type, so an implementation of [`Permission::implies`] can reuse the
    /// parsed form of the other side of the comparison.
    ///
    /// The default implementation returns `None`, which makes every comparison
    /// against the permission allocate; overriding it is a performance choice
    /// and never changes the result of a comparison.
    fn as_any(&self) -> Option<&dyn Any> {
        None
    }
}

// The grants of a principal are held and cached as trait objects, so the box has
// to be cloneable the way the value inside it is.
next_web_core::clone_trait_object!(Permission);

impl PartialEq for Box<dyn Permission> {
    fn eq(&self, other: &Self) -> bool {
        self.identifier() == other.identifier()
    }
}

impl Eq for Box<dyn Permission> {}

impl Hash for Box<dyn Permission> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.identifier().hash(state)
    }
}
