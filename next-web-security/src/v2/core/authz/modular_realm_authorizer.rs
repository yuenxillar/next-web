//! The authorizer that asks every authorizing realm of the application.

use std::sync::Arc;

use crate::core::{
    authz::{
        authorization_error::AuthorizationError,
        authorizer::Authorizer,
        permission::{
            Permission, permission_resolver::PermissionResolver,
            role_permission_resolver::RolePermissionResolver,
        },
    },
    realm::Realm,
    subject::principal_collection::PrincipalCollection,
};

/// An authorizer that asks every authorizing realm of the application.
///
/// A permission is granted when any realm grants it, and a role is held when any
/// realm holds it; a check that needs every permission or every role calls the
/// single checks in turn. A configuration with no realm is a configuration
/// error: building or setting an empty authorizer panics while the application
/// is configured, and a check on an authorizer that has no authorizing realm
/// returns [`AuthorizationError::Configuration`]. The bool checks cannot return
/// an error, so they answer `false` in that state.
#[derive(Clone, Default)]
pub struct ModularRealmAuthorizer {
    authorizing_realms: Vec<Arc<dyn Authorizer>>,
    realms: Vec<Arc<dyn Realm>>,
    permission_resolver: Option<Arc<dyn PermissionResolver>>,
    role_permission_resolver: Option<Arc<dyn RolePermissionResolver>>,
}

impl ModularRealmAuthorizer {
    /// Creates an authorizer over the given authorizing realms.
    ///
    /// # Arguments
    ///
    /// * `authorizing_realms` - The realms that authorize, in the order they are
    ///   asked.
    pub fn new(authorizing_realms: Vec<Arc<dyn Authorizer>>) -> Self {
        assert!(
            !authorizing_realms.is_empty(),
            "Configuration error: No authorizing realms have been configured; one or more realms \
             must be present to build an authorizer"
        );

        Self {
            authorizing_realms,
            ..Self::default()
        }
    }

    /// Creates an authorizer over the given realms.
    ///
    /// The realms that also authorize are the ones the checks ask; the realms
    /// that only authenticate are kept for [`Self::realms`], the way Shiro keeps
    /// its configured realms.
    ///
    /// # Arguments
    ///
    /// * `realms` - The realms of the application.
    pub fn from_realms(realms: Vec<Arc<dyn Realm>>) -> Self {
        let mut authorizer = Self::default();
        authorizer.set_realms(realms);

        authorizer
    }

    /// Replaces the authorizing realms of this authorizer.
    ///
    /// # Arguments
    ///
    /// * `authorizing_realms` - The realms that authorize, in the order they are
    ///   asked.
    pub fn set_authorizing_realms(&mut self, authorizing_realms: Vec<Arc<dyn Authorizer>>) {
        assert!(
            !authorizing_realms.is_empty(),
            "Configuration error: No authorizing realms have been configured; one or more realms \
             must be present to configure an authorizer"
        );

        self.realms.clear();
        self.authorizing_realms = authorizing_realms;
    }

    /// Replaces the authorizing realms with the realms that authorize.
    ///
    /// A realm that also authorizes contributes its own checks; a realm that only
    /// authenticates contributes none.
    ///
    /// # Arguments
    ///
    /// * `realms` - The realms of the application.
    pub fn set_realms(&mut self, realms: Vec<Arc<dyn Realm>>) {
        assert!(
            !realms.is_empty(),
            "Configuration error: No realms have been configured; one or more realms must be \
             present to configure an authorizer"
        );

        self.authorizing_realms = realms
            .iter()
            .filter_map(|realm| realm.as_authorizer())
            .collect();
        self.realms = realms;
        self.apply_resolvers_to_realms();
    }

    /// Returns the realms this authorizer was configured with.
    pub fn realms(&self) -> &[Arc<dyn Realm>] {
        &self.realms
    }

    /// Sets the permission resolver this authorizer is configured with.
    ///
    /// The resolver is given to every realm the authorizer holds, the way
    /// Shiro's `setPermissionResolver` applies it to the configured realms; a
    /// realm that parses permission strings answers with this resolver from then
    /// on, and a realm configured after the resolver receives it when it is set.
    ///
    /// # Arguments
    ///
    /// * `resolver` - The resolver of permission strings.
    pub fn set_permission_resolver(&mut self, resolver: Arc<dyn PermissionResolver>) {
        self.permission_resolver = Some(resolver);
        self.apply_resolvers_to_realms();
    }

