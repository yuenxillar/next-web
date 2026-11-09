//! Shiro's `DefaultWebSecurityManager`: the security manager of an HTTP
//! application.
//!
//! It is the core [`DefaultSecurityManager`] wired for the web — a web subject
//! factory, a web session manager, a cookie remember-me manager and a web
//! session storage evaluator — and it adds the one thing the core cannot know:
//! which session a request names.

use std::{any::Any, fmt::Display, sync::Arc};

use next_web_core::{
    async_trait,
    http::{HttpRequest, HttpResponse},
};

use crate::{
    core::{
        authc::{
            AuthenticationError, authentication_info::AuthenticationInfo,
            authentication_token::AuthenticationToken, authenticator::Authenticator,
            pam::modular_realm_authenticator::ModularRealmAuthenticator,
        },
        authz::{
            authorization_error::AuthorizationError, authorizer::Authorizer,
            modular_realm_authorizer::ModularRealmAuthorizer, permission::Permission,
        },
        cache::default_cache_manager::DefaultCacheManager,
        event::support::default_event_bus::DefaultEventBus,
        mgt::{
            default_security_manager::DefaultSecurityManager,
            default_subject_dao::DefaultSubjectDAO, security_manager::SecurityManager,
        },
        realm::{Realm, simple_account_realm::SimpleAccountRealm},
        session::{
            Session, SessionError, SessionId,
            mgt::{session_context::SessionContext, session_manager::SessionManager},
        },
        subject::{
            Subject, principal_collection::PrincipalCollection, subject_context::SubjectContext,
            support::default_subject_context::DefaultSubjectContext,
        },
    },
    web::{
        mgt::{
            cookie_remember_me_manager::CookieRememberMeManager,
            default_web_session_storage_evaluator::DefaultWebSessionStorageEvaluator,
            default_web_subject_factory::DefaultWebSubjectFactory,
            web_security_manager::WebSecurityManager,
        },
        session::mgt::{
            default_web_session_context::DefaultWebSessionContext,
            default_web_session_manager::DefaultWebSessionManager,
        },
        subject::{
            support::default_web_subject_context::DefaultWebSubjectContext, web_subject::WebSubject,
        },
    },
};

// D = DefaultSubjectDAO,
// F = DefaultSubjectFactory,
// S = DefaultSessionManager,
// A = ModularRealmAuthorizer,
// T = ModularRealmAuthenticator,
// R = SimpleAccountRealm,
// C = DefaultCacheManager,
// B = DefaultEventBus,

/// The security manager an HTTP application builds its subjects through.
///
/// It owns a [`DefaultSecurityManager`] whose components are the web ones: a
/// [`DefaultWebSubjectFactory`] builds a `WebDelegatingSubject`, a
/// [`DefaultWebSessionManager`] reads and writes the session cookie, a
/// [`CookieRememberMeManager`] keeps a remembered identity in its own cookie,
/// and a [`DefaultWebSessionStorageEvaluator`] decides whether the state of a
/// subject is worth a session at all.
///
/// Because the components are fixed, the session manager is reachable through
/// the accessors of this type: [`Self::set_session_manager`] and
/// [`Self::set_session_cookie_secure`] keep the storage evaluator pointed at the
/// manager that is actually in use.
#[derive(Clone)]
pub struct DefaultWebSecurityManager {
    default_security_manager: WebDefaultSecurityManager,
}

type WebDefaultSecurityManager = DefaultSecurityManager<
    DefaultSubjectDAO,
    DefaultWebSubjectFactory,
    DefaultWebSessionManager,
    ModularRealmAuthorizer,
    ModularRealmAuthenticator,
    WebRealm,
    DefaultCacheManager,
    DefaultEventBus,
>;

/// Erases the concrete realm type while preserving the manager's ability to
/// authenticate against application-provided realms.
#[derive(Clone)]
struct WebRealm(Arc<dyn Realm>);

impl Default for WebRealm {
    fn default() -> Self {
        Self(Arc::new(SimpleAccountRealm::default()))
    }
}

