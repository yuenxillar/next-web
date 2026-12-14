//! Shiro's `AuthenticatingSecurityManager`: the manager that verifies the
//! credentials of a token.
//!
//! It owns the authenticator above the realm manager: a login is forwarded to the
//! authenticator, and the realms under both are the ones the realm manager holds.
//! Setting the realms again re-points the authenticator at them, which is what
//! Apache Shiro's `afterRealmsSet` does.

use std::{any::Any, sync::Arc};

use next_web_core::{Required, async_trait};

use crate::core::{
    authc::{
        AuthenticationError, authentication_info::AuthenticationInfo,
        authentication_token::AuthenticationToken, authenticator::Authenticator,
        pam::modular_realm_authenticator::ModularRealmAuthenticator,
    },
    cache::{
        cache_manager::CacheManager, cache_manager_aware::CacheManagerAware,
        default_cache_manager::DefaultCacheManager,
    },
    event::{
        event_bus::EventBus, event_bus_aware::EventBusAware,
        support::default_event_bus::DefaultEventBus,
    },
    mgt::realm_security_manager::RealmSecurityManager,
    realm::{Realm, simple_account_realm::SimpleAccountRealm},
    util::destroyable::Destroyable,
};

/// The manager that verifies the credentials of a token.
///
/// It owns the authenticator of the application and the realm manager beneath it.
/// A login is forwarded unchanged, so the strategy of the authenticator — whether
/// only the first realm that supports the token is asked or every one of them —
/// is the strategy of the configured authenticator.
#[derive(Clone)]
pub struct AuthenticatingSecurityManager<
    T = ModularRealmAuthenticator,
    R = SimpleAccountRealm,
    C = DefaultCacheManager,
    B = DefaultEventBus,
> {
    authenticator: T,
    realm_security_manager: RealmSecurityManager<R, C, B>,
}

impl<T, R, C, B> AuthenticatingSecurityManager<T, R, C, B>
where
    T: Authenticator,
{
    /// Returns the authenticator of the application.
    pub fn get_authenticator(&self) -> &T {
        &self.authenticator
    }

    /// Sets the authenticator of the application.
    ///
    /// The realms of the manager are not passed to it here; they arrive the next
    /// time the realms are set, or when
    /// [`AuthenticatingSecurityManager::after_realms_set`] runs.
    ///
    /// # Arguments
    ///
    /// * `authenticator` - The authenticator of the application.
    pub fn set_authenticator(&mut self, authenticator: T) {
        self.authenticator = authenticator;
    }
}

impl<T, R, C, B> AuthenticatingSecurityManager<T, R, C, B>
where
    T: Authenticator + Any,
    R: Realm + CacheManagerAware<C> + EventBusAware<B> + 'static,
    R: Clone,
    C: CacheManager + Clone,
    B: EventBus + Clone,
{
    /// Builds the authenticating manager from its authenticator and the realm
    /// manager beneath it.
    ///
    /// A [`ModularRealmAuthenticator`] is pointed at the realms at once; any other
    /// authenticator holds its own realms and is left alone.
    ///
    /// # Arguments
    ///
    /// * `authenticator` - The authenticator of the application.
    /// * `realm_security_manager` - The manager that holds the realms.
    pub fn new(authenticator: T, realm_security_manager: RealmSecurityManager<R, C, B>) -> Self {
        let mut manager = Self {
            authenticator,
            realm_security_manager,
        };
        manager.after_realms_set();

        manager
    }
}

#[async_trait]
impl<T, R, C, B> Authenticator for AuthenticatingSecurityManager<T, R, C, B>
where
    T: Authenticator,
    R: Send + Sync,
    C: Send + Sync,
    B: Send + Sync,
{
    async fn authenticate(
        &self,
        authentication_token: &dyn AuthenticationToken,
    ) -> Result<Box<dyn AuthenticationInfo>, AuthenticationError> {
        self.authenticator.authenticate(authentication_token).await
    }
}

impl<T, R, C, B> AuthenticatingSecurityManager<T, R, C, B>
where
    T: Authenticator + Any,
    R: Realm + CacheManagerAware<C> + EventBusAware<B> + 'static,
    R: Clone,
    C: CacheManager + Clone,
    B: EventBus + Clone,
{
    /// Hands the new realms to the realm manager and, when the authenticator is a
    /// [`ModularRealmAuthenticator`], to the authenticator as well.
    ///
    /// Only that authenticator is given them: any other one is taken to hold its
    /// own realms and is left untouched.
    pub fn after_realms_set(&mut self) {
        self.realm_security_manager.after_realms_set();
        if let Some(authenticator) =
            (&mut self.authenticator as &mut dyn Any).downcast_mut::<ModularRealmAuthenticator>()
        {
            let realms = self
                .realm_security_manager
                .get_realms()
                .iter()
                .map(|realm| Arc::new(realm.clone()) as Arc<dyn Realm>)
                .collect();
            authenticator.set_realms(realms);
        }
    }
}

impl<T, R, C, B> Destroyable for AuthenticatingSecurityManager<T, R, C, B>
where
    T: Authenticator + Destroyable,
    R: Realm,
    C: CacheManager,
    B: Default + EventBus + Destroyable,
{
    fn destroy(self) {
        self.authenticator.destroy();
        self.realm_security_manager.destroy();
    }
}

impl<T, R, C, B> Required<RealmSecurityManager<R, C, B>>
    for AuthenticatingSecurityManager<T, R, C, B>
where
    T: Authenticator,
    R: Realm + CacheManagerAware<C> + EventBusAware<B>,
    R: Clone,
    C: CacheManager + Clone,
    B: EventBus + Clone,
{
    fn get_object(&self) -> &RealmSecurityManager<R, C, B> {
        &self.realm_security_manager
    }

    fn get_mut_object(&mut self) -> &mut RealmSecurityManager<R, C, B> {
        &mut self.realm_security_manager
    }
}

impl<T, R, C, B> Default for AuthenticatingSecurityManager<T, R, C, B>
where
    T: Default,
    C: Default + CacheManager + EventBusAware<B>,
    R: Default + Realm,
    B: Default + Clone + EventBus,
{
    fn default() -> Self {
        Self {
            authenticator: Default::default(),
            realm_security_manager: Default::default(),
        }
    }
}
