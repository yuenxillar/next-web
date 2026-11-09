//! The startup check of the `v2` web security auto-configuration.
//!
//! An application that depends on `next-web-security` and declares no security
//! configuration serves without security filters. The auto-configuration says so
//! with a warning; an application that sets `next.security.required=true` turns
//! that mistake into a startup failure.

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
use next_web_security::web::autoconfigure::V2WebSecurityAutoConfiguration;

/// Builds a context with the given property, the way `NextWebApplication` does.
fn context_with(properties: &[(&str, &str)]) -> DefaultApplicationContext {
    // The provider of the auto-configuration is registered by the inventory of
    // `next-web-security`; naming a type of the crate makes the linker keep it,
    // so the provider runs in this test binary as it does in an application.
    let _ = std::any::type_name::<V2WebSecurityAutoConfiguration>();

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
async fn a_required_configuration_that_is_missing_stops_the_startup() {
    let mut context = context_with(&[("next.security.required", "true")]);
    let environment = context
        .get_singleton_option_with_name::<Arc<dyn ConfigurableEnvironment>>(
            next_web_context::APPLICATION_ENVIRONMENT_SINGLETON_NAME,
        )
        .expect("the environment is registered");
    assert_eq!(
        environment
            .get_property("next.security.required")
            .as_deref(),
        Some("true"),
        "the test property is visible in the environment"
    );

    let error = WebAutoConfiguration
        .configure(&mut context)
        .await
        .expect_err("the required security configuration is missing");

    assert!(
        error.to_string().contains("next.security.required"),
        "the failure names the property: {error}"
    );
}

#[tokio::test]
async fn a_missing_configuration_is_only_a_warning_by_default() {
    let mut context = context_with(&[]);

    WebAutoConfiguration
        .configure(&mut context)
        .await
        .expect("the application starts without a v2 security configuration");

    assert!(
        context
            .get_singleton_option_with_name::<Arc<[Arc<dyn HttpFilter>]>>(
                SECURITY_FILTERS_SINGLETON_NAME,
            )
            .is_none(),
        "no security filter is installed without a configuration"
    );
}
