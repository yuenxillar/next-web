//! The base of a filter that decides whether a request may reach a path:
//! Apache Shiro's `AccessControlFilter` and the trait its filters implement.
//!
//! The filter holds two answers to a refused request — send the client to the
//! login page, or let the filter that owns the requirement answer — and the
//! login URL both of them use. It is not registered under a name of its own:
//! every filter of the port that refuses a request is built on it.

use std::ops::{Deref, DerefMut};

use crate::{
    core::{subject::Subject, util::web::WebUtils},
    web::filter::path_matching_filter::PathMatchingFilter,
};
use next_web_core::any::AnyValue;
use next_web_core::async_trait;
use next_web_core::http::{HttpRequest, HttpResponse};
use next_web_core::util::matcher::AntPathMatcher;

/// The base of the filters that decide whether a request may reach a path.
///
/// Apache Shiro's `AccessControlFilter`. It carries the login URL of the
/// application and delegates the decision itself to the trait the concrete
/// filter implements: this type only knows where to send a client that has to
/// log in first.
#[derive(Clone)]
pub struct AccessControlFilter<T = AntPathMatcher> {
    login_url: String,
    pub(crate) path_matching_filter: PathMatchingFilter<T>,
}

impl<T> AccessControlFilter<T> {
    /// The login page a filter sends the client to when the application names
    /// none of its own.
    pub const DEFAULT_LOGIN_URL: &'static str = "/login.jsp";
    /// The method of a request that asks for a page — the method a login page is
    /// read with. The constant is carried for parity with Apache Shiro; no filter
    /// of this tree reads it.
    pub const GET_METHOD: &'static str = "GET";
    /// The method of a request that submits a login form. The constant is carried
    /// for parity with Apache Shiro; no filter of this tree reads it.
    pub const POST_METHOD: &'static str = "POST";

    /// Returns the path of the login page of the application.
    pub fn get_login_url(&self) -> &str {
        &self.login_url
    }

    /// Sets the path of the login page of the application.
    ///
    /// # Arguments
    ///
    /// * `login_url` - The path a client that has to log in is sent to.
    pub fn set_login_url<S: ToString>(&mut self, login_url: S) {
        self.login_url = login_url.to_string();
    }

    /// Returns the subject the request is served as.
    ///
    /// The subject bound to the request by the filter chain proxy is the one
    /// returned; a filter that is driven without the proxy is served as an
    /// anonymous subject rather than failing.
    ///
    /// # Arguments
    ///
    /// * `req` - The request being served.
    /// * `resp` - The response of the request, reserved for the lookup.
    pub async fn get_subject(
        &self,
        req: &mut dyn HttpRequest,
        resp: &mut dyn HttpResponse,
    ) -> Box<dyn Subject> {
        WebUtils::get_subject(req, resp).await
    }

    /// Sends the client to the login page, remembering where it was going.
    ///
    /// Apache Shiro's `saveRequestAndRedirectToLogin`: the URL of the interrupted
    /// request is stored, and the login sends the client back to it. The login
    /// page itself is not stored — the next login of the same client would return
    /// to it — and neither is a request that changes state, which
    /// [`WebUtils::save_request`] describes.
    ///
    /// # Arguments
    ///
    /// * `request` - The request that is being refused.
    /// * `response` - The response the redirect is written to.
    pub fn save_request_and_redirect_to_login(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
    ) {
        if request.path() != self.get_login_url() {
            WebUtils::save_request(request);
        }

        self.redirect_to_login(request, response);
    }

    /// Sends the client to the login page of the application.
    ///
    /// The answer is a `302` with the login URL, taken relative to the context
    /// path of the application. The URL is not validated, so an application
    /// that lets a request choose its own login URL turns this into an open
    /// redirect.
    ///
    /// # Arguments
    ///
    /// * `request` - The request that is being refused.
    /// * `response` - The response the redirect is written to.
    pub fn redirect_to_login(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
    ) {
        let login_url = self.get_login_url();
        WebUtils::issue_redirect(request, response, login_url);
    }

    /// Records the configuration a chain gives to one of its paths.
    ///
    /// The configuration is the text in brackets after the filter name in a chain
    /// definition: `roles[admin]` gives the path `/admin/**` a requirement of one
    /// role. A text that names several values is kept as a list. The configuration
    /// is stored, not applied here; the path matching filter consults it when the
    /// request arrives.
    ///
    /// # Arguments
    ///
    /// * `path` - The path pattern the chain protects.
    /// * `config` - The configuration of that path, or the empty text for none.
    pub fn process_path_config(&mut self, path: &str, config: &str) {
        self.path_matching_filter.process_path_config(path, config);
    }
}

impl AccessControlFilterExt for AccessControlFilter {
    fn is_login_request(&self, request: &dyn HttpRequest, _response: &dyn HttpResponse) -> bool {
        self.path_matching_filter
            .paths_match(self.get_login_url(), request)
    }
}

/// The decision a filter makes about a request.
///
/// Apache Shiro's `AccessControlFilter` as a trait. A filter answers whether a
/// request may continue, and how a request it refused is answered.
/// [`PathMatchingFilterExt`](super::path_matching_filter::PathMatchingFilterExt)
/// combines the two: the request continues when either method reports `true`.
///
/// Both methods default to `false`, so a filter that overrides neither refuses
/// everything it is asked about — a missing implementation fails closed.
#[allow(unused_variables)]
#[async_trait]
pub trait AccessControlFilterExt: Send + Sync {
    /// Returns whether the request may continue through the chain.
    ///
    /// The default refuses the request. The mapped value is the configuration of
    /// the path the filter was configured for — the roles, the permissions, the
    /// methods — and is [`None`] when the chain named the filter without one.
    ///
    /// # Arguments
    ///
    /// * `request` - The request being served.
    /// * `response` - The response of the request, for a filter that answers it
    ///   while deciding.
    /// * `mapped_value` - The configuration of the matched path.
    async fn is_access_allowed(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        mapped_value: Option<AnyValue>,
    ) -> bool {
        false
    }

    /// Answers a request that [`Self::is_access_allowed`] refused.
    ///
    /// The default reports `false`, which ends the request here: nothing else is
    /// written, so a filter that refuses without overriding this leaves the
    /// response as the routes would have found it. Returns `true` when the
    /// request may continue after all — a login that has just succeeded, or the
    /// login page itself, which has to be rendered by the routes.
    ///
    /// # Arguments
    ///
    /// * `request` - The request that was refused.
    /// * `response` - The response the refusal is written to.
    /// * `mapped_value` - The configuration of the matched path.
    async fn on_access_denied(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        mapped_value: Option<AnyValue>,
    ) -> bool {
        false
    }

    /// Returns whether the request is the login request of the filter.
    ///
    /// A login request is not refused: the filter answers it itself. The default
    /// reports `false`, so every request is subject to the check.
    ///
    /// # Arguments
    ///
    /// * `request` - The request being served.
    /// * `response` - The response of the request.
    fn is_login_request(&self, request: &dyn HttpRequest, response: &dyn HttpResponse) -> bool {
        false
    }
}

impl Deref for AccessControlFilter {
    type Target = PathMatchingFilter;

    fn deref(&self) -> &Self::Target {
        &self.path_matching_filter
    }
}

impl DerefMut for AccessControlFilter {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.path_matching_filter
    }
}

impl Default for AccessControlFilter {
    fn default() -> Self {
        Self {
            login_url: String::from(Self::DEFAULT_LOGIN_URL),
            // security_manager: Default::default(),
            path_matching_filter: Default::default(),
        }
    }
}
