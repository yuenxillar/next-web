//! The three state attributes of the `v2` tree on Axum route functions.
//!
//! `requires_guest`, `requires_user` and `requires_authentication` are ports of
//! Shiro's `@RequiresGuest`, `@RequiresUser` and `@RequiresAuthentication`. They
//! exist to tell the three states of an identity apart, so the tests here do not
//! drive them by hand: every case is a route of an `axum::Router`, reached
//! through `CurrentSubject`, which is the signature an application actually
//! writes. The state matrix is the whole point:
//!
//! | identity | `requires_guest` | `requires_user` | `requires_authentication` |
//! | --- | --- | --- | --- |
//! | anonymous | accepted | refused | refused |
//! | remembered | refused | accepted | refused |
//! | authenticated | refused | accepted | accepted |
//!
//! The subject of a call is bound to the request under the key the filter proxy
//! uses, so the extractor reads it exactly as it does in an application.

#![cfg(all(feature = "v2", feature = "web"))]

use std::sync::Arc;

use axum::{
    Router,
    body::Body,
    extract::{Extension, Request, State},
    http::StatusCode,
    middleware::Next,
    response::{IntoResponse, Response},
    routing::get,
};
use next_web_core::{any::AnyValue, http::HttpRequestAttributes};
use next_web_security::{
    core::{
        authz::authorization_error::AuthorizationError,
        realm::simple_account_realm::{SimpleAccount, SimpleAccountRealm},
        subject::{
            Subject, principal_collection::PrincipalCollection,
            simple_principal_collection::SimplePrincipalCollection,
        },
        util::web::WebUtils,
    },
    requires_authentication, requires_guest, requires_user,
    web::{
        extract::CurrentSubject,
        mgt::{
            default_web_security_manager::DefaultWebSecurityManager,
            web_security_manager::WebSecurityManager,
        },
        subject::{support::web_delegating_subject::WebDelegatingSubject, web_subject::WebSubject},
    },
};
use tower::ServiceExt;

/// The error a route answers when its attribute refuses the call.
///
/// It keeps Shiro's two answers apart, because an application answers them
/// differently: a call that has to log in first is a `401`, and a call that is
/// known and still not allowed is a `403`.
#[derive(Debug)]
struct ApiError(AuthorizationError);

impl From<AuthorizationError> for ApiError {
    fn from(error: AuthorizationError) -> Self {
        Self(error)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match &self.0 {
            AuthorizationError::Unauthorized(_) => StatusCode::UNAUTHORIZED,
            AuthorizationError::Forbidden(_) => StatusCode::FORBIDDEN,
            AuthorizationError::Configuration(_) => StatusCode::INTERNAL_SERVER_ERROR,
            AuthorizationError::Session(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (status, self.0.to_string()).into_response()
    }
}

/// The login page: a call that already has an identity is sent on instead of
/// being asked to log in again.
#[requires_guest]
async fn login_page(CurrentSubject(subject): CurrentSubject) -> Result<&'static str, ApiError> {
    Ok("login page")
}

/// The account summary: a name and a remembered identity are enough.
#[requires_user]
async fn account(CurrentSubject(subject): CurrentSubject) -> Result<&'static str, ApiError> {
    Ok("account summary")
}

/// Changing a password on behalf of the account: the credentials must have been
/// checked in this session, so a remembered cookie is not enough.
#[requires_authentication]
async fn change_password(
    CurrentSubject(subject): CurrentSubject,
) -> Result<&'static str, ApiError> {
    Ok("password changed")
}

/// The same check written with the plain Axum extractor: the attribute only
/// needs an argument named `subject`, and `Extension` dereferences to the
/// subject it wraps.
#[requires_authentication]
async fn profile(subject: Extension<Arc<dyn Subject>>) -> Result<&'static str, ApiError> {
    Ok("profile")
}

/// The three states an identity can be in.
#[derive(Clone, Copy)]
enum Identity {
    /// No principal at all.
    Anonymous,
    /// A principal read from a remember-me cookie.
    Remembered,
    /// A principal whose credentials were checked.
    Authenticated,
}

/// Returns the manager the subjects of the tests are built over.
fn manager() -> Arc<dyn WebSecurityManager> {
    let mut realm = SimpleAccountRealm::with_name("testRealm");
    realm.add_account(SimpleAccount::new("alice").with_password("secret"));

    Arc::new(DefaultWebSecurityManager::from(realm))
}

/// Returns the principals of `alice`, the identity every case is about.
fn principals() -> Arc<dyn PrincipalCollection> {
    Arc::new(SimplePrincipalCollection::from_primary(
        AnyValue::String("alice".to_string()),
        "testRealm",
    ))
}

