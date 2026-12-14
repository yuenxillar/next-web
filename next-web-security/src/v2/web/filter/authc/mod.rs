//! The filters that authenticate a request: the form login of `authc`, the
//! Basic and Bearer credentials of `authcBasic` and `authcBearer`, and the
//! filters that require a known subject, end a session, or admit everyone.

/// The `anon` filter: admits every request.
pub mod anonymous_filter;
/// The base of a filter that authenticates the credentials a request carries.
pub mod authenticating_filter;
/// The base of a filter that requires an authenticated subject.
pub mod authentication_filter;
/// The `authcBasic` filter: authenticates the Basic credentials of the
/// `Authorization` header.
pub mod basic_http_authentication_filter;
/// The `authcBearer` filter: authenticates the bearer token of the
/// `Authorization` header.
pub mod bearer_http_authentication_filter;
/// The `authc` filter: authenticates the submission of a login form.
pub mod form_authentication_filter;
/// The base of a filter that authenticates the `Authorization` header and sends
/// a challenge when it cannot.
pub mod http_authentication_filter;
/// The `logout` filter: ends the session of the subject and redirects.
pub mod logout_filter;
/// The `user` filter: requires a subject the application knows, logged in or
/// remembered.
pub mod user_filter;
