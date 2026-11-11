//! Shiro's `WebSecurityAutoConfiguration`: registers a filter proxy and its
//! security manager with a Next Web application context.

use std::collections::HashSet;
use std::sync::Arc;

use next_web_context::{
    ApplicationContext, ApplicationContextExt, SECURITY_FILTERS_SINGLETON_NAME,
};
use next_web_core::env::ConfigurableEnvironment;
use next_web_core::http::filter::HttpFilter;
use next_web_macros::auto_configuration;

use crate::core::authc::pam::authentication_strategy::{
    AtLeastOneSuccessfulStrategy, AuthenticationStrategy,
};
use crate::core::authc::pam::modular_realm_authenticator::ModularRealmAuthenticator;
use crate::core::authz::ModularRealmAuthorizer;
use crate::core::authz::permission::permission_resolver::PermissionResolver;
use crate::core::authz::permission::role_permission_resolver::RolePermissionResolver;
use crate::core::cache::default_cache_manager::DefaultCacheManager;
use crate::core::event::support::default_event_bus::DefaultEventBus;
use crate::core::mgt::default_subject_dao::DefaultSubjectDAO;
use crate::core::mgt::session_storage_evaluator::SessionStorageEvaluator;
use crate::core::realm::Realm;
use crate::core::realm::simple_account_realm::SimpleAccountRealm;
use crate::core::session::mgt::eis::memory_session_dao::MemorySessionDAO;
use crate::core::session::mgt::eis::session_dao::SessionDAO;
use crate::core::session::mgt::session_factory::SessionFactory;
use crate::core::session::mgt::simple_session_factory::SimpleSessionFactory;
use crate::web::config::default_filter_chain_definition::DefaultFilterChainDefinition;
use crate::web::mgt::cookie_remember_me_manager::CookieRememberMeManager;
use crate::web::mgt::default_web_security_manager::DefaultWebSecurityManager;
use crate::web::mgt::default_web_session_storage_evaluator::DefaultWebSessionStorageEvaluator;
use crate::web::mgt::default_web_subject_factory::DefaultWebSubjectFactory;
use crate::web::mgt::web_security_manager::WebSecurityManager;
use crate::web::session::mgt::default_web_session_manager::DefaultWebSessionManager;
use crate::web::{Cookie, SameSite, SimpleCookie};

/// The auto-configuration of the web security layer.
pub struct WebSecurityAutoConfiguration;

#[auto_configuration(
    order = i32::MAX - 200,
    conditional = [Self::application_has_no_security_configuration]
)]
impl WebSecurityAutoConfiguration {
    /// Backs off when the application declares its own v2 configuration or has
    /// installed its own security filters.
    fn application_has_no_security_configuration(ctx: &dyn ApplicationContext) -> bool {
        !ctx.contains_singleton_with_name::<Arc<[Arc<dyn HttpFilter>]>>(
            SECURITY_FILTERS_SINGLETON_NAME,
        )
    }

    #[provider(conditional = [missing_self], order = 10)]
    fn authentication_strategy() -> Arc<dyn AuthenticationStrategy> {
        Arc::new(AtLeastOneSuccessfulStrategy::default())
    }

    #[provider(conditional = [missing_self])]
    fn authenticator(
        authentication_strategy: Arc<dyn AuthenticationStrategy>,
    ) -> ModularRealmAuthenticator {
        ModularRealmAuthenticator::default().with_authentication_strategy(authentication_strategy)
    }

    #[provider(conditional = [missing_self])]
    fn authorizer(
        #[autowired(option)] permission_resolver: Option<Arc<dyn PermissionResolver>>,
        #[autowired(option)] role_permission_resolver: Option<Arc<dyn RolePermissionResolver>>,
    ) -> ModularRealmAuthorizer {
        let mut authorizer = ModularRealmAuthorizer::default();

        if let Some(resolver) = permission_resolver {
            authorizer.set_permission_resolver(resolver);
        }

        if let Some(resolver) = role_permission_resolver {
            authorizer.set_role_permission_resolver(resolver);
        }

        authorizer
    }

    #[provider(conditional = [missing_self])]
    fn session_storage_evaluator() -> Arc<dyn SessionStorageEvaluator> {
        Arc::new(DefaultWebSessionStorageEvaluator::default())
    }

    #[provider(conditional = [missing_self])]
    fn subject_dao(
        session_storage_evaluator: Arc<dyn SessionStorageEvaluator>,
    ) -> DefaultSubjectDAO {
        let mut subject_dao = DefaultSubjectDAO::default();
        subject_dao.set_session_storage_evaluator(session_storage_evaluator);

        subject_dao
    }

