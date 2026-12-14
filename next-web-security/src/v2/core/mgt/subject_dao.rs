//! Shiro's `SubjectDAO`: the store that keeps the state of a subject where it
//! outlives the call that created it.

use crate::core::session::SessionError;
use next_web_core::async_trait;

#[cfg(not(feature = "web"))]
use crate::core::subject::Subject;
#[cfg(feature = "web")]
use crate::web::subject::web_subject::WebSubject;

/// Stores the state of a subject where it outlives the call.
///
/// The tree without the web integration keeps that state in the session of the
/// subject; the web integration does the same, through the subject of the web
/// call. Both need the session, so both variants of the trait are asynchronous.
#[cfg(not(feature = "web"))]
#[async_trait]
pub trait SubjectDAO
where
    Self: Send + Sync,
{
    /// Writes the identity and the authentication state of the subject into its
    /// session.
    ///
    /// A value that is already stored is left as it is, so a save of an
    /// unchanged subject costs no write; an identity the subject no longer
    /// serves is removed rather than left behind.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject to store.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when the session refuses the write.
    async fn save(&self, subject: &dyn Subject) -> Result<(), SessionError>;

    /// Removes the identity and the authentication state of the subject from its
    /// session, which is what a logout does.
    ///
    /// A subject without a session holds no stored state, so the call succeeds
    /// without doing anything.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject whose state is removed.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when the session refuses the removal.
    async fn delete(&self, subject: &dyn Subject) -> Result<(), SessionError>;
}

/// The store of the state of a web subject, for an application with the web
/// integration.
///
/// It is the same contract as the core variant; the subject it stores is the one
/// that also carries the request and the response of its call.
#[cfg(feature = "web")]
#[async_trait]
pub trait SubjectDAO
where
    Self: Send + Sync,
{
    /// Writes the identity and the authentication state of the web subject into
    /// its session.
    ///
    /// A value that is already stored is left as it is, so a save of an
    /// unchanged subject costs no write; an identity the subject no longer
    /// serves is removed rather than left behind.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject to store.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when the session refuses the write.
    async fn save(&self, subject: &dyn WebSubject) -> Result<(), SessionError>;

    /// Removes the identity and the authentication state of the web subject from
    /// its session, which is what a logout does.
    ///
    /// A subject without a session holds no stored state, so the call succeeds
    /// without doing anything.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject whose state is removed.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when the session refuses the removal.
    async fn delete(&self, subject: &dyn WebSubject) -> Result<(), SessionError>;
}
