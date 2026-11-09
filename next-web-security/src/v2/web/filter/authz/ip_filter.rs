//! The filter behind `ip` in a chain definition: Apache Shiro's `IpFilter`.
//!
//! The filter admits the client addresses of an allowlist and refuses the ones of
//! a denylist; a request from an address that neither list names is refused. It
//! reads the peer address of the request, so behind a reverse proxy it sees the
//! proxy unless the deployment resolves the client address before the chain runs.

use std::{
    net::IpAddr,
    ops::{Deref, DerefMut},
    sync::Arc,
};

use next_web_core::{
    Named, Required,
    any::AnyValue,
    async_trait,
    http::{HttpRequest, HttpResponse},
};

use crate::web::filter::{
    access_control_filter::AccessControlFilterExt,
    advice_filter::AdviceFilterExt,
    authz::{
        authorization_filter::AuthorizationFilter, default_ip_source::DefaultIpSource,
        ip_address_matcher::IpAddressMatcher, ip_source::IpSource,
    },
    once_per_request_filter::OncePerRequestFilter,
    path_matching_filter::{PathMatchingFilter, PathMatchingFilterExt},
};

/// The filter that decides by the client address of the request.
///
/// Apache Shiro's `IpFilter`, the `ip` name of a chain definition. The lists can
/// be given on the filter ([`Self::authorized_ips`], [`Self::set_denied_ips`],
/// both taking addresses or CIDR ranges) or supplied by an [`IpSource`] that is
/// consulted for every request.
///
/// The decision is: a denylisted address is refused, even when it is also
/// allowlisted; an allowlisted address is admitted; anything else is refused. A
/// filter with an empty allowlist therefore refuses every request — including one
/// the application configured with a denylist only, expecting the rest to pass. A
/// request whose peer address is unknown is refused as well, so a missing address
/// fails closed.
///
/// The address is the peer of the connection, never a forwarded header, so a
/// request from behind a proxy is judged by the address of the proxy.
#[derive(Clone)]
pub struct IpFilter {
    ip_source: Arc<dyn IpSource>,
    authorized_ip_matchers: Vec<IpAddressMatcher>,
    denied_ip_matchers: Vec<IpAddressMatcher>,

    authorization_filter: AuthorizationFilter,
}

impl IpFilter {
    /// Adds an allowlist of client IP addresses or CIDR ranges, separated by
    /// commas or ASCII whitespace.
    ///
    /// Returns an error for invalid configuration rather than panicking while
    /// the application starts.
    pub fn authorized_ips(&mut self, ips: &str) -> Result<(), String> {
        let parsed = ips
            .split(|character: char| character == ',' || character.is_ascii_whitespace())
            .map(str::trim)
            .filter(|ip| !ip.is_empty())
            .map(IpAddressMatcher::new)
            .collect::<Result<Vec<_>, _>>()?;
        self.authorized_ip_matchers.extend(parsed);
        Ok(())
    }

    /// Adds a denylist of client IP addresses or CIDR ranges, separated by
    /// commas or ASCII whitespace.
    ///
    /// Returns an error for invalid configuration rather than panicking while
    /// the application starts.
    pub fn set_denied_ips(&mut self, ips: &str) -> Result<(), String> {
        let parsed = ips
            .split(|character: char| character == ',' || character.is_ascii_whitespace())
            .map(str::trim)
            .filter(|ip| !ip.is_empty())
            .map(IpAddressMatcher::new)
            .collect::<Result<Vec<_>, _>>()?;
        self.denied_ip_matchers.extend(parsed);
        Ok(())
    }

    /// Replaces the source of the address lists the filter consults.
    ///
    /// The source is asked for its lists on every request, so a source that reads
    /// a file or a database sees the change without the filter being rebuilt.
    ///
    /// # Arguments
    ///
    /// * `ip_source` - The source whose lists are consulted after the lists the
    ///   filter itself holds.
    pub fn set_ip_source<T: IpSource + 'static>(&mut self, ip_source: T) {
        self.ip_source = Arc::new(ip_source);
    }

    /// Returns the IP of the peer connected to this request.
    ///
    /// The `Host` header names the virtual host, not the client. Forwarded IP
    /// headers are intentionally not trusted here. Deployments behind a proxy
    /// must ensure the HTTP server exposes the validated client address as the
    /// request peer address before this filter runs.
    pub fn get_remote_ip_from_request(&self, request: &dyn HttpRequest) -> Option<IpAddr> {
        request.remote_addr().map(|address| address.ip())
    }

    /// Returns the virtual host name from the `Host` header.
    ///
    /// This is retained for source compatibility. It does not return a client
    /// address and must not be used to make an IP authorization decision.
    #[deprecated(note = "Host is not a client IP; use get_remote_ip_from_request")]
    pub fn get_host_from_request<'a>(&self, request: &'a dyn HttpRequest) -> Option<&'a str> {
        request.host()
    }
}