impl From<SimpleAccountRealm> for WebRealm {
    fn from(realm: SimpleAccountRealm) -> Self {
        Self(Arc::new(realm))
    }
}

impl From<Arc<dyn Realm>> for WebRealm {
    fn from(realm: Arc<dyn Realm>) -> Self {
        Self(realm)
    }
}

#[async_trait]
impl Realm for WebRealm {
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
}

impl crate::core::cache::cache_manager_aware::CacheManagerAware<DefaultCacheManager> for WebRealm {
    fn set_cache_manager(&mut self, _cache_manager: DefaultCacheManager) {
        // The concrete realm is type-erased. Configure any cache it needs before
        // handing it to `DefaultWebSecurityManager::with_realms`.
    }
}

impl crate::core::event::event_bus_aware::EventBusAware<DefaultEventBus> for WebRealm {
    fn set_event_bus(&mut self, _event_bus: DefaultEventBus) {
        // The concrete realm is type-erased. Configure any event bus it needs
        // before handing it to `DefaultWebSecurityManager::with_realms`.
    }
}

impl DefaultWebSecurityManager {
    /// Builds a web security manager from application-provided realms.
    ///
    /// Custom realms are responsible for configuring their own cache and event
    /// integrations before they are passed here. A realm may implement
    /// `as_authorizer` to contribute role and permission checks as well as
    /// authentication.
    pub fn with_realms(realms: Vec<Arc<dyn Realm>>) -> Self {
        let mut manager = Self::default();
        manager
            .default_security_manager
            .set_realms(realms.into_iter().map(WebRealm::from).collect());
        manager
    }

    /// Configures the stable AES-256 key used by remember-me cookies.
    ///
    /// Provide the same 32-byte key to every replica and keep it stable across
    /// restarts. The default key is process-local and is intended for local use.
    pub fn set_remember_me_key(&mut self, key: Vec<u8>) {
        self.default_security_manager
            .set_remember_me_manager(CookieRememberMeManager::new(key));
    }

    /// Sets the `Secure` attribute on the session cookie.
    /// Enable this when serving the application over HTTPS.
    pub fn set_session_cookie_secure(&mut self, secure: bool) {
        let mut session_manager = self
            .default_security_manager
            .sessions_security_manager
            .get_session_manager()
            .clone();
        session_manager.set_session_id_cookie_secure(secure);
        self.set_session_manager(session_manager);
        self.apply_session_manager_to_session_storage_evaluator_if_possible();
    }

    /// Configures a stable remember-me key and whether its cookie is HTTPS-only.
    pub fn set_remember_me_key_and_cookie_secure(&mut self, key: Vec<u8>, secure: bool) {
        let mut manager = CookieRememberMeManager::new(key);
        manager.set_cookie_secure(secure);
        self.default_security_manager
            .set_remember_me_manager(manager);
    }

    fn init(&mut self, key: Option<Vec<u8>>) {
        let mut web_evaluator = DefaultWebSessionStorageEvaluator::default();

        self.default_security_manager
            .set_subject_factory(DefaultWebSubjectFactory::default());
        let cookie_remember_me_manager = if let Some(key) = key {
            CookieRememberMeManager::new(key)
        } else {
            CookieRememberMeManager::default()
        };
        self.default_security_manager
            .set_remember_me_manager(cookie_remember_me_manager);

        self.set_session_manager(DefaultWebSessionManager::default());
        web_evaluator.set_session_manager(
            self.default_security_manager
                .sessions_security_manager
                .get_session_manager()
                .clone(),
        );

        self.default_security_manager
            .subject_dao
            .set_session_storage_evaluator(web_evaluator);
    }

