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
    remember_me_manager: Option<Arc<dyn RememberMeManager>>,
    pub(crate) subject_dao: D,
    pub(crate) subject_factory: F,

    pub(crate) sessions_security_manager: SessionsSecurityManager<S, A, T, R, C, B>,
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
    pub fn get_subject_factory(&self) -> &F {
        &self.subject_factory
    }

    pub fn set_subject_factory(&mut self, subject_factory: F) {
        self.subject_factory = subject_factory;
    }

    pub fn get_subject_dao(&self) -> &D {
        &self.subject_dao
    }

    pub fn get_mut_subject_dao(&mut self) -> &mut D {
        &mut self.subject_dao
    }

    pub fn set_subject_dao(&mut self, subject_dao: D) {
        self.subject_dao = subject_dao;
    }

    pub fn get_remember_me_manager(&self) -> Option<&dyn RememberMeManager> {
        self.remember_me_manager.as_deref()
    }

    pub fn get_owner_remember_me_manager(&self) -> Option<Arc<dyn RememberMeManager>> {
        self.remember_me_manager.as_ref().cloned()
    }

    pub fn set_remember_me_manager<M: RememberMeManager + 'static>(
        &mut self,
        remember_me_manager: M,
    ) {
        self.remember_me_manager = Some(Arc::new(remember_me_manager));
    }

    pub fn create_subject_context(&self) -> DefaultSubjectContext {
        DefaultSubjectContext::default()
    }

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

    #[cfg(not(feature = "web"))]
    pub fn remember_me_logout(&self, subject: &dyn Subject) {
        if let Some(rmm) = self.get_remember_me_manager() {
            rmm.on_logout(subject);
        }
    }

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

    pub fn ensure_security_manager(&self, _context: &dyn SubjectContext) {
        // TODO set security manager in context
    }

    pub fn get_session_id<'a>(&'a self, context: &'a dyn SubjectContext) -> Option<&'a SessionId> {
        context.get_session_id()
    }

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
        }

        self.create_subject(Arc::new(context)).await
    }

    pub async fn resolve_session(&self, context: &mut dyn SubjectContext) -> Result<(), SessionError> {
        if let Some(session) = context.resolve_session() {
            session.attribute_keys().await?;
            return Ok(());
        }
        match self.resolve_context_session(context).await {
            Ok(session) => context.set_session(session),
            Err(SessionError::NotFound | SessionError::Expired(_) | SessionError::Stopped(_) | SessionError::Invalid(_)) => {},
            Err(error) => return Err(error),
        }
        Ok(())
    }

    pub async fn resolve_context_session(
        &self,
        context: &mut dyn SubjectContext,
    ) -> Result<Arc<dyn Session>, SessionError> {
        if let Some(session_id) = self.get_session_id(context) {
            return self.sessions_security_manager.get_session(session_id).await;
        }

        Err(SessionError::NotFound)
    }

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
                    debug!(
                        "Found remembered PrincipalCollection.  Adding to the context to be used for subject construction by the SubjectFactory."
                    );

                    context.set_principals(principals);
                } else {
                    trace!("No remembered identity found.  Returning original context.");
                }
            }
        }
        Ok(())
    }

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

    #[cfg(not(feature = "web"))]
    pub async fn do_create_subject(&self, context: &dyn SubjectContext) -> Result<Box<dyn Subject>, SessionError> {
        self.get_subject_factory().create_subject(context).await
    }

    #[cfg(feature = "web")]
    pub async fn do_create_subject(
        &self,
        context: &dyn WebSubjectContext,
        _req: &mut dyn HttpRequest,
        _resp: &mut dyn HttpResponse,
    ) -> Result<Box<dyn WebSubject>, SessionError> {
        self.get_subject_factory().create_subject(context).await
    }

    #[cfg(not(feature = "web"))]
    pub async fn save(&self, subject: &dyn Subject) -> Result<(), SessionError> {
        self.get_subject_dao().save(subject).await
    }

    #[cfg(feature = "web")]
    pub async fn save(&self, subject: &dyn WebSubject) -> Result<(), SessionError> {
        self.get_subject_dao().save(subject).await
    }

    #[cfg(not(feature = "web"))]
    pub async fn delete(&self, subject: &dyn Subject) -> Result<(), SessionError> {
        self.get_subject_dao().delete(subject).await
    }

    #[cfg(feature = "web")]
    pub async fn delete(&self, subject: &dyn WebSubject) -> Result<(), SessionError> {
        self.get_subject_dao().delete(subject).await
    }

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
            let session = self.start(&session_context, req, resp).await.map_err(|error| match error {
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

    async fn create_subject(&self, context: Arc<dyn SubjectContext>) -> Result<Box<dyn Subject>, SessionError> {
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