    /// Returns the permission resolver this authorizer is configured with.
    pub fn permission_resolver(&self) -> Option<&dyn PermissionResolver> {
        self.permission_resolver.as_deref()
    }

    /// Sets the role permission resolver this authorizer is configured with.
    ///
    /// Like [`Self::set_permission_resolver`], the resolver is given to every
    /// realm the authorizer holds.
    ///
    /// # Arguments
    ///
    /// * `resolver` - The resolver of the permissions of a role.
    pub fn set_role_permission_resolver(&mut self, resolver: Arc<dyn RolePermissionResolver>) {
        self.role_permission_resolver = Some(resolver);
        self.apply_resolvers_to_realms();
    }

    /// Returns the role permission resolver this authorizer is configured with.
    pub fn role_permission_resolver(&self) -> Option<&dyn RolePermissionResolver> {
        self.role_permission_resolver.as_deref()
    }

    /// Gives the configured resolvers to every realm the authorizer holds.
    fn apply_resolvers_to_realms(&self) {
        if let Some(resolver) = self.permission_resolver.as_ref() {
            for realm in &self.realms {
                realm.set_permission_resolver(Arc::clone(resolver));
            }
        }

        if let Some(resolver) = self.role_permission_resolver.as_ref() {
            for realm in &self.realms {
                realm.set_role_permission_resolver(Arc::clone(resolver));
            }
        }
    }

    /// Sets the permission resolver, returning the authorizer.
    pub fn with_permission_resolver(
        mut self,
        resolver: Arc<dyn PermissionResolver>,
    ) -> Self {
        self.set_permission_resolver(resolver);
        self
    }

    /// Sets the role permission resolver, returning the authorizer.
    pub fn with_role_permission_resolver(
        mut self,
        resolver: Arc<dyn RolePermissionResolver>,
    ) -> Self {
        self.set_role_permission_resolver(resolver);
        self
    }

    /// Adds an authorizing realm.
    ///
    /// # Arguments
    ///
    /// * `authorizing_realm` - The realm to ask after the ones already held.
    pub fn add_authorizing_realm(&mut self, authorizing_realm: Arc<dyn Authorizer>) {
        self.authorizing_realms.push(authorizing_realm);
    }

    /// Returns the authorizing realms of this authorizer.
    pub fn authorizing_realms(&self) -> &[Arc<dyn Authorizer>] {
        &self.authorizing_realms
    }

    /// Returns whether this authorizer holds no realm at all.
    pub fn is_empty(&self) -> bool {
        self.authorizing_realms.is_empty()
    }

    /// Returns an error when no authorizing realm can answer a check.
    fn ensure_realms_configured(&self) -> Result<(), AuthorizationError> {
        if self.authorizing_realms.is_empty() {
            return Err(AuthorizationError::configuration(
                "No authorizing realms have been configured; one or more realms must be \
                 present to execute an authorization operation",
            ));
        }

        Ok(())
    }
}

impl Authorizer for ModularRealmAuthorizer {
    fn is_permitted(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permission: &dyn Permission,
    ) -> bool {
        self.authorizing_realms
            .iter()
            .any(|authorizer| authorizer.is_permitted(principal, permission))
    }

    fn is_permitted_from_str(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permission: &str,
    ) -> bool {
        self.authorizing_realms
            .iter()
            .any(|authorizer| authorizer.is_permitted_from_str(principal, permission))
    }

    fn is_permitted_from_str_list(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permissions: &[&str],
    ) -> Vec<bool> {
        permissions
            .iter()
            .map(|permission| self.is_permitted_from_str(principal, permission))
            .collect()
    }

    fn is_permitted_from_permission_list(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permissions: &[Box<dyn Permission>],
    ) -> Vec<bool> {
        permissions
            .iter()
            .map(|permission| self.is_permitted(principal, permission.as_ref()))
            .collect()
    }

