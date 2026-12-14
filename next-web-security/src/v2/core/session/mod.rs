//! The session layer: what a session is, and the types every session shares.
//!
//! A session is the state an application keeps for one client between two
//! requests: an identifier the client presents, a lifetime, and a map of
//! attributes. [`Session`] is the interface an application uses, and the
//! managers and stores that own sessions live in [`mgt`].

/// The session managers, the session implementations, and the session stores.
pub mod mgt;
/// A session that forwards every call to another session.
pub mod proxied_session;
/// The callbacks a manager invokes when a session starts, stops, or expires.
pub mod session_listener;

use next_web_core::any::AnyClone;
use next_web_core::async_trait;
use std::any::Any;
use std::error::Error;
use std::fmt::Display;
use std::fmt::Formatter;

/// A session operation that failed, and the reason the session could not be used.
///
/// Every store and every session implementation reports through this type, so a
/// caller can tell a session that is gone ([`SessionError::NotFound`]) from one
/// that is no longer usable ([`SessionError::Expired`], [`SessionError::Stopped`])
/// and from a store that failed ([`SessionError::Store`]).
#[derive(Debug, PartialEq, Eq)]
pub enum SessionError {
    /// The session cannot be used for a reason the producer reports, when it
    /// knows one.
    Invalid(Option<String>),

    /// The session has been idle past its timeout, or a sweep expired it.
    Expired(Option<String>),

    /// The session was stopped explicitly, so no further interaction is allowed.
    Stopped(String),

    /// The store holds no session with the requested identifier.
    NotFound,

    /// The session store failed; the message is the one the store reported.
    Store(String),

    /// An attribute cannot be represented by the store, usually because it holds
    /// an application object with no portable form.
    UnsupportedAttribute(String),
}

/// The identifier of a session.
///
/// A manager mints identifiers from a string or from a number. Every store of
/// this crate keys a session by the [`Display`] form of its identifier, so the two
/// variants are not told apart: `SessionId::String("42")` and
/// `SessionId::Number(42)` are the same key. An application must therefore use one
/// variant consistently.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SessionId {
    /// An identifier minted as text, such as a UUID.
    String(String),

    /// An identifier minted as a number.
    Number(u64),
}

/// A value stored as an attribute of a session.
///
/// The scalar variants survive a round trip through a shared store; the object
/// variant depends on the store being able to serialize the type behind the box.
#[derive(Debug, Clone)]
pub enum SessionValue {
    /// A string value.
    String(String),

    /// A signed 64-bit integer value.
    Int(i64),

    /// A boolean value.
    Boolean(bool),

    /// An opaque byte string.
    Bytes(Vec<u8>),

    /// A value of an application type, kept behind a box so that a session can
    /// hold it without naming the type.
    Object(Box<dyn AnyClone>),

    /// The absence of a value. Storing it removes the attribute instead.
    Null,
}

impl SessionValue {
    /// Returns the stored object as the type the caller names.
    ///
    /// # Arguments
    ///
    /// * `T` - The type the attribute is expected to hold.
    ///
    /// Returns `None` when the attribute is not an object, or when the object
    /// holds a different type.
    pub fn to_value<T: AnyClone>(&self) -> Option<&T> {
        if let SessionValue::Object(obj) = self {
            // The value behind the box is the one that was stored, so the box is
            // opened before it is downcast.
            (obj.as_ref() as &dyn Any).downcast_ref::<T>()
        } else {
            None
        }
    }

    /// Returns the stored boolean, or `None` when the attribute holds another
    /// type.
    pub fn as_boolean(&self) -> Option<bool> {
        if let SessionValue::Boolean(b) = self {
            Some(*b)
        } else {
            None
        }
    }
}

