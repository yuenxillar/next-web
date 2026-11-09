//! The URL a refused request leaves behind, and the login that returns to it.
//!
//! A client that asks for a page it may not see is sent to the login page, and
//! the URL it asked for is kept so the login can send it back. Only a `GET` is
//! kept, and only a path of the application is followed: a value that names
//! another host would turn the login into an open redirect.

#![cfg(all(feature = "v2", feature = "web"))]

use axum::{body::Body, http::Request, response::Response};
use next_web_core::{
    any::AnyValue,
    http::{HttpRequest, HttpResponse, StatusCode},
};
use next_web_security::{
    core::{subject::support::default_subject_context::DefaultSubjectContext, util::web::WebUtils},
    web::filter::access_control_filter::AccessControlFilter,
};

/// Builds a prepared request of the given method and URI.
fn request(method: &str, uri: &str) -> Request<Body> {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .body(Body::empty())
        .expect("the request builds");
    request.ready();

    request
}

/// Returns the URL the session remembers, if any.
fn remembered(request: &Request<Body>) -> Option<String> {
    request
        .session()
        .and_then(|session| session.attribute(WebUtils::SAVED_REQUEST_KEY))
        .and_then(AnyValue::as_str)
        .map(str::to_string)
}

/// Returns the `Location` of the response, if it has one.
fn location(response: &Response) -> Option<String> {
    response.header("location").map(str::to_string)
}

#[test]
fn a_refused_get_remembers_the_url_it_asked_for() {
    let mut request = request("GET", "/orders?page=2");

    WebUtils::save_request(&mut request);

    assert_eq!(
        remembered(&request).as_deref(),
        Some("/orders?page=2"),
        "the path and the query are what the client gets back"
    );
}

#[test]
fn a_post_is_not_remembered() {
    let mut request = request("POST", "/orders");

    WebUtils::save_request(&mut request);

    assert_eq!(
        remembered(&request),
        None,
        "a request that changes state is not replayed after the login"
    );
}

#[test]
fn the_root_of_the_application_is_not_remembered() {
    let mut request = request("GET", "/");

    WebUtils::save_request(&mut request);

    assert_eq!(
        remembered(&request),
        None,
        "the root is where a client lands anyway"
    );
}

#[test]
fn the_login_sends_the_client_back_and_forgets_the_url() {
    // A login is a POST, so the URL was recorded by the page that was refused
    // before it: the store is written here, the way that page left it.
    let mut request = request("POST", "/login");
    request
        .session_mut(true)
        .expect("the session exists")
        .set_attribute(
            WebUtils::SAVED_REQUEST_KEY,
            AnyValue::String("/orders?page=2".to_string()),
        );

    let mut response = Response::new(Body::empty());
    WebUtils::redirect_to_saved_request(&mut request, &mut response, "/home");

    assert_eq!(response.status_code(), StatusCode::FOUND);
    assert_eq!(location(&response).as_deref(), Some("/orders?page=2"));
    assert_eq!(
        remembered(&request),
        None,
        "the URL is forgotten once it is used"
    );

    // A second login of the same client has nothing to return to.
    let mut response = Response::new(Body::empty());
    WebUtils::redirect_to_saved_request(&mut request, &mut response, "/home");

    assert_eq!(location(&response).as_deref(), Some("/home"));
}

#[test]
fn a_login_without_a_saved_request_lands_on_the_success_url() {
    let mut request = request("POST", "/login");

    let mut response = Response::new(Body::empty());
    WebUtils::redirect_to_saved_request(&mut request, &mut response, "/home");

    assert_eq!(response.status_code(), StatusCode::FOUND);
    assert_eq!(location(&response).as_deref(), Some("/home"));
}

#[test]
fn a_url_that_names_another_host_is_dropped_when_it_is_read() {
    // A form login is a POST, so the fallback is what a dropped value leaves.
    let mut request = request("POST", "/login");
    request
        .session_mut(true)
        .expect("the session is created")
        .set_attribute(
            WebUtils::SAVED_REQUEST_KEY,
            AnyValue::String("//evil.example/account".to_string()),
        );

    let mut response = Response::new(Body::empty());
    WebUtils::redirect_to_saved_request(&mut request, &mut response, "/home");

    assert_eq!(
        location(&response).as_deref(),
        Some("/home"),
        "the login never sends the client to a host of the value's choosing"
    );
}

#[test]
fn a_url_with_a_control_character_is_dropped_when_it_is_read() {
    let mut request = request("POST", "/login");
    request
        .session_mut(true)
        .expect("the session is created")
        .set_attribute(
            WebUtils::SAVED_REQUEST_KEY,
            AnyValue::String("/orders\r\nSet-Cookie: session=stolen".to_string()),
        );

    assert!(
        WebUtils::take_saved_request(&mut request).is_none(),
        "a value that would split the header of the redirect is refused"
    );
}

#[test]
fn the_url_of_a_request_is_its_path_and_its_query() {
    let mut plain = request("GET", "/orders");
    assert_eq!(WebUtils::get_request_url(&mut plain), "/orders");

    let mut with_query = request("GET", "/orders?page=2&size=10");
    assert_eq!(
        WebUtils::get_request_url(&mut with_query),
        "/orders?page=2&size=10"
    );
}

#[test]
fn a_chain_that_forbids_sessions_stores_nothing() {
    let mut request = request("GET", "/orders");
    request.set_attribute(
        DefaultSubjectContext::SESSION_CREATION_ENABLED,
        AnyValue::Boolean(false),
    );

    WebUtils::save_request(&mut request);

    assert_eq!(remembered(&request), None);
    assert!(
        request.session().is_none(),
        "noSessionCreation leaves no NEXT_SESSION cookie to send back"
    );
}

#[test]
fn a_url_that_a_browser_reads_as_another_host_is_dropped_when_it_is_read() {
    let mut request = request("POST", "/login");
    request
        .session_mut(true)
        .expect("the session is created")
        .set_attribute(
            WebUtils::SAVED_REQUEST_KEY,
            AnyValue::String("/\\evil.example/account".to_string()),
        );

    let mut response = Response::new(Body::empty());
    WebUtils::redirect_to_saved_request(&mut request, &mut response, "/home");

    assert_eq!(location(&response).as_deref(), Some("/home"));
}

#[test]
fn a_refused_page_is_remembered_and_the_login_page_is_not() {
    let filter = AccessControlFilter::default();

    let mut page = request("GET", "/orders?page=2");
    let mut response = Response::new(Body::empty());
    filter.save_request_and_redirect_to_login(&mut page, &mut response);

    assert_eq!(location(&response).as_deref(), Some("/login.jsp"));
    assert_eq!(remembered(&page).as_deref(), Some("/orders?page=2"));

    // A second refusal on the login page itself must not overwrite the URL with
    // the address of the login page: the client would be sent back to it.
    let mut login_page = request("GET", "/login.jsp");
    let mut response = Response::new(Body::empty());
    filter.save_request_and_redirect_to_login(&mut login_page, &mut response);

    assert_eq!(remembered(&login_page), None);
}

#[test]
fn a_path_of_leading_slashes_has_one_slash_and_no_panic() {
    let mut doubled = request("GET", "///orders?page=2");
    assert_eq!(
        WebUtils::get_request_url(&mut doubled),
        "/orders?page=2",
        "a run of leading slashes is a path of this application, not a URL of another host"
    );

    // A percent-decoded, multi-byte first segment has no character boundary at
    // byte one. Slice indexing used to panic on it.
    let mut multi_byte = request("GET", "/订单?page=2");
    assert_eq!(WebUtils::get_request_url(&mut multi_byte), "/订单?page=2");
}
