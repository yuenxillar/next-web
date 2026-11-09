//! Shiro's `DefaultWebSessionContext`: a session context of a web call, backed
//! by a [`DefaultSessionContext`].

use next_web_core::{Required, any::AnyValue};

use crate::{
    core::session::{
        SessionId,
        mgt::{default_session_context::DefaultSessionContext, session_context::SessionContext},
    },
    web::session::mgt::web_session_context::WebSessionContext,
};

/// A session context of a web call.
///
/// Every operation is delegated to the [`DefaultSessionContext`] it wraps, so
/// the host and the identifier of the session live beside the values of the
/// request and are copied with the context when it is cloned.
pub struct DefaultWebSessionContext {
    default_session_context: DefaultSessionContext,
}

impl DefaultWebSessionContext {
    /// Wraps a context of the core layer.
    ///
    /// # Arguments
    ///
    /// * `default_session_context` - The context that holds the values.
    pub fn new(default_session_context: DefaultSessionContext) -> Self {
        Self {
            default_session_context,
        }
    }
}

impl SessionContext for DefaultWebSessionContext {
    fn set_host(&mut self, host: &str) {
        self.default_session_context.set_host(host)
    }

    fn get_host(&self) -> Option<&str> {
        self.default_session_context.get_host()
    }

    fn set_session_id(&mut self, session_id: SessionId) {
        self.default_session_context.set_session_id(session_id)
    }

    fn get_session_id(&self) -> Option<&SessionId> {
        self.default_session_context.get_session_id()
    }

    fn put_all(&mut self, values: Vec<(String, AnyValue)>) {
        self.default_session_context.put_all(values)
    }
}

impl WebSessionContext for DefaultWebSessionContext {}

impl Required<DefaultSessionContext> for DefaultWebSessionContext {
    fn get_object(&self) -> &DefaultSessionContext {
        &self.default_session_context
    }

    fn get_mut_object(&mut self) -> &mut DefaultSessionContext {
        &mut self.default_session_context
    }
}

impl Default for DefaultWebSessionContext {
    fn default() -> Self {
        Self {
            default_session_context: Default::default(),
        }
    }
}
