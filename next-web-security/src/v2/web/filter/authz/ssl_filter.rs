//! The filter behind `ssl` in a chain definition: Apache Shiro's `SslFilter`.
//!
//! The filter requires the request on the HTTPS port — `443` by default — and a
//! secure request; a request on another port is redirected to the HTTPS one. It
//! can also add the `Strict-Transport-Security` header to the response, which it
//! does not do unless the application turns it on.

use std::ops::{Deref, DerefMut};

use next_web_core::{
    Named, Required,
    any::AnyValue,
    async_trait,
    error::BoxError,
    http::{HttpRequest, HttpResponse},
};

use crate::web::filter::{
    access_control_filter::AccessControlFilterExt,
    advice_filter::AdviceFilterExt,
    authz::port_filter::PortFilter,
    once_per_request_filter::OncePerRequestFilter,
    path_matching_filter::{PathMatchingFilter, PathMatchingFilterExt},
};

/// The filter that requires a secure request on the HTTPS port.
///
/// Apache Shiro's `SslFilter`, the `ssl` name of a chain definition. The port
/// check and the redirect of a request on another port are the ones of the
/// [`PortFilter`] underneath; this filter adds the requirement that the request
/// arrived over a secure transport.
///
/// Nothing here inspects the transport: [`HttpRequest::is_secure`] reports
/// whether the scheme of the request URI is `https`, which is a property of the
/// request the server received. A deployment that terminates TLS at a proxy
/// therefore sets a [`ForwardedHeaders`](crate::web::util::forwarded_headers::ForwardedHeaders)
/// policy on this filter, and the scheme becomes the one the trusted proxy
/// reports for the client; without the policy every request of such a deployment
/// looks like plain HTTP and the chain redirects to itself forever.
///
/// A request that arrives over plain HTTP but claims `https` in its URI is still
/// accepted, and the certificate a client presents is not looked at. The policy
/// is what keeps a client from choosing the scheme it is judged by.
#[derive(Clone)]
pub struct SslFilter {
    hsts: HSTS,
    port_filter: PortFilter,
}

impl SslFilter {
    /// The port of HTTPS, and the port the filter requires by default.
    pub const DEFAULT_HTTPS_PORT: u16 = 443;
    /// The scheme of HTTPS: the scheme of the URI a secure request carries.
    pub const HTTPS_SCHEME: &str = "https";

    /// Returns the scheme a request on the given port is redirected with.
    ///
    /// Port `80` gives `http` and every other port gives `https`. The scheme of
    /// the request is not consulted, unlike
    /// [`PortFilter::get_scheme`](crate::web::filter::authz::port_filter::PortFilter::get_scheme).
    ///
    /// # Arguments
    ///
    /// * `request_scheme` - The scheme of the request URI; unused by this filter,
    ///   and kept for the signature of the Shiro method.
    /// * `port` - The port the redirect targets.
    pub fn get_scheme<'a>(&self, _request_scheme: Option<&'a str>, port: u16) -> &'a str {
        if port == PortFilter::DEFAULT_HTTP_PORT {
            return PortFilter::HTTP_SCHEME;
        } else {
            return Self::HTTPS_SCHEME;
        }
    }
}

#[async_trait]
impl AccessControlFilterExt for SslFilter {
    async fn is_access_allowed(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        mapped_value: Option<AnyValue>,
    ) -> bool {
        // The port is checked first: a request that arrives on the wrong one is
        // redirected, and the redirect does not depend on the scheme.
        if !self
            .port_filter
            .is_access_allowed(request, response, mapped_value)
            .await
        {
            return false;
        }

        // A proxy that says the client used HTTPS is believed only when the policy
        // names it as a peer; every other request is judged by its own scheme.
        self.port_filter
            .get_forwarded_headers()
            .is_secure(request)
            .unwrap_or_else(|| request.is_secure())
    }

    async fn on_access_denied(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        mapped_value: Option<AnyValue>,
    ) -> bool {
        self.port_filter
            .on_access_denied(request, response, mapped_value)
            .await
    }
}

#[async_trait]
impl AdviceFilterExt for SslFilter {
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
        // The port filter underneath answers the refused request, so the URL
        // belongs to it.
        self.port_filter.apply_unauthorized_url(unauthorized_url)
    }

    async fn post_handle(
        &self,
        _request: &dyn HttpRequest,
        response: &mut dyn HttpResponse,
    ) -> Result<(), BoxError> {
        if self.hsts.is_enabled() {
            let mut directives = String::with_capacity(64);
            directives.push_str("max-age=");
            directives.push_str(&self.hsts.get_max_age().to_string());

            if self.hsts.is_include_sub_domains() {
                directives.push_str("; includeSubDomains");
            }

            response.append_header(HSTS::HTTP_HEADER, &directives);
        }
        Ok(())
    }
}

