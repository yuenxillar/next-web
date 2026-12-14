//! The filter behind `logout` in a chain definition: Apache Shiro's
//! `LogoutFilter`.
//!
//! A request to the path the filter guards ends the session of the subject — the
//! session is stopped, and any remember-me identity of the subject is removed — and
//! the client is redirected to the redirect URL. The filter answers the request
//! itself, so nothing after it in the chain runs.

use std::ops::{Deref, DerefMut};

use next_web_core::http::StatusCode;
use next_web_core::{
    Named, Required, async_trait,
    http::{HttpMethod, HttpRequest, HttpResponse},
};
use tracing::error;

use crate::{
    core::util::web::WebUtils,
    web::filter::{
        access_control_filter::AccessControlFilterExt,
        advice_filter::{AdviceFilter, AdviceFilterExt},
        once_per_request_filter::OncePerRequestFilter,
        path_matching_filter::{PathMatchingFilter, PathMatchingFilterExt},
    },
};

/// The filter that ends the session and redirects.
///
/// Apache Shiro's `LogoutFilter`, the `logout` name of a chain definition. Any
/// method logs the subject out unless [`Self::set_post_only_logout`] is set, in
/// which case another method is answered with `405` and an `Allow: POST` header
/// instead — the setting is what keeps a page on another site from logging a user
/// out with an image tag.
///
/// An error of the session store during the logout is logged and not reported: the
/// client is redirected even when the session could not be stopped, so the answer
/// of the request does not depend on the store.
#[derive(Clone)]
pub struct LogoutFilter {
    redirect_url: String,
    post_only_logout: bool,

    advice_filter: AdviceFilter,
    /// The paths of the chain this filter serves.
    ///
    /// Apache Shiro's `LogoutFilter` extends `AdviceFilter`, which extends
    /// `PathMatchingFilter`, so the type is a path-matching filter even though it
    /// logs out on every path of its chain. The paths are recorded here, which is
    /// what lets the chain manager hand a chain path to a filter the application
    /// registered itself.
    path_matching_filter: PathMatchingFilter,
}

impl LogoutFilter {
    const DEFAULT_REDIRECT_URL: &str = "/";

    /// Returns whether only a `POST` logs the subject out.
    pub fn is_post_only_logout(&self) -> bool {
        self.post_only_logout
    }

    /// Sets whether only a `POST` logs the subject out.
    ///
    /// # Arguments
    ///
    /// * `post_only_logout` - When `true`, a request of another method is answered
    ///   with `405` instead of logging the subject out.
    pub fn set_post_only_logout(&mut self, post_only_logout: bool) {
        self.post_only_logout = post_only_logout
    }

    /// Sets the page the client is sent to after the logout.
    ///
    /// # Arguments
    ///
    /// * `redirect_url` - The path the logout redirects to.
    pub fn set_redirect_url(&mut self, redirect_url: impl ToString) {
        self.redirect_url = redirect_url.to_string();
    }

    /// Returns the page the client is sent to after the logout.
    pub fn get_redirect_url(&self) -> &str {
        &self.redirect_url
    }

    fn on_logout_request_not_a_post(
        &self,
        _request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
    ) -> bool {
        response.set_status_code(StatusCode::METHOD_NOT_ALLOWED);
        response.insert_header("Allow", "POST");

        false
    }

    fn issue_redirect(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        redirect_url: &str,
    ) {
        WebUtils::issue_redirect(request, response, redirect_url);
    }
}

#[async_trait]
impl AdviceFilterExt for LogoutFilter {
    async fn pre_handle(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        _ext: Option<&dyn PathMatchingFilterExt>,
    ) -> bool {
        let mut subject = WebUtils::get_subject(request, response).await;

        // Check if POST only logout is enabled
        if self.is_post_only_logout() {
            // check if the current request's method is a POST, if not redirect
            if !(request.method() == HttpMethod::POST) {
                return self.on_logout_request_not_a_post(request, response);
            }
        }

        let redirect_url = self.get_redirect_url();
        // added for SHIRO-298:

        if let Err(ise) = subject.logout(request, response).await {
            error!(
                "Encountered session errror during logout.  This can generally safely be ignored: {}",
                ise
            );
        }

        self.issue_redirect(request, response, redirect_url);
        false
    }
}

#[async_trait]
impl AccessControlFilterExt for LogoutFilter {}

impl Required<PathMatchingFilter> for LogoutFilter {
    fn get_object(&self) -> &PathMatchingFilter {
        &self.path_matching_filter
    }

    fn get_mut_object(&mut self) -> &mut PathMatchingFilter {
        &mut self.path_matching_filter
    }
}

impl Required<OncePerRequestFilter> for LogoutFilter {
    fn get_object(&self) -> &OncePerRequestFilter {
        &self.advice_filter.once_per_request_filter
    }

    fn get_mut_object(&mut self) -> &mut OncePerRequestFilter {
        &mut self.advice_filter.once_per_request_filter
    }
}

impl Named for LogoutFilter {
    fn name(&self) -> &str {
        "LogoutFilter"
    }
}

impl Deref for LogoutFilter {
    type Target = AdviceFilter;

    fn deref(&self) -> &Self::Target {
        &self.advice_filter
    }
}

impl DerefMut for LogoutFilter {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.advice_filter
    }
}

impl Default for LogoutFilter {
    fn default() -> Self {
        Self {
            redirect_url: Self::DEFAULT_REDIRECT_URL.to_string(),
            advice_filter: Default::default(),
            path_matching_filter: Default::default(),
            post_only_logout: Default::default(),
        }
    }
}
