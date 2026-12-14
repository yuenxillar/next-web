//! The session of a subject, end to end.
//!
//! A subject that needs a session asks the security manager for one; the manager
//! creates it in its store and hands back a handle that reads the store. The
//! tests here hold that path: a session created through a subject is a session a
//! later call finds, with what was written into it.

#![cfg(all(feature = "v2", feature = "web"))]

use std::sync::Arc;

use axum::{body::Body, http::Request, response::Response};
use next_web_core::any::AnyValue;
use next_web_security::core::{
    mgt::security_manager::SecurityManager,
    realm::simple_account_realm::{SimpleAccount, SimpleAccountRealm},
    session::SessionValue,
    subject::{
        Subject, principal_collection::PrincipalCollection,
        simple_principal_collection::SimplePrincipalCollection, subject_context::SubjectContext,
        support::default_subject_context::DefaultSubjectContext,
    },
};
use next_web_security::web::{
    mgt::{
        default_web_security_manager::DefaultWebSecurityManager,
        web_security_manager::WebSecurityManager,
    },
    subject::support::{
        default_web_subject_context::DefaultWebSubjectContext,
        web_delegating_subject::WebDelegatingSubject,
    },
};

/// Returns a subject whose sessions are created in the store of its manager.
fn subject(manager: Arc<dyn WebSecurityManager>) -> WebDelegatingSubject {
    WebDelegatingSubject::new(
        None,
        false,
        Some("example.org".to_string()),
        None,
        true,
        manager,
    )
}

#[tokio::test]
async fn a_subject_creates_its_session_through_its_manager() {
    let manager: Arc<dyn WebSecurityManager> = Arc::new(DefaultWebSecurityManager::default());
    let mut subject = subject(manager);

    assert!(
        subject.get_session().is_none(),
        "a subject starts without a session"
    );

    let session = subject
        .get_session_or_create(true)
        .await
        .expect("the manager creates a session")
        .expect("session creation is enabled");

    session
        .set_attribute("authenticated", SessionValue::Boolean(true))
        .await
        .expect("the attribute is written");
    assert_eq!(
        session
            .get_attribute("authenticated")
            .await
            .expect("the attribute is readable")
            .and_then(|value| value.as_boolean()),
        Some(true)
    );
    assert_eq!(
        subject.get_session().map(|session| session.id()),
        Some(session.id())
    );
}

#[tokio::test]
async fn a_web_subject_restores_and_releases_run_as_identity_across_requests() {
    let mut realm = SimpleAccountRealm::with_name("iniRealm");
    realm.add_account(SimpleAccount::new("root").with_role("admin"));
    let concrete_manager = Arc::new(DefaultWebSecurityManager::from(realm));
    let manager: Arc<dyn WebSecurityManager> = concrete_manager.clone();

    let original: Arc<dyn PrincipalCollection> = Arc::new(SimplePrincipalCollection::from_primary(
        AnyValue::String("root".to_string()),
        "iniRealm",
    ));
    let mut context = DefaultSubjectContext::from_security_manager(manager.clone());
    context.set_principals(original);
    context.set_authenticated(true);
    let mut request = Request::builder()
        .uri("/first")
        .body(Body::empty())
        .expect("the request is built");
    let mut response = Response::default();
    let mut acting = concrete_manager
        .create_subject(Arc::new(context), &mut request, &mut response)
        .await
        .expect("the initial subject and session are created");

    let assumed: Arc<dyn PrincipalCollection> = Arc::new(SimplePrincipalCollection::from_primary(
        AnyValue::String("guest".to_string()),
        "iniRealm",
    ));
    acting
        .run_as(&assumed)
        .await
        .expect("the subject stores the assumed identity");

    let nested: Arc<dyn PrincipalCollection> = Arc::new(SimplePrincipalCollection::from_primary(
        AnyValue::String("auditor".to_string()),
        "iniRealm",
    ));
    acting
        .run_as(&nested)
        .await
        .expect("the subject stores a nested assumed identity");

    let session_id = acting
        .get_session()
        .expect("the subject has a session")
        .id()
        .clone();

    let mut later_context = DefaultSubjectContext::from_security_manager(manager.clone());
    later_context.set_session_id(session_id);
    let web_context = DefaultWebSubjectContext::new(later_context);
    let mut next_request = Request::builder()
        .uri("/second")
        .body(Body::empty())
        .expect("the next request is built");
    let mut next_response = Response::default();
    let mut restored = manager
        .create_subject(Arc::new(web_context), &mut next_request, &mut next_response)
        .await
        .expect("the subject is reconstructed from its session");

    assert!(restored.is_run_as().await);
    assert_eq!(
        restored.get_principal().await.map(ToString::to_string),
        Some("auditor".to_string())
    );
    assert!(!restored.has_role("admin").await);

    let _ = restored.release_run_as().await;

    assert!(restored.is_run_as().await);
    assert_eq!(
        restored.get_principal().await.map(ToString::to_string),
        Some("guest".to_string())
    );

    let _ = restored.release_run_as().await;

    assert!(!restored.is_run_as().await);
    assert_eq!(
        restored.get_principal().await.map(ToString::to_string),
        Some("root".to_string())
    );
    assert!(restored.has_role("admin").await);
}

