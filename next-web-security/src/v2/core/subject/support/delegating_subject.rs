//! Shiro's `DelegatingSubject`: the subject every application of the port talks
//! to.
//!
//! The subject holds the state of a call — the principals, whether they were
//! authenticated, the host, the session and whether a session may be opened —
//! and it delegates every authorization question to the manager it was built
//! with. The identity is therefore checked once, by the manager, and the answer
//! is kept here for the rest of the call.

#[cfg(feature = "web")]
use next_web_core::http::{HttpRequest, HttpRequestShare, HttpResponse, HttpResponseShare};
use next_web_core::{
    Required,
    any::AnyValue,
    async_trait,
    error::{BoxError, IllegalStateError},
};
use tracing::debug;

#[cfg(not(feature = "web"))]
use crate::core::mgt::security_manager::SecurityManager;
use crate::core::{
    authc::{AuthenticationError, authentication_token::AuthenticationToken},
    authz::authorization_error::AuthorizationError,
    session::{
        Session, SessionError, SessionValue,
        mgt::{default_session_context::DefaultSessionContext, session_context::SessionContext},
        proxied_session::ProxiedSession,
    },
    subject::{Subject, principal_collection::PrincipalCollection},
};
#[cfg(feature = "web")]
use crate::web::mgt::web_security_manager::WebSecurityManager;

#[cfg(feature = "web")]
use std::sync::Mutex;

use std::{
    any::Any,
    fmt::Display,
    ops::{Deref, DerefMut},
    sync::Arc,
};

/// The subject that does its work through a manager.
///
/// It is the subject a manager builds for a call. The state it holds is what the
/// manager resolved from a
/// [`SubjectContext`](crate::core::subject::subject_context::SubjectContext) —
/// the principals, whether they were authenticated, the host, the session and
/// whether a session may be opened — and each authorization question is answered
/// by the manager, which is handed the principals on every call.
///
/// The subject holds no credential. What proves an identity is checked by the
/// manager once, during a login, and the result is the `authenticated` flag this
/// subject keeps; a remembered identity is one whose principals were found
/// without that check.
///
/// An anonymous subject is not an error. It answers `false` to every permission
/// and role question, and refuses a check that requires an identity with the
/// reason it cannot be performed.
#[derive(Clone)]
pub struct DelegatingSubject {
    /// The identity of the subject, or [`None`] while it is anonymous.
    principals: Option<Arc<dyn PrincipalCollection>>,
    /// The identity currently assumed by `run_as`, when one is active. The
    /// original principals stay in `principals` so nested run-as calls can
    /// restore the previous identity correctly.
    run_as_principals: Option<Arc<dyn PrincipalCollection>>,
    released_run_as_principals: Option<Arc<dyn PrincipalCollection>>,
    /// Whether the credentials of the identity were checked in this session.
    authenticated: bool,
    /// The host the call came from, when it is known.
    host: Option<String>,
    /// The session of the identity, wrapped in a [`StoppingAwareProxiedSession`].
    pub(crate) session: Option<Arc<dyn Session>>,
    /// Whether the subject may open a session when it has none.
    session_creation_enabled: bool,
    /// The request of the call the subject serves, when it was given one.
    #[cfg(feature = "web")]
    request_share: Option<Arc<HttpRequestShare>>,
    /// The response of the call the subject serves, when it was given one.
    #[cfg(feature = "web")]
    response_share: Option<Arc<Mutex<HttpResponseShare>>>,

    /// The manager every authorization question of the subject is passed to.
    #[cfg(not(feature = "web"))]
    pub(crate) security_manager: Arc<dyn SecurityManager>,

    /// The manager every authorization question of the subject is passed to.
    #[cfg(feature = "web")]
    pub(crate) security_manager: Arc<dyn WebSecurityManager>,
}

impl DelegatingSubject {
    const RUN_AS_PRINCIPALS_SESSION_KEY: &str = stringify!(format!(
        "{}{}",
        std::any::type_name::<Self>(),
        ".RUN_AS_PRINCIPALS_SESSION_KEY"
    ));

    /// Returns the request of the call the subject serves, when it was given one.
    #[cfg(feature = "web")]
    pub fn request_share(&self) -> Option<&Arc<HttpRequestShare>> {
        self.request_share.as_ref()
    }

    /// Returns the response of the call the subject serves, when it was given one.
    #[cfg(feature = "web")]
    pub fn response_share(&self) -> Option<&Arc<Mutex<HttpResponseShare>>> {
        self.response_share.as_ref()
    }

