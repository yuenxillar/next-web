//! The `csrf` filter, driven one request at a time.
//!
//! The filter mints a token into the session of the call, exposes it as a request
//! attribute for the handler that renders a form, and refuses a request that
//! changes state when the token it presents is not the token of the session.

#![cfg(all(feature = "v2", feature = "web"))]

use std::sync::Arc;

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
    response::Response,
};
use next_web_core::{
    any::AnyValue,
    async_trait,
    http::{
        HttpRequest, HttpRequestAttributes, HttpResponse, buffer_request_body,
        filter::{FilterError, HttpFilterChain},
    },
};
use next_web_security::{
    core::{
        session::{
            Session, SessionValue,
            mgt::{
                default_session_context::DefaultSessionContext,
                default_session_manager::DefaultSessionManager,
            },
        },
        util::web::WebUtils,
    },
    web::{
        filter::{
            access_control_filter::AccessControlFilterExt,
            csrf_filter::CsrfFilter,
            mgt::{
                default_filter::DefaultFilter,
                default_filter_chain_manager::DefaultFilterChainManager,
                filter_chain_manager::FilterChainManager,
                path_matching_filter_chain_resolver::PathMatchingFilterChainResolver,
            },
        },
        mgt::{
            default_web_security_manager::DefaultWebSecurityManager,
            web_security_manager::WebSecurityManager,
        },
        subject::{support::web_delegating_subject::WebDelegatingSubject, web_subject::WebSubject},
    },
};

/// Builds the session a subject of these tests carries.
async fn session() -> Arc<dyn Session> {
    DefaultSessionManager::default()
        .create_session(&DefaultSessionContext::default())
        .await
        .expect("the store creates the session")
}

/// Builds a subject that carries the session.
fn subject(session: Arc<dyn Session>) -> Arc<dyn WebSubject> {
    let manager: Arc<dyn WebSecurityManager> = Arc::new(DefaultWebSecurityManager::default());

    Arc::new(WebDelegatingSubject::new(
        None,
        false,
        Some(String::from("127.0.0.1")),
        Some(session),
        // The filter never asks for a session, so a subject that may not create one
        // is the right subject for these tests.
        false,
        manager,
    ))
}

/// Builds a request of the given method and path.
fn request(method: &str, uri: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .body(Body::empty())
        .expect("the request builds")
}

/// Binds the subject to the request, the way the filter proxy does.
fn bind(request: &mut Request<Body>, subject: Arc<dyn WebSubject>) {
    let mut attributes = HttpRequestAttributes::new();
    attributes.insert(
        WebUtils::SHARED_SUBJECT_KEY.to_string(),
        AnyValue::BoxedValue(Box::new(subject)),
    );
    request.extensions_mut().insert(attributes);
}

/// Returns the token the filter exposed on the request.
fn exposed_token(request: &Request<Body>) -> Option<String> {
    match request.get_attribute(CsrfFilter::TOKEN_ATTRIBUTE_NAME) {
        Some(AnyValue::String(token)) => Some(token.clone()),
        _ => None,
    }
}

/// Returns the token the session holds.
async fn stored_token(session: &Arc<dyn Session>) -> Option<String> {
    match session
        .get_attribute(CsrfFilter::SESSION_ATTRIBUTE_NAME)
        .await
    {
        Ok(Some(SessionValue::String(token))) => Some(token),
        _ => None,
    }
}

/// Runs the filter over a request and returns its answer.
async fn check(filter: &CsrfFilter, request: &mut Request<Body>) -> (bool, Response) {
    let mut response = Response::new(Body::empty());
    let allowed = filter.is_access_allowed(request, &mut response, None).await;

    (allowed, response)
}

#[tokio::test]
async fn a_request_that_reads_a_page_is_given_the_token_of_its_session() {
    let session = session().await;
    let filter = CsrfFilter::default();

    let mut request = request("GET", "/orders/new");
    bind(&mut request, subject(session.clone()));

    let (allowed, _) = check(&filter, &mut request).await;

    assert!(allowed, "reading a page changes no state");

    let exposed = exposed_token(&request).expect("the handler can read the token");
    assert_eq!(exposed.len(), CsrfFilter::DEFAULT_TOKEN_LENGTH * 2);
    assert_eq!(
        stored_token(&session).await.as_deref(),
        Some(exposed.as_str()),
        "the token of the request is the token of the session"
    );
}

#[tokio::test]
async fn the_token_of_a_session_does_not_change_between_requests() {
    let session = session().await;
    let filter = CsrfFilter::default();

    let mut first = request("GET", "/orders/new");
    bind(&mut first, subject(session.clone()));
    check(&filter, &mut first).await;

    let mut second = request("GET", "/orders/new");
    bind(&mut second, subject(session.clone()));
    check(&filter, &mut second).await;

    assert_eq!(
        exposed_token(&first),
        exposed_token(&second),
        "a second request reuses the token the session already holds"
    );
}