#[tokio::test]
async fn a_subject_that_may_not_create_a_session_gets_none() {
    let manager: Arc<dyn WebSecurityManager> = Arc::new(DefaultWebSecurityManager::default());
    let mut subject = WebDelegatingSubject::new(None, false, None, None, false, manager);

    assert!(
        subject
            .get_session_or_create(true)
            .await
            .expect("session lookup succeeds")
            .is_none(),
        "session creation is disabled for the subject"
    );
}

#[tokio::test]
async fn asking_without_creating_never_makes_a_session() {
    let manager: Arc<dyn WebSecurityManager> = Arc::new(DefaultWebSecurityManager::default());
    let mut subject = subject(manager);

    assert!(
        subject
            .get_session_or_create(false)
            .await
            .expect("session lookup succeeds")
            .is_none()
    );
    assert!(subject.get_session().is_none());
}

#[tokio::test]
async fn a_subject_with_the_request_of_its_call_gets_the_session_cookie_written() {
    use std::sync::Mutex;

    use axum::{body::Body, http::Request};
    use next_web_core::http::{HttpRequest, HttpResponseShare};
    use next_web_security::web::subject::support::web_delegating_subject::WebDelegatingSubject;
    use next_web_security::web::subject::web_subject::WebSubject;

    // The subject is handed the request of the call, as the filter chain does, and
    // a response it shares with whoever asked for the session.
    let mut live = Request::builder()
        .uri("/orders")
        .body(Body::empty())
        .expect("the request is built");
    let request = live.shared().clone();

    let manager: Arc<dyn WebSecurityManager> = Arc::new(DefaultWebSecurityManager::default());
    let response = Arc::new(Mutex::new(HttpResponseShare::default()));
    let mut subject = WebDelegatingSubject::new(None, false, None, None, true, manager)
        .with_shared_context(Arc::new(request), response.clone());

    let session = subject
        .get_session_or_create(true)
        .await
        .expect("the manager creates the session")
        .expect("session creation is enabled");
    let session_id = session.id().to_string();

    // The web session manager writes the identifier of the new session into the
    // response, which is what makes the login outlive its request.
    let shares = response.lock().expect("the response is not poisoned");
    let cookie = shares
        .header_map()
        .iter()
        .find(|(name, _)| name.as_str().eq_ignore_ascii_case("set-cookie"))
        .and_then(|(_, value)| value.to_str().ok())
        .map(str::to_string)
        .expect("the response holds the session id cookie");

    assert!(
        cookie.contains(&session_id),
        "the cookie names the session: {cookie}"
    );
    assert_eq!(
        subject
            .request_share()
            .map(|share| share.path().to_string()),
        Some("/orders".to_string()),
        "the subject reads the request of its call"
    );
}

