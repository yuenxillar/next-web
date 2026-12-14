//! Shiro's `DefaultNativeSessionManager`: the listeners and the event bus that
//! every manager shares.
//!
//! It owns no session store. It is the part of a manager that knows who to tell
//! when a session starts, stops, or expires, and the validating manager derefs to
//! it so that the listeners of a deployment are reachable through the manager.

use next_web_core::any::AnyValue;

use crate::core::event::event_bus::EventBus;
use crate::core::event::event_bus_aware::EventBusAware;
use crate::core::event::support::default_event_bus::DefaultEventBus;

use crate::core::session::mgt::immutable_proxied_session::ImmutableProxiedSession;
use crate::core::session::session_listener::SessionListener;
use crate::core::session::{Session, SessionError};
use std::sync::Arc;

/// The part of a manager that notifies listeners and publishes events.
///
/// It holds the list of [`SessionListener`] values and an optional event bus; a
/// manager that derefs to it notifies through it, so a deployment configures its
/// listeners once on the manager it uses.
#[derive(Clone)]
pub struct DefaultNativeSessionManager {
    event_bus: Option<Arc<dyn EventBus>>,
    listeners: Vec<Arc<dyn SessionListener>>,
}

impl DefaultNativeSessionManager {
    /// The idle timeout every session starts with: thirty minutes, in
    /// milliseconds.
    ///
    /// It matches Apache Shiro's `DEFAULT_GLOBAL_SESSION_TIMEOUT`.
    pub const DEFAULT_GLOBAL_SESSION_TIMEOUT: i32 = 1800000;

    /// Replaces the listeners notified of every session event.
    ///
    /// The listeners are called in the order they are given, and the list is used
    /// as it is: setting it again replaces every listener set before.
    ///
    /// # Arguments
    ///
    /// * `listeners` - The listeners of the manager.
    pub fn set_session_listeners(&mut self, listeners: Vec<Arc<dyn SessionListener>>) {
        self.listeners = listeners;
    }

    /// Returns the listeners notified of every session event.
    pub fn get_session_listeners(&self) -> &Vec<Arc<dyn SessionListener>> {
        &self.listeners
    }

    /// Returns the bus session events are published to, when one was set.
    pub fn get_event_bus(&self) -> Option<&Arc<dyn EventBus>> {
        self.event_bus.as_ref()
    }

    /// Publishes an event on the bus, when one was set.
    ///
    /// Without a bus the call is a no-op, so a manager publishes without checking
    /// whether its deployment configured one.
    ///
    /// # Arguments
    ///
    /// * `event` - The event to publish.
    pub fn publish_event(&self, event: AnyValue) {
        if let Some(event_bus) = self.event_bus.as_ref() {
            event_bus.publish(event);
        }
    }

    /// Tells every listener that a session started.
    ///
    /// # Arguments
    ///
    /// * `session` - The session that started.
    pub fn notify_start(&self, session: &dyn Session) {
        for listener in self.listeners.iter() {
            listener.on_start(session);
        }
    }

    /// Tells every listener that a session stopped.
    ///
    /// The session is wrapped once, so every listener sees the same read-only
    /// view; the listeners cannot change a session that is on its way out.
    ///
    /// # Arguments
    ///
    /// * `session` - The session that stopped.
    pub fn notify_stop(&self, session: Arc<dyn Session>) {
        let for_notification = self.before_invalid_notification(session);
        for listener in self.listeners.iter() {
            listener.on_stop(&for_notification);
        }
    }

    /// Tells every listener that a session expired.
    ///
    /// The session is wrapped once, so every listener sees the same read-only
    /// view; the listeners cannot change a session that is on its way out.
    ///
    /// # Arguments
    ///
    /// * `session` - The session that expired.
    pub fn notify_expiration(&self, session: Arc<dyn Session>) {
        let for_notification = self.before_invalid_notification(session);
        for listener in self.listeners.iter() {
            listener.on_expiration(&for_notification);
        }
    }

    /// Returns the read-only view of a session that is about to be reported as
    /// stopped or expired.
    ///
    /// Every write on the returned value fails with [`SessionError::Invalid`],
    /// which is what keeps a listener from reviving a session the manager has
    /// already given up.
    ///
    /// # Arguments
    ///
    /// * `session` - The session to wrap.
    pub fn before_invalid_notification(
        &self,
        session: Arc<dyn Session>,
    ) -> ImmutableProxiedSession {
        ImmutableProxiedSession::new(session)
    }

    /// Sets the timeout of the session to the default global timeout.
    ///
    /// Called when a session is created, so every session of the deployment starts
    /// from the same idle limit instead of whatever its factory chose.
    ///
    /// # Arguments
    ///
    /// * `session` - The session to set the timeout of.
    ///
    /// # Errors
    ///
    /// Returns the error of a session that cannot be written.
    pub async fn apply_global_session_timeout(
        &self,
        session: &dyn Session,
    ) -> Result<(), SessionError> {
        session
            .set_timeout(Self::DEFAULT_GLOBAL_SESSION_TIMEOUT as i64)
            .await
    }
}

impl EventBusAware<DefaultEventBus> for DefaultNativeSessionManager {
    fn set_event_bus(&mut self, event_bus: DefaultEventBus) {
        self.event_bus = Some(Arc::new(event_bus));
    }
}

impl Default for DefaultNativeSessionManager {
    fn default() -> Self {
        Self {
            event_bus: None,
            listeners: Default::default(),
        }
    }
}
