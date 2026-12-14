//! Shiro's `SessionsSecurityManager`: the manager that opens the session of a
//! subject, on top of the authorization and authentication of the managers
//! beneath it.
//!
//! It owns the session manager and passes the cache manager and the event bus of
//! the application down to it, so a session is stored in the same source the
//! realms cache with.

use std::sync::Arc;

use next_web_core::{
    Required, async_trait,
    http::{HttpRequest, HttpResponse},
};

use crate::core::{
    authc::{
        authenticator::Authenticator, pam::modular_realm_authenticator::ModularRealmAuthenticator,
    },
    authz::{
        authorization_error::AuthorizationError, authorizer::Authorizer,
        modular_realm_authorizer::ModularRealmAuthorizer,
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
        authenticating_security_manager::AuthenticatingSecurityManager,
        authorizing_security_manager::AuthorizingSecurityManager,
        caching_security_manager::CachingSecurityManager,
        realm_security_manager::RealmSecurityManager,
    },
    realm::{Realm, simple_account_realm::SimpleAccountRealm},
    session::{
        Session, SessionError, SessionId,
        mgt::{
            default_session_manager::DefaultSessionManager, session_context::SessionContext,
            session_manager::SessionManager,
        },
    },
    util::destroyable::Destroyable,
};

/// The manager that owns the session manager and the authorizing manager beneath
/// it.
///
/// A session that is started here is started by the session manager of the
/// application, which is the one that knows where a session lives. The cache
/// manager and the event bus are passed down to it, so the store of the sessions
/// and the store of the realms are the same.
#[derive(Clone)]
pub struct SessionsSecurityManager<
    S = DefaultSessionManager,
    A = ModularRealmAuthorizer,
    T = ModularRealmAuthenticator,
    R = SimpleAccountRealm,
    C = DefaultCacheManager,
    B = DefaultEventBus,
> {
    session_manager: S,
    authorizing_security_manager: AuthorizingSecurityManager<A, T, R, C, B>,
}

impl<S, A, T, R, C, B> SessionsSecurityManager<S, A, T, R, C, B>
where
    S: SessionManager,
{
    /// Returns the session manager of the application.
    pub fn get_session_manager(&self) -> &S {
        &self.session_manager
    }
}

impl<S, A, T, R, C, B> SessionsSecurityManager<S, A, T, R, C, B>
where
    S: SessionManager + CacheManagerAware<C> + EventBusAware<B>,
    S: Clone,
    A: Authorizer,
    T: Authenticator,
    R: Realm + CacheManagerAware<C> + EventBusAware<B> + 'static,
    R: Clone,
    C: CacheManager + EventBusAware<B> + Clone,
    B: EventBus + Clone,
{
    /// Hands the cache manager and the event bus of the application to the
    /// session manager.
    ///
    /// A manager runs this after it received a new session manager, because a
    /// session manager that never receives them keeps its sessions nowhere.
    pub fn after_session_manager_set(&mut self) {
        self.apply_cache_manager_to_session_manager();
        self.apply_event_bus_to_session_manager();
    }

    /// Passes the cache manager to the managers beneath and then to the session
    /// manager.
    pub fn after_cache_manager_set(&mut self) {
        self.authorizing_security_manager
            .get_mut_object()
            .get_mut_object()
            .after_cache_manager_set();

        self.apply_cache_manager_to_session_manager();
    }

    /// Sets the session manager, and hands it the cache manager and the event bus
    /// of the application at once.
    ///
    /// # Arguments
    ///
    /// * `session_manager` - The session manager of the application.
    pub fn set_session_manager(&mut self, session_manager: S) {
        self.session_manager = session_manager;
        self.after_session_manager_set();
    }

    /// Passes the event bus to the managers beneath and then to the session
    /// manager.
    pub fn after_event_bus_set(&mut self) {
        self.authorizing_security_manager
            .get_mut_object()
            .get_mut_object()
            .after_event_bus_set();

        self.apply_event_bus_to_session_manager();
    }

    /// Hands the cache manager of the application to the session manager, and
    /// does nothing when there is none.
    pub fn apply_cache_manager_to_session_manager(&mut self) {
        let cache_manager = self
            .authorizing_security_manager
            .get_object()
            .get_object()
            .get_object()
            .get_cache_manager();
        if let Some(cache_manager) = cache_manager {
            self.session_manager
                .set_cache_manager(cache_manager.to_owned());
        }
    }

    /// Hands the event bus of the application to the session manager, and does
    /// nothing when there is none.
    pub fn apply_event_bus_to_session_manager(&mut self) {
        let event_bus = self
            .authorizing_security_manager
            .get_object()
            .get_object()
            .get_object()
            .get_event_bus();

        if let Some(event_bus) = event_bus {
            self.session_manager.set_event_bus(event_bus.to_owned());
        }
    }
}

