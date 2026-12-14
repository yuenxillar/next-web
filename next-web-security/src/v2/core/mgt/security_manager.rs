//! Shiro's `SecurityManager`: the one interface an application uses to
//! authenticate, to authorize and to open a session.
//!
//! The trait is the union of [`Authenticator`], [`Authorizer`] and
//! [`SessionManager`], plus the three operations that belong to the manager
//! alone: a login, a logout, and the creation of a subject from the context of a
//! call. The web integration adds the request and the response of the call to
//! each of them, because the identity it keeps travels in a cookie.

use crate::core::session::SessionError;
use std::{fmt::Display, sync::Arc};

#[cfg(feature = "web")]
use next_web_core::http::{HttpRequest, HttpResponse};
use next_web_core::{async_trait, error::BoxError};

use crate::core::{
    authc::{
        AuthenticationError, authentication_token::AuthenticationToken,
        authenticator::Authenticator,
    },
    authz::authorizer::Authorizer,
    session::mgt::session_manager::SessionManager,
    subject::{Subject, subject_context::SubjectContext},
};
#[cfg(feature = "web")]
use crate::web::subject::web_subject::WebSubject;

/// The manager a subject talks to: it logs a subject in, logs it out, and builds
/// the subject of a call.
///
/// It answers the authentication questions of [`Authenticator`], the
/// authorization questions of [`Authorizer`] and the session questions of
/// [`SessionManager`], so an application holds one object rather than four. The
/// three methods below are the ones that belong to the manager alone; each is
/// built on the component that owns the state, and the state of a login lives in
/// the session of the subject, which is why a logout has to remove it as well.
#[cfg(not(feature = "web"))]
#[async_trait]
pub trait SecurityManager
where
    Self: Send + Sync,
    Self: Display,
    Self: Authenticator + Authorizer + SessionManager,
{
    /// Authenticates the token and returns the subject of the account it names.
    ///
    /// The subject that is passed in is the one the call already had; it
    /// supplies the security manager the new subject works through. A refusal is
    /// returned as [`AuthenticationError`] and leaves the passed subject
    /// untouched, so a failed login does not replace the identity of the call.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject of the call that logs in.
    /// * `authentication_token` - What the user presented.
    ///
    /// # Errors
    ///
    /// Returns the reason the login was refused.
    async fn login(
        &self,
        subject: &dyn Subject,
        authentication_token: &dyn AuthenticationToken,
    ) -> Result<Box<dyn Subject>, AuthenticationError>;

    /// Ends the session of the subject and removes the state the login stored.
    ///
    /// The identity and the authentication state are removed from the session
    /// before the session is stopped, so a stopped session never holds state an
    /// application could read back.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject that is logging out.
    ///
    /// # Errors
    ///
    /// Returns an error when the stored state cannot be removed or the session
    /// cannot be stopped.
    async fn logout(&self, subject: &dyn Subject) -> Result<(), BoxError>;

    /// Builds the subject of a call from its context.
    ///
    /// A context that names an identity but no session gets one here, when the
    /// context allows a session to be created, and the subject is saved into it
    /// afterwards. The returned subject is the one the application holds for the
    /// rest of the call.
    ///
    /// # Arguments
    ///
    /// * `context` - The state the call collected: identity, session, host and
    ///   security manager.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when a session cannot be started or saved, or
    /// when the context cannot be turned into a subject.
    async fn create_subject(
        &self,
        context: Arc<dyn SubjectContext>,
    ) -> Result<Box<dyn Subject>, SessionError>;
}

/// The manager a subject talks to, for an application with the web integration.
///
/// It is the same contract as the core variant; the request and the response of
/// the call are added to each method because a remembered identity travels in a
/// cookie, which the manager writes and reads through them.
#[cfg(feature = "web")]
#[async_trait]
pub trait SecurityManager
where
    Self: Send + Sync,
    Self: Display,
    Self: Authenticator + Authorizer + SessionManager,
{
    /// Authenticates the token and returns the subject of the account it names.
    ///
    /// The subject that is passed in is the one the call already had; it
    /// supplies the security manager the new subject works through. A refusal is
    /// returned as [`AuthenticationError`] and leaves the passed subject
    /// untouched, so a failed login does not replace the identity of the call.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject of the web call that logs in.
    /// * `authentication_token` - What the user presented.
    /// * `req` - The request of the call.
    /// * `resp` - The response the identity is written to, when it is
    ///   remembered.
    ///
    /// # Errors
    ///
    /// Returns the reason the login was refused.
    async fn login(
        &self,
        subject: &dyn WebSubject,
        authentication_token: &dyn AuthenticationToken,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Result<Box<dyn Subject>, AuthenticationError>;

    /// Ends the session of the subject and removes the state the login stored.
    ///
    /// The remembered identity is forgotten first, so the response of the call
    /// can carry the cookie that drops it.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject that is logging out.
    /// * `req` - The request of the call.
    /// * `resp` - The response the forgotten identity is written to.
    ///
    /// # Errors
    ///
    /// Returns an error when the stored state cannot be removed or the session
    /// cannot be stopped.
    async fn logout(
        &self,
        subject: &dyn WebSubject,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Result<(), BoxError>;

    /// Builds the subject of a web call from its context.
    ///
    /// A context that names an identity but no session gets one here, when the
    /// context allows a session to be created, and the manager writes the
    /// identifier of that session into the response so the identity outlives the
    /// call.
    ///
    /// # Arguments
    ///
    /// * `context` - The state the call collected: identity, session, host and
    ///   security manager.
    /// * `req` - The request of the call.
    /// * `resp` - The response the session identifier is written to.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError`] when a session cannot be started or saved, or
    /// when the context cannot be turned into a subject.
    async fn create_subject(
        &self,
        context: Arc<dyn SubjectContext>,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Result<Box<dyn WebSubject>, SessionError>;
}
