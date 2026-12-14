//! Shiro's `AuthenticatingRealm`: the realm that verifies the credentials of a
//! token before it answers with the account behind it.
//!
//! It adds two things to a [`CachingRealm`]: the cache of the authentication
//! info of a token, and the matcher that compares the submitted credentials
//! with the stored ones. The accounts themselves come from a type that
//! implements [`AuthenticatingRealmSupport`], so the realm knows how to check a
//! login without knowing where the users live.

use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicUsize, Ordering},
};

use next_web_core::{Required, async_trait};
use next_web_core::{any::AnyValue, util::dashmap::DashMap};
use tracing::{debug, trace};

use crate::core::{
    authc::{
        AuthenticationError, authentication_info::AuthenticationInfo,
        authentication_token::AuthenticationToken,
        credential::credentials_matcher::CredentialsMatcher, logout_aware::LogoutAware,
    },
    cache::{
        cache_manager::CacheManager, cache_manager_aware::CacheManagerAware,
        default_cache_manager::DefaultCacheManager,
    },
    realm::{
        Realm,
        caching_realm::{CachingRealm, CachingRealmSupport},
    },
    subject::principal_collection::PrincipalCollection,
};

/// The authentication info of each token principal, keyed by that principal.
type AuthenticationCache = DashMap<String, Box<dyn AuthenticationInfo>>;

/// Numbers the realms so two of them do not share a cache name.
static INSTANCE_COUNT: AtomicUsize = AtomicUsize::new(0);

/// The realm that verifies the credentials of a token before it answers with
/// the account behind it.
///
/// The realm asks the type that implements [`AuthenticatingRealmSupport`] for
/// the account, keeps the answer in a cache when caching is on, and then runs
/// the configured [`CredentialsMatcher`] over the submitted token and the stored
/// info. A match yields the info; a mismatch yields `None`, which
/// [`Realm::authenticate`] reports as [`AuthenticationError::UnknownAccount`]
/// unless a realm above tells the cases apart.
///
/// The cache is taken from the cache manager of the caching realm beneath this
/// one the first time a lookup needs it, and it is keyed by the principal of the
/// token, so a second login of the same name skips the lookup in the store.
pub struct AuthenticatingRealm
where
    Self: Required<CachingRealm>,
{
    credentials_matcher: Option<Arc<dyn CredentialsMatcher>>,

    authentication_caching_enabled: bool,
    authentication_cache_name: String,

    authentication_cache: OnceLock<AuthenticationCache>,
    caching_realm: CachingRealm,

    authenticating_realm_support: Option<&'static dyn AuthenticatingRealmSupport>,

    authentication_token_type: Option<std::any::TypeId>,
}

impl AuthenticatingRealm {
    const DEFAULT_AUTHENTICATION_CACHE_SUFFIX: &str = ".authenticationCache";

    /// Creates a realm with the given cache manager and credentials matcher.
    ///
    /// Caching starts off and stays off until
    /// [`AuthenticatingRealm::set_authentication_caching_enabled`] turns it on,
    /// which is the state Shiro's `AuthenticatingRealm` starts in.
    ///
    /// # Arguments
    ///
    /// * `cache_manager` - The source of the cache of this realm, when the
    ///   application has one.
    /// * `credentials_matcher` - The matcher of a login, when the application
    ///   configures one at construction.
    pub fn new(
        cache_manager: Option<DefaultCacheManager>,
        credentials_matcher: Option<Arc<dyn CredentialsMatcher>>,
    ) -> Self {
        let instance_number = INSTANCE_COUNT.fetch_add(1, Ordering::Relaxed);
        let mut authenticating_realm = Self {
            credentials_matcher: None,
            authentication_caching_enabled: false,
            authentication_cache_name: format!(
                "{}{}.{}",
                std::any::type_name::<Self>(),
                Self::DEFAULT_AUTHENTICATION_CACHE_SUFFIX,
                if instance_number > 0 {
                    instance_number.to_string()
                } else {
                    "".to_string()
                }
            ),
            authentication_cache: OnceLock::new(),
            authenticating_realm_support: None,
            caching_realm: Default::default(),
            authentication_token_type: Default::default(),
        };

        if let Some(cache_manager) = cache_manager {
            authenticating_realm
                .caching_realm
                .set_cache_manager(cache_manager);
        }

        if let Some(credentials_matcher) = credentials_matcher {
            authenticating_realm.set_credentials_matcher(credentials_matcher);
        }
        authenticating_realm
    }

