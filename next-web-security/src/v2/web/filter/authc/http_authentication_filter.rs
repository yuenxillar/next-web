//! The base of the filters that authenticate the `Authorization` header: Apache
//! Shiro's `HttpAuthenticationFilter`.
//!
//! The filter reads the single `Authorization` header of a request, asks the
//! concrete filter to decode the scheme, and answers a request it cannot
//! authenticate with `401` and a `WWW-Authenticate` challenge. It also honours the
//! HTTP methods a chain names, so `authcBasic[POST]` requires the credentials only
//! for a `POST`.

use std::{collections::HashSet, sync::Arc};

use next_web_core::any::AnyValue;
use next_web_core::http::StatusCode;
use next_web_core::{
    async_trait,
    http::{HttpRequest, HttpResponse},
};
use tracing::debug;

use crate::{
    core::authc::authentication_token::AuthenticationToken,
    web::filter::{
        access_control_filter::AccessControlFilterExt,
        authc::authenticating_filter::{AuthenticatingFilter, AuthenticatingFilterExt},
    },
};

/// The filter that authenticates an `Authorization` header.
///
/// Apache Shiro's `HttpAuthenticationFilter`, the basis of `authcBasic` and
/// `authcBearer`. The type holds the scheme the challenge names, the scheme a login
/// attempt has to carry, and the application name the challenge reports as its
/// realm.
///
/// A request without a header, with more than one `Authorization` header, or with
/// a scheme other than the configured one is not a login attempt: unless the subject
/// of the request is already authenticated, it is answered with a challenge and
/// never reaches a realm. The challenge is a `401` whose `WWW-Authenticate` header is
/// `{authc_scheme} realm="{application_name}"`, so a filter whose scheme was never
/// set sends the header with an empty scheme and a client is likely to ignore it.
#[derive(Clone)]
pub struct HttpAuthenticationFilter {
    authc_scheme: Option<String>,
    authz_scheme: Option<String>,
    application_name: String,

    pub(crate) authenticating_filter: AuthenticatingFilter,
}

impl HttpAuthenticationFilter {
    const AUTHORIZATION_HEADER: &str = "Authorization";
    const AUTHENTICATE_HEADER: &str = "WWW-Authenticate";
    const PERMISSIVE: &str = "permissive";

    /// Returns the name the challenge reports as its realm.
    pub fn get_application_name(&self) -> &str {
        &self.application_name
    }

    /// Sets the name the challenge reports as its realm.
    ///
    /// The name is written into the `WWW-Authenticate` header verbatim, so a value
    /// that contains a quote or a newline can break the header.
    ///
    /// # Arguments
    ///
    /// * `application_name` - The realm of the challenge.
    pub fn set_application_name(&mut self, application_name: impl ToString) {
        self.application_name = application_name.to_string();
    }

    /// Returns the scheme the challenge names.
    pub fn get_authc_scheme(&self) -> Option<&str> {
        self.authc_scheme.as_deref()
    }

    /// Sets the scheme the challenge names.
    ///
    /// # Arguments
    ///
    /// * `authc_scheme` - The scheme of the `WWW-Authenticate` header.
    pub fn set_authc_scheme(&mut self, authc_scheme: impl ToString) {
        self.authc_scheme = Some(authc_scheme.to_string());
    }

    /// Returns the scheme a login attempt has to carry.
    pub fn get_authz_scheme(&self) -> Option<&str> {
        self.authz_scheme.as_deref()
    }

    /// Sets the scheme a login attempt has to carry.
    ///
    /// # Arguments
    ///
    /// * `authz_scheme` - The scheme of the `Authorization` header that marks a
    ///   login attempt.
    pub fn set_authz_scheme(&mut self, authz_scheme: impl ToString) {
        self.authz_scheme = Some(authz_scheme.to_string());
    }

    /// Returns the authenticating filter that runs the login.
    pub fn get_authenticating_filter(&self) -> &AuthenticatingFilter {
        &self.authenticating_filter
    }

    /// Replaces the authenticating filter that runs the login.
    ///
    /// # Arguments
    ///
    /// * `authenticating_filter` - The filter that builds the token and reports
    ///   the outcome.
    pub fn set_authenticating_filter(&mut self, authenticating_filter: AuthenticatingFilter) {
        self.authenticating_filter = authenticating_filter;
    }

    fn http_methods_from_options(&self, options: Option<Vec<&str>>) -> Option<HashSet<String>> {
        let options = match options {
            Some(options) => {
                if options.is_empty() {
                    return None;
                }
                options
            }
            None => return None,
        };

        let mut methods = HashSet::with_capacity(options.len());

        for option in options {
            if !option.eq_ignore_ascii_case(Self::PERMISSIVE) {
                methods.insert(option.to_uppercase());
            }
        }

        Some(methods)
    }

    /// Returns whether the request is the login request of the filter.
    ///
    /// This is [`Self::is_login_attempt`]: a request that carries the configured
    /// scheme is answered by the login rather than refused.
    ///
    /// # Arguments
    ///
    /// * `request` - The request being served.
    /// * `response` - The response of the request.
    pub fn is_login_request(&self, request: &dyn HttpRequest, response: &dyn HttpResponse) -> bool {
        self.is_login_attempt(request, response)
    }

