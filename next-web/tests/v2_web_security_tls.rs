//! The v2 security filter chain over the application's real HTTPS listener.

#![cfg(feature = "tls-rustls")]

use std::{
    collections::HashMap,
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use axum::{Router, routing::get};
use next_web::{
    Application, ConfigurableApplicationContext, NextWebApplication,
    core::{any::AnyValue, util::indexmap::IndexMap},
    macros::bind::singleton,
};
use next_web_security::{
    core::realm::{
        Realm,
        simple_account_realm::{SimpleAccount, SimpleAccountRealm},
    },
    web::{
        filter_proxy::FilterProxy, filter_proxy_configure::FilterProxyConfigure,
        mgt::default_web_security_manager::DefaultWebSecurityManager,
    },
};
use reqwest::{Client, StatusCode, redirect::Policy};
use tokio::net::TcpStream;

#[derive(Default)]
struct TlsSecurityApplication;

impl Application for TlsSecurityApplication {
    fn router(&self, _context: &mut dyn ConfigurableApplicationContext) -> Router {
        Router::new()
            .route(
                "/login.jsp",
                get(|| async { "login" }).post(|| async { "login" }),
            )
            .route("/home", get(|| async { "home" }))
            .route("/forbidden", get(|| async { "forbidden" }))
            .route("/admin/reports", get(|| async { "admin reports" }))
    }
}

#[singleton]
fn v2_tls_security_filter() -> Arc<dyn next_web_core::http::filter::HttpFilter> {
    let mut realm = SimpleAccountRealm::with_name("tlsTestRealm");
    realm.add_account(
        SimpleAccount::new("root")
            .with_password("secret")
            .with_role("admin"),
    );

    let realm: Arc<dyn Realm> = Arc::new(realm);
    let mut manager = DefaultWebSecurityManager::with_realms(vec![realm]);
    manager.set_session_cookie_secure(true);

    let mut chains = IndexMap::new();
    chains.insert("/login.jsp".to_string(), "authc".to_string());
    chains.insert("/logout".to_string(), "logout".to_string());
    chains.insert("/admin/**".to_string(), "roles[admin]".to_string());
    chains.insert("/**".to_string(), "anon".to_string());

    let mut configure = FilterProxyConfigure::default();
    configure.set_login_url("/login.jsp");
    configure.set_success_url("/home");
    configure.set_unauthorized_url("/forbidden");
    configure.set_filter_chain_definition_map(chains);

    Arc::new(FilterProxy::new(manager, configure))
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../next-web-security/tests/fixtures/tls")
        .join(name)
}

fn free_address() -> SocketAddr {
    let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .expect("a free loopback port is available");
    listener
        .local_addr()
        .expect("the bound address is readable")
}

fn start_application(address: SocketAddr) {
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("the application runtime is built");

        runtime.block_on(async move {
            let properties = HashMap::from([
                (
                    "next.server.address".to_string(),
                    AnyValue::from(address.ip().to_string()),
                ),
                (
                    "next.server.port".to_string(),
                    AnyValue::from(address.port().to_string()),
                ),
                (
                    "next.server.ssl.enabled".to_string(),
                    AnyValue::from("true"),
                ),
                (
                    "next.server.ssl.certificate".to_string(),
                    AnyValue::from(fixture("server-cert.pem").to_string_lossy().to_string()),
                ),
                (
                    "next.server.ssl.certificate_private_key".to_string(),
                    AnyValue::from(fixture("server-key.pem").to_string_lossy().to_string()),
                ),
            ]);

            let mut application = NextWebApplication::<TlsSecurityApplication>::default();
            application.set_default_properties(properties);
            application.set_add_command_line_properties(false);
            application.run().await;
        });
    });
}

async fn wait_until_serving(address: SocketAddr) {
    for _ in 0..250 {
        if TcpStream::connect(address).await.is_ok() {
            return;
        }

        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    panic!("the HTTPS application did not start at {address}");
}

fn browser() -> Client {
    let authority = std::fs::read(fixture("ca-cert.pem")).expect("the test CA is readable");
    let authority = reqwest::Certificate::from_pem(&authority).expect("the test CA is valid");

    Client::builder()
        .add_root_certificate(authority)
        .cookie_store(true)
        .redirect(Policy::none())
        .build()
        .expect("the HTTPS browser is built")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn v2_authentication_and_secure_session_work_over_https() {
    let address = free_address();
    start_application(address);
    wait_until_serving(address).await;

    let base = format!("https://{address}");
    let browser = browser();

    let response = browser
        .get(format!("{base}/admin/reports"))
        .send()
        .await
        .expect("the anonymous request is answered");
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(response.headers().get("location").unwrap(), "/forbidden");

    let response = browser
        .post(format!("{base}/login.jsp"))
        .form(&[("username", "root"), ("password", "secret")])
        .send()
        .await
        .expect("the login is answered over HTTPS");
    assert_eq!(response.status(), StatusCode::FOUND);
    let cookie = response
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find(|value| value.starts_with("JSESSIONID="))
        .expect("the login issues a session cookie");
    assert!(
        cookie.contains("Secure"),
        "the cookie is HTTPS-only: {cookie}"
    );
    assert_eq!(
        response
            .headers()
            .get("strict-transport-security")
            .and_then(|value| value.to_str().ok()),
        Some("max-age=31536000"),
        "the headers filter writes HSTS on a secure request"
    );

    let response = browser
        .get(format!("{base}/admin/reports"))
        .send()
        .await
        .expect("the authenticated request is answered");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.text().await.unwrap(), "admin reports");

    let response = browser
        .get(format!("{base}/logout"))
        .send()
        .await
        .expect("logout is answered over HTTPS");
    assert_eq!(response.status(), StatusCode::FOUND);

    let response = browser
        .get(format!("{base}/admin/reports"))
        .send()
        .await
        .expect("the logged-out request is answered");
    assert_eq!(response.status(), StatusCode::FOUND);
}
