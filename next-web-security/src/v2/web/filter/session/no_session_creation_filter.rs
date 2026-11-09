//! The filter behind `noSessionCreation` in a chain definition: Apache Shiro's
//! `NoSessionCreationFilter`.
//!
//! The filter records on the request that the subject of the call must not create a
//! session, and lets the request continue. An application uses the name in front of
//! an API that must not allocate a session per client; how far the record reaches in
//! this port is described on [`NoSessionCreationFilter`].

use std::ops::{Deref, DerefMut};

use next_web_core::{
    Named, Required,
    any::AnyValue,
    async_trait,
    http::{HttpRequest, HttpResponse},
};

use crate::{
    core::subject::support::default_subject_context::DefaultSubjectContext,
    web::filter::{
        advice_filter::AdviceFilterExt,
        once_per_request_filter::OncePerRequestFilter,
        path_matching_filter::{PathMatchingFilter, PathMatchingFilterExt},
    },
};

/// The filter that forbids the creation of a session.
///
/// Apache Shiro's `NoSessionCreationFilter`, the `noSessionCreation` name of a
/// chain definition. The filter sets the session-creation switch of the subject
/// context to `false` on the request and reports success, so the chain continues.
///
/// The mark is read twice, and both reads are what make the name mean something:
///
/// * a login that runs later in the chain builds the subject that replaces the
///   one the request started with, and takes the switch of the request into that
///   subject;
/// * the state of a subject is saved into a session only while its switch is on,
///   so the account the login authenticated is not given one either.
///
/// The subject the request was built with was created before the chain ran, and
/// keeps the switch it was built with. A path that never logs in is therefore
/// served exactly as the chain that does not carry the name would serve it; a
/// path that does log in authenticates the client and leaves no session behind.
#[derive(Clone)]
pub struct NoSessionCreationFilter {
    path_matching_filter: PathMatchingFilter,
}

#[async_trait]
impl PathMatchingFilterExt for NoSessionCreationFilter {
    #[allow(unused_variables)]
    async fn on_pre_handle(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        mapped_value: Option<AnyValue>,
    ) -> bool {
        request.set_attribute(
            DefaultSubjectContext::SESSION_CREATION_ENABLED,
            AnyValue::Boolean(false),
        );
        true
    }
}

#[async_trait]
impl AdviceFilterExt for NoSessionCreationFilter {
    async fn pre_handle(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        ext: Option<&dyn PathMatchingFilterExt>,
    ) -> bool {
        <Self as Required<PathMatchingFilter>>::get_object(self)
            .pre_handle(request, response, ext)
            .await
    }
}

impl Required<OncePerRequestFilter> for NoSessionCreationFilter {
    fn get_object(&self) -> &OncePerRequestFilter {
        &self.path_matching_filter.once_per_request_filter
    }

    fn get_mut_object(&mut self) -> &mut OncePerRequestFilter {
        &mut self.path_matching_filter.once_per_request_filter
    }
}

impl Required<PathMatchingFilter> for NoSessionCreationFilter {
    fn get_object(&self) -> &PathMatchingFilter {
        &self.path_matching_filter
    }

    fn get_mut_object(&mut self) -> &mut PathMatchingFilter {
        &mut self.path_matching_filter
    }
}

impl Named for NoSessionCreationFilter {
    fn name(&self) -> &str {
        "NoSessionCreationFilter"
    }
}

impl Deref for NoSessionCreationFilter {
    type Target = PathMatchingFilter;

    fn deref(&self) -> &Self::Target {
        &self.path_matching_filter
    }
}

impl DerefMut for NoSessionCreationFilter {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.path_matching_filter
    }
}

impl Default for NoSessionCreationFilter {
    fn default() -> Self {
        Self {
            path_matching_filter: Default::default(),
        }
    }
}
