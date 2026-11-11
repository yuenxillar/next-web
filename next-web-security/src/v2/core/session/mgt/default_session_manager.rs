//! Shiro's `DefaultSessionManager`: the manager that owns a session store.
//!
//! It ties three pieces together — a store (the [`SessionDAO`]), a factory that
//! mints sessions, and the validating base that sweeps the store on a schedule.
//! `start` creates and stores a session, `get_session` reads one back, and every
//! change is written through the store. The handles it returns are
//! [`DelegatingSession`] values, so a later request sees the state the store
//! holds then rather than a snapshot from the call that created the handle.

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
            executor_service_session_validation_scheduler::ExecutorServiceSessionValidationScheduler,
            native_session_manager::NativeSessionManagerExt,
            session_context::SessionContext,
            session_factory::SessionFactory,
            session_manager::SessionManager,
            session_sweeper::SessionSweeper,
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
    time::Duration,
};
use tracing::trace;

/// A session manager backed by a store, a factory, and the validating base.
///
/// It is the manager an application uses unless it needs to swap the store or the
/// session type. It derefs to [`DefaultValidatingSessionManager`], so the
/// scheduler settings of the base are reachable through it.
#[derive(Clone)]
pub struct DefaultSessionManager {
    session_dao: Arc<dyn SessionDAO>,
    session_factory: Arc<dyn SessionFactory>,
    cache_manager: Option<Arc<dyn CacheManager>>,
    delete_invalid_sessions: bool,

    pub(crate) validating_session_manager: DefaultValidatingSessionManager,
}

impl DefaultSessionManager {
    /// Replaces the store the manager reads and writes sessions through.
    ///
    /// Sessions that were created before the call stay in the old store and are
    /// no longer reachable through this manager.
    ///
    /// # Arguments
    ///
    /// * `session_dao` - The store to use from now on.
    pub fn set_session_dao(&mut self, session_dao: Arc<dyn SessionDAO>) {
        self.session_dao = session_dao;

        // A scheduler that was created for the previous store would keep sweeping
        // sessions this manager no longer reads. It is dropped here and created
        // again, over the new store, on the next session.
        self.reset_session_validation_scheduler();

        self.apply_cache_manager_to_session_dao();
    }

    /// Returns the store the manager reads and writes sessions through.
    pub fn get_session_dao(&self) -> &Arc<dyn SessionDAO> {
        &self.session_dao
    }

    /// Returns the factory the manager mints sessions with.
    pub fn get_session_factory(&self) -> &Arc<dyn SessionFactory> {
        &self.session_factory
    }

    /// Replaces the factory the manager mints sessions with.
    ///
    /// Sessions that already exist keep the type they were minted as; only the
    /// sessions created afterwards use the new factory.
    ///
    /// # Arguments
    ///
    /// * `session_factory` - The factory to use from now on.
    pub fn set_session_factory(&mut self, session_factory: Arc<dyn SessionFactory>) {
        self.session_factory = session_factory;
    }

    /// Returns whether the manager drops a session from the store once it is
    /// found to be stopped or expired.
    pub fn is_delete_invalid_sessions(&self) -> bool {
        self.delete_invalid_sessions
    }

    /// Sets whether the manager drops a session from the store once it is found
    /// to be stopped or expired.
    ///
    /// A deployment that keeps expired sessions for auditing turns this off; the
    /// store then keeps them until another process removes them.
    ///
    /// # Arguments
    ///
    /// * `delete_invalid_sessions` - Whether an invalid session is removed.
    pub fn set_delete_invalid_sessions(&mut self, delete_invalid_sessions: bool) {
        self.delete_invalid_sessions = delete_invalid_sessions;
    }