/// The state an application keeps for one client between two requests.
///
/// A session is owned by a store, and the handle an application holds may
/// forward to the stored session on every call. Every method that reads or
/// changes the session therefore reports [`SessionError`] instead of returning a
/// bare value: the session may have been stopped, expired, or removed since the
/// handle was taken.
#[async_trait]
pub trait Session
where
    Self: Send + Sync,
    Self: Any,
{
    /// Returns the identifier of the session, as it will be stored and presented.
    fn id(&self) -> &SessionId;

    /// Returns when the session was created, in milliseconds since the Unix
    /// epoch.
    async fn start_timestamp(&self) -> Result<i64, SessionError>;

    /// Returns when the session was last accessed, in milliseconds since the
    /// Unix epoch, or `None` when no access was ever recorded.
    ///
    /// Reading the time is not an access: a caller that wants the session to
    /// count as used calls [`Session::touch`].
    async fn last_access_time(&self) -> Result<Option<i64>, SessionError>;

    /// Returns the idle timeout in milliseconds. A negative value means the
    /// session never expires.
    ///
    /// Returns an error when the session can no longer be read.
    async fn timeout(&self) -> Result<i64, SessionError>;

    /// Sets the idle timeout in milliseconds. A negative value means the session
    /// never expires.
    ///
    /// The session is changed in place; a caller that holds a handle to a stored
    /// session must write it back through the store for the change to be seen by
    /// the next request.
    async fn set_timeout(&self, max_idle_time_in_millis: i64) -> Result<(), SessionError>;

    /// Returns the host the session was created for, when the manager recorded
    /// one.
    async fn host(&self) -> Result<Option<String>, SessionError>;

    /// Records the current time as the last access of the session.
    ///
    /// This is what keeps a live session from expiring; a store that holds the
    /// session has to be updated separately.
    async fn touch(&self) -> Result<(), SessionError>;

    /// Stops the session.
    ///
    /// A stopped session refuses further interaction, and a manager that owns
    /// it drops it from its store.
    async fn stop(&self) -> Result<(), SessionError>;

    /// Returns the names of the attributes the session holds.
    async fn attribute_keys(&self) -> Result<Vec<String>, SessionError>;

    /// Returns the attribute stored under the key, or `None` when the session
    /// holds none.
    async fn get_attribute(&self, key: &str) -> Result<Option<SessionValue>, SessionError>;

    /// Stores an attribute under the key, replacing the value it held.
    ///
    /// A [`SessionValue::Null`] removes the attribute instead of storing it, so
    /// it is equivalent to [`Session::remove_attribute`].
    async fn set_attribute(&self, key: &str, value: SessionValue) -> Result<(), SessionError>;

    /// Removes the attribute and returns the value it held, or `None` when the
    /// session held none.
    async fn remove_attribute(&self, key: &str) -> Result<Option<SessionValue>, SessionError>;

    /// Checks whether the session is still usable. Stores and session wrappers
    /// call this before exposing session state.
    ///
    /// The default accepts every session; an implementation that tracks a stop
    /// time, an expiry flag, or an idle timeout overrides it.
    fn validate(&self) -> Result<(), SessionError> {
        Ok(())
    }
}

impl Error for SessionError {}
impl SessionError {
    /// Returns the message of the error.
    ///
    /// The variants that carry no text report a fixed sentence, so the result is
    /// always suitable for a log line or an HTTP body.
    pub fn message(&self) -> &str {
        match self {
            Self::Invalid(Some(message)) | Self::Expired(Some(message)) => message,
            Self::Stopped(message) | Self::Store(message) | Self::UnsupportedAttribute(message) => {
                message
            }
            Self::Invalid(None) => "Session is invalid",
            Self::Expired(None) => "Session expired",
            Self::NotFound => "Session not found",
        }
    }
}

impl Display for SessionError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            SessionError::Expired(msg) => write!(f, "Session expired: {:?}", msg),
            SessionError::Invalid(msg) => write!(f, "Session invalid: {:?}", msg),
            SessionError::NotFound => write!(f, "Session not found"),
            SessionError::Stopped(msg) => write!(f, "Session stopped: {}", msg),
            SessionError::Store(msg) => write!(f, "Session store error: {msg}"),
            SessionError::UnsupportedAttribute(msg) => {
                write!(f, "Session attribute cannot be persisted: {msg}")
            }
        }
    }
}

impl Display for SessionId {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            SessionId::String(id) => write!(f, "{}", id),
            Self::Number(id) => write!(f, "{}", id),
        }
    }
}
