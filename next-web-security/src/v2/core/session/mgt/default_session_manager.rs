use next_web_core::{
    async_trait,
    http::{HttpRequest, HttpResponse},
};

use crate::core::{
    authz::authorization_error::AuthorizationError,
    cache::{
        cache_manager::CacheManager, cache_manager_aware::CacheManagerAware,
        default_cache_manager::DefaultCacheManager,
    },
    event::{event_bus_aware::EventBusAware, support::default_event_bus::DefaultEventBus},
    session::{
        Session, SessionError, SessionId, SessionValue,
        mgt::{
            default_validating_session_manager::DefaultValidatingSessionManager,
            delegating_session::DelegatingSession,
            eis::{memory_session_dao::MemorySessionDAO, session_dao::SessionDAO},
            native_session_manager::NativeSessionManagerExt,
            session_context::SessionContext,
            session_factory::SessionFactory,
            session_manager::SessionManager,
            simple_session::SimpleSession,
            simple_session_factory::SimpleSessionFactory,
            validating_session::ValidatingSession,
            validating_session_manager::ValidatingSessionManager,
            validating_session_manager::ValidatingSessionManagerExt,
        },
    },
};

use std::{
    any::Any,
    ops::{Deref, DerefMut},
    sync::Arc,
};
use tracing::trace;

#[derive(Clone)]
pub struct DefaultSessionManager {
    session_dao: Arc<dyn SessionDAO>,
    session_factory: Arc<dyn SessionFactory>,
    cache_manager: Option<Arc<dyn CacheManager>>,
    delete_invalid_sessions: bool,

    pub(crate) validating_session_manager: DefaultValidatingSessionManager,
}

impl DefaultSessionManager {
    pub fn set_session_dao<T>(&mut self, session_dao: T)
    where
        T: SessionDAO + 'static,
    {
        self.session_dao = Arc::new(session_dao);
        self.apply_cache_manager_to_session_dao();
    }

    pub fn get_session_dao(&self) -> &Arc<dyn SessionDAO> {
        &self.session_dao
    }

    pub fn get_session_factory(&self) -> &Arc<dyn SessionFactory> {
        &self.session_factory
    }

    pub fn set_session_factory<T>(&mut self, session_factory: T)
    where
        T: SessionFactory + 'static,
    {
        self.session_factory = Arc::new(session_factory);
    }

    pub fn is_delete_invalid_sessions(&self) -> bool {
        self.delete_invalid_sessions
    }

    pub fn set_delete_invalid_sessions(&mut self, delete_invalid_sessions: bool) {
        self.delete_invalid_sessions = delete_invalid_sessions;
    }

    pub async fn create_session(
        &self,
        ctx: &dyn SessionContext,
    ) -> Result<Arc<dyn Session>, SessionError> {
        self.validating_session_manager
            .enable_session_validation_if_necessary();

        let session = self.new_session_instance(ctx);
        self.create(session.clone()).await?;

        Ok(session)
    }

    pub fn new_session_instance(&self, ctx: &dyn SessionContext) -> Arc<dyn Session> {
        self.session_factory.create_session(ctx)
    }

    pub async fn create(&self, session: Arc<dyn Session>) -> Result<(), SessionError> {
        self.session_dao.create(session).await
    }

    pub async fn do_get_session(
        &self,
        session_id: &SessionId,
    ) -> Result<Arc<dyn Session>, SessionError> {
        self.validating_session_manager
            .enable_session_validation_if_necessary();
        trace!("Attempting to retrieve session with id {}", session_id);

        let Some(session) = self.retrieve_session_from_data_source(session_id).await? else {
            return Err(SessionError::NotFound);
        };
        if let Err(error) = session.validate() {
            if self.is_delete_invalid_sessions() {
                self.session_dao.delete(session.as_ref()).await?;
            }
            return Err(error);
        }
        session.touch().await?;
        self.session_dao.update(session.clone()).await?;
        Ok(session)
    }

