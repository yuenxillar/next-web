//! The v2 Shiro authorization macros guard Rust async functions that receive a
//! subject explicitly. They are compiled only with the `v2` feature.

#![cfg(feature = "v2")]

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use next_web_security::{
    core::{
        authc::username_password_token::UsernamePasswordToken,
        authz::authorization_error::AuthorizationError,
        realm::simple_account_realm::{SimpleAccount, SimpleAccountRealm},
        subject::{Subject, support::default_subject_context::DefaultSubjectContext},
    },
    requires_authentication, requires_guest, requires_permissions, requires_roles, requires_user,
};

#[cfg(not(feature = "web"))]
use next_web_security::core::mgt::{
    default_security_manager::DefaultSecurityManager, security_manager::SecurityManager,
};

#[cfg(feature = "web")]
use next_web_security::web::mgt::{
    default_web_security_manager::DefaultWebSecurityManager,
    web_security_manager::WebSecurityManager,
};

#[requires_roles("admin", "billing:approver")]
async fn guarded_by_roles(
    subject: &dyn Subject,
    calls: &AtomicUsize,
) -> Result<(), AuthorizationError> {
    calls.fetch_add(1, Ordering::SeqCst);
    Ok(())
}

#[requires_permissions("invoice:read", "invoice:approve")]
async fn guarded_by_permissions(
    subject: &dyn Subject,
    calls: &AtomicUsize,
) -> Result<(), AuthorizationError> {
    calls.fetch_add(1, Ordering::SeqCst);
    Ok(())
}

#[requires_roles("admin", "billing:approver", logical = "or")]
async fn guarded_by_either_role(
    subject: &dyn Subject,
    calls: &AtomicUsize,
) -> Result<(), AuthorizationError> {
    calls.fetch_add(1, Ordering::SeqCst);
    Ok(())
}

#[requires_permissions(logical = OR, "invoice:read", "invoice:approve")]
async fn guarded_by_either_permission(
    subject: &dyn Subject,
    calls: &AtomicUsize,
) -> Result<(), AuthorizationError> {
    calls.fetch_add(1, Ordering::SeqCst);
    Ok(())
}

#[requires_roles("admin", "billing:approver", logical = AND)]
async fn guarded_by_every_role_written_out(
    subject: &dyn Subject,
    calls: &AtomicUsize,
) -> Result<(), AuthorizationError> {
    calls.fetch_add(1, Ordering::SeqCst);
    Ok(())
}

#[requires_guest]
async fn guarded_by_guest(
    subject: &dyn Subject,
    calls: &AtomicUsize,
) -> Result<(), AuthorizationError> {
    calls.fetch_add(1, Ordering::SeqCst);
    Ok(())
}

#[requires_user]
async fn guarded_by_user(
    subject: &dyn Subject,
    calls: &AtomicUsize,
) -> Result<(), AuthorizationError> {
    calls.fetch_add(1, Ordering::SeqCst);
    Ok(())
}

#[requires_authentication]
async fn guarded_by_authentication(
    subject: &dyn Subject,
    calls: &AtomicUsize,
) -> Result<(), AuthorizationError> {
    calls.fetch_add(1, Ordering::SeqCst);
    Ok(())
}

#[cfg(not(feature = "web"))]
fn manager() -> Arc<dyn SecurityManager> {
    let mut realm = SimpleAccountRealm::with_name("testRealm");
    realm.add_account(
        SimpleAccount::new("alice")
            .with_password("secret")
            .with_role("admin")
            .with_role("billing:approver")
            .with_permission("invoice:read")
            .with_permission("invoice:approve"),
    );
    realm.add_account(SimpleAccount::new("bob").with_password("secret"));
    // Carol holds one of the two roles and one of the two permissions, which is
    // what distinguishes an `OR` check from an `AND` check.
    realm.add_account(
        SimpleAccount::new("carol")
            .with_password("secret")
            .with_role("admin")
            .with_permission("invoice:read"),
    );
    Arc::new(DefaultSecurityManager::from(realm))
}

