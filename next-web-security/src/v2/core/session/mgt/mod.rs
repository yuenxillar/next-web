//! Session management: the interfaces an application uses, and their default
//! implementations.
//!
//! Apache Shiro splits the work of a session between a manager, which decides
//! when a session starts and stops, and a store, which keeps it between requests.
//! This module holds both halves: the traits a deployment implements or swaps,
//! and the in-process implementations Shiro ships so that a single-node
//! application needs no configuration.

/// The manager that holds no session store of its own, only the listeners and
/// the event bus every manager notifies.
pub mod default_native_session_manager;
/// The session context an application passes to a manager, backed by a map.
pub mod default_session_context;
/// The manager that owns a session store and ties it to a session factory.
pub mod default_session_manager;
/// The base of a session manager: the scheduler that sweeps a store on an
/// interval, and the validation a request path runs.
pub mod default_validating_session_manager;
/// A session handle that reads the stored session on every call.
pub mod delegating_session;
/// The session store interface and its implementations.
pub mod eis;
/// A session validation scheduler that runs as a task of the async runtime.
pub mod executor_service_session_validation_scheduler;
/// A read-only view of a session, handed to a listener.
pub mod immutable_proxied_session;
/// The manager interface that operates without an HTTP request.
pub mod native_session_manager;
/// What a session is created from: the host, and the values of the request.
pub mod session_context;
/// The interface that mints a new session from a session context.
pub mod session_factory;
/// The top-level manager interface an application starts and finds sessions with.
pub mod session_manager;
/// The sweep of a session store, detached from the manager that owns it.
pub mod session_sweeper;
/// The interface of a background task that sweeps a session store.
pub mod session_validation_scheduler;
/// The session Shiro ships: an in-memory record of times and attributes.
pub mod simple_session;
/// The factory that mints [`simple_session::SimpleSession`] values.
pub mod simple_session_factory;
/// The interface that reports whether a session is still usable.
pub mod validating_session;
/// The interface of a manager that can sweep its own store.
pub mod validating_session_manager;
