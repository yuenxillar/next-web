//! The startup checks of the `v2` web security auto-configuration.

#![cfg(all(feature = "v2", feature = "web"))]

use std::sync::Arc;

use next_web::{
    ConfigurableApplicationContext,
    autoconfigure::web_auto_configuration::WebAutoConfiguration,
    context::{ApplicationContextExt, DefaultApplicationContext},
    core::{
        config::AutoConfiguration,
        env::{ConfigurableEnvironment, MapPropertySource, StandardEnvironment},
        http::filter::HttpFilter,
    },
};
use next_web_context::SECURITY_FILTERS_SINGLETON_NAME;
use next_web_core::util::indexmap::IndexMap;
use next_web_security::{
    core::{
        realm::{
            Realm,
            simple_account_realm::{SimpleAccount, SimpleAccountRealm},
        },
    },
    web::{
        autoconfigure::{
            SecurityAutoConfiguration, WebFilterAutoConfiguration, WebSecurityAutoConfiguration,
        },
        mgt::{
            default_web_security_manager::DefaultWebSecurityManager,
            web_security_manager::WebSecurityManager,
        },
    },
};

/// Builds a context with the given properties, the way `NextWebApplication` does.
fn context_with(properties: &[(&str, &str)]) -> DefaultApplicationContext {
    // These types are named so the linker keeps the inventory of the security
    // auto-configurations in this test binary.
    let _ = std::any::type_name::<SecurityAutoConfiguration>();
    let _ = std::any::type_name::<WebSecurityAutoConfiguration>();
    let _ = std::any::type_name::<WebFilterAutoConfiguration>();

    let mut environment = StandardEnvironment::new();
    if !properties.is_empty() {
        let values = properties
            .iter()
            .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
            .collect::<IndexMap<_, _>>();
        environment
            .property_sources()
            .add_first(Box::new(MapPropertySource::new("test".to_string(), values)));
    }

    let mut context = DefaultApplicationContext::default();
    context.set_environment(Arc::new(environment));
    context.insert_singleton_with_name(false, "mainAllowOverride");
    context.refresh().expect("the context refreshes");

    context
}

#[tokio::test]
#[should_panic(expected = "No security realm is configured")]
async fn a_configuration_without_a_realm_stops_the_startup() {
    let mut context = context_with(&[]);

    WebAutoConfiguration
        .configure(&mut context)
        .await
        .expect("the application is configured");
}

#[tokio::test]
async fn a_declared_realm_installs_the_security_filters() {
    let mut context = context_with(&[]);

    let mut realm = SimpleAccountRealm::with_name("startupRealm");
    realm.add_account(SimpleAccount::new("root").with_password("secret"));
    context.insert_singleton_with_name(
        Arc::new(realm) as Arc<dyn Realm>,
        "startupRealm",
    );

    WebAutoConfiguration
        .configure(&mut context)
        .await
        .expect("the application is configured with a realm");

    assert!(
        context
            .get_singleton_option_with_name::<Arc<[Arc<dyn HttpFilter>]>>(
                SECURITY_FILTERS_SINGLETON_NAME,
            )
            .is_some(),
        "the auto-configuration installs the filter proxy"
    );
}

#[tokio::test]
#[should_panic(expected = "No security realm is configured")]
async fn a_custom_manager_without_a_realm_still_stops_the_startup() {
    let mut context = context_with(&[]);
    let manager: Arc<dyn WebSecurityManager> = Arc::new(DefaultWebSecurityManager::default());
    context.insert_singleton_with_name(manager, "webSecurityManager");

    WebAutoConfiguration
        .configure(&mut context)
        .await
        .expect("the application is configured");
}

#[tokio::test]
async fn a_custom_manager_with_a_realm_starts_the_application() {
    let mut context = context_with(&[]);
    let manager: Arc<dyn WebSecurityManager> = Arc::new(DefaultWebSecurityManager::default());
    context.insert_singleton_with_name(manager, "webSecurityManager");

    let mut realm = SimpleAccountRealm::with_name("customManagerRealm");
    realm.add_account(SimpleAccount::new("root").with_password("secret"));
    context.insert_singleton_with_name(Arc::new(realm) as Arc<dyn Realm>, "customManagerRealm");

    WebAutoConfiguration
        .configure(&mut context)
        .await
        .expect("the application is configured");

    assert!(
        context
            .get_singleton_option_with_name::<Arc<[Arc<dyn HttpFilter>]>>(
                SECURITY_FILTERS_SINGLETON_NAME,
            )
            .is_some(),
        "the filter proxy is installed around the custom manager"
    );
}

#[tokio::test]
async fn a_concrete_simple_account_realm_is_collected_by_the_manager() {
    let mut context = context_with(&[]);

    let mut realm = SimpleAccountRealm::with_name("concreteRealm");
    realm.add_account(SimpleAccount::new("root").with_password("secret"));
    context.insert_singleton_with_name(realm, "concreteRealm");

    WebAutoConfiguration
        .configure(&mut context)
        .await
        .expect("the application is configured");

    assert!(
        context
            .get_singleton_option_with_name::<Arc<[Arc<dyn HttpFilter>]>>(
                SECURITY_FILTERS_SINGLETON_NAME,
            )
            .is_some(),
        "the auto-configuration installs the filter proxy"
    );
}
