//! The filter behind `port` in a chain definition: Apache Shiro's `PortFilter`.
//!
//! The filter requires the request to arrive on the port the chain names and
//! redirects a request on another port to the same path on the configured one.
//! The [`SslFilter`] of the `ssl` name is built on it: it adds the requirement
//! that the request is secure.

use std::ops::{Deref, DerefMut};

use next_web_core::{
    Named, Required,
    any::AnyValue,
    async_trait,
    http::{HttpRequest, HttpResponse},
};

use crate::{
    core::util::web::WebUtils,
    web::{
        filter::{
            access_control_filter::AccessControlFilterExt,
            advice_filter::AdviceFilterExt,
            authz::{authorization_filter::AuthorizationFilter, ssl_filter::SslFilter},
            once_per_request_filter::OncePerRequestFilter,
            path_matching_filter::{PathMatchingFilter, PathMatchingFilterExt},
        },
        util::forwarded_headers::ForwardedHeaders,
    },
};

/// The filter that requires the request on a given port.
///
/// Apache Shiro's `PortFilter`, the `port` name of a chain definition:
/// `port[443]` requires a request on `443`. A request on another port is answered
/// with a redirect to the same path and query on the configured port, and the chain
/// stops there. The scheme of the request is not part of the check; the `ssl` filter
/// adds it.
///
/// The port that is compared is the port of the request URI, not the port of the
/// socket the request arrived on: an origin-form request — the form every browser
/// sends to an HTTP server — carries no port, and this filter then reads it as
/// `80`. A deployment behind a proxy that terminates the connection sets a
/// [`ForwardedHeaders`] policy on the filter, and the port of the request is then
/// the one the proxy reports for the client.
///
/// The host of the redirect is the `Host` header of the request, or `localhost`
/// when the request carries none, so a client that can choose that header can
/// choose where the redirect sends it. A deployment behind a proxy trusts the
/// `X-Forwarded-Host` of that proxy instead, through the same policy, and has to
/// keep clients from reaching the process directly.
#[derive(Clone)]
pub struct PortFilter {
    port: u16,
    forwarded_headers: ForwardedHeaders,
    authorization_filter: AuthorizationFilter,
}

impl PortFilter {
    /// The port of plain HTTP, and the port a request is assumed to use when its
    /// URI names none.
    pub const DEFAULT_HTTP_PORT: u16 = 80;
    /// The scheme of plain HTTP: the scheme of the redirect to port `80`.
    pub const HTTP_SCHEME: &str = "http";

    /// Returns the port the filter requires.
    pub fn get_port(&self) -> u16 {
        self.port
    }

    /// Sets the port the filter requires.
    ///
    /// # Arguments
    ///
    /// * `port` - The port a request has to arrive on to continue.
    pub fn set_port(&mut self, port: u16) {
        self.port = port;
    }

    /// Returns the policy that decides whether the forwarded headers are believed.
    pub fn get_forwarded_headers(&self) -> &ForwardedHeaders {
        &self.forwarded_headers
    }

    /// Sets the policy that decides whether the forwarded headers are believed.
    ///
    /// With the default policy the filter reads the port of the request URI, which
    /// is the port of the socket only when the client addressed one. A deployment
    /// that terminates TLS at a proxy sets the peers of that proxy here, and the
    /// filter then reads the port and the host the proxy reports; without it, every
    /// request arrives on `80` as far as the filter can tell, and a `port[443]` or
    /// `ssl` chain redirects forever.
    ///
    /// # Arguments
    ///
    /// * `forwarded_headers` - The policy to apply.
    pub fn set_forwarded_headers(&mut self, forwarded_headers: ForwardedHeaders) {
        self.forwarded_headers = forwarded_headers;
    }

    /// Returns the port the filter requires for this request.
    ///
    /// The port of a chain definition arrives as the text between the brackets —
    /// `port[8443]` is the string `8443` — so the first value is parsed. A value
    /// that is not a number leaves the port of the filter in force, which is what
    /// a filter the application configured with
    /// [`PortFilter::set_port`] expects; the request is not refused for a
    /// configuration the filter cannot read.
    ///
    /// # Arguments
    ///
    /// * `mapped_value` - The configuration of the path the request matched.
    fn to_port(&self, mapped_value: Option<&AnyValue>) -> u16 {
        let Some(value) = mapped_value else {
            return self.get_port();
        };

        if let Some(port) = value.as_u64().map(|value| value as u16) {
            return port;
        }

        if let Some(port) = value
            .as_str_iter()
            .and_then(|mut values| values.next())
            .and_then(|value| value.trim().parse::<u16>().ok())
        {
            return port;
        }

        self.get_port()
    }