    /// Gives the subject the request and the response of its call.
    ///
    /// # Arguments
    ///
    /// * `request` - The snapshot of the request of the call.
    /// * `response` - The response of the call, shared with the filter chain.
    #[cfg(feature = "web")]
    pub fn attach_shared_context(
        &mut self,
        request: Arc<HttpRequestShare>,
        response: Arc<Mutex<HttpResponseShare>>,
    ) {
        self.request_share = Some(request);
        self.response_share = Some(response);
    }

    /// Writes what a response of the subject holds into the response of the call.
    ///
    /// # Arguments
    ///
    /// * `response` - The response a manager filled while it worked for the subject.
    #[cfg(feature = "web")]
    fn merge_response_share(&self, response: &HttpResponseShare) {
        let Some(target) = self.response_share.as_ref() else {
            return;
        };
        let Ok(mut target) = target.lock() else {
            return;
        };

        // Every header the manager added — the session id cookie above all — is
        // appended to the response of the call.
        for (name, value) in response.header_map().iter() {
            if let Ok(value) = value.to_str() {
                target.append_header(name.as_str(), value);
            }
        }
    }

    /// Creates the subject of a call from the state its manager resolved.
    ///
    /// # Arguments
    ///
    /// * `principals` - The identity of the subject, when one was resolved.
    ///   [`None`] builds an anonymous subject.
    /// * `authenticated` - Whether the credentials of the identity were checked.
    ///   It is only meaningful together with a non-empty identity.
    /// * `host` - The host the call came from, when it is known.
    /// * `session` - The session the call presented, when it has one. It is
    ///   wrapped in the proxy the subject holds sessions behind.
    /// * `session_creation_enabled` - Whether the subject may open a session of
    ///   its own.
    /// * `security_manager` - The manager the subject does its work through.
    #[cfg(feature = "web")]
    pub fn new(
        principals: Option<Arc<dyn PrincipalCollection>>,
        authenticated: bool,
        host: Option<String>,
        session: Option<Arc<dyn Session>>,
        session_creation_enabled: bool,
        security_manager: Arc<dyn WebSecurityManager>,
    ) -> Self {
        let mut subject = Self {
            principals,
            run_as_principals: None,
            released_run_as_principals: None,
            authenticated,
            host,
            session_creation_enabled,
            session: None,
            request_share: None,
            response_share: None,
            security_manager,
        };

        let session = match session {
            Some(session) => subject.decorate(session),
            None => return subject,
        };

        subject.session = Some(session);
        subject
    }

    /// Creates the subject of a call from the state its manager resolved.
    ///
    /// # Arguments
    ///
    /// * `principals` - The identity of the subject, when one was resolved.
    ///   [`None`] builds an anonymous subject.
    /// * `authenticated` - Whether the credentials of the identity were checked.
    ///   It is only meaningful together with a non-empty identity.
    /// * `host` - The host the call came from, when it is known.
    /// * `session` - The session the call presented, when it has one. It is
    ///   wrapped in the proxy the subject holds sessions behind.
    /// * `session_creation_enabled` - Whether the subject may open a session of
    ///   its own.
    /// * `security_manager` - The manager the subject does its work through.
    #[cfg(not(feature = "web"))]
    pub fn new(
        principals: Option<Arc<dyn PrincipalCollection>>,
        authenticated: bool,
        host: Option<String>,
        session: Option<Arc<dyn Session>>,
        session_creation_enabled: bool,
        security_manager: Arc<dyn SecurityManager>,
    ) -> Self {
        let mut subject = Self {
            principals,
            run_as_principals: None,
            released_run_as_principals: None,
            authenticated,
            host,
            session_creation_enabled,
            session: None,
            security_manager,
        };

        let session = match session {
            Some(session) => subject.decorate(session),
            None => return subject,
        };

        subject.session = Some(session);
        subject
    }

    /// Wraps the session in the proxy the subject holds it behind.
    ///
    /// # Arguments
    ///
    /// * `session` - The session the subject is to use.
    ///
    /// # Returns
    ///
    /// The same session behind a [`StoppingAwareProxiedSession`], which hands
    /// every call to it. The wrapper is how a session is stopped and forgotten
    /// by the subject in one step; a `stop` through the [`Session`] trait ends
    /// the session alone, because the wrapper holds no reference to the subject.
    pub fn decorate(&self, session: Arc<dyn Session>) -> Arc<dyn Session> {
        let session = StoppingAwareProxiedSession::new(session);
        Arc::new(session)
    }