    /// Starts the sweep of the store this manager owns, creating the scheduler
    /// when the manager was not given one.
    ///
    /// Apache Shiro creates a scheduler in `AbstractValidatingSessionManager`,
    /// which is the manager itself and can hand its own reference to the task. This
    /// port cannot: the scheduler lives in a field of the manager, so a task that
    /// held the manager would hold the scheduler that holds it. The scheduler is
    /// therefore built over a [`SessionSweeper`], which holds the store instead of
    /// the manager, and the two never point at each other.
    ///
    /// The scheduler is only installed when the sweep is enabled, a session store
    /// has to be swept, and a Tokio runtime is running in the calling thread — a
    /// manager used from a plain `main` or a synchronous test has nowhere to run
    /// the task, and starting it there would only log an error on every session.
    /// A scheduler the deployment installed itself is never replaced.
    ///
    /// The interval is read once, when the scheduler is created: a manager whose
    /// interval is changed afterwards keeps sweeping on the interval it started
    /// with until it is stopped and started again.
    pub(crate) fn enable_session_validation_if_necessary(&self) {
        if self.is_session_validation_scheduler_enabled()
            && self.get_session_validation_scheduler().is_none()
            && tokio::runtime::Handle::try_current().is_ok()
        {
            let sweeper = SessionSweeper::new(self.session_dao.clone())
                .with_delete_invalid_sessions(self.delete_invalid_sessions);
            let interval =
                Duration::from_millis(self.get_session_validation_interval().max(1) as u64);

            if self
                .validating_session_manager
                .install_session_validation_scheduler_if_absent(
                    ExecutorServiceSessionValidationScheduler::with_interval(
                        Arc::new(sweeper),
                        interval,
                    ),
                )
            {
                trace!(
                    "Created a session validation scheduler for the store of this manager, \
                     interval: {} ms",
                    interval.as_millis()
                );
            }
        }

        self.validating_session_manager
            .enable_session_validation_if_necessary();
    }

    /// Creates a session from the context, stores it, and returns the stored one.
    ///
    /// The validation scheduler is started first, and created when the manager was
    /// not given one, so a freshly built manager begins sweeping its store as soon
    /// as its first session is created.
    ///
    /// # Arguments
    ///
    /// * `ctx` - What the session is created with.
    ///
    /// # Errors
    ///
    /// Returns the error of a store that cannot create the session.
    pub async fn create_session(
        &self,
        ctx: &dyn SessionContext,
    ) -> Result<Arc<dyn Session>, SessionError> {
        self.enable_session_validation_if_necessary();

        let session = self.new_session_instance(ctx);
        self.create(session.clone()).await?;

        Ok(session)
    }

    /// Mints a session from the context without storing it.
    ///
    /// The session is not visible to [`DefaultSessionManager::get_session`] until
    /// it is stored with [`DefaultSessionManager::create`].
    ///
    /// # Arguments
    ///
    /// * `ctx` - What the session is created with.
    pub fn new_session_instance(&self, ctx: &dyn SessionContext) -> Arc<dyn Session> {
        self.session_factory.create_session(ctx)
    }

    /// Stores a session.
    ///
    /// Use [`DefaultSessionManager::create_session`] unless the session was minted
    /// elsewhere: it starts the sweep and mints the session first.
    ///
    /// # Arguments
    ///
    /// * `session` - The session to store.
    ///
    /// # Errors
    ///
    /// Returns the error of a store that cannot create the session.
    pub async fn create(&self, session: Arc<dyn Session>) -> Result<(), SessionError> {
        self.session_dao.create(session).await
    }

    /// Returns the stored session for the identifier, ready to be used.
    ///
    /// The session is validated before it is returned; an invalid session is
    /// dropped from the store when the manager is configured to, and its error is
    /// returned. A valid session has its access time recorded and is written back,
    /// so reading a session is what keeps it alive.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NotFound`] when the store holds no such session,
    /// the error of the validation when the session stopped or expired, and the
    /// error of a store that cannot read, update, or delete.
    pub async fn do_get_session(
        &self,
        session_id: &SessionId,
    ) -> Result<Arc<dyn Session>, SessionError> {
        self.enable_session_validation_if_necessary();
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
        self.enable_session_validation_if_necessary();

        self.retrieve_session_from_data_source(session_id).await
    }
    /// Drops a session that expired from the store, when the manager is
    /// configured to delete invalid sessions.
    ///
    /// This is the hook the sweep calls once it has recorded the expiry.
    ///
    /// # Arguments
    ///
    /// * `session` - The session that expired.
    ///
    /// # Errors
    ///
    /// Returns the error of a store that cannot delete the session.
    pub async fn after_expired(&self, session: &dyn Session) -> Result<(), SessionError> {
        if self.is_delete_invalid_sessions() {
            self.session_dao.delete(session).await?;
        }
        Ok(())
    }

