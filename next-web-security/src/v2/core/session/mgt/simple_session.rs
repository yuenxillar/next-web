use crate::core::session::{
    Session, SessionError, SessionId, SessionValue, mgt::validating_session::ValidatingSession,
};
use chrono::{DateTime, Utc};
use next_web_core::Uuid;
use next_web_core::any::any_map::AnyMap;
use next_web_core::async_trait;
use next_web_core::error::BoxError;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, atomic::AtomicI64};
use tracing::debug;

#[derive(Clone)]
pub struct SimpleSession {
    id: SessionId,
    start_time: Arc<AtomicI64>,
    stop_time: Arc<AtomicI64>,
    last_access_time: Arc<AtomicI64>,
    timeout: Arc<AtomicI64>,
    #[cfg(feature = "v2-redis")]
    storage_revision: Arc<AtomicI64>,
    expired: Arc<AtomicBool>,
    host: Option<String>,
    attributes: AnyMap<String, SessionValue>,
}

impl SimpleSession {
    #[cfg(feature = "v2-redis")]
    pub(crate) fn storage_revision(&self) -> i64 {
        self.storage_revision.load(Ordering::Relaxed)
    }

    #[cfg(feature = "v2-redis")]
    pub(crate) fn set_storage_revision(&self, revision: i64) {
        self.storage_revision.store(revision, Ordering::Relaxed);
    }

    const DEFAULT_GLOBAL_SESSION_TIMEOUT: i64 = 30 * 60 * 1000;

    const MILLIS_PER_SECOND: i64 = 1000;
    const MILLIS_PER_MINUTE: i64 = 60 * Self::MILLIS_PER_SECOND;

    pub fn new(host: impl ToString) -> Self {
        let mut session = Self::default();
        session.host = Some(host.to_string());

        session
    }

    pub fn set_id(&mut self, id: SessionId) {
        self.id = id;
    }

    pub fn set_start_time(&mut self, start_time: i64) {
        self.start_time = Arc::new(AtomicI64::new(start_time));
    }

    pub fn set_stop_time(&mut self, stop_time: i64) {
        self.stop_time = Arc::new(AtomicI64::new(stop_time));
    }

    pub fn set_last_access_time(&self, last_access_time: i64) {
        self.last_access_time
            .store(last_access_time, Ordering::Relaxed);
    }

    pub fn set_expired(&self, expired: bool) {
        self.expired.store(expired, Ordering::Relaxed);
    }

    pub fn set_host(&mut self, host: impl ToString) {
        self.host = Some(host.to_string());
    }

    pub fn set_attributes(&mut self, attributes: AnyMap<String, SessionValue>) {
        self.attributes = attributes;
    }

    pub async fn restore(
        id: SessionId,
        host: Option<String>,
        start_time: i64,
        last_access_time: i64,
        timeout: i64,
        attributes: HashMap<String, SessionValue>,
    ) -> Self {
        let mut session = Self::default();
        session.id = id;
        session.host = host;
        session.start_time = Arc::new(AtomicI64::new(start_time));
        session.last_access_time = Arc::new(AtomicI64::new(last_access_time));
        session.timeout = Arc::new(AtomicI64::new(timeout));
        for (key, value) in attributes {
            session.attributes.insert(key, value).await;
        }
        session
    }

    pub fn attributes(&self) -> &AnyMap<String, SessionValue> {
        &self.attributes
    }

    /// Returns whether the session was stopped.
    pub fn is_stopped(&self) -> bool {
        self.stop_time.load(Ordering::Relaxed) != 0
    }

    /// Stops the session and marks it expired.
    pub fn expire(&self) {
        self.stop_now();
        self.expired.store(true, Ordering::Relaxed);
    }

    /// Returns whether the session has been idle for longer than its timeout.
    pub fn is_timeout(&self) -> Result<bool, BoxError> {
        if self.expired.load(Ordering::Relaxed) {
            return Ok(true);
        }

        let timeout = self.timeout_value();
        if timeout >= 0 {
            let last_access_time = match self.last_access_time_stamp() {
                Some(last_access_time) => last_access_time,
                None => return Err(format!("Last access time is not set").into()),
            };

            return Ok(last_access_time < (Utc::now().timestamp_millis() - timeout));
        }

        debug!(
            "No timeout for session with id [{}].  Session is not considered expired.",
            self.id
        );

        Ok(false)
    }

    /// Returns the timeout of the session in milliseconds.
    pub fn timeout_value(&self) -> i64 {
        self.timeout.load(Ordering::Relaxed)
    }

    /// Returns the time of the last access to the session.
    pub fn last_access_time_stamp(&self) -> Option<i64> {
        let value = self.last_access_time.load(Ordering::Relaxed);
        match value {
            0 => None,
            _ => Some(value),
        }
    }

    /// Records the stop time, unless the session was already stopped.
    pub fn stop_now(&self) {
        if self.stop_time.load(Ordering::Relaxed) == 0 {
            self.stop_time
                .store(Utc::now().timestamp_millis(), Ordering::Relaxed);
        }
    }

