//! What the `ssl` and `port` filters do when a proxy speaks for the client.
//!
//! A deployment usually terminates TLS at a proxy: the application sees a plain
//! HTTP request whose `X-Forwarded-*` headers describe what the client used. The
//! filters believe those headers only from a peer the application names, so a
//! client that reaches the process directly cannot claim a scheme it did not use.

#![cfg(all(feature = "v2", feature = "web"))]

use std::net::{IpAddr, SocketAddr};

use axum::{body::Body, http::Request, response::Response};
use next_web_core::http::HttpResponse;
use next_web_security::{
    core::session::mgt::{
        default_session_context::DefaultSessionContext, session_manager::SessionManager,
    },
    web::{
        filter::{
            access_control_filter::AccessControlFilterExt, authz::port_filter::PortFilter,
            authz::ssl_filter::SslFilter,
        },
        session::mgt::default_web_session_manager::DefaultWebSessionManager,
        util::forwarded_headers::ForwardedHeaders,
    },
};

/// Builds a request from a peer address and headers.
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

/// The policy of an application whose proxy sits in `10.0.0.0/8`.
fn policy() -> ForwardedHeaders {
    ForwardedHeaders::none()
        .with_trusted_cidr("10.0.0.0/8")
        .expect("the network parses")
}

/// Returns the `Location` of the response, if it has one.
fn location(response: &Response) -> Option<String> {
    response.header("location").map(str::to_string)
}

#[tokio::test]
async fn a_client_that_claims_https_is_not_believed() {
    let filter = SslFilter::default();
    let mut request = request("203.0.113.9", &[("x-forwarded-proto", "https")]);
    let mut response = Response::new(Body::empty());

    assert!(
        !filter
            .is_access_allowed(&mut request, &mut response, None)
            .await,
        "a client that reaches the application directly does not choose its scheme"
    );
}

#[tokio::test]
async fn an_ssl_chain_accepts_the_https_of_a_trusted_proxy() {
    let mut filter = SslFilter::default();
    filter.set_forwarded_headers(policy());

    // The application only ever sees the plain request of the proxy, so the port
    // and the scheme of the client are the ones the proxy reports.
    let mut request = request(
        "10.0.0.5",
        &[
            ("x-forwarded-proto", "https"),
            ("x-forwarded-port", "443"),
            ("host", "api.internal"),
        ],
    );
    let mut response = Response::new(Body::empty());

    assert!(
        filter
            .is_access_allowed(&mut request, &mut response, None)
            .await,
        "the request the proxy forwarded was made over HTTPS"
    );
    assert_eq!(
        location(&response),
        None,
        "an allowed request is not redirected"
    );
}

#[tokio::test]
async fn a_plain_request_of_a_client_that_goes_through_the_proxy_is_refused() {
    let mut filter = SslFilter::default();
    filter.set_forwarded_headers(policy());

    // A request the proxy says arrived over plain HTTP on port 80: the client
    // never used TLS, and the chain sends it to the HTTPS URL of the host it
    // asked for.
    let mut request = request(
        "10.0.0.5",
        &[
            ("x-forwarded-proto", "http"),
            ("x-forwarded-port", "80"),
            ("x-forwarded-host", "api.example"),
        ],
    );
    let mut response = Response::new(Body::empty());

    assert!(
        !filter
            .is_access_allowed(&mut request, &mut response, None)
            .await
    );
    // The redirect is what the chain runs once a filter refuses the request; the
    // filter that checks access does not write it by itself.
    assert!(
        !filter
            .on_access_denied(&mut request, &mut response, None)
            .await
    );
    assert_eq!(
        location(&response).as_deref(),
        Some("https://api.example/account"),
        "the redirect names the host the client asked for, not the one of the proxy"
    );
}

#[tokio::test]
async fn a_port_chain_reads_the_port_of_the_proxy() {
    let mut filter = PortFilter::default();
    filter.set_port(8443);
    filter.set_forwarded_headers(policy());

    let mut by_proxy = request("10.0.0.5", &[("x-forwarded-port", "8443")]);
    let mut response = Response::new(Body::empty());

    assert!(
        filter
            .is_access_allowed(&mut by_proxy, &mut response, None)
            .await,
        "the client used the port the chain requires, and the proxy said so"
    );

    let mut by_another_client = request("10.0.0.5", &[("x-forwarded-port", "443")]);
    assert!(
        !filter
            .is_access_allowed(&mut by_another_client, &mut response, None)
            .await,
        "a client on another port is redirected"
    );
}

#[tokio::test]
async fn a_session_started_through_a_trusted_proxy_marks_its_cookie_secure() {
    let mut manager = DefaultWebSessionManager::default();
    manager.set_forwarded_headers(policy());

    let mut request = request("10.0.0.5", &[("x-forwarded-proto", "https")]);
    let mut response = Response::new(Body::empty());

    manager
        .start(
            &DefaultSessionContext::default(),
            &mut request,
            &mut response,
        )
        .await
        .expect("the session starts");

    let cookie = response
        .header("set-cookie")
        .expect("the client is told the identifier of the session");

    assert!(
        cookie.to_ascii_lowercase().contains("secure"),
        "a cookie that is set over HTTPS from the proxy is marked Secure: {cookie}"
    );
}

#[tokio::test]
async fn a_session_started_without_a_proxy_is_not_marked_secure() {
    let manager = DefaultWebSessionManager::default();

    let mut request = request("10.0.0.5", &[("x-forwarded-proto", "https")]);
    let mut response = Response::new(Body::empty());

    manager
        .start(
            &DefaultSessionContext::default(),
            &mut request,
            &mut response,
        )
        .await
        .expect("the session starts");

    let cookie = response
        .header("set-cookie")
        .expect("the client is told the identifier of the session");

    assert!(
        !cookie.to_ascii_lowercase().contains("secure"),
        "a plain request is not trusted to be secure: {cookie}"
    );
}
