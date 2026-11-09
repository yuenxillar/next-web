//! The policy that decides whether the forwarded headers of a request are
//! believed.
//!
//! Apache Shiro has no equivalent: it reads the scheme and the port of the
//! request it is handed, and a deployment behind a proxy is expected to make the
//! proxy rewrite the request. Next Web hands the filters the request the server
//! received, so the headers of the proxy are the only way to know what the client
//! used — and the filters have to know whom to believe.
//!
//! [`ForwardedHeaders`] answers three questions when the peer is trusted: whether
//! the client used a secure transport, which port it used, and which host it
//! addressed. A policy that trusts nobody — the default — answers none of them,
//! so behaviour is unchanged for an application that is reached directly.

use std::{fmt, net::IpAddr, sync::Arc};

use next_web_core::http::HttpRequest;

/// The header a proxy states the scheme of the original request in.
pub const X_FORWARDED_PROTO: &str = "x-forwarded-proto";
/// The header a proxy states the port of the original request in.
pub const X_FORWARDED_PORT: &str = "x-forwarded-port";
/// The header a proxy states the host of the original request in.
pub const X_FORWARDED_HOST: &str = "x-forwarded-host";

/// The scheme of a request that arrived over TLS.
const HTTPS: &str = "https";

/// A network whose peers may state what the original request used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TrustedNetwork {
    network: IpAddr,
    prefix: u8,
}

impl TrustedNetwork {
    /// Returns whether the address belongs to the network.
    ///
    /// An IPv4 address that arrives as an IPv4-mapped IPv6 one — which is what a
    /// socket bound to `::` reports for an IPv4 client — is matched as the IPv4
    /// address it stands for, so a policy written in IPv4 terms covers both.
    fn contains(&self, address: IpAddr) -> bool {
        let address = unmap(address);

        match (self.network, address) {
            (IpAddr::V4(network), IpAddr::V4(address)) => masks_match(
                u128::from(u32::from(network)),
                u128::from(u32::from(address)),
                self.prefix,
                32,
            ),
            (IpAddr::V6(network), IpAddr::V6(address)) => {
                masks_match(u128::from(network), u128::from(address), self.prefix, 128)
            }
            _ => false,
        }
    }
}

/// Returns the IPv4 address an IPv4-mapped IPv6 address stands for.
fn unmap(address: IpAddr) -> IpAddr {
    match address {
        IpAddr::V6(address) => match address.to_ipv4_mapped() {
            Some(address) => IpAddr::V4(address),
            None => IpAddr::V6(address),
        },
        address => address,
    }
}

/// Returns whether two addresses share the first `prefix` bits.
///
/// A prefix of zero matches everything and is handled apart: shifting a value by
/// its own width is not defined.
fn masks_match(network: u128, address: u128, prefix: u8, width: u8) -> bool {
    if prefix == 0 {
        return true;
    }

    if prefix > width {
        return false;
    }

    let shift = u32::from(width - prefix);
    let mask = u128::MAX << shift;

    (network & mask) == (address & mask)
}

#[derive(Clone, Default)]
struct Policy {
    trusts_every_peer: bool,
    networks: Vec<TrustedNetwork>,
}

/// The peers whose forwarded headers are believed, and the answers they give.
///
/// The policy is cheap to clone and is meant to be handed to every object that
/// has to look at the headers — the `ssl` filter, the `port` filter and the
/// session manager that writes the cookie — so one configuration covers the whole
/// request path.
///
/// The default trusts no peer, which makes the filters read the request exactly
/// as they would without this type: an application that is reached directly needs
/// no configuration at all.
#[derive(Clone, Default)]
pub struct ForwardedHeaders {
    policy: Arc<Policy>,
}

impl ForwardedHeaders {
    /// Returns a policy that believes no peer.
    ///
    /// This is the default: the forwarded headers of a request are ignored, and
    /// the scheme and port of the request itself are used.
    pub fn none() -> Self {
        Self::default()
    }

    /// Returns a policy that believes every peer.
    ///
    /// A client that reaches the application without going through the proxy can
    /// then claim any scheme, port and host. Only use it when nothing else can
    /// reach the process — a container that is only exposed through the proxy, or
    /// a sidecar that is not routable on its own — and prefer
    /// [`ForwardedHeaders::with_trusted_peer`] or
    /// [`ForwardedHeaders::with_trusted_network`] everywhere else.
    pub fn trust_every_peer() -> Self {
        Self {
            policy: Arc::new(Policy {
                trusts_every_peer: true,
                networks: Vec::new(),
            }),
        }
    }

