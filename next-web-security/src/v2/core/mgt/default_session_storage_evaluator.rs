//! Shiro's `DefaultSessionStorageEvaluator`: stores the state of a subject in
//! its session whenever the subject has one.

use next_web_core::async_trait;

use crate::core::mgt::session_storage_evaluator::SessionStorageEvaluator;

/// The evaluator of an application without the web integration.
///
/// It answers `true` for a subject that holds a session, and otherwise answers
/// with its own switch, which starts on. So the default stores the state of every
/// subject, and a save of a subject without a session is a no-op because there is
/// nowhere to write it.
#[derive(Clone)]
pub struct DefaultSessionStorageEvaluator {
    session_storage_enabled: bool,
}

impl DefaultSessionStorageEvaluator {
    /// Returns the configured switch, which is the answer for a subject that
    /// holds no session.
    pub fn is_session_storage_enabled(&self) -> bool {
        self.session_storage_enabled
    }

    /// Sets the switch that decides the answer for a subject without a session.
    ///
    /// A subject that holds a session is stored whatever the switch says, so the
    /// switch only turns storage off for a subject that has none.
    ///
    /// # Arguments
    ///
    /// * `session_storage_enabled` - The answer for a subject without a session.
    pub fn set_session_storage_enabled(&mut self, session_storage_enabled: bool) {
        self.session_storage_enabled = session_storage_enabled;
    }
}

#[async_trait]
impl SessionStorageEvaluator for DefaultSessionStorageEvaluator {
    async fn is_session_storage_enabled(
        &self,
        subject: &dyn crate::core::subject::Subject,
    ) -> bool {
        subject.get_session().is_some() || self.is_session_storage_enabled()
    }
}

impl Default for DefaultSessionStorageEvaluator {
    fn default() -> Self {
        Self {
            session_storage_enabled: true,
        }
    }
}
