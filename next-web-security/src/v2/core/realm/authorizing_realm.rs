//! Shiro's `AuthorizingRealm`: the realm that answers the role and the
//! permission questions of a principal.
//!
//! It wraps an [`AuthenticatingRealm`] and adds the two lookups an authorization
//! check needs — the authorization info of the principal, and the permissions
//! that info grants — behind a cache, so a check of the second request of a
//! session costs no lookup in the store behind the realm.

use std::{
    sync::{
        Arc, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
};

use next_web_core::util::dashmap::DashMap;
use next_web_core::{Required, async_trait};
use tracing::{debug, trace};

use crate::core::{
    authc::{
        authentication_token::AuthenticationToken,
        credential::{
            credentials_matcher::CredentialsMatcher,
            simple_credentials_matcher::SimpleCredentialsMatcher,
        },
    },
    authz::{
        authorization_error::AuthorizationError,
        authorization_info::AuthorizationInfo,
        authorizer::Authorizer,
        permission::{
            Permission, permission_resolver::PermissionResolver,
            permission_resolver_aware::PermissionResolverAware,
            role_permission_resolver::RolePermissionResolver,
            role_permission_resolver_aware::RolePermissionResolverAware,
            wildcard_permission_resolver::WildcardPermissionResolver,
        },
    },
    cache::{
        cache_manager::CacheManager, cache_manager_aware::CacheManagerAware,
        default_cache_manager::DefaultCacheManager,
    },
    realm::{
        authenticating_realm::{AuthenticatingRealm, AuthenticatingRealmSupport},
        caching_realm::CachingRealmSupport,
    },
    subject::principal_collection::PrincipalCollection,
};

/// The authorization info of each principal, keyed by the identifier of its
/// principal collection.
pub type AuthorizationCache = DashMap<String, Box<dyn AuthorizationInfo>>;

/// Numbers the realms so two of them do not share a cache name.
static INSTANCE_COUNT: AtomicUsize = AtomicUsize::new(0);

/// The realm that answers the role and the permission questions of a principal.
///
/// It holds an [`AuthenticatingRealm`] — the realm that reads the account — and
/// adds the two lookups a role or a permission check needs: the authorization
/// info of the principal, and the permissions that info grants. The info is
/// cached per principal, so a check of the second request of a session costs no
/// lookup in the directory behind the realm.
///
/// The cache is taken from the cache manager of the realm when the first check
/// needs it, the way [`CachingRealm`] takes it. A realm that caches its
/// authorization info calls `clear_cache` when the grants of a principal change,
/// or the realm answers with the grants it read before the change.
///
/// [`CachingRealm`]: crate::core::realm::caching_realm
pub struct AuthorizingRealm {
    authorization_caching_enabled: bool,
    authorization_cache_name: String,

    /// The cache is created on the first check that needs it, which is why it is
    /// a `OnceLock` on a `&self` path rather than a field an initializer fills.
    authorization_cache: OnceLock<AuthorizationCache>,
    authenticating_realm: AuthenticatingRealm,
    permission_resolver: Arc<dyn PermissionResolver>,
    permission_role_resolver: Option<Arc<dyn RolePermissionResolver>>,

    authorizing_realm_support: Option<Arc<dyn AuthorizingRealmSupport>>,
}

impl AuthorizingRealm {
    const DEFAULT_AUTHORIZATION_CACHE_SUFFIX: &str = ".authorizationCache";

    /// Creates a realm with the given cache manager and credentials matcher.
    ///
    /// The realm caches its authorization info from the start, and an installed
    /// cache manager is handed to the [`AuthenticatingRealm`] beneath it as well,
    /// so a login is cached with the same source as a check.
    ///
    /// # Arguments
    ///
    /// * `cache_manager` - The source of the caches of this realm, when the
    ///   application has one.
    /// * `matcher` - The matcher of a login, when the application configures one
    ///   at construction.
    pub fn new(
        cache_manager: Option<DefaultCacheManager>,
        matcher: Option<Arc<dyn CredentialsMatcher>>,
    ) -> Self {
        let mut authenticating_realm = AuthenticatingRealm::default();
        if let Some(cm) = cache_manager {
            authenticating_realm.get_mut_object().set_cache_manager(cm);
        }

        if let Some(mt) = matcher {
            authenticating_realm.set_credentials_matcher(mt);
        }

        let instance_number = INSTANCE_COUNT.fetch_add(1, Ordering::Relaxed);

        Self {
            authorization_caching_enabled: true,
            authorization_cache_name: format!(
                "{}{}.{}",
                std::any::type_name::<Self>(),
                Self::DEFAULT_AUTHORIZATION_CACHE_SUFFIX,
                if instance_number > 0 {
                    instance_number.to_string()
                } else {
                    "".to_string()
                }
            ),
            permission_resolver: Arc::new(WildcardPermissionResolver::default()),
            permission_role_resolver: Default::default(),
            authorization_cache: OnceLock::new(),
            authorizing_realm_support: None,
            authenticating_realm,
        }
    }

    /// Installs the cache the realm answers its authorization questions from.
    ///
    /// # Arguments
    ///
    /// * `authorization_cache` - The cache to use instead of the one the cache
    ///   manager of the realm would build.
    pub fn set_authorization_cache(&mut self, authorization_cache: AuthorizationCache) {
        self.authorization_cache = OnceLock::from(authorization_cache);
    }

    /// Returns the cache the realm answers its authorization questions from,
    /// when one is installed.
    pub fn get_authorization_cache(&self) -> Option<&AuthorizationCache> {
        self.authorization_cache.get()
    }

    /// Returns the name the realm asks its cache manager for.
    pub fn get_authorization_cache_name(&self) -> &str {
        &self.authorization_cache_name
    }

    /// Sets the source of the authorization info of the realm.
    ///
    /// The realm itself does not know where the roles and the permissions of an
    /// account live; a type that implements [`AuthorizingRealmSupport`] does,
    /// and this is how it is handed over.
    ///
    /// # Arguments
    ///
    /// * `support` - The source of the roles and the permissions of a principal.
    pub fn set_authorizing_realm_support(
        &mut self,
        support: Arc<dyn AuthorizingRealmSupport>,
    ) {
        self.authorizing_realm_support = Some(support);
    }

    /// Returns the realm with the given source of its authorization info.
    ///
    /// # Arguments
    ///
    /// * `support` - The source of the roles and the permissions of a principal.
    pub fn with_authorizing_realm_support(
        mut self,
        support: Arc<dyn AuthorizingRealmSupport>,
    ) -> Self {
        self.set_authorizing_realm_support(support);
        self
    }

    /// Sets the name the realm asks its cache manager for.
    ///
    /// # Arguments
    ///
    /// * `authorization_cache_name` - The name of the cache of this realm.
    pub fn set_authorization_cache_name(&mut self, authorization_cache_name: &str) {
        self.authorization_cache_name = authorization_cache_name.to_string();
    }

    /// Returns whether the realm caches the authorization info of a principal.
    pub fn is_authorization_caching_enabled(&self) -> bool {
        self.authorization_caching_enabled
    }

    /// Turns the cache of the authorization info of a principal on or off.
    ///
    /// Turning it on turns the cache of the account of this realm on as well,
    /// because a cached account is what makes the authentication cache of the
    /// realm useful.
    ///
    /// # Arguments
    ///
    /// * `authorization_caching_enabled` - Whether the realm caches the roles
    ///   and the permissions it read.
    pub fn set_authorization_caching_enabled(&mut self, authorization_caching_enabled: bool) {
        self.authorization_caching_enabled = authorization_caching_enabled;
        if authorization_caching_enabled {
            self.authenticating_realm
                .get_mut_object()
                .set_caching_enabled(true);
        }
    }

    /// Returns the resolver that turns a permission string into a permission.
    ///
    /// The default resolves the wildcard form, where `printer:*` implies
    /// `printer:print`.
    pub fn get_permission_resolver(&self) -> &dyn PermissionResolver {
        self.permission_resolver.as_ref()
    }

    /// Sets the resolver that turns a permission string into a permission.
    ///
    /// # Arguments
    ///
    /// * `resolver` - The resolver of the realm.
    pub fn set_permission_resolver(&mut self, resolver: impl PermissionResolver + 'static) {
        self.permission_resolver = Arc::new(resolver);
    }

    /// Returns the resolver that turns the roles of a principal into the
    /// permissions they grant, when the application configured one.
    ///
    /// A realm without one grants only the permissions the authorization info of
    /// a principal names directly.
    pub fn get_role_permission_resolver(&self) -> Option<&dyn RolePermissionResolver> {
        self.permission_role_resolver.as_deref()
    }

    /// Sets the resolver that turns the roles of a principal into the
    /// permissions they grant.
    ///
    /// # Arguments
    ///
    /// * `resolver` - The resolver of the roles of the realm.
    pub fn set_role_permission_resolver(
        &mut self,
        resolver: impl RolePermissionResolver + 'static,
    ) {
        self.permission_role_resolver = Some(Arc::new(resolver));
    }

    /// Sets the name of the realm, and renames its authorization cache with it
    /// when that cache still carries the default name.
    ///
    /// The name is passed to the [`AuthenticatingRealm`] beneath as well, which
    /// renames its own cache by the same rule.
    ///
    /// # Arguments
    ///
    /// * `name` - The name the realm reports.
    pub fn set_name(&mut self, name: &str) {
        self.authenticating_realm.set_name(name);
        if self
            .authorization_cache_name
            .starts_with(std::any::type_name::<Self>())
        {
            self.authorization_cache_name =
                format!("{}{}", name, Self::DEFAULT_AUTHORIZATION_CACHE_SUFFIX);
        }
    }

    fn clear_cached_authorization_info(&self, principals: &dyn PrincipalCollection) {
        let cache = self.get_available_authorization_cache();

        if let Some(cache) = cache {
            let key = self.get_authorization_cache_key(principals);
            cache.remove(key.id());
        }
    }

    /// Returns the cache a check reads, or `None` when the realm does not cache.
    ///
    /// A realm that has the cache turned off never reads one, whatever cache is
    /// installed, so that turning the cache off takes effect without dropping
    /// the values it already holds.
    fn get_available_authorization_cache(&self) -> Option<&AuthorizationCache> {
        if !self.is_authorization_caching_enabled() {
            return None;
        }

        self.get_authorization_cache_lazy()
    }

    /// Returns the cache of the realm, building it from the cache manager of the
    /// realm the first time a check needs it.
    ///
    /// The cache is built once and then shared by every thread that asks, which
    /// is what the `OnceLock` provides: two requests that check a permission at
    /// the same time build one cache, not two.
    fn get_authorization_cache_lazy(&self) -> Option<&AuthorizationCache> {
        if let Some(cache) = self.authorization_cache.get() {
            return Some(cache);
        }

        debug!("No authorizationCache instance set.  Checking for a cacheManager...");

        let cache_manager = self.authenticating_realm.get_object().get_cache_manager()?;
        let cache_name = self.get_authorization_cache_name();
        debug!(
            "CacheManager [{}] has been configured.  Building authorization cache named [{}]",
            cache_manager, cache_name
        );

        Some(self.authorization_cache.get_or_init(|| {
            let authorization_cache = DashMap::new();

            // The entries the cache manager already holds are the info an
            // earlier run of the realm read, so they are the starting point of
            // this run rather than something to read again.
            if let Some(caches) = cache_manager.get_cache(cache_name).map(|item| {
                item.iter()
                    .filter_map(|(key, value)| {
                        value
                            .to_value::<Box<dyn AuthorizationInfo>>()
                            .map(|value| (key.to_owned(), value))
                    })
                    .collect::<Vec<_>>()
            }) {
                for (key, value) in caches {
                    authorization_cache.insert(key, value);
                }
            }

            authorization_cache
        }))
    }

    fn get_authorization_cache_key<'a>(
        &self,
        principals: &'a dyn PrincipalCollection,
    ) -> &'a dyn PrincipalCollection {
        principals
    }

    fn get_authorization_info(
        &self,
        principals: Option<&dyn PrincipalCollection>,
    ) -> Option<Box<dyn AuthorizationInfo>> {
        if principals.is_none() {
            return None;
        }

        let principals = principals.unwrap();
        let mut info: Option<Box<dyn AuthorizationInfo>> = None;

        trace!(
            "Retrieving AuthorizationInfo for principals [{}]",
            principals
        );

        if let Some(cache) = self.get_available_authorization_cache() {
            trace!("Attempting to retrieve the AuthorizationInfo from cache.");
            info = cache.get(principals.id()).map(|val| val.value().clone());

            if info.is_none() {
                trace!(
                    "No AuthorizationInfo found in cache for principals [{}]",
                    principals
                );
            } else {
                trace!(
                    "AuthorizationInfo found in cache for principals [{}]",
                    principals
                );
            }
        }

        if info.is_none() {
            if let Some(authorizing_realm_support) = self.authorizing_realm_support.as_ref() {
                info = authorizing_realm_support.do_get_authorization_info(principals);
            }
            if let Some(info) = info.as_ref() {
                if let Some(cache) = self.get_available_authorization_cache() {
                    trace!(
                        "Caching authorization info for principals: [{}].",
                        principals
                    );
                    cache.insert(principals.id().to_string(), info.clone());
                }
            }
        }

        info
    }

    /// Returns whether the granted permissions of the info imply the asked one.
    ///
    /// # Arguments
    ///
    /// * `permission` - The permission a caller asks for.
    /// * `info` - The grants of the principal, when it has any.
    fn _is_permitted(
        &self,
        permission: &dyn Permission,
        info: Option<&dyn AuthorizationInfo>,
    ) -> bool {
        self.get_permissions(info)
            .iter()
            .any(|granted| granted.implies(permission))
    }

    /// Returns, for each asked permission, whether the info grants it.
    ///
    /// # Arguments
    ///
    /// * `permissions` - The permissions a caller asks for.
    /// * `info` - The grants of the principal, when it has any.
    fn _is_permitted_from_list(
        &self,
        permissions: &[Box<dyn Permission>],
        info: Option<&dyn AuthorizationInfo>,
    ) -> Vec<bool> {
        // The grants are collected once for the whole list, so a check of ten
        // permissions resolves the grants of the principal once, not ten times.
        let granted = self.get_permissions(info);

        permissions
            .iter()
            .map(|permission| {
                granted
                    .iter()
                    .any(|grant| grant.implies(permission.as_ref()))
            })
            .collect()
    }

    /// Returns whether the info grants every asked permission.
    ///
    /// # Arguments
    ///
    /// * `info` - The grants of the principal, when it has any.
    /// * `permissions` - The permissions a caller asks for.
    fn _is_permitted_all(
        &self,
        info: Option<&dyn AuthorizationInfo>,
        permissions: &[Box<dyn Permission>],
    ) -> bool {
        self._is_permitted_from_list(permissions, info)
            .into_iter()
            .all(|permitted| permitted)
    }

    /// Refuses with the permission that was asked for when the info does not
    /// grant it.
    ///
    /// # Arguments
    ///
    /// * `permission` - The permission a caller asks for.
    /// * `info` - The grants of the principal, when it has any.
    fn _check_permission(
        &self,
        permission: &dyn Permission,
        info: Option<&dyn AuthorizationInfo>,
    ) -> Result<(), AuthorizationError> {
        if self._is_permitted(permission, info) {
            Ok(())
        } else {
            Err(AuthorizationError::Unauthorized(format!(
                "User is not permitted [{}]",
                permission
            )))
        }
    }

    /// Refuses with the first permission of the list the info does not grant.
    ///
    /// # Arguments
    ///
    /// * `permissions` - The permissions a caller asks for.
    /// * `info` - The grants of the principal, when it has any.
    fn _check_permissions(
        &self,
        permissions: &[Box<dyn Permission>],
        info: Option<&dyn AuthorizationInfo>,
    ) -> Result<(), AuthorizationError> {
        for permission in permissions {
            self._check_permission(permission.as_ref(), info)?;
        }

        Ok(())
    }

    /// Returns whether the info names the given role.
    ///
    /// # Arguments
    ///
    /// * `role_name` - The name of the role a caller asks for.
    /// * `info` - The grants of the principal, when it has any.
    fn _has_role(&self, role_name: &str, info: Option<&dyn AuthorizationInfo>) -> bool {
        let Some(info) = info else {
            return false;
        };

        // The names come back as strings, but the comparison borrows them: a
        // check of a role builds no string of its own.
        info.get_roles().iter().any(|role| role == role_name)
    }

    /// Returns, for each asked role, whether the info names it.
    ///
    /// # Arguments
    ///
    /// * `role_identifiers` - The names of the roles a caller asks for.
    /// * `info` - The grants of the principal, when it has any.
    fn _has_roles(
        &self,
        role_identifiers: &[&str],
        info: Option<&dyn AuthorizationInfo>,
    ) -> Vec<bool> {
        // The names of the roles are read once for the whole list.
        let granted = info.map(AuthorizationInfo::get_roles).unwrap_or_default();

        role_identifiers
            .iter()
            .map(|role| granted.iter().any(|name| name == role))
            .collect()
    }

    /// Returns whether the info names every asked role.
    ///
    /// # Arguments
    ///
    /// * `role_identifiers` - The names of the roles a caller asks for.
    /// * `info` - The grants of the principal, when it has any.
    fn _has_all_roles(
        &self,
        role_identifiers: &[&str],
        info: Option<&dyn AuthorizationInfo>,
    ) -> bool {
        let granted = info.map(AuthorizationInfo::get_roles).unwrap_or_default();

        role_identifiers
            .iter()
            .all(|role| granted.iter().any(|name| name == role))
    }

    /// Refuses with the role that was asked for when the info does not name it.
    ///
    /// # Arguments
    ///
    /// * `role` - The name of the role a caller asks for.
    /// * `info` - The grants of the principal, when it has any.
    fn _check_role(
        &self,
        role: &str,
        info: Option<&dyn AuthorizationInfo>,
    ) -> Result<(), AuthorizationError> {
        if self._has_role(role, info) {
            Ok(())
        } else {
            Err(AuthorizationError::Unauthorized(format!(
                "User does not have role [{}]",
                role
            )))
        }
    }

    /// Refuses with the first role of the list the info does not name.
    ///
    /// # Arguments
    ///
    /// * `roles` - The names of the roles a caller asks for.
    /// * `info` - The grants of the principal, when it has any.
    fn _check_roles(
        &self,
        roles: &[&str],
        info: Option<&dyn AuthorizationInfo>,
    ) -> Result<(), AuthorizationError> {
        let granted = info.map(AuthorizationInfo::get_roles).unwrap_or_default();

        for role in roles {
            if !granted.iter().any(|name| name == role) {
                return Err(AuthorizationError::Unauthorized(format!(
                    "User does not have role [{}]",
                    role
                )));
            }
        }

        Ok(())
    }

    /// Returns every permission the info grants, in the three forms a realm can
    /// grant one.
    ///
    /// The object permissions are the values the info already holds; the string
    /// permissions and the permissions of the roles are resolved with the
    /// resolvers of the realm. The result is a `Vec` rather than a set because a
    /// check reads it in order and stops at the first grant that implies the
    /// asked permission, and because a set would hash every permission on every
    /// check.
    ///
    /// # Arguments
    ///
    /// * `info` - The grants of the principal, when it has any.
    fn get_permissions(&self, info: Option<&dyn AuthorizationInfo>) -> Vec<Box<dyn Permission>> {
        let Some(info) = info else {
            return Vec::new();
        };

        let mut permissions = info.get_dyn_permissions();
        permissions.extend(self.resolve_permissions(info.get_permissions()));

        if self.permission_role_resolver.is_some() {
            permissions.extend(self.resolve_role_permissions(info.get_roles()));
        }

        permissions
    }

    /// Turns the wildcard strings of the info into permissions.
    ///
    /// # Arguments
    ///
    /// * `string_perms` - The wildcard strings of the grants of the principal.
    fn resolve_permissions(&self, string_perms: Vec<String>) -> Vec<Box<dyn Permission>> {
        let resolver = self.get_permission_resolver();

        string_perms
            .into_iter()
            .filter_map(|permission| {
                let permission = permission.trim();
                if permission.is_empty() {
                    // An empty entry grants nothing; it is skipped rather than
                    // refused, because a document with a trailing comma is a
                    // typo of the administrator, not a request to deny.
                    None
                } else {
                    Some(resolver.resolve_permission(permission))
                }
            })
            .collect()
    }

    /// Turns the roles of the info into the permissions a role grants.
    ///
    /// # Arguments
    ///
    /// * `role_names` - The names of the roles of the principal.
    fn resolve_role_permissions(&self, role_names: Vec<String>) -> Vec<Box<dyn Permission>> {
        let Some(resolver) = self.get_role_permission_resolver() else {
            return Vec::new();
        };

        role_names
            .into_iter()
            .flat_map(|role_name| {
                let role_name = role_name.trim().to_string();
                if role_name.is_empty() {
                    Vec::new()
                } else {
                    resolver.resolve_permissions_in_role(&role_name)
                }
            })
            .collect()
    }
}