    /// Returns the policy with one more trusted peer.
    ///
    /// # Arguments
    ///
    /// * `peer` - The address of the proxy, as the socket reports it.
    pub fn with_trusted_peer(mut self, peer: IpAddr) -> Self {
        let prefix = match peer {
            IpAddr::V4(_) => 32,
            IpAddr::V6(_) => 128,
        };

        self.push(TrustedNetwork {
            network: peer,
            prefix,
        });
        self
    }

    /// Returns the policy with one more trusted network.
    ///
    /// # Arguments
    ///
    /// * `network` - The first address of the network.
    /// * `prefix` - How many leading bits of the address the network keeps. A
    ///   value larger than the width of the address — `32` for IPv4, `128` for
    ///   IPv6 — never matches anything.
    pub fn with_trusted_network(mut self, network: IpAddr, prefix: u8) -> Self {
        self.push(TrustedNetwork { network, prefix });
        self
    }

    /// Returns the policy with one more trusted network, written in CIDR form.
    ///
    /// # Arguments
    ///
    /// * `cidr` - A network such as `10.0.0.0/8`, `192.168.1.0/24` or `::1/128`.
    ///   An address without a prefix is a network of one address.
    ///
    /// # Errors
    ///
    /// Returns a message when the text is not an address, or when the prefix is
    /// not a number.
    pub fn with_trusted_cidr(self, cidr: &str) -> Result<Self, String> {
        let (address, prefix) = match cidr.split_once('/') {
            Some((address, prefix)) => {
                let prefix = prefix.parse::<u8>().map_err(|_| {
                    format!("`{cidr}` is not a network: the prefix is not a number")
                })?;
                (address, Some(prefix))
            }
            None => (cidr, None),
        };

        let network = address
            .parse::<IpAddr>()
            .map_err(|_| format!("`{cidr}` is not a network: `{address}` is not an address"))?;

        let prefix = prefix.unwrap_or(match network {
            IpAddr::V4(_) => 32,
            IpAddr::V6(_) => 128,
        });

        Ok(self.with_trusted_network(network, prefix))
    }

    fn push(&mut self, network: TrustedNetwork) {
        // `Arc::make_mut` would clone the policy on every added network if the
        // handle were already shared, which is why the builder runs before the
        // policy is handed out.
        Arc::make_mut(&mut self.policy).networks.push(network);
    }

    /// Returns whether the policy believes the peer that sent the request.
    ///
    /// A request whose peer address the transport did not record is not believed,
    /// even by [`ForwardedHeaders::trust_every_peer`]: the policy cannot tell
    /// whether the request came from the proxy or from a client that reached the
    /// process directly.
    ///
    /// # Arguments
    ///
    /// * `request` - The request whose peer is checked.
    pub fn is_trusted_peer(&self, request: &dyn HttpRequest) -> bool {
        let Some(peer) = request.remote_addr().map(|address| address.ip()) else {
            return false;
        };

        self.policy.trusts_every_peer
            || self
                .policy
                .networks
                .iter()
                .any(|network| network.contains(peer))
    }

