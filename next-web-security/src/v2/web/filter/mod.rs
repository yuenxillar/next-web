//! The filter chain of the `v2` tree: the filters Apache Shiro registers under a
//! name, the chain that runs them, and the manager that builds a chain for a
//! path.
//!
//! A filter sees a request before the routes of the application do. It lets the
//! request through, answers it itself — a redirect to the login page, a `401`, a
//! `403` — or refuses it. The names a chain definition uses (`authc`,
//! `roles[admin]`, …) are resolved by
//! [`DefaultFilter`](mgt::default_filter::DefaultFilter).

/// The base of a filter that decides whether a request is allowed on a path,
/// plus the trait its filters implement.
pub mod access_control_filter;
/// The filter that runs work before and after the rest of the chain.
pub mod advice_filter;
/// The filters that authenticate a request.
pub mod authc;
/// The filters that authorize a request, whether or not it is authenticated.
pub mod authz;
/// The filter that requires a CSRF token on the requests that change state.
pub mod csrf_filter;
/// The filter that refuses a path that is not a plain ASCII path.
pub mod invalid_request_filter;
/// The classes that hold the filters and build the chain of a path.
pub mod mgt;
/// The filter that runs at most once per request, and the wrapper that installs
/// it in a chain.
pub mod once_per_request_filter;
/// The trait of a filter that accepts the configuration of a path.
pub mod path_config_processor;
/// The filter that runs only for the paths it was configured for.
pub mod path_matching_filter;
/// The filter that writes the security headers of the application.
pub mod security_headers_filter;
/// The filters that change how the session of a request is handled.
pub mod session;
