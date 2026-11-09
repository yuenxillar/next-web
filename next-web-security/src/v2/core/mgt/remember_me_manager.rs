//! Shiro's `RememberMeManager`: the type that keeps the identity of a subject
//! between calls, and forgets it on a logout.
//!
//! The manager is told the outcome of every login — success, failure, logout —
//! and is asked for the remembered identity when a call arrives without one. The
//! web integration carries that identity in a cookie, so its methods take the
//! request and the response of the call; the core tree has no transport of its
//! own, and the trait is a contract there.

use std::sync::Arc;

#[cfg(feature = "web")]
use next_web_core::http::{HttpRequest, HttpResponse};

use crate::core::{
    authc::{
        AuthenticationError, authentication_info::AuthenticationInfo,
        authentication_token::AuthenticationToken,
    },
    subject::principal_collection::PrincipalCollection,
};
#[cfg(feature = "web")]
use crate::web::subject::{web_subject::WebSubject, web_subject_context::WebSubjectContext};

#[cfg(not(feature = "web"))]
use crate::core::subject::{Subject, subject_context::SubjectContext};

/// The manager that remembers the identity of a subject, for an application with
/// the web integration.
///
/// A login that asked to be remembered hands its principals to the manager,
/// which writes them into the response; a later call of the same browser reads
/// them back and builds a subject that is remembered but not authenticated. A
/// logout forgets them, so a refused login cannot leave a stale identity behind.
#[cfg(feature = "web")]
pub trait RememberMeManager
where
    Self: Send + Sync,
{
    /// Remembers the identity of a subject that just logged in.
    ///
    /// Nothing is remembered when the token did not ask to be, so the write only
    /// happens for an account that chose it.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject the login produced.
    /// * `token` - What the user presented.
    /// * `info` - The authentication of the account, whose principals are what
    ///   is remembered.
    /// * `req` - The request of the call.
    /// * `resp` - The response the identity is written to.
    fn on_successful_login(
        &self,
        subject: &dyn WebSubject,
        token: &dyn AuthenticationToken,
        info: &dyn AuthenticationInfo,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    );

    /// Forgets the remembered identity of a subject whose login was refused.
    ///
    /// A refusal must not leave the identity of a previous successful login in
    /// place, so this runs before the error is returned to the caller.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject of the call.
    /// * `token` - What the user presented.
    /// * `ae` - The reason the login was refused.
    /// * `req` - The request of the call.
    /// * `resp` - The response the forgotten identity is written to.
    fn on_failed_login(
        &self,
        subject: &dyn WebSubject,
        token: &dyn AuthenticationToken,
        ae: &AuthenticationError,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    );

    /// Forgets the identity of the subject that is logging out.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject that is logging out.
    /// * `req` - The request of the call.
    /// * `resp` - The response the forgotten identity is written to.
    fn on_logout(
        &self,
        subject: &dyn WebSubject,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    );

    /// Returns the identity the call carries from an earlier login.
    ///
    /// `None` means the call carries no identity, carries one that does not
    /// decode, or carries one the manager refuses; the three are not told apart,
    /// because a call cannot do anything different for them.
    ///
    /// # Arguments
    ///
    /// * `subject_context` - The context of the call.
    /// * `req` - The request the identity is read from.
    /// * `resp` - The response of the call, for a manager that has to clear a
    ///   value it cannot read.
    fn get_remembered_principals(
        &self,
        subject_context: &dyn WebSubjectContext,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Option<Arc<dyn PrincipalCollection>>;

    /// Drops the identity the call carries, without touching the subject.
    ///
    /// # Arguments
    ///
    /// * `subject_context` - The context of the call.
    /// * `req` - The request of the call.
    /// * `resp` - The response the forgotten identity is written to.
    fn forget_identity(
        &self,
        subject_context: &dyn WebSubjectContext,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    );
}

/// The manager that remembers the identity of a subject, for an application
/// without the web integration.
///
/// The core tree has no transport of its own, so the manager is told the
/// outcomes of a login and asked for the remembered identity, but where the
/// identity is kept is up to the implementation.
#[cfg(not(feature = "web"))]
pub trait RememberMeManager
where
    Self: Send + Sync,
{
    /// Returns the identity the call carries from an earlier login.
    ///
    /// `None` means the call carries no identity, carries one that does not
    /// decode, or carries one the manager refuses; the three are not told apart,
    /// because a call cannot do anything different for them.
    ///
    /// # Arguments
    ///
    /// * `subject_context` - The context of the call.
    fn get_remembered_principals(
        &self,
        subject_context: &dyn SubjectContext,
    ) -> Option<Arc<dyn PrincipalCollection>>;

    /// Drops the identity the call carries, without touching the subject.
    ///
    /// # Arguments
    ///
    /// * `subject_context` - The context of the call.
    fn forget_identity(&self, subject_context: &dyn SubjectContext);

    /// Remembers the identity of a subject that just logged in.
    ///
    /// Nothing is remembered when the token did not ask to be, so the write only
    /// happens for an account that chose it.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject the login produced.
    /// * `token` - What the user presented.
    /// * `info` - The authentication of the account, whose principals are what
    ///   is remembered.
    fn on_successful_login(
        &self,
        subject: &dyn Subject,
        token: &dyn AuthenticationToken,
        info: &dyn AuthenticationInfo,
    );

    /// Forgets the remembered identity of a subject whose login was refused.
    ///
    /// A refusal must not leave the identity of a previous successful login in
    /// place, so this runs before the error is returned to the caller.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject of the call.
    /// * `token` - What the user presented.
    /// * `ae` - The reason the login was refused.
    fn on_failed_login(
        &self,
        subject: &dyn Subject,
        token: &dyn AuthenticationToken,
        ae: &AuthenticationError,
    );

    /// Forgets the identity of the subject that is logging out.
    ///
    /// # Arguments
    ///
    /// * `subject` - The subject that is logging out.
    fn on_logout(&self, subject: &dyn Subject);
}

#[cfg(not(feature = "web"))]
#[allow(unused_variables)]
impl RememberMeManager for () {
    fn on_successful_login(
        &self,
        subject: &dyn Subject,
        token: &dyn AuthenticationToken,
        info: &dyn AuthenticationInfo,
    ) {
    }

    fn forget_identity(&self, subject_context: &dyn SubjectContext) {}

    fn on_failed_login(
        &self,
        subject: &dyn Subject,
        token: &dyn AuthenticationToken,
        ae: &AuthenticationError,
    ) {
    }

    fn on_logout(&self, subject: &dyn Subject) {}

    fn get_remembered_principals(
        &self,
        subject_context: &dyn SubjectContext,
    ) -> Option<Arc<dyn PrincipalCollection>> {
        None
    }
}

#[cfg(feature = "web")]
#[allow(unused_variables)]
impl RememberMeManager for () {
    fn on_successful_login(
        &self,
        subject: &dyn WebSubject,
        token: &dyn AuthenticationToken,
        info: &dyn AuthenticationInfo,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) {
    }

    fn forget_identity(
        &self,
        subject_context: &dyn WebSubjectContext,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) {
    }

    fn on_failed_login(
        &self,
        subject: &dyn WebSubject,
        token: &dyn AuthenticationToken,
        ae: &AuthenticationError,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) {
    }

    fn on_logout(
        &self,
        subject: &dyn WebSubject,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) {
    }

    fn get_remembered_principals(
        &self,
        subject_context: &dyn WebSubjectContext,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Option<Arc<dyn PrincipalCollection>> {
        None
    }
}