    /// Creates a realm that matches credentials with the given matcher and has
    /// no cache manager.
    ///
    /// # Arguments
    ///
    /// * `credentials_matcher` - The matcher of a login.
    pub fn from_credentials_matcher<T: CredentialsMatcher + 'static>(
        credentials_matcher: T,
    ) -> Self {
        Self::new(None, Some(Arc::new(credentials_matcher)))
    }

    /// Returns the matcher of the realm, when one is configured.
    ///
    /// A realm without a matcher refuses every login with
    /// [`AuthenticationError::Custom`], because no submitted credential can be
    /// verified against the stored one.
    pub fn get_credentials_matcher(&self) -> Option<&dyn CredentialsMatcher> {
        self.credentials_matcher.as_deref()
    }

    /// Sets the matcher that decides whether the submitted credentials are the
    /// stored ones.
    ///
    /// # Arguments
    ///
    /// * `credentials_matcher` - The matcher of a login.
    pub fn set_credentials_matcher(&mut self, credentials_matcher: Arc<dyn CredentialsMatcher>) {
        self.credentials_matcher = Some(credentials_matcher);
    }

    /// Returns the name of the token type the realm reads, when one is set.
    ///
    /// The name is recorded for the caller of the realm; it takes no part in
    /// Returns whether the realm was told which token type it reads.
    pub fn authentication_token_type_is_set(&self) -> bool {
        self.authentication_token_type.is_some()
    }

    /// Sets the token type the realm reads, so that a configuration of several
    /// realms only asks this one about the tokens it understands.
    ///
    /// A realm that was told no type reads every token, which is what a
    /// single-realm configuration wants.
    ///
    /// # Arguments
    ///
    /// * `T` - The type of the token the realm reads.
    pub fn set_authentication_token_type<T>(&mut self)
    where
        T: AuthenticationToken + 'static,
    {
        self.authentication_token_type = Some(std::any::TypeId::of::<T>());
    }

    /// Returns the cache of the authentication info of a token, when one has
    /// been built.
    ///
    /// The cache is built the first time a lookup needs one, so a realm that has
    /// not authenticated yet answers `None` even when caching is on.
    pub fn get_authentication_cache(&self) -> Option<&AuthenticationCache> {
        self.authentication_cache.get()
    }

    /// Installs the cache the realm answers its authentication questions from.
    ///
    /// An installed cache is read before the cache manager is asked, and it is
    /// read even when caching is switched off, so a caller that installs one
    /// decides what the realm reads. A cache that is already installed is kept:
    /// the first one wins, and a later call is ignored.
    ///
    /// # Arguments
    ///
    /// * `authentication_cache` - The cache to use instead of the one the cache
    ///   manager of the realm would build.
    pub fn set_authentication_cache(&mut self, authentication_cache: AuthenticationCache) {
        let _ = self.authentication_cache.set(authentication_cache);
    }

    /// Returns the name the realm asks its cache manager for.
    pub fn get_authentication_cache_name(&self) -> &str {
        &self.authentication_cache_name
    }

    /// Sets the name the realm asks its cache manager for.
    ///
    /// A name set here survives a later
    /// [`AuthenticatingRealm::set_name`], because that method only renames a
    /// cache that still carries the default name.
    ///
    /// # Arguments
    ///
    /// * `authentication_cache_name` - The name of the cache of this realm.
    pub fn set_authentication_cache_name(&mut self, authentication_cache_name: &str) {
        self.authentication_cache_name = authentication_cache_name.to_string();
    }

    /// Returns whether the realm caches the authentication info of a token.
    ///
    /// Caching needs both the switch of this realm and the switch of the
    /// [`CachingRealm`] beneath it, so the answer is `false` when either one is
    /// off.
    pub fn is_authentication_caching_enabled(&self) -> bool {
        self.authentication_caching_enabled && self.caching_realm.is_caching_enabled()
    }

    /// Turns the cache of the authentication info of a token on or off.
    ///
    /// Turning it on turns the cache of the [`CachingRealm`] beneath it on as
    /// well, because the cache manager of that realm is what builds the entries.
    ///
    /// # Arguments
    ///
    /// * `authentication_caching_enabled` - Whether the realm keeps the info it
    ///   read.
    pub fn set_authentication_caching_enabled(&mut self, authentication_caching_enabled: bool) {
        self.authentication_caching_enabled = authentication_caching_enabled;
        if authentication_caching_enabled {
            self.caching_realm.set_caching_enabled(true);
        }
    }

    /// Sets the name of the realm, and renames its authentication cache with
    /// it when that cache still carries the default name.
    ///
    /// # Arguments
    ///
    /// * `name` - The name the realm reports.
    pub fn set_name(&mut self, name: &str) {
        self.caching_realm.set_name(name);

        if self
            .authentication_cache_name
            .starts_with(std::any::type_name::<Self>())
        {
            self.authentication_cache_name =
                format!("{}{}", name, Self::DEFAULT_AUTHENTICATION_CACHE_SUFFIX);
        }
    }

    /// Returns the cached authentication info of the token, when the realm
    /// caches and holds an entry for its principal.
    ///
    /// # Arguments
    ///
    /// * `token` - What the user presented; its principal is the key.
    pub(crate) fn get_cached_authentication_info(
        &self,
        token: &dyn AuthenticationToken,
    ) -> Option<Box<dyn AuthenticationInfo>> {
        let mut info = None;
        let cache = self.get_available_authentication_cache();
        if let Some(cache) = cache {
            trace!("Attempting to retrieve the AuthenticationInfo from cache.");

            let key = self.get_authentication_cache_key_from_token(token);
            info = cache.get(&key.to_string()).map(|a| a.value().clone());

            if let Some(info) = info.as_deref() {
                trace!("Found cached AuthenticationInfo for key [{}]", info);
            } else {
                trace!("No AuthenticationInfo found in cache for key [{}]", key);
            }
        }

        info
    }

    /// Stores the authentication info of the token, so the next login of the
    /// same principal skips the lookup in the store.
    ///
    /// The method does nothing when caching is off, and nothing when no cache
    /// can be built because the realm has no cache manager.
    ///
    /// # Arguments
    ///
    /// * `token` - What the user presented; its principal is the key.
    /// * `info` - The info the realm read for that token.
    pub(crate) fn cache_authentication_info_if_possible(
        &self,
        token: &dyn AuthenticationToken,
        info: Box<dyn AuthenticationInfo>,
    ) {
        if !self.is_authentication_caching_enabled() {
            debug!(
                "AuthenticationInfo caching is disabled for info [{}].  Submitted token: [{}].",
                info, token
            );
            return;
        }

        let cache = self.get_available_authentication_cache();
        let key = self
            .get_authentication_cache_key_from_token(token)
            .to_string();

        trace!(
            "Cached AuthenticationInfo for continued authentication.  key=[{}], value=[{}].",
            key, info
        );

        if let Some(cache) = cache {
            cache.insert(key, info);
        }
    }

    fn get_authentication_cache_key_from_token(&self, token: &dyn AuthenticationToken) -> AnyValue {
        token.get_principal()
    }

    fn get_authentication_cache_key_from_principals(
        &self,
        principals: &dyn PrincipalCollection,
    ) -> AnyValue {
        self.caching_realm.get_available_principal(principals)
    }

    fn get_available_authentication_cache(&self) -> Option<&AuthenticationCache> {
        let mut cache = self.get_authentication_cache();
        let authc_caching_enabled = self.is_authentication_caching_enabled();

        if cache.is_none() && authc_caching_enabled {
            cache = self.get_authentication_cache_lazy();
        }

        cache
    }

    fn get_authentication_cache_lazy(&self) -> Option<&AuthenticationCache> {
        if self.authentication_cache.get().is_some() {
            return self.authentication_cache.get();
        }

        trace!("No authenticationCache instance set.  Checking for a cacheManager...");

        let cache_manager = self.caching_realm.get_cache_manager()?;
        let cache_name = self.get_authentication_cache_name();
        debug!(
            "CacheManager [{}] configured.  Building authentication cache '{}'",
            cache_manager, cache_name
        );

        let cache = AuthenticationCache::new();

        // A cache manager that already holds entries of this cache seeds it, so
        // the authentication of a previous request is reused.
        if let Some(caches) = cache_manager.get_cache(cache_name) {
            for (key, value) in caches {
                if let Some(info) = value.to_value::<Box<dyn AuthenticationInfo>>() {
                    cache.insert(key.clone(), info.clone());
                }
            }
        }

        let _ = self.authentication_cache.set(cache);

        self.authentication_cache.get()
    }

    fn assert_credentials_match(
        &self,
        token: &dyn AuthenticationToken,
        info: &dyn AuthenticationInfo,
    ) -> Result<(), AuthenticationError> {
        let cm = self.get_credentials_matcher();
        if let Some(cm) = cm {
            if !cm.do_credentials_match(token, info) {
                let msg = format!(
                    "Submitted credentials for token [{token}] did not match the expected credentials."
                );
                return Err(AuthenticationError::Custom(msg));
            }
        } else {
            return Err(AuthenticationError::Custom(
                "A CredentialsMatcher must be configured in order to verify
                    credentials during authentication.  If you do not wish for credentials to be examined, you
                    can configure an AllowAllCredentialsMatcher instance.".to_string() )
            );
        };

        Ok(())
    }

    /// Builds the cache of the realm when caching is on, and then initialises
    /// the source of its accounts, so both are ready before the first login is
    /// served.
    ///
    /// # Arguments
    ///
    /// * `authenticating_realm_support` - The source of the accounts to
    ///   initialise, when the realm has one.
    pub async fn init(
        &self,
        authenticating_realm_support: Option<&mut dyn AuthenticatingRealmSupport>,
    ) {
        self.get_available_authentication_cache();

        if let Some(authenticating_realm_support) = authenticating_realm_support {
            authenticating_realm_support.on_init().await;
        }
    }

    /// Removes the cached authentication info of the principals, so the next
    /// login of that identity reads the account again.
    ///
    /// A collection that names no principal names no entry, so nothing is
    /// removed for it. The method also does nothing when the realm holds no
    /// cache.
    ///
    /// # Arguments
    ///
    /// * `principals` - The principals whose entry is dropped.
    pub fn clear_cached_authentication_info(&self, principals: &dyn PrincipalCollection) {
        if !principals.is_empty() {
            let key = self.get_authentication_cache_key_from_principals(principals);
            match self.get_available_authentication_cache() {
                Some(cache) => {
                    cache.remove(&key.to_string());
                }
                None => return,
            }
        }
    }
}