    fn is_permitted_all(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permissions: &[Box<dyn Permission>],
    ) -> bool {
        permissions
            .iter()
            .all(|permission| self.is_permitted(principal, permission.as_ref()))
    }

    fn is_permitted_all_from_str(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permissions: &[&str],
    ) -> bool {
        permissions
            .iter()
            .all(|permission| self.is_permitted_from_str(principal, permission))
    }

    fn check_permission(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permission: &dyn Permission,
    ) -> Result<(), AuthorizationError> {
        self.ensure_realms_configured()?;

        if self.is_permitted(principal, permission) {
            Ok(())
        } else {
            Err(AuthorizationError::forbidden(permission.identifier()))
        }
    }

    fn check_permission_from_str(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permission: &str,
    ) -> Result<(), AuthorizationError> {
        self.ensure_realms_configured()?;

        if self.is_permitted_from_str(principal, permission) {
            Ok(())
        } else {
            Err(AuthorizationError::forbidden(permission))
        }
    }

    fn check_permissions(
        &self,
        principals: Option<&dyn PrincipalCollection>,
        permissions: &[Box<dyn Permission>],
    ) -> Result<(), AuthorizationError> {
        self.ensure_realms_configured()?;

        for permission in permissions {
            self.check_permission(principals, permission.as_ref())?;
        }

        Ok(())
    }

    fn check_permissions_from_str(
        &self,
        principals: Option<&dyn PrincipalCollection>,
        permissions: &[&str],
    ) -> Result<(), AuthorizationError> {
        self.ensure_realms_configured()?;

        for permission in permissions {
            self.check_permission_from_str(principals, permission)?;
        }

        Ok(())
    }

    fn has_role(&self, principal: Option<&dyn PrincipalCollection>, role_identifier: &str) -> bool {
        self.authorizing_realms
            .iter()
            .any(|authorizer| authorizer.has_role(principal, role_identifier))
    }

    fn has_roles(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        role_identifiers: &[&str],
    ) -> Vec<bool> {
        role_identifiers
            .iter()
            .map(|role| self.has_role(principal, role))
            .collect()
    }

    fn has_all_roles(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        role_identifiers: &[&str],
    ) -> bool {
        role_identifiers
            .iter()
            .all(|role| self.has_role(principal, role))
    }

    fn check_role(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        role: &str,
    ) -> Result<(), AuthorizationError> {
        self.ensure_realms_configured()?;

        if self.has_role(principal, role) {
            Ok(())
        } else {
            Err(AuthorizationError::forbidden(role))
        }
    }