/// The subject of a call is reachable from the request, which is what the
/// authorization filters ask for by name.
#[tokio::test]
async fn the_subject_of_a_call_is_reachable_from_its_request() {
    use axum::{body::Body, http::Request};
    use next_web_core::any::AnyValue;
    use next_web_core::http::HttpRequest;
    use next_web_security::core::util::web::WebUtils;
    use next_web_security::web::subject::support::web_delegating_subject::WebDelegatingSubject;
    use next_web_security::web::subject::web_subject::WebSubject;

    let manager: Arc<dyn WebSecurityManager> = Arc::new(DefaultWebSecurityManager::default());

    // A subject of a logged in account: authenticated, serving `/admin`.
    let principals: Arc<dyn next_web_security::core::subject::principal_collection::PrincipalCollection> =
        Arc::new(
            next_web_security::core::subject::simple_principal_collection::SimplePrincipalCollection::new(
                [next_web_core::any::AnyValue::String("root".to_string())],
                "iniRealm",
            ),
        );
    let subject = WebDelegatingSubject::new(
        Some(principals),
        true,
        Some("example.org".to_string()),
        None,
        false,
        manager,
    );
    let boxed: Box<dyn WebSubject> = Box::new(subject);
    let bound: Arc<dyn WebSubject> = Arc::from(boxed);

    // The filter chain binds the subject to the request of the call.
    let mut request = Request::builder()
        .uri("/admin")
        .body(Body::empty())
        .expect("the request is built");
    request.set_attribute(
        WebUtils::SHARED_SUBJECT_KEY,
        AnyValue::BoxedValue(Box::new(bound)),
    );

    let mut response = axum::response::Response::default();
    let subject = WebUtils::get_subject(&mut request, &mut response).await;

    // A request without the binding would give a fresh subject, which is not
    // authenticated; this one is the subject of the call.
    assert!(
        subject.is_authenticated().await,
        "the bound subject is the one the filters are given"
    );

    // The binding is cleaned up by the proxy once the chain is done.
    request.remove_attribute(WebUtils::SHARED_SUBJECT_KEY);
    assert!(
        request
            .get_attribute(WebUtils::SHARED_SUBJECT_KEY)
            .is_none()
    );
}
/// The role of a subject, on the same realm the manager was built from.
#[tokio::test]
async fn the_subject_of_an_account_holds_the_role_of_that_account() {
    use next_web_security::core::{
        realm::simple_account_realm::{SimpleAccount, SimpleAccountRealm},
        subject::{
            Subject, principal_collection::PrincipalCollection,
            simple_principal_collection::SimplePrincipalCollection,
        },
    };
    use next_web_security::web::{
        mgt::{
            default_web_security_manager::DefaultWebSecurityManager,
            web_security_manager::WebSecurityManager,
        },
        subject::support::web_delegating_subject::WebDelegatingSubject,
    };

    let mut realm = SimpleAccountRealm::with_name("iniRealm");
    realm.add_account(SimpleAccount::new("root").with_role("admin"));
    let manager: Arc<dyn WebSecurityManager> = Arc::new(DefaultWebSecurityManager::from(realm));

    let principals: Arc<dyn PrincipalCollection> = Arc::new(SimplePrincipalCollection::new(
        [AnyValue::String("root".to_string())],
        "iniRealm",
    ));

    // The manager authorizes the principals it was given a realm for.
    assert!(
        manager.has_role(Some(principals.as_ref()), "admin"),
        "the manager authorizes the role of the account"
    );

    // The subject of the same principals answers the same way.
    let subject = WebDelegatingSubject::new(Some(principals), true, None, None, false, manager);

    assert!(
        subject.get_principals().await.is_some(),
        "the subject has the principals it was given"
    );
    assert!(
        subject.has_role("admin").await,
        "the subject holds the role of the account"
    );
}