    /// Returns the stored session without validating it or recording an access.
    ///
    /// [`DefaultSessionManager::do_get_session`] is the variant a request path
    /// uses; this one is for a caller that only wants what the store holds.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session.
    ///
    /// # Errors
    ///
    /// Returns the error of a store that cannot read.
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
    /// Returns the creation time of the session, or `0` when the store holds no
    /// such session.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session.
    ///
    /// # Errors
    ///
    /// Returns the error of a store that cannot read.
    pub async fn start_time_stamp(&self, session_id: &SessionId) -> Result<i64, SessionError> {
        match self._get_session(session_id).await {
            Ok(Some(session)) => session.start_timestamp().await,
            Ok(None) => Ok(0),
            Err(error) => Err(error),
        }
    }

    /// Returns the last access time of the session, or `None` when the store
    /// holds no such session.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session.
    ///
    /// # Errors
    ///
    /// Returns the error of a store that cannot read.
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

    /// Returns whether the store holds the session.
    ///
    /// Any error — a missing session and a failing store alike — is reported as
    /// `false`, so call [`DefaultSessionManager::check_valid`] when the two have
    /// to be told apart.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session.
    pub async fn is_valid(&self, session_id: &SessionId) -> bool {
        match self.check_valid(session_id).await {
            Ok(_) => true,
            Err(_) => false,
        }
    }

    /// Returns `Ok(())` when the store holds the session.
    ///
    /// The session itself is not validated: a stopped or expired session that is
    /// still stored is reported as present.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NotFound`] when the store holds no such session,
    /// and the error of a store that cannot read.
    pub async fn check_valid(&self, session_id: &SessionId) -> Result<(), SessionError> {
        match self._get_session(session_id).await? {
            Some(_) => Ok(()),
            None => Err(SessionError::NotFound),
        }
    }

    /// Returns the idle timeout of the session, or `0` when the store holds no
    /// such session.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session.
    ///
    /// # Errors
    ///
    /// Returns the error of a store that cannot read.
    pub async fn timeout(&self, session_id: &SessionId) -> Result<i64, SessionError> {
        match self._get_session(session_id).await? {
            Some(session) => session.timeout().await,
            None => Ok(0),
        }
    }

    /// Sets the idle timeout of the session and writes the change back.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session.
    /// * `max_idle_time_in_millis` - The idle timeout in milliseconds; a negative
    ///   value means the session never expires.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::Invalid`] when the store holds no such session,
    /// and the error of a store that cannot read or update.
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

    /// Records the current time as the last access of the session and writes the
    /// change back.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::Invalid`] when the store holds no such session,
    /// and the error of a store that cannot read or update.
    pub async fn touch(&self, session_id: &SessionId) -> Result<(), SessionError> {
        if let Some(s) = self._get_session(session_id).await? {
            s.touch().await?;
            self.on_change(&s).await?;
            return Ok(());
        }

        Err(SessionError::Invalid(None))
    }

