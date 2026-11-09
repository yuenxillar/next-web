//! The auto-configuration of the `v2` security tree of `next-web-security`.
//!
//! The application declares a [`V2WebSecurityAutoConfiguration`] as a
//! singleton; the auto-configuration of the tree installs its filter proxy and
//! its manager in the context during the auto-configuration phase, which is what
//! makes the web layer of the framework run it. No call to `register` is made by
//! the application.

use std::sync::{Arc, Mutex};

use next_web::{
    ConfigurableApplicationContext,
    autoconfigure::web_auto_configuration::WebAutoConfiguration,
    context::{ApplicationContextExt, DefaultApplicationContext},
    core::{config::AutoConfiguration, env::StandardEnvironment, http::filter::HttpFilter},
    macros::bind::singleton,
};
use next_web_context::SECURITY_FILTERS_SINGLETON_NAME;
use next_web_core::{
    Named, async_trait,
    http::{
        HttpRequest, HttpResponse,
        filter::{FilterError, HttpFilterChain},
    },
    util::indexmap::IndexMap,
};
use next_web_security::{
    core::realm::simple_account_realm::{SimpleAccount, SimpleAccountRealm},
    web::{
        autoconfigure::{V2_WEB_SECURITY_MANAGER_SINGLETON_NAME, V2WebSecurityAutoConfiguration},
        filter_proxy_configure::FilterProxyConfigure,
        mgt::{
            default_web_security_manager::DefaultWebSecurityManager,
            web_security_manager::WebSecurityManager,
        },
    },
};

/// Serializes the tests, which share the providers of this binary.
static TEST_LOCK: Mutex<()> = Mutex::new(());

/// The v2 security configuration the application declares. The auto-configuration
/// of the tree finds it and installs the proxy in the context.
#[singleton]
fn security_configuration() -> V2WebSecurityAutoConfiguration {
    let mut realm = SimpleAccountRealm::with_name("autoConfigurationRealm");
    realm.add_account(SimpleAccount::new("root").with_password("secret"));

    let mut chains = IndexMap::new();
    chains.insert("/login.jsp".to_string(), "authc".to_string());
    chains.insert("/admin/**".to_string(), "roles[admin]".to_string());
    chains.insert("/**".to_string(), "anon".to_string());

    let mut configure = FilterProxyConfigure::default();
    configure.set_login_url("/login.jsp");
    configure.set_success_url("/home");
    configure.set_unauthorized_url("/forbidden");
    configure.set_filter_chain_definition_map(chains);

    V2WebSecurityAutoConfiguration::with_shared_manager(
        Arc::new(DefaultWebSecurityManager::from(realm)) as Arc<dyn WebSecurityManager>,
        configure,
    )
}

/// A filter the application installs itself, used by the back-off test.
#[derive(Clone)]
struct ApplicationFilter;

impl Named for ApplicationFilter {
    fn name(&self) -> &str {
        "applicationFilter"
    }
}

#[async_trait]
impl HttpFilter for ApplicationFilter {
    async fn do_filter(
        &self,
        _request: &mut dyn HttpRequest,
        _response: &mut dyn HttpResponse,
        _filter_chain: &dyn HttpFilterChain,
    ) -> Result<(), FilterError> {
        Ok(())
    }
}

/// Builds and configures the context the way `NextWebApplication` does.
async fn start_application() -> DefaultApplicationContext {
    let mut context = DefaultApplicationContext::default();
    context.set_environment(Arc::new(StandardEnvironment::new()));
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
async fn the_declared_v2_configuration_is_installed_by_the_auto_configuration() {
    let _test = TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    let context = start_application().await;

    // The auto-configuration resolved the configuration the application
    // declared, without the application calling `register`.
    let filters = context
        .get_singleton_option_with_name::<Arc<[Arc<dyn HttpFilter>]>>(
            SECURITY_FILTERS_SINGLETON_NAME,
        )
        .expect("the auto-configuration installed the security filters");
    assert_eq!(filters.len(), 1, "the proxy is the one filter of the pool");

    assert!(
        context
            .get_singleton_option_with_name::<Arc<dyn WebSecurityManager>>(
                V2_WEB_SECURITY_MANAGER_SINGLETON_NAME,
            )
            .is_some(),
        "the manager of the configuration is registered for the injector"
    );

    assert!(
        context
            .get_singleton_option_with_default_name::<V2WebSecurityAutoConfiguration>()
            .is_some(),
        "the configuration itself is a singleton of the context"
    );
}

#[tokio::test]
async fn the_auto_configuration_keeps_the_filters_the_application_installed() {
    let _test = TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    let mut context = DefaultApplicationContext::default();
    context.set_environment(Arc::new(StandardEnvironment::new()));
    context.insert_singleton_with_name(false, "mainAllowOverride");

    // The application installs its own security filters before the
    // auto-configuration runs.
    let application_filter: Arc<dyn HttpFilter> = Arc::new(ApplicationFilter);
    let filters: Arc<[Arc<dyn HttpFilter>]> = Arc::from(vec![Arc::clone(&application_filter)]);
    context.insert_singleton_with_name(filters, SECURITY_FILTERS_SINGLETON_NAME);

    context.refresh().expect("the context refreshes");

    let mut auto_configuration = WebAutoConfiguration;
    auto_configuration
        .configure(&mut context)
        .await
        .expect("the application is configured");

    let filters = context
        .get_singleton_option_with_name::<Arc<[Arc<dyn HttpFilter>]>>(
            SECURITY_FILTERS_SINGLETON_NAME,
        )
        .expect("the application's filters are still registered");

    assert_eq!(filters.len(), 1);
    assert!(
        Arc::ptr_eq(&filters[0], &application_filter),
        "the auto-configuration did not replace the filter the application installed"
    );
}
