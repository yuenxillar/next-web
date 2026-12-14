//! Shiro's `SessionValidationScheduler`: the background task that sweeps a
//! session store.
//!
//! A manager that only validates a session when a request presents it leaves an
//! abandoned session in the store until someone comes back. A scheduler calls the
//! sweep on an interval instead, so the store is cleaned without a request.

use next_web_core::{DynClone, clone_trait_object};

/// A background task that sweeps a session store on an interval.
///
/// The trait is cloneable, so a manager can be cloned and keep the scheduler it
/// was given. Enabling a scheduler that already runs must not start a second
/// task, and disabling one that does not run must do nothing.
pub trait SessionValidationScheduler
where
    Self: Send + Sync,
    Self: DynClone,
{
    /// Returns whether the scheduler is running.
    fn is_enabled(&self) -> bool;

    /// Starts the sweep.
    ///
    /// Calling it on a scheduler that already runs is a no-op, so a manager can
    /// call it on every session creation.
    fn enable_session_validation(&self);

    /// Stops the sweep.
    ///
    /// The call takes `&mut self` because a scheduler that owns its task has to
    /// clear it; calling it on a scheduler that does not run is a no-op.
    fn disable_session_validation(&mut self);
}

clone_trait_object!(SessionValidationScheduler);
