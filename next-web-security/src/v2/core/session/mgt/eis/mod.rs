//! Shiro's EIS layer: the session stores and the interface they implement.
//!
//! The name is Shiro's — "enterprise information system" — for the part of the
//! session layer that outlives a request. A store keeps sessions somewhere the
//! next request finds them: in memory of this process, in a cache in front of
//! another store, or in Redis when several processes share them.

/// A store that caches the sessions of another store in memory.
pub mod caching_session_dao;
/// A store that keeps its sessions in the memory of this process.
pub mod memory_session_dao;
/// A store that keeps its sessions in Redis, for several processes.
#[cfg(feature = "v2-redis")]
pub mod redis_session_dao;
/// The interface every session store implements.
pub mod session_dao;
