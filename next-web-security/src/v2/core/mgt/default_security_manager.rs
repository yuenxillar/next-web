//! Shiro's `DefaultSecurityManager`: the manager an application builds a subject
//! from.
//!
//! It binds a realm, a session manager, a subject factory, a subject DAO and a
//! remember-me manager into the one object a subject talks to. The work is
//! delegated along the nested managers of [`SessionsSecurityManager`], and this
//! type adds the three things that belong to the outermost layer: the subject it
//! builds from a context, the state it saves into a session, and the remember-me
//! callbacks of a login and a logout.

use std::{any::Any, fmt::Display, sync::Arc};

#[cfg(not(feature = "web"))]
use next_web_core::error::BoxError;
use next_web_core::http::{HttpRequest, HttpResponse};
use next_web_core::{Required, async_trait, clone_box};
use tracing::{debug, info, trace, warn};

#[cfg(not(feature = "web"))]
use crate::core::subject::support::delegating_subject::DelegatingSubject;
use crate::core::{
    authc::{
        AuthenticationError, authentication_info::AuthenticationInfo,
        authentication_token::AuthenticationToken, authenticator::Authenticator,
        logout_aware::LogoutAware, pam::modular_realm_authenticator::ModularRealmAuthenticator,
    },
    authz::{
        authorization_error::AuthorizationError, authorizer::Authorizer,
        modular_realm_authorizer::ModularRealmAuthorizer, permission::Permission,
    },
    cache::{
        cache_manager::CacheManager, cache_manager_aware::CacheManagerAware,
        default_cache_manager::DefaultCacheManager,
    },
    event::{
        event_bus::EventBus, event_bus_aware::EventBusAware,
        support::default_event_bus::DefaultEventBus,
    },
    mgt::{
        default_subject_dao::DefaultSubjectDAO, default_subject_factory::DefaultSubjectFactory,
        remember_me_manager::RememberMeManager, security_manager::SecurityManager,
        sessions_security_manager::SessionsSecurityManager, subject_dao::SubjectDAO,
        subject_factory::SubjectFactory,
    },
    realm::{Realm, simple_account_realm::SimpleAccountRealm},
    session::{
        Session, SessionError, SessionId,
        mgt::{
            default_session_context::DefaultSessionContext,
            default_session_manager::DefaultSessionManager, session_context::SessionContext,
            session_manager::SessionManager,
        },
    },
    subject::{
        Subject, principal_collection::PrincipalCollection, subject_context::SubjectContext,
        support::default_subject_context::DefaultSubjectContext,
    },
};
#[cfg(feature = "web")]
use crate::web::subject::{web_subject::WebSubject, web_subject_context::WebSubjectContext};

#[cfg(feature = "web")]
use crate::web::subject::support::default_web_subject_context::DefaultWebSubjectContext;

/// The manager an application builds a subject from.
///
/// It owns the [`SubjectDAO`] that stores the state of a subject, the
/// [`SubjectFactory`] that builds one, and the nested [`SessionsSecurityManager`]
/// that owns the realms, the authorizer, the authenticator and the session
/// manager. A login walks the chain down to the authenticator and back again,
/// and each layer adds what the answer needs: the new subject, its session, the
/// remembered identity.
///
/// The generic parameters name each component, so an application that replaces
/// one of them — its own authorizer, its own realm type — keeps the defaults of
/// the rest.
#[derive(Clone)]
pub struct DefaultSecurityManager<
    D = DefaultSubjectDAO,
    F = DefaultSubjectFactory,
    S = DefaultSessionManager,
    A = ModularRealmAuthorizer,
    T = ModularRealmAuthenticator,
    R = SimpleAccountRealm,
    C = DefaultCacheManager,
    B = DefaultEventBus,
> {
    /// The manager that remembers an identity between calls, when one is
    /// configured. It starts unset, so remember-me is off until an application
    /// installs a manager.
    remember_me_manager: Option<Arc<dyn RememberMeManager>>,
    /// The store that writes the identity and the authentication state of a
    /// subject into its session.
    pub(crate) subject_dao: D,
    /// The factory that builds the subject of a call from the context of that
    /// call.
    pub(crate) subject_factory: F,

    /// The nested manager that owns the realms, the authorizer, the
    /// authenticator and the session manager.
    pub(crate) sessions_security_manager: SessionsSecurityManager<S, A, T, R, C, B>,
}

/// A realm adapter for applications that provide their own core `Realm`.
///
/// The adapter keeps the default core manager's concrete realm type while
/// forwarding authentication and authorization to the application realm.
#[cfg(not(feature = "web"))]
#[derive(Clone)]
pub struct CoreRealm(Arc<dyn Realm>);

#[cfg(not(feature = "web"))]
impl Default for CoreRealm {
    fn default() -> Self {
        Self(Arc::new(SimpleAccountRealm::default()))
    }
}

#[cfg(not(feature = "web"))]
impl From<Arc<dyn Realm>> for CoreRealm {
    fn from(realm: Arc<dyn Realm>) -> Self {
        Self(realm)
    }
}

#[cfg(not(feature = "web"))]
#[async_trait]
impl Realm for CoreRealm {
    fn name(&self) -> &str {
        self.0.name()
    }

    fn supports(&self, token: &dyn AuthenticationToken) -> bool {
        self.0.supports(token)
    }

    fn as_authorizer(&self) -> Option<Arc<dyn Authorizer>> {
        self.0.as_authorizer()
    }

    async fn authentication_info(
        &self,
        token: &dyn AuthenticationToken,
    ) -> Option<Box<dyn AuthenticationInfo>> {
        self.0.authentication_info(token).await
    }

    async fn is_principal_active(&self, principals: &dyn PrincipalCollection) -> bool {
        self.0.is_principal_active(principals).await
    }
}

#[cfg(not(feature = "web"))]
impl CacheManagerAware<DefaultCacheManager> for CoreRealm {
    fn set_cache_manager(&mut self, _cache_manager: DefaultCacheManager) {
        // The concrete realm is type-erased. Configure its cache before
        // passing it to `CoreSecurityManager::with_realms`.
    }
}

