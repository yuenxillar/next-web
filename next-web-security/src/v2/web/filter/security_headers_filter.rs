//! The filter that adds the security headers of the application: the `headers`
//! name of a chain definition.
//!
//! The headers are written before the rest of the chain runs, so a response a
//! filter of the chain returns 鈥?a redirect to the login page, a `401`, a `403` 鈥?//! carries them as well. The filter never decides about the request: it adds the
//! headers and lets the chain continue.
//!
//! The defaults are the safe set a browser application wants: `nosniff`, a
//! frame policy of `DENY`, `Referrer-Policy: no-referrer`, and HSTS on a request
//! that is known to be secure. A content security policy is not set by default,
//! because the policy an application needs depends on the pages it serves; set it
//! with [`SecurityHeadersFilter::set_content_security_policy`].

use std::ops::{Deref, DerefMut};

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

/// The `X-Frame-Options` policy the filter writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameOptions {
    /// The page may not be framed at all: `DENY`.
    Deny,
    /// The page may be framed by a page of the same origin: `SAMEORIGIN`.
    SameOrigin,
}

impl FrameOptions {
    fn header_value(&self) -> &'static str {
        match self {
            Self::Deny => "DENY",
            Self::SameOrigin => "SAMEORIGIN",
        }
    }
}

/// Adds the security headers of the application to the response.
///
/// The filter is the `headers` name of a chain definition. A configuration that
/// adds it to the global filters of [`FilterProxyConfigure`](crate::web::filter_proxy_configure::FilterProxyConfigure)
/// writes it on every path; a configuration that names it in one chain writes it
/// only for that chain.
#[derive(Clone)]
pub struct SecurityHeadersFilter {
    path_matching_filter: PathMatchingFilter,
    frame_options: FrameOptions,
    referrer_policy: String,
    content_security_policy: Option<String>,
    hsts_max_age: Option<i64>,
    hsts_include_subdomains: bool,
    hsts_preload: bool,
    hsts_on_every_request: bool,
}

impl SecurityHeadersFilter {
    /// The `X-Frame-Options` policy written by default: `DENY`.
    pub const DEFAULT_FRAME_OPTIONS: FrameOptions = FrameOptions::Deny;
    /// The `Referrer-Policy` written by default: `no-referrer`.
    pub const DEFAULT_REFERRER_POLICY: &'static str = "no-referrer";
    /// The HSTS lifetime written by default: one year.
    pub const DEFAULT_HSTS_MAX_AGE: i64 = 60 * 60 * 24 * 365;

    /// Sets the frame policy.
    ///
    /// # Arguments
    ///
    /// * `frame_options` - The `X-Frame-Options` value to write.
    pub fn set_frame_options(&mut self, frame_options: FrameOptions) {
        self.frame_options = frame_options;
    }

    /// Returns the frame policy.
    pub fn frame_options(&self) -> FrameOptions {
        self.frame_options
    }

    /// Sets the `Referrer-Policy`.
    ///
    /// An empty value removes the header.
    ///
    /// # Arguments
    ///
    /// * `referrer_policy` - The policy to write.
    pub fn set_referrer_policy(&mut self, referrer_policy: impl Into<String>) {
        self.referrer_policy = referrer_policy.into();
    }

    /// Returns the `Referrer-Policy`.
    pub fn referrer_policy(&self) -> &str {
        &self.referrer_policy
    }

    /// Sets the `Content-Security-Policy`.
    ///
    /// # Arguments
    ///
    /// * `content_security_policy` - The policy to write.
    pub fn set_content_security_policy(&mut self, content_security_policy: impl Into<String>) {
        self.content_security_policy = Some(content_security_policy.into());
    }

    /// Removes the `Content-Security-Policy`.
    pub fn clear_content_security_policy(&mut self) {
        self.content_security_policy = None;
    }

    /// Returns the `Content-Security-Policy`, when one is configured.
    pub fn content_security_policy(&self) -> Option<&str> {
        self.content_security_policy.as_deref()
    }

    /// Sets the HSTS lifetime.
    ///
    /// A lifetime of zero or less disables HSTS.
    ///
    /// # Arguments
    ///
    /// * `max_age` - The `max-age` of the header, in seconds.
    pub fn set_hsts_max_age(&mut self, max_age: i64) {
        self.hsts_max_age = (max_age > 0).then_some(max_age);
    }

    /// Disables HSTS.
    pub fn disable_hsts(&mut self) {
        self.hsts_max_age = None;
    }

    /// Returns the HSTS lifetime, when HSTS is enabled.
    pub fn hsts_max_age(&self) -> Option<i64> {
        self.hsts_max_age
    }

    /// Sets whether `includeSubDomains` is written.
    pub fn set_hsts_include_subdomains(&mut self, include_subdomains: bool) {
        self.hsts_include_subdomains = include_subdomains;
    }

    /// Sets whether `preload` is written.
    pub fn set_hsts_preload(&mut self, preload: bool) {
        self.hsts_preload = preload;
    }

    /// Writes HSTS on every request, not only on a request known to be secure.
    ///
    /// A deployment that terminates TLS at a proxy sees the plain request of the
    /// proxy, and the request does not know that the client used HTTPS. Setting
    /// this writes HSTS there as well; it is only correct when every request of
    /// the application is served over HTTPS.
    pub fn set_hsts_on_every_request(&mut self, on_every_request: bool) {
        self.hsts_on_every_request = on_every_request;
    }

    fn hsts_value(&self) -> Option<String> {
        let max_age = self.hsts_max_age?;
        let mut value = format!("max-age={max_age}");

        if self.hsts_include_subdomains {
            value.push_str("; includeSubDomains");
        }
        if self.hsts_preload {
            value.push_str("; preload");
        }

        Some(value)
    }
}

