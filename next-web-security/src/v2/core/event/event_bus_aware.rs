//! The contract of a component that is handed the event bus of the
//! application.

use crate::core::event::event_bus::EventBus;

/// A component that publishes events on a bus it does not own.
///
/// Apache Shiro's `EventBusAware`. The bus is set once, while the application is
/// configured, so every component publishes into the same bus and one listener
/// sees the whole story of a call.
///
/// A component that has not been given a bus has nowhere to publish; it must
/// treat that as "nobody is listening" and carry on, because an event is a
/// notification, not a step of the operation that raised it.
pub trait EventBusAware<T: EventBus>: Send + Sync {
    /// Sets the bus the component publishes on.
    ///
    /// # Arguments
    ///
    /// * `event_bus` - The bus of the application. Setting it again replaces
    ///   the bus of the previous call.
    fn set_event_bus(&mut self, event_bus: T);
}
