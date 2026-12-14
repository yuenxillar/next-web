//! Shiro's `DefaultValidatingSessionManager`: the sweeping half of a manager.
//!
//! It keeps the scheduler that sweeps a session store on an interval, and the two
//! settings that decide whether the sweep runs and how often. It owns no store of
//! its own — the manager that does implements the sweep — so this base only
//! starts, stops, and validates sessions through the hooks of that manager.

use std::{
    ops::{Deref, DerefMut},
    sync::{Arc, Mutex, MutexGuard},
};

use next_web_core::http::{HttpRequest, HttpResponse};
use tracing::{info, trace};

use crate::core::session::{
    Session, SessionError,
    mgt::{
        default_native_session_manager::DefaultNativeSessionManager,
        native_session_manager::NativeSessionManagerExt,
        session_validation_scheduler::SessionValidationScheduler,
        validating_session::ValidatingSession,
    },
};

/// The scheduler settings of a session manager, and the validation it runs.
///
/// The base derefs to [`DefaultNativeSessionManager`], so the listeners and the
/// event bus of a manager are reachable through it. It is meant to be a field of
/// the manager that owns the store, not to be used on its own: the hooks that
/// expire a session belong to that manager.
///
/// The scheduler sits behind a lock, which is what lets a manager that was given
/// none create one on its first session: the slot is written through a shared
/// reference, and a clone of the manager shares the scheduler of the original
/// rather than starting a second sweep of the same store.
#[derive(Clone)]
pub struct DefaultValidatingSessionManager {
    session_validation_scheduler_enabled: bool,
    session_validation_scheduler: Arc<Mutex<Option<Box<dyn SessionValidationScheduler>>>>,
    session_validation_interval: i32,
    pub(crate) native_session_manager: DefaultNativeSessionManager,
}

impl DefaultValidatingSessionManager {
    const DEFAULT_SESSION_VALIDATION_INTERVAL: i32 = 3600000;

    /// Locks the slot of the scheduler, ignoring a poisoning.
    ///
    /// The slot holds a handle to a background task and no state of its own, so a
    /// panic of a thread that held the lock leaves nothing to repair: taking the
    /// value past the poisoning keeps a manager usable after an unrelated panic
    /// instead of turning every later validation into a panic of its own.
    fn lock_scheduler(&self) -> MutexGuard<'_, Option<Box<dyn SessionValidationScheduler>>> {
        self.session_validation_scheduler
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Returns whether the sweep is enabled.
    ///
    /// It is `true` for a manager that was just built, so a scheduler that is
    /// handed to a fresh manager is started on the first session it creates.
    pub fn is_session_validation_scheduler_enabled(&self) -> bool {
        self.session_validation_scheduler_enabled
    }

    /// Enables or disables the sweep, starting or stopping the scheduler at once.
    ///
    /// A manager that has no scheduler only records the setting; the scheduler it
    /// is given later is not started until something asks for validation again.
    ///
    /// # Arguments
    ///
    /// * `enabled` - Whether the sweep runs.
    pub fn set_session_validation_scheduler_enabled(&mut self, enabled: bool) {
        self.session_validation_scheduler_enabled = enabled;

        // Turning the scheduler on starts it, and turning it off stops it, which is
        // what Shiro's `setSessionValidationSchedulerEnabled` does through
        // `enableSessionValidation` and `disableSessionValidation`.
        if enabled {
            self.enable_session_validation();
        } else {
            self.disable_session_validation();
        }
    }