#[cfg(feature = "web")]
fn manager() -> Arc<dyn WebSecurityManager> {
    let mut realm = SimpleAccountRealm::with_name("testRealm");
    realm.add_account(
        SimpleAccount::new("alice")
            .with_password("secret")
            .with_role("admin")
            .with_role("billing:approver")
            .with_permission("invoice:read")
            .with_permission("invoice:approve"),
    );
    realm.add_account(SimpleAccount::new("bob").with_password("secret"));
    // Carol holds one of the two roles and one of the two permissions, which is
    // what distinguishes an `OR` check from an `AND` check.
    realm.add_account(
        SimpleAccount::new("carol")
            .with_password("secret")
            .with_role("admin")
            .with_permission("invoice:read"),
    );
    Arc::new(DefaultWebSecurityManager::from(realm))
}

#[cfg(not(feature = "web"))]
async fn authenticated_subject(
    manager: &Arc<dyn SecurityManager>,
    principal: &str,
) -> Box<dyn Subject> {
    let mut context = DefaultSubjectContext::default();
    context.set_security_manager(manager.clone());
    let mut subject = manager
        .create_subject(Arc::new(context))
        .await
        .expect("the subject is created");
    subject
        .login(&UsernamePasswordToken::new(
            principal.to_string(),
            "secret".to_string(),
            false,
            None,
        ))
        .await
        .expect("the account authenticates");
    subject
}

#[cfg(feature = "web")]
async fn authenticated_subject(
    manager: &Arc<dyn WebSecurityManager>,
    principal: &str,
) -> Box<dyn Subject> {
    let context = DefaultSubjectContext::from_security_manager(manager.clone());
    let mut request = axum::http::Request::new(axum::body::Body::empty());
    let mut response = axum::response::Response::new(axum::body::Body::empty());
    let mut subject = manager
        .create_subject(Arc::new(context), &mut request, &mut response)
        .await
        .expect("the subject is created");
    subject
        .login(
            &UsernamePasswordToken::new(principal.to_string(), "secret".to_string(), false, None),
            &mut request,
            &mut response,
        )
        .await
        .expect("the account authenticates");
    subject
}

