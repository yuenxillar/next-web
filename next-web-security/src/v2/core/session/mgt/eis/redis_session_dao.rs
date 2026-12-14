//! A session store backed by Redis, for deployments of several processes.
//!
//! A session is a JSON document under `<prefix>:<id>` with the timeout as its
//! expiry, so a session that is never touched disappears from Redis on its own.
//! Creation refuses an identifier that is already taken, and an update is a
//! compare-and-set on a revision counter, so a request that read a stale snapshot
//! cannot overwrite the state another request wrote, and cannot recreate a session
//! that a logout removed.

use std::{collections::HashMap, sync::Arc};

use next_web_core::any::AnyValue;
use next_web_core::async_trait;
use redis::{AsyncCommands, Client};
use serde::{Deserialize, Serialize};
use std::any::Any;

use crate::core::{
    session::{
        Session, SessionError, SessionId, SessionValue,
        mgt::{eis::session_dao::SessionDAO, simple_session::SimpleSession},
    },
    subject::{
        principal_collection::PrincipalCollection,
        simple_principal_collection::SimplePrincipalCollection,
    },
};

/// A Redis-backed session DAO for applications with multiple processes.
///
/// It accepts only [`SimpleSession`] values, because the state it persists is the
/// one that type exposes. An attribute it cannot serialize — an application object
/// that is not a principal collection — is refused with
/// [`SessionError::UnsupportedAttribute`] instead of being dropped silently.
#[derive(Clone)]
pub struct RedisSessionDAO {
    client: Client,
    key_prefix: String,
}

impl RedisSessionDAO {
    /// Creates a DAO using a Redis URL and a namespace for its keys.
    ///
    /// The client is not connected by this call: the URL is parsed, and the
    /// connection is opened by the first operation that needs one.
    ///
    /// # Arguments
    ///
    /// * `url` - The URL of the Redis instance, for example `redis://127.0.0.1/`.
    /// * `key_prefix` - The namespace every key is put under; it must not be
    ///   blank, so two deployments cannot share a key space by accident.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::Store`] when the URL cannot be parsed or the prefix
    /// is blank.
    pub fn new(url: &str, key_prefix: impl Into<String>) -> Result<Self, SessionError> {
        let client = Client::open(url).map_err(|error| SessionError::Store(error.to_string()))?;
        let key_prefix = key_prefix.into();
        if key_prefix.trim().is_empty() {
            return Err(SessionError::Store(
                "Redis session key prefix must not be empty".into(),
            ));
        }

        Ok(Self { client, key_prefix })
    }

    fn key(&self, id: &SessionId) -> String {
        format!("{}:{}", self.key_prefix, id)
    }

    fn store_error(error: impl ToString) -> SessionError {
        SessionError::Store(error.to_string())
    }
}

#[async_trait]
impl SessionDAO for RedisSessionDAO {
    async fn create(&self, session: Arc<dyn Session>) -> Result<(), SessionError> {
        let simple = (session.as_ref() as &dyn Any)
            .downcast_ref::<SimpleSession>()
            .ok_or_else(|| {
                SessionError::Store("Redis DAO requires SimpleSession snapshots".into())
            })?;
        let mut stored = StoredSession::from_session(session.as_ref()).await?;
        stored.revision = 1;
        let encoded = serde_json::to_vec(&stored).map_err(Self::store_error)?;
        let mut connection = self
            .client
            .get_multiplexed_async_connection()
            .await
            .map_err(Self::store_error)?;
        let mut command = redis::cmd("SET");
        command.arg(self.key(session.id())).arg(encoded).arg("NX");
        if let Some(ttl) = stored.remaining_ttl() {
            command.arg("PX").arg(ttl);
        }
        let created: Option<String> = command
            .query_async(&mut connection)
            .await
            .map_err(Self::store_error)?;
        if created.is_none() {
            return Err(SessionError::Store(
                "Session identifier already exists".into(),
            ));
        }
        simple.set_storage_revision(1);
        Ok(())
    }

    async fn read(&self, session_id: &SessionId) -> Result<Option<Arc<dyn Session>>, SessionError> {
        let mut connection = self
            .client
            .get_multiplexed_async_connection()
            .await
            .map_err(Self::store_error)?;
        let encoded: Option<Vec<u8>> = connection
            .get(self.key(session_id))
            .await
            .map_err(Self::store_error)?;
        match encoded {
            Some(bytes) => {
                let stored =
                    serde_json::from_slice::<StoredSession>(&bytes).map_err(Self::store_error)?;
                Ok(Some(stored.into_session().await?))
            }
            None => Ok(None),
        }
    }