#[async_trait]
impl PathMatchingFilterExt for SecurityHeadersFilter {
    #[allow(unused_variables)]
    async fn on_pre_handle(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        mapped_value: Option<AnyValue>,
    ) -> bool {
        response.insert_header("x-content-type-options", "nosniff");
        response.insert_header("x-frame-options", self.frame_options.header_value());

        if !self.referrer_policy.is_empty() {
            response.insert_header("referrer-policy", &self.referrer_policy);
        }

        if let Some(content_security_policy) = self.content_security_policy.as_deref() {
            response.insert_header("content-security-policy", content_security_policy);
        }

        if self.hsts_on_every_request || request.is_secure() {
            if let Some(hsts) = self.hsts_value() {
                response.insert_header("strict-transport-security", &hsts);
            }
        }

        true
    }
}

#[async_trait]
impl AdviceFilterExt for SecurityHeadersFilter {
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

impl Required<OncePerRequestFilter> for SecurityHeadersFilter {
    fn get_object(&self) -> &OncePerRequestFilter {
        &self.path_matching_filter.once_per_request_filter
    }

    fn get_mut_object(&mut self) -> &mut OncePerRequestFilter {
        &mut self.path_matching_filter.once_per_request_filter
    }
}

impl Required<PathMatchingFilter> for SecurityHeadersFilter {
    fn get_object(&self) -> &PathMatchingFilter {
        &self.path_matching_filter
    }

    fn get_mut_object(&mut self) -> &mut PathMatchingFilter {
        &mut self.path_matching_filter
    }
}

impl Named for SecurityHeadersFilter {
    fn name(&self) -> &str {
        "SecurityHeadersFilter"
    }
}

impl Deref for SecurityHeadersFilter {
    type Target = PathMatchingFilter;

    fn deref(&self) -> &Self::Target {
        &self.path_matching_filter
    }
}

impl DerefMut for SecurityHeadersFilter {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.path_matching_filter
    }
}

impl Default for SecurityHeadersFilter {
    fn default() -> Self {
        Self {
            path_matching_filter: Default::default(),
            frame_options: Self::DEFAULT_FRAME_OPTIONS,
            referrer_policy: Self::DEFAULT_REFERRER_POLICY.to_string(),
            content_security_policy: None,
            hsts_max_age: Some(Self::DEFAULT_HSTS_MAX_AGE),
            hsts_include_subdomains: false,
            hsts_preload: false,
            hsts_on_every_request: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::{
        body::Body,
        http::{Request, StatusCode},
        response::Response,
    };
    use next_web_core::http::HttpResponse;

    use super::{FrameOptions, SecurityHeadersFilter};
    use crate::web::filter::path_matching_filter::PathMatchingFilterExt;

    fn http_request(uri: &str) -> Request<Body> {
        Request::builder()
            .uri(uri)
            .body(Body::empty())
            .expect("the request builds")
    }

    fn http_response() -> Response {
        Response::builder()
            .status(StatusCode::OK)
            .body(Body::empty())
            .expect("the response builds")
    }

    #[tokio::test]
    async fn the_default_headers_are_written() {
        let filter = SecurityHeadersFilter::default();
        let mut request = http_request("/orders");
        let mut response = http_response();

        assert!(
            filter
                .on_pre_handle(&mut request, &mut response, None)
                .await
        );
        assert_eq!(response.header("x-content-type-options"), Some("nosniff"));
        assert_eq!(response.header("x-frame-options"), Some("DENY"));
        assert_eq!(response.header("referrer-policy"), Some("no-referrer"));
        assert_eq!(
            response.header("strict-transport-security"),
            None,
            "HSTS is only written for a request known to be secure"
        );
    }

    #[tokio::test]
    async fn hsts_is_written_for_a_secure_request_and_can_be_forced() {
        let filter = SecurityHeadersFilter::default();
        let mut request = http_request("https://example.org/orders");
        let mut response = http_response();

        filter
            .on_pre_handle(&mut request, &mut response, None)
            .await;
        assert_eq!(
            response.header("strict-transport-security"),
            Some("max-age=31536000")
        );

        let mut filter = SecurityHeadersFilter::default();
        filter.set_hsts_on_every_request(true);
        filter.set_hsts_include_subdomains(true);
        filter.set_hsts_preload(true);
        let mut request = http_request("/orders");
        let mut response = http_response();

        filter
            .on_pre_handle(&mut request, &mut response, None)
            .await;
        assert_eq!(
            response.header("strict-transport-security"),
            Some("max-age=31536000; includeSubDomains; preload")
        );
    }

    #[tokio::test]
    async fn the_frame_and_content_security_policies_are_configurable() {
        let mut filter = SecurityHeadersFilter::default();
        filter.set_frame_options(FrameOptions::SameOrigin);
        filter.set_content_security_policy("default-src 'self'");
        let mut request = http_request("/orders");
        let mut response = http_response();

        filter
            .on_pre_handle(&mut request, &mut response, None)
            .await;
        assert_eq!(response.header("x-frame-options"), Some("SAMEORIGIN"));
        assert_eq!(
            response.header("content-security-policy"),
            Some("default-src 'self'")
        );

        filter.disable_hsts();
        filter.clear_content_security_policy();
        let mut response = http_response();
        filter
            .on_pre_handle(&mut request, &mut response, None)
            .await;
        assert_eq!(response.header("strict-transport-security"), None);
        assert_eq!(response.header("content-security-policy"), None);
    }
}
