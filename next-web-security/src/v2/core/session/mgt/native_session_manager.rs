use std::{collections::HashSet, sync::Arc};

use next_web_core::{
    async_trait,
    http::{HttpRequest, HttpResponse},
};

use crate::core::{
    session::{
        Session, SessionError, SessionId,
        mgt::{session_context::SessionContext, session_manager::SessionManager},
    },
    util::object::Object,
};

pub trait NativeSessionManager
where
    Self: Send + Sync,
    Self: SessionManager,
{
    fn start_time_stamp(&self, session_id: &SessionId) -> i64;

    fn last_access_time(&self, session_id: &SessionId) -> i64;

    fn is_valid(&self, session_id: &SessionId) -> bool;

    fn check_valid(&self, session_id: &SessionId) -> Result<(), SessionError>;

    fn timeout(&self, session_id: &SessionId) -> Result<i64, SessionError>;

    fn set_timeout(
        &mut self,
        session_id: &SessionId,
        max_idle_time_in_millis: i64,
    ) -> Result<(), SessionError>;

    fn touch(&self, session_id: &SessionId) -> Result<(), SessionError>;

    fn host(&self, session_id: &SessionId) -> Option<&str>;

    fn stop(&self, session_id: &SessionId) -> Result<(), SessionError>;

    fn attribute_keys(&self, session_id: &SessionId) -> Result<HashSet<String>, SessionError>;

    fn attribute(&self, session_id: &SessionId, key: &str) -> Result<Object, SessionError>;

    fn set_attribute(
        &self,
        session_id: &SessionId,
        key: &str,
        value: Object,
    ) -> Result<(), SessionError>;

    fn remove_attribute(&self, session_id: &SessionId, key: &str) -> Result<Object, SessionError>;
}

#[async_trait]
pub trait NativeSessionManagerExt
where
    Self: Send + Sync,
{
    #[allow(unused_variables)]
    async fn on_start(
        &self,
        session: &Arc<dyn Session>,
        ctx: &dyn SessionContext,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) {
    }

    async fn on_stop(
        &self,
        session: &Arc<dyn Session>,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Result<(), SessionError>;

    async fn after_stopped(&self, _session: &dyn Session) -> Result<(), SessionError> {
        Ok(())
    }

    async fn on_change(&self, _session: &Arc<dyn Session>) -> Result<(), SessionError> {
        Ok(())
    }
}