    async fn update(&self, session: Arc<dyn Session>) -> Result<(), SessionError> {
        let simple = (session.as_ref() as &dyn Any)
            .downcast_ref::<SimpleSession>()
            .ok_or_else(|| {
                SessionError::Store("Redis DAO requires SimpleSession snapshots".into())
            })?;
        let expected_revision = simple.storage_revision();
        let mut stored = StoredSession::from_session(session.as_ref()).await?;
        stored.revision = expected_revision
            .checked_add(1)
            .ok_or_else(|| SessionError::Store("Session revision overflow".into()))?;
        let encoded = serde_json::to_vec(&stored).map_err(Self::store_error)?;
        let mut connection = self
            .client
            .get_multiplexed_async_connection()
            .await
            .map_err(Self::store_error)?;
        // A stale request must never recreate a session removed by logout or
        // overwrite a concurrent mutation without reporting the conflict.
        let result: i64 = redis::Script::new(
            r#"
            local current = redis.call('GET', KEYS[1])
            if not current then return 0 end
            if cjson.decode(current).revision ~= tonumber(ARGV[1]) then return -1 end
            if tonumber(ARGV[3]) > 0 then
                redis.call('SET', KEYS[1], ARGV[2], 'PX', ARGV[3])
            else
                redis.call('SET', KEYS[1], ARGV[2])
            end
            return 1
        "#,
        )
        .key(self.key(session.id()))
        .arg(expected_revision)
        .arg(encoded)
        .arg(stored.remaining_ttl().unwrap_or(0))
        .invoke_async(&mut connection)
        .await
        .map_err(Self::store_error)?;
        match result {
            1 => {
                simple.set_storage_revision(stored.revision);
                Ok(())
            }
            0 => Err(SessionError::NotFound),
            _ => Err(SessionError::Store(
                "Session changed concurrently; retry the operation".into(),
            )),
        }
    }

    async fn delete(&self, session: &dyn Session) -> Result<(), SessionError> {
        let mut connection = self
            .client
            .get_multiplexed_async_connection()
            .await
            .map_err(Self::store_error)?;
        let _: usize = connection
            .del(self.key(session.id()))
            .await
            .map_err(Self::store_error)?;
        Ok(())
    }

    async fn get_active_sessions(&self) -> Result<Vec<Arc<dyn Session>>, SessionError> {
        let mut connection = self
            .client
            .get_multiplexed_async_connection()
            .await
            .map_err(Self::store_error)?;
        let pattern = format!("{}:*", self.key_prefix);
        let mut cursor = 0_u64;
        let mut sessions = Vec::new();

        loop {
            let (next_cursor, keys): (u64, Vec<String>) = redis::cmd("SCAN")
                .arg(cursor)
                .arg("MATCH")
                .arg(&pattern)
                .arg("COUNT")
                .arg(256)
                .query_async(&mut connection)
                .await
                .map_err(Self::store_error)?;

            for key in keys {
                let encoded: Option<Vec<u8>> =
                    connection.get(key).await.map_err(Self::store_error)?;
                if let Some(encoded) = encoded {
                    let stored: StoredSession =
                        serde_json::from_slice(&encoded).map_err(Self::store_error)?;
                    sessions.push(stored.into_session().await?);
                }
            }

            cursor = next_cursor;
            if cursor == 0 {
                break;
            }
        }

        Ok(sessions)
    }
}

#[derive(Serialize, Deserialize)]
struct StoredSession {
    revision: i64,
    id: String,
    host: Option<String>,
    start_time: i64,
    last_access_time: i64,
    timeout: i64,
    invalid: bool,
    attributes: HashMap<String, StoredValue>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", content = "value")]
enum StoredValue {
    String(String),
    Int(i64),
    Boolean(bool),
    Bytes(Vec<u8>),
    Null,
    PrincipalCollection(Vec<(String, Vec<String>)>),
    PrincipalStack(Vec<Vec<(String, Vec<String>)>>),
}

impl StoredSession {
    fn remaining_ttl(&self) -> Option<i64> {
        if self.timeout < 0 {
            return None;
        }
        Some(
            self.last_access_time
                .saturating_add(self.timeout)
                .saturating_sub(chrono::Utc::now().timestamp_millis())
                .max(1),
        )
    }

    async fn from_session(session: &dyn Session) -> Result<Self, SessionError> {
        let mut attributes = HashMap::new();
        for key in session.attribute_keys().await? {
            let value = if let Some(simple) = (session as &dyn Any).downcast_ref::<SimpleSession>()
            {
                simple.attributes().get(&key).await
            } else {
                session.get_attribute(&key).await?
            };
            let Some(value) = value else {
                continue;
            };
            let value = Self::store_value(value, &key)?;
            attributes.insert(key, value);
        }

        Ok(Self {
            revision: (session as &dyn Any)
                .downcast_ref::<SimpleSession>()
                .map(SimpleSession::storage_revision)
                .unwrap_or(0),
            id: session.id().to_string(),
            host: session.host().await?,
            start_time: session.start_timestamp().await?,
            last_access_time: session.last_access_time().await?.unwrap_or_default(),
            timeout: session.timeout().await?,
            invalid: session.validate().is_err(),
            attributes,
        })
    }

