//! The cost of the authorization path, measured rather than assumed.
//!
//! The tests are ignored by default: they print a number instead of asserting
//! one, because a threshold would depend on the machine that runs the suite. Run
//! them with
//! `cargo test -p next-web-security --features v2-web --test v2_perf -- --ignored --nocapture`
//! to see how many checks a second the tree answers here.

#![cfg(all(feature = "v2", feature = "web"))]

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use next_web_core::any::AnyValue;

use next_web_security::core::{
    authz::{
        authorizer::Authorizer,
        permission::{Permission, wildcard_permission::WildcardPermission},
    },
    realm::simple_account_realm::{SimpleAccount, SimpleAccountRealm},
    subject::{
        principal_collection::PrincipalCollection,
        simple_principal_collection::SimplePrincipalCollection,
    },
};

/// The number of operations a measured loop runs.
const RUNS: u32 = 200_000;

/// Returns how long the loop took, in nanoseconds per operation.
fn per_operation(runs: u32, mut operation: impl FnMut()) -> f64 {
    // One warm-up pass, so the first loop is not measured against a cold cache.
    for _ in 0..(runs / 10).max(1) {
        operation();
    }

    let started = Instant::now();
    for _ in 0..runs {
        operation();
    }
    let elapsed: Duration = started.elapsed();

    elapsed.as_nanos() as f64 / f64::from(runs)
}

fn principals(name: &str) -> Arc<dyn PrincipalCollection> {
    Arc::new(SimplePrincipalCollection::new(
        [AnyValue::String(name.to_string())],
        "perfRealm",
    ))
}

/// An account with a realistic set of grants: a dozen permissions over four
/// domains, which is what a back-office role tends to hold.
fn realm() -> SimpleAccountRealm {
    let mut realm = SimpleAccountRealm::with_name("perfRealm");
    let mut account = SimpleAccount::new("root").with_password("secret");

    for domain in ["invoice", "customer", "report", "setting"] {
        for action in ["read", "write", "approve"] {
            account = account.with_permission(format!("{domain}:{action}"));
        }
    }

    realm.add_account(account.with_role("admin"));
    realm
}

#[test]
#[ignore = "prints a measurement instead of asserting one"]
fn the_cost_of_implying_a_permission_with_and_without_the_parsed_form() {
    let granted = WildcardPermission::new("invoice:*");
    let requested = WildcardPermission::new("invoice:read");

    // The comparison the tree makes today: the requested permission is its own
    // value, so the granted one reads the parts the request already parsed.
    let fast = per_operation(RUNS, || {
        assert!(granted.implies(&requested));
    });

    // The comparison it made before: the requested permission was turned back
    // into a string and parsed again on every comparison, for every grant.
    let slow = per_operation(RUNS, || {
        let reparsed = WildcardPermission::new(requested.identifier());
        assert!(granted.implies(&reparsed));
    });

    println!("implies, parsed form reused : {fast:.1} ns/check");
    println!("implies, request re-parsed  : {slow:.1} ns/check");
    println!("ratio                       : {:.2}x", slow / fast);
}

#[test]
#[ignore = "prints a measurement instead of asserting one"]
fn the_cost_of_resolving_the_grants_of_an_account_once_and_twice() {
    use next_web_security::core::authz::{
        authorization_info::AuthorizationInfo,
        permission::{
            permission_resolver::PermissionResolver,
            wildcard_permission_resolver::WildcardPermissionResolver,
        },
        simple_authorization_info::SimpleAuthorizationInfo,
    };

    let info = SimpleAuthorizationInfo::new(
        ["admin".to_string()],
        (0..12).map(|index| format!("invoice:{index}")),
    );
    let resolver = WildcardPermissionResolver::default();
    // The account holds `invoice:0` through `invoice:11`, so the request below is
    // the last one of them: a check reads every grant before it finds it.
    let requested = WildcardPermission::new("invoice:11");

    // The path the tree takes: every string permission is resolved once, and each
    // resolved permission is compared against the request.
    let once = per_operation(100_000, || {
        let grants: Vec<_> = info
            .get_permissions()
            .iter()
            .map(|grant| resolver.resolve_permission(grant))
            .collect();

        assert!(grants.iter().any(|grant| grant.implies(&requested)));
    });

    // The path it took before: the realm resolved the same strings a second time
    // for the grants that were already resolved, so every check parsed 24
    // permissions where it needs 12.
    let strings = info.get_permissions();
    let twice = per_operation(100_000, || {
        let mut grants: Vec<_> = strings
            .iter()
            .map(|grant| resolver.resolve_permission(grant))
            .collect();
        grants.extend(
            strings
                .iter()
                .map(|grant| resolver.resolve_permission(grant)),
        );

        assert!(grants.iter().any(|grant| grant.implies(&requested)));
    });

    println!("12 grants, resolved once    : {once:.1} ns/check");
    println!("12 grants, resolved twice   : {twice:.1} ns/check");
    println!("ratio                       : {:.2}x", twice / once);
}

#[test]
#[ignore = "prints a measurement instead of asserting one"]
fn the_cost_of_a_realm_permission_check_without_a_cache() {
    let realm = realm();
    let principals = principals("root");
    let permission = WildcardPermission::new("invoice:approve");

    let nanos = per_operation(100_000, || {
        assert!(realm.is_permitted(Some(principals.as_ref()), &permission));
    });

    println!("realm.is_permitted (12 grants): {nanos:.1} ns/check");
    println!("checks per second             : {:.0}", 1e9 / nanos);
}

#[test]
#[ignore = "prints a measurement instead of asserting one"]
fn the_cost_of_resolving_the_chain_of_a_request() {
    use axum::{body::Body, http::Request};
    use next_web_core::{
        async_trait,
        http::{
            HttpResponse,
            filter::{FilterError, HttpFilterChain},
        },
    };

    use next_web_security::web::filter::mgt::{
        default_filter::DefaultFilter, default_filter_chain_manager::DefaultFilterChainManager,
        filter_chain_manager::FilterChainManager,
        path_matching_filter_chain_resolver::PathMatchingFilterChainResolver,
    };

    /// The end of every chain: the application itself.
    #[derive(Clone)]
    struct Terminal;

    #[async_trait]
    impl HttpFilterChain for Terminal {
        async fn do_filter(
            &self,
            _request: &mut dyn next_web_core::http::HttpRequest,
            _response: &mut dyn HttpResponse,
        ) -> Result<(), FilterError> {
            Ok(())
        }
    }

    const CHAINS: usize = 16;

    let mut manager = DefaultFilterChainManager::default();
    manager.add_filter(
        "anon",
        DefaultFilter::from_str("anon")
            .expect("`anon` is a name of the port")
            .new_instance(),
        true,
    );

    // The request matches the last chain, so the resolver compares every pattern
    // before it finds the one that serves the request.
    for index in 0..CHAINS {
        manager.create_chain(format!("/section{index}/**"), "anon".to_string());
    }
    let resolver = PathMatchingFilterChainResolver::new(manager);
    let terminal = Terminal;

    let request = Request::builder()
        .uri(format!("/section{}/orders", CHAINS - 1))
        .body(Body::empty())
        .expect("the request builds");
    let response = axum::response::Response::default();

    let nanos = per_operation(100_000, || {
        assert!(resolver.get_chain(&request, &response, &terminal).is_some());
    });

    println!("resolve a request over {CHAINS} chains: {nanos:.1} ns/request");
}