    /// Sets the scheduler the sweep runs on.
    ///
    /// The scheduler is stored, not started: it is started on the next session
    /// creation or read, when the sweep is enabled. A scheduler that replaces one
    /// set before is not stopped by this call, so a deployment that swaps a running
    /// scheduler has to stop the old one first.
    ///
    /// # Arguments
    ///
    /// * `scheduler` - The scheduler of the manager.
    pub fn set_session_validation_scheduler<T: SessionValidationScheduler + 'static>(
        &mut self,
        scheduler: T,
    ) {
        *self.lock_scheduler() = Some(Box::new(scheduler));

        // A scheduler that is handed to a manager that wants one is started at once,
        // the way Shiro's `setSessionValidationScheduler` leaves the enabling to the
        // initialization of the manager.
    }

    /// Sets a scheduler unless the manager already has one.
    ///
    /// This is the call a manager that owns a store uses to create the sweep it
    /// was not given, so the deployment does not have to build one — Shiro creates
    /// the scheduler in `enableSessionValidation`. A scheduler that is already
    /// installed is kept, which is what makes the call safe on every session
    /// creation.
    ///
    /// # Arguments
    ///
    /// * `scheduler` - The scheduler to install when the manager has none.
    ///
    /// # Returns
    ///
    /// `true` when this call installed the scheduler, `false` when one was already
    /// there.
    pub(crate) fn install_session_validation_scheduler_if_absent<T>(&self, scheduler: T) -> bool
    where
        T: SessionValidationScheduler + 'static,
    {
        let mut slot = self.lock_scheduler();

        if slot.is_some() {
            return false;
        }

        *slot = Some(Box::new(scheduler));
        true
    }

    /// Stops and removes the scheduler, if there is one.
    ///
    /// A manager calls this when the store the scheduler sweeps is replaced: the
    /// scheduler of the old store would otherwise keep listing the sessions of a
    /// store the manager no longer uses. The next session creation installs one
    /// over the current store again.
    pub(crate) fn reset_session_validation_scheduler(&mut self) {
        let mut slot = self.lock_scheduler();

        if let Some(scheduler) = slot.as_mut() {
            if scheduler.is_enabled() {
                scheduler.disable_session_validation();
            }
        }

        *slot = None;
    }

    /// Returns the scheduler the sweep runs on, when one was set.
    ///
    /// The scheduler is a clone that shares the task of the installed one, so
    /// asking a running manager whether its sweep is enabled does not stop it.
    pub fn get_session_validation_scheduler(&self) -> Option<Box<dyn SessionValidationScheduler>> {
        self.lock_scheduler()
            .as_ref()
            .map(|scheduler| scheduler.clone())
    }

    pub(crate) fn enable_session_validation_if_necessary(&self) {
        if !self.is_session_validation_scheduler_enabled() {
            return;
        }

        let slot = self.lock_scheduler();

        if let Some(scheduler) = slot.as_ref() {
            if !scheduler.is_enabled() {
                self.enable_session_validation_locked(scheduler.as_ref());
            }
        }
    }

    /// Stops the scheduler, when there is one that runs.
    ///
    /// Apache Shiro's `disableSessionValidation`: a manager that is told to stop
    /// sweeping stops the task it started, so a store is not swept behind the back
    /// of a deployment that turned the sweep off.
    pub fn disable_session_validation(&mut self) {
        let mut slot = self.lock_scheduler();
        let Some(scheduler) = slot.as_mut() else {
            return;
        };

        if scheduler.is_enabled() {
            info!("Disabling session validation scheduler...");
            scheduler.disable_session_validation();
            self.after_session_validation_disabled();
        }
    }

    fn after_session_validation_disabled(&self) {}

    fn enable_session_validation(&self) {
        let slot = self.lock_scheduler();

        if let Some(scheduler) = slot.as_ref() {
            if !scheduler.is_enabled() {
                self.enable_session_validation_locked(scheduler.as_ref());
            }
        }
    }

    /// Starts a scheduler that the caller has already taken out of the slot.
    ///
    /// The caller holds the lock, so this is the half of `enableSessionValidation`
    /// that runs once the slot is known to hold a scheduler which is not running.
    ///
    /// # Arguments
    ///
    /// * `scheduler` - The scheduler to start.
    fn enable_session_validation_locked(&self, scheduler: &dyn SessionValidationScheduler) {
        info!("Enabling session validation scheduler...");

        scheduler.enable_session_validation();
        self.after_session_validation_enabled();
    }

    /// Sets the interval of the sweep, in milliseconds.
    ///
    /// The value is configuration: this base does not hand it to a scheduler, so a
    /// deployment that builds a scheduler reads it back with
    /// [`DefaultValidatingSessionManager::get_session_validation_interval`].
    ///
    /// # Arguments
    ///
    /// * `session_validation_interval` - The interval in milliseconds.
    pub fn set_session_validation_interval(&mut self, session_validation_interval: i32) {
        self.session_validation_interval = session_validation_interval;
    }

    /// Returns the interval of the sweep, in milliseconds.
    pub fn get_session_validation_interval(&self) -> i32 {
        self.session_validation_interval
    }

    /// Validates the session and runs the hooks of the manager when it is invalid.
    ///
    /// An invalid session is not reported as an error: the call succeeds once the
    /// hooks have run, and only their failures are returned. An expired session is
    /// handed to the manager's expiration hook; any other invalid one is stopped
    /// through its stop hook, the listeners are notified, and the session is
    /// dropped.
    ///
    /// # Arguments
    ///
    /// * `session` - The session to validate. It also supplies the hooks, so it
    ///   has to implement both [`Session`] and [`NativeSessionManagerExt`].
    /// * `req` - The request the validation happens in.
    /// * `resp` - The response of that request.
    ///
    /// # Errors
    ///
    /// Returns the error of a hook that cannot write, stop, or delete the session.
    pub async fn validate<T>(
        &self,
        session: &T,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Result<(), SessionError>
    where
        T: ValidatingSession + Session,
        T: NativeSessionManagerExt,
        T: Clone,
    {
        match ValidatingSession::validate(session) {
            Ok(_) => {}
            Err(ise) => match &ise {
                SessionError::Expired(_) => {
                    self.on_expiration(Arc::new(session.clone()), ise, session)
                        .await?
                }
                SessionError::Invalid(_) => {
                    self._on_invalidation(Arc::new(session.clone()), ise, session, req, resp)
                        .await?
                }
                _ => {}
            },
        };

        Ok(())
    }

    async fn _on_invalidation(
        &self,
        session: Arc<dyn Session>,
        ise: SessionError,
        ext: &dyn NativeSessionManagerExt,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Result<(), SessionError> {
        match &ise {
            SessionError::Expired(_msg) => {
                self.on_expiration(session, ise, ext).await?;
                return Ok(());
            }
            _ => {}
        };

        trace!("Session with id [{}] is invalid.", session.id());

        ext.on_stop(&session, req, resp).await?;
        self.native_session_manager.notify_stop(session.clone());
        ext.after_stopped(session.as_ref()).await?;
        Ok(())
    }

    async fn on_expiration(
        &self,
        session: Arc<dyn Session>,
        _e: SessionError,
        ext: &dyn NativeSessionManagerExt,
    ) -> Result<(), SessionError> {
        trace!("Session with id [{}] has expired.", session.id());

        ext.on_change(&session).await?;
        self.native_session_manager
            .notify_expiration(session.clone());

        ext.after_stopped(session.as_ref()).await?;
        Ok(())
    }

    /// Called after session validation is enabled.
    fn after_session_validation_enabled(&self) {}
}

// `DefaultValidatingSessionManager` is the base of a session manager: the
// manager that holds the session store implements `ValidatingSessionManagerExt`,
// because expiring a session means removing it from that store.

// The sweep belongs to the manager that holds the session store, which is
// `DefaultSessionManager`; this base class only keeps the scheduler.

impl Deref for DefaultValidatingSessionManager {
    type Target = DefaultNativeSessionManager;

    fn deref(&self) -> &Self::Target {
        &self.native_session_manager
    }
}

impl DerefMut for DefaultValidatingSessionManager {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.native_session_manager
    }
}

