//! The contract of the checks a subject asks of the realms.
//!
//! Shiro's `Authorizer`: a realm answers whether a principal holds a permission
//! or a role, so a check never needs the whole set of grants at once.

use std::sync::Arc;

use crate::core::{
    authz::permission::Permission, subject::principal_collection::PrincipalCollection,
};

use super::authorization_error::AuthorizationError;

/// Answers whether a principal holds a permission or a role.
///
/// The permission checks come in two families: `is_permitted` answers with a
/// bool and leaves the phrasing of a refusal to the caller, while
/// `check_permission` returns an [`AuthorizationError`] that names the right that
/// was refused. The role checks mirror them. The principal is optional because a
/// caller may hold no authenticated subject at all, and a check of `None` is
/// never permitted.
pub trait Authorizer
where
    Self: Send + Sync,
{
    /// Returns whether the principal holds the permission.
    ///
    /// # Arguments
    ///
    /// * `principal` - The principals of the subject, or `None` when the subject
    ///   is not authenticated.
    /// * `permission` - The right the caller asks for.
    fn is_permitted(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permission: &dyn Permission,
    ) -> bool;

    /// Returns whether the principal holds a permission written as a string.
    ///
    /// The string is parsed by the permission resolver of the implementation, so
    /// a realm that stores its grants as text answers from the same grammar it
    /// stores them in.
    ///
    /// # Arguments
    ///
    /// * `principal` - The principals of the subject, or `None` when the subject
    ///   is not authenticated.
    /// * `permission` - The permission string, for example `printer:print`.
    fn is_permitted_from_str(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permission: &str,
    ) -> bool;

    /// Returns one answer per permission string, in the order they were given.
    ///
    /// # Arguments
    ///
    /// * `principal` - The principals of the subject, or `None` when the subject
    ///   is not authenticated.
    /// * `permissions` - The permission strings to check.
    fn is_permitted_from_str_list(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permissions: &[&str],
    ) -> Vec<bool>;

    /// Returns one answer per permission, in the order they were given.
    ///
    /// # Arguments
    ///
    /// * `principal` - The principals of the subject, or `None` when the subject
    ///   is not authenticated.
    /// * `permissions` - The permissions to check.
    fn is_permitted_from_permission_list(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permissions: &[Box<dyn Permission>],
    ) -> Vec<bool>;

    // The checks that need every permission of the list rather than one of them.

    /// Returns whether the principal holds every permission of the list.
    ///
    /// An empty list is held by every principal, because that is what a check of
    /// an empty conjunction means.
    ///
    /// # Arguments
    ///
    /// * `principal` - The principals of the subject, or `None` when the subject
    ///   is not authenticated.
    /// * `permissions` - The permissions the subject must all hold.
    fn is_permitted_all(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permissions: &[Box<dyn Permission>],
    ) -> bool;

    /// Returns whether the principal holds every permission string of the list.
    ///
    /// An empty list is held by every principal, because that is what a check of
    /// an empty conjunction means.
    ///
    /// # Arguments
    ///
    /// * `principal` - The principals of the subject, or `None` when the subject
    ///   is not authenticated.
    /// * `permissions` - The permission strings the subject must all hold.
    fn is_permitted_all_from_str(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permissions: &[&str],
    ) -> bool;

    // The checks that report the refused right as an error.

    /// Returns `Ok` when the principal holds the permission.
    ///
    /// # Arguments
    ///
    /// * `principal` - The principals of the subject, or `None` when the subject
    ///   is not authenticated.
    /// * `permission` - The right the caller asks for.
    ///
    /// # Errors
    ///
    /// Returns [`AuthorizationError::Forbidden`] with the identifier of the
    /// permission when the principal does not hold it.
    fn check_permission(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permission: &dyn Permission,
    ) -> Result<(), AuthorizationError>;

    /// Returns `Ok` when the principal holds the permission string.
    ///
    /// # Arguments
    ///
    /// * `principal` - The principals of the subject, or `None` when the subject
    ///   is not authenticated.
    /// * `permission` - The permission string the caller asks for.
    ///
    /// # Errors
    ///
    /// Returns [`AuthorizationError::Forbidden`] with the string when the
    /// principal does not hold the permission it names.
    fn check_permission_from_str(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permission: &str,
    ) -> Result<(), AuthorizationError>;

    /// Returns `Ok` when the principal holds every permission of the list.
    ///
    /// # Arguments
    ///
    /// * `principals` - The principals of the subject, or `None` when the
    ///   subject is not authenticated.
    /// * `permissions` - The permissions the subject must all hold.
    ///
    /// # Errors
    ///
    /// Returns the error of the first permission the principal does not hold;
    /// the permissions after it are not checked.
    fn check_permissions(
        &self,
        principals: Option<&dyn PrincipalCollection>,
        permissions: &[Box<dyn Permission>],
    ) -> Result<(), AuthorizationError>;

    /// Returns `Ok` when the principal holds every permission string of the
    /// list.
    ///
    /// # Arguments
    ///
    /// * `principals` - The principals of the subject, or `None` when the
    ///   subject is not authenticated.
    /// * `permissions` - The permission strings the subject must all hold.
    ///
    /// # Errors
    ///
    /// Returns the error of the first permission the principal does not hold;
    /// the permissions after it are not checked.
    fn check_permissions_from_str(
        &self,
        principals: Option<&dyn PrincipalCollection>,
        permissions: &[&str],
    ) -> Result<(), AuthorizationError>;

    // The role checks.

    /// Returns whether the principal holds the role.
    ///
    /// # Arguments
    ///
    /// * `principal` - The principals of the subject, or `None` when the subject
    ///   is not authenticated.
    /// * `role_identifier` - The name of the role.
    fn has_role(&self, principal: Option<&dyn PrincipalCollection>, role_identifier: &str) -> bool;

    /// Returns one answer per role, in the order they were given.
    ///
    /// # Arguments
    ///
    /// * `principal` - The principals of the subject, or `None` when the subject
    ///   is not authenticated.
    /// * `role_identifiers` - The names of the roles to check.
    fn has_roles(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        role_identifiers: &[&str],
    ) -> Vec<bool>;

    /// Returns whether the principal holds every role of the list.
    ///
    /// # Arguments
    ///
    /// * `principal` - The principals of the subject, or `None` when the subject
    ///   is not authenticated.
    /// * `role_identifiers` - The names of the roles the subject must all hold.
    fn has_all_roles(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        role_identifiers: &[&str],
    ) -> bool;

    // The role checks that report the refused role as an error.

    /// Returns `Ok` when the principal holds the role.
    ///
    /// # Arguments
    ///
    /// * `principal` - The principals of the subject, or `None` when the subject
    ///   is not authenticated.
    /// * `role` - The name of the role.
    ///
    /// # Errors
    ///
    /// Returns [`AuthorizationError::Forbidden`] with the name of the role when
    /// the principal does not hold it.
    fn check_role(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        role: &str,
    ) -> Result<(), AuthorizationError>;

    /// Returns `Ok` when the principal holds every role of the list.
    ///
    /// # Arguments
    ///
    /// * `principal` - The principals of the subject, or `None` when the subject
    ///   is not authenticated.
    /// * `roles` - The names of the roles the subject must all hold.
    ///
    /// # Errors
    ///
    /// Returns the error of the first role the principal does not hold; the
    /// roles after it are not checked.
    fn check_roles(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        roles: &[&str],
    ) -> Result<(), AuthorizationError>;
}