impl Required<OncePerRequestFilter> for SslFilter {
    fn get_object(&self) -> &OncePerRequestFilter {
        &self
            .port_filter
            .access_control_filter
            .once_per_request_filter
    }

    fn get_mut_object(&mut self) -> &mut OncePerRequestFilter {
        &mut self
            .port_filter
            .access_control_filter
            .once_per_request_filter
    }
}

impl Required<PathMatchingFilter> for SslFilter {
    fn get_object(&self) -> &PathMatchingFilter {
        &self.port_filter.access_control_filter.path_matching_filter
    }

    fn get_mut_object(&mut self) -> &mut PathMatchingFilter {
        &mut self.port_filter.access_control_filter.path_matching_filter
    }
}

impl Named for SslFilter {
    fn name(&self) -> &str {
        "SslFilter"
    }
}

impl Deref for SslFilter {
    type Target = PortFilter;

    fn deref(&self) -> &Self::Target {
        &self.port_filter
    }
}

impl DerefMut for SslFilter {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.port_filter
    }
}

impl Default for SslFilter {
    fn default() -> Self {
        let mut port_filter: PortFilter = Default::default();
        port_filter.set_port(Self::DEFAULT_HTTPS_PORT);
        Self {
            port_filter,
            hsts: Default::default(),
        }
    }
}

/// The `Strict-Transport-Security` header the `ssl` filter can add.
///
/// Apache Shiro's `Hsts`. It is disabled by default: a filter that is not turned
/// on adds no header and changes nothing about the response. When it is enabled, the
/// header is added to the response after the rest of the chain has run, built from
/// [`Self::get_max_age`] and [`Self::is_include_sub_domains`]; a request the filter
/// itself refuses is answered without it.
///
/// A browser that has seen the header refuses plain HTTP to the host for the
/// lifetime given, so a long `max-age` must only be set once the whole host, and
/// every subdomain when `includeSubDomains` is set, is served over HTTPS.
#[derive(Clone)]
pub struct HSTS {
    enabled: bool,
    max_age: u32,
    include_sub_domains: bool,
}

impl HSTS {
    /// The name of the header: `Strict-Transport-Security`.
    pub const HTTP_HEADER: &str = "Strict-Transport-Security";
    /// Whether the header is added by default: `false`, so the filter has to be
    /// turned on.
    pub const DEFAULT_ENABLED: bool = false;
    /// The lifetime of the header in seconds when the application names none:
    /// one year.
    pub const DEFAULT_MAX_AGE: u32 = 31536000;
    /// Whether the header covers the subdomains of the host by default.
    pub const DEFAULT_INCLUDE_SUB_DOMAINS: bool = false;

    /// Returns whether the header is added.
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Sets whether the header is added.
    ///
    /// # Arguments
    ///
    /// * `enabled` - Whether the response of a request that runs through the chain
    ///   carries the header.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    /// Returns the lifetime of the header, in seconds.
    pub fn get_max_age(&self) -> u32 {
        self.max_age
    }

    /// Sets the lifetime of the header, in seconds.
    ///
    /// # Arguments
    ///
    /// * `max_age` - How long a browser refuses plain HTTP to the host.
    pub fn set_max_age(&mut self, max_age: u32) {
        self.max_age = max_age;
    }

    /// Returns whether the header covers the subdomains of the host.
    pub fn is_include_sub_domains(&self) -> bool {
        self.include_sub_domains
    }

    /// Sets whether the header covers the subdomains of the host.
    ///
    /// # Arguments
    ///
    /// * `include_sub_domains` - Whether the header carries
    ///   `includeSubDomains`.
    pub fn set_include_sub_domains(&mut self, include_sub_domains: bool) {
        self.include_sub_domains = include_sub_domains;
    }
}

impl Default for HSTS {
    fn default() -> Self {
        Self {
            enabled: Self::DEFAULT_ENABLED,
            max_age: Self::DEFAULT_MAX_AGE,
            include_sub_domains: Self::DEFAULT_INCLUDE_SUB_DOMAINS,
        }
    }
}