    /// Replaces the DAO that saves and restores the state of a subject.
    ///
    /// When the session storage evaluator of the new DAO is a
    /// [`DefaultWebSessionStorageEvaluator`], it is given the session manager of
    /// this manager, so the two keep working on the same sessions.
    ///
    /// # Arguments
    ///
    /// * `subject_dao` - The DAO that stores the principals, the authenticated
    ///   flag and the session of a subject.
    pub fn set_subject_dao(&mut self, subject_dao: DefaultSubjectDAO) {
        self.default_security_manager.set_subject_dao(subject_dao);
        self.apply_session_manager_to_session_storage_evaluator_if_possible();
    }

    fn apply_session_manager_to_session_storage_evaluator_if_possible(&mut self) {
        let manager = self
            .default_security_manager
            .sessions_security_manager
            .get_session_manager()
            .clone();
        let subject_dao = self.default_security_manager.get_mut_subject_dao();
        let evaluator = subject_dao.get_mut_session_storage_evaluator();
        if let Some(evaluator) =
            (evaluator as &mut dyn Any).downcast_mut::<DefaultWebSessionStorageEvaluator>()
        {
            evaluator.set_session_manager(manager);
        }
    }

    /// Replaces the session manager and keeps the storage evaluator in step
    /// with it.
    ///
    /// The evaluator asks the session manager whether a subject already has a
    /// session, so it is given the new manager as well; a manager set with this
    /// method is the one both the subjects and the evaluator use.
    ///
    /// # Arguments
    ///
    /// * `session_manager` - The manager that reads the session cookie and holds
    ///   the sessions.
    pub fn set_session_manager(&mut self, session_manager: DefaultWebSessionManager) {
        self.default_security_manager
            .sessions_security_manager
            .set_session_manager(session_manager);
        self.apply_session_manager_to_session_storage_evaluator_if_possible();
    }

    /// Builds the session context of a subject context.
    ///
    /// The core manager fills the context with the host and the identifier the
    /// subject already knows; the result is wrapped so a web session manager can
    /// read it as a [`DefaultWebSessionContext`].
    ///
    /// # Arguments
    ///
    /// * `subject_context` - The context of the subject the session is started
    ///   for.
    pub async fn create_session_context(
        &self,
        subject_context: &mut dyn SubjectContext,
    ) -> DefaultWebSessionContext {
        let session_context = self
            .default_security_manager
            .create_session_context(subject_context)
            .await;

        DefaultWebSessionContext::new(session_context)
    }

    /// Returns the identifier the context names its session with.
    ///
    /// # Arguments
    ///
    /// * `context` - The context of the subject, which may already carry the
    ///   identifier of the session it was built from.
    ///
    /// # Returns
    ///
    /// `None` when the context names no session.
    pub fn get_session_key<'a>(&'a self, context: &'a dyn SubjectContext) -> Option<&'a SessionId> {
        context.get_session_id()
    }

    /// Runs the logout callbacks that have to happen before the subject is
    /// logged out.
    ///
    /// That is the remember-me manager, which deletes the cookie holding the
    /// remembered identity: the callbacks of the subject itself run later, in
    /// the login state it is leaving.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject that is being logged out.
    /// * `req` - The request of the call.
    /// * `resp` - The response the cookie is deleted in.
    pub fn before_logout(
        &self,
        subject: &dyn WebSubject,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) {
        self.default_security_manager
            .before_logout(subject, req, resp);
    }

    /// Runs the execution filters of the manager.
    ///
    /// Shiro's manager exposes a chain of filters around the work of a call; the
    /// port runs its filters through the chain resolver of
    /// [`FilterProxy`](crate::web::filter_proxy::FilterProxy), so there is
    /// nothing to run here and the method does nothing.
    pub fn get_execution_filters(&self) {}
}

impl WebSecurityManager for DefaultWebSecurityManager {
    fn is_http_session_mode(&self) -> bool {
        true
    }
}

