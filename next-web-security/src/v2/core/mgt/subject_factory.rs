//! Shiro's `SubjectFactory`: the type that turns the context of a call into the
//! subject of that call.

use crate::core::session::SessionError;
use next_web_core::async_trait;

#[cfg(not(feature = "web"))]
use crate::core::subject::Subject;

#[cfg(not(feature = "web"))]
use crate::core::subject::subject_context::SubjectContext;
#[cfg(feature = "web")]
use crate::web::subject::{web_subject::WebSubject, web_subject_context::WebSubjectContext};

/// The factory of the subject of a call.
///
/// A factory is asked once per call. The manager resolves the context first —
/// identity, session, host, security manager — and the factory turns it into the
/// subject the application holds for the rest of the call. A context that names
/// no security manager cannot produce a subject, because the subject answers its
/// authorization questions through one.
#[async_trait]
pub trait SubjectFactory
where
    Self: Send + Sync,
{
    /// Returns the subject the context describes.
    ///
    /// # Arguments
    ///
    /// * `context` - The state the call collected.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when the context cannot be resolved into a
    /// subject; the default factory refuses a context that names no security
    /// manager.
    #[cfg(not(feature = "web"))]
    async fn create_subject(
        &self,
        context: &dyn SubjectContext,
    ) -> Result<Box<dyn Subject>, SessionError>;

    /// Returns the web subject the context describes.
    ///
    /// # Arguments
    ///
    /// * `context` - The state the call collected.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when the context cannot be resolved into a
    /// subject; the web factory refuses a context that names no security
    /// manager.
    #[cfg(feature = "web")]
    async fn create_subject(
        &self,
        context: &dyn WebSubjectContext,
    ) -> Result<Box<dyn WebSubject>, SessionError>;
}