    fn check_roles(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        roles: &[&str],
    ) -> Result<(), AuthorizationError> {
        self.ensure_realms_configured()?;

        for role in roles {
            self.check_role(principal, role)?;
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use next_web_core::{Id, any::AnyValue};

    use super::ModularRealmAuthorizer;
    use crate::core::{
        authz::{
            authorization_error::AuthorizationError,
            authorization_info::AuthorizationInfo,
            authorizer::Authorizer,
            permission::{
                Permission, WildcardPermission, WildcardPermissionResolver,
                permission_resolver::PermissionResolver,
                role_permission_resolver::RolePermissionResolver,
            },
            simple_authorization_info::SimpleAuthorizationInfo,
        },
        realm::{
            Realm,
            simple_account_realm::{SimpleAccount, SimpleAccountRealm},
        },
        subject::{
            principal_collection::PrincipalCollection,
            simple_principal_collection::SimplePrincipalCollection,
        },
    };

    /// An authorizing realm that grants a fixed set of roles and permissions.
    struct StubAuthorizer {
        principals: SimplePrincipalCollection,
        info: SimpleAuthorizationInfo,
    }

    impl Authorizer for StubAuthorizer {
        fn is_permitted(
            &self,
            principal: Option<&dyn PrincipalCollection>,
            permission: &dyn Permission,
        ) -> bool {
            if !Self::mine(&self.principals, principal) {
                return false;
            }

            // The stub keeps its grants as wildcard strings, the way a realm
            // that reads them from a document does, so they are resolved here.
            let resolver = WildcardPermissionResolver::default();

            self.info
                .get_permissions()
                .iter()
                .any(|granted| resolver.resolve_permission(granted).implies(permission))
        }

        fn is_permitted_from_str(
            &self,
            principal: Option<&dyn PrincipalCollection>,
            permission: &str,
        ) -> bool {
            self.is_permitted(
                principal,
                WildcardPermissionResolver::default()
                    .resolve_permission(permission)
                    .as_ref(),
            )
        }

        fn is_permitted_from_str_list(
            &self,
            principal: Option<&dyn PrincipalCollection>,
            permissions: &[&str],
        ) -> Vec<bool> {
            permissions
                .iter()
                .map(|permission| self.is_permitted_from_str(principal, permission))
                .collect()
        }

        fn is_permitted_from_permission_list(
            &self,
            principal: Option<&dyn PrincipalCollection>,
            permissions: &[Box<dyn Permission>],
        ) -> Vec<bool> {
            permissions
                .iter()
                .map(|permission| self.is_permitted(principal, permission.as_ref()))
                .collect()
        }

        fn is_permitted_all(
            &self,
            principal: Option<&dyn PrincipalCollection>,
            permissions: &[Box<dyn Permission>],
        ) -> bool {
            permissions
                .iter()
                .all(|permission| self.is_permitted(principal, permission.as_ref()))
        }

        fn is_permitted_all_from_str(
            &self,
            principal: Option<&dyn PrincipalCollection>,
            permissions: &[&str],
        ) -> bool {
            permissions
                .iter()
                .all(|permission| self.is_permitted_from_str(principal, permission))
        }

        fn check_permission(
            &self,
            principal: Option<&dyn PrincipalCollection>,
            permission: &dyn Permission,
        ) -> Result<(), AuthorizationError> {
            if self.is_permitted(principal, permission) {
                Ok(())
            } else {
                Err(AuthorizationError::forbidden(permission.identifier()))
            }
        }

        fn check_permission_from_str(
            &self,
            principal: Option<&dyn PrincipalCollection>,
            permission: &str,
        ) -> Result<(), AuthorizationError> {
            if self.is_permitted_from_str(principal, permission) {
                Ok(())
            } else {
                Err(AuthorizationError::forbidden(permission))
            }
        }

        fn check_permissions(
            &self,
            principals: Option<&dyn PrincipalCollection>,
            permissions: &[Box<dyn Permission>],
        ) -> Result<(), AuthorizationError> {
            for permission in permissions {
                self.check_permission(principals, permission.as_ref())?;
            }

            Ok(())
        }

        fn check_permissions_from_str(
            &self,
            principals: Option<&dyn PrincipalCollection>,
            permissions: &[&str],
        ) -> Result<(), AuthorizationError> {
            for permission in permissions {
                self.check_permission_from_str(principals, permission)?;
            }

            Ok(())
        }

        fn has_role(
            &self,
            principal: Option<&dyn PrincipalCollection>,
            role_identifier: &str,
        ) -> bool {
            Self::mine(&self.principals, principal) && self.info.has_role(role_identifier)
        }

        fn has_roles(
            &self,
            principal: Option<&dyn PrincipalCollection>,
            role_identifiers: &[&str],
        ) -> Vec<bool> {
            role_identifiers
                .iter()
                .map(|role| self.has_role(principal, role))
                .collect()
        }

        fn has_all_roles(
            &self,
            principal: Option<&dyn PrincipalCollection>,
            role_identifiers: &[&str],
        ) -> bool {
            role_identifiers
                .iter()
                .all(|role| self.has_role(principal, role))
        }

        fn check_role(
            &self,
            principal: Option<&dyn PrincipalCollection>,
            role: &str,
        ) -> Result<(), AuthorizationError> {
            if self.has_role(principal, role) {
                Ok(())
            } else {
                Err(AuthorizationError::forbidden(role))
            }
        }

        fn check_roles(
            &self,
            principal: Option<&dyn PrincipalCollection>,
            roles: &[&str],
        ) -> Result<(), AuthorizationError> {
            for role in roles {
                self.check_role(principal, role)?;
            }

            Ok(())
        }
    }

    impl StubAuthorizer {
        /// Returns whether the principals of the request are the ones of the realm.
        fn mine(
            principals: &SimplePrincipalCollection,
            principal: Option<&dyn PrincipalCollection>,
        ) -> bool {
            match principal {
                Some(principal) => principal.id() == principals.id(),
                None => false,
            }
        }
    }

    fn principals(name: &str) -> Arc<dyn PrincipalCollection> {
        Arc::new(SimplePrincipalCollection::new(
            [AnyValue::String(name.to_string())],
            "stubRealm",
        ))
    }

    fn authorizer(name: &str, roles: &[&str], permissions: &[&str]) -> StubAuthorizer {
        StubAuthorizer {
            principals: SimplePrincipalCollection::new(
                [AnyValue::String(name.to_string())],
                "stubRealm",
            ),
            info: SimpleAuthorizationInfo::new(
                roles.iter().map(ToString::to_string),
                permissions.iter().map(ToString::to_string),
            ),
        }
    }

    #[test]
    fn any_realm_can_grant_a_permission() {
        let authorizer = ModularRealmAuthorizer::new(vec![
            Arc::new(authorizer("root", &[], &["printer:print"])) as Arc<dyn Authorizer>,
            Arc::new(authorizer("root", &[], &["user:read"])) as Arc<dyn Authorizer>,
        ]);
        let principals = principals("root");

        assert!(authorizer.is_permitted_from_str(Some(principals.as_ref()), "printer:print"));
        assert!(authorizer.is_permitted_from_str(Some(principals.as_ref()), "user:read"));
        assert!(!authorizer.is_permitted_from_str(Some(principals.as_ref()), "printer:query"));
    }

    #[test]
    fn a_permission_and_a_role_are_needed_for_the_all_checks() {
        let authorizer = ModularRealmAuthorizer::new(vec![
            Arc::new(authorizer("root", &["admin"], &["printer:*"])) as Arc<dyn Authorizer>,
            Arc::new(authorizer("root", &["user"], &["user:read"])) as Arc<dyn Authorizer>,
        ]);
        let principals = principals("root");

        assert!(
            authorizer.is_permitted_all_from_str(
                Some(principals.as_ref()),
                &["printer:print", "user:read"]
            )
        );
        assert!(!authorizer.is_permitted_all_from_str(
            Some(principals.as_ref()),
            &["printer:print", "user:write"]
        ));
        assert!(authorizer.has_all_roles(Some(principals.as_ref()), &["admin", "user"]));
        assert!(!authorizer.has_all_roles(Some(principals.as_ref()), &["admin", "auditor"]));
    }

    #[test]
    fn a_refused_check_reports_the_right_it_asked_for() {
        let authorizer = ModularRealmAuthorizer::new(vec![Arc::new(authorizer(
            "root",
            &["admin"],
            &["printer:*"],
        )) as Arc<dyn Authorizer>]);
        let principals = principals("root");

        let error = authorizer
            .check_permission_from_str(Some(principals.as_ref()), "user:read")
            .expect_err("the permission is not granted");
        assert_eq!(error.message(), "user:read");

        assert!(
            authorizer
                .check_role(Some(principals.as_ref()), "admin")
                .is_ok()
        );
        assert!(
            authorizer
                .check_roles(Some(principals.as_ref()), &["admin", "auditor"])
                .is_err()
        );
    }

    #[test]
    fn a_realm_ignores_the_principals_it_did_not_authenticate() {
        let authorizer = ModularRealmAuthorizer::new(vec![Arc::new(authorizer(
            "root",
            &["admin"],
            &["printer:*"],
        )) as Arc<dyn Authorizer>]);

        assert!(!authorizer.is_permitted_from_str(Some(principals("other").as_ref()), "printer:*"));
        assert!(!authorizer.is_permitted_from_str(None, "printer:*"));
    }

    #[test]
    fn an_authorizer_without_a_realm_refuses_everything() {
        let authorizer = ModularRealmAuthorizer::default();
        let principals = principals("root");

        assert!(authorizer.is_empty());
        assert!(!authorizer.is_permitted_from_str(Some(principals.as_ref()), "printer:*"));

        let permission_error = authorizer
            .check_permission_from_str(Some(principals.as_ref()), "printer:*")
            .expect_err("a check without a realm is a configuration error");
        assert!(matches!(
            permission_error,
            AuthorizationError::Configuration(_)
        ));

        let role_error = authorizer
            .check_roles(Some(principals.as_ref()), &["admin"])
            .expect_err("a role check without a realm is a configuration error");
        assert!(matches!(role_error, AuthorizationError::Configuration(_)));
    }

    #[test]
    #[should_panic(expected = "Configuration error")]
    fn constructing_an_authorizer_without_realms_panics() {
        ModularRealmAuthorizer::from_realms(Vec::new());
    }

    #[test]
    #[should_panic(expected = "Configuration error")]
    fn constructing_an_authorizer_without_authorizers_panics() {
        ModularRealmAuthorizer::new(Vec::new());
    }

    #[test]
    #[should_panic(expected = "Configuration error")]
    fn configuring_an_authorizer_without_authorizing_realms_panics() {
        let mut authorizer = ModularRealmAuthorizer::default();
        authorizer.set_authorizing_realms(Vec::new());
    }

    #[test]
    fn the_roles_and_the_permissions_of_one_realm_are_readable() {
        let authorizer = ModularRealmAuthorizer::new(vec![Arc::new(authorizer(
            "root",
            &["admin", "user"],
            &["printer:print"],
        )) as Arc<dyn Authorizer>]);
        let principals = principals("root");

        assert_eq!(
            authorizer.has_roles(Some(principals.as_ref()), &["admin", "auditor"]),
            vec![true, false]
        );
        assert_eq!(
            authorizer.is_permitted_from_str_list(
                Some(principals.as_ref()),
                &["printer:print", "printer:query"]
            ),
            vec![true, false]
        );
    }

    /// Resolves the permission string `shortcut` to `printer:print`.
    struct ShortcutResolver;

    impl PermissionResolver for ShortcutResolver {
        fn resolve_permission(&self, permission: &str) -> Box<dyn Permission> {
            let permission = if permission == "shortcut" {
                "printer:print"
            } else {
                permission
            };

            Box::new(WildcardPermission::new(permission))
        }
    }

    /// Expands the role `admin` to `printer:print`.
    struct AdminRoleResolver;

    impl RolePermissionResolver for AdminRoleResolver {
        fn resolve_permissions_in_role(&self, role_string: &str) -> Vec<Box<dyn Permission>> {
            if role_string == "admin" {
                vec![Box::new(WildcardPermission::new("printer:print"))]
            } else {
                Vec::new()
            }
        }
    }

    #[test]
    fn a_permission_resolver_is_applied_to_realms_configured_after_it() {
        let mut realm = SimpleAccountRealm::with_name("resolverRealm");
        realm.add_account(
            SimpleAccount::new("root")
                .with_password("secret")
                .with_permission("shortcut"),
        );
        let realm: Arc<dyn Realm> = Arc::new(realm);

        let mut authorizer = ModularRealmAuthorizer::default();
        authorizer.set_permission_resolver(Arc::new(ShortcutResolver));
        authorizer.set_realms(vec![realm]);

        let principals = principals("root");
        assert!(
            authorizer.is_permitted_from_str(Some(principals.as_ref()), "printer:print"),
            "the realm parses `shortcut` with the resolver of the authorizer"
        );
        assert_eq!(
            authorizer.realms().len(),
            1,
            "the authorizer keeps the realm it configured"
        );
    }

    #[test]
    fn a_role_resolver_is_applied_to_realms_configured_before_it() {
        let mut realm = SimpleAccountRealm::with_name("roleResolverRealm");
        realm.add_account(
            SimpleAccount::new("root")
                .with_password("secret")
                .with_role("admin"),
        );
        let realm: Arc<dyn Realm> = Arc::new(realm);

        let mut authorizer = ModularRealmAuthorizer::from_realms(vec![realm]);
        authorizer.set_role_permission_resolver(Arc::new(AdminRoleResolver));

        let principals = principals("root");
        assert!(
            authorizer.is_permitted_from_str(Some(principals.as_ref()), "printer:print"),
            "the realm expands the role with the resolver of the authorizer"
        );
    }
}