    /// Returns the host the session was created for, or `None` when the store
    /// holds no such session or recorded no host.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session.
    ///
    /// # Errors
    ///
    /// Returns the error of a store that cannot read.
    pub async fn host(&self, session_id: &SessionId) -> Result<Option<String>, SessionError> {
        match self._get_session(session_id).await {
            Ok(Some(session)) => session.host().await,
            Ok(None) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Stops the session, writes it back, notifies the listeners, and drops it
    /// from the store when the manager is configured to.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session.
    /// * `req` - The request that stopped the session; the manager's hook may
    ///   write the response, for example to clear a session cookie.
    /// * `resp` - The response of the request.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::Invalid`] when the store holds no such session,
    /// and the error of a session or a store that cannot stop, update, or delete.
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

    /// Returns the names of the attributes of the session.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NotFound`] when the store holds no such session,
    /// and the error of a store or a session that cannot read.
    pub async fn attribute_keys(
        &self,
        session_id: &SessionId,
    ) -> Result<Vec<String>, SessionError> {
        if let Some(s) = self._get_session(session_id).await? {
            return s.attribute_keys().await;
        }

        Err(SessionError::NotFound)
    }

    /// Returns the attribute stored under the key.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session.
    /// * `key` - The name of the attribute.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NotFound`] when the store holds no such session or
    /// the session holds no such attribute, and the error of a store or a session
    /// that cannot read.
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

    /// Stores the attribute under the key, or removes it when the value is
    /// `None`, and writes the change back.
    ///
    /// A present value on a session the store does not hold is a no-op that
    /// reports success; a `None` value on such a session reports
    /// [`SessionError::NotFound`], because the removal asks the session itself.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session.
    /// * `key` - The name of the attribute.
    /// * `value` - The value to store, or `None` to remove the attribute.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NotFound`] when a removal meets no such session or
    /// no such attribute, and the error of a store or a session that cannot read,
    /// write, or update.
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

    /// Removes the attribute and returns the value it held, and writes the change
    /// back.
    ///
    /// # Arguments
    ///
    /// * `session_id` - The identifier of the session.
    /// * `key` - The name of the attribute.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NotFound`] when the store holds no such session or
    /// the session held no such attribute, and the error of a store or a session
    /// that cannot read, remove, or update.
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
    use std::time::Duration;

    use super::DefaultSessionManager;
    use crate::core::session::{
        Session,
        mgt::{
            default_session_context::DefaultSessionContext,
            eis::{memory_session_dao::MemorySessionDAO, session_dao::SessionDAO},
            simple_session::SimpleSession,
            validating_session_manager::ValidatingSessionManager,
        },
    };

    #[tokio::test]
    async fn the_manager_sweeps_its_store_without_being_given_a_scheduler() {
        let dao = Arc::new(MemorySessionDAO::default()) as Arc<dyn SessionDAO>;
        let mut manager = DefaultSessionManager::default();
        manager.set_session_dao(dao.clone());
        manager.set_session_validation_interval(5);

        let context = DefaultSessionContext::default();
        let session = manager
            .create_session(&context)
            .await
            .expect("the store creates the session");

        assert!(
            manager.get_session_validation_scheduler().is_some(),
            "creating a session is what creates the scheduler"
        );

        if let Some(simple) = (session.as_ref() as &dyn Any).downcast_ref::<SimpleSession>() {
            simple.expire();
        }

        tokio::time::sleep(Duration::from_millis(300)).await;

        assert!(
            dao.read(session.id())
                .await
                .expect("the store reads")
                .is_none(),
            "the scheduler the manager created removed the expired session"
        );
    }

    #[tokio::test]
    async fn a_manager_whose_sweep_is_disabled_creates_no_scheduler() {
        let mut manager = DefaultSessionManager::default();
        manager.set_session_validation_scheduler_enabled(false);

        let context = DefaultSessionContext::default();
        manager
            .create_session(&context)
            .await
            .expect("the store creates the session");

        assert!(
            manager.get_session_validation_scheduler().is_none(),
            "a manager that was told not to sweep starts no task"
        );
    }

    #[tokio::test]
    async fn replacing_the_store_replaces_the_sweep() {
        let first = Arc::new(MemorySessionDAO::default()) as Arc<dyn SessionDAO>;
        let second = Arc::new(MemorySessionDAO::default()) as Arc<dyn SessionDAO>;
        let mut manager = DefaultSessionManager::default();
        manager.set_session_dao(first.clone());

        let context = DefaultSessionContext::default();
        let session = manager
            .create_session(&context)
            .await
            .expect("the store creates the session");

        manager.set_session_dao(second.clone());

        assert!(
            manager.get_session_validation_scheduler().is_none(),
            "the scheduler of the old store is stopped and dropped"
        );
        assert!(
            !first
                .get_active_sessions()
                .await
                .expect("the store lists")
                .is_empty(),
            "the session of the old store stays there for the deployment to migrate"
        );
        assert!(
            second
                .get_active_sessions()
                .await
                .expect("the store lists")
                .is_empty(),
            "the new store starts empty"
        );
        drop(session);
    }

    #[tokio::test]
    async fn the_sweep_drops_the_sessions_that_expired() {
        let dao = Arc::new(MemorySessionDAO::default()) as Arc<dyn SessionDAO>;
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
        let dao = Arc::new(MemorySessionDAO::default()) as Arc<dyn SessionDAO>;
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