#[tokio::test]
async fn a_post_without_the_token_is_refused() {
    let session = session().await;
    let filter = CsrfFilter::default();

    let mut request = request("POST", "/orders");
    bind(&mut request, subject(session));

    let (allowed, mut response) = check(&filter, &mut request).await;

    assert!(!allowed, "a request that changes state needs the token");

    assert!(
        !filter
            .on_access_denied(&mut request, &mut response, None)
            .await
    );
    assert_eq!(response.status_code(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_post_with_the_token_in_a_header_is_allowed() {
    let session = session().await;
    let filter = CsrfFilter::default();

    let mut first = request("GET", "/orders/new");
    bind(&mut first, subject(session.clone()));
    check(&filter, &mut first).await;
    let token = exposed_token(&first).expect("the token is exposed");

    let mut second = request("POST", "/orders");
    second.headers_mut().insert(
        "x-csrf-token",
        token.parse().expect("the token is a header"),
    );
    bind(&mut second, subject(session));

    let (allowed, _) = check(&filter, &mut second).await;

    assert!(allowed, "the token of the session was presented");
}

#[tokio::test]
async fn a_post_with_the_token_in_a_form_is_allowed() {
    let session = session().await;
    let filter = CsrfFilter::default();

    let mut first = request("GET", "/orders/new");
    bind(&mut first, subject(session.clone()));
    check(&filter, &mut first).await;
    let token = exposed_token(&first).expect("the token is exposed");

    let mut second = request("POST", "/orders");
    second.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/x-www-form-urlencoded"),
    );
    buffer_request_body(&mut second, format!("quantity=2&_csrf={token}"));
    bind(&mut second, subject(session));

    let (allowed, _) = check(&filter, &mut second).await;

    assert!(
        allowed,
        "the field of the form carries the token of the session"
    );
}

#[tokio::test]
async fn a_token_of_another_session_is_refused() {
    let session = self::session().await;
    let other = self::session().await;
    let filter = CsrfFilter::default();

    // The other session mints its own token.
    let mut first = request("GET", "/orders/new");
    bind(&mut first, subject(other.clone()));
    check(&filter, &mut first).await;
    let foreign = exposed_token(&first).expect("the token is exposed");

    let mut second = request("POST", "/orders");
    second.headers_mut().insert(
        "x-csrf-token",
        foreign.parse().expect("the token is a header"),
    );
    bind(&mut second, subject(session));

    let (allowed, _) = check(&filter, &mut second).await;

    assert!(
        !allowed,
        "a token of another session is not the token of this one"
    );
}

#[tokio::test]
async fn a_request_without_a_session_is_let_through() {
    let manager: Arc<dyn WebSecurityManager> = Arc::new(DefaultWebSecurityManager::default());
    let anonymous: Arc<dyn WebSubject> = Arc::new(WebDelegatingSubject::new(
        None,
        false,
        Some(String::from("127.0.0.1")),
        None,
        false,
        manager,
    ));

    let filter = CsrfFilter::default();
    let mut request = request("POST", "/orders");
    bind(&mut request, anonymous);

    let (allowed, _) = check(&filter, &mut request).await;

    assert!(
        allowed,
        "a request without a session carries no credential another site could ride on"
    );
    assert_eq!(
        exposed_token(&request),
        None,
        "the filter never creates a session or a token on its own"
    );
}

/// The end of a chain in the tests: the application itself.
#[derive(Clone)]
struct Terminal;

#[async_trait]
impl HttpFilterChain for Terminal {
    async fn do_filter(
        &self,
        _request: &mut dyn HttpRequest,
        _response: &mut dyn HttpResponse,
    ) -> Result<(), FilterError> {
        Ok(())
    }
}

#[tokio::test]
async fn a_chain_that_names_csrf_refuses_a_post_and_serves_a_page() {
    let mut manager = DefaultFilterChainManager::default();
    let filter = DefaultFilter::from_str("csrf")
        .expect("`csrf` is a name of the port")
        .new_instance();
    manager.add_filter("csrf", filter, true);
    manager.create_chain("/**".to_string(), "csrf".to_string());

    let resolver = PathMatchingFilterChainResolver::new(manager);
    let terminal = Terminal;
    let session = self::session().await;

    // A request that changes state without the token of its session is refused by
    // the chain itself, not only by the filter of the chain.
    let mut post = request("POST", "/orders");
    bind(&mut post, subject(session.clone()));
    let mut response = Response::new(Body::empty());
    let chain = resolver
        .get_chain(&post, &response, &terminal)
        .expect("the path has a chain");
    chain
        .do_filter(&mut post, &mut response)
        .await
        .expect("the chain runs");

    assert_eq!(response.status_code(), StatusCode::FORBIDDEN);

    // The page that renders the form of that request is served, and carries the
    // token the form has to send back.
    let mut page = request("GET", "/orders/new");
    bind(&mut page, subject(session));
    let mut response = Response::new(Body::empty());
    let chain = resolver
        .get_chain(&page, &response, &terminal)
        .expect("the path has a chain");
    chain
        .do_filter(&mut page, &mut response)
        .await
        .expect("the chain runs");

    assert_eq!(response.status_code(), StatusCode::OK);
    assert!(
        exposed_token(&page).is_some(),
        "the filter exposed the token of the session on the request"
    );
}