    /// Returns the scheme the client used, when the policy believes the peer.
    ///
    /// # Arguments
    ///
    /// * `request` - The request whose headers are read.
    pub fn scheme<'a>(&self, request: &'a dyn HttpRequest) -> Option<&'a str> {
        self.first_value(request, X_FORWARDED_PROTO)
    }

    /// Returns whether the client used a secure transport, when the policy
    /// believes the peer.
    ///
    /// The answer is `Some(true)` for `https` and `wss`, `Some(false)` for any
    /// other scheme the proxy names, and `None` when the proxy said nothing or is
    /// not believed.
    ///
    /// # Arguments
    ///
    /// * `request` - The request whose headers are read.
    pub fn is_secure(&self, request: &dyn HttpRequest) -> Option<bool> {
        self.scheme(request)
            .map(|scheme| scheme.eq_ignore_ascii_case(HTTPS) || scheme.eq_ignore_ascii_case("wss"))
    }

    /// Returns the port the client used, when the policy believes the peer.
    ///
    /// `X-Forwarded-Port` wins when the proxy sends it. Otherwise the port follows
    /// from the forwarded scheme, which is what a proxy that states only
    /// `X-Forwarded-Proto` implies: `443` for `https`, `80` for anything else.
    ///
    /// # Arguments
    ///
    /// * `request` - The request whose headers are read.
    pub fn port(&self, request: &dyn HttpRequest) -> Option<u16> {
        if let Some(port) = self
            .first_value(request, X_FORWARDED_PORT)
            .and_then(|port| port.parse::<u16>().ok())
        {
            return Some(port);
        }

        self.is_secure(request)
            .map(|secure| if secure { 443 } else { 80 })
    }

    /// Returns the host the client addressed, when the policy believes the peer.
    ///
    /// The value is the one the proxy reports, not the `Host` header of the
    /// forwarded request: a proxy usually rewrites that header to its own name.
    ///
    /// # Arguments
    ///
    /// * `request` - The request whose headers are read.
    pub fn host<'a>(&self, request: &'a dyn HttpRequest) -> Option<&'a str> {
        self.first_value(request, X_FORWARDED_HOST)
    }

    /// Returns the first token of a header, when the peer is believed.
    ///
    /// A proxy appends to the list of an incoming header instead of replacing it,
    /// so the first token of the first value is the one the client's own proxy
    /// wrote — the rest of the list was added by proxies in front of it, which is
    /// what an attacker controls when the application is reachable directly.
    fn first_value<'a>(&self, request: &'a dyn HttpRequest, name: &str) -> Option<&'a str> {
        if !self.is_trusted_peer(request) {
            return None;
        }

        request
            .header_values(name)
            .into_iter()
            .flat_map(|value| value.split(','))
            .map(str::trim)
            .find(|value| !value.is_empty())
    }
}

