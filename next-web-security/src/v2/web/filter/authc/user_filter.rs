//! The filter behind `user` in a chain definition: Apache Shiro's `UserFilter`.
//!
//! A request is allowed when its subject has a principal — a subject that logged in
//! during this request, and one restored from a remember-me cookie, both qualify.
//! A request that has no such subject is sent to the login page, and the login page
//! itself is let through so it can be rendered.

use std::ops::{Deref, DerefMut};

use next_web_core::{
    Named, Required,
    any::AnyValue,
    async_trait,
    http::{HttpRequest, HttpResponse},
};

use crate::{
    core::util::web::WebUtils,
    web::filter::{
        access_control_filter::{AccessControlFilter, AccessControlFilterExt},
        advice_filter::AdviceFilterExt,
        once_per_request_filter::OncePerRequestFilter,
        path_matching_filter::{PathMatchingFilter, PathMatchingFilterExt},
    },
};

/// The filter that requires a subject the application knows.
///
/// Apache Shiro's `UserFilter`, the `user` name of a chain definition. It asks for
/// a principal, not for an authentication: a subject remembered from an earlier
/// session is enough, which is the difference from `authc`, whose filter also
/// requires the subject to be authenticated.
///
/// The check is not a substitute for authentication on a path that changes state: a
/// remembered subject has not proved anything in this request.
#[derive(Clone)]
pub struct UserFilter {
    access_control_filter: AccessControlFilter,
}

#[async_trait]
impl AccessControlFilterExt for UserFilter {
    async fn is_access_allowed(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        _mapped_value: Option<AnyValue>,
    ) -> bool {
        if self.is_login_request(request, response) {
            return true;
        } else {
            let subject = WebUtils::get_subject(request, response).await;

            // If principal is not null, then the user is known and should be allowed access.
            return subject.get_principal().await.is_some();
        }
    }

    async fn on_access_denied(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        _mapped_value: Option<AnyValue>,
    ) -> bool {
        self.save_request_and_redirect_to_login(request, response);

        false
    }
}

#[async_trait]
impl AdviceFilterExt for UserFilter {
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

    fn apply_login_url(&mut self, login_url: &str) -> bool {
        if self.get_login_url() != AccessControlFilter::<()>::DEFAULT_LOGIN_URL {
            return false;
        }

        self.set_login_url(login_url);
        true
    }
}

impl Required<OncePerRequestFilter> for UserFilter {
    fn get_object(&self) -> &OncePerRequestFilter {
        &self.access_control_filter.once_per_request_filter
    }

    fn get_mut_object(&mut self) -> &mut OncePerRequestFilter {
        &mut self.access_control_filter.once_per_request_filter
    }
}

impl Required<PathMatchingFilter> for UserFilter {
    fn get_object(&self) -> &PathMatchingFilter {
        &self.access_control_filter.path_matching_filter
    }

    fn get_mut_object(&mut self) -> &mut PathMatchingFilter {
        &mut self.access_control_filter.path_matching_filter
    }
}

impl Named for UserFilter {
    fn name(&self) -> &str {
        "UserFilter"
    }
}

impl Deref for UserFilter {
    type Target = AccessControlFilter;

    fn deref(&self) -> &Self::Target {
        &self.access_control_filter
    }
}

impl DerefMut for UserFilter {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.access_control_filter
    }
}

impl Default for UserFilter {
    fn default() -> Self {
        Self {
            access_control_filter: Default::default(),
        }
    }
}