impl Default for AuthenticatingRealm {
    fn default() -> Self {
        Self::new(None, None)
    }
}

#[async_trait]
impl Realm for AuthenticatingRealm {
    fn name(&self) -> &str {
        self.caching_realm.name()
    }

    fn supports(&self, token: &dyn AuthenticationToken) -> bool {
        // A realm that was told the name of a token type reads that type only.
        // A realm that was told nothing reads every token, which is the
        // permissive default of a configuration that has one realm.
        match self.authentication_token_type {
            Some(token_type) => (token as &dyn std::any::Any).type_id() == token_type,
            None => true,
        }
    }

    async fn authentication_info(
        &self,
        token: &dyn AuthenticationToken,
    ) -> Option<Box<dyn AuthenticationInfo>> {
        let mut info = self.get_cached_authentication_info(token);

        if let Some(info) = info.as_ref() {
            debug!(
                "Using cached authentication info [{}] to perform credentials matching.",
                info
            );
        } else {
            if let Some(authenticating_realm_support) = self.authenticating_realm_support {
                info = authenticating_realm_support
                    .do_get_authentication_info(token)
                    .await;
            }
            if let Some(info) = info.as_ref() {
                debug!(
                    "Looked up AuthenticationInfo [{}] from doGetAuthenticationInfo",
                    info
                );
            }

            if let Some(info) = info.as_ref() {
                self.cache_authentication_info_if_possible(token, info.clone());
            }
        }

        if let Some(info) = info.as_deref() {
            if let Err(error) = self.assert_credentials_match(token, info) {
                debug!("Authentication credentials were rejected: {error}");
                return None;
            }
        } else {
            debug!(
                "No AuthenticationInfo found for submitted AuthenticationToken [{}].  Returning null.",
                token
            );
        }

        info
    }
}