    /// Returns the manager the subject does its work through.
    ///
    /// The borrow ends with the borrow of the subject. A caller that has to keep
    /// the manager beyond it calls
    /// [`DelegatingSubject::get_owned_security_manager`].
    #[cfg(feature = "web")]
    pub fn get_security_manager(&self) -> &dyn WebSecurityManager {
        self.security_manager.as_ref()
    }

    /// Returns the manager the subject does its work through.
    ///
    /// The borrow ends with the borrow of the subject. A caller that has to keep
    /// the manager beyond it calls
    /// [`DelegatingSubject::get_owned_security_manager`].
    #[cfg(not(feature = "web"))]
    pub fn get_security_manager(&self) -> &dyn SecurityManager {
        self.security_manager.as_ref()
    }

    /// Returns the manager the subject works through.
    ///
    /// The subject a login builds works through the manager of the subject it
    /// was built from, so the manager is handed over as the shared value both
    /// of them hold.
    #[cfg(feature = "web")]
    pub fn get_owned_security_manager(&self) -> Arc<dyn WebSecurityManager> {
        self.security_manager.clone()
    }

    /// Returns the manager the subject works through.
    ///
    /// The subject a login builds works through the manager of the subject it
    /// was built from, so the manager is handed over as the shared value both
    /// of them hold.
    #[cfg(not(feature = "web"))]
    pub fn get_owned_security_manager(&self) -> Arc<dyn SecurityManager> {
        self.security_manager.clone()
    }

    /// Returns whether the subject holds an identity.
    ///
    /// An empty collection counts as no identity, so a collection that was
    /// resolved to nothing answers `false`. Every authorization check of the
    /// subject starts from this answer: an anonymous subject is refused before
    /// the manager is asked.
    pub fn has_principals(&self) -> bool {
        match self.principals.as_ref() {
            Some(principals) => !principals.is_empty(),
            None => false,
        }
    }

    /// Returns the host the call came from, when the subject was given one.
    ///
    /// The host is fixed when the subject is built from its context; it is not
    /// read from the request of the call and it does not change afterwards.
    pub fn get_host(&self) -> Option<&str> {
        self.host.as_deref()
    }

