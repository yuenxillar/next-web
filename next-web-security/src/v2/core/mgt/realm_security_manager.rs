//! Shiro's `RealmSecurityManager`: the manager that holds the realms of the
//! application.
//!
//! It sits at the bottom of the chain of managers, so it owns the realm list and
//! is where a realm is handed the cache manager and the event bus of the
//! application. A realm that never receives them caches nothing and publishes
//! nothing, which is why the two walk the list together.

use std::ops::{Deref, DerefMut};

use next_web_core::Required;

use crate::core::{
    cache::{
        cache_manager::CacheManager, cache_manager_aware::CacheManagerAware,
        default_cache_manager::DefaultCacheManager,
    },
    event::{
        event_bus::EventBus, event_bus_aware::EventBusAware,
        support::default_event_bus::DefaultEventBus,
    },
    mgt::caching_security_manager::CachingSecurityManager,
    realm::Realm,
    util::destroyable::Destroyable,
};

/// The manager that holds the realms of the application.
///
/// A realm that is set here is handed the cache manager and the event bus of the
/// application when the manager above runs its `after_realms_set`, so it caches
/// with the manager's source and publishes to its bus. A manager starts with no
/// realm, and an empty list is refused rather than accepted.
#[derive(Clone)]
pub struct RealmSecurityManager<R, C = DefaultCacheManager, B = DefaultEventBus> {
    realms: Vec<R>,
    caching_security_manager: CachingSecurityManager<C, B>,
}

impl<R: Realm, C, B> RealmSecurityManager<R, C, B> {
    /// Sets the only realm of the application, replacing the ones that were
    /// there.
    ///
    /// # Arguments
    ///
    /// * `realm` - The realm of the application.
    pub fn set_realm(&mut self, realm: R) {
        self.set_realms(vec![realm]);
    }

    /// Sets the realms of the application, in the order they are asked.
    ///
    /// # Arguments
    ///
    /// * `realms` - The realms of the application, at least one.
    ///
    /// # Panics
    ///
    /// Panics when the list is empty. A manager with no realm cannot authenticate
    /// anyone, so the empty list is refused here instead of turning every later
    /// login into an unknown account.
    pub fn set_realms(&mut self, realms: Vec<R>) {
        assert!(
            realms.len() > 0,
            "Realms collection argument cannot be empty."
        );
        self.realms = realms;
    }
}

impl<R, C, B> RealmSecurityManager<R, C, B>
where
    R: Realm + CacheManagerAware<C> + EventBusAware<B>,
    C: CacheManager + Clone,
    B: EventBus + Clone,
{
    /// Builds the realm manager from the realms of the application and the
    /// caching manager beneath it.
    ///
    /// The realms are given the cache manager and the event bus at once, so they
    /// cache with the manager's source and publish to its bus from the start.
    ///
    /// # Arguments
    ///
    /// * `realms` - The realms of the application, at least one.
    /// * `caching_security_manager` - The manager that holds the cache manager
    ///   and the event bus.
    ///
    /// # Panics
    ///
    /// Panics when the list is empty, the same way
    /// [`RealmSecurityManager::set_realms`] does.
    pub fn new(realms: Vec<R>, caching_security_manager: CachingSecurityManager<C, B>) -> Self {
        assert!(
            !realms.is_empty(),
            "Realms collection argument cannot be empty."
        );

        let mut manager = Self {
            realms,
            caching_security_manager,
        };
        manager.after_realms_set();

        manager
    }

    /// Returns the realms of the application, in the order they are asked.
    pub fn get_realms(&self) -> &Vec<R> {
        &self.realms
    }

    /// Returns the realms for a caller that adds or replaces one in place.
    ///
    /// A realm added through this reference does not receive the cache manager or
    /// the event bus until [`RealmSecurityManager::after_realms_set`] runs, so an
    /// application that adds one calls it afterwards.
    pub fn get_mut_realms(&mut self) -> &mut Vec<R> {
        &mut self.realms
    }

    /// Hands the cache manager and the event bus of the application to every
    /// realm it holds.
    ///
    /// It is what a manager runs after the realm list changes, because a realm
    /// that never receives them caches nothing and publishes nothing.
    pub fn after_realms_set(&mut self) {
        self.apply_cache_manager_to_realms();
        self.apply_event_bus_to_realms();
    }

    /// Hands the cache manager of the application to every realm, and does
    /// nothing when the application has none.
    pub fn apply_cache_manager_to_realms(&mut self) {
        let cache_manager = match self.get_owned_cache_manager() {
            Some(cache_manager) => cache_manager,
            None => return,
        };

        let realms = self.get_mut_realms();

        if !realms.is_empty() {
            for realm in realms {
                realm.set_cache_manager(cache_manager.to_owned());
            }
        }
    }

    /// Hands the event bus of the application to every realm, and does nothing
    /// when the application has none.
    pub fn apply_event_bus_to_realms(&mut self) {
        let event_bus = match self.get_event_bus() {
            Some(event_bus) => event_bus.clone(),
            None => return,
        };

        let realms = self.get_realms();
        if realms.is_empty() {
            return;
        }

        for realm in self.get_mut_realms() {
            realm.set_event_bus(event_bus.clone());
        }
    }
}

impl<R, C> RealmSecurityManager<R, C>
where
    R: Realm + CacheManagerAware<C> + EventBusAware<DefaultEventBus>,
    C: CacheManager + Clone + EventBusAware<DefaultEventBus>,
{
    /// Passes the cache manager the manager was given on to every realm, after
    /// the cache manager itself received the event bus of the manager.
    pub fn after_cache_manager_set(&mut self) {
        self.caching_security_manager.after_cache_manager_set();
        self.apply_cache_manager_to_realms();
    }

    /// Passes the event bus of the manager on, and hands it to every realm.
    ///
    /// The event bus reaches the cache manager first and the realms second, so a
    /// cache event is published by the bus the realms were given.
    pub fn after_event_bus_set(&mut self) {
        self.caching_security_manager.after_event_bus_set();
        self.apply_event_bus_to_realms();
    }
}

impl<R, C, B> Destroyable for RealmSecurityManager<R, C, B>
where
    R: Realm,
    C: CacheManager,
    B: Default + EventBus + Destroyable,
{
    fn destroy(mut self) {
        self.realms.clear();
        self.caching_security_manager.destroy();
    }
}

impl<R, C, B> Required<CachingSecurityManager<C, B>> for RealmSecurityManager<R, C, B>
where
    R: Realm,
    C: CacheManager,
    B: EventBus,
{
    fn get_object(&self) -> &CachingSecurityManager<C, B> {
        &self.caching_security_manager
    }

    fn get_mut_object(&mut self) -> &mut CachingSecurityManager<C, B> {
        &mut self.caching_security_manager
    }
}

impl<R, C, B> Deref for RealmSecurityManager<R, C, B>
where
    R: Realm,
    C: CacheManager,
    B: EventBus,
{
    type Target = CachingSecurityManager<C, B>;

    fn deref(&self) -> &Self::Target {
        &self.caching_security_manager
    }
}

impl<R, C, B> DerefMut for RealmSecurityManager<R, C, B>
where
    R: Realm,
    C: CacheManager,
    B: EventBus,
{
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.caching_security_manager
    }
}

impl<R, C, B> Default for RealmSecurityManager<R, C, B>
where
    R: Realm + Default,
    C: Default + CacheManager + EventBusAware<B>,
    B: Default + Clone + EventBus,
{
    fn default() -> Self {
        Self {
            realms: Default::default(),
            caching_security_manager: Default::default(),
        }
    }
}