#[cfg(not(feature = "web"))]
impl EventBusAware<DefaultEventBus> for CoreRealm {
    fn set_event_bus(&mut self, _event_bus: DefaultEventBus) {
        // The concrete realm is type-erased. Configure its event bus before
        // passing it to `CoreSecurityManager::with_realms`.
    }
}

/// The default non-web manager with application-provided realms.
///
/// Configure cache and event integrations on each realm before passing it to
/// `CoreSecurityManager::with_realms`.
#[cfg(not(feature = "web"))]
pub type CoreSecurityManager = DefaultSecurityManager<
    DefaultSubjectDAO,
    DefaultSubjectFactory,
    DefaultSessionManager,
    ModularRealmAuthorizer,
    ModularRealmAuthenticator,
    CoreRealm,
    DefaultCacheManager,
    DefaultEventBus,
>;

#[cfg(not(feature = "web"))]
impl
    DefaultSecurityManager<
        DefaultSubjectDAO,
        DefaultSubjectFactory,
        DefaultSessionManager,
        ModularRealmAuthorizer,
        ModularRealmAuthenticator,
        CoreRealm,
        DefaultCacheManager,
        DefaultEventBus,
    >
{
    /// Builds a non-web security manager from application-provided realms.
    pub fn with_realms(realms: Vec<Arc<dyn Realm>>) -> Self {
        let mut manager = Self::default();
        manager.set_realms(realms.into_iter().map(CoreRealm::from).collect());
        manager
    }
}

impl From<SimpleAccountRealm> for DefaultSecurityManager {
    fn from(single_realm: SimpleAccountRealm) -> Self {
        let mut manager = Self {
            remember_me_manager: Default::default(),
            subject_dao: Default::default(),
            subject_factory: Default::default(),
            sessions_security_manager: Default::default(),
        };
        manager.set_realm(single_realm);

        manager
    }
}

impl From<Vec<SimpleAccountRealm>> for DefaultSecurityManager {
    fn from(realms: Vec<SimpleAccountRealm>) -> Self {
        let mut manager = Self {
            remember_me_manager: Default::default(),
            subject_dao: Default::default(),
            subject_factory: Default::default(),
            sessions_security_manager: Default::default(),
        };

        manager.set_realms(realms);

        manager
    }
}

impl<D, F, S, A, T, R, C, B> DefaultSecurityManager<D, F, S, A, T, R, C, B> {
    /// Returns the sessions manager that owns the realms, the authenticator, the
    /// authorizer and the session manager.
    pub fn sessions_security_manager(&self) -> &SessionsSecurityManager<S, A, T, R, C, B> {
        &self.sessions_security_manager
    }

    /// Returns the sessions manager for a configuration that wires its
    /// components after the manager was built.
    ///
    /// The Java `AbstractShiroConfiguration` builds a `DefaultWebSecurityManager`
    /// first and then sets the authenticator, the authorizer and the realms; this
    /// is the accessor for that order.
    pub fn get_mut_sessions_security_manager(
        &mut self,
    ) -> &mut SessionsSecurityManager<S, A, T, R, C, B> {
        &mut self.sessions_security_manager
    }

    /// Replaces the sessions manager that owns the realms, the authenticator,
    /// the authorizer and the session manager.
    ///
    /// # Arguments
    ///
    /// * `sessions_security_manager` - The manager built from its components.
    pub fn set_sessions_security_manager(
        &mut self,
        sessions_security_manager: SessionsSecurityManager<S, A, T, R, C, B>,
    ) {
        self.sessions_security_manager = sessions_security_manager;
    }
}

impl<D, F, S, A, T, R, C, B> DefaultSecurityManager<D, F, S, A, T, R, C, B>
where
    A: Authorizer + std::any::Any + 'static,
    T: Authenticator + 'static,
    R: Realm + CacheManagerAware<C> + EventBusAware<B> + Clone + 'static,
    C: CacheManager + Clone,
    B: EventBus + Clone,
{
    /// Sets the realm the accounts are looked up in.
    ///
    /// The realms are handed to the authorizer as well as held by the realm
    /// manager: a realm that is only stored authorizes nobody, which is what
    /// Apache Shiro's `afterRealmsSet` prevents.
    ///
    /// # Arguments
    ///
    /// * `realm` - The only realm of the application.
    pub fn set_realm(&mut self, realm: R) {
        self.set_realms(vec![realm]);
    }

    /// Sets the realms the accounts are looked up in.
    ///
    /// # Arguments
    ///
    /// * `realms` - The realms of the application, at least one.
    pub fn set_realms(&mut self, realms: Vec<R>) {
        self.sessions_security_manager
            .get_mut_object()
            .get_mut_object()
            .get_mut_object()
            .set_realms(realms);

        // `after_realms_set` walks the same chain the other way: it gives the
        // authorizer the realms it just received, and the cache manager and the
        // event bus to every realm.
        self.sessions_security_manager
            .get_mut_object()
            .after_realms_set();
    }
}

impl<D, F, S, A, T, R, C, B> DefaultSecurityManager<D, F, S, A, T, R, C, B> {
    /// Returns the factory that builds the subject of a call.
    pub fn get_subject_factory(&self) -> &F {
        &self.subject_factory
    }

    /// Sets the factory that builds the subject of a call.
    ///
    /// The factory is used by the calls that follow; a subject that was already
    /// built keeps working through the manager it was given.
    ///
    /// # Arguments
    ///
    /// * `subject_factory` - The factory of the manager.
    pub fn set_subject_factory(&mut self, subject_factory: F) {
        self.subject_factory = subject_factory;
    }

    /// Returns the DAO that stores the state of a subject.
    pub fn get_subject_dao(&self) -> &D {
        &self.subject_dao
    }

    /// Returns the DAO for a caller that changes its storage policy in place.
    pub fn get_mut_subject_dao(&mut self) -> &mut D {
        &mut self.subject_dao
    }

    /// Sets the DAO that stores the state of a subject.
    ///
    /// The state a session already holds stays there until the next save
    /// overwrites it or a logout removes it, because the DAO is read on the next
    /// save and not on this call.
    ///
    /// # Arguments
    ///
    /// * `subject_dao` - The DAO of the manager.
    pub fn set_subject_dao(&mut self, subject_dao: D) {
        self.subject_dao = subject_dao;
    }