impl fmt::Debug for ForwardedHeaders {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ForwardedHeaders")
            .field("trusts_every_peer", &self.policy.trusts_every_peer)
            .field("networks", &self.policy.networks)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, SocketAddr};

    use axum::{
        body::Body,
        http::{Request, header},
    };

    use super::ForwardedHeaders;

    /// Builds a request from a peer address and headers.
    ///
    /// The URI carries no scheme, which is what a request an HTTP server hands to
    /// an application looks like behind a proxy: the only thing that says the
    /// client used HTTPS is the header of the proxy.
    fn request(peer: &str, headers: &[(&str, &str)]) -> Request<Body> {
        let mut builder = Request::builder().uri("/account");

        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }

        let mut request = builder.body(Body::empty()).expect("the request builds");
        let peer: IpAddr = peer.parse().expect("the peer parses");
        request
            .extensions_mut()
            .insert(SocketAddr::new(peer, 50000));

        request
    }

    fn proxy() -> ForwardedHeaders {
        ForwardedHeaders::none()
            .with_trusted_cidr("10.0.0.0/8")
            .expect("the network parses")
    }

    #[test]
    fn a_trusted_network_keeps_the_bits_of_its_prefix() {
        let policy = proxy();
        let inside = request("10.1.2.3", &[]);
        let outside = request("11.0.0.1", &[]);

        assert!(policy.is_trusted_peer(&inside));
        assert!(!policy.is_trusted_peer(&outside));
    }

    #[test]
    fn a_network_of_no_prefix_matches_every_address_of_its_family() {
        let policy = ForwardedHeaders::none()
            .with_trusted_cidr("0.0.0.0/0")
            .expect("the network parses");

        assert!(policy.is_trusted_peer(&request("8.8.8.8", &[])));
        assert!(policy.is_trusted_peer(&request("10.0.0.1", &[])));
    }

    #[test]
    fn an_address_without_a_prefix_is_one_address() {
        let policy = ForwardedHeaders::none()
            .with_trusted_cidr("192.168.1.10")
            .expect("the network parses");

        assert!(policy.is_trusted_peer(&request("192.168.1.10", &[])));
        assert!(!policy.is_trusted_peer(&request("192.168.1.11", &[])));
    }

    #[test]
    fn an_ipv4_mapped_address_is_matched_as_ipv4() {
        let policy = proxy();

        assert!(policy.is_trusted_peer(&request("::ffff:10.0.0.1", &[])));
    }

    #[test]
    fn a_prefix_wider_than_the_address_never_matches() {
        let policy = ForwardedHeaders::none()
            .with_trusted_cidr("127.0.0.0/40")
            .expect("parses");

        assert!(!policy.is_trusted_peer(&request("127.0.0.1", &[])));
    }

    #[test]
    fn a_policy_that_trusts_nobody_trusts_nobody() {
        let policy = ForwardedHeaders::none();

        assert!(!policy.is_trusted_peer(&request("127.0.0.1", &[])));
        assert!(!policy.is_trusted_peer(&request("10.0.0.1", &[])));
    }

    #[test]
    fn a_missing_peer_address_is_not_trusted_even_by_the_open_policy() {
        let policy = ForwardedHeaders::trust_every_peer();
        let mut request = request("127.0.0.1", &[]);
        request.extensions_mut().remove::<SocketAddr>();

        assert!(!policy.is_trusted_peer(&request));
    }

    #[test]
    fn a_bad_network_is_refused_with_a_message() {
        assert!(
            ForwardedHeaders::none()
                .with_trusted_cidr("10.0.0.0/x")
                .is_err()
        );
        assert!(
            ForwardedHeaders::none()
                .with_trusted_cidr("proxy.internal/8")
                .is_err()
        );
        assert!(
            ForwardedHeaders::none()
                .with_trusted_cidr("::1/128")
                .is_ok()
        );
    }

    #[test]
    fn a_believed_peer_says_which_scheme_and_port_the_client_used() {
        let policy = proxy();
        let secure = request(
            "10.0.0.5",
            &[
                (header::HOST.as_str(), "api.internal"),
                ("x-forwarded-proto", "https"),
            ],
        );

        assert_eq!(policy.scheme(&secure), Some("https"));
        assert_eq!(policy.is_secure(&secure), Some(true));
        assert_eq!(policy.port(&secure), Some(443));

        let plain = request("10.0.0.5", &[("x-forwarded-proto", "http")]);
        assert_eq!(policy.is_secure(&plain), Some(false));
        assert_eq!(policy.port(&plain), Some(80));
    }

    #[test]
    fn a_port_the_proxy_states_wins_over_the_one_the_scheme_implies() {
        let policy = proxy();
        let request = request(
            "10.0.0.5",
            &[("x-forwarded-proto", "https"), ("x-forwarded-port", "8443")],
        );

        assert_eq!(policy.port(&request), Some(8443));
    }

    #[test]
    fn a_header_a_client_could_have_written_is_ignored_from_an_untrusted_peer() {
        let policy = proxy();
        let request = request(
            "203.0.113.9",
            &[
                ("x-forwarded-proto", "https"),
                ("x-forwarded-port", "443"),
                ("x-forwarded-host", "admin.example"),
            ],
        );

        assert_eq!(policy.scheme(&request), None);
        assert_eq!(policy.is_secure(&request), None);
        assert_eq!(policy.port(&request), None);
        assert_eq!(policy.host(&request), None);
    }

    #[test]
    fn the_first_token_is_the_one_the_proxy_of_the_client_wrote() {
        let policy = proxy();
        let request = request(
            "10.0.0.5",
            &[
                ("x-forwarded-proto", "https, http"),
                ("x-forwarded-host", "api.example, internal.example"),
            ],
        );

        assert_eq!(policy.scheme(&request), Some("https"));
        assert_eq!(policy.host(&request), Some("api.example"));
    }

    #[test]
    fn a_repeated_header_is_read_from_the_first_value() {
        let policy = proxy();
        let request = request(
            "10.0.0.5",
            &[
                ("x-forwarded-proto", "https"),
                ("x-forwarded-proto", "http"),
            ],
        );

        assert_eq!(policy.scheme(&request), Some("https"));
    }

    #[test]
    fn a_proxy_that_says_nothing_leaves_the_question_open() {
        let policy = proxy();
        let request = request("10.0.0.5", &[]);

        assert_eq!(policy.scheme(&request), None);
        assert_eq!(policy.is_secure(&request), None);
        assert_eq!(policy.port(&request), None);
        assert_eq!(policy.host(&request), None);
    }

    #[test]
    fn the_websocket_scheme_counts_as_secure() {
        let policy = proxy();
        let request = request("10.0.0.5", &[("x-forwarded-proto", "wss")]);

        assert_eq!(policy.is_secure(&request), Some(true));
    }
}
