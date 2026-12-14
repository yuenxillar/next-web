//! Shiro's `CachingSecurityManager`: the base of the managers, holding the cache
//! manager and the event bus of the application.
//!
//! It is the layer every manager of the chain is built on, so an application
//! configures a cache and a bus once and the whole chain reads them.

use crate::core::{
    cache::{cache_manager::CacheManager, cache_manager_aware::CacheManagerAware},
    event::{
        event_bus::EventBus, event_bus_aware::EventBusAware,
        support::default_event_bus::DefaultEventBus,
    },
    util::destroyable::Destroyable,
};

/// The base of the managers: the cache manager and the event bus of the
/// application.
///
/// Setting one hands it to the other, so a cache manager that publishes events
/// does it through the bus of the application rather than one of its own. Both
/// start unset, and a manager with neither still answers every question — it just
/// caches nothing and publishes nothing.
#[derive(Clone)]
pub struct CachingSecurityManager<C, B = DefaultEventBus> {
    cache_manager: Option<C>,
    event_bus: Option<B>,
}

impl<C, B> CachingSecurityManager<C, B>
where
    C: CacheManager + Clone,
    B: EventBus,
{
    /// Returns the cache manager of the application, when one is configured.
    pub fn get_cache_manager(&self) -> Option<&C> {
        self.cache_manager.as_ref()
    }

    /// Returns a clone of the cache manager, for a caller that hands it to a
    /// realm or a session manager.
    ///
    /// The clone shares the store of the original, so a write through either one
    /// is visible to the other.
    pub fn get_owned_cache_manager(&self) -> Option<C> {
        self.cache_manager.as_ref().map(Clone::clone)
    }

    /// Returns the event bus of the application, when one is configured.
    pub fn get_event_bus(&self) -> Option<&B> {
        self.event_bus.as_ref()
    }
}

impl<C, B> CachingSecurityManager<C, B>
where
    C: CacheManager + EventBusAware<B>,
    B: EventBus + Clone,
{
    /// Builds the base of the manager chain from the optional cache manager and
    /// the event bus.
    ///
    /// A configured cache manager is given the event bus at once, so it publishes
    /// to the bus of the application from the first event.
    ///
    /// # Arguments
    ///
    /// * `cache_manager` - The cache manager of the application, when it has one.
    /// * `event_bus` - The event bus of the application.
    pub fn new(cache_manager: Option<C>, event_bus: B) -> Self {
        let mut manager = Self {
            cache_manager,
            event_bus: Some(event_bus),
        };
        manager.after_cache_manager_set();

        manager
    }

    /// Passes the event bus of the application to the cache manager it was just
    /// given.
    ///
    /// A cache manager that publishes events has to publish them on the bus of
    /// the application, or a listener of the application never hears them.
    pub fn after_cache_manager_set(&mut self) {
        self.apply_event_bus_to_cache_manager();
    }

    /// Sets the event bus of the application on the cache manager, and does
    /// nothing when either of them is missing.
    pub fn apply_event_bus_to_cache_manager(&mut self) {
        let event_bus = match self.event_bus.as_ref() {
            Some(event_bus) => event_bus,
            None => return,
        };

        let cache_manager = match self.cache_manager.as_mut() {
            Some(cache_manager) => cache_manager,
            None => return,
        };
        cache_manager.set_event_bus(event_bus.clone());
    }

    /// Sets the new event bus on the cache manager, so a bus that is replaced
    /// does not leave the cache publishing to the old one.
    pub fn after_event_bus_set(&mut self) {
        self.apply_event_bus_to_cache_manager();
    }
}

impl<C, B> CacheManagerAware<C> for CachingSecurityManager<C, B>
where
    C: CacheManager + EventBusAware<B>,
    B: EventBus + Clone,
{
    fn set_cache_manager(&mut self, cache_manager: C) {
        self.cache_manager = Some(cache_manager);
        self.after_cache_manager_set();
    }
}

impl<C, B> Destroyable for CachingSecurityManager<C, B>
where
    C: CacheManager,
    B: EventBus + Default,
    B: Destroyable,
{
    fn destroy(mut self) {
        self.cache_manager = None;

        if let Some(event_bus) = self.event_bus.take() {
            event_bus.destroy();
        }

        self.event_bus = Some(Default::default());
    }
}

impl<C, B> EventBusAware<B> for CachingSecurityManager<C, B>
where
    C: CacheManager + EventBusAware<B>,
    B: EventBus + Clone,
{
    fn set_event_bus(&mut self, event_bus: B) {
        self.event_bus = Some(event_bus);
        self.after_event_bus_set();
    }
}

impl<C, B> Default for CachingSecurityManager<C, B>
where
    C: CacheManager + EventBusAware<B>,
    B: Default + Clone + EventBus,
{
    fn default() -> Self {
        let mut manager = Self {
            cache_manager: Default::default(),
            event_bus: Default::default(),
        };

        manager.set_event_bus(Default::default());

        manager
    }
}