#[async_trait]
impl<S, A, T, R, C, B> SessionManager for SessionsSecurityManager<S, A, T, R, C, B>
where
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
        self.session_manager.start(context, req, resp).await
    }

    async fn get_session(&self, id: &SessionId) -> Result<Arc<dyn Session>, SessionError> {
        self.session_manager.get_session(id).await
    }

    async fn start_session(
        &self,
        context: &dyn SessionContext,
    ) -> Result<Arc<dyn Session>, SessionError> {
        self.session_manager.start_session(context).await
    }
}

impl<S, A, T, R, C, B> SessionsSecurityManager<S, A, T, R, C, B>
where
    S: SessionManager + CacheManagerAware<C> + EventBusAware<B> + Clone,
    A: Authorizer + ::core::any::Any,
    T: Authenticator + ::core::any::Any,
    R: Realm + CacheManagerAware<C> + EventBusAware<B> + 'static,
    R: Clone,
    C: CacheManager + EventBusAware<B> + Clone,
    B: EventBus + Clone,
{
    /// Builds the manager from the session manager and the authorizing manager
    /// beneath it, and hands the cache manager and the event bus to the session
    /// manager.
    ///
    /// # Arguments
    ///
    /// * `session_manager` - The session manager of the application.
    /// * `authorizing_security_manager` - The manager beneath this one.
    pub fn new(
        session_manager: S,
        authorizing_security_manager: AuthorizingSecurityManager<A, T, R, C, B>,
    ) -> Self {
        let mut manager = Self {
            session_manager,
            authorizing_security_manager,
        };
        manager.after_session_manager_set();

        manager
    }

    /// Builds the manager the way Shiro's `AbstractShiroConfiguration` does:
    /// with an authenticator, an authorizer, the realms, a session manager, an
    /// event bus and an optional cache manager.
    ///
    /// The components are wired from the bottom up, so the realms receive the
    /// cache manager and the event bus, a [`ModularRealmAuthenticator`] and a
    /// [`ModularRealmAuthorizer`] receive the realms, and the session manager
    /// receives the cache manager and the event bus.
    ///
    /// # Arguments
    ///
    /// * `authenticator` - The authenticator of the application.
    /// * `authorizer` - The authorizer of the application.
    /// * `realms` - The realms of the application, at least one.
    /// * `session_manager` - The session manager of the application.
    /// * `event_bus` - The event bus of the application.
    /// * `cache_manager` - The cache manager of the application, when it has one.
    ///
    /// # Panics
    ///
    /// Panics when the realm list is empty.
    pub fn from_components(
        authenticator: T,
        authorizer: A,
        realms: Vec<R>,
        session_manager: S,
        event_bus: B,
        cache_manager: Option<C>,
    ) -> Self {
        let caching_security_manager = CachingSecurityManager::new(cache_manager, event_bus);
        let realm_security_manager = RealmSecurityManager::new(realms, caching_security_manager);
        let authenticating_security_manager =
            AuthenticatingSecurityManager::new(authenticator, realm_security_manager);
        let authorizing_security_manager =
            AuthorizingSecurityManager::new(authorizer, authenticating_security_manager);

        Self::new(session_manager, authorizing_security_manager)
    }
}