    /// Returns the primary principal of a collection of principals.
    ///
    /// # Arguments
    ///
    /// * `principals` - The collection to read, normally the principals of the
    ///   subject.
    ///
    /// # Returns
    ///
    /// The first principal of the collection, or [`None`] when the collection is
    /// absent or empty. Its lifetime is tied to both the subject and the
    /// collection, so a caller has to keep both alive while it holds the
    /// principal.
    pub fn get_primary_principal<'a>(
        &'a self,
        principals: Option<&'a dyn PrincipalCollection>,
    ) -> Option<&'a AnyValue> {
        if let Some(principals) = principals {
            if !principals.is_empty() {
                return principals.get_primary_principal();
            }
        }

        None
    }

    /// Returns whether the subject may open a session of its own.
    ///
    /// A subject built with the flag off works without a session until one is
    /// given to it, and a call that asks for a session gets [`None`] rather than
    /// a new one.
    pub fn is_session_creation_enabled(&self) -> bool {
        self.session_creation_enabled
    }

    /// Drops the reference of the subject to its session, after the session was
    /// stopped.
    ///
    /// The subject stays usable: it keeps its principals and its host, and a
    /// permission or role check does not need the session the identity once
    /// had. A call that needs a session again has to open one.
    pub fn session_stopped(&mut self) {
        self.session = None;
    }

    async fn get_run_as_principals_stack(&self) -> Option<Vec<Arc<dyn PrincipalCollection>>> {
        let session = self.get_session();

        let session = match session {
            Some(session) => session,
            None => return None,
        };

        if let Ok(Some(session_value)) = session
            .get_attribute(Self::RUN_AS_PRINCIPALS_SESSION_KEY)
            .await
        {
            if let SessionValue::Object(obj) = session_value {
                if let Ok(principal_collections) = obj
                    .clone()
                    .into_any()
                    .downcast::<Vec<Arc<dyn PrincipalCollection>>>()
                {
                    return Some(*principal_collections);
                }
            }
        }

        None
    }

    /// Rehydrates the effective identity from an existing session when a new
    /// subject is created for a later invocation.
    pub(crate) async fn restore_run_as_identity(&mut self) {
        self.run_as_principals = self
            .get_run_as_principals_stack()
            .await
            .and_then(|stack| stack.first().cloned());
    }

    /// Refuses when the subject has no identity for an authorization check to
    /// work on.
    ///
    /// A permission or a role is checked against an identity, so a subject that
    /// never logged in, or that logged out, cannot answer the question at all.
    /// The message explains that the subject is anonymous and how an identity is
    /// acquired.
    ///
    /// # Errors
    ///
    /// Returns [`AuthorizationError::Unauthorized`] when the subject holds no
    /// principals.
    pub fn assert_authz_check_possible(&self) -> Result<(), AuthorizationError> {
        if !self.has_principals() {
            let msg = format!("This subject is anonymous - it does not have any identifying principals and
                    authorization operations require an identity to check against.  A Subject instance will
                    acquire these identifying principals automatically after a successful login is performed
                    be executing {}.login(AuthenticationToken) or when 'Remember Me'
                    functionality is enabled by the SecurityManager.  This exception can also occur when a
                    previously logged-in Subject has logged out which
                    makes it anonymous again.  Because an identity is currently not known due to any of these
                    conditions, authorization is denied.", std::any::type_name::<dyn Subject>());

            return Err(AuthorizationError::Unauthorized(msg));
        }

        Ok(())
    }

    async fn push_identity(
        &mut self,
        principals: &Arc<dyn PrincipalCollection>,
    ) -> Result<(), IllegalStateError> {
        if principals.is_empty() {
            return Err(IllegalStateError { msg: "Specified Subject principals cannot be null or empty for 'run as' functionality.".to_string() });
        }

        let stack = self.get_run_as_principals_stack().await;
        let mut stack = match stack {
            Some(stack) => stack,
            None => Default::default(),
        };

        stack.insert(0, principals.clone());
        let session =
            self.get_session_or_create(true)
                .await
                .map_err(|error| IllegalStateError {
                    msg: error.to_string(),
                })?;

        let session = session.ok_or_else(|| IllegalStateError {
            msg: "The session is unavailable for storing the run-as identity.".to_string(),
        })?;
        session
            .set_attribute(
                Self::RUN_AS_PRINCIPALS_SESSION_KEY,
                SessionValue::Object(Box::new(stack)),
            )
            .await
            .map_err(|error| IllegalStateError {
                msg: error.to_string(),
            })?;
        self.run_as_principals = Some(principals.clone());
        Ok(())
    }

    async fn pop_identity(&mut self) -> Option<&dyn PrincipalCollection> {
        let popped = self.run_as_principals.clone();

        let stack = self.get_run_as_principals_stack().await;

        let mut stack = match stack {
            Some(stack) => stack,
            None => return None,
        };
        if !stack.is_empty() {
            stack.remove(0);

            if !stack.is_empty() {
                self.run_as_principals = stack.first().cloned();
                let session = self.get_session_or_create(false).await.ok().flatten();
                if let Some(session) = session {
                    if let Err(error) = session
                        .set_attribute(
                            Self::RUN_AS_PRINCIPALS_SESSION_KEY,
                            SessionValue::Object(Box::new(stack)),
                        )
                        .await
                    {
                        debug!("Unable to persist the remaining run-as identities: {error}");
                    }
                }
            } else {
                let _ = self.clear_run_as_identities().await;
                self.run_as_principals = None;
            }
        }
        self.released_run_as_principals = popped;
        self.released_run_as_principals.as_deref()
    }

    /// Forgets the identity and the session of the subject, without calling the
    /// manager.
    ///
    /// The logout of the core tree calls the manager first, while the subject
    /// still knows the identity whose state is to be removed, and then calls this
    /// method to clear the fields. A subject that comes out of it is anonymous,
    /// and a run-as identity it was holding is dropped with the rest.
    pub(crate) async fn _logout(&mut self) -> Result<(), BoxError> {
        self.session = None;
        self.principals = None;
        self.run_as_principals = None;
        self.released_run_as_principals = None;
        self.authenticated = false;

        Ok(())
    }

    /// Takes over the subject a manager returned for a login.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject the manager built from the token.
    ///
    /// The principals and the host are read out of that subject, the
    /// authenticated flag is turned on, and its session is adopted. Any run-as
    /// identity the subject was holding is dropped, because a new identity does
    /// not inherit the one it replaced.
    ///
    /// # Errors
    ///
    /// Returns [`AuthenticationError`] when the returned subject has no
    /// principals, or when its session cannot be read. A refusal on the
    /// principals leaves the subject as it was; a failure of the session leaves
    /// the new identity in place without a session.
    pub(crate) async fn _login(
        &mut self,
        mut subject: Box<dyn Subject>,
    ) -> Result<(), AuthenticationError> {
        self.clear_run_as_identities_internal().await;
        self.run_as_principals = None;
        self.released_run_as_principals = None;

        #[allow(unused_assignments)]
        let mut principals: Option<Arc<dyn PrincipalCollection>> = None;
        let mut host: Option<&str> = None;

        // let principal_collection: Option<Arc<dyn PrincipalCollection>> =
        let any: &dyn Any = &(subject.clone());

        if let Some(delegating) = any.downcast_ref::<Self>() {
            principals = delegating.principals.clone();
            host = delegating.host.as_deref();
        } else {
            principals = subject.get_principals().await.map(|pr| pr.clone());
        }

        if match principals.as_ref() {
            Some(val) => val.is_empty(),
            None => true,
        } {
            return Err(AuthenticationError::Custom(
                "Principals returned from security_manager.login( token ) returned a null or
            empty value.  This value must be non null and populated with one or more elements."
                    .to_string(),
            ));
        }

        self.principals = principals;
        self.authenticated = true;

        // if let Some(token) = (token as &dyn Any).downcast_ref::<HostAuthenticationToken>() {
        //     host = token.get_host();
        // }

        self.host = host.map(|s| s.to_string());

        let session = subject
            .get_session_or_create(false)
            .await
            .map_err(|error| AuthenticationError::Session(error.to_string()))?;

        match session {
            Some(session) => {
                self.session = Some(self.decorate(session));
            }
            None => {
                self.session = None;
            }
        }
        Ok(())
    }
}

