//! Cross-manager session restoration through the Redis session DAO.

#![cfg(all(feature = "v2-redis", feature = "web"))]

use std::{env, sync::Arc};

use next_web_core::any::AnyValue;

use axum::{body::Body, http::Request, response::Response};
use next_web_security::{
    core::{
        mgt::security_manager::SecurityManager,
        realm::simple_account_realm::{SimpleAccount, SimpleAccountRealm},
        session::mgt::eis::session_dao::SessionDAO,
        subject::{
            principal_collection::PrincipalCollection,
            simple_principal_collection::SimplePrincipalCollection,
            subject_context::SubjectContext,
            support::default_subject_context::DefaultSubjectContext,
        },
    },
    web::{
        mgt::{
            default_web_security_manager::DefaultWebSecurityManager,
            web_security_manager::WebSecurityManager,
        },
        session::mgt::default_web_session_manager::DefaultWebSessionManager,
    },
};

use next_web_security::core::session::mgt::eis::redis_session_dao::RedisSessionDAO;

fn manager(url: &str, prefix: &str) -> DefaultWebSecurityManager {
    let mut realm = SimpleAccountRealm::with_name("sharedRealm");
    realm.add_account(SimpleAccount::new("root").with_role("admin"));

    let mut security = DefaultWebSecurityManager::from(realm);
    let mut sessions = DefaultWebSessionManager::default();
    sessions
        .set_session_dao(RedisSessionDAO::new(url, prefix).expect("the Redis DAO is configured"));
    security.set_session_manager(sessions);
    security
}

#[tokio::test]
#[ignore = "requires Redis; set NEXT_WEB_REDIS_URL and run this test with --ignored"]
async fn another_web_security_manager_restores_the_same_run_as_session() {
    let url = env::var("NEXT_WEB_REDIS_URL")
        .expect("set NEXT_WEB_REDIS_URL to a disposable Redis instance");
    let prefix = format!(
        "next-web-security:web-test:{}",
        next_web_core::Uuid::new_v4()
    );
    let cleanup = RedisSessionDAO::new(&url, &prefix).expect("the cleanup DAO is configured");
    let first_manager = Arc::new(manager(&url, &prefix));
    let second_manager = Arc::new(manager(&url, &prefix));
    let first_manager_trait: Arc<dyn WebSecurityManager> = first_manager.clone();

    let original: Arc<dyn PrincipalCollection> = Arc::new(SimplePrincipalCollection::from_primary(
        AnyValue::String("root".to_string()),
        "sharedRealm",
    ));
    let mut context = DefaultSubjectContext::from_security_manager(first_manager_trait);
    context.set_principals(original);
    context.set_authenticated(true);
    let mut request = Request::builder()
        .uri("/first")
        .body(Body::empty())
        .expect("the request is built");
    let mut response = Response::default();
    let mut acting = first_manager
        .create_subject(Arc::new(context), &mut request, &mut response)
        .await
        .expect("the first manager creates the subject and its session");
    let stored_session = acting
        .get_session()
        .expect("the subject has a Redis session")
        .clone();
    stored_session
        .set_timeout(60_000)
        .await
        .expect("the temporary test session expires shortly");

    let assumed: Arc<dyn PrincipalCollection> = Arc::new(SimplePrincipalCollection::from_primary(
        AnyValue::String("guest".to_string()),
        "sharedRealm",
    ));
    acting
        .run_as(&assumed)
        .await
        .expect("the first manager persists the assumed identity");
    let session_id = stored_session.id().clone();

    let second_manager_trait: Arc<dyn WebSecurityManager> = second_manager.clone();
    let mut next_context = DefaultSubjectContext::from_security_manager(second_manager_trait);
    next_context.set_session_id(session_id);
    let mut next_request = Request::builder()
        .uri("/second")
        .body(Body::empty())
        .expect("the next request is built");
    let mut next_response = Response::default();
    let mut restored = second_manager
        .create_subject(
            Arc::new(next_context),
            &mut next_request,
            &mut next_response,
        )
        .await
        .expect("the second manager restores the session");

    assert!(restored.is_run_as().await);
    assert_eq!(
        restored.get_principal().await.map(ToString::to_string),
        Some("guest".to_string())
    );
    assert!(!restored.has_role("admin").await);

    let _ = restored.release_run_as().await;

    assert!(!restored.is_run_as().await);
    assert_eq!(
        restored.get_principal().await.map(ToString::to_string),
        Some("root".to_string())
    );
    assert!(restored.has_role("admin").await);

    cleanup
        .delete(stored_session.as_ref())
        .await
        .expect("the test session is cleaned up");
}

