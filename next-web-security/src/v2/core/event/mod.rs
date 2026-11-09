//! The publish/subscribe bus of Shiro.
//!
//! A component publishes an event without knowing who consumes it, which is how
//! a session start or a login reaches the parts of an application that care
//! without either side depending on the other.

/// The contract of a bus that publishes events to its listeners.
pub mod event_bus;
/// The contract of a component that is told the bus of the application.
pub mod event_bus_aware;
/// The contract of a listener.
pub mod event_listener;
/// The in-process bus.
pub mod support;

pub use event_listener::EventListener;