#[async_trait]
impl AuthenticatingRealmSupport for AuthorizingRealm {
    async fn on_init(&self) {
        // self.authenticating_realm.on_init().await;
        self.get_available_authorization_cache();
    }

    async fn do_get_authentication_info(
        &self,
        _token: &dyn AuthenticationToken,
    ) -> Option<Box<dyn crate::core::authc::authentication_info::AuthenticationInfo>> {
        None
    }
}

impl CachingRealmSupport for AuthorizingRealm {
    fn after_cache_manager_set(&mut self) {
        self.authenticating_realm.after_cache_manager_set();
        self.get_available_authorization_cache();
    }

    fn do_clear_cache(&self, principals: &dyn PrincipalCollection) {
        self.authenticating_realm.do_clear_cache(principals);

        self.clear_cached_authorization_info(principals);
    }
}

impl Default for AuthorizingRealm {
    fn default() -> Self {
        Self::new(None, Some(Arc::new(SimpleCredentialsMatcher::default())))
    }
}

impl Authorizer for AuthorizingRealm {
    fn is_permitted(
        &self,
        principals: Option<&dyn PrincipalCollection>,
        permission: &dyn Permission,
    ) -> bool {
        let info = self.get_authorization_info(principals);
        self._is_permitted(permission, info.as_deref())
    }

