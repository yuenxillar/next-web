pub mod mgt;
pub mod proxied_session;
pub mod session_listener;

use next_web_core::any::AnyClone;
use next_web_core::async_trait;
use std::any::Any;
use std::error::Error;
use std::fmt::Display;
use std::fmt::Formatter;

/// 表示会话已失效或非法操作
#[derive(Debug, PartialEq, Eq)]
pub enum SessionError {
    Invalid(Option<String>),
    Expired(Option<String>),
    Stopped(String),
    NotFound,
    Store(String),
    UnsupportedAttribute(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SessionId {
    /// 字符串 ID
    String(String),

    /// 数字 ID
    Number(u64),
}

#[derive(Debug, Clone)]
pub enum SessionValue {
    String(String),
    Int(i64),
    Boolean(bool),
    Bytes(Vec<u8>),
    Object(Box<dyn AnyClone>),
    Null,
}

impl SessionValue {
    pub fn to_value<T: AnyClone>(&self) -> Option<&T> {
        if let SessionValue::Object(obj) = self {
            // The value behind the box is the one that was stored, so the box is
            // opened before it is downcast.
            (obj.as_ref() as &dyn Any).downcast_ref::<T>()
        } else {
            None
        }
    }

    pub fn as_boolean(&self) -> Option<bool> {
        if let SessionValue::Boolean(b) = self {
            Some(*b)
        } else {
            None
        }
    }
}

#[async_trait]
pub trait Session
where
    Self: Send + Sync,
    Self: Any,
{
    /// 推荐使用 String、Uuid 或 u64
    fn id(&self) -> &SessionId;

    /// 会话创建时间
    async fn start_timestamp(&self) -> Result<i64, SessionError>;

    /// 上次访问时间（不因调用此方法而更新）
    async fn last_access_time(&self) -> Result<Option<i64>, SessionError>;

    /// 获取超时时间（毫秒）。负值表示永不过期。
    /// 返回 `Err(SessionError)` 表示会话已失效。
    async fn timeout(&self) -> Result<i64, SessionError>;

    /// 设置超时时间（毫秒）。负值表示永不过期。
    async fn set_timeout(&self, max_idle_time_in_millis: i64) -> Result<(), SessionError>;

    /// 客户端主机（IP 或 hostname），可能为 None
    async fn host(&self) -> Result<Option<String>, SessionError>;

    /// 显式更新 last_access_time 为当前时间
    async fn touch(&self) -> Result<(), SessionError>;

    /// 显式停止（销毁）会话
    async fn stop(&self) -> Result<(), SessionError>;

    /// 获取所有属性的 key 集合
    async fn attribute_keys(&self) -> Result<Vec<String>, SessionError>;

    /// 获取指定 key 的属性值
    async fn get_attribute(&self, key: &str) -> Result<Option<SessionValue>, SessionError>;

    /// 绑定属性（key-value）
    /// 若 value 为 None，等价于 remove_attribute
    async fn set_attribute(&self, key: &str, value: SessionValue) -> Result<(), SessionError>;

    /// 移除指定 key 的属性
    async fn remove_attribute(&self, key: &str) -> Result<Option<SessionValue>, SessionError>;

    /// Checks whether the session is still usable. Stores and session wrappers
    /// call this before exposing session state.
    fn validate(&self) -> Result<(), SessionError> {
        Ok(())
    }
}

impl Error for SessionError {}
impl SessionError {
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