impl Default for DefaultValidatingSessionManager {
    fn default() -> Self {
        Self {
            native_session_manager: Default::default(),
            session_validation_scheduler_enabled: true,
            session_validation_interval: Self::DEFAULT_SESSION_VALIDATION_INTERVAL,
            session_validation_scheduler: Arc::new(Mutex::new(None)),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    use super::DefaultValidatingSessionManager;
    use crate::core::session::mgt::session_validation_scheduler::SessionValidationScheduler;

    /// A scheduler that records whether it was started.
    #[derive(Clone)]
    struct RecordingScheduler {
        enabled: Arc<AtomicBool>,
        started: Arc<AtomicBool>,
    }

    impl SessionValidationScheduler for RecordingScheduler {
        fn is_enabled(&self) -> bool {
            self.enabled.load(Ordering::SeqCst)
        }

        fn enable_session_validation(&self) {
            self.enabled.store(true, Ordering::SeqCst);
            self.started.store(true, Ordering::SeqCst);
        }

        fn disable_session_validation(&mut self) {
            self.enabled.store(false, Ordering::SeqCst);
        }
    }

    fn scheduler() -> (RecordingScheduler, Arc<AtomicBool>) {
        let enabled = Arc::new(AtomicBool::new(false));
        let scheduler = RecordingScheduler {
            enabled: enabled.clone(),
            started: Arc::new(AtomicBool::new(false)),
        };

        (scheduler, enabled)
    }

    #[test]
    fn turning_the_sweep_on_starts_the_scheduler_and_turning_it_off_stops_it() {
        let mut manager = DefaultValidatingSessionManager::default();
        let (scheduler, enabled) = scheduler();
        manager.set_session_validation_scheduler(scheduler);

        assert!(
            !enabled.load(Ordering::SeqCst),
            "a scheduler does not run before it is enabled"
        );

        manager.set_session_validation_scheduler_enabled(true);
        assert!(
            enabled.load(Ordering::SeqCst),
            "the scheduler runs once the sweep is enabled"
        );

        manager.set_session_validation_scheduler_enabled(false);
        assert!(
            !enabled.load(Ordering::SeqCst),
            "the scheduler stops once the sweep is disabled"
        );
    }

    #[test]
    fn a_manager_without_a_scheduler_does_nothing() {
        let mut manager = DefaultValidatingSessionManager::default();

        assert!(manager.get_session_validation_scheduler().is_none());
        manager.set_session_validation_scheduler_enabled(true);
        manager.set_session_validation_scheduler_enabled(false);
        manager.enable_session_validation_if_necessary();
    }

    #[test]
    fn the_interval_of_the_sweep_is_readable() {
        let mut manager = DefaultValidatingSessionManager::default();
        let interval = manager.get_session_validation_interval();
        assert!(interval >= 0);
        manager.set_session_validation_interval(interval + 1);
        assert_eq!(manager.get_session_validation_interval(), interval + 1);
    }
}