#[async_trait]
impl Subject for DelegatingSubject {
    async fn get_principal(&self) -> Option<&AnyValue> {
        self.get_primary_principal(self.get_principals().await.map(|pr| pr.as_ref()))
    }

    async fn get_principals(&self) -> Option<&Arc<dyn PrincipalCollection>> {
        // A subject that is acting as another identity answers with that identity,
        // and a subject that is not answers with the principals it was given. What
        // it must never answer is nothing: every authorization check of the subject
        // starts from the principals of the subject.
        self.run_as_principals.as_ref().or(self.principals.as_ref())
    }

    async fn is_permitted(&self, permission: &str) -> bool {
        self.has_principals()
            && self.security_manager.is_permitted_from_str(
                self.get_principals().await.map(|pr| pr.as_ref()),
                permission,
            )
    }

    async fn is_authenticated(&self) -> bool {
        self.authenticated && self.has_principals()
    }

    async fn is_remembered(&self) -> bool {
        if let Some(val) = self.get_principals().await {
            return !val.is_empty() && !self.is_authenticated().await;
        }
        false
    }

    async fn is_permitted_all(&self, permissions: &[&str]) -> bool {
        self.has_principals()
            && self.security_manager.is_permitted_all_from_str(
                self.get_principals().await.map(|pr| pr.as_ref()),
                permissions,
            )
    }

    async fn check_permission(&self, permission: &str) -> Result<(), AuthorizationError> {
        self.assert_authz_check_possible()?;
        self.security_manager.check_permission_from_str(
            self.get_principals().await.map(|pr| pr.as_ref()),
            permission,
        )
    }

    async fn check_permissions(&self, permissions: &[&str]) -> Result<(), AuthorizationError> {
        self.assert_authz_check_possible()?;
        self.security_manager.check_permissions_from_str(
            self.get_principals().await.map(|pr| pr.as_ref()),
            permissions,
        )
    }

    async fn is_permitted_any(&self, permissions: &[&str]) -> bool {
        // The walk stops at the first permission the identity holds, so a check
        // of a hundred permissions of which the first is held costs one lookup.
        for permission in permissions {
            if self.is_permitted(permission).await {
                return true;
            }
        }

        false
    }