    fn store_value(value: SessionValue, key: &str) -> Result<StoredValue, SessionError> {
        match value {
            SessionValue::String(value) => Ok(StoredValue::String(value)),
            SessionValue::Int(value) => Ok(StoredValue::Int(value)),
            SessionValue::Boolean(value) => Ok(StoredValue::Boolean(value)),
            SessionValue::Bytes(value) => Ok(StoredValue::Bytes(value)),
            SessionValue::Null => Ok(StoredValue::Null),
            SessionValue::Object(value) => {
                let any = value.as_ref() as &dyn std::any::Any;
                if let Some(principals) = any.downcast_ref::<Arc<dyn PrincipalCollection>>() {
                    return principals
                        .persistent_values()
                        .map(StoredValue::PrincipalCollection)
                        .ok_or_else(|| {
                            SessionError::UnsupportedAttribute(format!(
                                "'{key}' contains a principal collection without a portable representation"
                            ))
                        });
                }
                if let Some(stack) = any.downcast_ref::<Vec<Arc<dyn PrincipalCollection>>>() {
                    let mut values = Vec::with_capacity(stack.len());
                    for principals in stack {
                        values.push(principals.persistent_values().ok_or_else(|| {
                            SessionError::UnsupportedAttribute(format!(
                                "'{key}' contains a principal collection without a portable representation"
                            ))
                        })?);
                    }
                    return Ok(StoredValue::PrincipalStack(values));
                }
                Err(SessionError::UnsupportedAttribute(key.to_string()))
            }
        }
    }

    async fn into_session(self) -> Result<Arc<dyn Session>, SessionError> {
        let attributes = self
            .attributes
            .into_iter()
            .map(|(key, value)| (key, value.into_session_value()))
            .collect();
        let id = SessionId::String(self.id);
        let session = SimpleSession::restore(
            id,
            self.host,
            self.start_time,
            self.last_access_time,
            self.timeout,
            attributes,
        )
        .await;
        session.set_storage_revision(self.revision);
        if self.invalid {
            session.set_expired(true);
        }
        Ok(Arc::new(session))
    }
}

impl StoredValue {
    fn into_session_value(self) -> SessionValue {
        match self {
            Self::String(value) => SessionValue::String(value),
            Self::Int(value) => SessionValue::Int(value),
            Self::Boolean(value) => SessionValue::Boolean(value),
            Self::Bytes(value) => SessionValue::Bytes(value),
            Self::Null => SessionValue::Null,
            Self::PrincipalCollection(values) => {
                let principals: Arc<dyn PrincipalCollection> = Arc::new(build_principals(values));
                SessionValue::Object(Box::new(principals))
            }
            Self::PrincipalStack(values) => {
                let principals = values
                    .into_iter()
                    .map(|values| {
                        Arc::new(build_principals(values)) as Arc<dyn PrincipalCollection>
                    })
                    .collect::<Vec<_>>();
                SessionValue::Object(Box::new(principals))
            }
        }
    }
}

fn build_principals(values: Vec<(String, Vec<String>)>) -> SimplePrincipalCollection {
    let mut collection = SimplePrincipalCollection::default();
    for (realm, principals) in values {
        for principal in principals {
            collection.add(AnyValue::String(principal), realm.clone());
        }
    }
    collection
}

#[cfg(test)]
mod tests {
    use super::{RedisSessionDAO, StoredSession, StoredValue};
    use crate::core::{
        session::{
            Session, SessionError, SessionId, SessionValue,
            mgt::{eis::session_dao::SessionDAO, simple_session::SimpleSession},
        },
        subject::{
            principal_collection::PrincipalCollection,
            simple_principal_collection::SimplePrincipalCollection,
        },
    };
    use next_web_core::any::AnyValue;
    use std::{collections::HashMap, sync::Arc};