    async fn _get_session(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<Arc<dyn Session>>, SessionError> {
        self.validating_session_manager
            .enable_session_validation_if_necessary();

        self.retrieve_session_from_data_source(session_id).await
    }
    pub async fn after_expired(&self, session: &dyn Session) -> Result<(), SessionError> {
        if self.is_delete_invalid_sessions() {
            self.session_dao.delete(session).await?;
        }
        Ok(())
    }

    pub async fn retrieve_session_from_data_source(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<Arc<dyn Session>>, SessionError> {
        self.session_dao.read(session_id).await
    }

    fn apply_cache_manager_to_session_dao(&mut self) {
        // The in-memory store keeps the sessions it was given and needs no
        // cache manager of its own; a store that caches does its caching when it
        // is built.
    }
}

impl DefaultSessionManager {
    pub async fn start_time_stamp(&self, session_id: &SessionId) -> Result<i64, SessionError> {
        match self._get_session(session_id).await {
            Ok(Some(session)) => session.start_timestamp().await,
            Ok(None) => Ok(0),
            Err(error) => Err(error),
        }
    }

    pub async fn last_access_time(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<i64>, SessionError> {
        match self._get_session(session_id).await {
            Ok(Some(session)) => session.last_access_time().await,
            Ok(None) => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub async fn is_valid(&self, session_id: &SessionId) -> bool {
        match self.check_valid(session_id).await {
            Ok(_) => true,
            Err(_) => false,
        }
    }

    pub async fn check_valid(&self, session_id: &SessionId) -> Result<(), SessionError> {
        match self._get_session(session_id).await? {
            Some(_) => Ok(()),
            None => Err(SessionError::NotFound),
        }
    }

    pub async fn timeout(&self, session_id: &SessionId) -> Result<i64, SessionError> {
        match self._get_session(session_id).await? {
            Some(session) => session.timeout().await,
            None => Ok(0),
        }
    }

    pub async fn set_timeout(
        &mut self,
        session_id: &SessionId,
        max_idle_time_in_millis: i64,
    ) -> Result<(), SessionError> {
        if let Some(s) = self._get_session(session_id).await? {
            s.set_timeout(max_idle_time_in_millis).await?;
            self.on_change(&s).await?;
            return Ok(());
        }

        Err(SessionError::Invalid(None))
    }

    pub async fn touch(&self, session_id: &SessionId) -> Result<(), SessionError> {
        if let Some(s) = self._get_session(session_id).await? {
            s.touch().await?;
            self.on_change(&s).await?;
            return Ok(());
        }

        Err(SessionError::Invalid(None))
    }

    pub async fn host(&self, session_id: &SessionId) -> Result<Option<String>, SessionError> {
        match self._get_session(session_id).await {
            Ok(Some(session)) => session.host().await,
            Ok(None) => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub async fn stop(
        &self,
        session_id: &SessionId,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Result<(), SessionError> {
        if let Some(s) = self._get_session(session_id).await? {
            s.stop().await?;
            self.on_stop(&s, req, resp).await?;
            self.notify_stop(s.clone());
            self.after_stopped(s.as_ref()).await?;
            return Ok(());
        }
        Err(SessionError::Invalid(None))
    }

    pub async fn attribute_keys(
        &self,
        session_id: &SessionId,
    ) -> Result<Vec<String>, SessionError> {
        if let Some(s) = self._get_session(session_id).await? {
            return s.attribute_keys().await;
        }

        Err(SessionError::NotFound)
    }

    pub async fn attribute(
        &self,
        session_id: &SessionId,
        key: &str,
    ) -> Result<SessionValue, SessionError> {
        if let Some(s) = self._get_session(session_id).await? {
            if let Some(value) = s.get_attribute(key).await? {
                return Ok(value.clone());
            }
        }

        Err(SessionError::NotFound)
    }

    pub async fn set_attribute(
        &self,
        session_id: &SessionId,
        key: &str,
        value: Option<SessionValue>,
    ) -> Result<(), SessionError> {
        match value {
            Some(session_value) => {
                if let Some(s) = self._get_session(session_id).await? {
                    s.set_attribute(key, session_value).await?;

                    self.on_change(&s).await?;
                }
            }
            None => {
                let _ = self.remove_attribute(session_id, key).await?;
            }
        };

        Ok(())
    }

    pub async fn remove_attribute(
        &self,
        session_id: &SessionId,
        key: &str,
    ) -> Result<SessionValue, SessionError> {
        if let Some(s) = self._get_session(session_id).await? {
            let removed = s.remove_attribute(key).await?;

            if let Some(value) = removed {
                self.on_change(&s).await?;
                return Ok(value);
            }
        }

        Err(SessionError::NotFound)
    }
}

#[async_trait]
impl SessionManager for DefaultSessionManager {
    async fn start(
        &self,
        context: &dyn SessionContext,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Result<Box<dyn Session>, AuthorizationError> {
        let session = self.create_session(context).await?;
        self.apply_global_session_timeout(session.as_ref()).await?;
        self.on_change(&session).await?;
        self.on_start(&session, context, req, resp).await;
        self.notify_start(session.as_ref());

        Ok(Box::new(DelegatingSession::new(
            self.session_dao.clone(),
            session.id().clone(),
        )))
    }

    async fn start_session(
        &self,
        context: &dyn SessionContext,
    ) -> Result<Arc<dyn Session>, SessionError> {
        let session = self.create_session(context).await?;
        self.apply_global_session_timeout(session.as_ref()).await?;
        self.on_change(&session).await?;
        self.notify_start(session.as_ref());

        Ok(Arc::new(DelegatingSession::new(
            self.session_dao.clone(),
            session.id().clone(),
        )))
    }

    async fn get_session(&self, id: &SessionId) -> Result<Arc<dyn Session>, SessionError> {
        self.do_get_session(id).await.map(|s| {
            Arc::new(DelegatingSession::new(
                self.session_dao.clone(),
                s.id().clone(),
            )) as Arc<dyn Session>
        })
    }
}

#[async_trait]
impl NativeSessionManagerExt for DefaultSessionManager {
    #[allow(unused_variables)]
    async fn on_stop(
        &self,
        session: &Arc<dyn Session>,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Result<(), SessionError> {
        if let Some(simple_session) = (session as &dyn Any).downcast_ref::<SimpleSession>() {
            let stop_tt = simple_session.stop_time_stamp();
            simple_session.set_last_access_time(stop_tt);
        }

        self.on_change(session).await
    }

    async fn after_stopped(&self, session: &dyn Session) -> Result<(), SessionError> {
        if self.is_delete_invalid_sessions() {
            self.session_dao.delete(session).await?;
        }
        Ok(())
    }

    async fn on_change(&self, session: &Arc<dyn Session>) -> Result<(), SessionError> {
        self.session_dao.update(session.clone()).await
    }
}

#[async_trait]
impl ValidatingSessionManagerExt for DefaultSessionManager {
    async fn on_expiration(
        &self,
        session: &Arc<dyn Session>,
        _error: SessionError,
        _req: &mut dyn HttpRequest,
        _resp: &mut dyn HttpResponse,
    ) -> Result<(), SessionError> {
        if let Some(simple_session) = (session as &dyn Any).downcast_ref::<SimpleSession>() {
            simple_session.set_expired(true);
        }

        self.on_change(session).await
    }

    async fn get_active_sessions(&self) -> Result<Vec<Arc<dyn Session>>, SessionError> {
        self.session_dao.get_active_sessions().await
    }
}

#[async_trait]
impl ValidatingSessionManager for DefaultSessionManager {
    async fn validate_sessions(&self) -> Result<(), SessionError> {
        let sessions = self.session_dao.get_active_sessions().await?;

        for session in sessions {
            let Some(simple_session) =
                (session.as_ref() as &dyn Any).downcast_ref::<SimpleSession>()
            else {
                continue;
            };

            if ValidatingSession::validate(simple_session).is_ok() {
                continue;
            }

            // The session expired: its last access is recorded before the store
            // drops it, so a listener sees when the session ended.
            simple_session.set_expired(true);
            self.session_dao.update(session.clone()).await?;

            if self.is_delete_invalid_sessions() {
                self.session_dao.delete(session.as_ref()).await?;
            }
        }

        Ok(())
    }
}

impl CacheManagerAware<DefaultCacheManager> for DefaultSessionManager {
    fn set_cache_manager(&mut self, cache_manager: DefaultCacheManager) {
        self.cache_manager = Some(Arc::new(cache_manager));
        self.apply_cache_manager_to_session_dao();
    }
}

impl EventBusAware<DefaultEventBus> for DefaultSessionManager {
    fn set_event_bus(&mut self, event_bus: DefaultEventBus) {
        self.validating_session_manager
            .native_session_manager
            .set_event_bus(event_bus);
    }
}

impl Deref for DefaultSessionManager {
    type Target = DefaultValidatingSessionManager;

    fn deref(&self) -> &Self::Target {
        &self.validating_session_manager
    }
}

impl DerefMut for DefaultSessionManager {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.validating_session_manager
    }
}

impl Default for DefaultSessionManager {
    fn default() -> Self {
        Self {
            session_dao: Arc::new(MemorySessionDAO::default()),
            session_factory: Arc::new(SimpleSessionFactory::default()),
            cache_manager: None,
            delete_invalid_sessions: true,

            validating_session_manager: Default::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::any::Any;
    use std::sync::Arc;

    use super::DefaultSessionManager;
    use crate::core::session::{
        Session,
        mgt::{
            eis::{memory_session_dao::MemorySessionDAO, session_dao::SessionDAO},
            simple_session::SimpleSession,
            validating_session_manager::ValidatingSessionManager,
        },
    };

    #[tokio::test]
    async fn the_sweep_drops_the_sessions_that_expired() {
        let dao = MemorySessionDAO::default();
        let mut manager = DefaultSessionManager::default();
        manager.set_session_dao(dao.clone());

        let live: Arc<dyn Session> = Arc::new(SimpleSession::new("example.org"));
        let expired: Arc<dyn Session> = Arc::new(SimpleSession::new("example.org"));
        dao.create(live.clone()).await.expect("the store creates");
        dao.create(expired.clone())
            .await
            .expect("the store creates");

        if let Some(session) = (expired.as_ref() as &dyn Any).downcast_ref::<SimpleSession>() {
            session.expire();
        }

        manager
            .validate_sessions()
            .await
            .expect("the store is swept");

        assert!(
            dao.read(live.id())
                .await
                .expect("the store reads")
                .is_some(),
            "a session that did not expire stays"
        );
        assert!(
            dao.read(expired.id())
                .await
                .expect("the store reads")
                .is_none(),
            "an expired session is dropped from the store"
        );
    }

    #[tokio::test]
    async fn the_sweep_keeps_an_expired_session_when_the_manager_keeps_it() {
        let dao = MemorySessionDAO::default();
        let mut manager = DefaultSessionManager::default();
        manager.set_session_dao(dao.clone());
        manager.set_delete_invalid_sessions(false);

        let expired: Arc<dyn Session> = Arc::new(SimpleSession::new("example.org"));
        dao.create(expired.clone())
            .await
            .expect("the store creates");
        if let Some(session) = (expired.as_ref() as &dyn Any).downcast_ref::<SimpleSession>() {
            session.expire();
        }

        manager
            .validate_sessions()
            .await
            .expect("the store is swept");

        assert!(
            dao.read(expired.id())
                .await
                .expect("the store reads")
                .is_some(),
            "a manager that keeps invalid sessions keeps the expired one"
        );
    }
}
