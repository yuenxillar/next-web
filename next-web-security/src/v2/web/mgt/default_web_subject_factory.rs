//! Shiro's `DefaultWebSubjectFactory`: builds the subject of an HTTP call.

use std::sync::Arc;

use crate::core::session::SessionError;
use next_web_core::async_trait;

use crate::{
    core::mgt::subject_factory::SubjectFactory,
    web::{
        mgt::web_security_manager::WebSecurityManager,
        subject::{
            support::web_delegating_subject::WebDelegatingSubject, web_subject::WebSubject,
            web_subject_context::WebSubjectContext,
        },
    },
};

/// Shiro's `DefaultWebSubjectFactory`: builds a [`WebDelegatingSubject`] from a
/// subject context.
///
/// It resolves the principals, the authenticated flag, the host and the session
/// of the context, takes the [`WebSecurityManager`] the context names, and
/// restores the identity the call assumed through `run_as` — which is how a
/// subject that is rebuilt for each request keeps an assumed identity for as
/// long as the session lasts.
///
/// A context that names no security manager yields [`SessionError::Invalid`]: a
/// subject without a manager could answer neither a login nor a permission
/// check.
#[derive(Clone)]
pub struct DefaultWebSubjectFactory;

#[async_trait]
impl SubjectFactory for DefaultWebSubjectFactory {
    async fn create_subject(
        &self,
        context: &dyn WebSubjectContext,
    ) -> Result<Box<dyn WebSubject>, SessionError> {
        let principals = context.resolve_principals().await?;
        let authenticated = context.resolve_authenticated().await?;
        let host = context.resolve_host().await;
        let session = context.resolve_session().cloned();

        let session_enabled = context.is_session_creation_enabled();
        let security_manager: Arc<dyn WebSecurityManager> = context
            .resolve_security_manager()
            .await
            .map(|val| val.clone())
            .ok_or_else(|| {
                SessionError::Invalid(Some("Subject context has no security manager".into()))
            })?;
        let mut subject = WebDelegatingSubject::new(
            principals,
            authenticated,
            host,
            session,
            session_enabled,
            security_manager,
        );
        subject.restore_run_as_identity().await;
        Ok(Box::new(subject))
    }
}

impl Default for DefaultWebSubjectFactory {
    fn default() -> Self {
        Self {}
    }
}
