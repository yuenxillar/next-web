//! Shiro's `DelegatingSubject` for a web call: the subject a request is served
//! as.
//!
//! Every operation is delegated to the core [`DelegatingSubject`], which holds
//! the principals, the session and the security manager; this type adds the
//! request and the response of the call.

use std::sync::Arc;

use next_web_core::any::AnyValue;
use next_web_core::http::{HttpRequest, HttpResponse};
use next_web_core::{Required, async_trait, error::IllegalStateError};

use crate::{
    core::{
        authc::{AuthenticationError, authentication_token::AuthenticationToken},
        authz::authorization_error::AuthorizationError,
        session::{Session, mgt::session_context::SessionContext},
        subject::{
            Subject,
            principal_collection::PrincipalCollection,
            support::delegating_subject::{DelegatingSubject, DelegatingSubjectSupport},
        },
    },
    web::{
        mgt::web_security_manager::WebSecurityManager,
        session::mgt::default_web_session_context::DefaultWebSessionContext,
        subject::web_subject::WebSubject,
    },
};

/// The request attribute a web subject is bound to.
pub const DEFAULT_WEB_DELEGATING_SUBJECT_KEY: &str = "DefaultWebDelegatingSubject";

/// The subject a web call is served as.
///
/// The principals, the authenticated flag, the session and the security manager
/// are kept by the core [`DelegatingSubject`] this type wraps; the request and
/// the response of the call are attached afterwards, when the call is bound to
/// its subject. A subject that has not been attached yet still answers every
/// authorization question — it simply cannot write a cookie.
#[derive(Clone)]
pub struct WebDelegatingSubject {
    delegating_subject: DelegatingSubject,
}

impl WebDelegatingSubject {
    /// Builds the subject of a call.
    ///
    /// # Arguments
    ///
    /// * `principals` - The identities of the subject, when it has any.
    /// * `authenticated` - Whether the identities were proven by a login.
    /// * `host` - The host the subject connected from, when it is known.
    /// * `session` - The session the call was resolved to, when it has one.
    /// * `session_creation_enabled` - Whether the subject may start a session.
    /// * `security_manager` - The manager the subject works through.
    pub fn new(
        principals: Option<Arc<dyn PrincipalCollection>>,
        authenticated: bool,
        host: Option<String>,
        session: Option<Arc<dyn Session>>,
        session_creation_enabled: bool,
        security_manager: Arc<dyn WebSecurityManager>,
    ) -> Self {
        let delegating_subject = DelegatingSubject::new(
            principals,
            authenticated,
            host,
            session,
            session_creation_enabled,
            security_manager,
        );
        Self { delegating_subject }
    }

    /// Builds the context a session of this subject is started from.
    ///
    /// The host of the subject is carried over when it is not empty, so the
    /// session records where the subject came from; the identifier is left to the
    /// manager, which assigns one when the session is created.
    pub fn create_session_context(&self) -> DefaultWebSessionContext {
        let mut wsc = DefaultWebSessionContext::new(Default::default());

        let host = self.delegating_subject.get_host();

        if let Some(host) = host {
            if !host.is_empty() {
                wsc.set_host(host);
            }
        }

        wsc
    }

    /// Returns the manager the subject works through.
    ///
    /// The subject a login builds for this one works through the same manager,
    /// which is what lets the security manager build that subject at all.
    pub fn get_owned_security_manager(&self) -> Arc<dyn WebSecurityManager> {
        self.delegating_subject.get_owned_security_manager()
    }
}

impl WebDelegatingSubject {
    /// Rehydrates an assumed identity from the session of this invocation.
    pub(crate) async fn restore_run_as_identity(&mut self) {
        self.delegating_subject.restore_run_as_identity().await;
    }

    /// Gives the subject the request and the response of its call.
    ///
    /// # Arguments
    ///
    /// * `request` - The snapshot of the request of the call.
    /// * `response` - The response of the call, shared with the filter chain.
    pub fn with_shared_context(
        mut self,
        request: Arc<next_web_core::http::HttpRequestShare>,
        response: Arc<std::sync::Mutex<next_web_core::http::HttpResponseShare>>,
    ) -> Self {
        self.attach_shared_context(request, response);
        self
    }
}

impl WebSubject for WebDelegatingSubject {
    fn request_share(&self) -> Option<&Arc<next_web_core::http::HttpRequestShare>> {
        self.delegating_subject.request_share()
    }

    fn response_share(
        &self,
    ) -> Option<&Arc<std::sync::Mutex<next_web_core::http::HttpResponseShare>>> {
        self.delegating_subject.response_share()
    }

