//! The filters the port registers under the names a chain definition uses: Apache
//! Shiro's `DefaultFilter` enum.
//!
//! A definition names a filter with the word in front of its brackets — `authc`,
//! `roles[admin]` — and this enum turns the word into the filter, the name it is
//! registered under, and the instance a chain runs.

use next_web_core::{Named, Required, http::filter::HttpFilter};

use crate::web::filter::{
    advice_filter::AdviceFilterExt,
    authc::{
        anonymous_filter::AnonymousFilter,
        basic_http_authentication_filter::BasicHttpAuthenticationFilter,
        bearer_http_authentication_filter::BearerHttpAuthenticationFilter,
        form_authentication_filter::FormAuthenticationFilter, logout_filter::LogoutFilter,
        user_filter::UserFilter,
    },
    authz::{
        http_method_permission_filter::HttpMethodPermissionFilter, ip_filter::IpFilter,
        no_access_filter::NoAccessFilter,
        permissions_authorization_filter::PermissionsAuthorizationFilter, port_filter::PortFilter,
        roles_authorization_filter::RolesAuthorizationFilter, ssl_filter::SslFilter,
    },
    csrf_filter::CsrfFilter,
    invalid_request_filter::InvalidRequestFilter,
    once_per_request_filter::{HttpFilterWrapper, OncePerRequestFilter},
    path_config_processor::PathConfigProcessor,
    path_matching_filter::{PathMatchingFilter, PathMatchingFilterExt},
    security_headers_filter::SecurityHeadersFilter,
    session::no_session_creation_filter::NoSessionCreationFilter,
};

/// The filters a chain definition can name.
///
/// Apache Shiro's `DefaultFilter`, one variant per name the port knows. The name of
/// a variant is the word a definition uses — see [`Self::name`] — and the filter it
/// stands for is the one [`Self::new_instance`] creates.
///
/// The `Default` implementation yields [`Self::InvalidRequest`]; no chain gets that
/// filter unless its definition names `invalidRequest`.
#[derive(Clone, Default)]
pub enum DefaultFilter {
    /// The `anon` filter: admits every request. Built on
    /// [`AnonymousFilter`].
    Anon,
    /// The `authc` filter: authenticates the submission of a login form. Built on
    /// [`FormAuthenticationFilter`].
    Authc,
    /// The `authcBasic` filter: authenticates Basic credentials. Built on
    /// [`BasicHttpAuthenticationFilter`].
    AuthcBasic,
    /// The `authcBearer` filter: authenticates a bearer token. Built on
    /// [`BearerHttpAuthenticationFilter`].
    AuthcBearer,
    /// The `ip` filter: decides by the client address. Built on [`IpFilter`].
    Ip,
    /// The `logout` filter: ends the session and redirects. Built on
    /// [`LogoutFilter`].
    Logout,
    /// The `noSessionCreation` filter: forbids the creation of a session. Built on
    /// [`NoSessionCreationFilter`].
    NoSessionCreation,
    /// The `noAccess` filter: refuses every request with `403`. Built on
    /// [`NoAccessFilter`].
    NoAccess,
    /// The `perms[...]` filter: requires the permissions in brackets. Built on
    /// [`PermissionsAuthorizationFilter`].
    Perms,
    /// The `port[...]` filter: requires the request on the port in brackets. Built
    /// on [`PortFilter`].
    Port,
    /// The `rest[...]` filter: derives the action of a permission from the HTTP
    /// method. Built on [`HttpMethodPermissionFilter`].
    Rest,
    /// The `roles[...]` filter: requires the roles in brackets. Built on
    /// [`RolesAuthorizationFilter`].
    Roles,
    /// The `ssl` filter: requires a secure request on the HTTPS port. Built on
    /// [`SslFilter`].
    SsL,
    /// The `user` filter: requires a subject the application knows. Built on
    /// [`UserFilter`].
    User,
    /// The `csrf` filter: requires the token of the session on a request that
    /// changes state. Built on [`CsrfFilter`].
    ///
    /// Apache Shiro has no CSRF filter; the name is an addition of this port and is
    /// never part of a default chain, so an application asks for it explicitly.
    Csrf,
    /// The `headers` filter: writes the security headers of the application.
    /// Built on [`SecurityHeadersFilter`].
    Headers,
    /// The `invalidRequest` filter: refuses a malformed path. Built on
    /// [`InvalidRequestFilter`].
    #[default]
    InvalidRequest,
}

