//! Shiro's `WebSecurityAutoConfiguration`: registers a filter proxy and its
//! security manager with a Next Web application context.

use std::error::Error;
use std::sync::Arc;

use next_web_context::{
    APPLICATION_ENVIRONMENT_SINGLETON_NAME, ApplicationContext, ApplicationContextExt,
    SECURITY_FILTERS_SINGLETON_NAME,
};
use next_web_core::env::ConfigurableEnvironment;
use next_web_core::http::filter::HttpFilter;
use next_web_core::{Ordered, async_trait, config::AutoConfiguration};
use next_web_macros::singleton;
use tracing::{debug, info, warn};

use crate::web::{
    filter_proxy::FilterProxy, filter_proxy_configure::FilterProxyConfigure,
    mgt::web_security_manager::WebSecurityManager,
};

/// The name under which this configuration registers its web security manager.
pub const V2_WEB_SECURITY_MANAGER_SINGLETON_NAME: &str = "v2WebSecurityManager";

/// Registers a v2 filter proxy and manager with a Next Web application context.
///
/// The Next Web filter layer runs the registered proxy before Axum routes. The
/// proxy binds the request's authenticated subject, and [`crate::web::extract::CurrentSubject`]
/// exposes it to Axum route handlers.
#[derive(Clone)]
pub struct V2WebSecurityAutoConfiguration {
    security_manager: Arc<dyn WebSecurityManager>,
    filter_proxy: Arc<FilterProxy>,
}

impl V2WebSecurityAutoConfiguration {
    /// Builds the v2 web security components and keeps their manager shared.
    pub fn new<S>(security_manager: S, configure: FilterProxyConfigure) -> Self
    where
        S: WebSecurityManager + 'static,
    {
        Self::with_shared_manager(Arc::new(security_manager), configure)
    }

    /// Builds the v2 web security components from a shared manager.
    pub fn with_shared_manager(
        security_manager: Arc<dyn WebSecurityManager>,
        configure: FilterProxyConfigure,
    ) -> Self {
        let filter_proxy = Arc::new(FilterProxy::with_shared_manager(
            security_manager.clone(),
            configure,
        ));

        Self {
            security_manager,
            filter_proxy,
        }
    }

    /// Registers this configuration, the manager, and its security filter in
    /// the application context. Call this while building the application's
    /// router; Next Web installs the filter layer from the registered context.
    pub fn register<C>(&self, context: &mut C)
    where
        C: ApplicationContext + ?Sized,
    {
        let filter: Arc<dyn HttpFilter> = self.filter_proxy.clone();
        let filters: Arc<[Arc<dyn HttpFilter>]> = Arc::from(vec![filter]);

        context.insert_singleton_with_name(filters, SECURITY_FILTERS_SINGLETON_NAME);
        context.insert_singleton_with_name(
            self.security_manager.clone(),
            V2_WEB_SECURITY_MANAGER_SINGLETON_NAME,
        );
        context.insert_singleton_with_default_name(self.clone());
    }

    /// Returns the manager registered in the context.
    pub fn security_manager(&self) -> &Arc<dyn WebSecurityManager> {
        &self.security_manager
    }

    /// Returns the filter proxy installed in the application context.
    pub fn filter_proxy(&self) -> &Arc<FilterProxy> {
        &self.filter_proxy
    }
}

/// The auto-configuration that installs a [`V2WebSecurityAutoConfiguration`]
/// the application declares as a singleton.
///
/// An application declares its security configuration as a provider:
///
/// ```ignore
/// #[singleton]
/// fn security() -> V2WebSecurityAutoConfiguration {
///     // the realm, the manager, the chains, and the URLs of the application
/// }
/// ```
///
/// The provider is applied after the configuration classes of the application,
/// so the realm and the chain definitions are complete when it runs. It
/// registers the filter proxy and the manager under the names the web layer of
/// the framework looks for, and it leaves the security filters alone when the
/// application already installed its own under
/// [`SECURITY_FILTERS_SINGLETON_NAME`].
#[singleton(binds = [Self::into_auto_configuration])]
#[derive(Clone)]
pub struct V2WebSecurityAutoConfigurationProvider;

impl V2WebSecurityAutoConfigurationProvider {
    /// Hands the provider to the context as an auto-configuration.
    #[must_use]
    pub fn into_auto_configuration(self) -> Box<dyn AutoConfiguration> {
        Box::new(self)
    }
}

/// Returns whether the environment requires v2 web security to be configured.
///
/// The property is `next.security.required`; it defaults to `false`, so an
/// application without the property keeps the warning the auto-configuration
/// writes when no configuration is declared.
fn security_is_required(ctx: &dyn ApplicationContext) -> bool {
    let Some(environment) = ctx.get_singleton_option_with_name::<Arc<dyn ConfigurableEnvironment>>(
        APPLICATION_ENVIRONMENT_SINGLETON_NAME,
    ) else {
        return false;
    };

    environment
        .get_property("next.security.required")
        .map(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "true" | "1" | "yes" | "on"
            )
        })
        .unwrap_or(false)
}

#[async_trait]
impl AutoConfiguration for V2WebSecurityAutoConfigurationProvider {
    async fn configure(&mut self, ctx: &mut dyn ApplicationContext) -> Result<(), Box<dyn Error>> {
        // The application may not declare a v2 security configuration at all,
        // in which case the auto-configuration has nothing to install. A
        // provider of the application is registered under a name of its own, so
        // the configurations are resolved by type rather than by name.
        let mut configurations = ctx.resolve_by_type::<V2WebSecurityAutoConfiguration>();
        if configurations.len() > 1 {
            warn!(
                count = configurations.len(),
                "the application declares more than one v2 web security configuration; the first \
                 one is installed"
            );
        }

        let Some(configuration) = configurations.drain(..).next() else {
            // A v2-web application that never declares a configuration serves
            // without security filters. That is sometimes deliberate 鈥?the
            // application registers the proxy itself from its router 鈥?and
            // sometimes a mistake, so the startup says so. An application that
            // wants the mistake to stop the startup sets
            // `next.security.required=true`.
            if security_is_required(ctx) {
                return Err(
                    "the application sets next.security.required=true but declares no \
                     V2WebSecurityAutoConfiguration; declare one as a singleton or remove the \
                     property"
                        .into(),
                );
            }

            warn!(
                "the application declares no v2 web security configuration; the v2 security \
                 filters are not installed. Declare a V2WebSecurityAutoConfiguration singleton, \
                 or set next.security.required=true to fail the startup instead. If the \
                 application registers the proxy manually from its router, this warning is \
                 expected"
            );
            return Ok(());
        };

        configuration.register(ctx);
        info!("the v2 web security configuration is installed");

        Ok(())
    }

    fn matches(&self, ctx: &dyn ApplicationContext) -> bool {
        // An application that installed its own security filters keeps them: the
        // auto-configuration must not replace the filter list it was given.
        let installed = ctx.contains_singleton_with_name::<Arc<[Arc<dyn HttpFilter>]>>(
            SECURITY_FILTERS_SINGLETON_NAME,
        );

        if installed {
            debug!(
                "the application installed its own security filters; the v2 web security \
                 auto-configuration is skipped"
            );
        }

        !installed
    }
}

impl Ordered for V2WebSecurityAutoConfigurationProvider {
    fn order(&self) -> i32 {
        // The proxy is built after the configurations of the application and
        // after the other auto-configurations that may contribute a realm or a
        // manager.
        i32::MAX - 10
    }
}
