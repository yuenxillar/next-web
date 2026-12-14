//! The base of a filter that requires a logged in subject: Apache Shiro's
//! `AuthenticationFilter`.
//!
//! A request is allowed only when its subject is authenticated and has a
//! principal; a request under the login URL is not treated specially here, because
//! the filters that answer a login build on this one. The page a successful login
//! returns to lives here as well.

use std::ops::{Deref, DerefMut};

use next_web_core::{
    any::AnyValue,
    async_trait,
    http::{HttpRequest, HttpResponse},
};

use crate::{
    core::util::web::WebUtils,
    web::filter::access_control_filter::{AccessControlFilter, AccessControlFilterExt},
};

/// The filter that requires a subject which is logged in.
///
/// Apache Shiro's `AuthenticationFilter`, the basis of `authc`. Unlike the `user`
/// filter, a remembered subject is not enough: the subject must have been
/// authenticated by a realm, and must carry a principal.
#[derive(Clone)]
pub struct AuthenticationFilter {
    success_url: String,
    pub(crate) access_control_filter: AccessControlFilter,
}

impl AuthenticationFilter {
    /// The page a successful login returns to when the application names none of
    /// its own: the root of the application.
    pub const DEFAULT_SUCCESS_URL: &'static str = "/";

    /// Returns the page a successful login returns to.
    pub fn get_success_url(&self) -> &str {
        &self.success_url
    }

    /// Sets the page a successful login returns to.
    ///
    /// # Arguments
    ///
    /// * `success_url` - The path a login returns to when the request has none.
    pub fn set_success_url(&mut self, success_url: impl ToString) {
        self.success_url = success_url.to_string();
    }

    /// Sends the client on after a successful login.
    ///
    /// The URL of the request the login interrupted wins, so a form login
    /// returns to the page that asked it to log in; see
    /// [`WebUtils::redirect_to_saved_request`]. With nothing recorded, a `GET`
    /// request is redirected to its own URL and any other request goes to the
    /// success URL of the filter. All answers are a `302`.
    ///
    /// # Arguments
    ///
    /// * `req` - The request being served, and the one the redirect is built
    ///   from.
    /// * `res` - The response the redirect is written to.
    pub fn issue_success_redirect(&self, req: &mut dyn HttpRequest, res: &mut dyn HttpResponse) {
        WebUtils::redirect_to_saved_request(req, res, self.get_success_url());
    }
}

#[async_trait]
impl AccessControlFilterExt for AuthenticationFilter {
    async fn is_access_allowed(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        _mapped_value: Option<AnyValue>,
    ) -> bool {
        let subject = self
            .access_control_filter
            .get_subject(request, response)
            .await;
        subject.is_authenticated().await && subject.get_principal().await.is_some()
    }
}

impl Deref for AuthenticationFilter {
    type Target = AccessControlFilter;

    fn deref(&self) -> &Self::Target {
        &self.access_control_filter
    }
}

impl DerefMut for AuthenticationFilter {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.access_control_filter
    }
}

impl Default for AuthenticationFilter {
    fn default() -> Self {
        Self {
            // The page a successful login returns to when the application names
            // none of its own.
            success_url: Self::DEFAULT_SUCCESS_URL.to_string(),
            access_control_filter: Default::default(),
        }
    }
}