    async fn check_any_permissions(&self, permissions: &[&str]) -> Result<(), AuthorizationError> {
        // An anonymous subject is refused before the check runs: it has no
        // identity to hold anything, which is a different answer than "it holds
        // none of these".
        self.assert_authz_check_possible()?;

        if permissions.is_empty() {
            return Err(AuthorizationError::forbidden(
                "at least one permission is required, and none was given",
            ));
        }

        if self.is_permitted_any(permissions).await {
            Ok(())
        } else {
            Err(AuthorizationError::forbidden(format!(
                "none of the permissions {} is granted",
                permissions.join(", ")
            )))
        }
    }

    async fn has_role(&self, role_identifier: &str) -> bool {
        self.has_principals()
            && self.security_manager.has_role(
                self.get_principals().await.map(|pr| pr.as_ref()),
                role_identifier,
            )
    }

    async fn has_all_roles(&self, roles: &[&str]) -> bool {
        self.has_principals()
            && self
                .security_manager
                .has_all_roles(self.get_principals().await.map(|pr| pr.as_ref()), roles)
    }

    async fn check_role(&self, role: &str) -> Result<(), AuthorizationError> {
        self.assert_authz_check_possible()?;
        self.security_manager
            .check_role(self.get_principals().await.map(|pr| pr.as_ref()), role)
    }

    async fn check_roles(&self, roles: &[&str]) -> Result<(), AuthorizationError> {
        self.assert_authz_check_possible()?;
        self.security_manager
            .check_roles(self.get_principals().await.map(|pr| pr.as_ref()), roles)
    }

    async fn has_any_roles(&self, roles: &[&str]) -> bool {
        for role in roles {
            if self.has_role(role).await {
                return true;
            }
        }

        false
    }

    async fn check_any_roles(&self, roles: &[&str]) -> Result<(), AuthorizationError> {
        self.assert_authz_check_possible()?;

        if roles.is_empty() {
            return Err(AuthorizationError::forbidden(
                "at least one role is required, and none was given",
            ));
        }

        if self.has_any_roles(roles).await {
            Ok(())
        } else {
            Err(AuthorizationError::forbidden(format!(
                "none of the roles {} is granted",
                roles.join(", ")
            )))
        }
    }

    fn get_session(&self) -> Option<&Arc<dyn Session>> {
        self.session.as_ref()
    }

    async fn get_session_or_create(
        &mut self,
        create: bool,
    ) -> Result<Option<Arc<dyn Session>>, SessionError> {
        if self.session.is_none() && create {
            if !self.is_session_creation_enabled() {
                // String msg = "Session creation has been disabled for the current subject.  This exception indicates "
                // + "that there is either a programming error (using a session when it should never be "
                // + "used) or that Shiro's configuration needs to be adjusted to allow Sessions to be created "
                // + "for the current Subject.  See the " + DisabledSessionException.class.getName() + " JavaDoc "
                // + "for more.";
                return Ok(None);
            }

            let session_context = self.create_session_context();

            // A subject that was given the request of its call asks the manager for
            // a session with that request: the web manager writes the session id
            // cookie into the response while it starts the session, which a manager
            // called without a request cannot do.
            #[cfg(feature = "web")]
            let created = match self.request_share.clone() {
                Some(request) => {
                    let mut request = (*request).clone();
                    let mut response = HttpResponseShare::default();

                    match self
                        .security_manager
                        .start(&session_context, &mut request, &mut response)
                        .await
                    {
                        Ok(session) => {
                            self.merge_response_share(&response);

                            Ok(Arc::from(session))
                        }
                        Err(error) => Err(SessionError::Store(error.to_string())),
                    }
                }
                None => self
                    .security_manager
                    .start_session(&session_context)
                    .await
                    .map_err(|error| SessionError::Store(error.to_string())),
            };

            #[cfg(not(feature = "web"))]
            let created = self
                .security_manager
                .start_session(&session_context)
                .await
                .map_err(|error| SessionError::Store(error.to_string()));

            match created {
                Ok(session) => self.session = Some(session),
                Err(error) => return Err(error),
            }
        }

        Ok(self.session.clone())
    }

    #[allow(unused_variables)]
    async fn login(
        &mut self,
        token: &dyn AuthenticationToken,
        #[cfg(feature = "web")] req: &mut dyn HttpRequest,
        #[cfg(feature = "web")] resp: &mut dyn HttpResponse,
    ) -> Result<(), AuthenticationError> {
        #[cfg(not(feature = "web"))]
        {
            let subject = self.security_manager.login(&*self, token).await?;

            return self._login(subject).await;
        }

        #[cfg(feature = "web")]
        {
            // A manager of a web build logs a subject in with the request and
            // the response of the call, because the session of the identity is
            // written into the response. A plain subject of a web build has no
            // request to hand over, so the login is refused rather than answered
            // with a success that stored nothing: an application of this build
            // uses `DefaultWebSecurityManager` and the subject it builds.
            let _ = (req, resp);

            Err(AuthenticationError::NotImplemented(
                "A `DelegatingSubject` of a web build cannot log in: the login of this build \
                 writes the session into the response of the call. Build the subject with \
                 `DefaultWebSecurityManager`, which builds a `WebDelegatingSubject`."
                    .to_string(),
            ))
        }
    }