    fn attach_shared_context(
        &mut self,
        request: Arc<next_web_core::http::HttpRequestShare>,
        response: Arc<std::sync::Mutex<next_web_core::http::HttpResponseShare>>,
    ) {
        self.delegating_subject
            .attach_shared_context(request, response);
    }
}

impl DelegatingSubjectSupport for WebDelegatingSubject {
    fn is_session_creation_enabled(&self) -> bool {
        self.delegating_subject.is_session_creation_enabled()
    }
}

#[async_trait]
impl Subject for WebDelegatingSubject {
    async fn get_principal(&self) -> Option<&AnyValue> {
        self.delegating_subject.get_principal().await
    }

    async fn get_principals(&self) -> Option<&Arc<dyn PrincipalCollection>> {
        self.delegating_subject.get_principals().await
    }

    async fn is_authenticated(&self) -> bool {
        self.delegating_subject.is_authenticated().await
    }

    async fn is_remembered(&self) -> bool {
        self.delegating_subject.is_remembered().await
    }

    async fn is_permitted(&self, permission: &str) -> bool {
        self.delegating_subject.is_permitted(permission).await
    }

    async fn is_permitted_all(&self, permissions: &[&str]) -> bool {
        self.delegating_subject.is_permitted_all(permissions).await
    }

    async fn check_permission(&self, permission: &str) -> Result<(), AuthorizationError> {
        self.delegating_subject.check_permission(permission).await
    }

    async fn check_permissions(&self, permissions: &[&str]) -> Result<(), AuthorizationError> {
        self.delegating_subject.check_permissions(permissions).await
    }

    async fn is_permitted_any(&self, permissions: &[&str]) -> bool {
        self.delegating_subject.is_permitted_any(permissions).await
    }

    async fn check_any_permissions(&self, permissions: &[&str]) -> Result<(), AuthorizationError> {
        self.delegating_subject
            .check_any_permissions(permissions)
            .await
    }

    async fn has_role(&self, role: &str) -> bool {
        self.delegating_subject.has_role(role).await
    }

    async fn has_all_roles(&self, roles: &[&str]) -> bool {
        self.delegating_subject.has_all_roles(roles).await
    }

    async fn check_role(&self, role: &str) -> Result<(), AuthorizationError> {
        self.delegating_subject.check_role(role).await
    }

    async fn check_roles(&self, roles: &[&str]) -> Result<(), AuthorizationError> {
        self.delegating_subject.check_roles(roles).await
    }

    async fn has_any_roles(&self, roles: &[&str]) -> bool {
        self.delegating_subject.has_any_roles(roles).await
    }

    async fn check_any_roles(&self, roles: &[&str]) -> Result<(), AuthorizationError> {
        self.delegating_subject.check_any_roles(roles).await
    }

    fn get_session(&self) -> Option<&Arc<dyn Session>> {
        self.delegating_subject.get_session()
    }

    async fn get_session_or_create(
        &mut self,
        create: bool,
    ) -> Result<Option<Arc<dyn Session>>, crate::core::session::SessionError> {
        self.delegating_subject.get_session_or_create(create).await
    }

    async fn login(
        &mut self,
        token: &dyn AuthenticationToken,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Result<(), AuthenticationError> {
        let subject = self
            .delegating_subject
            .security_manager
            .login(self, token, req, resp)
            .await?;
        self.delegating_subject._login(subject).await
    }

    async fn logout(
        &mut self,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Result<(), next_web_core::error::BoxError> {
        self.delegating_subject
            .clear_run_as_identities_internal()
            .await;
        let result = self
            .delegating_subject
            .security_manager
            .logout(self, req, resp)
            .await;
        self.delegating_subject._logout().await?;
        result
    }

    async fn run_as(
        &mut self,
        principals: &Arc<dyn PrincipalCollection>,
    ) -> Result<(), IllegalStateError> {
        self.delegating_subject.run_as(principals).await
    }

    async fn is_run_as(&self) -> bool {
        self.delegating_subject.is_run_as().await
    }

    async fn get_previous_principals(&self) -> Option<Arc<dyn PrincipalCollection>> {
        self.delegating_subject.get_previous_principals().await
    }

    async fn release_run_as(&mut self) -> Option<&dyn PrincipalCollection> {
        self.delegating_subject.release_run_as().await
    }
}

impl Required<DelegatingSubject> for WebDelegatingSubject {
    fn get_object(&self) -> &DelegatingSubject {
        &self.delegating_subject
    }

    fn get_mut_object(&mut self) -> &mut DelegatingSubject {
        &mut self.delegating_subject
    }
}