#[async_trait]
impl SecurityManager for DefaultWebSecurityManager {
    async fn login(
        &self,
        subject: &dyn WebSubject,
        authentication_token: &dyn AuthenticationToken,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Result<Box<dyn Subject>, AuthenticationError> {
        self.default_security_manager
            .login(subject, authentication_token, req, resp)
            .await
    }

    async fn logout(
        &self,
        subject: &dyn WebSubject,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Result<(), next_web_core::error::BoxError> {
        self.default_security_manager
            .logout(subject, req, resp)
            .await
    }

    async fn create_subject(
        &self,
        context: Arc<dyn SubjectContext>,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Result<Box<dyn WebSubject>, SessionError> {
        let mut web_context =
            DefaultWebSubjectContext::new(DefaultSubjectContext::new(context.as_ref()).await);

        // A request that presents the session cookie of the application names
        // the session it serves. The web session manager reads that identifier —
        // from the cookie, the query string or the path — and the subject of the
        // call is built from the session it names.
        if web_context.get_session_id().is_none() {
            let session_id = self
                .default_security_manager
                .sessions_security_manager
                .get_session_manager()
                .get_session_id(req, resp);

            if let Some(session_id) = session_id {
                web_context.set_session_id(session_id);
            }
        }

        if web_context.resolve_session().is_none() {
            if let Some(id) = web_context.get_session_id().cloned() {
                let sessions = self
                    .default_security_manager
                    .sessions_security_manager
                    .get_session_manager();
                match sessions.get_session(&id).await {
                    Ok(session) => web_context.set_session(session),
                    Err(
                        SessionError::NotFound
                        | SessionError::Expired(_)
                        | SessionError::Stopped(_)
                        | SessionError::Invalid(_),
                    ) => {
                        sessions.remove_session_id_cookie(req, resp);
                    }
                    Err(error) => return Err(error),
                }
            }
        }

        self.default_security_manager
            .create_subject(Arc::new(web_context), req, resp)
            .await
    }
}

#[async_trait]
impl Authenticator for DefaultWebSecurityManager {
    async fn authenticate(
        &self,
        authentication_token: &dyn AuthenticationToken,
    ) -> Result<Box<dyn AuthenticationInfo>, AuthenticationError> {
        self.default_security_manager
            .authenticate(authentication_token)
            .await
    }
}

impl Authorizer for DefaultWebSecurityManager {
    fn is_permitted(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permission: &dyn Permission,
    ) -> bool {
        self.default_security_manager
            .is_permitted(principal, permission)
    }

    fn is_permitted_from_str(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permission: &str,
    ) -> bool {
        self.default_security_manager
            .is_permitted_from_str(principal, permission)
    }

    fn is_permitted_from_str_list(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permissions: &[&str],
    ) -> Vec<bool> {
        self.default_security_manager
            .is_permitted_from_str_list(principal, permissions)
    }

    fn is_permitted_from_permission_list(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permissions: &[Box<dyn Permission>],
    ) -> Vec<bool> {
        self.default_security_manager
            .is_permitted_from_permission_list(principal, permissions)
    }

    fn is_permitted_all(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permissions: &[Box<dyn Permission>],
    ) -> bool {
        self.default_security_manager
            .is_permitted_all(principal, permissions)
    }

    fn is_permitted_all_from_str(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permissions: &[&str],
    ) -> bool {
        self.default_security_manager
            .is_permitted_all_from_str(principal, permissions)
    }

    fn check_permission(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permission: &dyn Permission,
    ) -> Result<(), AuthorizationError> {
        self.default_security_manager
            .check_permission(principal, permission)
    }

    fn check_permission_from_str(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        permission: &str,
    ) -> Result<(), AuthorizationError> {
        self.default_security_manager
            .check_permission_from_str(principal, permission)
    }

    fn check_permissions(
        &self,
        principals: Option<&dyn PrincipalCollection>,
        permissions: &[Box<dyn Permission>],
    ) -> Result<(), AuthorizationError> {
        self.default_security_manager
            .check_permissions(principals, permissions)
    }

    fn check_permissions_from_str(
        &self,
        principals: Option<&dyn PrincipalCollection>,
        permissions: &[&str],
    ) -> Result<(), AuthorizationError> {
        self.default_security_manager
            .check_permissions_from_str(principals, permissions)
    }

    fn has_role(&self, principal: Option<&dyn PrincipalCollection>, role_identifier: &str) -> bool {
        self.default_security_manager
            .has_role(principal, role_identifier)
    }

    fn has_roles(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        role_identifiers: &[&str],
    ) -> Vec<bool> {
        self.default_security_manager
            .has_roles(principal, role_identifiers)
    }

    fn has_all_roles(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        role_identifiers: &[&str],
    ) -> bool {
        self.default_security_manager
            .has_all_roles(principal, role_identifiers)
    }

    fn check_role(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        role: &str,
    ) -> Result<(), AuthorizationError> {
        self.default_security_manager.check_role(principal, role)
    }

    fn check_roles(
        &self,
        principal: Option<&dyn PrincipalCollection>,
        roles: &[&str],
    ) -> Result<(), AuthorizationError> {
        self.default_security_manager.check_roles(principal, roles)
    }
}

#[async_trait]
impl SessionManager for DefaultWebSecurityManager {
    async fn start(
        &self,
        context: &dyn SessionContext,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Result<Box<dyn Session>, AuthorizationError> {
        self.default_security_manager
            .start(context, req, resp)
            .await
    }

    async fn get_session(&self, id: &SessionId) -> Result<Arc<dyn Session>, SessionError> {
        self.default_security_manager.get_session(id).await
    }

    async fn start_session(
        &self,
        context: &dyn SessionContext,
    ) -> Result<Arc<dyn Session>, SessionError> {
        self.default_security_manager.start_session(context).await
    }
}

impl Default for DefaultWebSecurityManager {
    fn default() -> Self {
        let mut manager = Self {
            default_security_manager: Default::default(),
        };

        manager.init(None);

        manager
    }
}

impl From<SimpleAccountRealm> for DefaultWebSecurityManager {
    /// Builds the web manager of an application whose accounts are in one realm.
    ///
    /// # Arguments
    ///
    /// * `single_realm` - The realm the accounts are looked up in.
    fn from(single_realm: SimpleAccountRealm) -> Self {
        let mut manager = Self {
            default_security_manager: Default::default(),
        };
        manager.init(None);
        manager
            .default_security_manager
            .set_realm(WebRealm::from(single_realm));

        manager
    }
}

impl From<Vec<SimpleAccountRealm>> for DefaultWebSecurityManager {
    /// Builds the web manager of an application whose accounts are in several realms.
    ///
    /// # Arguments
    ///
    /// * `realms` - The realms the accounts are looked up in.
    fn from(realms: Vec<SimpleAccountRealm>) -> Self {
        let mut manager = Self {
            default_security_manager: Default::default(),
        };
        manager.init(None);
        manager
            .default_security_manager
            .set_realms(realms.into_iter().map(WebRealm::from).collect());

        manager
    }
}

impl Display for DefaultWebSecurityManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "DefaultWebSecurityManager")
    }
}

#[cfg(test)]
mod realm_wiring_tests {
    use next_web_core::any::AnyValue;

    use super::DefaultWebSecurityManager;
    use crate::core::{
        authz::authorizer::Authorizer,
        realm::simple_account_realm::{SimpleAccount, SimpleAccountRealm},
        subject::{
            principal_collection::PrincipalCollection,
            simple_principal_collection::SimplePrincipalCollection,
        },
    };
    use std::sync::Arc;

    #[test]
    fn a_realm_given_to_the_manager_authorizes_through_it() {
        let mut realm = SimpleAccountRealm::with_name("iniRealm");
        realm.add_account(
            SimpleAccount::new("root")
                .with_role("admin")
                .with_permission("printer:*"),
        );

        let manager = DefaultWebSecurityManager::from(realm);
        let principals: Arc<dyn PrincipalCollection> = Arc::new(SimplePrincipalCollection::new(
            [AnyValue::String("root".to_string())],
            "iniRealm",
        ));

        assert!(
            manager.has_role(Some(principals.as_ref()), "admin"),
            "the realm the manager was given authorizes its roles"
        );
    }
}