    /// Returns the scheme a request on the given port is redirected with.
    ///
    /// Port `80` is `http` and port `443` is `https`. Any other port keeps the
    /// scheme of the request, and falls back to `http` when the request names
    /// none.
    ///
    /// # Arguments
    ///
    /// * `request_scheme` - The scheme of the request URI, when it has one.
    /// * `port` - The port the redirect targets.
    pub fn get_scheme<'a>(&self, request_scheme: Option<&'a str>, port: u16) -> &'a str {
        if port == Self::DEFAULT_HTTP_PORT {
            return Self::HTTP_SCHEME;
        } else if port == SslFilter::DEFAULT_HTTPS_PORT {
            return SslFilter::HTTPS_SCHEME;
        } else {
            return request_scheme.unwrap_or(Self::HTTP_SCHEME);
        }
    }
}

#[async_trait]
impl AccessControlFilterExt for PortFilter {
    async fn is_access_allowed(
        &self,
        request: &mut dyn HttpRequest,
        _response: &mut dyn HttpResponse,
        mapped_value: Option<AnyValue>,
    ) -> bool {
        let port = self.to_port(mapped_value.as_ref());
        let request_port = self
            .forwarded_headers
            .port(request)
            .or_else(|| request.server_port());

        port == request_port.unwrap_or(Self::DEFAULT_HTTP_PORT)
    }

    async fn on_access_denied(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        mapped_value: Option<AnyValue>,
    ) -> bool {
        let port = self.to_port(mapped_value.as_ref());

        // The redirect has to send the client to a URL it can reach. Behind a
        // proxy, the scheme the client used is the one of the proxy, not the one
        // of the plain request the application sees. The target port decides the
        // scheme all the same: a client sent to `443` is sent to `https`.
        let client_scheme = self
            .forwarded_headers
            .scheme(request)
            .or_else(|| request.scheme());
        let scheme = self.get_scheme(client_scheme, port).to_string();

        let mut url = String::with_capacity(64);
        url.push_str(&scheme);
        url.push_str("://");
        url.push_str(
            &self
                .forwarded_headers
                .host(request)
                .map(str::to_string)
                .or_else(|| request.server_name())
                .unwrap_or_else(|| String::from("localhost")),
        );

        if port != Self::DEFAULT_HTTP_PORT && port != SslFilter::DEFAULT_HTTPS_PORT {
            url.push(':');
            url.push_str(&port.to_string());
        }

        url.push_str(request.path());
        if let Some(query) = request.query() {
            url.push('?');
            url.push_str(query);
        }

        WebUtils::issue_redirect(request, response, &url);

        false
    }
}

#[async_trait]
impl AdviceFilterExt for PortFilter {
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

    fn apply_unauthorized_url(&mut self, unauthorized_url: &str) -> bool {
        self.authorization_filter
            .apply_unauthorized_url_if_absent(unauthorized_url)
    }
}

impl Required<OncePerRequestFilter> for PortFilter {
    fn get_object(&self) -> &OncePerRequestFilter {
        &self.access_control_filter.path_matching_filter
    }

    fn get_mut_object(&mut self) -> &mut OncePerRequestFilter {
        &mut self.access_control_filter.once_per_request_filter
    }
}

impl Required<PathMatchingFilter> for PortFilter {
    fn get_object(&self) -> &PathMatchingFilter {
        &self.access_control_filter.path_matching_filter
    }

    fn get_mut_object(&mut self) -> &mut PathMatchingFilter {
        &mut self.access_control_filter.path_matching_filter
    }
}

impl Named for PortFilter {
    fn name(&self) -> &str {
        "PortFilter"
    }
}

impl Deref for PortFilter {
    type Target = AuthorizationFilter;

    fn deref(&self) -> &Self::Target {
        &self.authorization_filter
    }
}

impl DerefMut for PortFilter {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.authorization_filter
    }
}

impl Default for PortFilter {
    fn default() -> Self {
        Self {
            port: Self::DEFAULT_HTTP_PORT,
            forwarded_headers: ForwardedHeaders::none(),
            authorization_filter: Default::default(),
        }
    }
}