    /// Returns whether the request carries the configured scheme in its
    /// `Authorization` header.
    ///
    /// The first word of the header is compared with the configured scheme
    /// without regard to case, and the comparison covers the whole word: `Basic`
    /// matches the scheme `BASIC`, while `BasicEvil` does not. A request whose
    /// scheme was never configured, that has no header, or that carries more than
    /// one header is not a login attempt.
    ///
    /// # Arguments
    ///
    /// * `request` - The request being served.
    /// * `_response` - The response of the request; unused.
    pub fn is_login_attempt(
        &self,
        request: &dyn HttpRequest,
        _response: &dyn HttpResponse,
    ) -> bool {
        let Some(expected_scheme) = self.get_authz_scheme() else {
            return false;
        };

        self.get_authz_header(request)
            .and_then(|header| {
                header
                    .split_ascii_whitespace()
                    .next()
                    .map(|scheme| scheme.eq_ignore_ascii_case(expected_scheme))
            })
            .unwrap_or(false)
    }

    /// Returns the `Authorization` header of the request, when it has exactly one.
    ///
    /// A request that carries two `Authorization` headers gets [`None`], so a
    /// client cannot smuggle a second credential past the filter — and past a
    /// proxy that would only look at the first. The returned value is the header
    /// as it arrived: the scheme and the credentials are not separated here.
    ///
    /// # Arguments
    ///
    /// * `request` - The request being served.
    pub fn get_authz_header(&self, request: &dyn HttpRequest) -> Option<String> {
        let values = request.header_values(Self::AUTHORIZATION_HEADER);
        (values.len() == 1).then(|| values[0].to_string())
    }

    /// Answers the request with a `401` challenge and reports `false`.
    ///
    /// The response carries `WWW-Authenticate: {authc_scheme} realm="{name}"`, and
    /// the caller treats the `false` as "the chain stops here".
    ///
    /// # Arguments
    ///
    /// * `_request` - The request being served; unused.
    /// * `response` - The response the challenge is written to.
    pub fn send_challenge(
        &self,
        _request: &dyn HttpRequest,
        response: &mut dyn HttpResponse,
    ) -> bool {
        debug!("Authentication required: sending 401 Authentication challenge response.");

        response.set_status_code(StatusCode::UNAUTHORIZED);
        let authc_header = format!(
            "{} realm=\"{}\"",
            self.get_authc_scheme().unwrap_or_default(),
            self.get_application_name()
        );
        response.insert_header(Self::AUTHENTICATE_HEADER, &authc_header);

        false
    }

    /// Splits the authorization header and hands the scheme and the value to the
    /// filter that knows the scheme.
    ///
    /// The scheme belongs to the filter the application configured — the Basic
    /// filter decodes a user name and a password, the Bearer filter takes the
    /// token — so the extension is passed in rather than resolved here: this
    /// filter is the one extended, not the one that answers the login.
    pub fn get_principals_and_credentials(
        &self,
        authorization_header: &str,
        _request: &dyn HttpRequest,
        ext: &dyn HttpAuthenticationFilterExt,
    ) -> Option<Vec<String>> {
        let mut auth_tokens = authorization_header.split_ascii_whitespace();
        let Some(scheme) = auth_tokens.next() else {
            return None;
        };
        let Some(credentials) = auth_tokens.next() else {
            return None;
        };
        if auth_tokens.next().is_some() {
            return None;
        }

        Some(ext.get_principals_and_credentials(scheme, credentials))
    }
}

#[async_trait]
impl AccessControlFilterExt for HttpAuthenticationFilter {
    async fn is_access_allowed(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        mapped_value: Option<AnyValue>,
    ) -> bool {
        let http_method = request.method().to_string().to_uppercase();

        let methods = self.http_methods_from_options(
            mapped_value
                .as_ref()
                .and_then(|v| v.as_str_iter().map(|values| values.collect::<Vec<_>>())),
        );

        // A path that names no method requires the filter for every request;
        // a path that names methods requires it only for those methods.
        let authc_required = match methods {
            Some(methods) => methods.is_empty() || methods.contains(&http_method),
            None => true,
        };

        if authc_required {
            let authenticated = self
                .authenticating_filter
                .is_access_allowed(request, response, None)
                .await;
            authenticated
                || (self
                    .authenticating_filter
                    .is_permissive(mapped_value.as_ref())
                    && !self.is_login_attempt(request, response))
        } else {
            true
        }
    }

    async fn on_access_denied(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
        _mapped_value: Option<AnyValue>,
    ) -> bool {
        let mut logged_in = false;
        if self.is_login_attempt(request, response) {
            if let Ok(result) = self
                .authenticating_filter
                .execute_login(request, response, self)
                .await
            {
                logged_in = result;
            }
        }

        if response.status_code() == next_web_core::http::StatusCode::INTERNAL_SERVER_ERROR {
            return false;
        }
        if !logged_in {
            self.send_challenge(request, response);
        }

        logged_in
    }
}

