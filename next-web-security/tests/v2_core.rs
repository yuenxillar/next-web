//! The core tree of the Apache Shiro style port, without the web integration.
//!
//! The tests here hold the path of an application that has no HTTP layer: it
//! builds a security manager from a realm, builds the subject of the call, logs
//! the subject in with a token, and asks the subject what it may do. The same
//! application is built with `--no-default-features --features v2`, which is the
//! build these tests exist for.

#![cfg(all(feature = "v2", not(feature = "web")))]

use std::{any::Any, sync::Arc};

use next_web_core::{any::AnyValue, async_trait};

use next_web_security::core::{
    authc::{
        AuthenticationError, authentication_info::AuthenticationInfo,
        authentication_token::AuthenticationToken,
        simple_authentication_info::SimpleAuthenticationInfo,
        username_password_token::UsernamePasswordToken,
    },
    mgt::{
        default_security_manager::{CoreSecurityManager, DefaultSecurityManager},
        security_manager::SecurityManager,
    },
    realm::{
        Realm,
        simple_account_realm::{SimpleAccount, SimpleAccountRealm},
    },
    subject::{
        Subject, principal_collection::PrincipalCollection,
        simple_principal_collection::SimplePrincipalCollection, subject_context::SubjectContext,
        support::default_subject_context::DefaultSubjectContext,
    },
};

/// A minimal application-owned realm exercises the public non-web integration
/// point without relying on the built-in account realm.
struct ApplicationRealm;

#[async_trait]
impl Realm for ApplicationRealm {
    fn name(&self) -> &str {
        "applicationRealm"
    }

    fn supports(&self, token: &dyn AuthenticationToken) -> bool {
        (token as &dyn Any).is::<UsernamePasswordToken>()
    }

    fn as_authorizer(
        &self,
    ) -> Option<Arc<dyn next_web_security::core::authz::authorizer::Authorizer>> {
        let mut authorizer = SimpleAccountRealm::with_name(self.name());
        authorizer.add_account(
            SimpleAccount::new("app-user")
                .with_role("operator")
                .with_permission("app:read"),
        );
        Some(Arc::new(authorizer))
    }

    async fn authentication_info(
        &self,
        token: &dyn AuthenticationToken,
    ) -> Option<Box<dyn AuthenticationInfo>> {
        if token.get_principal().to_string() != "app-user" {
            return None;
        }

        let principals: Arc<dyn PrincipalCollection> =
            Arc::new(SimplePrincipalCollection::from_primary(
                AnyValue::String("app-user".to_string()),
                self.name(),
            ));
        Some(Box::new(SimpleAuthenticationInfo::new(
            principals,
            Some(AnyValue::String("app-secret".to_string())),
        )))
    }
}

/// The realm of the tests: one account with a role and a permission.
fn realm() -> SimpleAccountRealm {
    let mut realm = SimpleAccountRealm::with_name("iniRealm");
    realm.add_account(
        SimpleAccount::new("root")
            .with_password("secret")
            .with_role("admin")
            .with_permission("printer:print"),
    );

    realm
}

/// Returns the subject of a call, built the way an application without a web
/// layer builds it: from a context that names the manager it works through.
async fn subject(manager: &Arc<dyn SecurityManager>) -> Box<dyn Subject> {
    let mut context = DefaultSubjectContext::default();
    context.set_security_manager(manager.clone());

    manager
        .create_subject(Arc::new(context))
        .await
        .expect("subject creation succeeds")
}

/// Returns the token of the account of the tests.
fn token(password: &str) -> UsernamePasswordToken {
    UsernamePasswordToken::new("root".to_string(), password.to_string(), false, None)
}

/// The non-web example of `src/v2/README.md`, as a function that can be run.
///
/// The example answers with the errors of the login and of the logout, so this
/// function does the same: `?` on the two error types of the core tree is part
/// of the example, and the compiler checks it here.
async fn readme_example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let manager: Arc<dyn SecurityManager> = Arc::new(DefaultSecurityManager::from(realm()));

    let mut context = DefaultSubjectContext::default();
    context.set_security_manager(manager.clone());
    let mut subject = manager
        .create_subject(Arc::new(context))
        .await
        .expect("subject creation succeeds");

    subject.login(&token("secret")).await?;

    assert!(subject.is_authenticated().await);
    assert!(subject.has_role("admin").await);
    assert!(subject.is_permitted("printer:print").await);

    subject.logout().await?;
    assert!(!subject.is_authenticated().await);

    Ok(())
}

#[tokio::test]
async fn the_core_example_of_the_readme_runs() {
    readme_example().await.expect("the example runs");
}

#[tokio::test]
async fn an_application_realm_can_be_used_without_the_web_feature() {
    let manager: Arc<dyn SecurityManager> =
        Arc::new(CoreSecurityManager::with_realms(vec![Arc::new(
            ApplicationRealm,
        )]));
    let mut subject = subject(&manager).await;

    subject
        .login(&UsernamePasswordToken::new(
            "app-user".to_string(),
            "app-secret".to_string(),
            false,
            None,
        ))
        .await
        .expect("the application realm accepts its account");

    assert!(subject.is_authenticated().await);
    assert_eq!(
        subject.get_principal().await.map(ToString::to_string),
        Some("app-user".to_string())
    );
    assert!(subject.has_role("operator").await);
    assert!(subject.is_permitted("app:read").await);
}

