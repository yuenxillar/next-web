//! The authorization path of the v2 tree: what a realm answers, what it refuses,
//! and what it caches.
//!
//! The tests here hold the decisions a production deployment depends on: a check
//! of several permissions refuses when one of them is missing, a cache answers a
//! second check without reading the store again, and an account that cannot log
//! in is refused with the state it is in.

#![cfg(feature = "v2")]

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use next_web_core::any::AnyValue;

use next_web_security::core::{
    authc::{
        AuthenticationError,
        credential::{
            credentials_matcher::CredentialsMatcher,
            simple_credentials_matcher::SimpleCredentialsMatcher,
        },
    },
    authz::{
        authorization_info::AuthorizationInfo, authorizer::Authorizer,
        simple_authorization_info::SimpleAuthorizationInfo,
    },
    cache::default_cache_manager::DefaultCacheManager,
    realm::{
        Realm,
        authenticating_realm::AuthenticatingRealmSupport,
        authorizing_realm::{AuthorizingRealm, AuthorizingRealmSupport},
        simple_account_realm::{SimpleAccount, SimpleAccountRealm},
    },
    subject::{
        principal_collection::PrincipalCollection,
        simple_principal_collection::SimplePrincipalCollection,
    },
};

/// A source of authorization info that counts how often it was asked.
///
/// It stands for the table or the directory behind a realm: the count is what
/// tells whether the cache of the realm answered a check.
struct CountingGrants {
    roles: Vec<String>,
    permissions: Vec<String>,
    reads: AtomicUsize,
}

impl CountingGrants {
    fn new(roles: &[&str], permissions: &[&str]) -> Self {
        Self {
            roles: roles.iter().map(ToString::to_string).collect(),
            permissions: permissions.iter().map(ToString::to_string).collect(),
            reads: AtomicUsize::new(0),
        }
    }

    fn reads(&self) -> usize {
        self.reads.load(Ordering::SeqCst)
    }
}

#[next_web_core::async_trait]
impl AuthenticatingRealmSupport for CountingGrants {
    async fn on_init(&self) {}

    async fn do_get_authentication_info(
        &self,
        _token: &dyn next_web_security::core::authc::authentication_token::AuthenticationToken,
    ) -> Option<Box<dyn next_web_security::core::authc::authentication_info::AuthenticationInfo>>
    {
        None
    }
}

impl AuthorizingRealmSupport for CountingGrants {
    fn do_get_authorization_info(
        &self,
        _principals: &dyn PrincipalCollection,
    ) -> Option<Box<dyn AuthorizationInfo>> {
        self.reads.fetch_add(1, Ordering::SeqCst);

        Some(Box::new(SimpleAuthorizationInfo::new(
            self.roles.clone(),
            self.permissions.clone(),
        )))
    }
}

/// Returns a realm that answers from the given source, without a cache.
fn realm(grants: Arc<CountingGrants>) -> AuthorizingRealm {
    let matcher: Arc<dyn CredentialsMatcher> = Arc::new(SimpleCredentialsMatcher::default());

    AuthorizingRealm::new(None, Some(matcher)).with_authorizing_realm_support(grants)
}

fn principals(name: &str) -> Arc<dyn PrincipalCollection> {
    Arc::new(SimplePrincipalCollection::new(
        [AnyValue::String(name.to_string())],
        "authorizingRealm",
    ))
}

#[test]
fn a_check_of_several_permissions_refuses_when_one_is_missing() {
    // The check of a list is the check an application makes before an operation
    // that needs several rights; a list that answers `Ok` while a right is
    // missing is an authorization hole, not a convenience.
    let grants = Arc::new(CountingGrants::new(&[], &["printer:print"]));
    let realm = realm(grants);
    let principals = principals("root");

    assert!(
        realm
            .check_permissions_from_str(Some(principals.as_ref()), &["printer:print"])
            .is_ok()
    );

    let error = realm
        .check_permissions_from_str(Some(principals.as_ref()), &["printer:print", "user:delete"])
        .expect_err("the account holds no user:delete permission");
    assert!(
        error.message().contains("user:delete"),
        "the refusal names the permission that was missing: {}",
        error.message()
    );
}

#[test]
fn a_check_of_no_permission_asks_for_nothing_and_is_granted() {
    let grants = Arc::new(CountingGrants::new(&[], &["printer:print"]));
    let realm = realm(grants);
    let principals = principals("root");

    assert!(realm.is_permitted_all_from_str(Some(principals.as_ref()), &[]));
    assert!(realm.has_all_roles(Some(principals.as_ref()), &[]));
}