/// An authorizer shared through an [`Arc`].
///
/// A configuration that registers an `Arc<dyn Authorizer>` can use it as the
/// concrete authorizer of a generic security manager; every check is forwarded to
/// the shared object.
impl<T> Authorizer for Arc<T>
where
    T: Authorizer + ?Sized,
{
    fn is_permitted(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permission: &dyn Permission,
    ) -> bool {
        self.as_ref().is_permitted(principal, permission)
    }

    fn is_permitted_from_str(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permission: &str,
    ) -> bool {
        self.as_ref().is_permitted_from_str(principal, permission)
    }

    fn is_permitted_from_str_list(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permissions: &[&str],
    ) -> Vec<bool> {
        self.as_ref()
            .is_permitted_from_str_list(principal, permissions)
    }

    fn is_permitted_from_permission_list(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permissions: &[Box<dyn Permission>],
    ) -> Vec<bool> {
        self.as_ref()
            .is_permitted_from_permission_list(principal, permissions)
    }

    fn is_permitted_all(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permissions: &[Box<dyn Permission>],
    ) -> bool {
        self.as_ref().is_permitted_all(principal, permissions)
    }

    fn is_permitted_all_from_str(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permissions: &[&str],
    ) -> bool {
        self.as_ref()
            .is_permitted_all_from_str(principal, permissions)
    }

    fn check_permission(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permission: &dyn Permission,
    ) -> Result<(), AuthorizationError> {
        self.as_ref().check_permission(principal, permission)
    }

    fn check_permission_from_str(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permission: &str,
    ) -> Result<(), AuthorizationError> {
        self.as_ref()
            .check_permission_from_str(principal, permission)
    }

    fn check_permissions(
        &self,
        principals: Option<&dyn PrincipalCollection>,
        permissions: &[Box<dyn Permission>],
    ) -> Result<(), AuthorizationError> {
        self.as_ref().check_permissions(principals, permissions)
    }

    fn check_permissions_from_str(
        &self,
        principals: Option<&dyn PrincipalCollection>,
        permissions: &[&str],
    ) -> Result<(), AuthorizationError> {
        self.as_ref()
            .check_permissions_from_str(principals, permissions)
    }

    fn has_role(&self, principal: Option<&dyn PrincipalCollection>, role_identifier: &str) -> bool {
        self.as_ref().has_role(principal, role_identifier)
    }

    fn has_roles(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        role_identifiers: &[&str],
    ) -> Vec<bool> {
        self.as_ref().has_roles(principal, role_identifiers)
    }

    fn has_all_roles(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        role_identifiers: &[&str],
    ) -> bool {
        self.as_ref().has_all_roles(principal, role_identifiers)
    }

    fn check_role(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        role: &str,
    ) -> Result<(), AuthorizationError> {
        self.as_ref().check_role(principal, role)
    }

    fn check_roles(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        roles: &[&str],
    ) -> Result<(), AuthorizationError> {
        self.as_ref().check_roles(principal, roles)
    }
}
