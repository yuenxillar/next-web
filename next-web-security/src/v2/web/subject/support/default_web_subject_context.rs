//! Shiro's `DefaultWebSubjectContext`: the context a web subject is built from,
//! backed by a [`DefaultSubjectContext`].

use std::sync::Arc;

use next_web_core::{any::AnyValue, async_trait};

use crate::{
    core::{
        authc::{
            authentication_info::AuthenticationInfo, authentication_token::AuthenticationToken,
        },
        session::{Session, SessionError, SessionId},
        subject::{
            Subject, principal_collection::PrincipalCollection, subject_context::SubjectContext,
            support::default_subject_context::DefaultSubjectContext,
        },
    },
    web::{
        mgt::web_security_manager::WebSecurityManager,
        subject::web_subject_context::WebSubjectContext,
    },
};

/// The context a web subject is built from.
///
/// Every operation is delegated to the [`DefaultSubjectContext`] it wraps, so the
/// principals, the session, the host and the security manager of the call live
/// in one map, and a session identifier learned from the request can be stored
/// beside them.
#[derive(Clone)]
pub struct DefaultWebSubjectContext {
    default_subject_context: DefaultSubjectContext,
}

impl DefaultWebSubjectContext {
    /// Wraps a context of the core layer.
    ///
    /// # Arguments
    ///
    /// * `default_subject_context` - The context that holds the values.
    pub fn new(default_subject_context: DefaultSubjectContext) -> Self {
        Self {
            default_subject_context,
        }
    }
}

impl WebSubjectContext for DefaultWebSubjectContext {}

#[async_trait]
impl SubjectContext for DefaultWebSubjectContext {
    fn get_session_id(&self) -> Option<&SessionId> {
        self.default_subject_context.get_session_id()
    }

    fn set_session_id(&mut self, session_id: SessionId) {
        self.default_subject_context.set_session_id(session_id)
    }

    fn get_subject(&self) -> Option<&dyn Subject> {
        self.default_subject_context.get_subject()
    }

    fn set_subject(&mut self, subject: Box<dyn Subject>) {
        self.default_subject_context.set_subject(subject)
    }

    fn get_principals(&self) -> Option<&Arc<dyn PrincipalCollection>> {
        self.default_subject_context.get_principals()
    }

    async fn resolve_security_manager(&self) -> Option<&Arc<dyn WebSecurityManager>> {
        self.default_subject_context
            .resolve_security_manager()
            .await
    }

    async fn resolve_principals(
        &self,
    ) -> Result<Option<Arc<dyn PrincipalCollection>>, SessionError> {
        self.default_subject_context.resolve_principals().await
    }

    fn set_principals(&mut self, principals: std::sync::Arc<dyn PrincipalCollection>) {
        self.default_subject_context.set_principals(principals)
    }

    fn get_session(&self) -> Option<&Arc<dyn Session>> {
        self.default_subject_context.get_session()
    }

    fn set_session(&mut self, session: std::sync::Arc<dyn Session>) {
        self.default_subject_context.set_session(session)
    }

    fn resolve_session(&self) -> Option<&Arc<dyn Session>> {
        self.default_subject_context.resolve_session()
    }

    fn is_authenticated(&self) -> bool {
        self.default_subject_context.is_authenticated()
    }

    fn set_authenticated(&mut self, authc: bool) {
        self.default_subject_context.set_authenticated(authc)
    }

    fn is_session_creation_enabled(&self) -> bool {
        self.default_subject_context.is_session_creation_enabled()
    }

    fn set_session_creation_enabled(&mut self, enabled: bool) {
        self.default_subject_context
            .set_session_creation_enabled(enabled)
    }

    async fn resolve_authenticated(&self) -> Result<bool, SessionError> {
        self.default_subject_context.resolve_authenticated().await
    }

    fn get_authentication_info(&self) -> Option<&dyn AuthenticationInfo> {
        self.default_subject_context.get_authentication_info()
    }

    fn set_authentication_info(&mut self, info: Box<dyn AuthenticationInfo>) {
        self.default_subject_context.set_authentication_info(info)
    }

    fn get_authentication_token(&self) -> Option<&dyn AuthenticationToken> {
        self.default_subject_context.get_authentication_token()
    }

    fn set_authentication_token(&mut self, token: Box<dyn AuthenticationToken>) {
        self.default_subject_context.set_authentication_token(token)
    }

    fn get_host(&self) -> Option<&str> {
        self.default_subject_context.get_host()
    }

    fn set_host(&mut self, host: String) {
        self.default_subject_context.set_host(host)
    }

    async fn resolve_host(&self) -> Option<String> {
        self.default_subject_context.resolve_host().await
    }

    fn is_empty(&self) -> bool {
        self.default_subject_context.is_empty()
    }

    fn values(&self) -> Vec<(String, AnyValue)> {
        self.default_subject_context.values()
    }
}

impl Default for DefaultWebSubjectContext {
    fn default() -> Self {
        Self {
            default_subject_context: Default::default(),
        }
    }
}
