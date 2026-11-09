//! The caching abstraction of Shiro.
//!
//! Shiro does not implement a cache of its own. It defines the contract a cache
//! manager fills, and the security components ask that manager for a cache by
//! name, so an application can put any store behind it.

/// The contract of a cache manager, and of a cache of typed values.
pub mod cache_manager;
/// The contract of a component that is told the cache manager of the
/// application.
pub mod cache_manager_aware;
/// The cache manager that keeps its caches in the memory of the process.
pub mod default_cache_manager;