    /// Returns the manager that remembers an identity between calls, when one is
    /// configured.
    pub fn get_remember_me_manager(&self) -> Option<&dyn RememberMeManager> {
        self.remember_me_manager.as_deref()
    }

    /// Returns a clone of the remember-me manager, for a caller that hands it to
    /// another object.
    ///
    /// The clone shares the cipher and the keys of the manager, so a key that is
    /// changed on one is visible to the other.
    pub fn get_owner_remember_me_manager(&self) -> Option<Arc<dyn RememberMeManager>> {
        self.remember_me_manager.as_ref().cloned()
    }

    /// Sets the manager that remembers an identity between calls.
    ///
    /// # Arguments
    ///
    /// * `remember_me_manager` - The manager of the application; without one,
    ///   every remember-me callback below does nothing.
    pub fn set_remember_me_manager<M: RememberMeManager + 'static>(
        &mut self,
        remember_me_manager: M,
    ) {
        self.remember_me_manager = Some(Arc::new(remember_me_manager));
    }

    /// Returns an empty context for a caller that builds one field at a time.
    ///
    /// The context names no security manager, so a subject cannot be built from
    /// it until one is set; a caller that builds a subject sets it explicitly.
    pub fn create_subject_context(&self) -> DefaultSubjectContext {
        DefaultSubjectContext::default()
    }

    /// Tells the remember-me manager that a login succeeded, so it can store the
    /// identity of the account.
    ///
    /// Nothing happens when no manager is configured.
    ///
    /// # Arguments
    ///
    /// * `token` - What the user presented.
    /// * `info` - The authentication of the account.
    /// * `subject` - The subject the login produced.
    #[cfg(not(feature = "web"))]
    pub fn remember_me_successful_login(
        &self,
        token: &dyn AuthenticationToken,
        info: &dyn AuthenticationInfo,
        subject: &dyn Subject,
    ) {
        if let Some(rmm) = self.get_remember_me_manager() {
            rmm.on_successful_login(subject, token, info);
        }
    }

    /// Tells the remember-me manager that a web login succeeded, so it can store
    /// the identity of the account in the response.
    ///
    /// Nothing happens when no manager is configured.
    ///
    /// # Arguments
    ///
    /// * `token` - What the user presented.
    /// * `info` - The authentication of the account.
    /// * `subject` - The subject the login produced.
    /// * `req` - The request of the call.
    /// * `resp` - The response the identity is written to.
    #[cfg(feature = "web")]
    pub fn remember_me_successful_login(
        &self,
        token: &dyn AuthenticationToken,
        info: &dyn AuthenticationInfo,
        subject: &dyn WebSubject,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) {
        if let Some(rmm) = self.get_remember_me_manager() {
            rmm.on_successful_login(subject, token, info, req, resp);
        }
    }

    /// Tells the remember-me manager that a login was refused, so it can drop a
    /// remembered identity.
    ///
    /// Nothing happens when no manager is configured.
    ///
    /// # Arguments
    ///
    /// * `token` - What the user presented.
    /// * `ae` - The reason the login was refused.
    /// * `subject` - The subject of the call.
    #[cfg(not(feature = "web"))]
    pub fn remember_me_failed_login(
        &self,
        token: &dyn AuthenticationToken,
        ae: &AuthenticationError,
        subject: &dyn Subject,
    ) {
        if let Some(rmm) = self.get_remember_me_manager() {
            rmm.on_failed_login(subject, token, ae);
        }
    }

    /// Tells the remember-me manager that a web login was refused, so it can drop
    /// a remembered identity and write the drop into the response.
    ///
    /// Nothing happens when no manager is configured.
    ///
    /// # Arguments
    ///
    /// * `token` - What the user presented.
    /// * `ae` - The reason the login was refused.
    /// * `subject` - The subject of the call.
    /// * `req` - The request of the call.
    /// * `resp` - The response the forgotten identity is written to.
    #[cfg(feature = "web")]
    pub fn remember_me_failed_login(
        &self,
        token: &dyn AuthenticationToken,
        ae: &AuthenticationError,
        subject: &dyn WebSubject,

        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) {
        if let Some(rmm) = self.get_remember_me_manager() {
            rmm.on_failed_login(subject, token, ae, req, resp);
        }
    }

    /// Tells the remember-me manager that the subject is logging out, so it can
    /// forget the identity.
    ///
    /// Nothing happens when no manager is configured.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject that is logging out.
    #[cfg(not(feature = "web"))]
    pub fn remember_me_logout(&self, subject: &dyn Subject) {
        if let Some(rmm) = self.get_remember_me_manager() {
            rmm.on_logout(subject);
        }
    }

    /// Tells the remember-me manager that the web subject is logging out, so it
    /// can forget the identity and write the drop into the response.
    ///
    /// Nothing happens when no manager is configured.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject that is logging out.
    /// * `req` - The request of the call.
    /// * `resp` - The response the forgotten identity is written to.
    #[cfg(feature = "web")]
    pub fn remember_me_logout(
        &self,
        subject: &dyn WebSubject,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) {
        if let Some(rmm) = self.get_remember_me_manager() {
            rmm.on_logout(subject, req, resp);
        }
    }

    /// Runs the remember-me callback of a successful login.
    ///
    /// The core variant forwards to the subject as it is; the web variant also
    /// hands over the request and the response.
    ///
    /// # Arguments
    ///
    /// * `token` - What the user presented.
    /// * `info` - The authentication of the account.
    /// * `subject` - The subject the login produced.
    pub fn on_successful_login(
        &self,
        token: &dyn AuthenticationToken,
        info: &dyn AuthenticationInfo,
        #[cfg(not(feature = "web"))] subject: &dyn Subject,

        #[cfg(feature = "web")] subject: &dyn WebSubject,
        #[cfg(feature = "web")] req: &mut dyn HttpRequest,
        #[cfg(feature = "web")] resp: &mut dyn HttpResponse,
    ) {
        #[cfg(not(feature = "web"))]
        self.remember_me_successful_login(token, info, subject);

        #[cfg(feature = "web")]
        self.remember_me_successful_login(token, info, subject, req, resp);
    }

    /// Runs the remember-me callback of a refused login.
    ///
    /// The authentication error goes back to the caller whatever this method
    /// reports: the `Result` describes only the failure of the callback, so a
    /// remember-me manager that cannot write the response does not turn a refusal
    /// into a different refusal.
    ///
    /// # Arguments
    ///
    /// * `token` - What the user presented.
    /// * `ae` - The reason the login was refused.
    /// * `subject` - The subject of the call.
    ///
    /// # Errors
    ///
    /// Returns the error of the remember-me callback, when it has one.
    pub fn on_failed_login(
        &self,
        token: &dyn AuthenticationToken,
        ae: &AuthenticationError,
        #[cfg(not(feature = "web"))] subject: &dyn Subject,

        #[cfg(feature = "web")] subject: &dyn WebSubject,
        #[cfg(feature = "web")] req: &mut dyn HttpRequest,
        #[cfg(feature = "web")] resp: &mut dyn HttpResponse,
    ) -> Result<(), AuthenticationError> {
        #[cfg(not(feature = "web"))]
        self.remember_me_failed_login(token, ae, subject);

        #[cfg(feature = "web")]
        self.remember_me_failed_login(token, ae, subject, req, resp);

        Ok(())
    }

    /// Runs the remember-me callback of a logout, before the session is touched.
    ///
    /// The value that is forgotten is the one the response of the call can still
    /// carry, which is why the callback runs first.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject that is logging out.
    pub fn before_logout(
        &self,
        #[cfg(not(feature = "web"))] subject: &dyn Subject,

        #[cfg(feature = "web")] subject: &dyn WebSubject,
        #[cfg(feature = "web")] req: &mut dyn HttpRequest,
        #[cfg(feature = "web")] resp: &mut dyn HttpResponse,
    ) {
        #[cfg(not(feature = "web"))]
        self.remember_me_logout(subject);

        #[cfg(feature = "web")]
        self.remember_me_logout(subject, req, resp);
    }

    /// Stores this manager in the context, for a context that has none.
    ///
    /// The port does not store it yet: the body is a placeholder, so a caller
    /// that needs the context to name a manager sets one itself. A context built
    /// by [`DefaultSecurityManager::create_subject_context`] therefore cannot
    /// produce a subject on its own.
    ///
    /// # Arguments
    ///
    /// * `_context` - The context of the call.
    pub fn ensure_security_manager(&self, _context: &dyn SubjectContext) {
        // TODO set security manager in context
    }

    /// Returns the session identifier the context names, when it names one.
    ///
    /// # Arguments
    ///
    /// * `context` - The context of the call.
    pub fn get_session_id<'a>(&'a self, context: &'a dyn SubjectContext) -> Option<&'a SessionId> {
        context.get_session_id()
    }

    /// Returns whether the principals name no account.
    ///
    /// # Arguments
    ///
    /// * `pc` - The principals of a subject.
    pub fn is_empty(&self, pc: &dyn PrincipalCollection) -> bool {
        pc.is_empty()
    }
}