/// Builds the subject of a call in the requested state.
fn subject(manager: &Arc<dyn WebSecurityManager>, identity: Identity) -> Arc<dyn WebSubject> {
    let (principals, authenticated) = match identity {
        Identity::Anonymous => (None, false),
        Identity::Remembered => (Some(principals()), false),
        Identity::Authenticated => (Some(principals()), true),
    };

    Arc::new(WebDelegatingSubject::new(
        principals,
        authenticated,
        Some("127.0.0.1".to_string()),
        None,
        // The guards of these attributes never open a session, so the tests
        // leave session creation off and keep the subject out of any store.
        false,
        manager.clone(),
    ))
}

/// Binds the subject of the call to the request, the way the filter proxy does
/// before it runs the chain.
async fn bind_subject(
    State(subject): State<Arc<dyn WebSubject>>,
    mut request: Request,
    next: Next,
) -> Response {
    let mut attributes = HttpRequestAttributes::new();
    attributes.insert(
        WebUtils::SHARED_SUBJECT_KEY.to_string(),
        AnyValue::BoxedValue(Box::new(subject.clone())),
    );
    request.extensions_mut().insert(attributes);

    // The other way an Axum route binds the subject: as an ordinary extension
    // of the request, with no wrapper type of the security crate.
    let bound: Arc<dyn Subject> = subject;
    request.extensions_mut().insert(bound);

    next.run(request).await
}

/// Returns the router of an application whose routes work as the given subject.
fn router(subject: Arc<dyn WebSubject>) -> Router {
    Router::new()
        .route("/login", get(login_page))
        .route("/account", get(account))
        .route("/password", get(change_password))
        .route("/profile", get(profile))
        .layer(axum::middleware::from_fn_with_state(subject, bind_subject))
}

/// Serves one request through the router and returns its status and its body.
async fn call(router: &Router, path: &str) -> (StatusCode, String) {
    let request = Request::builder()
        .uri(path)
        .body(Body::empty())
        .expect("the request is built");
    let response = router
        .clone()
        .oneshot(request)
        .await
        .expect("the router answers the request");
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .expect("the body of the response is read");

    (status, String::from_utf8_lossy(&body).into_owned())
}

#[tokio::test]
async fn requires_guest_accepts_only_an_anonymous_call() {
    let manager = manager();

    let anonymous = router(subject(&manager, Identity::Anonymous));
    assert_eq!(
        call(&anonymous, "/login").await,
        (StatusCode::OK, "login page".to_string())
    );

    // A remembered identity is already known: asking it to log in again would
    // send a user who just closed the browser back to a form it does not need.
    let remembered = router(subject(&manager, Identity::Remembered));
    let (status, body) = call(&remembered, "/login").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(
        body.contains("already known"),
        "the body explains why the call was refused: {body}"
    );

    let authenticated = router(subject(&manager, Identity::Authenticated));
    assert_eq!(
        call(&authenticated, "/login").await.0,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn requires_user_accepts_a_remembered_identity() {
    let manager = manager();

    let anonymous = router(subject(&manager, Identity::Anonymous));
    let (status, body) = call(&anonymous, "/account").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(
        body.contains("not a known user"),
        "the body explains why the call was refused: {body}"
    );

    // The remembered identity carries a principal, so the page that only shows
    // data of the account serves it without a password.
    let remembered = router(subject(&manager, Identity::Remembered));
    assert_eq!(
        call(&remembered, "/account").await,
        (StatusCode::OK, "account summary".to_string())
    );

    let authenticated = router(subject(&manager, Identity::Authenticated));
    assert_eq!(
        call(&authenticated, "/account").await,
        (StatusCode::OK, "account summary".to_string())
    );
}

#[tokio::test]
async fn requires_authentication_refuses_a_remembered_identity() {
    let manager = manager();

    let anonymous = router(subject(&manager, Identity::Anonymous));
    let (status, body) = call(&anonymous, "/password").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(
        body.contains("not authenticated"),
        "the body explains why the call was refused: {body}"
    );

    // The cookie proves that a login happened once, not that the person at the
    // keyboard is the one who logged in, so it cannot change the password.
    let remembered = router(subject(&manager, Identity::Remembered));
    let (status, body) = call(&remembered, "/password").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(
        body.contains("not authenticated"),
        "the body explains why the call was refused: {body}"
    );
    assert_ne!(
        body, "password changed",
        "the body of the route never runs for a remembered identity"
    );

    let authenticated = router(subject(&manager, Identity::Authenticated));
    assert_eq!(
        call(&authenticated, "/password").await,
        (StatusCode::OK, "password changed".to_string())
    );

    // The same attribute on a route that binds the subject with `Extension`:
    // the extractor is the application's choice, the check is not.
    assert_eq!(
        call(&authenticated, "/profile").await,
        (StatusCode::OK, "profile".to_string())
    );
    assert_eq!(
        call(&remembered, "/profile").await.0,
        StatusCode::UNAUTHORIZED
    );
}
