//! The filter chain of the `v1` tree, declared by a configuration provider.
//!
//! The application does not implement a configurer type: it declares a
//! `#[provider]` of a `#[configuration]` that receives the `HttpSecurity` the
//! framework contributed, applies the rules of the application to it, and
//! returns the chain. The test drives the context the way `NextWebApplication`
//! does, so what is checked is the wiring and not only the builder.

#![cfg(feature = "v1")]

use std::sync::Arc;

use next_web::{
    ConfigurableApplicationContext,
    autoconfigure::web_auto_configuration::WebAutoConfiguration,
    context::{ApplicationContextExt, DefaultApplicationContext},
    core::{
        config::AutoConfiguration,
        env::{ConfigurableEnvironment, MapPropertySource, StandardEnvironment},
    },
    macros::autoconfigure::configuration,
};
use next_web_core::util::indexmap::IndexMap;
use next_web_security::{
    config::{
        authentication::builders::authentication_manager_builder::AuthenticationManagerBuilder,
        security_builder::SecurityBuilder,
        web::{HttpSecurityBuilder, builders::HttpSecurity},
    },
    web::security_filter_chain::SecurityFilterChain,
};

/// The security configuration of the test.
struct TestSecurityConfiguration;

#[configuration]
impl TestSecurityConfiguration {
    /// Builds the chain from the HTTP security of the framework.
    ///
    /// The `&mut` parameter is the HTTP security the auto-configuration of the
    /// crate installed, defaults included; the provider only adds the rules of
    /// the application.
    #[provider]
    fn security_filter_chain(http_security: &mut HttpSecurity) -> Arc<dyn SecurityFilterChain> {
        http_security.authorize_http_requests(|requests| {
            requests.any_request().permit_all();
        });

        Arc::new(http_security.build())
    }
}

/// Builds and configures the context the way `NextWebApplication` does.
async fn start_application() -> DefaultApplicationContext {
    start_application_with_user_properties(IndexMap::new()).await
}

async fn start_application_with_user_properties(
    values: IndexMap<String, String>,
) -> DefaultApplicationContext {
    let mut environment = StandardEnvironment::new();
    if !values.is_empty() {
        environment
            .property_sources()
            .add_first(Box::new(MapPropertySource::new("test".to_string(), values)));
    }

    let mut context = DefaultApplicationContext::default();
    context.set_environment(Arc::new(environment));
    // The refresh reads this back; `NextWebApplication` registers it before the
    // refresh as well.
    context.insert_singleton_with_name(false, "mainAllowOverride");
    context.refresh().expect("the context refreshes");

    let mut auto_configuration = WebAutoConfiguration;
    auto_configuration
        .configure(&mut context)
        .await
        .expect("the application is configured");

    context
}

#[tokio::test]
async fn the_default_user_is_configured_without_user_properties() {
    let context = start_application().await;
    let http_security = context
        .get_singleton_option_with_default_name::<HttpSecurity>()
        .expect("the HTTP security is installed by the configuration of the crate");
    let builder = http_security
        .shared_object::<AuthenticationManagerBuilder>()
        .expect("the HTTP security shares its authentication builder");

    assert!(
        builder.is_configured(),
        "the generated default user is registered when no user properties are set"
    );
}

#[tokio::test]
async fn the_default_user_is_configured_when_only_its_name_is_set() {
    let values = IndexMap::from([("next.security.user.name".to_string(), "operator".to_string())]);
    let context = start_application_with_user_properties(values).await;
    let http_security = context
        .get_singleton_option_with_default_name::<HttpSecurity>()
        .expect("the HTTP security is installed by the configuration of the crate");
    let builder = http_security
        .shared_object::<AuthenticationManagerBuilder>()
        .expect("the HTTP security shares its authentication builder");

    assert!(
        builder.is_configured(),
        "a partially configured user still gets a generated password"
    );
}

#[tokio::test]
async fn a_provider_of_a_configuration_builds_the_filter_chain() {
    let mut context = start_application().await;

    let chains = context.resolve_by_type::<Arc<dyn SecurityFilterChain>>();

    assert_eq!(
        chains.len(),
        1,
        "the chain of the configuration replaces the default one, it does not join it"
    );
    assert!(
        !chains[0].get_filters().is_empty(),
        "the chain carries the filters the framework contributes"
    );
}

#[tokio::test]
async fn the_default_user_of_the_properties_reaches_the_chain() {
    // The user the framework registers from `next.security.user.*` is resolved
    // while the HTTP security is built, which now happens before the
    // configurations of the application. The test is what keeps that order from
    // silently losing the default account.
    let values = IndexMap::from([
        ("next.security.user.name".to_string(), "user".to_string()),
        (
            "next.security.user.password".to_string(),
            "password".to_string(),
        ),
    ]);
    let context = start_application_with_user_properties(values).await;

    let http_security = context
        .get_singleton_option_with_default_name::<HttpSecurity>()
        .expect("the HTTP security is installed by the configuration of the crate");
    let builder = http_security
        .shared_object::<AuthenticationManagerBuilder>()
        .expect("the HTTP security shares its authentication builder");

    assert!(
        builder.is_configured(),
        "the account of the properties is authenticated by the chain"
    );
}