#[tokio::test]
#[ignore = "requires Redis; set NEXT_WEB_REDIS_URL and run this test with --ignored"]
async fn logout_invalidates_the_session_for_another_web_manager() {
    let url = env::var("NEXT_WEB_REDIS_URL")
        .expect("set NEXT_WEB_REDIS_URL to a disposable Redis instance");
    let prefix = format!(
        "next-web-security:web-logout-test:{}",
        next_web_core::Uuid::new_v4()
    );
    let cleanup = RedisSessionDAO::new(&url, &prefix).expect("the cleanup DAO is configured");
    let first_manager = Arc::new(manager(&url, &prefix));
    let second_manager = Arc::new(manager(&url, &prefix));

    let first_manager_trait: Arc<dyn WebSecurityManager> = first_manager.clone();
    let principals: Arc<dyn PrincipalCollection> =
        Arc::new(SimplePrincipalCollection::from_primary(
            AnyValue::String("root".to_string()),
            "sharedRealm",
        ));
    let mut context = DefaultSubjectContext::from_security_manager(first_manager_trait);
    context.set_principals(principals);
    context.set_authenticated(true);
    let mut request = Request::builder()
        .uri("/login")
        .body(Body::empty())
        .expect("the request is built");
    let mut response = Response::default();
    let mut subject = first_manager
        .create_subject(Arc::new(context), &mut request, &mut response)
        .await
        .expect("the first manager creates an authenticated subject");
    let stored_session = subject
        .get_session()
        .expect("the subject has a Redis session")
        .clone();
    let session_id = stored_session.id().clone();

    subject
        .logout(&mut request, &mut response)
        .await
        .expect("logout removes the session");
    assert!(
        cleanup
            .read(&session_id)
            .await
            .expect("the cleanup DAO reads the session")
            .is_none()
    );

    let second_manager_trait: Arc<dyn WebSecurityManager> = second_manager.clone();
    let mut stale_context = DefaultSubjectContext::from_security_manager(second_manager_trait);
    stale_context.set_session_id(session_id);
    let mut next_request = Request::builder()
        .uri("/next")
        .body(Body::empty())
        .expect("the next request is built");
    let mut next_response = Response::default();
    let restored = second_manager
        .create_subject(
            Arc::new(stale_context),
            &mut next_request,
            &mut next_response,
        )
        .await
        .expect("a stale session cookie yields an anonymous subject");

    assert!(restored.get_principals().await.is_none());
    assert!(!restored.is_authenticated().await);
}

#[tokio::test]
#[ignore = "requires Redis; set NEXT_WEB_REDIS_URL and run this test with --ignored"]
async fn redis_session_expiration_removes_the_stored_key() {
    let url = env::var("NEXT_WEB_REDIS_URL")
        .expect("set NEXT_WEB_REDIS_URL to a disposable Redis instance");
    let prefix = format!(
        "next-web-security:expiry-test:{}",
        next_web_core::Uuid::new_v4()
    );
    let dao = RedisSessionDAO::new(&url, &prefix).expect("the Redis DAO is configured");
    let session: Arc<dyn next_web_security::core::session::Session> = Arc::new(
        next_web_security::core::session::mgt::simple_session::SimpleSession::new(
            "redis-expiry-test",
        ),
    );
    session
        .set_timeout(300)
        .await
        .expect("the short session timeout is set");
    let session_id = session.id().clone();

    dao.create(session)
        .await
        .expect("the expiring session is stored");
    tokio::time::sleep(std::time::Duration::from_millis(700)).await;

    assert!(
        dao.read(&session_id)
            .await
            .expect("the session store remains available")
            .is_none()
    );
}