impl Required<CachingRealm> for AuthenticatingRealm {
    fn get_object(&self) -> &CachingRealm {
        &self.caching_realm
    }

    fn get_mut_object(&mut self) -> &mut CachingRealm {
        &mut self.caching_realm
    }
}

impl LogoutAware for AuthenticatingRealm {
    fn on_logout(&self, principals: &dyn PrincipalCollection) {
        if self.caching_realm.clear_cache(principals) {
            self.do_clear_cache(principals);
        }
    }
}

impl CachingRealmSupport for AuthenticatingRealm {
    fn after_cache_manager_set(&mut self) {
        self.get_available_authentication_cache();
    }

    fn do_clear_cache(&self, principals: &dyn PrincipalCollection) {
        self.clear_cached_authentication_info(principals);
    }
}

/// The source of the accounts of an [`AuthenticatingRealm`].
///
/// A realm that verifies credentials but keeps its users in a table, a
/// directory or a remote service implements this trait and hands itself to the
/// realm. The realm reads the account through
/// [`AuthenticatingRealmSupport::do_get_authentication_info`], caches the
/// answer, and compares the credentials itself with its
/// [`CredentialsMatcher`], so every realm verifies a login the same way.
#[async_trait]
pub trait AuthenticatingRealmSupport: Send + Sync {
    /// Runs once, when the realm is initialised and before the first login is
    /// served. The default implementation does nothing.
    async fn on_init(&self) {}