#[async_trait]
impl AuthenticatingFilterExt for HttpAuthenticationFilter {
    async fn create_token(
        &self,
        request: &mut dyn HttpRequest,
        response: &mut dyn HttpResponse,
    ) -> Arc<dyn AuthenticationToken> {
        let authz_header = self.get_authz_header(request);
        if authz_header.is_none() || authz_header.as_ref().map(|s| s.is_empty()).unwrap_or(true) {
            return self
                .authenticating_filter
                .create_token("", "", request, response, self);
        }
        debug!("Attempting to execute login with auth header");

        let Some(ext) = self.get_http_authentication_filter_ext() else {
            return self
                .authenticating_filter
                .create_token("", "", request, response, self);
        };

        let prin_cred = self.get_principals_and_credentials(&authz_header.unwrap(), request, ext);

        if prin_cred.is_none() || prin_cred.as_ref().map(|v| v.len() < 2).unwrap_or(true) {
            let username = prin_cred
                .as_ref()
                .map(|s| s[0].as_str())
                .unwrap_or_default();
            return self
                .authenticating_filter
                .create_token(username, "", request, response, self);
        }

        let prin_cred = prin_cred.unwrap();

        let username = prin_cred.get(0).unwrap();
        let password = prin_cred.get(1).unwrap();

        self.authenticating_filter
            .create_token(username, password, request, response, self)
    }
}

impl Default for HttpAuthenticationFilter {
    fn default() -> Self {
        Self {
            authc_scheme: Default::default(),
            authz_scheme: Default::default(),
            application_name: String::from("application"),
            authenticating_filter: Default::default(),
        }
    }
}

/// The decoder of the scheme of an `Authorization` header.
///
/// Apache Shiro's abstract `getPrincipalsAndCredentials`. The HTTP filter splits
/// the header, hands the scheme and the value to the filter that knows it, and
/// builds a token from the two strings it gets back.
pub trait HttpAuthenticationFilterExt {
    /// Returns the principals and the credentials of the value.
    ///
    /// The first element is the user name and the second is the password for a
    /// scheme that carries a pair; a scheme that carries one secret returns it
    /// alone. An empty result, or one with a single element, is treated as a login
    /// with empty credentials rather than as an error.
    ///
    /// # Arguments
    ///
    /// * `scheme` - The scheme the header named, as it arrived.
    /// * `value` - The value after the scheme, decoded by the scheme's own rules.
    fn get_principals_and_credentials(&self, scheme: &str, value: &str) -> Vec<String>;
}

#[cfg(test)]
mod tests {
    use axum::{
        body::Body,
        http::{HeaderValue, Request, header},
        response::Response,
    };

    use super::*;

    struct EchoCredentials;

    impl HttpAuthenticationFilterExt for EchoCredentials {
        fn get_principals_and_credentials(&self, scheme: &str, value: &str) -> Vec<String> {
            vec![scheme.to_string(), value.to_string()]
        }
    }

    fn request_with_authorization(values: &[&str]) -> Request<Body> {
        let mut request = Request::new(Body::empty());
        for value in values {
            request.headers_mut().append(
                header::AUTHORIZATION,
                HeaderValue::from_str(value).expect("the authorization header is valid"),
            );
        }
        request
    }

    #[test]
    fn login_attempt_requires_an_exact_scheme_match() {
        let mut filter = HttpAuthenticationFilter::default();
        filter.set_authz_scheme("Basic");
        let response = Response::new(Body::empty());

        let matching = request_with_authorization(&["basic dXNlcjpwYXNz"]);
        assert!(filter.is_login_attempt(&matching, &response));

        let prefix_only = request_with_authorization(&["BasicEvil dXNlcjpwYXNz"]);
        assert!(!filter.is_login_attempt(&prefix_only, &response));
    }

    #[test]
    fn duplicate_authorization_headers_are_rejected() {
        let filter = HttpAuthenticationFilter::default();
        let request = request_with_authorization(&["Basic one", "Basic two"]);

        assert_eq!(filter.get_authz_header(&request), None);
    }

    #[test]
    fn authorization_parser_rejects_missing_or_extra_fields() {
        let filter = HttpAuthenticationFilter::default();
        let request = request_with_authorization(&[]);

        assert_eq!(
            filter.get_principals_and_credentials("", &request, &EchoCredentials),
            None
        );
        assert_eq!(
            filter.get_principals_and_credentials("Basic", &request, &EchoCredentials),
            None
        );
        assert_eq!(
            filter.get_principals_and_credentials(
                "Basic dXNlcjpwYXNz extra",
                &request,
                &EchoCredentials
            ),
            None
        );
        assert_eq!(
            filter.get_principals_and_credentials(
                "Basic   dXNlcjpwYXNz",
                &request,
                &EchoCredentials
            ),
            Some(vec!["Basic".to_string(), "dXNlcjpwYXNz".to_string()])
        );
    }
}
