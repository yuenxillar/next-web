//! A remembered identity is accepted only while its account is still active.

#![cfg(not(feature = "web"))]

use std::sync::Arc;

use next_web_core::any::AnyValue;
use next_web_security::core::{
    authc::{
        AuthenticationError, authentication_info::AuthenticationInfo,
        authentication_token::AuthenticationToken,
    },
    mgt::{
        default_security_manager::DefaultSecurityManager, remember_me_manager::RememberMeManager,
    },
    realm::simple_account_realm::{SimpleAccount, SimpleAccountRealm},
    subject::{
        Subject, principal_collection::PrincipalCollection,
        simple_principal_collection::SimplePrincipalCollection, subject_context::SubjectContext,
        support::default_subject_context::DefaultSubjectContext,
    },
};

struct FixedRememberMe {
    principals: Arc<dyn PrincipalCollection>,
}

impl RememberMeManager for FixedRememberMe {
    fn get_remembered_principals(
        &self,
        _subject_context: &dyn SubjectContext,
    ) -> Option<Arc<dyn PrincipalCollection>> {
        Some(self.principals.clone())
    }

    fn forget_identity(&self, _subject_context: &dyn SubjectContext) {}

    fn on_successful_login(
        &self,
        _subject: &dyn Subject,
        _token: &dyn AuthenticationToken,
        _info: &dyn AuthenticationInfo,
    ) {
    }

    fn on_failed_login(
        &self,
        _subject: &dyn Subject,
        _token: &dyn AuthenticationToken,
        _ae: &AuthenticationError,
    ) {
    }

    fn on_logout(&self, _subject: &dyn Subject) {}
}

fn principals(realm: &str, username: &str) -> Arc<dyn PrincipalCollection> {
    Arc::new(SimplePrincipalCollection::from_primary(
        AnyValue::String(username.to_string()),
        realm,
    ))
}

fn manager_for(
    realm: SimpleAccountRealm,
    principals: Arc<dyn PrincipalCollection>,
) -> DefaultSecurityManager {
    let mut manager = DefaultSecurityManager::from(realm);
    manager.set_remember_me_manager(FixedRememberMe { principals });
    manager
}

#[tokio::test]
async fn an_active_remembered_account_is_accepted() {
    let mut realm = SimpleAccountRealm::with_name("rememberRealm");
    realm.add_account(SimpleAccount::new("root").with_password("secret"));

    let manager = manager_for(realm, principals("rememberRealm", "root"));
    let mut context = DefaultSubjectContext::default();

    manager
        .resolve_principals(&mut context)
        .await
        .expect("the context resolves");

    assert!(
        context
            .resolve_principals()
            .await
            .expect("the context resolves")
            .is_some()
    );
}

#[tokio::test]
async fn a_remembered_disabled_account_is_rejected() {
    let mut realm = SimpleAccountRealm::with_name("rememberRealm");
    realm.add_account(
        SimpleAccount::new("root")
            .with_password("secret")
            .with_disabled(),
    );

    let manager = manager_for(realm, principals("rememberRealm", "root"));
    let mut context = DefaultSubjectContext::default();

    manager
        .resolve_principals(&mut context)
        .await
        .expect("the context resolves");

    assert!(
        context
            .resolve_principals()
            .await
            .expect("the context resolves")
            .is_none()
    );
}

#[tokio::test]
async fn a_remembered_deleted_account_is_rejected() {
    let realm = SimpleAccountRealm::with_name("rememberRealm");

    let manager = manager_for(realm, principals("rememberRealm", "root"));
    let mut context = DefaultSubjectContext::default();

    manager
        .resolve_principals(&mut context)
        .await
        .expect("the context resolves");

    assert!(
        context
            .resolve_principals()
            .await
            .expect("the context resolves")
            .is_none()
    );
}