impl DefaultFilter {
    /// Creates the filter this variant stands for, with its default settings.
    ///
    /// The filter is wrapped for a chain and carries no path configuration, so it
    /// passes every request of the chain it is added to through: a filter created
    /// this way enforces nothing until a path is processed on it. The filter is not
    /// added to any chain here.
    pub fn new_instance(self) -> Box<dyn HttpFilter> {
        match self {
            DefaultFilter::Anon => Self::wapper::<AnonymousFilter>(),
            DefaultFilter::Authc => Self::wapper::<FormAuthenticationFilter>(),
            DefaultFilter::AuthcBasic => Self::wapper::<BasicHttpAuthenticationFilter>(),
            DefaultFilter::AuthcBearer => Self::wapper::<BearerHttpAuthenticationFilter>(),
            DefaultFilter::Ip => Self::wapper::<IpFilter>(),
            DefaultFilter::Logout => Self::wapper::<LogoutFilter>(),
            DefaultFilter::NoSessionCreation => Self::wapper::<NoSessionCreationFilter>(),
            DefaultFilter::NoAccess => Self::wapper::<NoAccessFilter>(),
            DefaultFilter::Perms => Self::wapper::<PermissionsAuthorizationFilter>(),
            DefaultFilter::Port => Self::wapper::<PortFilter>(),
            DefaultFilter::Rest => Self::wapper::<HttpMethodPermissionFilter>(),
            DefaultFilter::Roles => Self::wapper::<RolesAuthorizationFilter>(),
            DefaultFilter::SsL => Self::wapper::<SslFilter>(),
            DefaultFilter::User => Self::wapper::<UserFilter>(),
            DefaultFilter::Csrf => Self::wapper::<CsrfFilter>(),
            DefaultFilter::Headers => Self::wapper::<SecurityHeadersFilter>(),
            DefaultFilter::InvalidRequest => Self::wapper::<InvalidRequestFilter>(),
        }
    }

    /// Creates the filter of a name for one path, with the configuration of that
    /// path.
    ///
    /// This is what a chain runs: a fresh filter that knows the path of the chain
    /// and the text in the brackets, so the same name in two chains protects each
    /// chain with its own requirement. The `logout` filter takes no configuration,
    /// so its brackets are ignored.
    ///
    /// Returns [`None`] for a name the port does not know, which is what a typo in
    /// a chain definition produces.
    ///
    /// # Arguments
    ///
    /// * `name` - The name of the filter, as the definition spells it.
    /// * `path` - The path pattern of the chain.
    /// * `config` - The configuration in the brackets, or [`None`] for none.
    pub fn new_instance_and_process_path_config(
        name: impl AsRef<str>,
        path: &str,
        config: Option<&str>,
    ) -> Option<Box<dyn HttpFilter>> {
        if let Some(filter) = Self::from_str(name.as_ref()) {
            let filter = match filter {
                DefaultFilter::Anon => Self::defalt_instance::<AnonymousFilter>(path, config),
                DefaultFilter::Authc => {
                    Self::defalt_instance::<FormAuthenticationFilter>(path, config)
                }
                DefaultFilter::AuthcBasic => {
                    Self::defalt_instance::<BasicHttpAuthenticationFilter>(path, config)
                }
                DefaultFilter::AuthcBearer => {
                    Self::defalt_instance::<BearerHttpAuthenticationFilter>(path, config)
                }
                DefaultFilter::Ip => Self::defalt_instance::<IpFilter>(path, config),
                DefaultFilter::Logout => Self::wapper::<LogoutFilter>(),
                DefaultFilter::NoSessionCreation => {
                    Self::defalt_instance::<NoSessionCreationFilter>(path, config)
                }
                DefaultFilter::NoAccess => Self::defalt_instance::<NoAccessFilter>(path, config),
                DefaultFilter::Perms => {
                    Self::defalt_instance::<PermissionsAuthorizationFilter>(path, config)
                }
                DefaultFilter::Port => Self::defalt_instance::<PortFilter>(path, config),
                DefaultFilter::Rest => {
                    Self::defalt_instance::<HttpMethodPermissionFilter>(path, config)
                }
                DefaultFilter::Roles => {
                    Self::defalt_instance::<RolesAuthorizationFilter>(path, config)
                }
                DefaultFilter::SsL => Self::defalt_instance::<SslFilter>(path, config),
                DefaultFilter::User => Self::defalt_instance::<UserFilter>(path, config),
                DefaultFilter::Csrf => Self::defalt_instance::<CsrfFilter>(path, config),
                DefaultFilter::Headers => {
                    Self::defalt_instance::<SecurityHeadersFilter>(path, config)
                }
                DefaultFilter::InvalidRequest => {
                    Self::defalt_instance::<InvalidRequestFilter>(path, config)
                }
            };

            return Some(filter);
        }

        None
    }

    fn defalt_instance<T>(path: &str, config: Option<&str>) -> Box<dyn HttpFilter>
    where
        T: Clone + Default + 'static,
        T: Required<PathMatchingFilter> + Required<OncePerRequestFilter>,
        T: AdviceFilterExt + PathMatchingFilterExt,
        T: Named,
    {
        let mut filter = T::default();
        if let Some(config) = config {
            filter.process_path_config(path, config);
        }

        Box::new(HttpFilterWrapper(filter))
    }

