use std::sync::Arc;

use next_web_core::{env::ConfigurableEnvironment, http::filter::HttpFilter};
use next_web_macros::auto_configuration;

use crate::web::{
    config::default_filter_chain_definition::DefaultFilterChainDefinition,
    filter::mgt::default_filter::DefaultFilter, filter_proxy::FilterProxy,
    filter_proxy_configure::FilterProxyConfigure, mgt::web_security_manager::WebSecurityManager,
};

/// Auto-configuration for the web filter layer.
///
/// Registers the default global filter list and builds the [`FilterProxyConfigure`]
/// that wires together the application environment, the security manager, the global
/// filters, and the user-supplied filter chain definitions.
pub struct WebFilterAutoConfiguration;

#[auto_configuration(order = i32::MAX - 50)]
impl WebFilterAutoConfiguration {
    #[provider(conditional = [missing_self])]
    pub fn global_filters() -> Vec<String> {
        vec![
            DefaultFilter::Headers.name().into(),
            DefaultFilter::InvalidRequest.name().into(),
        ]
    }

    fn filter_proxy_configure(
        environment: Arc<dyn ConfigurableEnvironment>,
        global_filters: Vec<String>,
        default_filter_chain_definition: DefaultFilterChainDefinition,
    ) -> FilterProxyConfigure {
        let mut filter_proxy_configure = FilterProxyConfigure::default();
        filter_proxy_configure.set_login_url(
            environment.get_property_or_default("next.security.login_url", "/login.jsp"),
        );
        filter_proxy_configure
            .set_success_url(environment.get_property_or_default("next.security.success_url", "/"));
        if let Some(unauthorized_url) = environment.get_property("next.security.unauthorized_url") {
            filter_proxy_configure.set_unauthorized_url(unauthorized_url);
        }

        filter_proxy_configure.set_global_filters(global_filters);
        filter_proxy_configure.set_filter_chain_definition_map(
            default_filter_chain_definition
                .get_filter_chain_map()
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        );

        filter_proxy_configure
    }

    #[provider(name = "nextSecurityFilters",conditional = [missing_self])]
    pub fn next_security_filters(
        #[autowired(name = "applicationEnvironment")] environment: Arc<dyn ConfigurableEnvironment>,
        web_security_manager: Arc<dyn WebSecurityManager>,
        global_filters: Vec<String>,
        default_filter_chain_definition: DefaultFilterChainDefinition,
    ) -> Arc<[Arc<dyn HttpFilter>]> {
        let filter_proxy_configure = WebFilterAutoConfiguration::filter_proxy_configure(
            environment,
            global_filters,
            default_filter_chain_definition,
        );

        Arc::from(vec![Arc::new(FilterProxy::with_shared_manager(
            web_security_manager,
            filter_proxy_configure,
        )) as Arc<dyn HttpFilter>])
    }
}
