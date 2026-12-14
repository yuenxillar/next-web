//! Shiro's `DefaultWebSessionStorageEvaluator`: decides whether the state of a
//! web subject is saved into a session.

use std::any::Any;

use next_web_core::async_trait;

use crate::{
    core::{
        mgt::{
            default_session_storage_evaluator::DefaultSessionStorageEvaluator,
            session_storage_evaluator::SessionStorageEvaluator,
        },
        session::mgt::session_manager::SessionManager,
        subject::support::delegating_subject::DelegatingSubjectSupport,
    },
    web::{
        session::mgt::default_web_session_manager::DefaultWebSessionManager,
        subject::support::web_delegating_subject::WebDelegatingSubject,
    },
};

/// Shiro's `DefaultWebSessionStorageEvaluator`: keeps the sessions of a web
/// application from being created for nothing.
///
/// A subject that already has a session has its state saved into it. Otherwise
/// the core [`DefaultSessionStorageEvaluator`] answers first, and one rule of
/// the web layer overrides a positive answer: a subject that is **not** a
/// [`WebDelegatingSubject`] cannot be saved into a web session manager, which is
/// the case Shiro guards as SHIRO-350.
///
/// The last word belongs to the subject itself: a web subject whose session
/// creation was switched off — by the `noSessionCreation` filter of the chain —
/// is not given a session either. Shiro reads that switch from the request
/// attribute of the same name; the port keeps it on the subject, which is the
/// value the request was read into when the subject of the call was built.
///
/// The generic parameter is the session manager the evaluator is pointed at; it
/// is [`DefaultWebSessionManager`] unless an application names another one.
#[derive(Clone)]
pub struct DefaultWebSessionStorageEvaluator<S = DefaultWebSessionManager> {
    session_manager: Option<S>,
    default_session_storage_evaluator: DefaultSessionStorageEvaluator,
}

impl<S> DefaultWebSessionStorageEvaluator<S>
where
    S: SessionManager,
{
    /// Points the evaluator at the session manager of the application.
    ///
    /// # Arguments
    ///
    /// * `session_manager` - The manager whose presence tells the evaluator that
    ///   sessions are handled by the web layer.
    pub fn set_session_manager(&mut self, session_manager: S) {
        self.session_manager = Some(session_manager);
    }
}

#[async_trait]
impl<S> SessionStorageEvaluator for DefaultWebSessionStorageEvaluator<S>
where
    S: SessionManager + 'static,
    S: Clone,
{
    async fn is_session_storage_enabled(
        &self,
        subject: &dyn crate::core::subject::Subject,
    ) -> bool {
        if subject.get_session().is_some() {
            return true;
        }

        if !self
            .default_session_storage_evaluator
            .is_session_storage_enabled()
        {
            return false;
        }

        // A subject of the core tree cannot be saved into a web-only session
        // manager: the session would exist in a store nothing reads the request
        // for, and the client would never see its identifier. Shiro states the
        // rule the other way round — it refuses a subject that is *not* a web
        // subject — which is the same set.
        let web_subject = (subject as &dyn Any).downcast_ref::<WebDelegatingSubject>();

        if web_subject.is_none() && self.session_manager.is_some() {
            return false;
        }

        // The last word belongs to the subject: `noSessionCreation` switches the
        // creation of a session off for the call, and a chain that declares
        // itself stateless must not end up with a session anyway.
        web_subject
            .map(|subject| subject.is_session_creation_enabled())
            .unwrap_or(true)
    }
}

impl Default for DefaultWebSessionStorageEvaluator {
    fn default() -> Self {
        Self {
            default_session_storage_evaluator: Default::default(),
            session_manager: Default::default(),
        }
    }
}
