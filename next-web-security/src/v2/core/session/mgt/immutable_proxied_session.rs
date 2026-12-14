//! Shiro's `ImmutableProxiedSession`: a read-only view of a session.
//!
//! A listener is told about a session that stopped or expired, and it has no
//! business changing it. This wrapper forwards the reads and rejects every write
//! with [`SessionError::Invalid`], so a listener that tries to revive a session
//! finds out at once instead of corrupting the state of one the manager has
//! already given up.

use std::sync::Arc;

use next_web_core::async_trait;

use crate::core::session::{
    Session, SessionError, SessionId, SessionValue, proxied_session::ProxiedSession,
};

/// A session that can be read but not changed.
///
/// Every read is forwarded to the wrapped session, and every write fails. The
/// identifier is the one of the wrapped session, so a listener can still key its
/// own records by it.
#[derive(Clone)]
pub struct ImmutableProxiedSession(pub(crate) ProxiedSession);

impl ImmutableProxiedSession {
    /// Creates a read-only view of the given session.
    ///
    /// # Arguments
    ///
    /// * `delegate` - The session every read is forwarded to.
    pub fn new(delegate: Arc<dyn Session>) -> Self {
        Self(ProxiedSession::new(delegate))
    }

    /// Returns the error every write of this view reports.
    ///
    /// The error is [`SessionError::Invalid`] with a fixed explanation, which the
    /// methods that cannot change the session return.
    pub fn error<T>(&self) -> Result<T, SessionError> {
        Err(SessionError::Invalid(Some(
            "This session is immutable and read-only - it cannot be altered.
            This is usually because the session has been stopped or expired already."
                .to_string(),
        )))
    }
}

#[async_trait]
impl Session for ImmutableProxiedSession {
    fn id(&self) -> &SessionId {
        self.0.id()
    }

    async fn start_timestamp(&self) -> Result<i64, SessionError> {
        self.0.start_timestamp().await
    }

    async fn last_access_time(&self) -> Result<Option<i64>, SessionError> {
        self.0.last_access_time().await
    }

    async fn timeout(&self) -> Result<i64, SessionError> {
        self.0.timeout().await
    }

    async fn set_timeout(&self, _timeout: i64) -> Result<(), SessionError> {
        self.error()
    }

    async fn host(&self) -> Result<Option<String>, SessionError> {
        self.0.host().await
    }

    async fn touch(&self) -> Result<(), SessionError> {
        self.error()
    }

    async fn stop(&self) -> Result<(), SessionError> {
        self.error()
    }

    async fn attribute_keys(&self) -> Result<Vec<String>, SessionError> {
        self.0.attribute_keys().await
    }

    async fn get_attribute(&self, key: &str) -> Result<Option<SessionValue>, SessionError> {
        self.0.get_attribute(key).await
    }

    async fn set_attribute(&self, _key: &str, _value: SessionValue) -> Result<(), SessionError> {
        self.error()
    }

    async fn remove_attribute(&self, _key: &str) -> Result<Option<SessionValue>, SessionError> {
        self.error()
    }

    fn validate(&self) -> Result<(), SessionError> {
        self.0.validate()
    }
}

// impl ValidatingSession for ImmutableProxiedSession {
//     fn is_valid(&self) -> bool {
//         self.0.is_valid()
//     }

//     fn validate(&self) -> Result<(), BoxError> {
//         self.0.validate()
//     }
// }