    async fn logout(
        &mut self,
        #[cfg(feature = "web")] _req: &mut dyn HttpRequest,
        #[cfg(feature = "web")] _resp: &mut dyn HttpResponse,
    ) -> Result<(), BoxError> {
        #[cfg(not(feature = "web"))]
        {
            self.clear_run_as_identities_internal().await;
            let result = self.security_manager.logout(&*self).await;
            self._logout().await?;
            return result;
        }

        #[cfg(feature = "web")]
        {
            // The counterpart of the login above: this build ends the session of
            // a web subject through the manager, which needs the request and the
            // response, and a plain subject has neither.
            let _ = (_req, _resp);

            Err(
                "A `DelegatingSubject` of a web build cannot log out: the logout of this build \
                 drops the session cookie in the response of the call. Build the subject with \
                 `DefaultWebSecurityManager`, which builds a `WebDelegatingSubject`."
                    .into(),
            )
        }
    }

    // ======================================
    // 'Run As' support implementations
    // ======================================
    async fn run_as(
        &mut self,
        principals: &Arc<dyn PrincipalCollection>,
    ) -> Result<(), IllegalStateError> {
        if !self.has_principals() {
            let msg = format!(
                "This subject does not yet have an identity.  Assuming the identity of another
                Subject is only allowed for Subjects with an existing identity.  Try logging this subject in
                first, or using the {} to build ad hoc Subject instances with identities as necessary.",
                std::any::type_name::<dyn Subject>(),
            );

            return Err(IllegalStateError { msg });
        }

        self.push_identity(principals).await
    }

    async fn is_run_as(&self) -> bool {
        // A subject acts as another identity only when it holds the stack of
        // those identities; a subject that was never given one is not `run as`.
        self.get_run_as_principals_stack()
            .await
            .map(|stack| !stack.is_empty())
            .unwrap_or_default()
    }

    async fn get_previous_principals(&self) -> Option<Arc<dyn PrincipalCollection>> {
        let mut previous_principals = None;
        let stack = self.get_run_as_principals_stack().await;

        let mut stack = match stack {
            Some(stack) => stack,
            None => return previous_principals,
        };

        let statck_size = stack.len();
        if statck_size > 0 {
            if statck_size == 1 {
                previous_principals = self.principals.clone();
            } else {
                previous_principals = Some(stack.remove(1));
            }
        }

        previous_principals
    }

    async fn release_run_as(&mut self) -> Option<&dyn PrincipalCollection> {
        self.pop_identity().await
    }
}

impl DelegatingSubject {
    /// Returns the context a session of this subject is created with.
    ///
    /// A subject of the core tree opens its session from this context alone; a
    /// web subject gives the session the request of its call as well, so the
    /// manager can write the session id cookie into the response.
    fn create_session_context(&self) -> impl SessionContext + 'static {
        let mut session_context = DefaultSessionContext::default();
        if let Some(host) = self.host.as_ref() {
            if host.trim().len() > 0 {
                session_context.set_host(host.as_str());
            }
        }

        session_context
    }

    pub(crate) async fn clear_run_as_identities_internal(&mut self) {
        if let Err(se) = self.clear_run_as_identities().await {
            debug!(
                "Encountered session exception trying to clear 'runAs' identities during logout.  This can generally safely be ignored. {:?}",
                se
            )
        }
    }

    async fn clear_run_as_identities(&mut self) -> Result<Option<SessionValue>, SessionError> {
        let session = self.get_session_or_create(false).await.ok().flatten();
        match session {
            Some(session) => {
                let removed = session
                    .remove_attribute(Self::RUN_AS_PRINCIPALS_SESSION_KEY)
                    .await?;
                self.run_as_principals = None;
                Ok(removed)
            }
            None => {
                self.run_as_principals = None;
                Err(SessionError::Invalid(None))
            }
        }
    }
}