impl<D, F, S, A, T, R, C, B> DefaultSecurityManager<D, F, S, A, T, R, C, B>
where
    D: SubjectDAO,
    F: SubjectFactory + Sync,
    S: SessionManager,
    A: Authorizer,
    T: Authenticator + LogoutAware,
    R: Realm + CacheManagerAware<C> + EventBusAware<B> + 'static,
    R: Clone,
    C: CacheManager + EventBusAware<B>,
    C: Clone,
    B: EventBus + Clone,
{
    #[cfg(feature = "web")]
    async fn _create_subject(
        &self,
        token: &dyn AuthenticationToken,
        info: &dyn AuthenticationInfo,
        existing: Option<&dyn Subject>,

        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Result<Box<dyn WebSubject>, SessionError> {
        let mut context = self.create_subject_context();
        context.set_authenticated(true);
        context.set_authentication_token(clone_box(token));
        context.set_authentication_info(clone_box(info));
        // context.set_security_manager(self.);

        if let Some(subject) = existing {
            // The subject a login builds works through the manager of the
            // subject that logged in, the way Apache Shiro's
            // `createSubjectContext` hands the manager to the context. A subject
            // built without a manager cannot be created at all.
            if let Some(manager) = (subject as &dyn Any)
                .downcast_ref::<crate::web::subject::support::web_delegating_subject::WebDelegatingSubject>()
                .map(|subject| subject.get_owned_security_manager())
            {
                context.set_security_manager(manager);
            }

            context.set_subject(clone_box(subject));

            // The session a client brought to the login must not become the
            // session of the authenticated subject: an attacker who fixed the
            // identifier of the victim would otherwise hold an authenticated
            // session. A new session is minted, the state of the old one is
            // moved into it, and the old one is stopped. A chain that forbade
            // session creation keeps its rule and gets no new session here.
            let session_creation_enabled = req
                .get_attribute(DefaultSubjectContext::SESSION_CREATION_ENABLED)
                .and_then(|value| value.as_boolean())
                .unwrap_or(true);

            if session_creation_enabled {
                if let Some(old_session) = subject.get_session().cloned() {
                    // The state is read before the old session is stopped; the
                    // old session is stopped before the new one starts, so the
                    // `Set-Cookie` that removes the old identifier precedes the
                    // `Set-Cookie` of the new session and the client keeps the
                    // authenticated one.
                    let mut attributes = Vec::new();
                    for key in old_session.attribute_keys().await? {
                        if let Some(value) = old_session.get_attribute(&key).await? {
                            attributes.push((key, value));
                        }
                    }

                    let session_context = self.create_session_context(&mut context).await;
                    old_session.stop().await?;

                    let new_session = self.start(&session_context, req, resp).await.map_err(
                        |error| match error {
                            AuthorizationError::Session(error) => error,
                            error => SessionError::Store(error.to_string()),
                        },
                    )?;

                    for (key, value) in attributes {
                        new_session.set_attribute(&key, value).await?;
                    }

                    context.set_session(Arc::from(new_session));
                }
            }
        }
        self.create_subject(Arc::new(context), req, resp).await
    }

    #[cfg(not(feature = "web"))]
    async fn _create_subject(
        &self,
        token: &dyn AuthenticationToken,
        info: &dyn AuthenticationInfo,
        existing: Option<&dyn Subject>,
    ) -> Result<Box<dyn Subject>, SessionError> {
        let mut context = self.create_subject_context();
        context.set_authenticated(true);
        context.set_authentication_token(clone_box(token));
        context.set_authentication_info(clone_box(info));

        if let Some(subject) = existing {
            // The subject a login builds works through the manager of the
            // subject that logged in, the way Apache Shiro's
            // `createSubjectContext` hands the manager to the context. A subject
            // built without a manager cannot answer the authorization questions
            // of its caller, so the manager is carried over.
            if let Some(manager) = (subject as &dyn Any)
                .downcast_ref::<DelegatingSubject>()
                .map(|subject| subject.get_owned_security_manager())
            {
                context.set_security_manager(manager);
            }

            context.set_subject(clone_box(subject));

            // The session a client brought to the login must not become the
            // session of the authenticated subject: a new session is minted, the
            // state of the old one is moved into it, and the old one is stopped.
            if let Some(old_session) = subject.get_session().cloned() {
                let mut attributes = Vec::new();
                for key in old_session.attribute_keys().await? {
                    if let Some(value) = old_session.get_attribute(&key).await? {
                        attributes.push((key, value));
                    }
                }

                let session_context = self.create_session_context(&mut context).await;
                old_session.stop().await?;

                let new_session = self.start_session(&session_context).await?;

                for (key, value) in attributes {
                    new_session.set_attribute(&key, value).await?;
                }

                context.set_session(new_session);
            }
        }

        self.create_subject(Arc::new(context)).await
    }

    /// Fills the session of the context, either from the session it already holds
    /// or from the session manager by the identifier it names.
    ///
    /// A session the manager no longer holds — not found, expired, stopped or
    /// invalid — leaves the context without one, so the call goes on without a
    /// session rather than failing; any other error is returned. A session the
    /// context already holds is touched once, which reads its attributes, and an
    /// error from that read is returned, so a stale session fails the call here
    /// rather than on the first read of the subject.
    ///
    /// # Arguments
    ///
    /// * `context` - The context of the call, filled in place.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when the session store fails in a way that is not
    /// one of the four cases above.
    pub async fn resolve_session(
        &self,
        context: &mut dyn SubjectContext,
    ) -> Result<(), SessionError> {
        if let Some(session) = context.resolve_session() {
            session.attribute_keys().await?;
            return Ok(());
        }
        match self.resolve_context_session(context).await {
            Ok(session) => context.set_session(session),
            Err(
                SessionError::NotFound
                | SessionError::Expired(_)
                | SessionError::Stopped(_)
                | SessionError::Invalid(_),
            ) => {}
            Err(error) => return Err(error),
        }
        Ok(())
    }

    /// Returns the session the context names, by asking the session manager.
    ///
    /// # Arguments
    ///
    /// * `context` - The context of the call.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NotFound`] when the context names no session, and
    /// the error of the store when it names one it cannot return.
    pub async fn resolve_context_session(
        &self,
        context: &mut dyn SubjectContext,
    ) -> Result<Arc<dyn Session>, SessionError> {
        if let Some(session_id) = self.get_session_id(context) {
            return self.sessions_security_manager.get_session(session_id).await;
        }

        Err(SessionError::NotFound)
    }

    /// Returns the realms the accounts are looked up in.
    fn realms(&self) -> &Vec<R> {
        self.sessions_security_manager
            .get_object()
            .get_object()
            .get_object()
            .get_realms()
    }

    /// Returns whether a remembered identity still names an active account.
    ///
    /// The realms that contributed a principal are asked again. A realm that
    /// answers `false` for one of its own principals makes the remembered
    /// identity unusable. A collection that does not name its realms keeps the
    /// behavior it had before this check existed.
    async fn remembered_identity_is_active(
        &self,
        principals: &Arc<dyn PrincipalCollection>,
    ) -> bool {
        let Some(realm_names) = principals.get_realm_names() else {
            return true;
        };

        for realm in self.realms() {
            if !realm_names.contains(realm.name()) {
                continue;
            }

            if !realm.is_principal_active(principals.as_ref()).await {
                return false;
            }
        }

        true
    }

    /// Fills the identity of the context, from a remembered identity when the
    /// context names none of its own.
    ///
    /// The context is asked first, which resolves the identity from its session;
    /// the remember-me manager is asked only when that answer is empty. A
    /// remembered identity that is itself empty is not written, so a subject is
    /// never built on a collection that names no account.
    ///
    /// # Arguments
    ///
    /// * `context` - The context of the call, filled in place.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when the session of the context cannot be
    /// resolved.
    pub async fn resolve_principals(
        &self,
        #[cfg(not(feature = "web"))] context: &mut dyn SubjectContext,

        #[cfg(feature = "web")] context: &mut dyn WebSubjectContext,
        #[cfg(feature = "web")] req: &mut dyn HttpRequest,
        #[cfg(feature = "web")] resp: &mut dyn HttpResponse,
    ) -> Result<(), SessionError> {
        let principals: Option<Arc<dyn PrincipalCollection>> = context.resolve_principals().await?;
        if let None = principals {
            debug!(
                "Found remembered PrincipalCollection.  Adding to the context to be used for subject construction by the SubjectFactory."
            );

            #[cfg(feature = "web")]
            let principals = self.get_remembered_identity(context, req, resp);
            #[cfg(not(feature = "web"))]
            let principals = self.get_remembered_identity(context);

            if let Some(principals) = principals {
                if !principals.is_empty() {
                    if self
                        .remembered_identity_is_active(&principals)
                        .await
                    {
                        debug!(
                            "Found remembered PrincipalCollection.  Adding to the context to be used for subject construction by the SubjectFactory."
                        );

                        context.set_principals(principals);
                    } else {
                        warn!(
                            "The remembered identity was rejected because its account is no longer active."
                        );
                    }
                } else {
                    trace!("No remembered identity found.  Returning original context.");
                }
            }
        }
        Ok(())
    }

    /// Returns the identity the call carries from an earlier login, as the
    /// remember-me manager reads it.
    ///
    /// No manager means no identity, and the case is logged as a warning: an
    /// application that reaches this point and expects remember-me has not
    /// configured a manager, and the call goes on anonymously.
    ///
    /// # Arguments
    ///
    /// * `context` - The context of the call.
    pub fn get_remembered_identity(
        &self,
        #[cfg(not(feature = "web"))] context: &dyn SubjectContext,

        #[cfg(feature = "web")] context: &dyn WebSubjectContext,
        #[cfg(feature = "web")] req: &mut dyn HttpRequest,
        #[cfg(feature = "web")] resp: &mut dyn HttpResponse,
    ) -> Option<Arc<dyn PrincipalCollection>> {
        let rmm = self.get_remember_me_manager();
        return match rmm {
            Some(rmm) => {
                #[cfg(feature = "web")]
                {
                    rmm.get_remembered_principals(context, req, resp)
                }
                #[cfg(not(feature = "web"))]
                {
                    rmm.get_remembered_principals(context)
                }
            }
            None => {
                warn!(
                    "Delegate RememberMeManager instance of type [{}] threw an exception during getRememberedPrincipals().",
                    "RememberMeManager"
                );
                None
            }
        };
    }

    /// Builds the subject from the context with the factory of the manager.
    ///
    /// # Arguments
    ///
    /// * `context` - The context the manager resolved.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when the factory cannot build a subject from the
    /// context; the default factory refuses one that names no security manager.
    #[cfg(not(feature = "web"))]
    pub async fn do_create_subject(
        &self,
        context: &dyn SubjectContext,
    ) -> Result<Box<dyn Subject>, SessionError> {
        self.get_subject_factory().create_subject(context).await
    }

    /// Builds the web subject from the context with the factory of the manager.
    ///
    /// The request and the response are part of the signature of the web
    /// factory, and the default one reads neither.
    ///
    /// # Arguments
    ///
    /// * `context` - The context the manager resolved.
    /// * `_req` - The request of the call.
    /// * `_resp` - The response of the call.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when the factory cannot build a subject from the
    /// context; the web factory refuses one that names no security manager.
    #[cfg(feature = "web")]
    pub async fn do_create_subject(
        &self,
        context: &dyn WebSubjectContext,
        _req: &mut dyn HttpRequest,
        _resp: &mut dyn HttpResponse,
    ) -> Result<Box<dyn WebSubject>, SessionError> {
        self.get_subject_factory().create_subject(context).await
    }

    /// Stores the identity and the authentication state of the subject through
    /// the DAO of the manager.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject to store.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when the session refuses the write.
    #[cfg(not(feature = "web"))]
    pub async fn save(&self, subject: &dyn Subject) -> Result<(), SessionError> {
        self.get_subject_dao().save(subject).await
    }

    /// Stores the identity and the authentication state of the web subject
    /// through the DAO of the manager.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject to store.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when the session refuses the write.
    #[cfg(feature = "web")]
    pub async fn save(&self, subject: &dyn WebSubject) -> Result<(), SessionError> {
        self.get_subject_dao().save(subject).await
    }

    /// Removes the identity and the authentication state of the subject through
    /// the DAO of the manager.
    ///
    /// It removes the state and not the session: a logout stops the session
    /// separately, after this has removed what the session held.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject whose state is removed.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when the session refuses the removal.
    #[cfg(not(feature = "web"))]
    pub async fn delete(&self, subject: &dyn Subject) -> Result<(), SessionError> {
        self.get_subject_dao().delete(subject).await
    }

    /// Removes the identity and the authentication state of the web subject
    /// through the DAO of the manager.
    ///
    /// It removes the state and not the session: a logout stops the session
    /// separately, after this has removed what the session held.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject whose state is removed.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when the session refuses the removal.
    #[cfg(feature = "web")]
    pub async fn delete(&self, subject: &dyn WebSubject) -> Result<(), SessionError> {
        self.get_subject_dao().delete(subject).await
    }

    /// Returns the session context of the call.
    ///
    /// It carries every value of the subject context, the identifier of its
    /// session and its host, so the session manager starts a session with the
    /// same view of the call the subject has.
    ///
    /// # Arguments
    ///
    /// * `subject_context` - The context of the call.
    pub async fn create_session_context(
        &self,
        subject_context: &mut dyn SubjectContext,
    ) -> DefaultSessionContext {
        let mut session_context = DefaultSessionContext::default();

        if !subject_context.is_empty() {
            session_context.put_all(subject_context.values());
        }

        if let Some(session_id) = self.get_session_id(subject_context) {
            session_context.set_session_id(session_id.clone());
        }

        let host = subject_context.resolve_host().await;
        if let Some(host) = host {
            session_context.set_host(&host);
        }

        session_context
    }

    /// Stops the session of the subject, when it holds one.
    ///
    /// A subject without a session succeeds without doing anything, so the logout
    /// of a subject that never opened one is not an error.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject whose session is stopped.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when the session refuses to stop.
    pub async fn stop_session(&self, subject: &dyn Subject) -> Result<(), SessionError> {
        if let Some(session) = subject.get_session() {
            session.stop().await?;
        }
        Ok(())
    }
}

impl<D, F, S, A, T, R, C, B> Authorizer for DefaultSecurityManager<D, F, S, A, T, R, C, B>
where
    D: Send + Sync,
    F: Send + Sync,
    S: Send + Sync,
    A: Authorizer,
    T: Authenticator,
    R: Realm + CacheManagerAware<C> + EventBusAware<B> + 'static,
    R: Clone,
    C: CacheManager + Clone,
    B: EventBus + Clone,
{
    fn is_permitted(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permission: &dyn Permission,
    ) -> bool {
        self.sessions_security_manager
            .get_object()
            .is_permitted(principal, permission)
    }

    fn is_permitted_from_str(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permission: &str,
    ) -> bool {
        self.sessions_security_manager
            .get_object()
            .is_permitted_from_str(principal, permission)
    }

    fn is_permitted_from_str_list(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permissions: &[&str],
    ) -> Vec<bool> {
        self.sessions_security_manager
            .get_object()
            .is_permitted_from_str_list(principal, permissions)
    }

    fn is_permitted_from_permission_list(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permissions: &[Box<dyn Permission>],
    ) -> Vec<bool> {
        self.sessions_security_manager
            .get_object()
            .is_permitted_from_permission_list(principal, permissions)
    }

    fn is_permitted_all(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permissions: &[Box<dyn Permission>],
    ) -> bool {
        self.sessions_security_manager
            .get_object()
            .is_permitted_all(principal, permissions)
    }

    fn is_permitted_all_from_str(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permissions: &[&str],
    ) -> bool {
        self.sessions_security_manager
            .get_object()
            .is_permitted_all_from_str(principal, permissions)
    }

    fn check_permission(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permission: &dyn Permission,
    ) -> Result<(), AuthorizationError> {
        self.sessions_security_manager
            .get_object()
            .check_permission(principal, permission)
    }

    fn check_permission_from_str(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permission: &str,
    ) -> Result<(), AuthorizationError> {
        self.sessions_security_manager
            .get_object()
            .check_permission_from_str(principal, permission)
    }

    fn check_permissions(
        &self,
        principals: Option<&dyn PrincipalCollection>,
        permissions: &[Box<dyn Permission>],
    ) -> Result<(), AuthorizationError> {
        self.sessions_security_manager
            .get_object()
            .check_permissions(principals, permissions)
    }

    fn check_permissions_from_str(
        &self,
        principals: Option<&dyn PrincipalCollection>,
        permissions: &[&str],
    ) -> Result<(), AuthorizationError> {
        self.sessions_security_manager
            .get_object()
            .check_permissions_from_str(principals, permissions)
    }

    fn has_role(&self, principal: Option<&dyn PrincipalCollection>, role_identifier: &str) -> bool {
        self.sessions_security_manager
            .get_object()
            .has_role(principal, role_identifier)
    }

    fn has_roles(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        role_identifiers: &[&str],
    ) -> Vec<bool> {
        self.sessions_security_manager
            .get_object()
            .has_roles(principal, role_identifiers)
    }

    fn has_all_roles(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        role_identifiers: &[&str],
    ) -> bool {
        self.sessions_security_manager
            .get_object()
            .has_all_roles(principal, role_identifiers)
    }

    fn check_role(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        role: &str,
    ) -> Result<(), AuthorizationError> {
        self.sessions_security_manager
            .get_object()
            .check_role(principal, role)
    }

    fn check_roles(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        roles: &[&str],
    ) -> Result<(), AuthorizationError> {
        self.sessions_security_manager
            .get_object()
            .check_roles(principal, roles)
    }
}

#[async_trait]
impl<D, F, S, A, T, R, C, B> Authenticator for DefaultSecurityManager<D, F, S, A, T, R, C, B>
where
    D: Send + Sync,
    F: Send + Sync,
    S: Send + Sync,
    A: Authorizer,
    T: Authenticator,
    R: Realm + CacheManagerAware<C> + EventBusAware<B> + 'static,
    R: Clone,
    C: CacheManager + Clone,
    B: EventBus + Clone,
{
    async fn authenticate(
        &self,
        authentication_token: &dyn AuthenticationToken,
    ) -> Result<Box<dyn AuthenticationInfo>, AuthenticationError> {
        self.sessions_security_manager
            .get_object()
            .get_object()
            .authenticate(authentication_token)
            .await
    }
}

#[async_trait]
impl<D, F, S, A, T, R, C, B> SessionManager for DefaultSecurityManager<D, F, S, A, T, R, C, B>
where
    D: Send + Sync,
    F: Send + Sync,
    S: SessionManager,
    A: Send + Sync,
    T: Send + Sync,
    R: Send + Sync,
    C: Send + Sync,
    B: Send + Sync,
{
    async fn start(
        &self,
        context: &dyn SessionContext,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Result<Box<dyn Session>, AuthorizationError> {
        self.sessions_security_manager
            .start(context, req, resp)
            .await
    }

    async fn get_session(&self, id: &SessionId) -> Result<Arc<dyn Session>, SessionError> {
        self.sessions_security_manager.get_session(id).await
    }

    async fn start_session(
        &self,
        context: &dyn SessionContext,
    ) -> Result<Arc<dyn Session>, SessionError> {
        self.sessions_security_manager.start_session(context).await
    }
}

#[cfg(feature = "web")]
#[async_trait]
impl<D, F, S, A, T, R, C, B> SecurityManager for DefaultSecurityManager<D, F, S, A, T, R, C, B>
where
    D: SubjectDAO,
    F: SubjectFactory + Sync,
    S: SessionManager,
    A: Authorizer,
    T: Authenticator + LogoutAware,
    R: Realm + CacheManagerAware<C> + EventBusAware<B> + 'static,
    R: Clone,
    C: CacheManager + EventBusAware<B>,
    C: Clone,
    B: EventBus + Clone,
{
    async fn login(
        &self,
        subject: &dyn WebSubject,
        token: &dyn AuthenticationToken,

        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Result<Box<dyn Subject>, AuthenticationError> {
        let info = match self.authenticate(token).await {
            Ok(info) => info,
            Err(error) => {
                if let Err(err) = self.on_failed_login(token, &error, subject, req, resp) {
                    info!(
                        "on_failed_login method threw an error.  Logging and propagating original AuthenticationError. error: {:?}",
                        err
                    );
                }
                return Err(error);
            }
        };

        let mut logged_in = self
            ._create_subject(token, info.as_ref(), Some(subject), req, resp)
            .await?;

        self.on_successful_login(token, info.as_ref(), logged_in.as_mut(), req, resp);

        Ok(logged_in)
    }

    async fn logout(
        &self,
        subject: &dyn WebSubject,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Result<(), next_web_core::error::BoxError> {
        self.before_logout(subject, req, resp);
        if let Some(principals) = subject.get_principals().await {
            if !principals.is_empty() {
                debug!("Logging out subject with primary principal {}", "none");

                let authc = self
                    .sessions_security_manager
                    .get_object()
                    .get_object()
                    .get_authenticator();

                authc.on_logout(principals.as_ref());
            }
        }

        let delete_result = self.delete(subject).await;

        let stop_result = self.stop_session(subject).await;
        delete_result?;
        stop_result?;
        Ok(())
    }

    async fn create_subject(
        &self,
        context: Arc<dyn SubjectContext>,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Result<Box<dyn WebSubject>, SessionError> {
        let mut context =
            DefaultWebSubjectContext::new(DefaultSubjectContext::new(context.as_ref()).await);

        // A filter of the chain records on the request that the subject of the
        // call must not open a session — `noSessionCreation` is the one the port
        // ships. The subject a request is served with was built before the chain
        // ran, so a login inside the chain builds a second one, and this is where
        // it learns the rule. Without it the filter would be advice no filter
        // follows, and a chain that declares itself stateless would mint a
        // session on every login.
        if let Some(enabled) = req
            .get_attribute(DefaultSubjectContext::SESSION_CREATION_ENABLED)
            .and_then(|value| value.as_boolean())
        {
            context.set_session_creation_enabled(enabled);
        }

        self.resolve_session(&mut context).await?;
        self.resolve_principals(&mut context, req, resp).await?;

        // A subject whose identity is known but whose session is not yet open
        // gets the session of the call here: a session started with the request
        // and the response of the call is a session whose identifier the web
        // session manager writes into the response, which is what makes the
        // identity outlive the request. Apache Shiro opens it while the subject
        // is saved; the manager that starts it is the same.
        if context.is_session_creation_enabled()
            && context.get_session().is_none()
            && context.resolve_principals().await?.is_some()
        {
            let session_context = self.create_session_context(&mut context).await;
            let session =
                self.start(&session_context, req, resp)
                    .await
                    .map_err(|error| match error {
                        AuthorizationError::Session(error) => error,
                        error => SessionError::Store(error.to_string()),
                    })?;
            context.set_session(Arc::from(session));
        }

        let subject = self.do_create_subject(&context, req, resp).await?;

        if context.is_session_creation_enabled() {
            self.save(subject.as_ref()).await?;
        }

        Ok(subject)
    }
}

#[cfg(not(feature = "web"))]
#[async_trait]
impl<D, F, S, A, T, R, C, B> SecurityManager for DefaultSecurityManager<D, F, S, A, T, R, C, B>
where
    D: SubjectDAO,
    F: SubjectFactory + Sync,
    S: SessionManager,
    A: Authorizer,
    T: Authenticator + LogoutAware,
    R: Realm + CacheManagerAware<C> + EventBusAware<B> + 'static,
    R: Clone,
    C: CacheManager + EventBusAware<B>,
    C: Clone,
    B: EventBus + Clone,
{
    async fn login(
        &self,
        subject: &dyn Subject,
        token: &dyn AuthenticationToken,
    ) -> Result<Box<dyn Subject>, AuthenticationError> {
        let info = match self.authenticate(token).await {
            Ok(info) => info,
            Err(error) => {
                if let Err(err) = self.on_failed_login(token, &error, subject) {
                    info!(
                        "on_failed_login method threw an error.  Logging and propagating original AuthenticationError. error: {:?}",
                        err
                    );
                }
                return Err(error);
            }
        };

        let logged_in = self
            ._create_subject(token, info.as_ref(), Some(subject))
            .await?;

        self.on_successful_login(token, info.as_ref(), logged_in.as_ref());

        Ok(logged_in)
    }

    async fn logout(&self, subject: &dyn Subject) -> Result<(), BoxError> {
        self.before_logout(subject);
        if let Some(principals) = subject.get_principals().await {
            if !principals.is_empty() {
                debug!("Logging out subject with primary principal {}", "none");

                let authc = self
                    .sessions_security_manager
                    .get_object()
                    .get_object()
                    .get_authenticator();

                authc.on_logout(principals.as_ref());
            }
        }

        let delete_result = self.delete(subject).await;

        let stop_result = self.stop_session(subject).await;
        delete_result?;
        stop_result?;
        Ok(())
    }

    async fn create_subject(
        &self,
        context: Arc<dyn SubjectContext>,
    ) -> Result<Box<dyn Subject>, SessionError> {
        let mut context = DefaultSubjectContext::new(context.as_ref()).await;

        self.resolve_session(&mut context).await?;
        self.resolve_principals(&mut context).await?;

        // A subject whose identity is known but whose session is not yet open
        // gets a session of its own: Apache Shiro opens it while the subject is
        // saved, and the manager that starts it is the same.
        if context.is_session_creation_enabled()
            && context.get_session().is_none()
            && context.resolve_principals().await?.is_some()
        {
            let session_context = self.create_session_context(&mut context).await;
            let session = self.start_session(&session_context).await?;
            context.set_session(session);
        }

        let subject = self.do_create_subject(&context).await?;

        if context.is_session_creation_enabled() {
            self.save(subject.as_ref()).await?;
        }

        Ok(subject)
    }
}

impl Required<SessionsSecurityManager> for DefaultSecurityManager {
    fn get_object(&self) -> &SessionsSecurityManager {
        &self.sessions_security_manager
    }

    fn get_mut_object(&mut self) -> &mut SessionsSecurityManager {
        &mut self.sessions_security_manager
    }
}

impl<D, F, S, A, T, R, C, B> Default for DefaultSecurityManager<D, F, S, A, T, R, C, B>
where
    D: Default,
    F: Default,
    S: SessionManager + CacheManagerAware<C> + EventBusAware<B>,
    S: Default + Clone,
    A: Default + Authorizer,
    T: Default + Authenticator,
    R: Default + Clone + 'static,
    R: Realm + CacheManagerAware<C> + EventBusAware<B> + 'static,
    C: Default + Clone,
    C: CacheManager + EventBusAware<B>,
    B: Default + Clone + EventBus,
{
    fn default() -> Self {
        let sessions_security_manager = SessionsSecurityManager::default();
        Self {
            remember_me_manager: Default::default(),
            subject_dao: Default::default(),
            subject_factory: Default::default(),

            sessions_security_manager,
        }
    }
}

impl<D, F, S, A, T, R, C, B> Display for DefaultSecurityManager<D, F, S, A, T, R, C, B> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "DefaultSecurityManager -> []")
    }
}
