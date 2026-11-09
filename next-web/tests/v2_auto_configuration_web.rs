//! The `v2` security auto-configuration in a real Next Web application.
//!
//! The application declares its security configuration as a singleton and never
//! calls `register`: the auto-configuration of `next-web-security` installs the
//! filter proxy while the framework refreshes the context, and the real server
//! this test starts runs it in front of the routes.

use std::{
    collections::HashMap,
    net::{Ipv4Addr, SocketAddr},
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
    core::realm::simple_account_realm::{SimpleAccount, SimpleAccountRealm},
    web::{
        autoconfigure::V2WebSecurityAutoConfiguration,
        filter_proxy_configure::FilterProxyConfigure,
        mgt::{
            default_web_security_manager::DefaultWebSecurityManager,
            web_security_manager::WebSecurityManager,
        },
    },
};
use reqwest::{Client, StatusCode, redirect::Policy};
use tokio::net::TcpStream;

/// The application of the test: the routes behind the security filter.
#[derive(Default)]
struct TestApplication;

impl Application for TestApplication {
    fn router(&self, _context: &mut dyn ConfigurableApplicationContext) -> Router {
        Router::new()
            .route("/", get(|| async { "home" }))
            .route("/home", get(|| async { "home" }))
            .route("/public", get(|| async { "public" }))
            .route("/forbidden", get(|| async { "forbidden" }))
            .route("/login.jsp", get(|| async { "login" }))
            .route("/admin", get(|| async { "admin" }))
    }
}

/// The security configuration the application declares. The auto-configuration
/// of the tree finds it and installs the proxy; there is no `register` call.
#[singleton]
fn security_configuration() -> V2WebSecurityAutoConfiguration {
    let mut realm = SimpleAccountRealm::with_name("autoConfigurationRealm");
    realm.add_account(
        SimpleAccount::new("root")
            .with_password("secret")
            .with_role("admin"),
    );

    let mut chains = IndexMap::new();
    chains.insert("/login.jsp".to_string(), "authc".to_string());
    chains.insert("/admin".to_string(), "roles[admin]".to_string());
    chains.insert("/**".to_string(), "anon".to_string());

    let mut configure = FilterProxyConfigure::default();
    configure.set_login_url("/login.jsp");
    configure.set_success_url("/home");
    configure.set_unauthorized_url("/forbidden");
    configure.set_filter_chain_definition_map(chains);

    V2WebSecurityAutoConfiguration::with_shared_manager(
        Arc::new(DefaultWebSecurityManager::from(realm)) as Arc<dyn WebSecurityManager>,
        configure,
    )
}

/// Returns an address on the loopback interface that is free right now.
fn free_address() -> SocketAddr {
    let listener =
        std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a free port is bound");
    listener.local_addr().expect("the address of the socket")
}

/// Starts the application of the test on its own runtime, the way a deployment
/// starts it. The server ends with the test process.
fn start_application(address: SocketAddr) {
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("the runtime of the application is built");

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
            ]);

            let mut application = NextWebApplication::<TestApplication>::default();
            application.set_default_properties(properties);
            application.set_add_command_line_properties(false);

            application.run().await;
        });
    });
}

/// Waits until the application of the address answers, or gives up.
async fn wait_until_serving(address: SocketAddr) {
    for _ in 0..250 {
        if TcpStream::connect(address).await.is_ok() {
            return;
        }

        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    panic!("the application never served {address}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_declared_configuration_protects_a_real_server() {
    let address = free_address();
    start_application(address);
    wait_until_serving(address).await;

    let base = format!("http://{address}");
    let client = Client::builder()
        .redirect(Policy::none())
        .build()
        .expect("the client is built");

    let response = client
        .get(format!("{base}/public"))
        .send()
        .await
        .expect("the public path is answered");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get("x-content-type-options")
            .and_then(|value| value.to_str().ok()),
        Some("nosniff"),
        "the default configuration installs the headers filter"
    );

    // The filter proxy is installed by the auto-configuration, not by a call of
    // the application, so the administrative path is refused.
    let response = client
        .get(format!("{base}/admin"))
        .send()
        .await
        .expect("the administrative path is answered");
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(
        response
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok()),
        Some("/forbidden")
    );
}
