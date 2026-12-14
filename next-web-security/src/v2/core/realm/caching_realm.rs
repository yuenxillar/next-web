//! Shiro's `CachingRealm`: the base of the realms that cache, holding the
//! caching switch, the name and the cache manager a realm is configured with.

use std::sync::atomic::{AtomicU32, Ordering};

use next_web_core::any::AnyValue;
use tracing::trace;

/// Numbers the realms so two of them do not share a cache name.
static INSTANCE_COUNT: AtomicU32 = AtomicU32::new(0);

use crate::core::{
    cache::{
        cache_manager::CacheManager, cache_manager_aware::CacheManagerAware,
        default_cache_manager::DefaultCacheManager,
    },
    subject::principal_collection::PrincipalCollection,
};

/// The base of the realms: the name, the cache manager and the switch a realm
/// caches with.
///
/// It is not a realm of its own and authenticates nothing; it exists to be
/// embedded in [`AuthenticatingRealm`] and [`AuthorizingRealm`], which read its
/// switch before they touch a cache and build that cache from its manager.
/// Caching starts on, and a realm that was given no manager answers with no cache
/// until one arrives.
///
/// [`AuthenticatingRealm`]: crate::core::realm::authenticating_realm::AuthenticatingRealm
/// [`AuthorizingRealm`]: crate::core::realm::authorizing_realm::AuthorizingRealm
#[derive(Clone)]
pub struct CachingRealm<T = DefaultCacheManager> {
    name: String,
    cache_manager: Option<T>,
    caching_enabled: bool,
}

impl<T> CachingRealm<T> {
    /// Turns the cache of the realm on or off.
    ///
    /// The switch stops the reads and the writes of the realm that embeds this
    /// one; it does not drop the entries that are already there, so turning it
    /// back on serves them again.
    ///
    /// # Arguments
    ///
    /// * `enabled` - Whether the realm caches.
    pub fn set_caching_enabled(&mut self, enabled: bool) {
        self.caching_enabled = enabled;
    }

    /// Returns the name of the realm that embeds this type.
    ///
    /// A realm reports it as its own name, which is the name its principals are
    /// grouped under and the name a refusal quotes.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Sets the name of the realm that embeds this type.
    ///
    /// # Arguments
    ///
    /// * `name` - The name of the realm that embeds this type.
    pub fn set_name(&mut self, name: &str) {
        self.name = name.to_string();
    }

    /// Returns whether the realm caches.
    pub fn is_caching_enabled(&self) -> bool {
        self.caching_enabled
    }

    /// Returns whether the principals name no account.
    ///
    /// # Arguments
    ///
    /// * `principals` - The principals of the subject.
    pub fn is_empty(&self, principals: &dyn PrincipalCollection) -> bool {
        principals.is_empty()
    }

    /// Returns the cache manager of the realm, when one is configured.
    pub fn get_cache_manager(&self) -> Option<&T> {
        self.cache_manager.as_ref()
    }

    /// Returns whether the principals name an account whose entries the realm
    /// that owns the cache should drop.
    ///
    /// The method removes nothing itself: the realm that holds the entries reads
    /// this answer and then clears its own. An empty collection names no
    /// account, so the answer is `false` and the logout of an anonymous subject
    /// leaves every entry alone.
    ///
    /// # Arguments
    ///
    /// * `principals` - The principals of the subject that is logging out.
    pub fn clear_cache(&self, principals: &dyn PrincipalCollection) -> bool {
        if !principals.is_empty() {
            trace!(
                "The realm has a cache to clear for the principals [{}].",
                principals.to_string()
            );
            return true;
        }

        false
    }

    /// Returns the principal a cache entry is keyed by.
    ///
    /// # Arguments
    ///
    /// * `principals` - The principals of the subject.
    pub fn get_available_principal(&self, principals: &dyn PrincipalCollection) -> AnyValue {
        match principals.get_primary_principal() {
            Some(principal) => principal.clone(),
            None => AnyValue::Null,
        }
    }
}

// A caching realm is the base class of the realms, not a realm of its own: it
// holds the name and the cache manager the realm that extends it caches with, so
// it authenticates nothing.

impl<T> CacheManagerAware<T> for CachingRealm<T>
where
    T: CacheManager,
{
    fn set_cache_manager(&mut self, cache_manager: T) {
        self.cache_manager = Some(cache_manager);
        // self.after_cache_manager_set();
    }
}

impl Default for CachingRealm {
    fn default() -> Self {
        Self {
            name: format!(
                "{}_{}",
                std::any::type_name::<Self>(),
                INSTANCE_COUNT.load(Ordering::Relaxed)
            ),
            cache_manager: None,
            caching_enabled: true,
        }
    }
}

/// The realm-side half of the cache of a [`CachingRealm`].
///
/// The base type holds the manager and the switch; this trait is what the realm
/// that embeds it runs when a manager arrives and when a subject logs out, so
/// each realm drops the entries it owns and nothing else.
pub trait CachingRealmSupport: Send + Sync {
    /// Runs after the realm was given a cache manager, so it can build its
    /// caches from the new source while it still holds the realm.
    fn after_cache_manager_set(&mut self);

    /// Drops the entries of the principal from every cache of the realm.
    ///
    /// # Arguments
    ///
    /// * `principals` - The principals of the subject that is logging out.
    fn do_clear_cache(&self, principals: &dyn PrincipalCollection);
}
