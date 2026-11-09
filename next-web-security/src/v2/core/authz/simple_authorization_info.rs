//! Shiro's in-memory authorization info.

use crate::core::authz::{
    authorization_info::AuthorizationInfo,
    permission::{Permission, all_permission::AllPermission},
};

/// The roles and the permissions a realm grants to a principal.
///
/// A role is a name an application checks with `has_role`; a permission is a
/// wildcard string an application checks with `is_permitted`. A permission the
/// wildcard grammar cannot express is added as a [`Permission`] value instead,
/// and the realm then keeps it as it is rather than parsing it again.
///
/// A check of a role is a scan of the names of the account, which is what a
/// role set of a few names costs least: a login usually holds fewer than a
/// dozen roles, and a scan allocates nothing where a set would build a key.
#[derive(Clone, Default)]
pub struct SimpleAuthorizationInfo {
    roles: Vec<String>,
    permissions: Vec<String>,
    object_permissions: Vec<Box<dyn Permission>>,
}

impl SimpleAuthorizationInfo {
    /// Creates authorization info with the given roles and permissions.
    ///
    /// # Arguments
    ///
    /// * `roles` - The names of the roles of the principal.
    /// * `permissions` - The wildcard strings of the permissions of the principal.
    pub fn new(
        roles: impl IntoIterator<Item = String>,
        permissions: impl IntoIterator<Item = String>,
    ) -> Self {
        Self {
            roles: roles.into_iter().collect(),
            permissions: permissions.into_iter().collect(),
            object_permissions: Vec::new(),
        }
    }

    /// Creates authorization info that grants every permission.
    ///
    /// It is the info of an administrator account, whose rights the application
    /// does not enumerate.
    pub fn with_all_permissions() -> Self {
        Self {
            object_permissions: vec![Box::new(AllPermission)],
            ..Self::default()
        }
    }

    /// Adds a role.
    ///
    /// # Arguments
    ///
    /// * `role` - The name of the role.
    pub fn add_role(&mut self, role: impl ToString) {
        let role = role.to_string();
        if !self.roles.contains(&role) {
            self.roles.push(role);
        }
    }

    /// Adds a permission as a wildcard string.
    ///
    /// # Arguments
    ///
    /// * `permission` - The wildcard string of the permission.
    pub fn add_permission(&mut self, permission: impl ToString) {
        self.permissions.push(permission.to_string());
    }

    /// Adds a permission that is already a [`Permission`] value.
    ///
    /// Use it for a right the wildcard grammar cannot express. A wildcard
    /// permission belongs in [`SimpleAuthorizationInfo::add_permission`]
    /// instead, so that the realm resolves it once with its own resolver.
    ///
    /// # Arguments
    ///
    /// * `permission` - The permission to grant.
    pub fn add_object_permission(&mut self, permission: impl Permission + 'static) {
        self.object_permissions.push(Box::new(permission));
    }

    /// Returns whether the principal holds the given role.
    ///
    /// # Arguments
    ///
    /// * `role` - The name of the role.
    pub fn has_role(&self, role: &str) -> bool {
        self.roles.iter().any(|name| name == role)
    }

    /// Returns the names of the roles of the principal, in the order they were
    /// added.
    pub fn roles(&self) -> &[String] {
        &self.roles
    }

    /// Returns the wildcard strings of the permissions of the principal.
    pub fn permissions(&self) -> &[String] {
        &self.permissions
    }
}

impl AuthorizationInfo for SimpleAuthorizationInfo {
    fn get_roles(&self) -> Vec<String> {
        self.roles.clone()
    }

    fn get_permissions(&self) -> Vec<String> {
        self.permissions.clone()
    }

    fn get_dyn_permissions(&self) -> Vec<Box<dyn Permission>> {
        self.object_permissions.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::SimpleAuthorizationInfo;
    use crate::core::authz::authorization_info::AuthorizationInfo;

    #[test]
    fn the_roles_and_the_permissions_are_readable() {
        let info = SimpleAuthorizationInfo::new(
            ["admin".to_string()],
            ["printer:*".to_string(), "user:read".to_string()],
        );

        assert_eq!(info.get_roles(), vec!["admin".to_string()]);
        assert_eq!(
            info.get_permissions(),
            vec!["printer:*".to_string(), "user:read".to_string()]
        );
        assert!(info.has_role("admin"));
        assert!(!info.has_role("user"));
    }

    #[test]
    fn a_string_permission_is_left_for_the_resolver_of_the_realm() {
        // The wildcard text is not parsed here: the realm resolves it with the
        // resolver it was configured with, so it is not resolved twice.
        let info = SimpleAuthorizationInfo::new([], ["printer:*".to_string()]);

        assert_eq!(info.get_permissions(), vec!["printer:*".to_string()]);
        assert!(info.get_dyn_permissions().is_empty());
    }

    #[test]
    fn an_object_permission_is_held_as_it_is() {
        use crate::core::authz::permission::wildcard_permission::WildcardPermission;

        let mut info = SimpleAuthorizationInfo::default();
        info.add_object_permission(WildcardPermission::new("printer:print"));

        let granted = info.get_dyn_permissions();
        assert_eq!(granted.len(), 1);
        assert_eq!(granted[0].identifier(), "printer:print");
    }

    #[test]
    fn the_info_of_an_administrator_grants_everything() {
        use crate::core::authz::permission::wildcard_permission::WildcardPermission;

        let info = SimpleAuthorizationInfo::with_all_permissions();
        let granted = info.get_dyn_permissions();

        assert!(granted[0].implies(&WildcardPermission::new("invoice:approve")));
    }

    #[test]
    fn roles_and_permissions_can_be_added_later() {
        let mut info = SimpleAuthorizationInfo::default();
        info.add_role("user");
        info.add_role("user");
        info.add_permission("user:read");

        assert!(info.has_role("user"));
        // Adding the same role twice grants it once.
        assert_eq!(info.roles().len(), 1);
        assert_eq!(info.get_permissions(), vec!["user:read".to_string()]);
    }
}