    #[tokio::test]
    async fn portable_session_state_round_trips_and_keeps_invalid_sessions_invalid() {
        let stored = StoredSession {
            revision: 0,
            id: "shared-session".to_string(),
            host: Some("example.org".to_string()),
            start_time: 10,
            last_access_time: 20,
            timeout: -1,
            invalid: false,
            attributes: HashMap::from([
                ("flag".to_string(), StoredValue::Boolean(true)),
                (
                    "principal".to_string(),
                    StoredValue::PrincipalCollection(vec![(
                        "users".to_string(),
                        vec!["alice".to_string()],
                    )]),
                ),
            ]),
        };
        let bytes = serde_json::to_vec(&stored).expect("the session is serialized");
        let decoded: StoredSession =
            serde_json::from_slice(&bytes).expect("the session is decoded");
        let session = decoded
            .into_session()
            .await
            .expect("the session is restored");

        assert_eq!(session.id().to_string(), "shared-session");
        assert!(matches!(
            session
                .get_attribute("flag")
                .await
                .expect("the attribute is read"),
            Some(crate::core::session::SessionValue::Boolean(true))
        ));
        let principals = session
            .get_attribute("principal")
            .await
            .expect("the principal attribute is read")
            .expect("the principal attribute is present");
        assert!(principals
            .to_value::<std::sync::Arc<dyn crate::core::subject::principal_collection::PrincipalCollection>>()
            .is_some());

        let mut invalid = stored;
        invalid.invalid = true;
        let invalid = invalid
            .into_session()
            .await
            .expect("the invalid session is restored");
        assert!(matches!(invalid.validate(), Err(SessionError::Expired(_))));
    }

    #[tokio::test]
    async fn redis_connection_failures_are_returned_as_session_store_errors() {
        let dao = RedisSessionDAO::new("redis://127.0.0.1:1", "test:sessions")
            .expect("the Redis URL is valid");

        assert!(matches!(
            dao.read(&crate::core::session::SessionId::String(
                "missing".to_string()
            ))
            .await,
            Err(SessionError::Store(_))
        ));
    }

    #[tokio::test]
    #[ignore = "requires Redis; set NEXT_WEB_REDIS_URL and run this test with --ignored"]
    async fn redis_sessions_survive_another_dao_and_reject_stale_writes() {
        let url = std::env::var("NEXT_WEB_REDIS_URL")
            .expect("set NEXT_WEB_REDIS_URL to a disposable Redis instance");
        let prefix = format!("next-web-security:test:{}", next_web_core::Uuid::new_v4());
        let dao = RedisSessionDAO::new(&url, &prefix).expect("the Redis DAO is configured");
        let other_dao = RedisSessionDAO::new(&url, &prefix).expect("a second DAO is configured");

        let session: Arc<dyn Session> = Arc::new(SimpleSession::new("redis-test"));
        session
            .set_timeout(60_000)
            .await
            .expect("the session timeout is set");
        let assumed: Arc<dyn PrincipalCollection> =
            Arc::new(SimplePrincipalCollection::from_primary(
                AnyValue::String("guest".to_string()),
                "testRealm",
            ));
        session
            .set_attribute(
                "run-as-stack",
                SessionValue::Object(Box::new(vec![assumed])),
            )
            .await
            .expect("the run-as identity is stored on the session");
        dao.create(session.clone())
            .await
            .expect("the session is created once");
        assert!(matches!(
            dao.create(session.clone()).await,
            Err(SessionError::Store(_))
        ));

        let first = dao
            .read(session.id())
            .await
            .expect("the first DAO reads the session")
            .expect("the session exists");
        let stale = other_dao
            .read(session.id())
            .await
            .expect("the second DAO reads the session")
            .expect("the session exists on the second DAO");
        let run_as = first
            .get_attribute("run-as-stack")
            .await
            .expect("the run-as stack is read")
            .expect("the run-as stack is persisted");
        let stack = run_as
            .to_value::<Vec<Arc<dyn PrincipalCollection>>>()
            .expect("the run-as stack is reconstructed portably");
        assert_eq!(
            stack[0].get_primary_principal().map(ToString::to_string),
            Some("guest".to_string())
        );

        first
            .set_attribute("counter", SessionValue::Int(1))
            .await
            .expect("the current snapshot is modified");
        dao.update(first.clone())
            .await
            .expect("the current snapshot is persisted");

        stale
            .set_attribute("counter", SessionValue::Int(2))
            .await
            .expect("the stale snapshot is modified");
        assert!(matches!(
            other_dao.update(stale).await,
            Err(SessionError::Store(_))
        ));

        let persisted = other_dao
            .read(session.id())
            .await
            .expect("the second DAO reads the winning state")
            .expect("the session remains present");
        assert!(matches!(
            persisted
                .get_attribute("counter")
                .await
                .expect("the counter is readable"),
            Some(SessionValue::Int(1))
        ));
        assert_eq!(
            dao.get_active_sessions()
                .await
                .expect("active sessions are listed")
                .len(),
            1
        );

        dao.delete(persisted.as_ref())
            .await
            .expect("the session is deleted");
        assert!(
            dao.read(&SessionId::String(session.id().to_string()))
                .await
                .expect("the deleted session can be looked up")
                .is_none()
        );
    }
}