    fn wapper<T>() -> Box<dyn HttpFilter>
    where
        T: Clone + Default + 'static,
        T: Required<OncePerRequestFilter> + Required<PathMatchingFilter>,
        T: AdviceFilterExt + PathMatchingFilterExt,
        T: Named,
    {
        Box::new(HttpFilterWrapper(T::default()))
    }

    /// Returns the filter a name of a chain definition stands for.
    ///
    /// The name is matched exactly, and in the spelling the definition format uses:
    /// `anon`, `authc`, `authcBasic`, `authcBearer`, `ip`, `logout`,
    /// `noSessionCreation`, `noAccess`, `perms`, `port`, `rest`, `roles`, `ssl`,
    /// `user`, `csrf` and `invalidRequest`. Anything else, including a name of
    /// another case, gives [`None`].
    ///
    /// # Arguments
    ///
    /// * `value` - The name as the chain definition spells it.
    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "anon" => Self::Anon.into(),
            "authc" => Self::Authc.into(),
            "authcBasic" => Self::AuthcBasic.into(),
            "authcBearer" => Self::AuthcBearer.into(),
            "ip" => Self::Ip.into(),
            "logout" => Self::Logout.into(),
            "noSessionCreation" => Self::NoSessionCreation.into(),
            "noAccess" => Self::NoAccess.into(),
            "perms" => Self::Perms.into(),
            "port" => Self::Port.into(),
            "rest" => Self::Rest.into(),
            "roles" => Self::Roles.into(),
            "ssl" => Self::SsL.into(),
            "user" => Self::User.into(),
            "csrf" => Self::Csrf.into(),
            "headers" => Self::Headers.into(),
            "invalidRequest" => Self::InvalidRequest.into(),
            _ => None,
        }
    }

    /// Returns the name the filter is registered under.
    ///
    /// The name is the word a chain definition uses, which is also the name the
    /// filter is registered with in the pool of the manager.
    pub fn name(&self) -> &'static str {
        match self {
            DefaultFilter::Anon => "anon",
            DefaultFilter::Authc => "authc",
            DefaultFilter::AuthcBasic => "authcBasic",
            DefaultFilter::AuthcBearer => "authcBearer",
            DefaultFilter::Ip => "ip",
            DefaultFilter::Logout => "logout",
            DefaultFilter::NoSessionCreation => "noSessionCreation",
            DefaultFilter::NoAccess => "noAccess",
            DefaultFilter::Perms => "perms",
            DefaultFilter::Port => "port",
            DefaultFilter::Rest => "rest",
            DefaultFilter::Roles => "roles",
            DefaultFilter::SsL => "ssl",
            DefaultFilter::User => "user",
            DefaultFilter::Csrf => "csrf",
            DefaultFilter::Headers => "headers",
            DefaultFilter::InvalidRequest => "invalidRequest",
        }
    }

    /// Returns every filter the port registers, in the order of the names above.
    ///
    /// The list is what a manager fills its pool with, and what a configuration can
    /// enumerate to show the names an application may use.
    pub fn values() -> Vec<DefaultFilter> {
        vec![
            Self::Anon,
            Self::Authc,
            Self::AuthcBasic,
            Self::AuthcBearer,
            Self::Ip,
            Self::Logout,
            Self::NoSessionCreation,
            Self::NoAccess,
            Self::Perms,
            Self::Port,
            Self::Rest,
            Self::Roles,
            Self::SsL,
            Self::User,
            Self::Csrf,
            Self::Headers,
            Self::InvalidRequest,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::DefaultFilter;

    #[test]
    fn every_name_a_definition_can_use_resolves_to_itself() {
        for filter in DefaultFilter::values() {
            let name = filter.name();
            let resolved = DefaultFilter::from_str(name).unwrap_or_else(|| {
                panic!("`{name}` is a name of the port but `from_str` does not know it")
            });

            assert_eq!(resolved.name(), name, "`{name}` resolves to itself");
        }
    }

    #[test]
    fn the_csrf_name_is_registered_and_is_not_a_default() {
        let filter = DefaultFilter::from_str("csrf").expect("`csrf` is a name of the port");

        assert_eq!(filter.name(), "csrf");
        assert_ne!(
            DefaultFilter::default().name(),
            "csrf",
            "no chain gets the csrf filter unless its definition names it"
        );
    }

    #[test]
    fn a_name_of_another_case_is_unknown() {
        assert!(DefaultFilter::from_str("Csrf").is_none());
        assert!(DefaultFilter::from_str("invalidrequest").is_none());
    }
}
