//! Shiro's `ProxiedSession`: a thin wrapper that forwards to another session.
//!
//! It exists so that a caller can hide the concrete type of a session behind
//! another function layer — a listener is handed one, and the application never
//! sees the type the manager chose.

use std::sync::Arc;

use next_web_core::async_trait;

use super::{Session, SessionError};
use crate::core::session::{SessionId, SessionValue};

/// A session that forwards every call to the session it wraps.
///
/// Forwarding is unconditional: the wrapper adds no validation, no locking, and
/// no caching, so the behaviour and the errors of the wrapped session are the
/// behaviour and the errors of this one.
#[derive(Clone)]
pub struct ProxiedSession {
    delegate: Arc<dyn Session>,
}

impl ProxiedSession {
    /// Creates a wrapper around the given session.
    ///
    /// # Arguments
    ///
    /// * `delegate` - The session every call is forwarded to.
    pub fn new(delegate: Arc<dyn Session>) -> Self {
        Self { delegate }
    }
}

#[async_trait]
impl Session for ProxiedSession {
    fn id(&self) -> &SessionId {
        self.delegate.id()
    }

    async fn start_timestamp(&self) -> Result<i64, SessionError> {
        self.delegate.start_timestamp().await
    }

    async fn last_access_time(&self) -> Result<Option<i64>, SessionError> {
        self.delegate.last_access_time().await
    }

    async fn timeout(&self) -> Result<i64, SessionError> {
        self.delegate.timeout().await
    }

    async fn set_timeout(&self, timeout: i64) -> Result<(), SessionError> {
        self.delegate.set_timeout(timeout).await
    }

    async fn host(&self) -> Result<Option<String>, SessionError> {
        self.delegate.host().await
    }

    async fn touch(&self) -> Result<(), SessionError> {
        self.delegate.touch().await
    }

    async fn stop(&self) -> Result<(), SessionError> {
        self.delegate.stop().await
    }

    async fn attribute_keys(&self) -> Result<Vec<String>, SessionError> {
        self.delegate.attribute_keys().await
    }

    async fn get_attribute(&self, key: &str) -> Result<Option<SessionValue>, SessionError> {
        self.delegate.get_attribute(key).await
    }

    async fn set_attribute(&self, key: &str, value: SessionValue) -> Result<(), SessionError> {
        self.delegate.set_attribute(key, value).await
    }

    async fn remove_attribute(&self, key: &str) -> Result<Option<SessionValue>, SessionError> {
        self.delegate.remove_attribute(key).await
    }

    fn validate(&self) -> Result<(), SessionError> {
        self.delegate.validate()
    }
}

// impl ValidatingSession for ProxiedSession {
//     fn is_valid(&self) -> bool {
//         self.delegate.is_valid()
//     }

//     fn validate(&self) -> Result<(), BoxError> {
//         self.delegate.validate()
//     }
// }