    fn is_permitted_from_str(
        &self,
        principals: Option<&dyn PrincipalCollection>,
        permission: &str,
    ) -> bool {
        let permission = self
            .get_permission_resolver()
            .resolve_permission(permission);

        self.is_permitted(principals, permission.as_ref())
    }

    fn is_permitted_from_str_list(
        &self,
        principals: Option<&dyn PrincipalCollection>,
        permissions: &[&str],
    ) -> Vec<bool> {
        let perms = permissions
            .iter()
            .map(|p| self.get_permission_resolver().resolve_permission(p))
            .collect::<Vec<Box<dyn Permission>>>();
        self.is_permitted_from_permission_list(principals, &*perms)
    }
    fn is_permitted_from_permission_list(
        &self,
        principals: Option<&dyn PrincipalCollection>,
        permissions: &[Box<dyn Permission>],
    ) -> Vec<bool> {
        let info = self.get_authorization_info(principals);
        self._is_permitted_from_list(permissions, info.as_deref())
    }

    fn is_permitted_all(
        &self,
        principals: Option<&dyn PrincipalCollection>,
        permissions: &[Box<dyn Permission>],
    ) -> bool {
        let info = self.get_authorization_info(principals);
        self._is_permitted_all(info.as_deref(), permissions)
    }
    fn is_permitted_all_from_str(
        &self,
        principals: Option<&dyn PrincipalCollection>,
        permissions: &[&str],
    ) -> bool {
        // A list of no permission asks for nothing, so it is granted: it is the
        // value a guard that was given no requirement needs, and it is the value
        // Shiro returns for an empty list as well.
        let Some((first, rest)) = permissions.split_first() else {
            return true;
        };

        let resolver = self.get_permission_resolver();
        let mut asked = Vec::with_capacity(permissions.len());
        asked.push(resolver.resolve_permission(first));
        asked.extend(rest.iter().map(|p| resolver.resolve_permission(p)));

        self.is_permitted_all(principals, &asked)
    }
    fn check_permission(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permission: &dyn Permission,
    ) -> Result<(), AuthorizationError> {
        let info = self.get_authorization_info(principal);

        self._check_permission(permission, info.as_deref())
    }

