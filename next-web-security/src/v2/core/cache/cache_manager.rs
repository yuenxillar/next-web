//! The contract of a cache manager.
//!
//! Apache Shiro's `org.apache.shiro.cache` package: a security framework has
//! no business implementing a cache, so this module defines the shape the
//! deployment's own cache is wrapped in.

use next_web_core::any::{AnyValue, any_map::AnyMap};
use std::{any::Any, collections::HashMap, fmt::Display};

/// Provides and maintains the lifecycle of the named caches of an application.
///
/// Apache Shiro's `CacheManager`. A Java `CacheManager` creates the cache of a
/// name it does not hold; this port returns [`None`] instead, because the cache
/// is borrowed from the manager and a borrowed value cannot be added behind the
/// caller's back. Ask
/// [`DefaultCacheManager`](crate::core::cache::default_cache_manager::DefaultCacheManager)
/// for a cache through its `get_or_create_cache` when one may be absent.
///
/// Nothing here expires an entry: the entries of the in-memory implementation
/// live as long as the process, so the memory a cache may take is bounded by
/// the deployment, not by this trait. An application that authenticates many
/// distinct principals must size the cache, or replace the manager with one
/// that evicts.
///
/// # Implementing it
///
/// The trait requires [`Display`] and [`Any`] beyond [`Send`] and [`Sync`],
/// because a manager is named in a log line and is downcast to its concrete
/// type by the code that configures it.
pub trait CacheManager: Send + Sync
where
    Self: Display,
    Self: Any,
{
    /// Returns the cache of the given name, when the manager holds one.
    ///
    /// # Arguments
    ///
    /// * `name` - The name the cache was created under, for example
    ///   `authenticationCache`.
    fn get_cache(&self, name: &str) -> Option<&HashMap<String, AnyValue>>;
}

/// Provides the caches of an application as concurrent maps.
///
/// The typed counterpart of [`CacheManager`]: a cache is handed out as an
/// [`AnyMap`] whose keys are `T` and whose values are [`AnyValue`]. The map is
/// shared, so an entry can be written while another thread reads the cache.
///
/// Use this trait where a cache is filled at run time. [`CacheManager`] lends
/// an immutable snapshot of the entries and cannot express a write.
pub trait CacheManagerSupport: Send + Sync
where
    Self: Display,
{
    /// Returns the cache of the given name as a shared map.
    ///
    /// # Arguments
    ///
    /// * `name` - The name the cache was created under.
    fn get_cache_by_type<T>(&self, name: &str) -> Option<&AnyMap<T>>;
}