/// A login must not inherit the identifier of the session the client brought:
/// an attacker who fixed that identifier would otherwise hold the authenticated
/// session.
#[tokio::test]
async fn login_moves_the_identity_to_a_new_session() {
    use next_web_security::core::authc::username_password_token::UsernamePasswordToken;

    let mut realm = SimpleAccountRealm::with_name("fixationRealm");
    realm.add_account(SimpleAccount::new("root").with_password("secret"));
    let manager: Arc<dyn WebSecurityManager> = Arc::new(DefaultWebSecurityManager::from(realm));
    let mut subject = subject(manager);

    let session = subject
        .get_session_or_create(true)
        .await
        .expect("the manager creates a session")
        .expect("session creation is enabled");
    let old_id = session.id().to_string();
    session
        .set_attribute("preLogin", SessionValue::String("kept".to_string()))
        .await
        .expect("the attribute is written");

    let token = UsernamePasswordToken::new("root".to_string(), "secret".to_string(), false, None);
    let mut request = Request::builder()
        .body(Body::empty())
        .expect("the request builds");
    let mut response = Response::default();

    subject
        .login(&token, &mut request, &mut response)
        .await
        .expect("the login succeeds");

    let current = subject
        .get_session()
        .expect("the logged in subject has a session");

    assert_ne!(
        current.id().to_string(),
        old_id,
        "the login replaces the session the client brought"
    );
    let kept = current
        .get_attribute("preLogin")
        .await
        .expect("the attribute is readable");
    assert!(
        matches!(kept, Some(SessionValue::String(ref value)) if value == "kept"),
        "the state of the pre-login session is moved to the new session"
    );

    // The response must name the new session, not remove the cookie the old
    // session leaves behind: the deletion cookie has to precede the new one.
    let session_cookies = response
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .filter(|value| value.starts_with("JSESSIONID="))
        .collect::<Vec<_>>();
    let last = session_cookies
        .last()
        .expect("the response sets the session cookie");
    assert!(
        last.contains(&format!("JSESSIONID={}", current.id())),
        "the last session cookie is the new session: {session_cookies:?}"
    );
}

/// A session identifier in a URL is untrusted unless the application turns URL
/// rewriting on: a link can fix the session a victim adopts, and the identifier
/// leaks through logs, bookmarks and referrer headers.
#[test]
fn a_session_id_in_the_url_is_ignored_unless_url_rewriting_is_enabled() {
    use next_web_security::web::session::mgt::default_web_session_manager::DefaultWebSessionManager;

    let mut manager = DefaultWebSessionManager::default();
    let response = Response::default();

    let mut from_path = Request::builder()
        .uri("/orders;JSESSIONID=from-path")
        .body(Body::empty())
        .expect("the request builds");
    assert_eq!(
        manager
            .get_session_id(&mut from_path, &response)
            .map(|id| id.to_string()),
        None,
        "the default manager does not adopt the session of a URL"
    );

    let mut from_query = Request::builder()
        .uri("/orders?JSESSIONID=from-query")
        .body(Body::empty())
        .expect("the request builds");
    assert_eq!(
        manager
            .get_session_id(&mut from_query, &response)
            .map(|id| id.to_string()),
        None
    );

    // An application that runs clients without cookies can turn the lookup on.
    manager.set_session_id_url_rewriting_enabled(true);

    let mut from_path = Request::builder()
        .uri("/orders;JSESSIONID=from-path")
        .body(Body::empty())
        .expect("the request builds");
    assert_eq!(
        manager
            .get_session_id(&mut from_path, &response)
            .map(|id| id.to_string()),
        Some("from-path".to_string())
    );

    let mut from_query = Request::builder()
        .uri("/orders?JSESSIONID=from-query")
        .body(Body::empty())
        .expect("the request builds");
    assert_eq!(
        manager
            .get_session_id(&mut from_query, &response)
            .map(|id| id.to_string()),
        Some("from-query".to_string())
    );
}