    pub fn is_expired(&self) -> bool {
        self.expired.load(Ordering::Relaxed)
    }

    pub fn stop_time_stamp(&self) -> i64 {
        self.stop_time.load(Ordering::Relaxed)
    }
}

#[async_trait]
impl Session for SimpleSession {
    fn id(&self) -> &SessionId {
        &self.id
    }

    async fn start_timestamp(&self) -> Result<i64, SessionError> {
        Ok(self.start_time.load(Ordering::Relaxed))
    }

    async fn last_access_time(&self) -> Result<Option<i64>, SessionError> {
        Ok(self.last_access_time_stamp())
    }

    async fn timeout(&self) -> Result<i64, SessionError> {
        Ok(self.timeout_value())
    }

    async fn set_timeout(&self, timeout: i64) -> Result<(), SessionError> {
        self.timeout.store(timeout, Ordering::Relaxed);
        Ok(())
    }

    async fn host(&self) -> Result<Option<String>, SessionError> {
        Ok(self.host.clone())
    }

    async fn touch(&self) -> Result<(), SessionError> {
        self.last_access_time
            .store(Utc::now().timestamp_millis(), Ordering::Relaxed);
        Ok(())
    }

    async fn stop(&self) -> Result<(), SessionError> {
        self.stop_now();
        Ok(())
    }

    async fn attribute_keys(&self) -> Result<Vec<String>, SessionError> {
        Ok(self.attributes().keys().await)
    }

    async fn get_attribute(&self, key: &str) -> Result<Option<SessionValue>, SessionError> {
        <Self as Session>::validate(self)?;
        Ok(self.attributes().get(key).await)
    }

    async fn set_attribute(&self, key: &str, value: SessionValue) -> Result<(), SessionError> {
        let attr = self.attributes();
        if let SessionValue::Null = value {
            attr.remove(key).await;
        } else {
            attr.insert(key.to_string(), value).await;
        }

        Ok(())
    }

    async fn remove_attribute(&self, key: &str) -> Result<Option<SessionValue>, SessionError> {
        <Self as Session>::validate(self)?;
        Ok(self.attributes().remove(key).await)
    }

    fn validate(&self) -> Result<(), SessionError> {
        <Self as ValidatingSession>::validate(self)
    }
}

impl ValidatingSession for SimpleSession {
    fn is_valid(&self) -> bool {
        !self.is_stopped() && !self.is_expired()
    }

    fn validate(&self) -> Result<(), SessionError> {
        if self.is_stopped() {
            return Err(SessionError::Stopped(format!("Session with id [{}]] has been explicitly stopped.  No further interaction under this session is allowed.", self.id).into()));
        }

        let timed_out = self
            .is_timeout()
            .map_err(|error| SessionError::Invalid(Some(error.to_string())))?;
        if timed_out {
            self.expire();

            let last_access_time = self.last_access_time_stamp();
            let timeout = self.timeout_value();
            let id = &self.id;

            let msg = format!("Session with id [{}] has expired. Last access time: {}.  Current time: {}.  Session timeout is set to
                {} seconds ({} minutes)", id,
                last_access_time.and_then(DateTime::from_timestamp_millis).map(|time| time.format("%Y-%m-%d %H:%M").to_string())
                    .unwrap_or("Unknown".to_string()),
                Utc::now().format("%Y-%m-%d %H:%M"),
                timeout / Self::MILLIS_PER_SECOND,
                timeout / Self::MILLIS_PER_MINUTE );

            return Err(SessionError::Expired(Some(msg)));
        }

        Ok(())
    }
}

impl Default for SimpleSession {
    fn default() -> Self {
        let now = Utc::now().timestamp_millis();
        Self {
            id: SessionId::String(Uuid::new_v4().to_string()),
            timeout: Arc::new(AtomicI64::new(Self::DEFAULT_GLOBAL_SESSION_TIMEOUT)),
            #[cfg(feature = "v2-redis")]
            storage_revision: Arc::new(AtomicI64::new(0)),
            start_time: Arc::new(AtomicI64::new(now)),
            stop_time: Arc::new(AtomicI64::new(0)),
            last_access_time: Arc::new(AtomicI64::new(now)),
            expired: Arc::new(AtomicBool::new(false)),
            attributes: AnyMap::new(),
            host: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::SimpleSession;
    use crate::core::session::{
        Session, SessionError, SessionId, mgt::validating_session::ValidatingSession,
    };

    #[tokio::test]
    async fn a_session_past_its_idle_timeout_is_rejected() {
        let session = SimpleSession::new("example.org");
        session.set_timeout(0).await.expect("the timeout is set");
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;

        assert!(matches!(
            ValidatingSession::validate(&session),
            Err(SessionError::Expired(_))
        ));
    }

    #[tokio::test]
    async fn missing_last_access_time_is_an_invalid_session_not_a_live_one() {
        let session = SimpleSession::restore(
            SessionId::String("missing-access-time".into()),
            None,
            1,
            0,
            0,
            HashMap::new(),
        )
        .await;

        assert!(matches!(
            ValidatingSession::validate(&session),
            Err(SessionError::Invalid(_))
        ));
    }
}
