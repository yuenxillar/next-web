//! The contract of a component that is handed the cache manager of the
//! application.

use crate::core::cache::cache_manager::CacheManager;

/// A component that reads its caches from a cache manager it does not own.
///
/// Apache Shiro's `CacheManagerAware`. The manager is set once, while the
/// application is configured, so one cache serves every component that shares
/// the data instead of each of them keeping a private copy.
///
/// A component that has not been given a manager is expected to work without a
/// cache rather than build one: a second cache of authentication info defeats
/// the point of the first, and a cache the framework does not own is a cache
/// nobody clears on a logout or a password change.
pub trait CacheManagerAware<T: CacheManager> {
    /// Sets the cache manager of the component.
    ///
    /// # Arguments
    ///
    /// * `cache_manager` - The manager the component reads its caches from.
    ///   Setting it again replaces the manager of the previous call.
    fn set_cache_manager(&mut self, cache_manager: T);
}