#[tokio::test]
async fn a_login_authenticates_the_subject_and_opens_its_session() {
    let manager: Arc<dyn SecurityManager> = Arc::new(DefaultSecurityManager::from(realm()));
    let mut subject = subject(&manager).await;

    assert!(
        !subject.is_authenticated().await,
        "a subject starts anonymous"
    );
    assert!(
        subject.get_session().is_none(),
        "a subject starts without a session"
    );

    subject
        .login(&token("secret"))
        .await
        .expect("the account is known and the password matches");

    assert!(subject.is_authenticated().await);
    assert_eq!(
        subject.get_principal().await.map(ToString::to_string),
        Some("root".to_string())
    );
    assert!(
        subject.get_session().is_some(),
        "the login opens the session of the identity"
    );
}

#[tokio::test]
async fn a_logged_in_subject_answers_with_the_roles_and_permissions_of_its_account() {
    let manager: Arc<dyn SecurityManager> = Arc::new(DefaultSecurityManager::from(realm()));
    let mut subject = subject(&manager).await;

    subject
        .login(&token("secret"))
        .await
        .expect("the account is known and the password matches");

    // The role and the permission the realm holds for the account answer both
    // the boolean questions and the checked ones.
    assert!(subject.has_role("admin").await);
    assert!(subject.has_all_roles(&["admin"]).await);
    assert!(!subject.has_role("auditor").await);
    assert!(subject.check_role("admin").await.is_ok());
    assert!(subject.check_roles(&["admin", "auditor"]).await.is_err());

    assert!(subject.is_permitted("printer:print").await);
    assert!(subject.is_permitted_all(&["printer:print"]).await);
    assert!(!subject.is_permitted("user:delete").await);
    assert!(subject.check_permission("printer:print").await.is_ok());
    assert!(subject.check_permission("user:delete").await.is_err());
}

#[tokio::test]
async fn a_wrong_password_leaves_the_subject_anonymous() {
    let manager: Arc<dyn SecurityManager> = Arc::new(DefaultSecurityManager::from(realm()));
    let mut subject = subject(&manager).await;

    let error = subject
        .login(&token("not-the-password"))
        .await
        .err()
        .expect("the password does not match the stored one");

    assert_eq!(error, AuthenticationError::InvalidCredentials);
    assert!(!subject.is_authenticated().await);
    assert!(subject.get_principal().await.is_none());
    assert!(subject.get_session().is_none());
}

#[tokio::test]
async fn a_logout_returns_the_subject_to_anonymous() {
    let manager: Arc<dyn SecurityManager> = Arc::new(DefaultSecurityManager::from(realm()));
    let mut subject = subject(&manager).await;

    subject
        .login(&token("secret"))
        .await
        .expect("the account is known and the password matches");
    assert!(subject.is_authenticated().await);

    subject.logout().await.expect("the logout is answered");

    assert!(!subject.is_authenticated().await);
    assert!(subject.get_principal().await.is_none());
    assert!(
        subject.get_session().is_none(),
        "a logged out subject holds no session"
    );
}

#[tokio::test]
async fn a_new_subject_restores_the_authenticated_identity_from_its_session() {
    let manager: Arc<dyn SecurityManager> = Arc::new(DefaultSecurityManager::from(realm()));
    let mut logged_in = subject(&manager).await;

    logged_in
        .login(&token("secret"))
        .await
        .expect("the account is known and the password matches");
    let session_id = logged_in
        .get_session()
        .expect("login opens a session")
        .id()
        .clone();

    let mut context = DefaultSubjectContext::default();
    context.set_security_manager(manager.clone());
    context.set_session_id(session_id);
    let restored = manager
        .create_subject(Arc::new(context))
        .await
        .expect("the session can be resolved");

    assert!(restored.is_authenticated().await);
    assert_eq!(
        restored.get_principal().await.map(ToString::to_string),
        Some("root".to_string())
    );
    assert!(restored.has_role("admin").await);
}

#[tokio::test]
async fn run_as_switches_authorization_and_release_restores_the_original_identity() {
    let manager: Arc<dyn SecurityManager> = Arc::new(DefaultSecurityManager::from(realm()));
    let mut subject = subject(&manager).await;
    subject
        .login(&token("secret"))
        .await
        .expect("the account is known and the password matches");

    let assumed: Arc<dyn PrincipalCollection> = Arc::new(SimplePrincipalCollection::from_primary(
        AnyValue::String("guest".to_string()),
        "iniRealm",
    ));
    subject
        .run_as(&assumed)
        .await
        .expect("an authenticated subject can assume another identity");

    assert!(subject.is_run_as().await);
    assert_eq!(
        subject.get_principal().await.map(ToString::to_string),
        Some("guest".to_string())
    );
    assert!(!subject.has_role("admin").await);

    let _ = subject.release_run_as().await;

    assert!(!subject.is_run_as().await);
    assert_eq!(
        subject.get_principal().await.map(ToString::to_string),
        Some("root".to_string())
    );
    assert!(subject.has_role("admin").await);
}

#[tokio::test]
async fn a_new_subject_restores_a_run_as_identity_from_its_session() {
    let manager: Arc<dyn SecurityManager> = Arc::new(DefaultSecurityManager::from(realm()));
    let mut acting_subject = subject(&manager).await;
    acting_subject
        .login(&token("secret"))
        .await
        .expect("the account is known and the password matches");

    let assumed: Arc<dyn PrincipalCollection> = Arc::new(SimplePrincipalCollection::from_primary(
        AnyValue::String("guest".to_string()),
        "iniRealm",
    ));
    acting_subject
        .run_as(&assumed)
        .await
        .expect("the identity is persisted in the session");
    let session_id = acting_subject
        .get_session()
        .expect("run-as has a session")
        .id()
        .clone();

    let mut context = DefaultSubjectContext::default();
    context.set_security_manager(manager.clone());
    context.set_session_id(session_id);
    let mut restored = manager
        .create_subject(Arc::new(context))
        .await
        .expect("the session can be resolved");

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
}