/// A session wrapped so that stopping it can also clear the subject that holds
/// it.
///
/// It hands every call to the session it wraps. The [`Session`] implementation
/// forwards `stop` and ends the session alone; the inherent
/// [`stop`](Self::stop) takes the subject as an argument and is what clears the
/// field of the subject, because the wrapper itself holds no reference to it.
#[derive(Clone)]
pub struct StoppingAwareProxiedSession
where
    Self: Required<ProxiedSession>,
{
    // owner: &'a mut DelegatingSubject,
    proxied_session: ProxiedSession,
}

impl StoppingAwareProxiedSession {
    fn new(target: Arc<dyn Session>) -> Self {
        let proxied_session = ProxiedSession::new(target);

        Self { proxied_session }
    }

    /// Stops the wrapped session and clears the session of the subject.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject the session belongs to.
    ///
    /// A failure of the store is ignored: the subject drops the session either
    /// way, because a session that could not be stopped is of no further use to
    /// it.
    pub async fn stop(&mut self, subject: &mut DelegatingSubject) {
        self.proxied_session.stop().await.ok();
        subject.session_stopped();
    }
}

#[async_trait]
impl Session for StoppingAwareProxiedSession {
    fn id(&self) -> &crate::core::session::SessionId {
        self.proxied_session.id()
    }

    async fn start_timestamp(&self) -> Result<i64, SessionError> {
        self.proxied_session.start_timestamp().await
    }

    async fn last_access_time(&self) -> Result<Option<i64>, SessionError> {
        self.proxied_session.last_access_time().await
    }

    async fn timeout(&self) -> Result<i64, SessionError> {
        self.proxied_session.timeout().await
    }

    async fn set_timeout(&self, max_idle_time_in_millis: i64) -> Result<(), SessionError> {
        self.proxied_session
            .set_timeout(max_idle_time_in_millis)
            .await
    }

    async fn host(&self) -> Result<Option<String>, SessionError> {
        self.proxied_session.host().await
    }

    async fn touch(&self) -> Result<(), SessionError> {
        self.proxied_session.touch().await
    }

    async fn stop(&self) -> Result<(), SessionError> {
        self.proxied_session.stop().await
    }

    async fn attribute_keys(&self) -> Result<Vec<String>, SessionError> {
        self.proxied_session.attribute_keys().await
    }

    async fn get_attribute(&self, key: &str) -> Result<Option<SessionValue>, SessionError> {
        self.proxied_session.get_attribute(key).await
    }

    async fn set_attribute(&self, key: &str, value: SessionValue) -> Result<(), SessionError> {
        self.proxied_session.set_attribute(key, value).await
    }

    async fn remove_attribute(&self, key: &str) -> Result<Option<SessionValue>, SessionError> {
        self.proxied_session.remove_attribute(key).await
    }

    fn validate(&self) -> Result<(), SessionError> {
        self.proxied_session.validate()
    }
}

impl Required<ProxiedSession> for StoppingAwareProxiedSession {
    fn get_object(&self) -> &ProxiedSession {
        &self.proxied_session
    }

    fn get_mut_object(&mut self) -> &mut ProxiedSession {
        &mut self.proxied_session
    }
}

impl Deref for StoppingAwareProxiedSession {
    type Target = ProxiedSession;

    fn deref(&self) -> &Self::Target {
        self.get_object()
    }
}

impl DerefMut for StoppingAwareProxiedSession {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.get_mut_object()
    }
}
/// The part of a subject that says whether it may open a session.
///
/// It gives the one answer the code that builds sessions needs, to a caller that
/// holds a subject as a trait object and has no interest in the rest of the
/// [`Subject`] contract.
pub trait DelegatingSubjectSupport
where
    Self: Send + Sync,
    Self: Subject,
{
    /// Returns whether the subject may open a session of its own.
    ///
    /// A subject built with the flag off answers `false`, and the code that asks
    /// for a session on its behalf has to work without one.
    fn is_session_creation_enabled(&self) -> bool;
}

impl Display for DelegatingSubject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "DelegatingSubject {{ {}  authenticated={}, host='******', session='******', {} {} }}",
            format_args!(
                "principals={:?}, ",
                self.principals.as_ref().map(|x| x.to_string())
            ),
            self.authenticated,
            format_args!(
                "session_creation_enabled={}, ",
                self.session_creation_enabled
            ),
            format_args!("security_manager={}, ", self.security_manager)
        )
    }
}