    /// Returns the authentication info of the account the token names, or
    /// `None` when the realm holds no such account.
    ///
    /// The credentials of the answer are the stored ones; the realm compares
    /// them with the submitted ones and refuses the login on a mismatch. An
    /// account the realm knows but refuses — disabled, locked, its credentials
    /// expired — is reported by returning `None` here only when the realm also
    /// overrides [`Realm::authenticate`]; otherwise the caller cannot tell the
    /// refusal from an unknown account.
    ///
    /// # Arguments
    ///
    /// * `token` - What the user presented.
    async fn do_get_authentication_info(
        &self,
        token: &dyn AuthenticationToken,
    ) -> Option<Box<dyn AuthenticationInfo>>;
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use next_web_core::{any::AnyValue, async_trait};

    use super::{AuthenticatingRealm, AuthenticatingRealmSupport};
    use crate::core::{
        authc::{
            authentication_info::AuthenticationInfo, authentication_token::AuthenticationToken,
            credential::simple_credentials_matcher::SimpleCredentialsMatcher,
            simple_authentication_info::SimpleAuthenticationInfo,
            username_password_token::UsernamePasswordToken,
        },
        realm::Realm,
        subject::{
            principal_collection::PrincipalCollection,
            simple_principal_collection::SimplePrincipalCollection,
        },
    };

    struct AccountSupport;

    #[async_trait]
    impl AuthenticatingRealmSupport for AccountSupport {
        async fn do_get_authentication_info(
            &self,
            _token: &dyn AuthenticationToken,
        ) -> Option<Box<dyn AuthenticationInfo>> {
            let principals: Arc<dyn PrincipalCollection> =
                Arc::new(SimplePrincipalCollection::from_primary(
                    AnyValue::String("root".to_string()),
                    "test",
                ));

            Some(Box::new(SimpleAuthenticationInfo::new(
                principals,
                Some(AnyValue::String("correct-password".to_string())),
            )))
        }
    }

    static ACCOUNT: AccountSupport = AccountSupport;

    fn realm() -> AuthenticatingRealm {
        let mut realm =
            AuthenticatingRealm::from_credentials_matcher(SimpleCredentialsMatcher::default());
        realm.authenticating_realm_support = Some(&ACCOUNT);
        realm
    }

    fn token(password: &str) -> UsernamePasswordToken {
        UsernamePasswordToken::new("root".to_string(), password.to_string(), false, None)
    }

    #[tokio::test]
    async fn an_incorrect_password_is_rejected_without_panicking() {
        let info = realm().authentication_info(&token("wrong-password")).await;

        assert!(info.is_none());
    }

    #[tokio::test]
    async fn a_correct_password_returns_authentication_info() {
        let info = realm()
            .authentication_info(&token("correct-password"))
            .await;

        assert!(info.is_some());
    }
}