    #[provider(conditional = [missing_self])]
    fn subject_factory() -> DefaultWebSubjectFactory {
        DefaultWebSubjectFactory::default()
    }

    #[provider(conditional = [missing_self])]
    fn session_factory() -> Arc<dyn SessionFactory> {
        Arc::new(SimpleSessionFactory::default())
    }

    #[provider(conditional = [missing_self])]
    fn session_dao() -> Arc<dyn SessionDAO> {
        Arc::new(MemorySessionDAO::default())
    }

    #[provider(conditional = [missing_self])]
    fn event_bus() -> DefaultEventBus {
        DefaultEventBus::default()
    }

    #[provider(conditional = [missing_self], order = 200)]
    fn web_security_manager(
        #[autowired(vec)] realms: Vec<Arc<dyn Realm>>,
        #[autowired(vec)] simple_realms: Vec<SimpleAccountRealm>,
        authenticator: ModularRealmAuthenticator,
        authorizer: ModularRealmAuthorizer,
        session_manager: DefaultWebSessionManager,
        event_bus: DefaultEventBus,
        #[autowired(option)] cache_manager: Option<DefaultCacheManager>,
        subject_dao: DefaultSubjectDAO,
        subject_factory: DefaultWebSubjectFactory,
        remember_me_manager: CookieRememberMeManager,
    ) -> Arc<dyn WebSecurityManager> {
        let realms = merge_realms(realms, simple_realms);

        assert!(
            !realms.is_empty(),
            "No security realm is configured. Register an `Arc<dyn Realm>`, a \
             `SimpleAccountRealm`, or a shiro.ini resource."
        );

        let mut security_manager = DefaultWebSecurityManager::from_components(
            authenticator,
            authorizer,
            realms,
            session_manager,
            event_bus,
            cache_manager,
        );

        security_manager.set_subject_dao(subject_dao);
        security_manager.set_subject_factory(subject_factory);
        security_manager.set_remember_me_manager(remember_me_manager);

        Arc::new(security_manager)
    }

    #[provider(conditional = [missing_self])]
    fn session_cookie_template(
        #[autowired(name = "applicationEnvironment")] environment: Arc<dyn ConfigurableEnvironment>,
    ) -> Arc<dyn Cookie> {
        let cookie = build_cookie(
            environment.get_property_or_default(
                "next.security.session_manager.cookie.name",
                DefaultWebSessionManager::DEFAULT_SESSION_ID_NAME,
            ),
            environment
                .get_property("next.security.session_manager.cookie.max_age")
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(SimpleCookie::DEFAULT_MAX_AGE),
            environment.get_property_or_default(
                "next.security.session_manager.cookie.path",
                SimpleCookie::ROOT_PATH,
            ),
            environment
                .get_property("next.security.session_manager.cookie.domain")
                .filter(|v| !v.is_empty()),
            environment
                .get_property("next.security.session_manager.cookie.secure")
                .and_then(|s| s.parse::<bool>().ok())
                .unwrap_or(true),
            environment
                .get_property("next.security.session_manager.cookie.same_site")
                .and_then(|s| s.parse::<SameSite>().ok())
                .unwrap_or(SameSite::Lax),
        );

        Arc::new(cookie)
    }

    #[provider(conditional = [missing_self])]
    fn session_manager(
        #[autowired(name = "applicationEnvironment")] environment: Arc<dyn ConfigurableEnvironment>,
        session_cookie_template: Arc<dyn Cookie>,
        session_factory: Arc<dyn SessionFactory>,
        session_dao: Arc<dyn SessionDAO>,
    ) -> DefaultWebSessionManager {
        let mut web_session_manager = DefaultWebSessionManager::default();
        web_session_manager.set_session_id_cookie_enabled(
            environment
                .get_property("next.security.session_manager.session_id_cookie_enabled")
                .and_then(|s| s.parse::<bool>().ok())
                .unwrap_or(true),
        );
        web_session_manager.set_session_id_url_rewriting_enabled(
            environment
                .get_property("next.security.session_manager.session_id_url_rewriting_enabled")
                .and_then(|s| s.parse::<bool>().ok())
                .unwrap_or(false),
        );
        web_session_manager.set_session_id_cookie(session_cookie_template);

        web_session_manager.set_session_factory(session_factory);
        web_session_manager.set_session_dao(session_dao);
        web_session_manager.set_delete_invalid_sessions(
            environment
                .get_property("next.security.session_manager.delete_invalid_sessions")
                .and_then(|s| s.parse::<bool>().ok())
                .unwrap_or(true),
        );

        web_session_manager
    }