impl<S, A, T, R, C, B> Required<AuthorizingSecurityManager<A, T, R, C, B>>
    for SessionsSecurityManager<S, A, T, R, C, B>
where
    A: Authorizer,
    T: Authenticator,
    R: Realm + CacheManagerAware<C> + EventBusAware<B> + 'static,
    R: Clone,
    C: CacheManager + Clone,
    B: EventBus + Clone,
{
    fn get_object(&self) -> &AuthorizingSecurityManager<A, T, R, C, B> {
        &self.authorizing_security_manager
    }

    fn get_mut_object(&mut self) -> &mut AuthorizingSecurityManager<A, T, R, C, B> {
        &mut self.authorizing_security_manager
    }
}

impl<S, A, T, R, C, B> Destroyable for SessionsSecurityManager<S, A, T, R, C, B>
where
    S: Destroyable,
    A: Authorizer + Destroyable,
    T: Authenticator + Destroyable,
    R: Realm,
    C: CacheManager,
    B: Destroyable + Default + EventBus,
{
    fn destroy(self) {
        self.session_manager.destroy();
        self.authorizing_security_manager.destroy();
    }
}

impl<S, A, T, R, C, B> Default for SessionsSecurityManager<S, A, T, R, C, B>
where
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
        let mut manager = Self {
            session_manager: Default::default(),
            authorizing_security_manager: Default::default(),
        };

        manager.apply_cache_manager_to_session_manager();
        manager
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use next_web_core::Required;

    use super::SessionsSecurityManager;
    use crate::core::{
        authc::{
            authenticator::Authenticator,
            pam::modular_realm_authenticator::ModularRealmAuthenticator,
        },
        authz::{authorizer::Authorizer, modular_realm_authorizer::ModularRealmAuthorizer},
        cache::default_cache_manager::DefaultCacheManager,
        event::support::default_event_bus::DefaultEventBus,
        realm::simple_account_realm::SimpleAccountRealm,
        session::mgt::default_session_manager::DefaultSessionManager,
    };

    type ConcreteManager = SessionsSecurityManager<
        DefaultSessionManager,
        ModularRealmAuthorizer,
        ModularRealmAuthenticator,
        SimpleAccountRealm,
        DefaultCacheManager,
        DefaultEventBus,
    >;

    type SharedManager = SessionsSecurityManager<
        DefaultSessionManager,
        Arc<dyn Authorizer>,
        Arc<dyn Authenticator>,
        SimpleAccountRealm,
        DefaultCacheManager,
        DefaultEventBus,
    >;

    #[test]
    fn builds_the_manager_from_its_concrete_components() {
        let manager = ConcreteManager::from_components(
            ModularRealmAuthenticator::default(),
            ModularRealmAuthorizer::default(),
            vec![SimpleAccountRealm::default()],
            DefaultSessionManager::default(),
            DefaultEventBus::default(),
            None,
        );

        assert_eq!(
            manager
                .get_object()
                .get_object()
                .get_object()
                .get_realms()
                .len(),
            1
        );
    }

    #[test]
    fn builds_the_manager_from_shared_components() {
        let authenticator: Arc<dyn Authenticator> = Arc::new(ModularRealmAuthenticator::default());
        let authorizer: Arc<dyn Authorizer> = Arc::new(ModularRealmAuthorizer::default());

        let manager = SharedManager::from_components(
            authenticator,
            authorizer,
            vec![SimpleAccountRealm::default()],
            DefaultSessionManager::default(),
            DefaultEventBus::default(),
            None,
        );

        assert_eq!(
            manager
                .get_object()
                .get_object()
                .get_object()
                .get_realms()
                .len(),
            1
        );
    }
}