    fn check_permission_from_str(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permissions: &str,
    ) -> Result<(), AuthorizationError> {
        self.check_permission(
            principal,
            self.get_permission_resolver()
                .resolve_permission(permissions)
                .as_ref(),
        )
    }

    fn check_permissions(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permissions: &[Box<dyn Permission>],
    ) -> Result<(), AuthorizationError> {
        self._check_permissions(
            permissions,
            self.get_authorization_info(principal).as_deref(),
        )
    }
    fn check_permissions_from_str(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permissions: &[&str],
    ) -> Result<(), AuthorizationError> {
        if !permissions.is_empty() {
            for perm_string in permissions {
                self.check_permission_from_str(principal, perm_string)?;
            }
        }
        Ok(())
    }

    fn has_role(&self, principal: Option<&dyn PrincipalCollection>, role_identifier: &str) -> bool {
        self._has_role(
            role_identifier,
            self.get_authorization_info(principal).as_deref(),
        )
    }
    fn has_roles(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        role_identifiers: &[&str],
    ) -> Vec<bool> {
        let info = self.get_authorization_info(principal);
        self._has_roles(role_identifiers, info.as_deref())
    }
    fn has_all_roles(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        role_identifiers: &[&str],
    ) -> bool {
        self._has_all_roles(
            role_identifiers,
            self.get_authorization_info(principal).as_deref(),
        )
    }