    #[provider(conditional = [missing_self], order = 10)]
    fn remember_me_cookie_template(
        #[autowired(name = "applicationEnvironment")] environment: Arc<dyn ConfigurableEnvironment>,
    ) -> Arc<dyn Cookie> {
        let cookie = build_cookie(
            environment.get_property_or_default(
                "next.security.remember_me_manager.cookie.name",
                CookieRememberMeManager::DEFAULT_REMEMBER_ME_COOKIE_NAME,
            ),
            environment
                .get_property("next.security.remember_me_manager.cookie.max_age")
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(SimpleCookie::ONE_YEAR),
            environment.get_property_or_default(
                "next.security.remember_me_manager.cookie.path",
                SimpleCookie::ROOT_PATH,
            ),
            environment
                .get_property("next.security.remember_me_manager.cookie.domain")
                .filter(|v| !v.is_empty()),
            environment
                .get_property("next.security.remember_me_manager.cookie.secure")
                .and_then(|s| s.parse::<bool>().ok())
                .unwrap_or(true),
            environment
                .get_property("next.security.remember_me_manager.cookie.same_site")
                .and_then(|s| s.parse::<SameSite>().ok())
                .unwrap_or(SameSite::Lax),
        );

        Arc::new(cookie)
    }

    #[provider(conditional = [missing_self], order = 20)]
    fn remember_me_manager(
        remember_me_cookie_template: Arc<dyn Cookie>,
    ) -> CookieRememberMeManager {
        let mut cookie_remember_me_manager = CookieRememberMeManager::default();
        cookie_remember_me_manager.set_cookie(remember_me_cookie_template);

        cookie_remember_me_manager
    }

    #[provider(conditional = [missing_self])]
    fn default_filter_chain_definition(
        #[autowired(name = "applicationEnvironment")] environment: Arc<dyn ConfigurableEnvironment>,
    ) -> DefaultFilterChainDefinition {
        let csrf_enabled = environment
            .get_property("next.security.csrf.enabled")
            .and_then(|value| value.parse::<bool>().ok())
            .unwrap_or(true);

        let chain = if csrf_enabled {
            "csrf, authc"
        } else {
            "authc"
        };

        DefaultFilterChainDefinition::default().add_path_definition("/**", chain)
    }
}

fn merge_realms(
    realms: Vec<Arc<dyn Realm>>,
    simple_realms: Vec<SimpleAccountRealm>,
) -> Vec<Arc<dyn Realm>> {
    let mut names = realms
        .iter()
        .map(|realm| realm.name().to_string())
        .collect::<HashSet<_>>();

    let mut merged = realms;
    for realm in simple_realms {
        if names.insert(realm.name().to_string()) {
            merged.push(Arc::new(realm));
        }
    }

    merged
}

fn build_cookie(
    name: impl Into<String>,
    max_age: i32,
    path: impl Into<String>,
    domain: Option<String>,
    secure: bool,
    same_site: SameSite,
) -> SimpleCookie {
    let mut cookie = SimpleCookie::new(name);
    cookie.set_http_only(true);
    cookie.set_max_age(max_age);
    cookie.set_path(path.into());
    if let Some(domain) = domain {
        cookie.set_domain(domain);
    }
    cookie.set_secure(secure);
    cookie.set_same_site(same_site);

    cookie
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use next_web_core::env::{
        ConfigurableEnvironment, MapPropertySource, StandardEnvironment,
    };
    use next_web_core::util::indexmap::IndexMap;

    use super::WebSecurityAutoConfiguration;

    fn chain_for(environment: Arc<dyn ConfigurableEnvironment>) -> String {
        WebSecurityAutoConfiguration::default_filter_chain_definition(environment)
            .get_filter_chain_map()
            .find(|(path, _)| path.as_ref() == "/**")
            .map(|(_, chain)| chain.to_string())
            .expect("the default definition has a catch-all chain")
    }

    #[test]
    fn the_default_chain_requires_csrf() {
        let environment: Arc<dyn ConfigurableEnvironment> =
            Arc::new(StandardEnvironment::new());

        assert_eq!(chain_for(environment), "csrf, authc");
    }

    #[test]
    fn csrf_can_be_disabled_for_api_only_deployments() {
        let mut environment = StandardEnvironment::new();
        environment.property_sources().add_first(Box::new(
            MapPropertySource::new(
                "csrf-test".to_string(),
                IndexMap::from([("next.security.csrf.enabled".to_string(), "false".to_string())]),
            ),
        ));

        assert_eq!(chain_for(Arc::new(environment)), "authc");
    }
}