#[test]
fn the_roles_and_the_permissions_of_the_source_answer_the_checks() {
    let grants = Arc::new(CountingGrants::new(&["admin"], &["printer:*"]));
    let realm = realm(grants);
    let principals = principals("root");

    assert!(realm.has_role(Some(principals.as_ref()), "admin"));
    assert!(!realm.has_role(Some(principals.as_ref()), "auditor"));
    assert!(realm.is_permitted_from_str(Some(principals.as_ref()), "printer:print"));
    // A wildcard part covers every value of the part, so `printer:*` also covers
    // a request that names several of them; a permission of another domain is
    // not covered at all.
    assert!(realm.is_permitted_from_str(Some(principals.as_ref()), "printer:query,admin"));
    assert!(!realm.is_permitted_from_str(Some(principals.as_ref()), "user:delete"));

    assert_eq!(
        realm.has_roles(Some(principals.as_ref()), &["admin", "auditor"]),
        vec![true, false]
    );
}

#[test]
fn a_realm_without_a_cache_reads_the_source_on_every_check() {
    let grants = Arc::new(CountingGrants::new(&["admin"], &["printer:print"]));
    let realm = realm(grants.clone());
    let principals = principals("root");

    assert!(realm.has_role(Some(principals.as_ref()), "admin"));
    assert!(realm.has_role(Some(principals.as_ref()), "admin"));

    // No cache manager, no cache: the source is read once per check.
    assert_eq!(grants.reads(), 2);
}

#[test]
fn the_cache_of_the_realm_answers_the_second_check_without_reading_the_source() {
    let grants = Arc::new(CountingGrants::new(&["admin"], &["printer:print"]));
    let matcher: Arc<dyn CredentialsMatcher> = Arc::new(SimpleCredentialsMatcher::default());
    let realm = AuthorizingRealm::new(Some(DefaultCacheManager::default()), Some(matcher))
        .with_authorizing_realm_support(grants.clone());
    let principals = principals("root");

    assert!(realm.has_role(Some(principals.as_ref()), "admin"));
    assert!(realm.is_permitted_from_str(Some(principals.as_ref()), "printer:print"));
    assert!(realm.has_role(Some(principals.as_ref()), "admin"));

    // The first check read the grants and cached them, so the next two were
    // answered by the cache.
    assert_eq!(grants.reads(), 1);
    assert!(realm.get_authorization_cache().is_some());
}

#[test]
fn a_realm_whose_cache_is_turned_off_reads_the_source_again() {
    let grants = Arc::new(CountingGrants::new(&["admin"], &[]));
    let matcher: Arc<dyn CredentialsMatcher> = Arc::new(SimpleCredentialsMatcher::default());
    let mut realm = AuthorizingRealm::new(Some(DefaultCacheManager::default()), Some(matcher))
        .with_authorizing_realm_support(grants.clone());
    realm.set_authorization_caching_enabled(false);
    let principals = principals("root");

    assert!(realm.has_role(Some(principals.as_ref()), "admin"));
    assert!(realm.has_role(Some(principals.as_ref()), "admin"));

    assert_eq!(grants.reads(), 2);
}

#[test]
fn an_account_that_is_disabled_or_locked_is_refused_with_its_state() {
    let mut realm = SimpleAccountRealm::with_name("accountRealm");
    realm.add_account(
        SimpleAccount::new("disabled")
            .with_password("secret")
            .with_disabled(),
    );
    realm.add_account(
        SimpleAccount::new("locked")
            .with_password("secret")
            .with_locked(),
    );
    realm.add_account(
        SimpleAccount::new("expired")
            .with_password("secret")
            .with_credentials_expired(),
    );

    let runtime = tokio::runtime::Runtime::new().expect("a runtime is built");

    runtime.block_on(async {
        use next_web_security::core::authc::{
            authentication_token::AuthenticationToken,
            username_password_token::UsernamePasswordToken,
        };

        let token = |name: &str, password: &str| {
            UsernamePasswordToken::new(name.to_string(), password.to_string(), false, None)
        };

        assert_eq!(
            realm.authenticate(&token("disabled", "secret")).await.err(),
            Some(AuthenticationError::DisabledAccount)
        );
        assert_eq!(
            realm.authenticate(&token("locked", "secret")).await.err(),
            Some(AuthenticationError::AccountLocked)
        );
        assert_eq!(
            realm.authenticate(&token("expired", "secret")).await.err(),
            Some(AuthenticationError::ExpiredCredentials)
        );

        // The state of the account is only told to a caller that knows the
        // password: a wrong one is refused as a wrong one.
        assert_eq!(
            realm.authenticate(&token("locked", "wrong")).await.err(),
            Some(AuthenticationError::InvalidCredentials)
        );
        assert_eq!(
            realm.authenticate(&token("nobody", "secret")).await.err(),
            Some(AuthenticationError::UnknownAccount)
        );

        // The two constants of the token are used through the trait, which is
        // what an authenticator sees.
        let token = token("locked", "secret");
        assert_eq!(token.get_principal().to_string(), "locked");
    });
}