    fn check_role(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        role: &str,
    ) -> Result<(), AuthorizationError> {
        self._check_role(role, self.get_authorization_info(principal).as_deref())
    }

    fn check_roles(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        roles: &[&str],
    ) -> Result<(), AuthorizationError> {
        self._check_roles(roles, self.get_authorization_info(principal).as_deref())
    }
}

impl PermissionResolverAware for AuthorizingRealm {
    fn set_permission_resolver(&mut self, permission_resolver: impl PermissionResolver + 'static) {
        self.permission_resolver = Arc::new(permission_resolver);
    }
}

impl RolePermissionResolverAware for AuthorizingRealm {
    fn set_role_permission_resolver(
        &mut self,
        permission_role_resolver: impl RolePermissionResolver + 'static,
    ) {
        self.permission_role_resolver = Some(Arc::new(permission_role_resolver));
    }
}

impl Required<AuthenticatingRealm> for AuthorizingRealm {
    fn get_object(&self) -> &AuthenticatingRealm {
        &self.authenticating_realm
    }

    fn get_mut_object(&mut self) -> &mut AuthenticatingRealm {
        &mut self.authenticating_realm
    }
}

/// The source of the authorization info of an [`AuthorizingRealm`].
///
/// A type that knows where the roles and the permissions of an account live
/// implements it and hands it to the realm. The realm caches the answer per
/// principal, so the store is read once per identity and not once per check.
///
/// The trait extends [`AuthenticatingRealmSupport`]: a realm that authorizes
/// also authenticates, and the two answers come from the same store.
pub trait AuthorizingRealmSupport
where
    Self: Send + Sync,
    Self: AuthenticatingRealmSupport,
{
    /// Returns the roles and the permissions of the principal, or `None` when
    /// it grants nothing.
    ///
    /// A `None` is not cached, so a principal whose grants are not there yet is
    /// read again on the next check.
    ///
    /// # Arguments
    ///
    /// * `principals` - The principals of the subject.
    fn do_get_authorization_info(
        &self,
        principals: &dyn PrincipalCollection,
    ) -> Option<Box<dyn AuthorizationInfo>>;
}
