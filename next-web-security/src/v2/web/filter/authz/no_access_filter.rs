use std::ops::{Deref, DerefMut};

use next_web_core::{
    Named, Required, async_trait,
    http::{HttpRequest, HttpResponse, StatusCode},
};

use crate::core::util::object::Object;
use crate::web::filter::{
    advice_filter::AdviceFilterExt,
    once_per_request_filter::OncePerRequestFilter,
    path_matching_filter::{PathMatchingFilter, PathMatchingFilterExt},
};

/// A filter that refuses every request with HTTP 403.
#[derive(Clone, Default)]
pub struct NoAccessFilter {
    path_matching_filter: PathMatchingFilter,
}

#[async_trait]
impl PathMatchingFilterExt for NoAccessFilter {
    async fn on_pre_handle(
        &self,
        _request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        _mapped_value: Option<Object>,
    ) -> bool {
        response.set_status_code(StatusCode::FORBIDDEN);
        false
    }
}

#[async_trait]
impl AdviceFilterExt for NoAccessFilter {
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

impl Required<OncePerRequestFilter> for NoAccessFilter {
    fn get_object(&self) -> &OncePerRequestFilter {
        &self.path_matching_filter.once_per_request_filter
    }

    fn get_mut_object(&mut self) -> &mut OncePerRequestFilter {
        &mut self.path_matching_filter.once_per_request_filter
    }
}

impl Required<PathMatchingFilter> for NoAccessFilter {
    fn get_object(&self) -> &PathMatchingFilter {
        &self.path_matching_filter
    }

    fn get_mut_object(&mut self) -> &mut PathMatchingFilter {
        &mut self.path_matching_filter
    }
}

impl Named for NoAccessFilter {
    fn name(&self) -> &str {
        "NoAccessFilter"
    }
}

impl Deref for NoAccessFilter {
    type Target = PathMatchingFilter;

    fn deref(&self) -> &Self::Target {
        &self.path_matching_filter
    }
}

impl DerefMut for NoAccessFilter {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.path_matching_filter
    }
}
