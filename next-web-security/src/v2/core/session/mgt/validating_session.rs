//! Shiro's `ValidatingSession`: a session that can tell whether it is still
//! usable.
//!
//! A session that carries a stop time, an expiry flag, or an idle timeout can be
//! asked directly; the manager that owns the store asks it before it hands the
//! session out, so a caller never receives one that should have been dropped.

use crate::core::session::SessionError;

/// A session that knows whether it may still be used.
///
/// The two methods answer the same question at two levels of detail:
/// [`ValidatingSession::is_valid`] for a caller that only branches, and
/// [`ValidatingSession::validate`] for a caller that needs to report why the
/// session is gone.
pub trait ValidatingSession: Send + Sync {
    /// Returns whether the session may still be used.
    ///
    /// It must not change the session: an implementation that expires a session
    /// on the way out belongs in [`ValidatingSession::validate`].
    fn is_valid(&self) -> bool;

    /// Returns `Ok(())` when the session may still be used, and why it may not
    /// otherwise.
    ///
    /// The error is [`SessionError::Stopped`] for a session that was stopped and
    /// [`SessionError::Expired`] for one that timed out; a session whose idle
    /// timeout cannot be evaluated reports [`SessionError::Invalid`].
    ///
    /// # Errors
    ///
    /// Returns the error of a session that has stopped, expired, or can no longer
    /// be evaluated. The check may mark the session as expired, so a caller that
    /// needs the state afterwards should not assume the call left it unchanged.
    fn validate(&self) -> Result<(), SessionError>;
}
