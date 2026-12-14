//! The contract of an event bus.

use std::sync::Arc;

use next_web_core::any::AnyValue;

use crate::core::event::event_listener::EventListener;

/// The bus an application publishes its events on.
///
/// A listener is registered once and is told about every event the bus is given
/// until it is unregistered again, which is how the framework reports a session
/// start, a login, or a cache change to the parts of the application that care.
///
/// A bus of this port delivers an event synchronously, on the thread that
/// published it, so the cost of the listeners is paid by the caller of
/// [`EventBus::publish`] and a listener that blocks holds up the operation that
/// raised the event. Keep a listener short, or hand the work to another thread
/// from inside it.
///
/// Registration takes `&mut self` and publication takes `&self`, so the borrow
/// rules already order the two: a bus of this port cannot be edited while it is
/// publishing.
pub trait EventBus: Send + Sync {
    /// Publishes an event to every registered listener.
    ///
    /// The listeners are called one after another in registration order, on the
    /// thread of the caller. Nothing is caught: a listener that panics unwinds
    /// into the caller and the listeners registered after it do not see the
    /// event.
    ///
    /// # Arguments
    ///
    /// * `event` - The event to publish.
    fn publish(&self, event: AnyValue);

    /// Registers a listener.
    ///
    /// # Arguments
    ///
    /// * `listener` - The listener to tell about the events published from now on.
    fn register(&mut self, listener: Arc<dyn EventListener>);

    /// Unregisters a listener.
    ///
    /// # Arguments
    ///
    /// * `listener` - The listener that is no longer told about the events.
    fn unregister(&mut self, listener: &Arc<dyn EventListener>);
}
