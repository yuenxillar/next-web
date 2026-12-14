//! The filter behind `anon` in a chain definition: Apache Shiro's
//! `AnonymousFilter`.
//!
//! The filter requires nothing of a request: every request under the path it is
//! configured for continues, whatever the subject is. It is the way a chain says
//! that a path is public, and it does not remove the authentication of a request
//! that has one — a logged in subject stays logged in.

use next_web_core::{
    Named, Required,
    any::AnyValue,
    async_trait,
    http::{HttpRequest, HttpResponse},
};

use crate::web::filter::{
    advice_filter::AdviceFilterExt,
    once_per_request_filter::OncePerRequestFilter,
    path_matching_filter::{PathMatchingFilter, PathMatchingFilterExt},
};

/// The filter that admits every request.
///
/// Apache Shiro's `AnonymousFilter`, the `anon` name of a chain definition. The
/// type holds the path matching filter the chain configured it with; the check
/// itself always succeeds, so a request under a path guarded by `anon` reaches the
/// routes without a subject.
#[derive(Clone, Default)]
pub struct AnonymousFilter {
    pub(crate) path_matching_filter: PathMatchingFilter,
}

#[async_trait]
impl AdviceFilterExt for AnonymousFilter {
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

impl Required<OncePerRequestFilter> for AnonymousFilter {
    fn get_object(&self) -> &OncePerRequestFilter {
        &self.path_matching_filter.once_per_request_filter
    }

    fn get_mut_object(&mut self) -> &mut OncePerRequestFilter {
        &mut self.path_matching_filter.once_per_request_filter
    }
}

impl Required<PathMatchingFilter> for AnonymousFilter {
    fn get_object(&self) -> &PathMatchingFilter {
        &self.path_matching_filter
    }

    fn get_mut_object(&mut self) -> &mut PathMatchingFilter {
        &mut self.path_matching_filter
    }
}

impl Named for AnonymousFilter {
    fn name(&self) -> &str {
        "AnonymousFilter"
    }
}

#[async_trait]
impl PathMatchingFilterExt for AnonymousFilter {
    #[allow(unused_variables)]
    async fn on_pre_handle(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        mapped_value: Option<AnyValue>,
    ) -> bool {
        // Always return true since we allow access to anyone
        true
    }
}
