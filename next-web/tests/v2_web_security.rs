//! The `v2` security tree in a real Next Web application.
//!
//! The application is built the way a deployment builds it: `NextWebApplication`
//! refreshes the context, resolves the `Arc<dyn HttpFilter>` the application
//! contributes, installs the layer that runs it in front of the routes, and
//! serves the router on a real socket. The test drives that server with a real
//! HTTP client that keeps the cookies of the responses, the way a browser does.
//!
//! The flow is the one an application relies on in production: the login form,
//! the session cookie, the role of the account, the unauthorized page, the
//! logout, the challenge of the HTTP authentication, remember-me, the invalid
//! request filter, and several sessions served at once.

use std::{
    any::Any,
    collections::HashMap,
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use axum::{
    Router,
    http::StatusCode as AxumStatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use next_web::{
    Application, ConfigurableApplicationContext, NextWebApplication,
    core::{any::AnyValue, http::HttpRequest, util::indexmap::IndexMap},
};
use next_web_context::ApplicationContextExt;
use next_web_core::async_trait;
use next_web_security::{
    core::{
        authc::credential::bcrypt_credentials_matcher::BcryptCredentialsMatcher,
        authc::{
            authentication_info::AuthenticationInfo, authentication_token::AuthenticationToken,
            bearer_token::BearerToken, simple_authentication_info::SimpleAuthenticationInfo,
        },
        authz::authorization_error::AuthorizationError,
        realm::{
            Realm,
            simple_account_realm::{SimpleAccount, SimpleAccountRealm},
        },
        subject::{
            principal_collection::PrincipalCollection,
            simple_principal_collection::SimplePrincipalCollection,
        },
    },
    requires_permissions, requires_roles,
    web::{
        autoconfigure::V2WebSecurityAutoConfiguration,
        extract::CurrentSubject,
        filter::csrf_filter::CsrfFilter,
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
    fn router(&self, ctx: &mut dyn ConfigurableApplicationContext) -> Router {
        let configuration = security_configuration();
        configuration.register(ctx);
        assert!(
            ctx.get_singleton_option_with_name::<Arc<dyn WebSecurityManager>>(
                next_web_security::web::autoconfigure::V2_WEB_SECURITY_MANAGER_SINGLETON_NAME,
            )
            .is_some()
        );
        assert!(
            ctx.get_singleton_option_with_default_name::<V2WebSecurityAutoConfiguration>()
                .is_some()
        );

        async fn login_page(request: axum::extract::Request) -> String {
            request
                .get_attribute("nextLoginFailure")
                .and_then(AnyValue::as_str)
                .map(ToString::to_string)
                .unwrap_or_else(|| "login page".to_string())
        }

        Router::new()
            .route("/", get(|| async { "home" }))
            .route("/home", get(|| async { "home" }))
            .route("/public/hello", get(|| async { "public hello" }))
            .route("/login.jsp", get(login_page).post(login_page))
            .route("/logout", get(|| async { "logout page" }))
            .route("/forbidden", get(|| async { "forbidden" }))
            .route("/admin/reports", get(|| async { "admin reports" }))
            .route("/macro/admin", get(macro_admin))
            .route("/macro/invoices", get(macro_invoice))
            .route("/account", get(|| async { "account" }))
            .route("/known", get(|| async { "known user" }))
            .route("/api/data", get(|| async { "api data" }))
            .route("/api/bearer", get(|| async { "bearer api" }))
            .route(
                "/api/post-only",
                get(|| async { "post-only api" }).post(|| async { "post-only api" }),
            )
            .route(
                "/api/permissive",
                get(|| async { "permissive api" }).post(|| async { "permissive api" }),
            )
            .route("/api/no-session", get(|| async { "stateless api" }))
            .route("/closed", get(|| async { "must not be reached" }))
            .route("/private/report", get(|| async { "private report" }))
            .route("/csrf-form", get(csrf_form).post(csrf_form))
            .route(
                "/rest/document",
                get(|| async { "document read" })
                    .post(|| async { "document create" })
                    .put(|| async { "document update" }),
            )
    }
}

#[derive(Debug)]
struct ApiAuthorizationError(AuthorizationError);

impl From<AuthorizationError> for ApiAuthorizationError {
    fn from(error: AuthorizationError) -> Self {
        Self(error)
    }
}

impl IntoResponse for ApiAuthorizationError {
    fn into_response(self) -> Response {
        let status = match &self.0 {
            AuthorizationError::Unauthorized(_) => AxumStatusCode::UNAUTHORIZED,
            AuthorizationError::Forbidden(_) => AxumStatusCode::FORBIDDEN,
            AuthorizationError::Session(_) => AxumStatusCode::INTERNAL_SERVER_ERROR,
        };
        (status, self.0.to_string()).into_response()
    }
}

/// Returns the CSRF token the filter minted for the session of the call.
async fn csrf_form(request: axum::extract::Request) -> String {
    request
        .get_attribute(CsrfFilter::TOKEN_ATTRIBUTE_NAME)
        .and_then(AnyValue::as_str)
        .map(ToString::to_string)
        .unwrap_or_default()
}

#[requires_roles("admin")]
async fn macro_admin(
    CurrentSubject(subject): CurrentSubject,
) -> Result<&'static str, ApiAuthorizationError> {
    Ok("macro admin allowed")
}

#[requires_permissions("invoice:read")]
async fn macro_invoice(
    CurrentSubject(subject): CurrentSubject,
) -> Result<&'static str, ApiAuthorizationError> {
    Ok("macro invoice allowed")
}

/// Builds the v2 components that the application auto-configuration registers
/// into its context before Next Web installs the filter layer.
fn security_configuration() -> V2WebSecurityAutoConfiguration {
    let mut realm = SimpleAccountRealm::with_name("iniRealm");
    realm.set_credentials_matcher(Arc::new(BcryptCredentialsMatcher));
    let root_hash = bcrypt::hash("secret", 4).expect("the test password is hashed");
    let guest_hash = bcrypt::hash("guest", 4).expect("the test password is hashed");
    realm.add_account(
        SimpleAccount::new("root")
            .with_password(root_hash)
            .with_role("admin")
            .with_permission("invoice:read")
            .with_permission("document:read")
            .with_permission("document:create"),
    );
    realm.add_account(SimpleAccount::new("guest").with_password(guest_hash));

    let mut chains = IndexMap::new();
    chains.insert("/login.jsp".to_string(), "authc".to_string());
    chains.insert("/logout".to_string(), "logout".to_string());
    chains.insert("/account/**".to_string(), "authc".to_string());
    chains.insert("/admin/**".to_string(), "roles[admin]".to_string());
    chains.insert(
        "/private/**".to_string(),
        "perms[document:read]".to_string(),
    );
    chains.insert("/known".to_string(), "user".to_string());
    chains.insert("/closed".to_string(), "noAccess".to_string());
    chains.insert("/rest/**".to_string(), "rest[document]".to_string());
    chains.insert("/api/bearer".to_string(), "authcBearer".to_string());
    chains.insert(
        "/api/no-session".to_string(),
        "noSessionCreation, authcBasic".to_string(),
    );
    chains.insert("/api/post-only".to_string(), "authcBasic[POST]".to_string());
    chains.insert(
        "/api/permissive".to_string(),
        "authcBasic[permissive]".to_string(),
    );
    chains.insert("/api/**".to_string(), "authcBasic".to_string());
    chains.insert("/csrf-form".to_string(), "csrf".to_string());
    chains.insert("/**".to_string(), "anon".to_string());

    let mut configure = FilterProxyConfigure::default();
    configure.set_login_url("/login.jsp");
    configure.set_success_url("/home");
    configure.set_unauthorized_url("/forbidden");
    configure.set_filter_chain_definition_map(chains);

    let account_realm: Arc<dyn Realm> = Arc::new(realm);
    let bearer_realm: Arc<dyn Realm> = Arc::new(TestBearerRealm);
    let manager: Arc<dyn WebSecurityManager> =
        Arc::new(DefaultWebSecurityManager::with_realms(vec![
            account_realm,
            bearer_realm,
        ]));
    V2WebSecurityAutoConfiguration::with_shared_manager(manager, configure)
}

/// The test application accepts one bearer token through its own Realm.
#[derive(Clone)]
struct TestBearerRealm;

#[async_trait]
impl Realm for TestBearerRealm {
    fn name(&self) -> &str {
        "testBearerRealm"
    }

    fn supports(&self, token: &dyn AuthenticationToken) -> bool {
        (token as &dyn Any).is::<BearerToken>()
    }

    async fn authentication_info(
        &self,
        token: &dyn AuthenticationToken,
    ) -> Option<Box<dyn AuthenticationInfo>> {
        let token = (token as &dyn Any).downcast_ref::<BearerToken>()?;
        if token.get_token() != "valid-api-token" {
            return None;
        }

        let principals: Arc<dyn PrincipalCollection> =
            Arc::new(SimplePrincipalCollection::from_primary(
                AnyValue::String("service-account".to_string()),
                self.name(),
            ));

        Some(Box::new(SimpleAuthenticationInfo::new(principals, None)))
    }
}

/// Returns an address on the loopback interface that is free right now.
fn free_address() -> SocketAddr {
    let listener =
        std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a free port is bound");
    listener.local_addr().expect("the address of the socket")
}

/// Returns a client of the server that keeps its cookies, like a browser.
fn new_browser() -> Client {
    Client::builder()
        .cookie_store(true)
        .redirect(Policy::none())
        .build()
        .expect("the client is built")
}

/// Starts the application of the test on its own runtime, the way a deployment
/// starts it.
///
/// The application is built inside the thread because it is not `Send` 閳?it
/// carries a banner and the initializers of the framework 閳?and the thread owns
/// the runtime the application runs on. The server ends with the test process.
/// The caller waits for the server with [`wait_until_serving`].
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

/// Returns the value of the `Location` header of a response.
fn location(response: &reqwest::Response) -> Option<&str> {
    response
        .headers()
        .get("location")
        .and_then(|value| value.to_str().ok())
}

/// Returns the `Set-Cookie` header of the session of a response.
///
/// A login that rotates the session writes the deletion of the old cookie and
/// the new cookie into the same response, so the last live cookie is the one of
/// the session the client keeps.
fn session_cookie(response: &reqwest::Response) -> Option<String> {
    response
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .filter(|value| {
            value.starts_with("JSESSIONID=") && !value.starts_with("JSESSIONID=deleteMe")
        })
        .last()
        .map(str::to_string)
}

/// Returns the `rememberMe` cookie of a response, when the login asked to be
/// remembered.
fn remember_cookie(response: &reqwest::Response) -> Option<String> {
    response
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find(|value| value.starts_with("rememberMe=") && !value.starts_with("rememberMe=deleteMe"))
        .map(str::to_string)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_whole_security_flow_runs_on_a_real_server() {
    let address = free_address();
    start_application(address);
    wait_until_serving(address).await;

    let base = format!("http://{address}");
    let browser = new_browser();

    // An anonymous visitor reads the public path.
    let response = browser
        .get(format!("{base}/public/hello"))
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
        "the headers filter is a global filter of the default configuration"
    );
    assert_eq!(
        response
            .headers()
            .get("x-frame-options")
            .and_then(|value| value.to_str().ok()),
        Some("DENY")
    );
    assert_eq!(
        response
            .headers()
            .get("strict-transport-security")
            .and_then(|value| value.to_str().ok()),
        None,
        "HSTS is not written for a plain HTTP request"
    );
    assert_eq!(
        response.text().await.expect("the body is read"),
        "public hello"
    );

    // The global filter of the application refuses a request that cannot be
    // served safely, before the chain of the path answers it.
    let response = browser
        .get(format!("{base}/admin;x"))
        .send()
        .await
        .expect("the invalid request is answered");
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);

    // The administrative area is refused to the same visitor: the roles filter
    // answers with the unauthorized page of the application, and the routes are
    // not reached.
    let response = browser
        .get(format!("{base}/admin/reports"))
        .send()
        .await
        .expect("the administrative path is answered");
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(location(&response), Some("/forbidden"));

    // The login page itself is served to an anonymous visitor.
    let response = browser
        .get(format!("{base}/login.jsp"))
        .send()
        .await
        .expect("the login page is answered");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.text().await.expect("the body is read"),
        "login page"
    );

    // The form login: the layer buffers the form body, the filter builds the
    // token from it, authenticates it, opens the session and returns the
    // `Set-Cookie` of it, and the chain does not continue to the routes.
    let response = browser
        .post(format!("{base}/login.jsp"))
        .form(&[("username", "root"), ("password", "secret")])
        .send()
        .await
        .expect("the login is answered");
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(location(&response), Some("/home"));
    let cookie = session_cookie(&response).expect("the login writes the session cookie");
    assert!(
        cookie.contains("Path=/"),
        "the session cookie belongs to every path: {cookie}"
    );

    // The next request presents the session, and the roles filter reads the
    // account of the login and lets it through.
    let response = browser
        .get(format!("{base}/admin/reports"))
        .send()
        .await
        .expect("the administrative path is answered");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.text().await.expect("the body is read"),
        "admin reports"
    );

    // The `csrf` filter is opt-in: the chain of the form mints a token into the
    // session and refuses a state-changing request that does not present it.
    let response = browser
        .get(format!("{base}/csrf-form"))
        .send()
        .await
        .expect("the CSRF form is answered");
    assert_eq!(response.status(), StatusCode::OK);
    let csrf_token = response.text().await.expect("the token is rendered");
    assert!(!csrf_token.is_empty(), "the page carries the token");

    let response = browser
        .post(format!("{base}/csrf-form"))
        .send()
        .await
        .expect("the request without a token is answered");
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    let response = browser
        .post(format!("{base}/csrf-form"))
        .header("x-csrf-token", &csrf_token)
        .send()
        .await
        .expect("the request with the token is answered");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.text().await.expect("the body is read"), csrf_token);

    // The context auto-configuration also exposes the subject to Axum's
    // extractor, and the v2 route attributes authorize before the route body.
    let response = browser
        .get(format!("{base}/macro/admin"))
        .send()
        .await
        .expect("the macro-protected route is answered");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.text().await.expect("the body is read"),
        "macro admin allowed"
    );

    let response = browser
        .get(format!("{base}/macro/invoices"))
        .send()
        .await
        .expect("the macro-protected route is answered");
    assert_eq!(response.status(), StatusCode::OK);

    // The REST filter translates the method into the permission action:
    // root has read/create but not update.
    let response = browser
        .get(format!("{base}/rest/document"))
        .send()
        .await
        .expect("the REST read request is answered");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.text().await.expect("the body is read"),
        "document read"
    );

    let response = browser
        .post(format!("{base}/rest/document"))
        .send()
        .await
        .expect("the REST create request is answered");
    assert_eq!(response.status(), StatusCode::OK);

    let response = browser
        .put(format!("{base}/rest/document"))
        .send()
        .await
        .expect("the denied REST update request is answered");
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(location(&response), Some("/forbidden"));

    let response = browser
        .get(format!("{base}/private/report"))
        .send()
        .await
        .expect("the private report is answered");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.text().await.expect("the body is read"),
        "private report"
    );

    // The same proxy serves a burst of requests of different clients at once.
    let mut requests = Vec::new();
    for _ in 0..64 {
        let client = browser.clone();
        let url = format!("{base}/admin/reports");
        requests.push(tokio::spawn(async move {
            client
                .get(url)
                .send()
                .await
                .map(|response| response.status())
        }));
    }
    for request in requests {
        assert_eq!(
            request
                .await
                .expect("the request is answered")
                .expect("the connection holds"),
            StatusCode::OK
        );
    }

    // The logout filter ends the session of the account and sends the client
    // home; the same client is anonymous again afterwards.
    let response = browser
        .get(format!("{base}/logout"))
        .send()
        .await
        .expect("the logout is answered");
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(location(&response), Some("/"));

    let response = browser
        .get(format!("{base}/admin/reports"))
        .send()
        .await
        .expect("the administrative path is answered");
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(location(&response), Some("/forbidden"));

    // A logged in account without the role is still refused: `guest` is
    // authenticated, and the chain of `/admin/**` requires `admin`.
    let guest = new_browser();
    let response = guest
        .post(format!("{base}/login.jsp"))
        .form(&[("username", "guest"), ("password", "guest")])
        .send()
        .await
        .expect("the login is answered");
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(location(&response), Some("/home"));

    let response = guest
        .get(format!("{base}/macro/admin"))
        .send()
        .await
        .expect("the macro-protected route is answered");
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    let response = guest
        .get(format!("{base}/macro/invoices"))
        .send()
        .await
        .expect("the macro-protected route is answered");
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    let response = guest
        .get(format!("{base}/admin/reports"))
        .send()
        .await
        .expect("the administrative path is answered");
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(location(&response), Some("/forbidden"));

    let response = guest
        .get(format!("{base}/private/report"))
        .send()
        .await
        .expect("the private report is answered");
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(location(&response), Some("/forbidden"));

    // Two sessions at once: the application serves two accounts concurrently,
    // and every request is allowed by the session it presents.
    let other_root = new_browser();
    let response = other_root
        .post(format!("{base}/login.jsp"))
        .form(&[("username", "root"), ("password", "secret")])
        .send()
        .await
        .expect("the login is answered");
    assert_eq!(response.status(), StatusCode::FOUND);

    // Concurrent requests with different session principals keep the subject
    // local to the request that the Axum extractor is serving.
    let mut macro_requests = Vec::new();
    for (client, expected) in [
        (other_root.clone(), StatusCode::OK),
        (guest.clone(), StatusCode::FORBIDDEN),
    ] {
        for _ in 0..8 {
            let client = client.clone();
            let url = format!("{base}/macro/admin");
            macro_requests.push((
                tokio::spawn(async move {
                    client
                        .get(url)
                        .send()
                        .await
                        .map(|response| response.status())
                }),
                expected,
            ));
        }
    }
    for (request, expected) in macro_requests {
        assert_eq!(
            request
                .await
                .expect("the request task completes")
                .expect("the connection holds"),
            expected
        );
    }

    let mut admin_requests = Vec::new();
    let mut guest_requests = Vec::new();
    for _ in 0..8 {
        let client = other_root.clone();
        let url = format!("{base}/admin/reports");
        admin_requests.push(tokio::spawn(async move {
            client
                .get(url)
                .send()
                .await
                .map(|response| response.status())
        }));

        let client = guest.clone();
        let url = format!("{base}/admin/reports");
        guest_requests.push(tokio::spawn(async move {
            client
                .get(url)
                .send()
                .await
                .map(|response| response.status())
        }));
    }

    for request in admin_requests {
        assert_eq!(
            request
                .await
                .expect("the request is answered")
                .expect("the connection holds"),
            StatusCode::OK
        );
    }

    for request in guest_requests {
        assert_eq!(
            request
                .await
                .expect("the request is answered")
                .expect("the connection holds"),
            StatusCode::FOUND
        );
    }

    // A wrong password answers the login page again, and the client stays
    // anonymous.
    let stranger = new_browser();
    let response = stranger
        .post(format!("{base}/login.jsp"))
        .form(&[("username", "root"), ("password", "wrong")])
        .send()
        .await
        .expect("the login is answered");
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        session_cookie(&response).is_none(),
        "a refused login opens no session"
    );
    assert_eq!(
        response.text().await.expect("the body is read"),
        std::any::type_name::<
            next_web_security::core::authc::authentication_error::AuthenticationError,
        >()
    );

    let response = stranger
        .get(format!("{base}/admin/reports"))
        .send()
        .await
        .expect("the administrative path is answered");
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(location(&response), Some("/forbidden"));

    // The HTTP basic chain challenges an anonymous request and accepts the
    // credentials of the account.
    let response = browser
        .get(format!("{base}/api/data"))
        .send()
        .await
        .expect("the API is answered");
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert!(
        response.headers().get("www-authenticate").is_some(),
        "the challenge names the scheme of the filter"
    );

    // A malformed Basic value is treated as failed credentials and still gets
    // the normal challenge. It must never panic while constructing a token.
    let response = browser
        .get(format!("{base}/api/data"))
        .header("authorization", "Basic !!!")
        .send()
        .await
        .expect("the malformed credentials are refused");
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert!(response.headers().get("www-authenticate").is_some());

    let response = browser
        .get(format!("{base}/api/data"))
        .basic_auth("root", Some("wrong"))
        .send()
        .await
        .expect("the wrong credentials are refused");
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert!(response.headers().get("www-authenticate").is_some());

    let response = browser
        .get(format!("{base}/api/data"))
        .basic_auth("root", Some("secret"))
        .send()
        .await
        .expect("the API is answered");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.text().await.expect("the body is read"), "api data");

    // A bearer-only client is authenticated by the application's custom realm.
    let bearer_client = new_browser();
    let response = bearer_client
        .get(format!("{base}/api/bearer"))
        .header("authorization", "Bearer invalid-api-token")
        .send()
        .await
        .expect("the invalid bearer token is refused");
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let response = bearer_client
        .get(format!("{base}/api/bearer"))
        .header("authorization", "Bearer valid-api-token")
        .send()
        .await
        .expect("the valid bearer token is accepted");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.text().await.expect("the body is read"),
        "bearer api"
    );

    // An identifier the server does not know is an anonymous request, not a
    // server error.
    let unknown = Client::builder()
        .redirect(Policy::none())
        .build()
        .expect("the client is built");
    let response = unknown
        .get(format!("{base}/admin"))
        .header("cookie", "JSESSIONID=unknown-session-id")
        .send()
        .await
        .expect("the unknown session is answered");
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(location(&response), Some("/forbidden"));

    // A malformed form body is a failed login, not a server error.
    let response = browser
        .post(format!("{base}/login.jsp"))
        .header("content-type", "application/x-www-form-urlencoded")
        .body("username=%ZZ&password=x")
        .send()
        .await
        .expect("the malformed login is answered");
    assert!(
        response.status().is_success() || response.status() == StatusCode::FOUND,
        "the malformed form gets a regular answer, not a failure: {}",
        response.status()
    );

    // Shiro's method-qualified Basic filter protects only the declared method.
    let method_client = new_browser();
    let response = method_client
        .get(format!("{base}/api/post-only"))
        .send()
        .await
        .expect("the unprotected GET is answered");
    assert_eq!(response.status(), StatusCode::OK);

    let response = method_client
        .post(format!("{base}/api/post-only"))
        .send()
        .await
        .expect("the protected POST is challenged");
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert!(response.headers().get("www-authenticate").is_some());

    let response = method_client
        .post(format!("{base}/api/post-only"))
        .basic_auth("root", Some("secret"))
        .send()
        .await
        .expect("valid POST credentials are accepted");
    assert_eq!(response.status(), StatusCode::OK);

    // `permissive` serves requests without credentials, while a supplied but
    // invalid credential still triggers the Basic challenge.
    let permissive_client = new_browser();
    let response = permissive_client
        .get(format!("{base}/api/permissive"))
        .send()
        .await
        .expect("the anonymous permissive request is answered");
    assert_eq!(response.status(), StatusCode::OK);

    let response = permissive_client
        .get(format!("{base}/api/permissive"))
        .basic_auth("root", Some("wrong"))
        .send()
        .await
        .expect("invalid credentials on a permissive chain are refused");
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert!(response.headers().get("www-authenticate").is_some());

    let response = permissive_client
        .get(format!("{base}/api/permissive"))
        .basic_auth("root", Some("secret"))
        .send()
        .await
        .expect("valid credentials on a permissive chain are accepted");
    assert_eq!(response.status(), StatusCode::OK);

    // A Basic login of an ordinary chain opens the session of the account, which
    // is what `noSessionCreation` has to prevent: the client is fresh, so the
    // session it is told about is the one the login of this request started.
    let fresh = new_browser();
    let response = fresh
        .get(format!("{base}/api/data"))
        .basic_auth("root", Some("secret"))
        .send()
        .await
        .expect("the API is answered for a fresh client");
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        session_cookie(&response).is_some(),
        "the Basic login of an ordinary chain opens a session"
    );

    // A noSessionCreation chain still authenticates Basic credentials and
    // serves the request, and the login of it opens no session at all: the
    // client is fresh here too, so a cookie would be the one of this request.
    let stateless = new_browser();
    let response = stateless
        .get(format!("{base}/api/no-session"))
        .basic_auth("root", Some("secret"))
        .send()
        .await
        .expect("the stateless API request is answered");
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        session_cookie(&response).is_none(),
        "a noSessionCreation chain opens no session on login"
    );
    assert_eq!(
        response.text().await.expect("the body is read"),
        "stateless api"
    );

    // A login that asks to be remembered leaves an identity cookie. A client
    // that presents only that cookie is remembered: the roles filter reads the
    // account from it, while the `authc` chain still asks for a login, because
    // a remembered subject is not an authenticated one.
    let remembered_browser = new_browser();
    let response = remembered_browser
        .post(format!("{base}/login.jsp"))
        .form(&[
            ("username", "root"),
            ("password", "secret"),
            ("rememberMe", "true"),
        ])
        .send()
        .await
        .expect("the login is answered");
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(location(&response), Some("/home"));
    let remember = remember_cookie(&response).expect("the login remembers the identity");
    let remember_pair = remember
        .split(';')
        .next()
        .expect("the cookie carries a value");

    let remembered = Client::builder()
        .redirect(Policy::none())
        .build()
        .expect("the client is built");

    let response = remembered
        .get(format!("{base}/admin/reports"))
        .header("cookie", remember_pair)
        .send()
        .await
        .expect("the administrative path is answered");
    assert_eq!(
        response.status(),
        StatusCode::OK,
        "the remembered identity holds the role of the account"
    );
    let remembered_cookie =
        session_cookie(&response).expect("the remembered identity opens a session");
    let remembered_id = remembered_cookie
        .strip_prefix("JSESSIONID=")
        .and_then(|value| value.split(';').next())
        .expect("the remembered session cookie carries an identifier")
        .to_string();

    // A client that presents the remembered session logs in with it. The login
    // must replace the identifier: the remembered session is a valid session an
    // attacker could have fixed.
    let fixation = Client::builder()
        .redirect(Policy::none())
        .build()
        .expect("the client is built");
    let response = fixation
        .post(format!("{base}/login.jsp"))
        .header("cookie", format!("JSESSIONID={remembered_id}"))
        .form(&[("username", "root"), ("password", "secret")])
        .send()
        .await
        .expect("the login is answered");
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(location(&response), Some("/home"));
    let new_cookie = session_cookie(&response).expect("the login rotates the session");
    let new_id = new_cookie
        .strip_prefix("JSESSIONID=")
        .and_then(|value| value.split(';').next())
        .expect("the session cookie carries an identifier");
    assert_ne!(
        new_id, remembered_id,
        "the login replaces the identifier of the session the client brought"
    );

    // The identifier the client brought is no longer a session.
    let response = fixation
        .get(format!("{base}/admin/reports"))
        .header("cookie", format!("JSESSIONID={remembered_id}"))
        .send()
        .await
        .expect("the stale session is answered");
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(location(&response), Some("/forbidden"));

    let response = remembered
        .get(format!("{base}/known"))
        .header("cookie", remember_pair)
        .send()
        .await
        .expect("the user filter answers for a remembered identity");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.text().await.expect("the body is read"),
        "known user"
    );

    let response = new_browser()
        .get(format!("{base}/known"))
        .send()
        .await
        .expect("the user filter answers for an anonymous identity");
    assert_eq!(response.status(), StatusCode::FOUND);
    assert_eq!(location(&response), Some("/login.jsp"));

    let response = remembered
        .get(format!("{base}/account"))
        .header("cookie", remember_pair)
        .send()
        .await
        .expect("the account path is answered");
    assert_eq!(
        response.status(),
        StatusCode::FOUND,
        "a remembered subject still has to log in on the `authc` chain"
    );
    assert_eq!(location(&response), Some("/login.jsp"));

    let response = new_browser()
        .get(format!("{base}/closed"))
        .send()
        .await
        .expect("the noAccess request is sent");
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        response.text().await.expect("the response body is read"),
        ""
    );
}