#[tokio::test]
async fn requires_roles_checks_all_roles_before_running_the_body() {
    let manager = manager();
    let alice = authenticated_subject(&manager, "alice").await;
    let bob = authenticated_subject(&manager, "bob").await;
    let calls = AtomicUsize::new(0);

    guarded_by_roles(alice.as_ref(), &calls)
        .await
        .expect("Alice has every required role");
    assert!(guarded_by_roles(bob.as_ref(), &calls).await.is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn requires_permissions_checks_all_permissions_before_running_the_body() {
    let manager = manager();
    let alice = authenticated_subject(&manager, "alice").await;
    let bob = authenticated_subject(&manager, "bob").await;
    let calls = AtomicUsize::new(0);

    guarded_by_permissions(alice.as_ref(), &calls)
        .await
        .expect("Alice has every required permission");
    assert!(guarded_by_permissions(bob.as_ref(), &calls).await.is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn requires_roles_with_logical_or_accepts_a_single_role() {
    let manager = manager();
    let carol = authenticated_subject(&manager, "carol").await;
    let bob = authenticated_subject(&manager, "bob").await;
    let calls = AtomicUsize::new(0);

    guarded_by_either_role(carol.as_ref(), &calls)
        .await
        .expect("Carol holds `admin`, which is one of the two roles");
    // The same call with the default `AND` still refuses her, so the two forms
    // do not collapse into one.
    assert!(guarded_by_roles(carol.as_ref(), &calls).await.is_err());
    assert!(guarded_by_either_role(bob.as_ref(), &calls).await.is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn requires_permissions_with_logical_or_accepts_a_single_permission() {
    let manager = manager();
    let carol = authenticated_subject(&manager, "carol").await;
    let bob = authenticated_subject(&manager, "bob").await;
    let calls = AtomicUsize::new(0);

    guarded_by_either_permission(carol.as_ref(), &calls)
        .await
        .expect("Carol holds `invoice:read`, which is one of the two permissions");
    assert!(
        guarded_by_permissions(carol.as_ref(), &calls)
            .await
            .is_err()
    );
    assert!(
        guarded_by_either_permission(bob.as_ref(), &calls)
            .await
            .is_err()
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn logical_and_is_the_default_and_may_be_written_out() {
    let manager = manager();
    let alice = authenticated_subject(&manager, "alice").await;
    let carol = authenticated_subject(&manager, "carol").await;
    let calls = AtomicUsize::new(0);

    guarded_by_every_role_written_out(alice.as_ref(), &calls)
        .await
        .expect("Alice has both roles");
    assert!(
        guarded_by_every_role_written_out(carol.as_ref(), &calls)
            .await
            .is_err()
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_refused_or_check_names_every_value_it_asked_for() {
    let manager = manager();
    let bob = authenticated_subject(&manager, "bob").await;
    let calls = AtomicUsize::new(0);

    let roles = guarded_by_either_role(bob.as_ref(), &calls)
        .await
        .expect_err("Bob holds neither role");
    assert!(roles.message().contains("admin"));
    assert!(roles.message().contains("billing:approver"));

    let permissions = guarded_by_either_permission(bob.as_ref(), &calls)
        .await
        .expect_err("Bob holds neither permission");
    assert!(permissions.message().contains("invoice:read"));
    assert!(permissions.message().contains("invoice:approve"));
}

#[cfg(not(feature = "web"))]
async fn anonymous_subject(manager: &Arc<dyn SecurityManager>) -> Box<dyn Subject> {
    let mut context = DefaultSubjectContext::default();
    context.set_security_manager(manager.clone());
    manager
        .create_subject(Arc::new(context))
        .await
        .expect("the subject is created")
}

#[cfg(feature = "web")]
async fn anonymous_subject(manager: &Arc<dyn WebSecurityManager>) -> Box<dyn Subject> {
    let context = DefaultSubjectContext::from_security_manager(manager.clone());
    let mut request = axum::http::Request::new(axum::body::Body::empty());
    let mut response = axum::response::Response::new(axum::body::Body::empty());
    manager
        .create_subject(Arc::new(context), &mut request, &mut response)
        .await
        .expect("the subject is created")
}

#[tokio::test]
async fn requires_guest_accepts_only_an_anonymous_call() {
    let manager = manager();
    let anonymous = anonymous_subject(&manager).await;
    let alice = authenticated_subject(&manager, "alice").await;
    let calls = AtomicUsize::new(0);

    guarded_by_guest(anonymous.as_ref(), &calls)
        .await
        .expect("an anonymous call is a guest");
    assert!(guarded_by_guest(alice.as_ref(), &calls).await.is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn requires_user_accepts_an_authenticated_call() {
    let manager = manager();
    let anonymous = anonymous_subject(&manager).await;
    let alice = authenticated_subject(&manager, "alice").await;
    let calls = AtomicUsize::new(0);

    guarded_by_user(alice.as_ref(), &calls)
        .await
        .expect("a logged in call is a user");
    assert!(guarded_by_user(anonymous.as_ref(), &calls).await.is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn requires_authentication_refuses_an_anonymous_call() {
    let manager = manager();
    let anonymous = anonymous_subject(&manager).await;
    let alice = authenticated_subject(&manager, "alice").await;
    let calls = AtomicUsize::new(0);

    guarded_by_authentication(alice.as_ref(), &calls)
        .await
        .expect("the credentials of the call were checked");
    assert!(
        guarded_by_authentication(anonymous.as_ref(), &calls)
            .await
            .is_err()
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn an_anonymous_call_is_refused_before_an_or_check_runs() {
    let manager = manager();
    let anonymous = anonymous_subject(&manager).await;
    let calls = AtomicUsize::new(0);

    let roles = guarded_by_either_role(anonymous.as_ref(), &calls)
        .await
        .expect_err("an anonymous call holds no role");
    // The two answers stay apart: nothing is known about the caller, which is
    // not the same as knowing it holds none of the roles.
    assert!(matches!(roles, AuthorizationError::Unauthorized(_)));

    let permissions = guarded_by_either_permission(anonymous.as_ref(), &calls)
        .await
        .expect_err("an anonymous call holds no permission");
    assert!(matches!(permissions, AuthorizationError::Unauthorized(_)));

    assert_eq!(calls.load(Ordering::SeqCst), 0);
}