#[async_trait]
impl AccessControlFilterExt for IpFilter {
    async fn is_access_allowed(
        &self,
        request: &mut dyn HttpRequest,
        _response: &mut dyn HttpResponse,
        _mapped_value: Option<AnyValue>,
    ) -> bool {
        let Some(remote_ip) = self.get_remote_ip_from_request(request) else {
            return false;
        };
        let remote_ip = remote_ip.to_string();
        {
            if self
                .denied_ip_matchers
                .iter()
                .any(|matcher| matcher.matches(&remote_ip))
            {
                return false;
            }

            if self.ip_source.get_denied_ips().iter().any(|ip| {
                IpAddressMatcher::new(ip)
                    .map(|matcher| matcher.matches(&remote_ip))
                    .unwrap_or(true)
            }) {
                return false;
            }

            if self
                .authorized_ip_matchers
                .iter()
                .any(|matcher| matcher.matches(&remote_ip))
            {
                return true;
            }

            if self.ip_source.get_authorized_ips().iter().any(|ip| {
                IpAddressMatcher::new(ip)
                    .map(|matcher| matcher.matches(&remote_ip))
                    .unwrap_or(false)
            }) {
                return true;
            }
        }

        false
    }

    async fn on_access_denied(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        mapped_value: Option<AnyValue>,
    ) -> bool {
        self.authorization_filter
            .on_access_denied(request, response, mapped_value)
            .await
    }
}

#[async_trait]
impl AdviceFilterExt for IpFilter {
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

impl Required<OncePerRequestFilter> for IpFilter {
    fn get_object(&self) -> &OncePerRequestFilter {
        &self
            .access_control_filter
            .path_matching_filter
            .advice_filter
            .once_per_request_filter
    }

    fn get_mut_object(&mut self) -> &mut OncePerRequestFilter {
        &mut self
            .access_control_filter
            .path_matching_filter
            .once_per_request_filter
    }
}

impl Required<PathMatchingFilter> for IpFilter {
    fn get_object(&self) -> &PathMatchingFilter {
        &self.access_control_filter.path_matching_filter
    }

    fn get_mut_object(&mut self) -> &mut PathMatchingFilter {
        &mut self.access_control_filter.path_matching_filter
    }
}

impl Named for IpFilter {
    fn name(&self) -> &str {
        "IpFilter"
    }
}

impl Deref for IpFilter {
    type Target = AuthorizationFilter;

    fn deref(&self) -> &Self::Target {
        &self.authorization_filter
    }
}

impl DerefMut for IpFilter {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.authorization_filter
    }
}

impl Default for IpFilter {
    fn default() -> Self {
        Self {
            ip_source: Arc::new(DefaultIpSource),
            authorization_filter: Default::default(),
            authorized_ip_matchers: Default::default(),
            denied_ip_matchers: Default::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};

    use axum::{
        body::Body,
        http::{HeaderValue, Request, header},
        response::Response,
    };

    use super::*;

    async fn allowed_for_peer(
        filter: &IpFilter,
        peer: Option<SocketAddr>,
        host: Option<&str>,
    ) -> bool {
        let mut request = Request::builder()
            .uri("/")
            .body(Body::empty())
            .expect("the request is built");

        if let Some(peer) = peer {
            request.extensions_mut().insert(peer);
        }
        if let Some(host) = host {
            request.headers_mut().insert(
                header::HOST,
                HeaderValue::from_str(host).expect("the host header is valid"),
            );
        }

        let mut response = Response::new(Body::empty());
        filter
            .is_access_allowed(&mut request, &mut response, None)
            .await
    }

    #[tokio::test]
    async fn host_header_cannot_spoof_the_client_ip() {
        let mut filter = IpFilter::default();
        filter
            .authorized_ips("192.168.1.0/24")
            .expect("the allowlist is valid");

        let untrusted_peer = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 8)), 44321);
        assert!(!allowed_for_peer(&filter, Some(untrusted_peer), Some("192.168.1.10")).await);
    }

    #[tokio::test]
    async fn allowlist_uses_peer_ip_even_when_host_differs() {
        let mut filter = IpFilter::default();
        filter
            .authorized_ips("192.168.1.0/24")
            .expect("the allowlist is valid");

        let trusted_peer = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20)), 44321);
        assert!(allowed_for_peer(&filter, Some(trusted_peer), Some("attacker.example")).await);
    }

    #[tokio::test]
    async fn missing_peer_address_fails_closed() {
        let mut filter = IpFilter::default();
        filter
            .authorized_ips("192.168.1.0/24")
            .expect("the allowlist is valid");

        assert!(!allowed_for_peer(&filter, None, Some("192.168.1.20")).await);
    }

    #[test]
    fn invalid_allowlist_and_denylist_entries_return_errors() {
        let mut filter = IpFilter::default();
        assert!(filter.authorized_ips("not-an-ip").is_err());
        assert!(filter.set_denied_ips("192.168.1.0/nope").is_err());

        assert!(filter.authorized_ip_matchers.is_empty());
        assert!(filter.denied_ip_matchers.is_empty());
    }

    #[test]
    fn ip_lists_accept_shiro_comma_and_whitespace_separators() {
        let mut filter = IpFilter::default();
        filter
            .authorized_ips("192.168.1.0/24, 10.0.0.0/8\t172.16.0.0/12")
            .expect("the allowlist is valid");

        assert_eq!(filter.authorized_ip_matchers.len(), 3);
    }
}
